use crate::encoder::FfmpegPipe;
use crate::renderer::wgpu3d::gltf_loader::{LoadedMesh, Vertex, load_glb_mesh};
use crate::renderer::wgpu3d::qa::{
    ObjectQaReport, QaStatus, SceneQaSummary, evaluate_object_qa,
};
use crate::renderer::wgpu3d::scene::{ObjectSpec, SceneSpec, SpringConfig, spring};
use anyhow::{Context, anyhow};
use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Vec3};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct InstanceRaw {
    model: [[f32; 4]; 4],
    tint: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct FrameUniforms {
    vp: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    params: [f32; 4], // x=time, y=cel_blend, z=is_floor, w=has_texture
    extra: [f32; 4],  // rgb=grid_color
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct PostUniforms {
    ink_params: [f32; 4],      // x=tx, y=ty, z=ink_on, w=ink_thresh
    ink_color_bloom: [f32; 4], // rgb=ink_color, w=bloom_on
    tone_params: [f32; 4],     // x=bloom_thresh, y=bloom_str, z=aces_on, w=alpha_mode
}

struct GpuObject {
    local_min: Vec3,
    local_max: Vec3,
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    index_count: u32,
    wireframe_ib: Option<wgpu::Buffer>,
    wireframe_index_count: u32,
    inst_buf: wgpu::Buffer,
    inst_data: Vec<InstanceRaw>,
    tex_bg: wgpu::BindGroup,
    has_texture: bool,
    u_buf: wgpu::Buffer,
    u_bg: wgpu::BindGroup,
}

pub struct AdapterSummary {
    pub name: String,
    pub backend: String,
    pub device_type: String,
}

pub fn probe_adapter() -> Result<AdapterSummary, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::all(),
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .ok_or_else(|| "No compatible wgpu adapter found (Vulkan/DX12/Metal/GL)".to_string())?;
    let info = adapter.get_info();
    Ok(AdapterSummary {
        name: info.name,
        backend: format!("{:?}", info.backend),
        device_type: format!("{:?}", info.device_type),
    })
}

pub struct RustrenWgpuRenderer {
    pub spec: SceneSpec,
    pub adapter_info: AdapterSummary,
    device: wgpu::Device,
    queue: wgpu::Queue,
    main_pipeline: wgpu::RenderPipeline,
    wireframe_pipeline: wgpu::RenderPipeline,
    post_pipeline: wgpu::RenderPipeline,
    objects: Vec<GpuObject>,
    floor_vb: wgpu::Buffer,
    floor_ib: wgpu::Buffer,
    floor_inst_buf: wgpu::Buffer,
    floor_u_buf: wgpu::Buffer,
    floor_u_bg: wgpu::BindGroup,
    white_tex_bg: wgpu::BindGroup,
    // Pass 1 HDR MRT targets
    msaa_color_view: Option<wgpu::TextureView>,
    msaa_depth_mask_view: Option<wgpu::TextureView>,
    scene_color_view: wgpu::TextureView,
    scene_depth_mask_view: wgpu::TextureView,
    hw_depth_view: wgpu::TextureView,
    // Pass 2 Final RGBA8 output target + readback
    post_u_buf: wgpu::Buffer,
    post_bgl: wgpu::BindGroupLayout,
    clamp_sampler: wgpu::Sampler,
    post_bg: wgpu::BindGroup,
    final_tex: wgpu::Texture,
    final_view: wgpu::TextureView,
    readback_buf: wgpu::Buffer,
    padded_bpr: u32,
    unpadded_bpr: u32,
}

fn create_rgba_texture_bg(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::BindGroup {
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("mesh-base-tex"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        rgba,
    );
    let view = tex.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tex-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn build_wireframe_indices(indices: &[u32]) -> Vec<u32> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for tri in indices.chunks_exact(3) {
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            if a == b {
                continue;
            }
            let key = if a < b { (a, b) } else { (b, a) };
            if seen.insert(key) {
                out.push(a);
                out.push(b);
            }
        }
    }
    out
}

fn post_uniforms(spec: &SceneSpec) -> PostUniforms {
    PostUniforms {
        ink_params: [
            1.0 / spec.width as f32,
            1.0 / spec.height as f32,
            if spec.post.ink_outline { 1.0 } else { 0.0 },
            spec.post.ink_threshold,
        ],
        ink_color_bloom: [
            spec.post.ink_color[0],
            spec.post.ink_color[1],
            spec.post.ink_color[2],
            if spec.post.bloom { 1.0 } else { 0.0 },
        ],
        tone_params: [
            spec.post.bloom_threshold,
            spec.post.bloom_strength,
            if spec.post.aces_tonemap { 1.0 } else { 0.0 },
            if spec.alpha { 1.0 } else { 0.0 },
        ],
    }
}


fn compute_object_model(obj: &ObjectSpec, t: f32, inst_idx: usize) -> Mat4 {
        let exp_t = (t - obj.explode_start_s).max(0.0);
        let exp = if obj.explode_offset.iter().any(|v| v.abs() > f32::EPSILON) {
            spring(
                exp_t,
                SpringConfig {
                    stiffness: 110.0,
                    damping: 15.0,
                    mass: 1.0,
                },
            )
        } else {
            0.0
        };

        let mut base_pos = Vec3::from(obj.pos) + Vec3::from(obj.explode_offset) * exp;
        if obj.instances > 1 {
            let side = (obj.instances as f32).sqrt().ceil() as i32;
            let gx = (inst_idx as i32 % side) - side / 2;
            let gz = (inst_idx as i32 / side) - side / 2;
            base_pos.x += gx as f32 * obj.instance_spacing;
            base_pos.z += gz as f32 * obj.instance_spacing;
        }
        if obj.hop_amp > 0.0 {
            let phase = t * obj.hop_freq + inst_idx as f32 * 0.45;
            base_pos.y += phase.sin().abs() * obj.hop_amp;
        }

        let rx = obj.rot_deg[0].to_radians();
        let ry = (obj.rot_deg[1] + obj.spin_y_deg_per_s * t).to_radians();
        let rz = obj.rot_deg[2].to_radians();
        Mat4::from_translation(base_pos)
            * Mat4::from_euler(EulerRot::YXZ, ry, rx, rz)
            * Mat4::from_scale(Vec3::splat(obj.scale))
    }
impl RustrenWgpuRenderer {
    pub fn new(spec: SceneSpec, base_dir: Option<&Path>) -> Result<Self, String> {
        spec.validate()?;
        let mut loaded_meshes = Vec::with_capacity(spec.objects.len());
        for obj in &spec.objects {
            let resolved_path = if Path::new(&obj.glb).is_absolute() {
                obj.glb.clone()
            } else if let Some(dir) = base_dir {
                dir.join(&obj.glb).to_string_lossy().to_string()
            } else {
                obj.glb.clone()
            };
            loaded_meshes.push(load_glb_mesh(&resolved_path, obj.auto_normalize)?);
        }
        Self::new_with_meshes(spec, loaded_meshes)
    }

    pub fn new_with_meshes(
        spec: SceneSpec,
        loaded_meshes: Vec<LoadedMesh>,
    ) -> Result<Self, String> {
        spec.validate()?;
        if loaded_meshes.len() != spec.objects.len() {
            return Err(format!(
                "Expected {} loaded mesh(es) for scene objects, got {}",
                spec.objects.len(),
                loaded_meshes.len()
            ));
        }

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| "No compatible wgpu adapter found".to_string())?;
        let raw_info = adapter.get_info();
        let adapter_info = AdapterSummary {
            name: raw_info.name,
            backend: format!("{:?}", raw_info.backend),
            device_type: format!("{:?}", raw_info.device_type),
        };

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("rustren-wgpu-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: Default::default(),
            },
            None,
        ))
        .map_err(|e| format!("Failed to create wgpu device: {}", e))?;

        let u_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("u-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tex-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear-sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clamp-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let white_tex_bg = create_rgba_texture_bg(
            &device,
            &queue,
            &tex_bgl,
            &linear_sampler,
            1,
            1,
            &[255, 255, 255, 255],
        );

        // Pass 1 Pipeline (HDR Rgba16Float Color + Rgba16Float Depth/Mask MRT)
        let main_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("main-wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/main.wgsl").into()),
        });
        let main_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("main-pl"),
            bind_group_layouts: &[&u_bgl, &tex_bgl],
            push_constant_ranges: &[],
        });

        let hdr_format = wgpu::TextureFormat::Rgba16Float;
        let depth_format = wgpu::TextureFormat::Depth32Float;
        let final_format = wgpu::TextureFormat::Rgba8Unorm;

        let main_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("main-pipeline"),
            layout: Some(&main_pl),
            vertex: wgpu::VertexState {
                module: &main_shader,
                entry_point: "vs_main",
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3,
                            1 => Float32x3,
                            2 => Float32x2,
                            3 => Float32x4,
                            4 => Float32x2
                        ],
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<InstanceRaw>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            5 => Float32x4,
                            6 => Float32x4,
                            7 => Float32x4,
                            8 => Float32x4,
                            9 => Float32x4
                        ],
                    },
                ],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &main_shader,
                entry_point: "fs_main",
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: hdr_format,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: hdr_format,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: if spec.cull_backface {
                    Some(wgpu::Face::Back)
                } else {
                    None
                },
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: spec.msaa,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview: None,
            cache: None,
        });

        let wireframe_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wireframe-pipeline"),
            layout: Some(&main_pl),
            vertex: wgpu::VertexState {
                module: &main_shader,
                entry_point: "vs_main",
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3,
                            1 => Float32x3,
                            2 => Float32x2,
                            3 => Float32x4,
                            4 => Float32x2
                        ],
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<InstanceRaw>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            5 => Float32x4,
                            6 => Float32x4,
                            7 => Float32x4,
                            8 => Float32x4,
                            9 => Float32x4
                        ],
                    },
                ],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &main_shader,
                entry_point: "fs_main",
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: hdr_format,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: hdr_format,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: spec.msaa,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview: None,
            cache: None,
        });

        // Pass 2 Post-Process Pipeline (Ink Outline + Bloom + ACES + Alpha)
        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post-wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
        });
        let post_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post-pl"),
            bind_group_layouts: &[&post_bgl],
            push_constant_ranges: &[],
        });
        let post_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post-pipeline"),
            layout: Some(&post_pl),
            vertex: wgpu::VertexState {
                module: &post_shader,
                entry_point: "vs_post",
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &post_shader,
                entry_point: "fs_post",
                targets: &[Some(wgpu::ColorTargetState {
                    format: final_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // Load all GLB objects
        let init_u = FrameUniforms {
            vp: Mat4::IDENTITY.to_cols_array_2d(),
            cam_pos: [0.0, 2.0, 5.0, 1.0],
            params: [0.0; 4],
            extra: [0.22, 0.65, 0.95, 0.0],
        };
        let mut objects = Vec::with_capacity(spec.objects.len());
        for (obj, loaded) in spec.objects.iter().zip(loaded_meshes) {
            let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&format!("vb-{}", obj.name)),
                contents: bytemuck::cast_slice(&loaded.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&format!("ib-{}", obj.name)),
                contents: bytemuck::cast_slice(&loaded.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            let wire_indices = if obj.wireframe {
                build_wireframe_indices(&loaded.indices)
            } else {
                Vec::new()
            };
            let (wireframe_ib, wireframe_index_count) = if wire_indices.is_empty() {
                (None, 0)
            } else {
                (
                    Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(&format!("wire-ib-{}", obj.name)),
                        contents: bytemuck::cast_slice(&wire_indices),
                        usage: wgpu::BufferUsages::INDEX,
                    })),
                    wire_indices.len() as u32,
                )
            };

            let inst_count = obj.instances.max(1) as usize;
            let inst_data = vec![
                InstanceRaw {
                    model: Mat4::IDENTITY.to_cols_array_2d(),
                    tint: obj.tint,
                };
                inst_count
            ];
            let inst_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("inst-{}", obj.name)),
                size: (inst_count * std::mem::size_of::<InstanceRaw>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let (tex_bg, has_texture) = if let Some(ref tex) = loaded.base_texture {
                (
                    create_rgba_texture_bg(
                        &device,
                        &queue,
                        &tex_bgl,
                        &linear_sampler,
                        tex.width,
                        tex.height,
                        &tex.rgba,
                    ),
                    true,
                )
            } else {
                (
                    create_rgba_texture_bg(
                        &device,
                        &queue,
                        &tex_bgl,
                        &linear_sampler,
                        1,
                        1,
                        &[255, 255, 255, 255],
                    ),
                    false,
                )
            };

            let u_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&format!("u-{}", obj.name)),
                contents: bytemuck::bytes_of(&init_u),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let u_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&format!("ubg-{}", obj.name)),
                layout: &u_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: u_buf.as_entire_binding(),
                }],
            });

            objects.push(GpuObject {
                local_min: loaded.local_min,
                local_max: loaded.local_max,
                vb,
                ib,
                index_count: loaded.indices.len() as u32,
                wireframe_ib,
                wireframe_index_count,
                inst_buf,
                inst_data,
                tex_bg,
                has_texture,
                u_buf,
                u_bg,
            });
        }

        // Studio Floor buffers
        let s = 12.0;
        let fy = spec.floor.y;
        let floor_verts = [
            Vertex {
                pos: [-s, fy, -s],
                normal: [0.0, 1.0, 0.0],
                uv: [0.0, 0.0],
                color: [1.0; 4],
                mat: [0.0, 0.8],
            },
            Vertex {
                pos: [s, fy, -s],
                normal: [0.0, 1.0, 0.0],
                uv: [1.0, 0.0],
                color: [1.0; 4],
                mat: [0.0, 0.8],
            },
            Vertex {
                pos: [s, fy, s],
                normal: [0.0, 1.0, 0.0],
                uv: [1.0, 1.0],
                color: [1.0; 4],
                mat: [0.0, 0.8],
            },
            Vertex {
                pos: [-s, fy, s],
                normal: [0.0, 1.0, 0.0],
                uv: [0.0, 1.0],
                color: [1.0; 4],
                mat: [0.0, 0.8],
            },
        ];
        let floor_indices: [u32; 6] = [0, 2, 1, 0, 3, 2];
        let floor_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("floor-vb"),
            contents: bytemuck::cast_slice(&floor_verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let floor_ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("floor-ib"),
            contents: bytemuck::cast_slice(&floor_indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let floor_inst_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("floor-inst"),
            contents: bytemuck::bytes_of(&InstanceRaw {
                model: Mat4::IDENTITY.to_cols_array_2d(),
                tint: [1.0; 4],
            }),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let floor_u_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("floor-u"),
            contents: bytemuck::bytes_of(&init_u),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let floor_u_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("floor-ubg"),
            layout: &u_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: floor_u_buf.as_entire_binding(),
            }],
        });

        // Allocate Pass 1 HDR MRT textures + optional MSAA textures
        let sz = wgpu::Extent3d {
            width: spec.width,
            height: spec.height,
            depth_or_array_layers: 1,
        };
        let scene_color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-color-hdr"),
            size: sz,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: hdr_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let scene_color_view = scene_color_tex.create_view(&Default::default());

        let scene_depth_mask_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-depth-mask"),
            size: sz,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: hdr_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let scene_depth_mask_view = scene_depth_mask_tex.create_view(&Default::default());

        let (msaa_color_view, msaa_depth_mask_view) = if spec.msaa > 1 {
            let mc = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("msaa-color"),
                size: sz,
                mip_level_count: 1,
                sample_count: spec.msaa,
                dimension: wgpu::TextureDimension::D2,
                format: hdr_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let md = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("msaa-depth-mask"),
                size: sz,
                mip_level_count: 1,
                sample_count: spec.msaa,
                dimension: wgpu::TextureDimension::D2,
                format: hdr_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            (
                Some(mc.create_view(&Default::default())),
                Some(md.create_view(&Default::default())),
            )
        } else {
            (None, None)
        };

        let hw_depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hw-depth"),
            size: sz,
            mip_level_count: 1,
            sample_count: spec.msaa,
            dimension: wgpu::TextureDimension::D2,
            format: depth_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let hw_depth_view = hw_depth_tex.create_view(&Default::default());

        // Pass 2 Post Uniforms + Final RGBA8 Output
        let post_u = post_uniforms(&spec);
        let post_u_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("post-u"),
            contents: bytemuck::bytes_of(&post_u),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let post_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-bg"),
            layout: &post_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: post_u_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&scene_color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&scene_depth_mask_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&clamp_sampler),
                },
            ],
        });

        let final_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("final-rgba8"),
            size: sz,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: final_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let final_view = final_tex.create_view(&Default::default());

        let unpadded_bpr = spec.width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded_bpr * spec.height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Ok(Self {
            spec,
            adapter_info,
            device,
            queue,
            main_pipeline,
            wireframe_pipeline,
            post_pipeline,
            objects,
            floor_vb,
            floor_ib,
            floor_inst_buf,
            floor_u_buf,
            floor_u_bg,
            white_tex_bg,
            msaa_color_view,
            msaa_depth_mask_view,
            scene_color_view,
            scene_depth_mask_view,
            hw_depth_view,
            post_u_buf,
            post_bgl,
            clamp_sampler,
            post_bg,
            final_tex,
            final_view,
            readback_buf,
            padded_bpr,
            unpadded_bpr,
        })
    }

    /// Reallocate render targets/readback buffers when the output resolution changes,
    /// reusing the compiled pipelines, shaders, and uploaded mesh buffers.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        if width == 0 || height == 0 {
            return Err(format!("Invalid resolution {}x{}", width, height));
        }
        if width == self.spec.width && height == self.spec.height {
            return Ok(());
        }
        let hdr_format = wgpu::TextureFormat::Rgba16Float;
        let depth_format = wgpu::TextureFormat::Depth32Float;
        let final_format = wgpu::TextureFormat::Rgba8Unorm;
        let sz = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let scene_color_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-color-hdr"),
            size: sz,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: hdr_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let scene_color_view = scene_color_tex.create_view(&Default::default());
        let scene_depth_mask_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-depth-mask"),
            size: sz,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: hdr_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let scene_depth_mask_view = scene_depth_mask_tex.create_view(&Default::default());

        let (msaa_color_view, msaa_depth_mask_view) = if self.spec.msaa > 1 {
            let mc = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("msaa-color"),
                size: sz,
                mip_level_count: 1,
                sample_count: self.spec.msaa,
                dimension: wgpu::TextureDimension::D2,
                format: hdr_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let md = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("msaa-depth-mask"),
                size: sz,
                mip_level_count: 1,
                sample_count: self.spec.msaa,
                dimension: wgpu::TextureDimension::D2,
                format: hdr_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            (
                Some(mc.create_view(&Default::default())),
                Some(md.create_view(&Default::default())),
            )
        } else {
            (None, None)
        };

        let hw_depth_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hw-depth"),
            size: sz,
            mip_level_count: 1,
            sample_count: self.spec.msaa,
            dimension: wgpu::TextureDimension::D2,
            format: depth_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let hw_depth_view = hw_depth_tex.create_view(&Default::default());

        let final_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("final-rgba8"),
            size: sz,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: final_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let final_view = final_tex.create_view(&Default::default());

        let post_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post-bg"),
            layout: &self.post_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.post_u_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&scene_color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&scene_depth_mask_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.clamp_sampler),
                },
            ],
        });

        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let readback_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded_bpr * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        self.spec.width = width;
        self.spec.height = height;
        self.msaa_color_view = msaa_color_view;
        self.msaa_depth_mask_view = msaa_depth_mask_view;
        self.scene_color_view = scene_color_view;
        self.scene_depth_mask_view = scene_depth_mask_view;
        self.hw_depth_view = hw_depth_view;
        self.post_bg = post_bg;
        self.final_tex = final_tex;
        self.final_view = final_view;
        self.readback_buf = readback_buf;
        self.padded_bpr = padded_bpr;
        self.unpadded_bpr = unpadded_bpr;
        Ok(())
    }

    pub fn camera_matrices(&self, t: f32) -> (Vec3, Mat4) {
        let cam = &self.spec.camera;
        let progress = (t / self.spec.duration.max(1e-4)).clamp(0.0, 1.0);
        let angle = (cam.start_angle_deg + cam.orbit_deg * progress).to_radians();
        let intro_scale = if cam.use_spring_intro {
            let s = spring(
                t,
                SpringConfig {
                    stiffness: 90.0,
                    damping: 14.0,
                    mass: 1.0,
                },
            );
            1.35 - 0.35 * s
        } else {
            1.0
        };
        let dist = cam.distance * intro_scale;
        let pos = Vec3::new(
            cam.target[0] + dist * angle.sin(),
            cam.height,
            cam.target[2] + dist * angle.cos(),
        );
        let view = Mat4::look_at_rh(pos, Vec3::from(cam.target), Vec3::Y);
        let proj = Mat4::perspective_rh(
            cam.fov_deg.to_radians(),
            self.spec.width as f32 / self.spec.height as f32,
            0.1,
            200.0,
        );
        (pos, proj * view)
    }



    /// Runs Layout QA bounding-box framing checks across sampled frames BEFORE rendering
    pub fn run_layout_qa(&self, sample_frames: &[u32]) -> SceneQaSummary {
        let mut samples: Vec<ObjectQaReport> = Vec::new();
        let mut issues: Vec<String> = Vec::new();

        for &frame in sample_frames {
            let t = frame as f32 / self.spec.fps as f32;
            let (_cam_pos, vp) = self.camera_matrices(t);
            for (obj, spec) in self.objects.iter().zip(&self.spec.objects) {
                let model = compute_object_model(spec, t, 0);
                let rep = evaluate_object_qa(
                    &spec.name,
                    frame,
                    t,
                    obj.local_min,
                    obj.local_max,
                    model,
                    vp,
                    self.spec.width,
                    self.spec.height,
                );
                if rep.status != QaStatus::Safe {
                    issues.push(format!(
                        "Frame {} (t={:.2}s): '{}' flagged {:?} (cov={:.1}%)",
                        frame, t, rep.name, rep.status, rep.viewport_coverage_pct
                    ));
                }
                samples.push(rep);
            }
        }

        SceneQaSummary {
            width: self.spec.width,
            height: self.spec.height,
            passed: issues.is_empty(),
            issues,
            samples,
        }
    }

    /// Renders a single deterministic RGBA8 frame directly into memory (ready for rustren 2D compositing!)
    pub fn render_frame_rgba(&mut self, t: f32) -> Vec<u8> {
        let mut out = vec![0u8; (self.unpadded_bpr * self.spec.height) as usize];
        self.render_frame_rgba_into(t, &mut out);
        out
    }

    /// Renders a frame into an existing RGBA8 buffer, reusing its allocation.
    pub fn render_frame_rgba_into(&mut self, t: f32, out: &mut Vec<u8>) {
        let (cam_pos, vp) = self.camera_matrices(t);
        let cel = self.spec.cel_blend_at(t);
        let post_u = post_uniforms(&self.spec);
        self.queue
            .write_buffer(&self.post_u_buf, 0, bytemuck::bytes_of(&post_u));

        // Update floor uniform
        if self.spec.floor.enabled {
            let fu = FrameUniforms {
                vp: vp.to_cols_array_2d(),
                cam_pos: [cam_pos.x, cam_pos.y, cam_pos.z, 1.0],
                params: [t, cel, 1.0, 0.0],
                extra: [
                    self.spec.floor.grid_color[0],
                    self.spec.floor.grid_color[1],
                    self.spec.floor.grid_color[2],
                    0.0,
                ],
            };
            self.queue
                .write_buffer(&self.floor_u_buf, 0, bytemuck::bytes_of(&fu));
        }

        // Update object uniforms & instance buffers
        for (obj, spec) in self.objects.iter_mut().zip(&self.spec.objects) {
            let inst_n = spec.instances.max(1) as usize;
            let tint = spec.tint;
            for k in 0..inst_n {
                let m = compute_object_model(spec, t, k);
                obj.inst_data[k] = InstanceRaw {
                    model: m.to_cols_array_2d(),
                    tint,
                };
            }
            self.queue.write_buffer(
                &obj.inst_buf,
                0,
                bytemuck::cast_slice(&obj.inst_data),
            );

            let ou = FrameUniforms {
                vp: vp.to_cols_array_2d(),
                cam_pos: [cam_pos.x, cam_pos.y, cam_pos.z, 1.0],
                params: [t, cel, 0.0, if obj.has_texture { 1.0 } else { 0.0 }],
                extra: [0.0, 0.0, 0.0, if spec.wireframe { 1.0 } else { 0.0 }],
            };
            self.queue
                .write_buffer(&obj.u_buf, 0, bytemuck::bytes_of(&ou));
        }

        let mut encoder = self.device.create_command_encoder(&Default::default());

        // --- PASS 1: 3D HDR + Depth/Mask MRT ---
        {
            let bg = if self.spec.alpha {
                wgpu::Color {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }
            } else {
                wgpu::Color {
                    r: self.spec.background[0] as f64,
                    g: self.spec.background[1] as f64,
                    b: self.spec.background[2] as f64,
                    a: 1.0,
                }
            };
            let dm_clear = wgpu::Color {
                r: 1.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };

            let (c_attach, d_attach) =
                if let (Some(mc), Some(md)) = (&self.msaa_color_view, &self.msaa_depth_mask_view)
                {
                    (
                        wgpu::RenderPassColorAttachment {
                            view: mc,
                            resolve_target: Some(&self.scene_color_view),
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(bg),
                                store: wgpu::StoreOp::Discard,
                            },
                        },
                        wgpu::RenderPassColorAttachment {
                            view: md,
                            resolve_target: Some(&self.scene_depth_mask_view),
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(dm_clear),
                                store: wgpu::StoreOp::Discard,
                            },
                        },
                    )
                } else {
                    (
                        wgpu::RenderPassColorAttachment {
                            view: &self.scene_color_view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(bg),
                                store: wgpu::StoreOp::Store,
                            },
                        },
                        wgpu::RenderPassColorAttachment {
                            view: &self.scene_depth_mask_view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(dm_clear),
                                store: wgpu::StoreOp::Store,
                            },
                        },
                    )
                };

            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pass1-3d"),
                color_attachments: &[Some(c_attach), Some(d_attach)],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.hw_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            rpass.set_pipeline(&self.main_pipeline);

            if self.spec.floor.enabled {
                rpass.set_bind_group(0, &self.floor_u_bg, &[]);
                rpass.set_bind_group(1, &self.white_tex_bg, &[]);
                rpass.set_vertex_buffer(0, self.floor_vb.slice(..));
                rpass.set_vertex_buffer(1, self.floor_inst_buf.slice(..));
                rpass.set_index_buffer(self.floor_ib.slice(..), wgpu::IndexFormat::Uint32);
                rpass.draw_indexed(0..6, 0, 0..1);
            }

            for (obj, spec) in self.objects.iter().zip(&self.spec.objects) {
                rpass.set_bind_group(0, &obj.u_bg, &[]);
                rpass.set_bind_group(1, &obj.tex_bg, &[]);
                rpass.set_vertex_buffer(0, obj.vb.slice(..));
                rpass.set_vertex_buffer(1, obj.inst_buf.slice(..));
                if spec.wireframe {
                    if let Some(ref wire_ib) = obj.wireframe_ib {
                        rpass.set_pipeline(&self.wireframe_pipeline);
                        rpass.set_index_buffer(wire_ib.slice(..), wgpu::IndexFormat::Uint32);
                        rpass.draw_indexed(
                            0..obj.wireframe_index_count,
                            0,
                            0..spec.instances.max(1),
                        );
                    }
                } else {
                    rpass.set_pipeline(&self.main_pipeline);
                    rpass.set_index_buffer(obj.ib.slice(..), wgpu::IndexFormat::Uint32);
                    rpass.draw_indexed(0..obj.index_count, 0, 0..spec.instances.max(1));
                }
            }
        }

        // --- PASS 2: GPU Depth-Discontinuity Ink Outline + Bright-Pass Bloom + ACES ---
        {
            let mut ppass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pass2-post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.final_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            ppass.set_pipeline(&self.post_pipeline);
            ppass.set_bind_group(0, &self.post_bg, &[]);
            ppass.draw(0..3, 0..1);
        }

        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture: &self.final_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &self.readback_buf,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_bpr),
                    rows_per_image: Some(self.spec.height),
                },
            },
            wgpu::Extent3d {
                width: self.spec.width,
                height: self.spec.height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = self.readback_buf.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();

        let needed = (self.unpadded_bpr * self.spec.height) as usize;
        if out.len() != needed {
            out.resize(needed, 0);
        }
        {
            let data = slice.get_mapped_range();
            if self.padded_bpr == self.unpadded_bpr {
                out.copy_from_slice(&data);
            } else {
                for row in 0..self.spec.height as usize {
                    let s = row * self.padded_bpr as usize;
                    let d = row * self.unpadded_bpr as usize;
                    out[d..d + self.unpadded_bpr as usize]
                        .copy_from_slice(&data[s..s + self.unpadded_bpr as usize]);
                }
            }
        }
        self.readback_buf.unmap();
    }

    /// Streams all frames to FFmpeg. MP4 output uses rustren's shared encoder
    /// (`FfmpegPipe`, including hardware H.264 probing); WebM output (including
    /// transparent VP9 alpha) uses a dedicated VP9 pipe.
    pub fn render_to_video(
        &mut self,
        output: &Path,
        crf: u8,
        preset: &str,
    ) -> anyhow::Result<(u32, f64)> {
        let total = self.spec.total_frames();
        let is_webm = output
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("webm"));
        let t0 = Instant::now();
        if is_webm {
            self.render_to_webm(output, total)?;
            return Ok((total, t0.elapsed().as_secs_f64()));
        }

        let width = self.spec.width;
        let height = self.spec.height;
        let even = width.is_multiple_of(2) && height.is_multiple_of(2);
        let mut pipe = FfmpegPipe::spawn(
            width,
            height,
            self.spec.fps,
            &[],
            None,
            output,
            crf,
            preset,
        )?;
        let mut rgba = Vec::new();
        let mut yuv = Vec::new();
        for f in 0..total {
            let t = f as f32 / self.spec.fps as f32;
            self.render_frame_rgba_into(t, &mut rgba);
            if even {
                crate::renderer::rgba_to_yuv420p_fast(&rgba, width, height, &mut yuv);
                pipe.write_frame(&yuv)?;
            } else {
                pipe.write_frame(&rgba)?;
            }
        }
        pipe.finish()?;
        Ok((total, t0.elapsed().as_secs_f64()))
    }

    fn render_to_webm(&mut self, output: &Path, total: u32) -> anyhow::Result<()> {
        let width = self.spec.width;
        let height = self.spec.height;
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &format!("{width}x{height}"),
            "-r",
            &self.spec.fps.to_string(),
            "-i",
            "-",
        ]);
        if self.spec.alpha {
            cmd.args([
                "-c:v",
                "libvpx-vp9",
                "-pix_fmt",
                "yuva420p",
                "-b:v",
                "0",
                "-crf",
                "28",
                "-deadline",
                "realtime",
                "-cpu-used",
                "6",
            ]);
        } else {
            cmd.args([
                "-c:v",
                "libvpx-vp9",
                "-pix_fmt",
                "yuv420p",
                "-b:v",
                "0",
                "-crf",
                "28",
                "-deadline",
                "realtime",
                "-cpu-used",
                "6",
            ]);
        }
        cmd.arg(output)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .with_context(|| "Failed to spawn ffmpeg. Is ffmpeg installed and in PATH?")?;
        let mut ff_in = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("Failed to open ffmpeg stdin"))?;

        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(3);
        let writer = thread::spawn(move || -> std::io::Result<()> {
            for frame in rx {
                ff_in.write_all(&frame)?;
            }
            Ok(())
        });

        let mut write_err: Option<anyhow::Error> = None;
        for f in 0..total {
            let t = f as f32 / self.spec.fps as f32;
            let rgba = self.render_frame_rgba(t);
            if tx.send(rgba).is_err() {
                write_err = Some(anyhow!("ffmpeg writer thread stopped early"));
                break;
            }
        }
        drop(tx);
        let writer_res = writer
            .join()
            .map_err(|_| anyhow!("ffmpeg writer thread panicked"))?;
        let output = child
            .wait_with_output()
            .context("Failed to wait for ffmpeg process")?;
        if let Some(e) = write_err {
            return Err(e);
        }
        writer_res.context("Failed to write frame to ffmpeg stdin")?;
        if !output.status.success() {
            return Err(anyhow!(
                "ffmpeg exited with non-zero status: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    }
}
