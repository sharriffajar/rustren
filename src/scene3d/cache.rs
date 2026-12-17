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
    pub tonemap: String,
    pub exposure_ev_bits: u32,
    pub env: String,
    pub camera_az_bits: u32,
    pub camera_el_bits: u32,
    pub camera_fill_bits: u32,
    pub frame_scene: bool,
    pub strict: bool,
    pub seed: u32,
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
            tonemap: format!("{:?}", opts.tonemap),
            exposure_ev_bits: opts.exposure_ev.to_bits(),
            env: env_key.to_string(),
            camera_az_bits: opts.camera_az.to_bits(),
            camera_el_bits: opts.camera_el.to_bits(),
            camera_fill_bits: opts.camera_fill.to_bits(),
            frame_scene: opts.frame_scene,
            strict: opts.strict,
            seed: opts.seed,
        }
    }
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
}
