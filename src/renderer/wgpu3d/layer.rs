use crate::renderer::mesh3d::Mesh;
use crate::renderer::wgpu3d::gltf_loader::{LoadedMesh, Vertex};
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
    width: u32,
    height: u32,
    vertex_count: usize,
    index_count: usize,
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

/// Render a `Mesh3d` layer's preloaded GLB mesh with the wgpu renderer into
/// `target` at `(x, y)` sized `width x height`. Returns `false` when the layer
/// should fall back to the CPU software rasterizer (e.g. tiny rect or no GPU).
#[allow(clippy::too_many_arguments)]
pub(crate) fn try_render_mesh3d(
    target: &mut Pixmap,
    mesh: &Mesh,
    src: &str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    fov: f32,
    color: &str,
    opacity: f32,
    rotate_x: f32,
    rotate_y: f32,
    rotate_z: f32,
) -> bool {
    if opacity <= 0.0 {
        return true;
    }
    let x0 = x as i32;
    let y0 = y as i32;
    let region_w = ((x + width) as i32 - x0).max(0) as u32;
    let region_h = ((y + height) as i32 - y0).max(0) as u32;
    if region_w < 64 || region_h < 64 {
        return false;
    }

    let tint = crate::animation::parse_rgba_u8(color)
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
        src: src.to_string(),
        width: region_w,
        height: region_h,
        vertex_count: mesh.vertices.len(),
        index_count: mesh.indices.len(),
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
            let Ok(entry) = build_entry(mesh, src, region_w, region_h, tint) else {
                return false;
            };
            let entry = Arc::new(Mutex::new(entry));
            cache.insert(key, entry.clone());
            entry
        }
    };

    let mut guard = entry.lock().unwrap_or_else(|e| e.into_inner());
    let safe_fov = if fov.is_finite() {
        fov.clamp(1.0, 179.0)
    } else {
        45.0
    };
    let half_fov = (safe_fov.to_radians() / 2.0).tan();
    let view_dist = (guard.radius * 1.15 / half_fov).max(0.5);

    {
        let spec = &mut guard.renderer.spec;
        spec.camera.fov_deg = safe_fov;
        spec.camera.distance = view_dist;
        let obj = &mut spec.objects[0];
        obj.rot_deg = [rotate_x, rotate_y, rotate_z];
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
        opacity,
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
    src: &str,
    width: u32,
    height: u32,
    tint: [f32; 4],
) -> Result<GpuMeshEntry, String> {
    let mut min_v = glam::Vec3::splat(f32::INFINITY);
    let mut max_v = glam::Vec3::splat(f32::NEG_INFINITY);
    let mut radius = 0.0_f32;
    for v in &mesh.vertices {
        min_v = min_v.min(v.position);
        max_v = max_v.max(v.position);
        radius = radius.max(v.position.length());
    }
    let radius = radius.max(0.001);

    let vertices = mesh
        .vertices
        .iter()
        .map(|v| Vertex {
            pos: v.position.to_array(),
            normal: v.normal.to_array(),
            uv: v.uv,
            color: [1.0; 4],
            mat: [0.0, 0.8],
        })
        .collect();
    let loaded = LoadedMesh {
        vertices,
        indices: mesh.indices.clone(),
        local_min: min_v,
        local_max: max_v,
        base_texture: None,
    };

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
            cel_blend: 0.0,
            cel_morph_window: None,
            ink_outline: false,
            ink_threshold: 0.0,
            ink_color: [0.0, 0.0, 0.0],
            bloom: false,
            bloom_threshold: 0.0,
            bloom_strength: 0.0,
            aces_tonemap: true,
        },
        objects: vec![ObjectSpec {
            name: src.to_string(),
            glb: src.to_string(),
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
        }],
    };

    let renderer = RustrenWgpuRenderer::new_with_meshes(spec, vec![loaded])?;
    Ok(GpuMeshEntry { renderer, radius })
}
