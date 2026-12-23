use super::Scene3dOptions;
use super::bridge::Scene3dBridge;
use jolteon_ir::RenderEngineKind;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

const MAX_SCENE3D_CACHE_ENTRIES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Scene3dCacheKey {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub transparent: bool,
    pub engine: u8,
    pub spp: u32,
    pub taa_frames: u32,
    pub csm_cascades: u32,
    pub rt_render_scale_bits: u32,
    pub tonemap: String,
    pub exposure_ev_bits: u32,
    pub env: String,
    pub camera_az_bits: u32,
    pub camera_el_bits: u32,
    pub camera_fill_bits: u32,
    pub camera_fov_bits: u32,
    pub camera_dist_bits: Option<u32>,
    pub camera_target_bits: Option<[u32; 3]>,
    pub frame_scene: bool,
    pub strict: bool,
    pub seed: u32,
    pub extra_hash: u64,
}

impl Scene3dCacheKey {
    pub fn new(path: &Path, env_key: &str, opts: &Scene3dOptions) -> Self {
        let engine = match opts.engine {
            RenderEngineKind::Fast => 0,
            RenderEngineKind::Realtime => 1,
            RenderEngineKind::Path => 2,
        };
        Self {
            path: path.to_path_buf(),
            width: opts.width,
            height: opts.height,
            transparent: opts.transparent,
            engine,
            spp: opts.spp,
            taa_frames: opts.taa_frames,
            csm_cascades: opts.csm_cascades.unwrap_or(3).clamp(1, 4),
            rt_render_scale_bits: opts
                .rt_render_scale
                .unwrap_or(1.0)
                .clamp(0.5, 1.0)
                .to_bits(),
            tonemap: format!("{:?}", opts.tonemap),
            exposure_ev_bits: opts.exposure_ev.to_bits(),
            env: env_key.to_string(),
            camera_az_bits: opts.camera_az.to_bits(),
            camera_el_bits: opts.camera_el.to_bits(),
            camera_fill_bits: opts.camera_fill.to_bits(),
            camera_fov_bits: opts.camera_fov.to_bits(),
            camera_dist_bits: opts.camera_dist.map(f32::to_bits),
            camera_target_bits: opts
                .camera_target
                .map(|t| [t[0].to_bits(), t[1].to_bits(), t[2].to_bits()]),
            frame_scene: opts.frame_scene,
            strict: opts.strict,
            seed: opts.seed,
            extra_hash: options_extra_hash(opts),
        }
    }
}

fn hash_f32(h: &mut std::collections::hash_map::DefaultHasher, v: f32) {
    use std::hash::Hash;
    v.to_bits().hash(h);
}

fn hash_str(h: &mut std::collections::hash_map::DefaultHasher, s: &str) {
    use std::hash::Hash;
    s.hash(h);
}

fn hash_opt3(h: &mut std::collections::hash_map::DefaultHasher, v: Option<[f32; 3]>) {
    use std::hash::Hash;
    v.is_some().hash(h);
    if let Some(v) = v {
        for c in v {
            hash_f32(h, c);
        }
    }
}

fn options_extra_hash(opts: &Scene3dOptions) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    hash_str(&mut h, opts.backend.as_str());
    hash_str(&mut h, &opts.studio_preset);
    hash_opt3(&mut h, opts.cyclorama_color);
    if let Some(v) = opts.cyclorama_roughness {
        hash_f32(&mut h, v);
    } else {
        0u8.hash(&mut h);
    }
    if let Some(v) = opts.cyclorama_metallic {
        hash_f32(&mut h, v);
    } else {
        0u8.hash(&mut h);
    }
    if let Some(v) = opts.key_intensity {
        hash_f32(&mut h, v);
    } else {
        0u8.hash(&mut h);
    }
    if let Some(v) = opts.rim_intensity {
        hash_f32(&mut h, v);
    } else {
        0u8.hash(&mut h);
    }
    hash_opt3(&mut h, opts.key_color);
    hash_opt3(&mut h, opts.rim_color);
    for spec in &opts.node_transforms {
        hash_str(&mut h, &spec.node);
        hash_opt3(&mut h, spec.translation);
        hash_opt3(&mut h, spec.rotation);
        hash_opt3(&mut h, spec.scale);
        for k in &spec.keyframes {
            hash_f32(&mut h, k.time);
            hash_opt3(&mut h, k.translation);
            hash_opt3(&mut h, k.rotation);
            hash_opt3(&mut h, k.scale);
            (k.easing as u8).hash(&mut h);
        }
    }
    for spec in &opts.node_visible {
        hash_str(&mut h, &spec.node);
        spec.visible.hash(&mut h);
        for k in &spec.keyframes {
            hash_f32(&mut h, k.time);
            k.visible.hash(&mut h);
        }
    }
    for spec in &opts.node_emissive {
        hash_str(&mut h, &spec.node);
        hash_str(&mut h, spec.color.as_deref().unwrap_or(""));
        if let Some(v) = spec.intensity {
            hash_f32(&mut h, v);
        } else {
            0u8.hash(&mut h);
        }
        for k in &spec.keyframes {
            hash_f32(&mut h, k.time);
            hash_str(&mut h, k.color.as_deref().unwrap_or(""));
            if let Some(v) = k.intensity {
                hash_f32(&mut h, v);
            } else {
                0u8.hash(&mut h);
            }
            (k.easing as u8).hash(&mut h);
        }
    }
    h.finish()
}

static CACHE: LazyLock<Mutex<HashMap<Scene3dCacheKey, Arc<Mutex<Scene3dBridge>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn load_or_get(
    key: Scene3dCacheKey,
    path: &Path,
    opts: Scene3dOptions,
) -> Result<Arc<Mutex<Scene3dBridge>>, String> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = cache.get(&key) {
        return Ok(entry.clone());
    }
    if cache.len() >= MAX_SCENE3D_CACHE_ENTRIES {
        cache.clear();
    }
    let bridge = Scene3dBridge::load(path, opts)?;
    let entry = Arc::new(Mutex::new(bridge));
    cache.insert(key, entry.clone());
    Ok(entry)
}

pub fn clear_cache() {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    #[cfg(feature = "gpu")]
    super::gpu::trim_idle_scratch();
}
