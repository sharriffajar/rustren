//! Stateful Jolteon CPU renderer bridge.
//!
//! Keeps the loaded `jolteon_ir::Scene`, evaluates glTF TRS animations per
//! timestamp, renders RGBA frames into rustren's compositor, and reuses the
//! scene BVH/IBL across frames when only the camera moves.

use super::gltf_anim::GltfAnimator;
use jolteon_bvh::SceneBvh;
use jolteon_cpu::env::BakedEnv;
use jolteon_cpu::loaders::load_scene_path;
use jolteon_cpu::oracle::RenderAudit;
use jolteon_cpu::realtime::TemporalHistory;
use jolteon_ir::{
    EnvConfig, EnvPreset, Light, RenderConfig, RenderEngineKind, Scene, ToneMapper,
    Vec3, kelvin_to_rgb,
};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Scene3dOptions {
    pub width: u32,
    pub height: u32,
    /// Preserve transparent background pixels as RGBA alpha for 2D compositing.
    pub transparent: bool,
    pub engine: RenderEngineKind,
    pub spp: u32,
    pub taa_frames: u32,
    pub tonemap: ToneMapper,
    pub exposure_ev: f32,
    pub env: EnvConfig,
    pub add_studio_lights: bool,
    pub camera_az: f32,
    pub camera_el: f32,
    pub camera_fill: f32,
    pub camera_fov: f32,
    /// Override an embedded glTF camera with automatic hero framing.
    pub frame_scene: bool,
    /// Run Jolteon's 9-invariant `--strict` render oracle and expose telemetry.
    pub strict: bool,
    pub seed: u32,
    pub studio_cyclorama: bool,
}

impl Default for Scene3dOptions {
    fn default() -> Self {
        Self {
            width: 640,
            height: 360,
            transparent: true,
            engine: RenderEngineKind::Fast,
            spp: 16,
            taa_frames: 1,
            tonemap: ToneMapper::Agx,
            exposure_ev: 0.0,
            env: EnvConfig {
                preset: EnvPreset::Studio3Point,
                ..Default::default()
            },
            add_studio_lights: true,
            camera_az: 32.0,
            camera_el: 22.0,
            camera_fill: 0.72,
            camera_fov: 40.0,
            frame_scene: true,
            strict: true,
            seed: 42,
            studio_cyclorama: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Scene3dStageTimings {
    pub bvh_or_load_ms: f64,
    pub ibl_setup_ms: f64,
    pub render_pixels_ms: f64,
}

pub struct Scene3dFrame {
    /// Straight-alpha RGBA8 pixels in top-left row-major order.
    pub rgba8: Vec<u8>,
    #[allow(dead_code)]
    pub audit: RenderAudit,
    #[allow(dead_code)]
    pub summary: String,
    pub timings: Scene3dStageTimings,
}

pub struct Scene3dBridge {
    pub scene: Scene,
    pub config: RenderConfig,
    animator: Option<GltfAnimator>,
    bvh: Option<SceneBvh>,
    env: Option<BakedEnv>,
    history: TemporalHistory,
    geometry_dirty: bool,
    env_dirty: bool,
    pub bvh_rebuilds: u64,
    pub env_rebuilds: u64,
}

impl Scene3dBridge {
    pub fn load(path: &Path, opts: Scene3dOptions) -> Result<Self, String> {
        let alias = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("scene3d")
            .to_string();
        let mut scene = Scene::default();
        load_scene_path(&mut scene, path, &alias)?;
        scene.env = opts.env.clone();
        scene.camera.fov_y_deg = opts.camera_fov.clamp(10.0, 150.0);

        let cfg = RenderConfig {
            width: opts.width.max(1),
            height: opts.height.max(1),
            engine: opts.engine,
            spp: opts.spp.max(1),
            tonemap: opts.tonemap,
            exposure_ev: opts.exposure_ev,
            transparent_bg: opts.transparent,
            strict: opts.strict,
            taa_frames: opts.taa_frames.clamp(1, 32),
            seed: opts.seed,
            ..Default::default()
        };

        let animator = GltfAnimator::from_path(path).ok().filter(|a| {
            a.is_animated() && a.object_count() == scene.objects.len() && a.object_count() > 0
        });

        let mut bridge = Self {
            scene,
            config: cfg,
            animator,
            bvh: None,
            env: None,
            history: TemporalHistory::new(),
            geometry_dirty: true,
            env_dirty: true,
            bvh_rebuilds: 0,
            env_rebuilds: 0,
        };
        if opts.studio_cyclorama {
            bridge.add_studio_cyclorama();
        }
        if opts.add_studio_lights && bridge.scene.lights.is_empty() {
            bridge.add_default_studio_lights();
        }
        bridge.frame_camera(opts.camera_az, opts.camera_el, opts.camera_fill, opts.frame_scene);
        Ok(bridge)
    }

    fn add_studio_cyclorama(&mut self) {
        let b = self.scene.hero_bounds(
            self.config.include_collision_hulls,
            self.config.lod_level,
        );
        if !b.is_valid() {
            return;
        }
        let size = (b.extent().len() * 6.0).max(8.0);
        let mesh = jolteon_cpu::fixtures::make_studio_cyclorama("studio_cyclorama", size);
        let mesh_idx = self.scene.add_mesh(mesh);
        let mat_idx = self.scene.add_material(jolteon_ir::Material::from_pbr(
            "cyclorama",
            jolteon_ir::OpenPbrParams {
                base_color: [0.006, 0.008, 0.011],
                base_metalness: 0.0,
                specular_roughness: 0.91,
                specular_weight: 0.02,
                ..Default::default()
            },
        ));
        let c = b.center();
        let mut obj = jolteon_ir::SceneObject::new(0, "studio_cyclorama", mesh_idx);
        obj.set_transform(jolteon_ir::Mat4::from_translation(Vec3::new(
            c.x,
            c.y,
            b.min.z,
        )));
        obj.is_hero = false;
        obj.material_override = Some(mat_idx);
        obj.casts_shadow = false;
        self.scene.add_object(obj);
        self.geometry_dirty = true;
    }

    fn add_default_studio_lights(&mut self) {
        let b = self.scene.hero_bounds(
            self.config.include_collision_hulls,
            self.config.lod_level,
        );
        if !b.is_valid() {
            return;
        }
        let c = b.center();
        let dist = (b.extent().len() * 2.6).max(3.5);
        let key_pos = c + Vec3::new(0.48, -0.58, 0.86).normalize() * dist;
        let rim_pos = c + Vec3::new(0.64, 0.72, 0.48).normalize() * dist;
        self.scene.lights.push(Light::area_rect(
            "key_area_warm_5200k",
            key_pos,
            c,
            dist * 0.16,
            dist * 0.12,
            kelvin_to_rgb(5200.0),
            dist * dist * 48.0,
        ));
        self.scene.lights.push(Light::area_rect(
            "rim_area_cool_8200k",
            rim_pos,
            c,
            dist * 0.14,
            dist * 0.58,
            kelvin_to_rgb(8200.0),
            dist * dist * 105.0,
        ));
        self.geometry_dirty = true;
    }

    /// Frame the whole hero scene with the given orbit angles (does not rebuild BVH).
    pub fn frame_camera(&mut self, az_deg: f32, el_deg: f32, fill: f32, force: bool) {
        let b = self.scene.hero_bounds(
            self.config.include_collision_hulls,
            self.config.lod_level,
        );
        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        if force || !self.scene.camera_from_asset {
            self.scene.camera.frame_aabb(b, fill, az_deg, el_deg, aspect);
        }
    }

    pub fn render_at(&mut self, time_sec: f32) -> Result<Scene3dFrame, String> {
        let t_bvh = std::time::Instant::now();
        if let Some(anim) = &self.animator {
            let matrices = anim.object_world_matrices(time_sec);
            let mut changed = matrices.len() != self.scene.objects.len();
            for (obj, m) in self.scene.objects.iter_mut().zip(matrices) {
                if obj.transform != m {
                    obj.set_transform(m);
                    changed = true;
                }
            }
            if changed {
                self.geometry_dirty = true;
            }
        }

        let bvh_rebuilt = self.bvh.is_none() || self.geometry_dirty;
        if bvh_rebuilt {
            self.bvh = Some(SceneBvh::build(
                &self.scene,
                self.config.include_collision_hulls,
                self.config.lod_level,
            ));
            self.bvh_rebuilds += 1;
            self.geometry_dirty = false;
        }
        let bvh_ms = t_bvh.elapsed().as_secs_f64() * 1000.0;
        let t_ibl = std::time::Instant::now();
        let env_rebuilt = self.env.is_none() || self.env_dirty;
        if env_rebuilt {
            self.env = Some(BakedEnv::build(&self.scene.env));
            self.env_rebuilds += 1;
            self.env_dirty = false;
        }
        let ibl_ms = t_ibl.elapsed().as_secs_f64() * 1000.0;

        // Each output frame is an independent render; `taa_frames > 1` still
        // accumulates Halton subframes inside this call.
        self.history.reset();
        let bvh = self.bvh.as_ref().ok_or_else(|| "BVH unavailable".to_string())?;
        let env = self.env.as_ref().ok_or_else(|| "env unavailable".to_string())?;
        let t_render = std::time::Instant::now();
        let out = jolteon_cpu::render_scene_with_cache(
            &self.scene,
            bvh,
            env,
            &self.config,
            &mut self.history,
        );
        let render_ms = t_render.elapsed().as_secs_f64() * 1000.0;
        if std::env::var_os("RUSTREN_SCENE3D_PROFILE").is_some() {
            eprintln!(
                "[scene3d-profile-trace] t={time_sec:.3}s engine={:?} {}x{} spp={} bvh_rebuilds={} env_rebuilds={} bvh_or_load_ms={:.2} ibl_setup_ms={:.2} render_pixels_ms={:.2}",
                self.config.engine,
                self.config.width,
                self.config.height,
                self.config.spp,
                self.bvh_rebuilds,
                self.env_rebuilds,
                bvh_ms,
                ibl_ms,
                render_ms,
            );
        }
        Ok(Scene3dFrame {
            rgba8: out.rgba8,
            audit: out.audit,
            summary: out.summary,
            timings: Scene3dStageTimings {
                bvh_or_load_ms: bvh_ms,
                ibl_setup_ms: ibl_ms,
                render_pixels_ms: render_ms,
            },
        })
    }

    #[cfg(test)]
    pub fn animated(&self) -> bool {
        self.animator.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn cube_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mesh_cube.glb")
    }

    #[test]
    fn renders_transparent_rgba_and_reuses_bvh_for_camera_only_motion() {
        let opts = Scene3dOptions {
            width: 96,
            height: 64,
            transparent: true,
            engine: RenderEngineKind::Fast,
            spp: 4,
            strict: true,
            ..Default::default()
        };
        let mut bridge = Scene3dBridge::load(&cube_path(), opts).unwrap();
        let a = bridge.render_at(0.0).unwrap();
        assert_eq!(a.rgba8.len(), 96 * 64 * 4);
        assert!(a.rgba8.chunks_exact(4).any(|p| p[3] == 0), "transparent background expected");
        assert!(a.rgba8.chunks_exact(4).any(|p| p[3] > 0), "opaque cube expected");
        assert_eq!(a.audit.nan_count, 0);
        assert!(a.summary.contains("strict="));
        assert_eq!(bridge.bvh_rebuilds, 1);
        assert_eq!(bridge.env_rebuilds, 1);

        // Same pose + same camera: reuse both BVH and baked IBL.
        let b = bridge.render_at(0.0).unwrap();
        assert_eq!(bridge.bvh_rebuilds, 1);
        assert_eq!(bridge.env_rebuilds, 1);
        assert_eq!(a.rgba8, b.rgba8);

        // Camera-only motion: BVH and IBL stay cached.
        bridge.frame_camera(70.0, 35.0, 0.8, true);
        let c = bridge.render_at(0.0).unwrap();
        assert_eq!(bridge.bvh_rebuilds, 1);
        assert_eq!(bridge.env_rebuilds, 1);
        assert_ne!(a.rgba8, c.rgba8);
    }

    fn build_animated_triangle_glb() -> Vec<u8> {
        let mut bin = Vec::new();
        // 3 positions (36 B), 3 indices u16 (6 B padded to 8), times (8 B), translations (24 B)
        let pos = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        for p in pos {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let idx_off = bin.len();
        for i in [0u16, 1, 2] {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        let time_off = bin.len();
        for t in [0.0f32, 1.0] {
            bin.extend_from_slice(&t.to_le_bytes());
        }
        let trans_off = bin.len();
        for t in [[0.0f32, 0.0, 0.0], [2.0, 0.0, 0.0]] {
            for c in t {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let json = serde_json::json!({
            "asset": { "version": "2.0", "generator": "rustren-test" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "name": "tri", "mesh": 0 }],
            "meshes": [{
                "primitives": [{
                    "attributes": { "POSITION": 0 },
                    "indices": 1,
                    "mode": 4
                }]
            }],
            "animations": [{
                "channels": [{ "sampler": 0, "target": { "node": 0, "path": "translation" } }],
                "samplers": [{ "input": 2, "output": 3, "interpolation": "LINEAR" }]
            }],
            "buffers": [{ "byteLength": bin.len() }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36, "target": 34962 },
                { "buffer": 0, "byteOffset": idx_off, "byteLength": 6, "target": 34963 },
                { "buffer": 0, "byteOffset": time_off, "byteLength": 8 },
                { "buffer": 0, "byteOffset": trans_off, "byteLength": 24 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                  "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0] },
                { "bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR" },
                { "bufferView": 2, "componentType": 5126, "count": 2, "type": "SCALAR" },
                { "bufferView": 3, "componentType": 5126, "count": 2, "type": "VEC3" }
            ]
        });
        let json_bytes = serde_json::to_vec(&json).unwrap();
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        out.extend_from_slice(&(total_len as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn scene3d_layer_composites_transparent_rgba_over_background() {
        let glb = cube_path().display().to_string().replace('\\', "/");
        let scene_json = serde_json::json!({
            "canvas": { "width": 160, "height": 120, "fps": 30, "duration_secs": 1.0, "background": "#112233" },
            "layers": [{
                "type": "scene3d", "x": 0.0, "y": 0.0, "width": 160.0, "height": 120.0,
                "src": glb, "engine": "fast", "spp": 4, "strict": false, "transparent": true
            }]
        });
        let scene: crate::schema::Scene = serde_json::from_value(scene_json).unwrap();
        let cache = std::env::temp_dir().join(format!(
            "rustren_scene3d_cache_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&cache);
        let assets = crate::assets::AssetStore::load_for_scene_with_base(&scene, &cache, None)
            .expect("AssetStore must resolve scene3d source");
        assert!(assets.scene3d_paths.contains_key(&glb));
        crate::renderer::clear_extra_render_caches();

        let frame = crate::renderer::render_frame_at_time(&scene, &assets, 0.0).unwrap();
        assert_eq!(frame.len(), 160 * 120 * 4);
        let corner = &frame[0..4];
        assert_eq!(corner, &[0x11, 0x22, 0x33, 255], "transparent 3D pixels must keep 2D background visible");
        let differing = frame
            .chunks_exact(4)
            .filter(|p| *p != [0x11, 0x22, 0x33, 255])
            .count();
        assert!(differing > 100, "3D cube should be composited over background, got {differing} pixels");
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn validate_exposes_scene3d_strict_oracle_telemetry() {
        let glb = cube_path().display().to_string().replace('\\', "/");
        let scene_json = serde_json::json!({
            "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0, "background": "#112233" },
            "layers": [{
                "type": "scene3d", "x": 20.0, "y": 20.0, "width": 280.0, "height": 200.0,
                "src": glb, "engine": "fast", "spp": 4, "strict": true
            }]
        });
        let scene: crate::schema::Scene = serde_json::from_value(scene_json).unwrap();
        let audits = crate::scene3d::validate::validate_scene3d_layers(&scene, None);
        assert_eq!(audits.len(), 1);
        let a = &audits[0];
        assert_eq!(a.path, "layers[0]");
        assert!(a.nan_count == 0);
        assert!(a.summary.contains("strict="));
        assert!(a.clip_border_px <= 8, "hero should be framed inside safe border");
        assert!(!a.failures.iter().any(|f| f.contains("NaN") || f.contains("nan")));
    }

    #[test]
    fn evaluates_gltf_trs_animation_and_rebuilds_bvh_when_node_moves() {
        let glb = build_animated_triangle_glb();
        let tmp = std::env::temp_dir().join(format!(
            "rustren_scene3d_anim_{}.glb",
            std::process::id()
        ));
        fs::write(&tmp, &glb).unwrap();

        let anim = GltfAnimator::from_path(&tmp).unwrap();
        assert!(anim.is_animated());
        assert_eq!(anim.object_count(), 1);
        let m0 = anim.object_world_matrices(0.0);
        let m1 = anim.object_world_matrices(1.0);
        assert_ne!(m0[0], m1[0], "translation channel must change transform");

        let opts = Scene3dOptions {
            width: 96,
            height: 64,
            transparent: true,
            engine: RenderEngineKind::Fast,
            spp: 2,
            strict: false,
            ..Default::default()
        };
        let mut bridge = Scene3dBridge::load(&tmp, opts).unwrap();
        assert!(bridge.animated());
        let _ = bridge.render_at(0.0).unwrap();
        let rebuilds_after_first = bridge.bvh_rebuilds;
        // Same timestamp -> cached BVH reused.
        let _ = bridge.render_at(0.0).unwrap();
        assert_eq!(bridge.bvh_rebuilds, rebuilds_after_first);
        // Animated node moved -> BVH must rebuild.
        let _ = bridge.render_at(1.0).unwrap();
        assert_eq!(bridge.bvh_rebuilds, rebuilds_after_first + 1);
        let _ = fs::remove_file(&tmp);
    }
}
