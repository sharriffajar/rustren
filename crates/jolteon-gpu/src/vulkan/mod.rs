//! Headless Vulkan 1.1+ compute backend with dual-tier ray traversal:
//! - Tier 1: Hardware ray tracing (`VK_KHR_ray_query` + `VK_KHR_acceleration_structure`, Vulkan 1.2+)
//! - Tier 2: Pure Vulkan 1.1+ compute Software-BVH (no RT cores, no FP16/Int8 extensions required)
//!
//! No window or SDK is needed.
mod acceleration;
mod buffer;
mod compute;
mod sw_bvh;

pub use acceleration::AccelerationStructure;
pub use buffer::Buffer;
pub(super) use compute::{Arg, CommandQueue, ComputePipeline, Library};

use crate::GpuTier;
use ash::{khr, vk};
use std::{ffi::CStr, sync::Arc};

struct Instance {
    _loader: ash::Entry,
    raw: ash::Instance,
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { self.raw.destroy_instance(None) }
    }
}

struct Context {
    _instance: Instance,
    raw: ash::Device,
    accel: Option<khr::acceleration_structure::Device>,
    tier: GpuTier,
    memory: vk::PhysicalDeviceMemoryProperties,
    limits: vk::PhysicalDeviceLimits,
    scratch_alignment: u64,
    queue: vk::Queue,
    family: u32,
    name: String,
}

impl Drop for Context {
    fn drop(&mut self) {
        // Queue submissions are synchronous. All children own a reference to this device.
        unsafe { self.raw.destroy_device(None) }
    }
}

// SAFETY: Vulkan device/queue handles in `Context` are externally synchronized by callers
// (e.g. a process-wide Mutex around `GpuContext` + resident scene cache).
unsafe impl Send for Context {}
unsafe impl Sync for Context {}

pub(super) struct Device(Arc<Context>);

impl Device {
    pub(super) fn system_default() -> Result<Self, String> {
        let loader =
            unsafe { ash::Entry::load() }.map_err(|e| format!("load Vulkan driver: {e}"))?;
        let loader_ver = unsafe { loader.try_enumerate_instance_version() }
            .ok()
            .flatten()
            .unwrap_or(vk::API_VERSION_1_0);
        if loader_ver < vk::API_VERSION_1_1 {
            return Err(format!(
                "Vulkan loader {}.{} is below minimum 1.1",
                vk::api_version_major(loader_ver),
                vk::api_version_minor(loader_ver)
            ));
        }
        let requested_api = if loader_ver >= vk::API_VERSION_1_2 {
            vk::API_VERSION_1_2
        } else {
            vk::API_VERSION_1_1
        };
        let app = vk::ApplicationInfo::default()
            .application_name(c"Jolteon")
            .api_version(requested_api);
        let raw = unsafe {
            loader.create_instance(
                &vk::InstanceCreateInfo::default().application_info(&app),
                None,
            )
        }
        .map_err(|e| format!("create Vulkan instance: {e}"))?;
        let instance = Instance {
            raw,
            _loader: loader,
        };
        let mut devices =
            unsafe { instance.raw.enumerate_physical_devices() }.map_err(|e| e.to_string())?;
        devices.sort_by_key(|&gpu| {
            match unsafe { instance.raw.get_physical_device_properties(gpu) }.device_type {
                vk::PhysicalDeviceType::DISCRETE_GPU => 0,
                vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                vk::PhysicalDeviceType::CPU => 3,
                _ => 2,
            }
        });

        let allow_sw = std::env::var_os("JOLTEON_VULKAN_ALLOW_SOFTWARE").as_deref()
            == Some(std::ffi::OsStr::new("1"));
        let force_tier2 = std::env::var_os("JOLTEON_VULKAN_FORCE_TIER2").as_deref()
            == Some(std::ffi::OsStr::new("1"));

        let mut candidates = Vec::new();
        let mut reasons = Vec::new();
        for gpu in devices {
            let props = unsafe { instance.raw.get_physical_device_properties(gpu) };
            let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            if props.device_type == vk::PhysicalDeviceType::CPU && !allow_sw {
                reasons.push(format!("{name} is a software device"));
                continue;
            }
            candidates.push((gpu, props, name));
        }

        // Pass 1: Tier 1 Hardware RT (`VK_KHR_ray_query` + `VK_KHR_acceleration_structure`).
        if !force_tier2 && requested_api >= vk::API_VERSION_1_2 {
            for (gpu, props, name) in &candidates {
                match create_tier1_device(&instance.raw, *gpu, props) {
                    Ok((raw, family, scratch_alignment)) => {
                        let queue = unsafe { raw.get_device_queue(family, 0) };
                        let memory =
                            unsafe { instance.raw.get_physical_device_memory_properties(*gpu) };
                        let accel = khr::acceleration_structure::Device::new(&instance.raw, &raw);
                        return Ok(Self(Arc::new(Context {
                            _instance: instance,
                            raw,
                            accel: Some(accel),
                            tier: GpuTier::Tier1HwRt,
                            memory,
                            limits: props.limits,
                            scratch_alignment,
                            queue,
                            family,
                            name: name.clone(),
                        })));
                    }
                    Err(e) => reasons.push(format!("{name} [tier1_rt]: {e}")),
                }
            }
        }

        // Pass 2: Tier 2 Pure Compute Software-BVH (Vulkan 1.1+ core compute, zero extensions).
        for (gpu, props, name) in &candidates {
            match create_tier2_device(&instance.raw, *gpu, props) {
                Ok((raw, family)) => {
                    let queue = unsafe { raw.get_device_queue(family, 0) };
                    let memory =
                        unsafe { instance.raw.get_physical_device_memory_properties(*gpu) };
                    return Ok(Self(Arc::new(Context {
                        _instance: instance,
                        raw,
                        accel: None,
                        tier: GpuTier::Tier2ComputeBvh,
                        memory,
                        limits: props.limits,
                        scratch_alignment: 1,
                        queue,
                        family,
                        name: name.clone(),
                    })));
                }
                Err(e) => reasons.push(format!("{name} [tier2_compute_bvh]: {e}")),
            }
        }

        Err(format!(
            "no compatible Vulkan GPU found ({})",
            reasons.join(", ")
        ))
    }

    pub(super) fn name(&self) -> String {
        self.0.name.clone()
    }

    pub(super) fn tier(&self) -> GpuTier {
        self.0.tier
    }
}

fn find_compute_queue(instance: &ash::Instance, gpu: vk::PhysicalDevice) -> Result<u32, String> {
    unsafe { instance.get_physical_device_queue_family_properties(gpu) }
        .iter()
        .position(|q| q.queue_count > 0 && q.queue_flags.contains(vk::QueueFlags::COMPUTE))
        .map(|i| i as u32)
        .ok_or_else(|| "no compute queue".into())
}

fn create_tier1_device(
    instance: &ash::Instance,
    gpu: vk::PhysicalDevice,
    props: &vk::PhysicalDeviceProperties,
) -> Result<(ash::Device, u32, u64), String> {
    if props.api_version < vk::API_VERSION_1_2 {
        return Err("requires Vulkan 1.2".into());
    }
    let limits = props.limits;
    if limits.max_per_stage_descriptor_storage_buffers < 22
        || limits.max_descriptor_set_storage_buffers < 22
        || limits.max_per_stage_resources < 23
    {
        return Err("path tracing requires 22 storage buffers in one compute stage".into());
    }
    let family = find_compute_queue(instance, gpu)?;
    let extensions = [
        khr::acceleration_structure::NAME,
        khr::ray_query::NAME,
        khr::deferred_host_operations::NAME,
    ];
    let supported = unsafe { instance.enumerate_device_extension_properties(gpu) }
        .map_err(|e| e.to_string())?;
    for ext in extensions {
        if !supported
            .iter()
            .any(|p| unsafe { CStr::from_ptr(p.extension_name.as_ptr()) } == ext)
        {
            return Err(format!("missing {}", ext.to_string_lossy()));
        }
    }

    let mut v12 = vk::PhysicalDeviceVulkan12Features::default();
    let mut acceleration = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
    let mut rays = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut v12)
        .push_next(&mut acceleration)
        .push_next(&mut rays);
    unsafe { instance.get_physical_device_features2(gpu, &mut features) };
    if [
        v12.buffer_device_address,
        acceleration.acceleration_structure,
        rays.ray_query,
    ]
    .contains(&vk::FALSE)
    {
        return Err("requires ray queries, acceleration structures and buffer device address".into());
    }
    let mut accel_props = vk::PhysicalDeviceAccelerationStructurePropertiesKHR::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut accel_props);
    unsafe { instance.get_physical_device_properties2(gpu, &mut properties) };
    let scratch_alignment = accel_props.min_acceleration_structure_scratch_offset_alignment as u64;
    if accel_props.max_per_stage_descriptor_acceleration_structures == 0 {
        return Err("no ray-query descriptors".into());
    }

    let mut v12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
    let mut acceleration =
        vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default().acceleration_structure(true);
    let mut rays = vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
    let queues = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(family)
        .queue_priorities(&[1.0])];
    let names = extensions.map(CStr::as_ptr);
    let info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queues)
        .enabled_extension_names(&names)
        .push_next(&mut v12)
        .push_next(&mut acceleration)
        .push_next(&mut rays);
    let device = unsafe { instance.create_device(gpu, &info, None) }
        .map_err(|e| format!("create device: {e}"))?;
    Ok((device, family, scratch_alignment))
}

fn create_tier2_device(
    instance: &ash::Instance,
    gpu: vk::PhysicalDevice,
    props: &vk::PhysicalDeviceProperties,
) -> Result<(ash::Device, u32), String> {
    if props.api_version < vk::API_VERSION_1_1 {
        return Err("requires Vulkan 1.1".into());
    }
    let limits = props.limits;
    if limits.max_per_stage_descriptor_storage_buffers < 23
        || limits.max_descriptor_set_storage_buffers < 23
        || limits.max_per_stage_resources < 23
    {
        return Err("compute SW-BVH requires 23 storage buffers in one compute stage".into());
    }
    let family = find_compute_queue(instance, gpu)?;
    let queues = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(family)
        .queue_priorities(&[1.0])];
    let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues);
    let device = unsafe { instance.create_device(gpu, &info, None) }
        .map_err(|e| format!("create compute device: {e}"))?;
    Ok((device, family))
}
