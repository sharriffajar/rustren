use crate::renderer::mesh3d::{Mesh, MeshTexture};
use crate::renderer::wgpu3d::gltf_loader::{LoadedMesh, LoadedTexture, Vertex};
use crate::renderer::wgpu3d::renderer::RustrenWgpuRenderer;
use crate::renderer::wgpu3d::scene::{
    CameraSpec, FloorSpec, ObjectSpec, PostSpec, SceneSpec,
};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use tiny_skia::{IntSize, Pixmap, PixmapPaint, Transform};

const MAX_GPU_MESH_CACHE_ENTRIES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct GpuMeshCacheKey {
    src: String,
    texture: Option<(String, u32, u32, usize)>,
    vertex_count: usize,
    index_count: usize,
    wireframe: bool,
}

struct GpuMeshEntry {
    renderer: RustrenWgpuRenderer,
    radius: f32,
}

static GPU_MESH_CACHE: LazyLock<Mutex<HashMap<GpuMeshCacheKey, Arc<Mutex<GpuMeshEntry>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn clear_cache() {
    GPU_MESH_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

pub(crate) struct GpuMeshLayerParams<'a> {
    pub src: &'a str,
    pub texture: Option<(&'a str, &'a MeshTexture)>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub fov: f32,
    pub color: &'a str,
    pub opacity: f32,
    pub rotate_x: f32,
    pub rotate_y: f32,
    pub rotate_z: f32,
    pub cel_blend: f32,
    pub ink_outline: bool,
    pub ink_threshold: f32,
    pub ink_color: &'a str,
    pub bloom: bool,
    pub bloom_threshold: f32,
    pub bloom_strength: f32,
    pub wireframe: bool,
}

/// Render a `Mesh3d` layer's preloaded GLB mesh with the wgpu renderer into
/// `target` at `(x, y)` sized `width x height`. Returns `false` when the layer
/// should fall back to the CPU software rasterizer (e.g. tiny rect or no GPU).
pub(crate) fn try_render_mesh3d(
    target: &mut Pixmap,
    mesh: &Mesh,
    params: &GpuMeshLayerParams<'_>,
) -> bool {
    if params.opacity <= 0.0 {
        return true;
    }
    let x0 = params.x as i32;
    let y0 = params.y as i32;
    let region_w = ((params.x + params.width) as i32 - x0).max(0) as u32;
    let region_h = ((params.y + params.height) as i32 - y0).max(0) as u32;
    if region_w < 64 || region_h < 64 {
        return false;
    }

    let tint = crate::animation::parse_rgba_u8(params.color)
        .map(|[r, g, b, a]| {
            [
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                a as f32 / 255.0,
            ]
        })
        .unwrap_or([0.22, 0.74, 0.97, 1.0]);

    let key = GpuMeshCacheKey {
        src: params.src.to_string(),
        texture: params
            .texture
            .map(|(path, tex)| (path.to_string(), tex.width, tex.height, tex.pixels.len())),
        vertex_count: mesh.vertices.len(),
        index_count: mesh.indices.len(),
        wireframe: params.wireframe,
    };

    let entry = {
        let mut cache = GPU_MESH_CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = cache.get(&key) {
            existing.clone()
        } else {
            if cache.len() >= MAX_GPU_MESH_CACHE_ENTRIES {
                cache.clear();
            }
            let Ok(entry) = build_entry(mesh, params, region_w, region_h, tint) else {
                return false;
            };
            let entry = Arc::new(Mutex::new(entry));
            cache.insert(key, entry.clone());
            entry
        }
    };

    let mut guard = entry.lock().unwrap_or_else(|e| e.into_inner());
    if (guard.renderer.spec.width != region_w || guard.renderer.spec.height != region_h)
        && guard.renderer.resize(region_w, region_h).is_err()
    {
        return false;
    }
    let safe_fov = if params.fov.is_finite() {
        params.fov.clamp(1.0, 179.0)
    } else {
        45.0
    };
    let half_fov = (safe_fov.to_radians() / 2.0).tan();
    let view_dist = (guard.radius * 1.15 / half_fov).max(0.5);
    let ink_color = crate::animation::parse_rgba_u8(params.ink_color)
        .map(|[r, g, b, _]| {
            [
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
            ]
        })
        .unwrap_or([0.03, 0.04, 0.08]);

    {
        let spec = &mut guard.renderer.spec;
        spec.camera.fov_deg = safe_fov;
        spec.camera.distance = view_dist;
        spec.post.cel_blend = params.cel_blend;
        spec.post.ink_outline = params.ink_outline;
        spec.post.ink_threshold = params.ink_threshold;
        spec.post.ink_color = ink_color;
        spec.post.bloom = params.bloom;
        spec.post.bloom_threshold = params.bloom_threshold;
        spec.post.bloom_strength = params.bloom_strength;
        spec.post.aces_tonemap = true;
        let obj = &mut spec.objects[0];
        obj.rot_deg = [params.rotate_x, params.rotate_y, params.rotate_z];
        obj.scale = 1.0;
        obj.pos = [0.0; 3];
        obj.tint = tint;
    }

    let mut rgba = guard.renderer.render_frame_rgba(0.0);
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
        px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
        px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
    }
    let Some(size) = IntSize::from_wh(region_w, region_h) else {
        return false;
    };
    let Some(source) = Pixmap::from_vec(rgba, size) else {
        return false;
    };
    let paint = PixmapPaint {
        opacity: params.opacity,
        ..Default::default()
    };
    target.draw_pixmap(
        x0,
        y0,
        source.as_ref(),
        &paint,
        Transform::identity(),
        None,
    );
    true
}

fn build_entry(
    mesh: &Mesh,
    params: &GpuMeshLayerParams<'_>,
    width: u32,
    height: u32,
    tint: [f32; 4],
) -> Result<GpuMeshEntry, String> {
    if params.wireframe && mesh.indices.len() < 3 {
        return Err("wireframe mesh has no triangles".to_string());
    }

    // Prefer re-importing the GLB through the wgpu loader so embedded materials
    // and textures survive; fall back to the preloaded CPU mesh otherwise.
    let mut loaded = mesh
        .source_path
        .as_deref()
        .and_then(|p| p.to_str())
        .and_then(|path| crate::renderer::wgpu3d::gltf_loader::load_glb_mesh_centered(path).ok())
        .unwrap_or_else(|| loaded_from_cpu_mesh(mesh));

    for v in &mut loaded.vertices {
        v.uv[1] = 1.0 - v.uv[1];
    }
    if let Some((_, tex)) = params.texture {
        loaded.base_texture = Some(LoadedTexture {
            width: tex.width,
            height: tex.height,
            rgba: tex.pixels.clone(),
        });
    }

    let mut radius = 0.0_f32;
    for v in &loaded.vertices {
        radius = radius.max(glam::Vec3::from(v.pos).length());
    }
    let radius = radius.max(0.001);

    let spec = SceneSpec {
        width,
        height,
        fps: 30,
        duration: 1.0,
        msaa: 4,
        alpha: true,
        background: [0.0, 0.0, 0.0, 0.0],
        cull_backface: true,
        floor: FloorSpec::default(),
        camera: CameraSpec {
            fov_deg: 45.0,
            target: [0.0, 0.0, 0.0],
            distance: 2.4,
            height: 0.0,
            start_angle_deg: 0.0,
            orbit_deg: 0.0,
            use_spring_intro: false,
        },
        post: PostSpec {
            cel_blend: params.cel_blend,
            cel_morph_window: None,
            ink_outline: params.ink_outline,
            ink_threshold: params.ink_threshold,
            ink_color: [0.03, 0.04, 0.08],
            bloom: params.bloom,
            bloom_threshold: params.bloom_threshold,
            bloom_strength: params.bloom_strength,
            aces_tonemap: true,
        },
        objects: vec![ObjectSpec {
            name: params.src.to_string(),
            glb: params.src.to_string(),
            pos: [0.0; 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
            auto_normalize: false,
            tint,
            explode_offset: [0.0; 3],
            explode_start_s: 0.0,
            spin_y_deg_per_s: 0.0,
            hop_amp: 0.0,
            hop_freq: 4.2,
            instances: 1,
            instance_spacing: 0.0,
            wireframe: params.wireframe,
        }],
    };

    let renderer = RustrenWgpuRenderer::new_with_meshes(spec, vec![loaded])?;
    Ok(GpuMeshEntry { renderer, radius })
}

fn loaded_from_cpu_mesh(mesh: &Mesh) -> LoadedMesh {
    let mut min_v = glam::Vec3::splat(f32::INFINITY);
    let mut max_v = glam::Vec3::splat(f32::NEG_INFINITY);
    let vertices = mesh
        .vertices
        .iter()
        .map(|v| {
            min_v = min_v.min(v.position);
            max_v = max_v.max(v.position);
            Vertex {
                pos: v.position.to_array(),
                normal: v.normal.to_array(),
                uv: v.uv,
                color: [1.0; 4],
                mat: [0.0, 0.8],
            }
        })
        .collect();
    LoadedMesh {
        vertices,
        indices: mesh.indices.clone(),
        local_min: min_v,
        local_max: max_v,
        base_texture: None,
    }
}

