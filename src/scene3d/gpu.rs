//! Optional native GPU 3D backend via the vendored `jolteon-gpu` crate
//! (Vulkan on Linux/Windows, Metal on macOS, stub on other OSes).
//!
//! A single lazy process-wide `GpuContext` + resident scene/BLAS/scratch cache is
//! protected by a `Mutex`. This avoids duplicating Vulkan devices, compiled pipelines,
//! textures, and BLASes across Rayon worker threads (1× VRAM instead of N× VRAM) while
//! keeping 100% cache hit rates across multi-frame animations. CPU-only and non-`gpu`
//! builds never initialize this runtime or touch a driver.

use jolteon_cpu::RenderOutput;
use jolteon_cpu::env::BakedEnv;
use jolteon_gpu::{
    GpuContext, GpuFastScratch, GpuUploadedScene, render_scene_gpu_rgba8_with_uploaded,
    render_scene_gpu_with_uploaded,
};
use jolteon_ir::{RenderConfig, Scene};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

const MAX_RESIDENT_GPU_SCENES: usize = 8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct GpuSceneSync {
    pub scene_id: u64,
    pub dynamic_objects: bool,
    pub topology_gen: u64,
    pub pose_gen: u64,
    pub material_gen: u64,
    pub env_gen: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GpuSyncReport {
    pub sync_ms: f64,
    pub sync_kind: &'static str,
    pub uploaded: bool,
    pub cache_hit: bool,
    pub tlas_rebuilt: bool,
    pub materials_updated: bool,
    pub env_updated: bool,
}

struct ResidentGpuScene {
    uploaded: GpuUploadedScene,
    dynamic_objects: bool,
    include_hulls: bool,
    lod_level: u8,
    topology_gen: u64,
    pose_gen: u64,
    material_gen: u64,
    env_gen: u64,
    last_used: u64,
}

struct GpuState {
    ctx: GpuContext,
    scenes: HashMap<u64, ResidentGpuScene>,
    fast_scratch: Option<GpuFastScratch>,
    tick: u64,
}

enum GpuSlot {
    Ready(GpuState),
    Failed(String),
}

static GPU_RUNTIME: LazyLock<Mutex<Option<GpuSlot>>> = LazyLock::new(|| Mutex::new(None));

fn with_gpu_state<T>(f: impl FnOnce(&mut GpuState) -> Result<T, String>) -> Result<T, String> {
    let mut guard = GPU_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        let next = match GpuContext::new() {
            Ok(ctx) => GpuSlot::Ready(GpuState {
                ctx,
                scenes: HashMap::new(),
                fast_scratch: None,
                tick: 0,
            }),
            Err(error) => GpuSlot::Failed(format!("GPU 3D backend unavailable: {error}")),
        };
        *guard = Some(next);
    }
    match guard.as_mut().expect("GPU runtime initialized") {
        GpuSlot::Ready(state) => f(state),
        GpuSlot::Failed(error) => Err(error.clone()),
    }
}

fn sync_resident_scene(
    state: &mut GpuState,
    scene: &Scene,
    env: &BakedEnv,
    cfg: &RenderConfig,
    sync: GpuSceneSync,
) -> Result<GpuSyncReport, String> {
    let t0 = Instant::now();
    state.tick = state.tick.wrapping_add(1);
    let tick = state.tick;

    let reusable = state.scenes.get(&sync.scene_id).is_some_and(|entry| {
        entry.topology_gen == sync.topology_gen
            && entry.dynamic_objects == sync.dynamic_objects
            && entry.include_hulls == cfg.include_collision_hulls
            && entry.lod_level == cfg.lod_level
            && (entry.pose_gen == sync.pose_gen || entry.dynamic_objects)
    });

    if reusable {
        let entry = state
            .scenes
            .get_mut(&sync.scene_id)
            .expect("verified resident scene");
        entry.last_used = tick;
        let mut kind = "hit";
        let mut tlas_rebuilt = false;
        let mut materials_updated = false;
        let mut env_updated = false;
        if entry.pose_gen != sync.pose_gen {
            entry.uploaded.update_instances(&state.ctx, scene)?;
            entry.pose_gen = sync.pose_gen;
            tlas_rebuilt = true;
            kind = "tlas";
        }
        if entry.material_gen != sync.material_gen {
            entry.uploaded.update_materials(&state.ctx, scene)?;
            entry.material_gen = sync.material_gen;
            materials_updated = true;
            if kind == "hit" {
                kind = "mat";
            }
        }
        if entry.env_gen != sync.env_gen {
            entry.uploaded.update_env(&state.ctx, scene, env)?;
            entry.env_gen = sync.env_gen;
            env_updated = true;
            if kind == "hit" {
                kind = "env";
            }
        }
        return Ok(GpuSyncReport {
            sync_ms: t0.elapsed().as_secs_f64() * 1000.0,
            sync_kind: kind,
            uploaded: false,
            cache_hit: true,
            tlas_rebuilt,
            materials_updated,
            env_updated,
        });
    }

    if state.scenes.len() >= MAX_RESIDENT_GPU_SCENES
        && !state.scenes.contains_key(&sync.scene_id)
        && let Some((&oldest_id, _)) = state.scenes.iter().min_by_key(|(_, e)| e.last_used)
    {
        state.scenes.remove(&oldest_id);
    }

    let uploaded = GpuUploadedScene::upload_scene_with_options(
        &state.ctx,
        scene,
        env,
        cfg.include_collision_hulls,
        cfg.lod_level,
        sync.dynamic_objects,
    )?;
    state.scenes.insert(
        sync.scene_id,
        ResidentGpuScene {
            uploaded,
            dynamic_objects: sync.dynamic_objects,
            include_hulls: cfg.include_collision_hulls,
            lod_level: cfg.lod_level,
            topology_gen: sync.topology_gen,
            pose_gen: sync.pose_gen,
            material_gen: sync.material_gen,
            env_gen: sync.env_gen,
            last_used: tick,
        },
    );
    Ok(GpuSyncReport {
        sync_ms: t0.elapsed().as_secs_f64() * 1000.0,
        sync_kind: "upload",
        uploaded: true,
        cache_hit: false,
        tlas_rebuilt: false,
        materials_updated: false,
        env_updated: false,
    })
}

pub(crate) fn probe_gpu() -> Result<(), String> {
    with_gpu_state(|state| {
        let _ = state.ctx.device_name();
        Ok(())
    })
}

pub(crate) fn device_name() -> Option<String> {
    with_gpu_state(|state| Ok(state.ctx.device_name().to_string())).ok()
}

pub(crate) fn gpu_tier() -> Option<jolteon_gpu::GpuTier> {
    with_gpu_state(|state| Ok(state.ctx.tier())).ok()
}

pub(crate) fn evict_scene(scene_id: u64) {
    let mut guard = GPU_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(GpuSlot::Ready(state)) = guard.as_mut() {
        state.scenes.remove(&scene_id);
        if state.scenes.is_empty() {
            state.fast_scratch = None;
        }
    }
}

pub(crate) fn trim_idle_scratch() {
    let mut guard = GPU_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(GpuSlot::Ready(state)) = guard.as_mut()
        && state.scenes.is_empty()
    {
        state.fast_scratch = None;
    }
}

pub(crate) fn render_scene_gpu_cached(
    scene: &Scene,
    env: &BakedEnv,
    cfg: &RenderConfig,
    sync: GpuSceneSync,
) -> Result<(RenderOutput, GpuSyncReport), String> {
    with_gpu_state(|state| {
        let report = sync_resident_scene(state, scene, env, cfg, sync)?;
        let entry = state
            .scenes
            .get(&sync.scene_id)
            .expect("resident scene just synchronized");
        let out = render_scene_gpu_with_uploaded(&state.ctx, &entry.uploaded, scene, cfg)?;
        Ok((out, report))
    })
}

pub(crate) fn render_scene_gpu_rgba8_cached(
    scene: &Scene,
    env: &BakedEnv,
    cfg: &RenderConfig,
    sync: GpuSceneSync,
) -> Result<(Vec<u8>, GpuSyncReport), String> {
    with_gpu_state(|state| {
        let report = sync_resident_scene(state, scene, env, cfg, sync)?;
        if state.fast_scratch.is_none() {
            state.fast_scratch = Some(GpuFastScratch::new(
                &state.ctx,
                cfg.width,
                cfg.height,
                cfg.taa_frames,
            )?);
        }
        let ctx = &state.ctx;
        let entry = state
            .scenes
            .get(&sync.scene_id)
            .expect("resident scene just synchronized");
        let scratch = state.fast_scratch.as_mut().expect("scratch initialized");
        let rgba8 =
            render_scene_gpu_rgba8_with_uploaded(ctx, &entry.uploaded, scratch, scene, cfg)?;
        Ok((rgba8, report))
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use jolteon_gpu::_linux_headless_icd::{
        collect_nvidia_egl_icd_candidates, format_nvidia_icd_manifest, should_attempt_auto_icd,
    };
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn linux_headless_nvidia_auto_icd_helpers_work_and_respect_overrides() {
        assert!(should_attempt_auto_icd(false, false, false, true));
        assert!(!should_attempt_auto_icd(true, false, false, true));
        assert!(!should_attempt_auto_icd(false, true, false, true));
        assert!(!should_attempt_auto_icd(false, false, true, true));
        assert!(!should_attempt_auto_icd(false, false, false, false));

        let manifest =
            format_nvidia_icd_manifest(Path::new("/usr/lib64-nvidia/libEGL_nvidia.so.0"))
                .expect("standard headless path should produce ICD JSON");
        let parsed: serde_json::Value =
            serde_json::from_str(&manifest).expect("synthesized ICD manifest must be valid JSON");
        assert_eq!(parsed["file_format_version"], "1.0.1");
        assert_eq!(
            parsed["ICD"]["library_path"],
            "/usr/lib64-nvidia/libEGL_nvidia.so.0"
        );
        assert_eq!(parsed["ICD"]["api_version"], "1.3.0");
        assert!(format_nvidia_icd_manifest(Path::new("")).is_none());
        assert!(
            format_nvidia_icd_manifest(Path::new("/tmp/bad\"path/libEGL_nvidia.so.0")).is_none()
        );

        let root =
            std::env::temp_dir().join(format!("rustren_icd_scan_test_{}", std::process::id()));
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
