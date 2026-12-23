use super::buffer::MemoryAccess;
use super::sw_bvh::SwAccelerationStructure;
use super::{Buffer, CommandQueue, Context, Device};
use crate::upload::{BlasMeshDesc, GpuVertex, TlasInstanceDesc};
use ash::vk;
use std::sync::Arc;

struct Structure {
    raw: vk::AccelerationStructureKHR,
    backing: Buffer,
}

impl Drop for Structure {
    fn drop(&mut self) {
        if let Some(accel) = self.backing.ctx.accel.as_ref() {
            unsafe {
                accel.destroy_acceleration_structure(self.raw, None);
            }
        }
    }
}

struct HwAccelerationStructure {
    top: Structure,
    // Traversal through the TLAS still references all BLASes after the build completes.
    _bottoms: Vec<Structure>,
    blas_addrs: Vec<u64>,
}

enum AccelInner {
    Hardware(HwAccelerationStructure),
    Software(SwAccelerationStructure),
}

pub struct AccelerationStructure(AccelInner);

impl AccelerationStructure {
    pub(super) fn hw_handle(&self) -> Option<vk::AccelerationStructureKHR> {
        match &self.0 {
            AccelInner::Hardware(hw) => Some(hw.top.raw),
            AccelInner::Software(_) => None,
        }
    }

    pub(super) fn sw_buffer(&self) -> Option<&Buffer> {
        match &self.0 {
            AccelInner::Hardware(_) => None,
            AccelInner::Software(sw) => Some(sw.buffer()),
        }
    }

    pub(super) fn context(&self) -> &Arc<Context> {
        match &self.0 {
            AccelInner::Hardware(hw) => &hw.top.backing.ctx,
            AccelInner::Software(sw) => sw.context(),
        }
    }

    /// Rebuild only the top-level acceleration structure (TLAS) from updated instance transforms
    /// and visibility masks while reusing all resident bottom-level acceleration structures (BLAS).
    pub(crate) fn rebuild_tlas(
        &mut self,
        device: &Device,
        queue: &CommandQueue,
        instances: &[TlasInstanceDesc],
    ) -> Result<(), String> {
        match &mut self.0 {
            AccelInner::Hardware(hw) => {
                if instances.is_empty() {
                    return Err("Vulkan HW-BVH: empty instance list for TLAS rebuild".into());
                }
                let new_top = device.build_tlas_structure(queue, &hw.blas_addrs, instances)?;
                hw.top = new_top;
                Ok(())
            }
            AccelInner::Software(sw) => sw.rebuild_tlas(device, instances),
        }
    }
}

impl Device {
    fn accel_dev(&self) -> Result<&ash::khr::acceleration_structure::Device, String> {
        self.0
            .accel
            .as_ref()
            .ok_or_else(|| "Vulkan hardware acceleration structure not enabled on Tier 2 device".into())
    }

    fn build_structure(
        &self,
        queue: &CommandQueue,
        kind: vk::AccelerationStructureTypeKHR,
        geometry: vk::AccelerationStructureGeometryKHR<'_>,
        count: u32,
    ) -> Result<Structure, String> {
        let accel = self.accel_dev()?;
        let geometries = [geometry];
        let info = vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(kind)
            .flags(vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(&geometries);
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        unsafe {
            accel.get_acceleration_structure_build_sizes(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &info,
                &[count],
                &mut sizes,
            );
        }
        let backing = self.allocate(
            usize::try_from(sizes.acceleration_structure_size).map_err(|e| e.to_string())?,
            vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            MemoryAccess::Device,
        )?;
        let create = vk::AccelerationStructureCreateInfoKHR::default()
            .ty(kind)
            .buffer(backing.raw)
            .size(sizes.acceleration_structure_size);
        let raw = unsafe { accel.create_acceleration_structure(&create, None) }
            .map_err(|e| e.to_string())?;
        let structure = Structure { raw, backing };
        let align = self.0.scratch_alignment;
        let scratch_len = sizes
            .build_scratch_size
            .checked_add(align)
            .and_then(|s| usize::try_from(s).ok())
            .ok_or("Vulkan acceleration structure scratch size exceeds address space")?;
        let scratch = self.allocate(
            scratch_len,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            MemoryAccess::Device,
        )?;
        let info = info
            .dst_acceleration_structure(raw)
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: scratch.address().next_multiple_of(align),
            });
        let ranges = [vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(count)];
        queue.submit(|cmd| {
            unsafe {
                accel.cmd_build_acceleration_structures(cmd, &[info], &[&ranges]);
                let barrier = vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_WRITE_KHR)
                    .dst_access_mask(vk::AccessFlags::ACCELERATION_STRUCTURE_READ_KHR);
                self.0.raw.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR,
                    vk::PipelineStageFlags::ACCELERATION_STRUCTURE_BUILD_KHR
                        | vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::DependencyFlags::empty(),
                    &[barrier],
                    &[],
                    &[],
                );
            }
            Ok(())
        })?;
        Ok(structure)
    }

    pub(crate) fn build_instanced_acceleration_structure(
        &self,
        queue: &CommandQueue,
        verts: &[GpuVertex],
        indices: &[u32],
        meshes: &[BlasMeshDesc],
        instances: &[TlasInstanceDesc],
    ) -> Result<AccelerationStructure, String> {
        if self.0.accel.is_none() {
            return Ok(AccelerationStructure(AccelInner::Software(
                SwAccelerationStructure::build(self, verts, indices, meshes, instances)?,
            )));
        }
        if meshes.is_empty() || instances.is_empty() {
            return Err("Vulkan HW-BVH: empty mesh or instance list".into());
        }
        let accel = self.accel_dev()?;
        let input = vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let vbuf = self.initialized(verts, input)?;
        let ibuf = self.initialized(indices, input)?;
        let v_base = vbuf.address();
        let i_base = ibuf.address();

        let mut bottoms = Vec::with_capacity(meshes.len());
        let mut blas_addrs = Vec::with_capacity(meshes.len());
        for m in meshes {
            let tri_count = u32::try_from(m.tri_count).map_err(|_| "too many Vulkan primitives")?;
            let max_vertex = u32::try_from(m.vert_count.saturating_sub(1))
                .map_err(|_| "too many Vulkan vertices")?;
            let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
                .vertex_format(vk::Format::R32G32B32_SFLOAT)
                .vertex_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: v_base
                        + (m.vert_offset * std::mem::size_of::<GpuVertex>()) as u64,
                })
                .vertex_stride(std::mem::size_of::<GpuVertex>() as u64)
                .max_vertex(max_vertex)
                .index_type(vk::IndexType::UINT32)
                .index_data(vk::DeviceOrHostAddressConstKHR {
                    device_address: i_base + (m.tri_offset * 12) as u64,
                });
            let flags = if m.opaque {
                vk::GeometryFlagsKHR::OPAQUE
            } else {
                vk::GeometryFlagsKHR::empty()
            };
            let geometry = vk::AccelerationStructureGeometryKHR::default()
                .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
                .flags(flags)
                .geometry(vk::AccelerationStructureGeometryDataKHR { triangles });
            let blas = self.build_structure(
                queue,
                vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
                geometry,
                tri_count,
            )?;
            let addr = unsafe {
                accel.get_acceleration_structure_device_address(
                    &vk::AccelerationStructureDeviceAddressInfoKHR::default()
                        .acceleration_structure(blas.raw),
                )
            };
            blas_addrs.push(addr);
            bottoms.push(blas);
        }

        let top = self.build_tlas_structure(queue, &blas_addrs, instances)?;
        Ok(AccelerationStructure(AccelInner::Hardware(
            HwAccelerationStructure {
                top,
                _bottoms: bottoms,
                blas_addrs,
            },
        )))
    }

    fn build_tlas_structure(
        &self,
        queue: &CommandQueue,
        blas_addrs: &[u64],
        instances: &[TlasInstanceDesc],
    ) -> Result<Structure, String> {
        let input = vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let vk_insts: Vec<vk::AccelerationStructureInstanceKHR> = instances
            .iter()
            .enumerate()
            .map(|(idx, inst)| {
                let c = inst.transform.cols;
                let flags = vk::GeometryInstanceFlagsKHR::TRIANGLE_FACING_CULL_DISABLE
                    | if inst.opaque {
                        vk::GeometryInstanceFlagsKHR::FORCE_OPAQUE
                    } else {
                        vk::GeometryInstanceFlagsKHR::FORCE_NO_OPAQUE
                    };
                vk::AccelerationStructureInstanceKHR {
                    transform: vk::TransformMatrixKHR {
                        matrix: [
                            c[0][0], c[1][0], c[2][0], c[3][0], c[0][1], c[1][1], c[2][1], c[3][1],
                            c[0][2], c[1][2], c[2][2], c[3][2],
                        ],
                    },
                    instance_custom_index_and_mask: vk::Packed24_8::new(
                        idx as u32,
                        inst.mask as u8,
                    ),
                    instance_shader_binding_table_record_offset_and_flags: vk::Packed24_8::new(
                        0,
                        flags.as_raw() as u8,
                    ),
                    acceleration_structure_reference: vk::AccelerationStructureReferenceKHR {
                        device_handle: blas_addrs[inst.blas_index as usize],
                    },
                }
            })
            .collect();
        let inst_buf = self.initialized(&vk_insts, input)?;
        let data = vk::AccelerationStructureGeometryInstancesDataKHR::default().data(
            vk::DeviceOrHostAddressConstKHR {
                device_address: inst_buf.address(),
            },
        );
        let geometry = vk::AccelerationStructureGeometryKHR::default()
            .geometry_type(vk::GeometryTypeKHR::INSTANCES)
            .geometry(vk::AccelerationStructureGeometryDataKHR { instances: data });
        let inst_count = u32::try_from(vk_insts.len()).map_err(|_| "too many Vulkan instances")?;
        self.build_structure(
            queue,
            vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            geometry,
            inst_count,
        )
    }
}
