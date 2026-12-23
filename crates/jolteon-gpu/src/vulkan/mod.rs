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
        match try_system_default() {
            Ok(dev) => Ok(dev),
            Err(primary_err) => {
                #[cfg(target_os = "linux")]
                if let Some(dev) = try_linux_headless_nvidia_icd_fallback() {
                    return Ok(dev);
                }
                Err(primary_err)
            }
        }
    }

    pub(super) fn name(&self) -> String {
        self.0.name.clone()
    }

    pub(super) fn tier(&self) -> GpuTier {
        self.0.tier
    }
}

fn try_system_default() -> Result<Device, String> {
    let loader = unsafe { ash::Entry::load() }.map_err(|e| format!("load Vulkan driver: {e}"))?;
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
                    return Ok(Device(Arc::new(Context {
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
                let memory = unsafe { instance.raw.get_physical_device_memory_properties(*gpu) };
                return Ok(Device(Arc::new(Context {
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

#[cfg(target_os = "linux")]
pub mod linux_headless_icd {
    use super::{try_system_default, Device};
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    const DEFAULT_NVIDIA_LIB_DIRS: &[&str] = &[
        "/usr/lib64-nvidia",
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
    ];
    const NVIDIA_EGL_ICD_SONAME: &str = "libEGL_nvidia.so.0";

    static AUTO_ICD_LOCK: Mutex<()> = Mutex::new(());

    fn env_non_empty(key: &str) -> bool {
        std::env::var_os(key).is_some_and(|v| !v.is_empty())
    }

    pub fn should_attempt_auto_icd(
        has_vk_driver_files: bool,
        has_vk_icd_filenames: bool,
        disable_auto_icd: bool,
        has_nvidia_dev: bool,
    ) -> bool {
        !has_vk_driver_files && !has_vk_icd_filenames && !disable_auto_icd && has_nvidia_dev
    }

    pub fn collect_nvidia_egl_icd_candidates(
        ld_library_path: Option<&OsStr>,
        extra_dirs: &[&Path],
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut push_if_exists = |dir: &Path| {
            let cand = dir.join(NVIDIA_EGL_ICD_SONAME);
            if cand.exists() && !out.iter().any(|p| p == &cand) {
                out.push(cand);
            }
        };
        if let Some(ld) = ld_library_path {
            for dir in std::env::split_paths(ld) {
                if !dir.as_os_str().is_empty() {
                    push_if_exists(&dir);
                }
            }
        }
        for dir in extra_dirs {
            push_if_exists(dir);
        }
        out
    }

    pub fn format_nvidia_icd_manifest(lib_path: &Path) -> Option<String> {
        let s = lib_path.to_str()?;
        if s.is_empty()
            || s.bytes()
                .any(|b| b == b'"' || b == b'\\' || b < 0x20 || b == 0x7f)
        {
            return None;
        }
        Some(format!(
            "{{\n  \"file_format_version\": \"1.0.1\",\n  \"ICD\": {{\n    \"library_path\": \"{s}\",\n    \"api_version\": \"1.3.0\"\n  }}\n}}\n"
        ))
    }

    struct AutoIcdGuard {
        manifest_path: PathBuf,
    }

    impl AutoIcdGuard {
        fn activate(manifest_path: PathBuf, manifest_json: &str) -> Result<Self, String> {
            std::fs::write(&manifest_path, manifest_json)
                .map_err(|e| format!("write temp Vulkan ICD manifest: {e}"))?;
            std::env::set_var("VK_DRIVER_FILES", &manifest_path);
            std::env::set_var("VK_ICD_FILENAMES", &manifest_path);
            Ok(Self { manifest_path })
        }
    }

    impl Drop for AutoIcdGuard {
        fn drop(&mut self) {
            std::env::remove_var("VK_DRIVER_FILES");
            std::env::remove_var("VK_ICD_FILENAMES");
            let _ = std::fs::remove_file(&self.manifest_path);
        }
    }

    /// Headless cloud/container fallback (Google Colab, Kaggle, Docker + NVIDIA Container Toolkit):
    /// NVIDIA's `libEGL_nvidia.so.0` + `libnvidia-rtcore.so` are mounted by the host runtime, but
    /// `/etc/vulkan/icd.d/nvidia_icd.json` is often omitted and `libGLX_nvidia.so.0` fails without X11.
    /// When default Vulkan discovery finds no usable GPU and no explicit `VK_DRIVER_FILES` /
    /// `VK_ICD_FILENAMES` override is set, temporarily synthesize an EGL ICD manifest and retry once.
    pub(super) fn try_linux_headless_nvidia_icd_fallback() -> Option<Device> {
        let _lock = AUTO_ICD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let has_nvidia_dev =
            Path::new("/dev/nvidia0").exists() || Path::new("/dev/nvidiactl").exists();
        let disable_auto = std::env::var_os("JOLTEON_VULKAN_DISABLE_AUTO_ICD").as_deref()
            == Some(OsStr::new("1"));
        if !should_attempt_auto_icd(
            env_non_empty("VK_DRIVER_FILES"),
            env_non_empty("VK_ICD_FILENAMES"),
            disable_auto,
            has_nvidia_dev,
        ) {
            return None;
        }
        let default_dirs: Vec<&Path> = DEFAULT_NVIDIA_LIB_DIRS.iter().map(Path::new).collect();
        let ld = std::env::var_os("LD_LIBRARY_PATH");
        let candidates = collect_nvidia_egl_icd_candidates(ld.as_deref(), &default_dirs);
        for (idx, lib_path) in candidates.iter().enumerate() {
            let Some(manifest_json) = format_nvidia_icd_manifest(lib_path) else {
                continue;
            };
            let manifest_path = std::env::temp_dir().join(format!(
                "jolteon_nvidia_icd_{}_{}.json",
                std::process::id(),
                idx
            ));
            let Ok(_guard) = AutoIcdGuard::activate(manifest_path, &manifest_json) else {
                continue;
            };
            if let Ok(dev) = try_system_default() {
                return Some(dev);
            }
        }
        None
    }
}

#[cfg(target_os = "linux")]
use linux_headless_icd::try_linux_headless_nvidia_icd_fallback;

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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::linux_headless_icd::{
        collect_nvidia_egl_icd_candidates, format_nvidia_icd_manifest, should_attempt_auto_icd,
    };
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn auto_icd_guard_respects_user_overrides_and_device_presence() {
        assert!(should_attempt_auto_icd(false, false, false, true));
        assert!(!should_attempt_auto_icd(true, false, false, true));
        assert!(!should_attempt_auto_icd(false, true, false, true));
        assert!(!should_attempt_auto_icd(false, false, true, true));
        assert!(!should_attempt_auto_icd(false, false, false, false));
    }

    #[test]
    fn format_nvidia_icd_manifest_emits_valid_json_and_rejects_unsafe_paths() {
        let json = format_nvidia_icd_manifest(Path::new("/usr/lib64-nvidia/libEGL_nvidia.so.0"))
            .expect("normal path should produce manifest");
        assert!(json.contains("\"file_format_version\": \"1.0.1\""));
        assert!(json.contains("\"library_path\": \"/usr/lib64-nvidia/libEGL_nvidia.so.0\""));
        assert!(json.contains("\"api_version\": \"1.3.0\""));
        assert!(format_nvidia_icd_manifest(Path::new("")).is_none());
        assert!(format_nvidia_icd_manifest(Path::new("/tmp/bad\"path/libEGL_nvidia.so.0")).is_none());
        assert!(format_nvidia_icd_manifest(Path::new("/tmp/bad\npath/libEGL_nvidia.so.0")).is_none());
    }

    #[test]
    fn collect_nvidia_egl_icd_candidates_dedups_ld_path_and_default_dirs() {
        let root = std::env::temp_dir().join(format!("jolteon_icd_scan_{}", std::process::id()));
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let lib_a = dir_a.join("libEGL_nvidia.so.0");
        let lib_b = dir_b.join("libEGL_nvidia.so.0");
        std::fs::write(&lib_a, b"").unwrap();
        std::fs::write(&lib_b, b"").unwrap();

        let ld = std::env::join_paths([&dir_a, &dir_a]).unwrap();
        let found = collect_nvidia_egl_icd_candidates(
            Some(OsStr::new(&ld)),
            &[dir_a.as_path(), dir_b.as_path()],
        );
        assert_eq!(found, vec![lib_a, lib_b]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
