//! Stateful Jolteon renderer bridge.
//!
//! Keeps the loaded `jolteon_ir::Scene`, evaluates glTF TRS animations per
//! timestamp, renders RGBA frames into rustren's compositor, and reuses the
//! CPU scene BVH/IBL across frames when only the camera moves. When the
//! optional native GPU backend is resolved, rendering dispatches through
//! `jolteon-gpu` instead.

use super::backend::{ResolvedScene3dBackend, Scene3dBackend};
use super::cache::{Scene3dCacheKey, load_or_get as load_or_get_scene3d};
use super::gltf_anim::{GltfAnimator, NodeDelta};
use crate::animation::{apply_easing, eval_property};
use crate::schema::{
    AnimProperty, Layer, LayerKind, NodeEmissiveSpec, NodeTransformSpec, NodeVisibleSpec,
    parse_hex_linear,
};
use jolteon_bvh::SceneBvh;
use jolteon_cpu::env::BakedEnv;
use jolteon_cpu::loaders::load_scene_path;
use jolteon_cpu::oracle::RenderAudit;
use jolteon_cpu::realtime::TemporalHistory;
use jolteon_ir::{
    EnvConfig, EnvPreset, Light, RenderConfig, RenderEngineKind, Scene, ToneMapper, Vec3,
    kelvin_to_rgb,
};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SCENE3D_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct Scene3dOptions {
    pub width: u32,
    pub height: u32,
    /// Preserve transparent background pixels as RGBA alpha for 2D compositing.
    pub transparent: bool,
    /// Render backend selection: `auto` resolves to CPU by default; with the
    /// optional `gpu` feature it probes the native GPU backend first.
    pub backend: Scene3dBackend,
    pub engine: RenderEngineKind,
    pub spp: u32,
    pub taa_frames: u32,
    pub csm_cascades: Option<u32>,
    pub rt_render_scale: Option<f32>,
    pub tonemap: ToneMapper,
    pub exposure_ev: f32,
    pub env: EnvConfig,
    pub add_studio_lights: bool,
    pub camera_az: f32,
    pub camera_el: f32,
    pub camera_fill: f32,
    pub camera_fov: f32,
    pub camera_dist: Option<f32>,
    pub camera_target: Option<[f32; 3]>,
    /// Override an embedded glTF camera with automatic hero framing.
    pub frame_scene: bool,
    /// Run Jolteon's 9-invariant `--strict` render oracle and expose telemetry.
    pub strict: bool,
    pub seed: u32,
    pub studio_cyclorama: bool,
    pub studio_preset: String,
    pub cyclorama_color: Option<[f32; 3]>,
    pub cyclorama_roughness: Option<f32>,
    pub cyclorama_metallic: Option<f32>,
    pub key_intensity: Option<f32>,
    pub rim_intensity: Option<f32>,
    pub key_color: Option<[f32; 3]>,
    pub rim_color: Option<[f32; 3]>,
    pub node_transforms: Vec<NodeTransformSpec>,
    pub node_visible: Vec<NodeVisibleSpec>,
    pub node_emissive: Vec<NodeEmissiveSpec>,
}

impl Default for Scene3dOptions {
    fn default() -> Self {
        Self {
            width: 640,
            height: 360,
            transparent: true,
            backend: Scene3dBackend::Auto,
            engine: RenderEngineKind::Fast,
            spp: 16,
            taa_frames: 1,
            csm_cascades: None,
            rt_render_scale: None,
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
            camera_dist: None,
            camera_target: None,
            frame_scene: true,
            strict: true,
            seed: 42,
            studio_cyclorama: false,
            studio_preset: "dark_studio".to_string(),
            cyclorama_color: None,
            cyclorama_roughness: None,
            cyclorama_metallic: None,
            key_intensity: None,
            rim_intensity: None,
            key_color: None,
            rim_color: None,
            node_transforms: Vec::new(),
            node_visible: Vec::new(),
            node_emissive: Vec::new(),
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
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    scene_id: u64,
    pub scene: Scene,
    pub config: RenderConfig,
    /// Backend actually selected after resolving the requested option.
    pub backend: ResolvedScene3dBackend,
    animator: Option<GltfAnimator>,
    bvh: Option<SceneBvh>,
    env: Option<BakedEnv>,
    history: TemporalHistory,
    geometry_dirty: bool,
    env_dirty: bool,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_topology_gen: u64,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_pose_gen: u64,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_material_gen: u64,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_env_gen: u64,
    studio: StudioConfig,
    node_transform_tracks: Vec<ResolvedTransformTrack>,
    node_visible_tracks: Vec<ResolvedVisibleTrack>,
    node_emissive_tracks: Vec<ResolvedEmissiveTrack>,
    pub bvh_rebuilds: u64,
    pub env_rebuilds: u64,
    #[cfg(feature = "gpu")]
    pub gpu_uploads: u64,
    #[cfg(feature = "gpu")]
    pub gpu_cache_hits: u64,
    #[cfg(feature = "gpu")]
    pub gpu_tlas_rebuilds: u64,
    #[cfg(feature = "gpu")]
    pub gpu_material_updates: u64,
    #[cfg(feature = "gpu")]
    pub gpu_env_updates: u64,
}

impl Drop for Scene3dBridge {
    fn drop(&mut self) {
        #[cfg(feature = "gpu")]
        super::gpu::evict_scene(self.scene_id);
    }
}

#[derive(Clone, Copy)]
struct StudioConfig {
    base_color: [f32; 3],
    roughness: f32,
    metallic: f32,
    specular_weight: f32,
    key_color: Vec3,
    rim_color: Vec3,
    key_intensity: f32,
    rim_intensity: f32,
}

impl StudioConfig {
    fn from_options(opts: &Scene3dOptions) -> Self {
        let (
            default_base,
            default_rough,
            default_metal,
            default_spec,
            key_k,
            rim_k,
            key_mul,
            rim_mul,
        ) = if opts.studio_preset == "clean_white" {
            (
                [0.62, 0.65, 0.70],
                0.88,
                0.0,
                0.08,
                5600.0,
                6500.0,
                1.0,
                0.85,
            )
        } else {
            (
                [0.006, 0.008, 0.011],
                0.91,
                0.0,
                0.02,
                5200.0,
                8200.0,
                1.0,
                1.0,
            )
        };
        Self {
            base_color: opts.cyclorama_color.unwrap_or(default_base),
            roughness: opts
                .cyclorama_roughness
                .unwrap_or(default_rough)
                .clamp(0.0, 1.0),
            metallic: opts
                .cyclorama_metallic
                .unwrap_or(default_metal)
                .clamp(0.0, 1.0),
            specular_weight: default_spec,
            key_color: opts
                .key_color
                .map(Vec3::from_array)
                .unwrap_or_else(|| kelvin_to_rgb(key_k)),
            rim_color: opts
                .rim_color
                .map(Vec3::from_array)
                .unwrap_or_else(|| kelvin_to_rgb(rim_k)),
            key_intensity: opts.key_intensity.unwrap_or(key_mul).max(0.0),
            rim_intensity: opts.rim_intensity.unwrap_or(rim_mul).max(0.0),
        }
    }
}

#[derive(Clone)]
struct ResolvedTransformTrack {
    node_idx: usize,
    spec: NodeTransformSpec,
}

#[derive(Clone)]
struct ResolvedVisibleTrack {
    spec: NodeVisibleSpec,
    object_indices: Vec<usize>,
}

#[derive(Clone)]
struct ResolvedEmissiveTrack {
    spec: NodeEmissiveSpec,
    bindings: Vec<(usize, usize)>,
}

#[derive(Clone, Copy, Default)]
struct TransformPose {
    translation: [f32; 3],
    rotation: [f32; 3],
    scale: [f32; 3],
}

#[derive(Clone, Copy)]
struct EmissivePose {
    color: [f32; 3],
    intensity: f32,
}

impl Scene3dBridge {
    pub fn load(path: &Path, opts: Scene3dOptions) -> Result<Self, String> {
        let backend = opts.backend.resolve()?;
        let alias = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("scene3d")
            .to_string();
        let mut scene = Scene::default();
        load_scene_path(&mut scene, path, &alias)?;
        scene.env = opts.env.clone();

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
            csm_cascades: opts.csm_cascades.unwrap_or(3).clamp(1, 4),
            rt_render_scale: opts.rt_render_scale.unwrap_or(1.0).clamp(0.5, 1.0),
            seed: opts.seed,
            ..Default::default()
        };

        let animator = GltfAnimator::from_path(path)
            .ok()
            .filter(|a| a.object_count() == scene.objects.len() && a.object_count() > 0);

        let mut node_transform_tracks = Vec::new();
        let mut node_visible_tracks = Vec::new();
        let mut node_emissive_tracks = Vec::new();
        if let Some(anim) = &animator {
            for spec in &opts.node_transforms {
                if let Some(node_idx) = anim.find_node(&spec.node) {
                    node_transform_tracks.push(ResolvedTransformTrack {
                        node_idx,
                        spec: spec.clone(),
                    });
                }
            }
            for spec in &opts.node_visible {
                if let Some(node_idx) = anim.find_node(&spec.node) {
                    node_visible_tracks.push(ResolvedVisibleTrack {
                        spec: spec.clone(),
                        object_indices: anim.descendant_object_indices(node_idx),
                    });
                }
            }
            for spec in &opts.node_emissive {
                if let Some(node_idx) = anim.find_node(&spec.node) {
                    let object_indices = anim.descendant_object_indices(node_idx);
                    let mut bindings = Vec::new();
                    for obj_idx in object_indices {
                        let Some(obj) = scene.objects.get(obj_idx) else {
                            continue;
                        };
                        let base_mat_idx = obj
                            .material_override
                            .or_else(|| {
                                scene
                                    .meshes
                                    .get(obj.mesh_idx)
                                    .and_then(|m| m.tri_materials.first().copied())
                            })
                            .unwrap_or(0) as usize;
                        let obj_name = obj.name.clone();
                        let mut mat = scene
                            .materials
                            .get(base_mat_idx)
                            .cloned()
                            .unwrap_or_default();
                        mat.name = format!("{}_emissive_{}", obj_name, spec.node);
                        let new_idx = scene.add_material(mat) as usize;
                        scene.objects[obj_idx].material_override = Some(new_idx as u32);
                        bindings.push((obj_idx, new_idx));
                    }
                    node_emissive_tracks.push(ResolvedEmissiveTrack {
                        spec: spec.clone(),
                        bindings,
                    });
                }
            }
        }

        let studio = StudioConfig::from_options(&opts);
        let mut bridge = Self {
            scene_id: NEXT_SCENE3D_ID.fetch_add(1, Ordering::Relaxed),
            scene,
            config: cfg,
            backend,
            animator,
            bvh: None,
            env: None,
            history: TemporalHistory::new(),
            geometry_dirty: true,
            env_dirty: true,
            gpu_topology_gen: 1,
            gpu_pose_gen: 0,
            gpu_material_gen: 0,
            gpu_env_gen: 0,
            studio,
            node_transform_tracks,
            node_visible_tracks,
            node_emissive_tracks,
            bvh_rebuilds: 0,
            env_rebuilds: 0,
            #[cfg(feature = "gpu")]
            gpu_uploads: 0,
            #[cfg(feature = "gpu")]
            gpu_cache_hits: 0,
            #[cfg(feature = "gpu")]
            gpu_tlas_rebuilds: 0,
            #[cfg(feature = "gpu")]
            gpu_material_updates: 0,
            #[cfg(feature = "gpu")]
            gpu_env_updates: 0,
        };
        bridge.set_camera(
            opts.camera_az,
            opts.camera_el,
            opts.camera_fill,
            opts.camera_fov,
            opts.camera_dist,
            opts.camera_target,
            opts.frame_scene,
        );
        let cyclorama = if opts.studio_cyclorama {
            bridge.add_studio_cyclorama()
        } else {
            None
        };
        if opts.add_studio_lights && bridge.scene.lights.is_empty() {
            bridge.add_default_studio_lights(cyclorama);
        }
        Ok(bridge)
    }

    fn add_studio_cyclorama(&mut self) -> Option<(f32, f32)> {
        let b = self
            .scene
            .hero_bounds(self.config.include_collision_hulls, self.config.lod_level);
        if !b.is_valid() {
            return None;
        }
        let extent_len = b.extent().len().max(0.01);
        let base_size = (extent_len * 6.0).max(8.0);
        let c = b.center();
        // Keep the camera comfortably inside the cyclorama even for narrow
        // portrait aspect ratios / telephoto FOVs where auto camera distance
        // exceeds the hero-relative default radius. Otherwise the camera sits
        // outside the inward-facing wall and renders a black occluded frame.
        let cam = self.scene.camera.pos;
        let radial_dist = ((cam.x - c.x).powi(2) + (cam.y - c.y).powi(2)).sqrt();
        let cam_height = (cam.z - b.min.z).max(0.0);
        let margin = (extent_len * 0.5).max(0.5);
        let size_for_radius = (radial_dist + margin) * 2.0;
        let prelim_outer_r = (base_size.max(size_for_radius)) * 0.5;
        let half_fov_y = (self.scene.camera.fov_y_deg * 0.5).to_radians();
        let cam_el = ((cam.z - self.scene.camera.target.z) / radial_dist.max(0.01)).atan();
        let top_ray_pitch = (half_fov_y - cam_el).clamp(0.0, 1.2);
        let top_ray_z = cam_height + (radial_dist + prelim_outer_r) * top_ray_pitch.tan() + margin;
        let size_for_wall = (cam_height + margin).max(top_ray_z) / 0.50;
        let size = base_size.max(size_for_radius).max(size_for_wall);
        let outer_r = (size * 0.5).max(1.0);
        let cove_r = outer_r * 0.40;
        let wall_top_z = (size * 0.50).max(cove_r + 0.5);
        let mesh = jolteon_cpu::fixtures::make_studio_cyclorama("studio_cyclorama", size);
        let mesh_idx = self.scene.add_mesh(mesh);
        let mat_idx = self.scene.add_material(jolteon_ir::Material::from_pbr(
            "cyclorama",
            jolteon_ir::OpenPbrParams {
                base_color: self.studio.base_color,
                base_metalness: self.studio.metallic,
                specular_roughness: self.studio.roughness,
                specular_weight: self.studio.specular_weight,
                ..Default::default()
            },
        ));
        let mut obj = jolteon_ir::SceneObject::new(0, "studio_cyclorama", mesh_idx);
        obj.set_transform(jolteon_ir::Mat4::from_translation(Vec3::new(
            c.x, c.y, b.min.z,
        )));
        obj.is_hero = false;
        obj.material_override = Some(mat_idx);
        obj.casts_shadow = false;
        self.scene.add_object(obj);
        self.geometry_dirty = true;
        Some((outer_r, wall_top_z))
    }

    fn add_default_studio_lights(&mut self, cyclorama: Option<(f32, f32)>) {
        let b = self
            .scene
            .hero_bounds(self.config.include_collision_hulls, self.config.lod_level);
        if !b.is_valid() {
            return;
        }
        let c = b.center();
        let base_dist = (b.extent().len() * 2.6).max(3.5);
        // When a portrait/telephoto cyclorama expands beyond the hero-relative light radius,
        // keep key/rim outside the `casts_shadow=false` bowl (power scales with dist^2 so hero
        // irradiance stays invariant) and add a centered overhead studio softbox so every 360°
        // wall azimuth stays smoothly illuminated with zero one-sided back-face black void.
        let dist = cyclorama.map_or(base_dist, |(outer_r, _)| base_dist.max(outer_r * 1.15));
        let key_pos = c + Vec3::new(0.48, -0.58, 0.86).normalize() * dist;
        let rim_pos = c + Vec3::new(0.64, 0.72, 0.48).normalize() * dist;
        self.scene.lights.push(Light::area_rect(
            "key_area_warm_5200k",
            key_pos,
            c,
            dist * 0.16,
            dist * 0.12,
            self.studio.key_color,
            dist * dist * 48.0 * self.studio.key_intensity,
        ));
        self.scene.lights.push(Light::area_rect(
            "rim_area_cool_8200k",
            rim_pos,
            c,
            dist * 0.14,
            dist * 0.58,
            self.studio.rim_color,
            dist * dist * 105.0 * self.studio.rim_intensity,
        ));
        if let Some((outer_r, wall_top_z)) = cyclorama {
            let overhead_z = (wall_top_z * 0.88).max(dist * 0.82);
            let fill_pos = Vec3::new(c.x, c.y, b.min.z + overhead_z);
            let fill_scale = ((self.studio.key_intensity + self.studio.rim_intensity) * 0.5)
                .clamp(0.4, 2.5);
            let mut overhead = Light::area_rect(
                "overhead_cyclorama_fill",
                fill_pos,
                c,
                outer_r * 0.38,
                outer_r * 0.38,
                Vec3::new(0.88, 0.93, 1.0),
                overhead_z * overhead_z * 14.0 * fill_scale,
            );
            overhead.feather = 0.65;
            self.scene.lights.push(overhead);
        }
        self.geometry_dirty = true;
    }

    /// Frame the whole hero scene with the given orbit angles (does not rebuild BVH).
    #[cfg(test)]
    pub fn frame_camera(&mut self, az_deg: f32, el_deg: f32, fill: f32, force: bool) {
        let fov = self.scene.camera.fov_y_deg;
        self.set_camera(az_deg, el_deg, fill, fov, None, None, force);
    }

    /// Animated/direct camera control: explicit target and distance override auto framing without
    /// touching BVH or IBL caches.
    #[allow(clippy::too_many_arguments)]
    pub fn set_camera(
        &mut self,
        az_deg: f32,
        el_deg: f32,
        fill: f32,
        fov_deg: f32,
        dist: Option<f32>,
        target: Option<[f32; 3]>,
        force: bool,
    ) {
        use std::f32::consts::PI;
        self.scene.camera.fov_y_deg = fov_deg.clamp(10.0, 150.0);
        let use_framing =
            force || !self.scene.camera_from_asset || dist.is_some() || target.is_some();
        if !use_framing {
            return;
        }
        let b = self
            .scene
            .hero_bounds(self.config.include_collision_hulls, self.config.lod_level);
        if !b.is_valid() {
            return;
        }
        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        let center = target.map(Vec3::from_array).unwrap_or_else(|| b.center());
        let radius = (b.extent().len() * 0.5).max(0.01);
        let az = az_deg * (PI / 180.0);
        let el = el_deg * (PI / 180.0);
        let dir_from_target =
            Vec3::new(az.sin() * el.cos(), -az.cos() * el.cos(), el.sin()).normalize();
        let half_fov_y = (self.scene.camera.fov_y_deg * 0.5 * PI / 180.0).max(0.05);
        let half_fov_x = (half_fov_y.tan() * aspect.max(0.1)).atan();
        let min_half_fov = half_fov_y.min(half_fov_x);
        let fill_clamped = fill.clamp(0.15, 3.0);
        let auto_dist = radius / (min_half_fov.sin() * fill_clamped);
        let d = dist.unwrap_or(auto_dist).max(0.01);
        self.scene.camera.target = center;
        self.scene.camera.pos = center + dir_from_target * d;
        self.scene.camera.up = Vec3::Z;
        self.scene.camera.focus_distance = d;
    }

    fn advance_to_time(&mut self, time_sec: f32) -> (bool, bool, bool) {
        let mut pose_changed = false;
        let mut visibility_changed = false;
        let mut emissive_changed = false;
        if let Some(anim) = &self.animator {
            let deltas: Vec<(usize, NodeDelta)> = self
                .node_transform_tracks
                .iter()
                .map(|track| {
                    let pose = eval_transform_pose(&track.spec, time_sec);
                    (
                        track.node_idx,
                        NodeDelta {
                            translation: Vec3::from_array(pose.translation),
                            rotation_deg: Vec3::from_array(pose.rotation),
                            scale: Vec3::from_array(pose.scale),
                        },
                    )
                })
                .collect();
            if anim.is_animated() || !deltas.is_empty() {
                let matrices = anim.object_world_matrices_with_deltas(time_sec, &deltas);
                let mut changed = matrices.len() != self.scene.objects.len();
                for (obj, m) in self.scene.objects.iter_mut().zip(matrices) {
                    if obj.transform != m {
                        obj.set_transform(m);
                        changed = true;
                    }
                }
                if changed {
                    pose_changed = true;
                }
            }
        }
        for track in &self.node_visible_tracks {
            let visible = eval_visible(&track.spec, time_sec);
            for &obj_idx in &track.object_indices {
                if let Some(obj) = self.scene.objects.get_mut(obj_idx)
                    && obj.visible != visible
                {
                    obj.visible = visible;
                    visibility_changed = true;
                }
            }
        }
        for track in &self.node_emissive_tracks {
            let pose = eval_emissive(&track.spec, time_sec);
            for &(_, mat_idx) in &track.bindings {
                if let Some(mat) = self.scene.materials.get_mut(mat_idx)
                    && (mat.pbr.emission_color != pose.color
                        || mat.pbr.emission_luminance != pose.intensity)
                {
                    mat.pbr.emission_color = pose.color;
                    mat.pbr.emission_luminance = pose.intensity;
                    mat.pbr.recompute_flags();
                    emissive_changed = true;
                }
            }
        }
        if pose_changed || visibility_changed {
            self.gpu_pose_gen = self.gpu_pose_gen.wrapping_add(1);
        }
        if emissive_changed {
            self.gpu_material_gen = self.gpu_material_gen.wrapping_add(1);
        }
        (pose_changed, visibility_changed, emissive_changed)
    }

    #[cfg(feature = "gpu")]
    fn has_dynamic_gpu_objects(&self) -> bool {
        self.animator.as_ref().is_some_and(|a| a.is_animated())
            || !self.node_transform_tracks.is_empty()
            || !self.node_visible_tracks.is_empty()
    }

    fn ensure_baked_env(&mut self) -> f64 {
        let t_ibl = std::time::Instant::now();
        if self.env.is_none() || self.env_dirty {
            self.env = Some(BakedEnv::build(&self.scene.env));
            self.env_rebuilds += 1;
            self.gpu_env_gen = self.gpu_env_gen.wrapping_add(1);
            self.env_dirty = false;
        }
        t_ibl.elapsed().as_secs_f64() * 1000.0
    }

    /// Render just the straight-alpha RGBA8 frame on the GPU hot path (GPU tonemap, no AOV
    /// readback/audit/CPU postfx), falling back to `render_at` for CPU/Path/auto-exposure.
    #[cfg(feature = "gpu")]
    fn record_gpu_sync(&mut self, report: super::gpu::GpuSyncReport) {
        if report.uploaded {
            self.gpu_uploads += 1;
        }
        if report.cache_hit {
            self.gpu_cache_hits += 1;
        }
        if report.tlas_rebuilt {
            self.gpu_tlas_rebuilds += 1;
        }
        if report.materials_updated {
            self.gpu_material_updates += 1;
        }
        if report.env_updated {
            self.gpu_env_updates += 1;
        }
    }

    pub fn render_rgba8_at(
        &mut self,
        time_sec: f32,
    ) -> Result<(Vec<u8>, Scene3dStageTimings), String> {
        if self.backend == ResolvedScene3dBackend::Gpu
            && self.config.engine == RenderEngineKind::Fast
            && !self.config.auto_exposure
        {
            #[cfg(feature = "gpu")]
            {
                self.advance_to_time(time_sec);
                if self.geometry_dirty {
                    self.gpu_topology_gen = self.gpu_topology_gen.wrapping_add(1);
                    self.geometry_dirty = false;
                }
                let ibl_ms = self.ensure_baked_env();
                let sync = super::gpu::GpuSceneSync {
                    scene_id: self.scene_id,
                    dynamic_objects: self.has_dynamic_gpu_objects(),
                    topology_gen: self.gpu_topology_gen,
                    pose_gen: self.gpu_pose_gen,
                    material_gen: self.gpu_material_gen,
                    env_gen: self.gpu_env_gen,
                };
                let env = self.env.as_ref().expect("baked env initialized");
                let t_render = std::time::Instant::now();
                let (rgba8, report) =
                    super::gpu::render_scene_gpu_rgba8_cached(&self.scene, env, &self.config, sync)?;
                self.record_gpu_sync(report);
                let total_ms = t_render.elapsed().as_secs_f64() * 1000.0;
                let render_ms = (total_ms - report.sync_ms).max(0.0);
                if std::env::var_os("RUSTREN_SCENE3D_PROFILE").is_some() {
                    let device = super::gpu::device_name().unwrap_or_else(|| "unknown".into());
                    let tier = super::gpu::gpu_tier()
                        .map(|t| t.as_str())
                        .unwrap_or("unknown");
                    eprintln!(
                        "[scene3d-profile-trace] t={time_sec:.3}s backend=gpu({tier}:{device}) engine={:?} {}x{} spp={} gpu_sync={} bvh_or_load_ms={:.2} ibl_setup_ms={ibl_ms:.2} render_pixels_ms={render_ms:.2}",
                        self.config.engine,
                        self.config.width,
                        self.config.height,
                        self.config.spp,
                        report.sync_kind,
                        report.sync_ms,
                    );
                }
                return Ok((
                    rgba8,
                    Scene3dStageTimings {
                        bvh_or_load_ms: report.sync_ms,
                        ibl_setup_ms: ibl_ms,
                        render_pixels_ms: render_ms,
                    },
                ));
            }
            #[cfg(not(feature = "gpu"))]
            {
                return Err(super::backend::gpu_unavailable_message());
            }
        }
        let frame = self.render_at(time_sec)?;
        Ok((frame.rgba8, frame.timings))
    }

    pub fn render_at(&mut self, time_sec: f32) -> Result<Scene3dFrame, String> {
        let t_bvh = std::time::Instant::now();
        let (pose_changed, visibility_changed, _emissive_changed) = self.advance_to_time(time_sec);

        if self.backend == ResolvedScene3dBackend::Gpu {
            #[cfg(feature = "gpu")]
            {
                if self.geometry_dirty {
                    self.gpu_topology_gen = self.gpu_topology_gen.wrapping_add(1);
                    self.geometry_dirty = false;
                }
                let ibl_ms = self.ensure_baked_env();
                let sync = super::gpu::GpuSceneSync {
                    scene_id: self.scene_id,
                    dynamic_objects: self.has_dynamic_gpu_objects(),
                    topology_gen: self.gpu_topology_gen,
                    pose_gen: self.gpu_pose_gen,
                    material_gen: self.gpu_material_gen,
                    env_gen: self.gpu_env_gen,
                };
                let env = self.env.as_ref().expect("baked env initialized");
                let t_render = std::time::Instant::now();
                let (out, report) =
                    super::gpu::render_scene_gpu_cached(&self.scene, env, &self.config, sync)?;
                self.record_gpu_sync(report);
                let total_ms = t_render.elapsed().as_secs_f64() * 1000.0;
                let render_ms = (total_ms - report.sync_ms).max(0.0);
                if std::env::var_os("RUSTREN_SCENE3D_PROFILE").is_some() {
                    let device = super::gpu::device_name().unwrap_or_else(|| "unknown".into());
                    let tier = super::gpu::gpu_tier()
                        .map(|t| t.as_str())
                        .unwrap_or("unknown");
                    eprintln!(
                        "[scene3d-profile-trace] t={time_sec:.3}s backend=gpu({tier}:{device}) engine={:?} {}x{} spp={} gpu_sync={} bvh_or_load_ms={:.2} ibl_setup_ms={ibl_ms:.2} render_pixels_ms={render_ms:.2}",
                        self.config.engine,
                        self.config.width,
                        self.config.height,
                        self.config.spp,
                        report.sync_kind,
                        report.sync_ms,
                    );
                }
                return Ok(Scene3dFrame {
                    rgba8: out.rgba8,
                    audit: out.audit,
                    summary: out.summary,
                    timings: Scene3dStageTimings {
                        bvh_or_load_ms: report.sync_ms,
                        ibl_setup_ms: ibl_ms,
                        render_pixels_ms: render_ms,
                    },
                });
            }
            #[cfg(not(feature = "gpu"))]
            {
                return Err(super::backend::gpu_unavailable_message());
            }
        }

        let visibility_dynamic = !self.node_visible_tracks.is_empty();
        let bvh_rebuilt = self.bvh.is_none() || self.geometry_dirty;
        if bvh_rebuilt {
            self.bvh = Some(SceneBvh::build_filtered(
                &self.scene,
                self.config.include_collision_hulls,
                self.config.lod_level,
                visibility_dynamic,
            ));
            self.bvh_rebuilds += 1;
            self.geometry_dirty = false;
            if visibility_dynamic && let Some(bvh) = self.bvh.as_mut() {
                bvh.refit(&self.scene);
            }
        } else if (pose_changed || visibility_changed)
            && let Some(bvh) = self.bvh.as_mut()
        {
            bvh.refit(&self.scene);
        }
        let bvh_ms = t_bvh.elapsed().as_secs_f64() * 1000.0;
        let ibl_ms = self.ensure_baked_env();

        // Each output frame is an independent render; `taa_frames > 1` still
        // accumulates Halton subframes inside this call.
        self.history.reset();
        let bvh = self
            .bvh
            .as_ref()
            .ok_or_else(|| "BVH unavailable".to_string())?;
        let env = self
            .env
            .as_ref()
            .ok_or_else(|| "env unavailable".to_string())?;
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

    pub fn animated(&self) -> bool {
        self.animator.as_ref().is_some_and(|a| a.is_animated())
    }

    /// Project the posed hero AABB through the active camera into a normalized
    /// screen-space UV bbox `[u0, v0, u1, v1]` clamped to `[0, 1]`.
    pub fn subject_screen_bbox_at(&mut self, time_sec: f32) -> Option<[f32; 4]> {
        self.advance_to_time(time_sec);
        let bounds = self
            .scene
            .hero_bounds(self.config.include_collision_hulls, self.config.lod_level);
        if !bounds.is_valid() {
            return None;
        }
        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        let xs = [bounds.min.x, bounds.max.x];
        let ys = [bounds.min.y, bounds.max.y];
        let zs = [bounds.min.z, bounds.max.z];
        let (mut u_min, mut v_min) = (f32::INFINITY, f32::INFINITY);
        let (mut u_max, mut v_max) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut projected = 0usize;
        for &x in &xs {
            for &y in &ys {
                for &z in &zs {
                    if let Some((u, v, _)) =
                        self.scene.camera.project_point(Vec3::new(x, y, z), aspect)
                        && u.is_finite()
                        && v.is_finite()
                    {
                        u_min = u_min.min(u);
                        v_min = v_min.min(v);
                        u_max = u_max.max(u);
                        v_max = v_max.max(v);
                        projected += 1;
                    }
                }
            }
        }
        if projected == 0 {
            return None;
        }
        let u0 = u_min.clamp(0.0, 1.0);
        let v0 = v_min.clamp(0.0, 1.0);
        let u1 = u_max.clamp(0.0, 1.0);
        let v1 = v_max.clamp(0.0, 1.0);
        if u1 <= u0 || v1 <= v0 {
            return None;
        }
        Some([u0, v0, u1, v1])
    }
}

/// Load a `scene3d` layer's asset (through the shared bridge cache), apply its
/// animated camera at `time_sec`, and return the normalized subject UV bbox.
pub fn layer_subject_screen_uv(
    layer: &Layer,
    path: &Path,
    time_sec: f32,
    width: u32,
    height: u32,
) -> Result<Option<[f32; 4]>, String> {
    let LayerKind::Scene3d {
        transparent,
        engine,
        spp,
        taa_frames,
        csm_cascades,
        rt_render_scale,
        tonemap,
        exposure_ev,
        env,
        camera_az,
        camera_el,
        camera_fill,
        camera_fov,
        camera_dist,
        camera_target,
        frame_scene,
        strict,
        studio_cyclorama,
        studio_preset,
        cyclorama_color,
        cyclorama_roughness,
        cyclorama_metallic,
        key_intensity,
        rim_intensity,
        key_color,
        rim_color,
        node_transforms,
        node_visible,
        node_emissive,
        ..
    } = &layer.kind
    else {
        return Ok(None);
    };
    let engine_kind = match engine.as_str() {
        "realtime" | "rt" => jolteon_ir::RenderEngineKind::Realtime,
        "path" | "pt" | "cycles" => jolteon_ir::RenderEngineKind::Path,
        _ => jolteon_ir::RenderEngineKind::Fast,
    };
    let tone =
        jolteon_ir::ToneMapper::from_str_opt(tonemap).unwrap_or(jolteon_ir::ToneMapper::AgxPunchy);
    let env_preset = match env.as_str() {
        "studio_soft" => jolteon_ir::EnvPreset::StudioSoft,
        "product_dark_rim" => jolteon_ir::EnvPreset::ProductDarkRim,
        "arch_overcast" => jolteon_ir::EnvPreset::ArchOvercast,
        "clear_day_sky" => jolteon_ir::EnvPreset::ClearDaySky,
        "golden_hour_sky" => jolteon_ir::EnvPreset::GoldenHourSky,
        "sky" => jolteon_ir::EnvPreset::PhysicalSky {
            sun_elevation_deg: 38.0,
            sun_azimuth_deg: 40.0,
            air_density: 1.0,
            dust_density: 1.0,
            ozone_density: 1.0,
            altitude_m: 0.0,
        },
        _ => jolteon_ir::EnvPreset::Studio3Point,
    };
    let opts = Scene3dOptions {
        width: width.max(1),
        height: height.max(1),
        transparent: *transparent,
        backend: crate::scene3d::active_backend(),
        engine: engine_kind,
        spp: *spp,
        taa_frames: *taa_frames,
        csm_cascades: *csm_cascades,
        rt_render_scale: *rt_render_scale,
        tonemap: tone,
        exposure_ev: *exposure_ev,
        env: jolteon_ir::EnvConfig {
            preset: env_preset,
            ..Default::default()
        },
        add_studio_lights: true,
        camera_az: *camera_az,
        camera_el: *camera_el,
        camera_fill: *camera_fill,
        camera_fov: *camera_fov,
        camera_dist: *camera_dist,
        camera_target: *camera_target,
        frame_scene: *frame_scene,
        strict: *strict,
        seed: 42,
        studio_cyclorama: *studio_cyclorama,
        studio_preset: studio_preset.clone(),
        cyclorama_color: cyclorama_color.as_deref().and_then(parse_hex_linear),
        cyclorama_roughness: *cyclorama_roughness,
        cyclorama_metallic: *cyclorama_metallic,
        key_intensity: *key_intensity,
        rim_intensity: *rim_intensity,
        key_color: key_color.as_deref().and_then(parse_hex_linear),
        rim_color: rim_color.as_deref().and_then(parse_hex_linear),
        node_transforms: node_transforms.clone(),
        node_visible: node_visible.clone(),
        node_emissive: node_emissive.clone(),
    };
    let key = Scene3dCacheKey::new(path, env, &opts);
    let entry = load_or_get_scene3d(key, path, opts)?;
    let mut bridge = entry.lock().unwrap_or_else(|e| e.into_inner());
    let orbit_y = eval_property(
        &layer.animations,
        AnimProperty::RotateY,
        time_sec,
        layer.rotate_y,
    );
    let orbit_x = eval_property(
        &layer.animations,
        AnimProperty::RotateX,
        time_sec,
        layer.rotate_x,
    );
    let eff_az = eval_property(
        &layer.animations,
        AnimProperty::CameraAz,
        time_sec,
        *camera_az,
    ) + orbit_y;
    let eff_el = (eval_property(
        &layer.animations,
        AnimProperty::CameraEl,
        time_sec,
        *camera_el,
    ) + orbit_x)
        .clamp(-85.0, 85.0);
    let eff_fov = eval_property(
        &layer.animations,
        AnimProperty::CameraFov,
        time_sec,
        *camera_fov,
    );
    let has_dist = camera_dist.is_some()
        || layer
            .animations
            .iter()
            .any(|a| a.property == AnimProperty::CameraDist);
    let eff_dist = has_dist.then(|| {
        eval_property(
            &layer.animations,
            AnimProperty::CameraDist,
            time_sec,
            camera_dist.unwrap_or(0.0),
        )
    });
    let has_target = camera_target.is_some()
        || layer.animations.iter().any(|a| {
            matches!(
                a.property,
                AnimProperty::CameraTargetX
                    | AnimProperty::CameraTargetY
                    | AnimProperty::CameraTargetZ
            )
        });
    let target_base = camera_target.unwrap_or([0.0; 3]);
    let eff_target = has_target.then(|| {
        [
            eval_property(
                &layer.animations,
                AnimProperty::CameraTargetX,
                time_sec,
                target_base[0],
            ),
            eval_property(
                &layer.animations,
                AnimProperty::CameraTargetY,
                time_sec,
                target_base[1],
            ),
            eval_property(
                &layer.animations,
                AnimProperty::CameraTargetZ,
                time_sec,
                target_base[2],
            ),
        ]
    });
    bridge.set_camera(
        eff_az,
        eff_el,
        *camera_fill,
        eff_fov,
        eff_dist,
        eff_target,
        *frame_scene,
    );
    Ok(bridge.subject_screen_bbox_at(time_sec))
}

/// Map a normalized subject UV bbox into canvas pixels, clamped to the layer
/// rect intersected with the canvas rect.
pub fn map_uv_bbox_to_canvas(
    uv: [f32; 4],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    canvas_w: f32,
    canvas_h: f32,
) -> Option<[f32; 4]> {
    if !uv.iter().all(|v| v.is_finite())
        || w <= 0.0
        || h <= 0.0
        || canvas_w <= 0.0
        || canvas_h <= 0.0
    {
        return None;
    }
    let lx0 = x.max(0.0);
    let ly0 = y.max(0.0);
    let lx1 = (x + w).min(canvas_w);
    let ly1 = (y + h).min(canvas_h);
    if lx1 <= lx0 || ly1 <= ly0 {
        return None;
    }
    let bx0 = (x + uv[0].clamp(0.0, 1.0) * w).clamp(lx0, lx1);
    let by0 = (y + uv[1].clamp(0.0, 1.0) * h).clamp(ly0, ly1);
    let bx1 = (x + uv[2].clamp(0.0, 1.0) * w).clamp(lx0, lx1);
    let by1 = (y + uv[3].clamp(0.0, 1.0) * h).clamp(ly0, ly1);
    if bx1 <= bx0 || by1 <= by0 {
        return None;
    }
    Some([bx0, by0, bx1, by1])
}

fn transform_pose_from_key(
    spec: &NodeTransformSpec,
    kf: &crate::schema::NodeTransformKeyframe,
) -> TransformPose {
    TransformPose {
        translation: kf.translation.or(spec.translation).unwrap_or([0.0; 3]),
        rotation: kf.rotation.or(spec.rotation).unwrap_or([0.0; 3]),
        scale: kf.scale.or(spec.scale).unwrap_or([1.0; 3]),
    }
}

fn transform_pose_base(spec: &NodeTransformSpec) -> TransformPose {
    TransformPose {
        translation: spec.translation.unwrap_or([0.0; 3]),
        rotation: spec.rotation.unwrap_or([0.0; 3]),
        scale: spec.scale.unwrap_or([1.0; 3]),
    }
}

fn eval_transform_pose(spec: &NodeTransformSpec, time_sec: f32) -> TransformPose {
    let base = transform_pose_base(spec);
    let mut kfs: Vec<&crate::schema::NodeTransformKeyframe> = spec.keyframes.iter().collect();
    if kfs.is_empty() {
        return base;
    }
    kfs.sort_by(|a, b| a.time.total_cmp(&b.time));
    let pose_at = |kf: &crate::schema::NodeTransformKeyframe| transform_pose_from_key(spec, kf);
    if time_sec <= kfs[0].time {
        return pose_at(kfs[0]);
    }
    let last = *kfs.last().unwrap();
    if time_sec >= last.time {
        return pose_at(last);
    }
    for win in kfs.windows(2) {
        let (k0, k1) = (win[0], win[1]);
        if time_sec <= k1.time {
            let dt = (k1.time - k0.time).max(1e-8);
            let u = ((time_sec - k0.time) / dt).clamp(0.0, 1.0);
            let e = apply_easing(u, k1.easing);
            let p0 = pose_at(k0);
            let p1 = pose_at(k1);
            let lerp3 = |a: [f32; 3], b: [f32; 3]| {
                [
                    a[0] + (b[0] - a[0]) * e,
                    a[1] + (b[1] - a[1]) * e,
                    a[2] + (b[2] - a[2]) * e,
                ]
            };
            return TransformPose {
                translation: lerp3(p0.translation, p1.translation),
                rotation: lerp3(p0.rotation, p1.rotation),
                scale: lerp3(p0.scale, p1.scale),
            };
        }
    }
    pose_at(last)
}

fn eval_visible(spec: &NodeVisibleSpec, time_sec: f32) -> bool {
    let mut kfs: Vec<&crate::schema::NodeVisibleKeyframe> = spec.keyframes.iter().collect();
    if kfs.is_empty() {
        return spec.visible;
    }
    kfs.sort_by(|a, b| a.time.total_cmp(&b.time));
    if time_sec < kfs[0].time {
        return spec.visible;
    }
    for win in kfs.windows(2) {
        let (k0, k1) = (win[0], win[1]);
        if time_sec < k1.time {
            return k0.visible;
        }
    }
    kfs.last().unwrap().visible
}

fn emissive_base(spec: &NodeEmissiveSpec) -> EmissivePose {
    EmissivePose {
        color: spec
            .color
            .as_deref()
            .and_then(parse_hex_linear)
            .unwrap_or([1.0, 1.0, 1.0]),
        intensity: spec.intensity.unwrap_or(0.0),
    }
}

fn eval_emissive(spec: &NodeEmissiveSpec, time_sec: f32) -> EmissivePose {
    let base = emissive_base(spec);
    let mut kfs: Vec<&crate::schema::NodeEmissiveKeyframe> = spec.keyframes.iter().collect();
    if kfs.is_empty() {
        return base;
    }
    kfs.sort_by(|a, b| a.time.total_cmp(&b.time));
    let pose_at = |kf: &crate::schema::NodeEmissiveKeyframe| EmissivePose {
        color: kf
            .color
            .as_deref()
            .and_then(parse_hex_linear)
            .unwrap_or(base.color),
        intensity: kf.intensity.unwrap_or(base.intensity),
    };
    if time_sec <= kfs[0].time {
        return pose_at(kfs[0]);
    }
    let last = *kfs.last().unwrap();
    if time_sec >= last.time {
        return pose_at(last);
    }
    for win in kfs.windows(2) {
        let (k0, k1) = (win[0], win[1]);
        if time_sec <= k1.time {
            let dt = (k1.time - k0.time).max(1e-8);
            let u = ((time_sec - k0.time) / dt).clamp(0.0, 1.0);
            let e = apply_easing(u, k1.easing);
            let p0 = pose_at(k0);
            let p1 = pose_at(k1);
            return EmissivePose {
                color: [
                    p0.color[0] + (p1.color[0] - p0.color[0]) * e,
                    p0.color[1] + (p1.color[1] - p0.color[1]) * e,
                    p0.color[2] + (p1.color[2] - p0.color[2]) * e,
                ],
                intensity: p0.intensity + (p1.intensity - p0.intensity) * e,
            };
        }
    }
    pose_at(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn cube_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/mesh_cube.glb")
    }

    #[test]
    fn gpu_backend_selection_fails_with_actionable_error() {
        let opts = Scene3dOptions {
            backend: Scene3dBackend::Gpu,
            width: 64,
            height: 64,
            spp: 1,
            strict: false,
            ..Default::default()
        };
        match Scene3dBridge::load(&cube_path(), opts) {
            Ok(mut bridge) => {
                assert_eq!(bridge.backend, ResolvedScene3dBackend::Gpu);
                let frame = bridge.render_at(0.0).unwrap();
                assert_eq!(frame.rgba8.len(), 64 * 64 * 4);
                let summary = frame.summary.to_ascii_lowercase();
                assert!(
                    summary.contains("vulkan(") || summary.contains("metal("),
                    "GPU render summary should identify native backend, got: {}",
                    frame.summary
                );
            }
            Err(err) => {
                assert!(err.contains("--3d-backend cpu"));
                #[cfg(not(feature = "gpu"))]
                assert!(err.contains("GPU 3D backend is not enabled"));
                #[cfg(feature = "gpu")]
                assert!(err.contains("jolteon-gpu"));
            }
        }
    }

    #[test]
    fn renders_transparent_rgba_and_reuses_bvh_for_camera_only_motion() {
        let opts = Scene3dOptions {
            width: 96,
            height: 64,
            transparent: true,
            backend: Scene3dBackend::Cpu,
            engine: RenderEngineKind::Fast,
            spp: 4,
            strict: true,
            ..Default::default()
        };
        let mut bridge = Scene3dBridge::load(&cube_path(), opts).unwrap();
        let a = bridge.render_at(0.0).unwrap();
        assert_eq!(a.rgba8.len(), 96 * 64 * 4);
        assert!(
            a.rgba8.chunks_exact(4).any(|p| p[3] == 0),
            "transparent background expected"
        );
        assert!(
            a.rgba8.chunks_exact(4).any(|p| p[3] > 0),
            "opaque cube expected"
        );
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
        let cache =
            std::env::temp_dir().join(format!("rustren_scene3d_cache_{}", std::process::id()));
        let _ = fs::remove_dir_all(&cache);
        let assets = crate::assets::AssetStore::load_for_scene_with_base(&scene, &cache, None)
            .expect("AssetStore must resolve scene3d source");
        assert!(assets.scene3d_paths.contains_key(&glb));
        crate::renderer::clear_extra_render_caches();

        let frame = crate::renderer::render_frame_at_time(&scene, &assets, 0.0).unwrap();
        assert_eq!(frame.len(), 160 * 120 * 4);
        let corner = &frame[0..4];
        assert_eq!(
            corner,
            &[0x11, 0x22, 0x33, 255],
            "transparent 3D pixels must keep 2D background visible"
        );
        let differing = frame
            .chunks_exact(4)
            .filter(|p| *p != [0x11, 0x22, 0x33, 255])
            .count();
        assert!(
            differing > 100,
            "3D cube should be composited over background, got {differing} pixels"
        );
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
        assert_eq!(
            (a.width, a.height),
            (280, 200),
            "audit reports logical layer dimensions"
        );
        assert_eq!((a.probe_width, a.probe_height), (280, 200));
        let bbox = a
            .subject_screen_bbox
            .expect("strict telemetry must expose subject_screen_bbox");
        assert!(bbox.iter().all(|v| v.is_finite()), "bbox={bbox:?}");
        assert!(bbox[0] >= 20.0 - 0.01 && bbox[1] >= 20.0 - 0.01, "{bbox:?}");
        assert!(
            bbox[2] <= 300.0 + 0.01 && bbox[3] <= 220.0 + 0.01,
            "{bbox:?}"
        );
        assert!(a.nan_count == 0);
        assert!(a.summary.contains("strict="));
        assert!(
            a.clip_border_px <= 8,
            "hero should be framed inside safe border"
        );
        assert!(
            !a.failures
                .iter()
                .any(|f| f.contains("NaN") || f.contains("nan"))
        );
    }

    #[test]
    fn evaluates_gltf_trs_animation_and_rebuilds_bvh_when_node_moves() {
        let glb = build_animated_triangle_glb();
        let tmp =
            std::env::temp_dir().join(format!("rustren_scene3d_anim_{}.glb", std::process::id()));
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
            backend: Scene3dBackend::Cpu,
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
        // Animated node moved -> BVH topology is reused via refit (still built once).
        let f1 = bridge.render_at(1.0).unwrap();
        assert_eq!(bridge.bvh_rebuilds, rebuilds_after_first);
        assert_ne!(f1.rgba8.len(), 0);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn animates_node_transforms_visibility_and_emissive_without_rebuilding_bvh() {
        let glb = build_animated_triangle_glb();
        let tmp =
            std::env::temp_dir().join(format!("rustren_scene3d_nodes_{}.glb", std::process::id()));
        fs::write(&tmp, &glb).unwrap();
        let opts = Scene3dOptions {
            width: 96,
            height: 64,
            transparent: true,
            backend: Scene3dBackend::Cpu,
            engine: RenderEngineKind::Fast,
            spp: 2,
            strict: false,
            node_transforms: vec![crate::schema::NodeTransformSpec {
                node: "tri".into(),
                keyframes: vec![
                    crate::schema::NodeTransformKeyframe {
                        time: 0.0,
                        translation: Some([0.0, 0.0, 0.0]),
                        ..Default::default()
                    },
                    crate::schema::NodeTransformKeyframe {
                        time: 0.1,
                        translation: Some([0.0, 0.05, 0.0]),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            node_visible: vec![crate::schema::NodeVisibleSpec {
                node: "tri".into(),
                visible: true,
                keyframes: vec![
                    crate::schema::NodeVisibleKeyframe {
                        time: 0.0,
                        visible: false,
                    },
                    crate::schema::NodeVisibleKeyframe {
                        time: 0.1,
                        visible: true,
                    },
                ],
            }],
            node_emissive: vec![crate::schema::NodeEmissiveSpec {
                node: "tri".into(),
                color: Some("#FF8040".into()),
                keyframes: vec![
                    crate::schema::NodeEmissiveKeyframe {
                        time: 0.0,
                        intensity: Some(0.0),
                        ..Default::default()
                    },
                    crate::schema::NodeEmissiveKeyframe {
                        time: 0.2,
                        intensity: Some(4.0),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut bridge = Scene3dBridge::load(&tmp, opts).unwrap();
        let hidden = bridge.render_at(0.0).unwrap();
        assert_eq!(bridge.bvh_rebuilds, 1);
        assert!(
            hidden.rgba8.chunks_exact(4).all(|p| p[3] == 0),
            "node_visible=false should hide mesh"
        );
        let visible = bridge.render_at(0.1).unwrap();
        assert_eq!(
            bridge.bvh_rebuilds, 1,
            "node animation must reuse BVH topology via refit"
        );
        assert!(
            visible.rgba8.chunks_exact(4).any(|p| p[3] > 0),
            "node becomes visible"
        );
        assert_ne!(hidden.rgba8, visible.rgba8);
        let emissive_mat = bridge
            .scene
            .materials
            .iter()
            .find(|m| m.name.contains("_emissive_tri"))
            .unwrap();
        assert!(emissive_mat.pbr.emission_luminance > 1.0);
        assert!(emissive_mat.pbr.emission_color[0] > emissive_mat.pbr.emission_color[2]);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn studio_cyclorama_portrait_fov42_orbit_does_not_occlude_subject() {
        let opts = Scene3dOptions {
            width: 180,
            height: 320,
            transparent: true,
            backend: Scene3dBackend::Cpu,
            engine: RenderEngineKind::Fast,
            spp: 2,
            strict: false,
            studio_cyclorama: true,
            studio_preset: "dark_studio".into(),
            camera_fov: 42.0,
            camera_fill: 0.72,
            ..Default::default()
        };
        let mut bridge = Scene3dBridge::load(&cube_path(), opts).unwrap();

        let cyc_idx = bridge
            .scene
            .find_object("studio_cyclorama")
            .expect("cyclorama object");
        let cyc_bounds = bridge.scene.object_bounds(cyc_idx);
        let cyc_center = cyc_bounds.center();
        let cam = bridge.scene.camera.pos;
        let radial = ((cam.x - cyc_center.x).powi(2) + (cam.y - cyc_center.y).powi(2)).sqrt();
        let radius = (cyc_bounds.max.x - cyc_bounds.min.x) * 0.5;
        assert!(
            radial < radius,
            "camera must be inside cyclorama: radial={radial}, radius={radius}"
        );
        assert!(
            cam.z < cyc_bounds.max.z,
            "camera must be below cyclorama wall top"
        );

        for az in [-34.0, 32.0, 77.0, 122.0, -145.0] {
            bridge.set_camera(az, 16.0, 0.78, 42.0, None, None, true);
            let frame = bridge.render_at(0.0).unwrap();
            let bright_pixels = frame
                .rgba8
                .chunks_exact(4)
                .filter(|p| p[0].max(p[1]).max(p[2]) > 50)
                .count();
            assert!(
                bright_pixels > 100,
                "studio_cyclorama must not black out the subject at az={az}; bright_pixels={bright_pixels}"
            );
            // Verify upper backdrop wall (rows 15%..38%) never collapses into a crushed black void
            // across any 360-degree portrait azimuth.
            let (fw, fh) = (180usize, 320usize);
            let y0 = (fh * 15) / 100;
            let y1 = (fh * 38) / 100;
            let mut band_total = 0usize;
            let mut band_black = 0usize;
            for y in y0..y1 {
                for x in 0..fw {
                    let i = (y * fw + x) * 4;
                    band_total += 1;
                    if frame.rgba8[i].max(frame.rgba8[i + 1]).max(frame.rgba8[i + 2]) < 10 {
                        band_black += 1;
                    }
                }
            }
            let black_frac = band_black as f32 / band_total.max(1) as f32;
            assert!(
                black_frac < 0.05,
                "portrait cyclorama upper wall collapsed into black void at az={az}: {:.1}% pixels < 10",
                black_frac * 100.0
            );
        }
    }

    #[test]
    fn dynamic_camera_and_studio_parameters_apply_without_bvh_rebuild() {
        let opts = Scene3dOptions {
            width: 96,
            height: 64,
            transparent: true,
            backend: Scene3dBackend::Cpu,
            engine: RenderEngineKind::Fast,
            spp: 2,
            strict: false,
            studio_cyclorama: true,
            studio_preset: "clean_white".into(),
            cyclorama_color: Some([0.1, 0.2, 0.3]),
            cyclorama_roughness: Some(0.9),
            cyclorama_metallic: Some(0.0),
            key_intensity: Some(0.5),
            rim_intensity: Some(0.25),
            ..Default::default()
        };
        let mut bridge = Scene3dBridge::load(&cube_path(), opts).unwrap();
        let cyc = bridge
            .scene
            .materials
            .iter()
            .find(|m| m.name == "cyclorama")
            .unwrap();
        assert_eq!(cyc.pbr.base_color, [0.1, 0.2, 0.3]);
        assert!((cyc.pbr.specular_roughness - 0.9).abs() < 1e-6);
        assert_eq!(cyc.pbr.base_metalness, 0.0);
        assert_eq!(bridge.scene.lights.len(), 3);
        assert!(
            bridge
                .scene
                .lights
                .iter()
                .any(|l| l.name == "overhead_cyclorama_fill")
        );
        let key = bridge
            .scene
            .lights
            .iter()
            .max_by(|a, b| a.power.total_cmp(&b.power))
            .unwrap();
        assert!(key.power > 0.0);
        let _ = bridge.render_at(0.0).unwrap();
        let rebuilds = bridge.bvh_rebuilds;
        bridge.set_camera(
            15.0,
            25.0,
            0.8,
            36.0,
            Some(3.5),
            Some([1.0, 2.0, 3.0]),
            true,
        );
        assert!((bridge.scene.camera.fov_y_deg - 36.0).abs() < 1e-6);
        assert_eq!(bridge.scene.camera.target, Vec3::new(1.0, 2.0, 3.0));
        assert!((bridge.scene.camera.pos - bridge.scene.camera.target).len() - 3.5 < 1e-4);
        let _ = bridge.render_at(0.0).unwrap();
        assert_eq!(bridge.bvh_rebuilds, rebuilds);
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_resident_cache_reuses_blas_for_camera_and_updates_tlas_and_materials() {
        if super::super::gpu::probe_gpu().is_err() {
            // Headless CI / machines without a compatible Vulkan/Metal ray-query adapter.
            return;
        }

        // 1. Static geometry + camera orbit: single upload, zero TLAS rebuilds, cache hits on orbit.
        let cam_opts = Scene3dOptions {
            width: 64,
            height: 64,
            transparent: false,
            backend: Scene3dBackend::Gpu,
            engine: RenderEngineKind::Fast,
            spp: 1,
            taa_frames: 1,
            csm_cascades: Some(1),
            strict: false,
            studio_cyclorama: true,
            studio_preset: "clean_white".into(),
            ..Default::default()
        };
        {
            let mut bridge = Scene3dBridge::load(&cube_path(), cam_opts).unwrap();
            assert_eq!(bridge.backend, ResolvedScene3dBackend::Gpu);
            let (f0, _) = bridge.render_rgba8_at(0.0).unwrap();
            assert_eq!(bridge.env_rebuilds, 1);
            assert_eq!(bridge.gpu_uploads, 1);
            assert_eq!(bridge.gpu_cache_hits, 0);

            bridge.frame_camera(70.0, 28.0, 0.72, true);
            let (f1, _) = bridge.render_rgba8_at(0.0).unwrap();
            bridge.frame_camera(115.0, 32.0, 0.72, true);
            let (f2, _) = bridge.render_rgba8_at(0.0).unwrap();
            assert_ne!(f0, f1);
            assert_ne!(f1, f2);
            assert_eq!(bridge.env_rebuilds, 1);
            assert_eq!(
                bridge.gpu_uploads, 1,
                "camera orbit must reuse resident GPU BLAS/textures"
            );
            assert_eq!(bridge.gpu_cache_hits, 2);
            assert_eq!(bridge.gpu_tlas_rebuilds, 0);
            assert_eq!(bridge.gpu_material_updates, 0);
        }

        // 2. Dynamic node transforms + visibility toggle (starts hidden!) + emissive ramp with cyclorama.
        // Regression test: omitting hidden dynamic instances from TLAS must never drop trailing cyclorama.
        let glb = build_animated_triangle_glb();
        let tmp = std::env::temp_dir().join(format!(
            "rustren_gpu_resident_anim_{}.glb",
            std::process::id()
        ));
        fs::write(&tmp, &glb).unwrap();
        let anim_opts = Scene3dOptions {
            width: 64,
            height: 64,
            transparent: false,
            backend: Scene3dBackend::Gpu,
            engine: RenderEngineKind::Fast,
            spp: 1,
            taa_frames: 1,
            csm_cascades: Some(1),
            strict: false,
            studio_cyclorama: true,
            studio_preset: "clean_white".into(),
            node_transforms: vec![crate::schema::NodeTransformSpec {
                node: "tri".into(),
                keyframes: vec![
                    crate::schema::NodeTransformKeyframe {
                        time: 0.0,
                        translation: Some([0.0, 0.0, 0.0]),
                        ..Default::default()
                    },
                    crate::schema::NodeTransformKeyframe {
                        time: 0.1,
                        translation: Some([0.0, 0.08, 0.0]),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            node_visible: vec![crate::schema::NodeVisibleSpec {
                node: "tri".into(),
                visible: true,
                keyframes: vec![
                    crate::schema::NodeVisibleKeyframe {
                        time: 0.0,
                        visible: false,
                    },
                    crate::schema::NodeVisibleKeyframe {
                        time: 0.1,
                        visible: true,
                    },
                ],
            }],
            node_emissive: vec![crate::schema::NodeEmissiveSpec {
                node: "tri".into(),
                color: Some("#FF8040".into()),
                keyframes: vec![
                    crate::schema::NodeEmissiveKeyframe {
                        time: 0.0,
                        intensity: Some(0.0),
                        ..Default::default()
                    },
                    crate::schema::NodeEmissiveKeyframe {
                        time: 0.2,
                        intensity: Some(4.0),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut bridge = Scene3dBridge::load(&tmp, anim_opts).unwrap();
            let (f_hidden, _) = bridge.render_rgba8_at(0.0).unwrap();
            let bright_cyc = f_hidden
                .chunks_exact(4)
                .filter(|p| p[0].max(p[1]).max(p[2]) > 80)
                .count();
            assert!(
                bright_cyc > 1000,
                "clean_white cyclorama must stay visible when dynamic node is hidden (got {bright_cyc} bright px)"
            );
            let (f_vis, _) = bridge.render_rgba8_at(0.1).unwrap();
            let (f_glow, _) = bridge.render_rgba8_at(0.2).unwrap();
            assert_ne!(f_hidden, f_vis);
            assert_eq!(f_glow.len(), 64 * 64 * 4);
            assert_eq!(
                bridge.gpu_uploads, 1,
                "animated scene must keep BLAS resident across pose/visibility/emissive changes"
            );
            assert_eq!(bridge.gpu_cache_hits, 2);
            assert!(
                bridge.gpu_tlas_rebuilds > 0,
                "pose/visibility change must trigger TLAS rebuild"
            );
            assert!(
                bridge.gpu_material_updates >= 2,
                "emissive ramp must update GPU material buffer in place"
            );
        }
        let _ = fs::remove_file(&tmp);

        // 3. Path-traced engine also reuses resident GPU scene across camera orbit.
        let path_opts = Scene3dOptions {
            width: 48,
            height: 48,
            transparent: false,
            backend: Scene3dBackend::Gpu,
            engine: RenderEngineKind::Path,
            spp: 2,
            strict: false,
            studio_cyclorama: true,
            studio_preset: "dark_studio".into(),
            ..Default::default()
        };
        {
            let mut bridge = Scene3dBridge::load(&cube_path(), path_opts).unwrap();
            let p0 = bridge.render_at(0.0).unwrap();
            bridge.frame_camera(85.0, 25.0, 0.72, true);
            let p1 = bridge.render_at(0.0).unwrap();
            assert_eq!(p0.audit.nan_count, 0);
            assert_eq!(p1.audit.nan_count, 0);
            assert_ne!(p0.rgba8, p1.rgba8);
            assert_eq!(bridge.gpu_uploads, 1);
            assert_eq!(bridge.gpu_cache_hits, 1);
            assert_eq!(bridge.gpu_tlas_rebuilds, 0);
        }
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_backend_matches_cpu_radiometry_and_passes_strict_oracle() {
        if super::super::gpu::probe_gpu().is_err() {
            return;
        }
        let make_opts = |backend: Scene3dBackend| Scene3dOptions {
            width: 96,
            height: 64,
            transparent: false,
            backend,
            engine: RenderEngineKind::Fast,
            spp: 2,
            taa_frames: 1,
            csm_cascades: Some(1),
            strict: true,
            studio_cyclorama: true,
            studio_preset: "dark_studio".into(),
            ..Default::default()
        };
        let mut gpu_bridge = Scene3dBridge::load(&cube_path(), make_opts(Scene3dBackend::Gpu))
            .expect("GPU bridge must load when probe_gpu succeeded");
        let mut cpu_bridge = Scene3dBridge::load(&cube_path(), make_opts(Scene3dBackend::Cpu))
            .expect("CPU bridge must load");

        let gpu_frame = gpu_bridge.render_at(0.0).unwrap();
        let cpu_frame = cpu_bridge.render_at(0.0).unwrap();

        assert_eq!(gpu_frame.audit.nan_count, 0);
        assert!(
            gpu_frame.audit.clip_border_px <= 8,
            "GPU hero clipped border: {}",
            gpu_frame.audit.clip_border_px
        );
        assert!(
            gpu_frame.summary.contains("strict=PASS"),
            "GPU strict oracle must pass, got:\n{}",
            gpu_frame.summary
        );
        if super::super::gpu::gpu_tier() == Some(jolteon_gpu::GpuTier::Tier2ComputeBvh) {
            assert!(
                gpu_frame.summary.contains("+swbvh"),
                "Tier 2 summary must report +swbvh tag, got:\n{}",
                gpu_frame.summary
            );
        }

        let mae: f64 = gpu_frame
            .rgba8
            .iter()
            .zip(cpu_frame.rgba8.iter())
            .map(|(&a, &b)| (f64::from(a) - f64::from(b)).abs())
            .sum::<f64>()
            / (gpu_frame.rgba8.len() as f64);
        assert!(
            mae < 12.0,
            "GPU vs CPU radiometric MAE too high: {mae:.3}/255 (tier={:?})",
            super::super::gpu::gpu_tier()
        );
    }
}
