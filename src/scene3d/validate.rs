use super::bridge::{Scene3dBridge, Scene3dOptions};
use crate::schema::{Layer, LayerKind, Scene, parse_hex_linear};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct Scene3dAudit {
    pub path: String,
    pub src: String,
    /// Logical layer width in scene pixels.
    pub width: u32,
    /// Logical layer height in scene pixels.
    pub height: u32,
    /// Resolution used for the validation probe render.
    pub probe_width: u32,
    pub probe_height: u32,
    pub strict_pass: bool,
    pub failures: Vec<String>,
    pub nan_count: u32,
    pub clip_border_px: u32,
    pub cam_clear_m: f32,
    pub cam_inside: bool,
    pub y_p05: f32,
    pub y_p50: f32,
    pub y_p95: f32,
    pub black_pct: f32,
    pub blown_pct: f32,
    pub summary: String,
}

/// Run Jolteon's `--strict` render oracle over every `scene3d` layer in the scene.
pub fn validate_scene3d_layers(scene: &Scene, base_dir: Option<&Path>) -> Vec<Scene3dAudit> {
    let mut out = Vec::new();
    walk_layers(&scene.layers, "layers", base_dir, &mut out);
    out
}

fn walk_layers(
    layers: &[Layer],
    prefix: &str,
    base_dir: Option<&Path>,
    out: &mut Vec<Scene3dAudit>,
) {
    for (i, layer) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        match &layer.kind {
            LayerKind::Scene3d {
                width,
                height,
                src,
                transparent,
                spp,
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
            } => {
                if src.trim().is_empty() {
                    continue;
                }
                let resolved = crate::assets::resolve_local_asset(src, base_dir);
                if !resolved.exists() {
                    continue;
                }
                let layer_w = width.max(1.0);
                let layer_h = height.max(1.0);
                let max_dim = layer_w.max(layer_h);
                let scale = (320.0 / max_dim).min(1.0);
                let probe_w = ((layer_w * scale).round() as u32).clamp(32, 320);
                let probe_h = ((layer_h * scale).round() as u32).clamp(32, 320);
                let tone = jolteon_ir::ToneMapper::from_str_opt(tonemap)
                    .unwrap_or(jolteon_ir::ToneMapper::AgxPunchy);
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
                    width: probe_w,
                    height: probe_h,
                    transparent: *transparent,
                    backend: crate::scene3d::active_backend(),
                    engine: jolteon_ir::RenderEngineKind::Fast,
                    spp: (*spp).clamp(1, 4),
                    taa_frames: 1,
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
                    strict: true,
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
                let audit = match Scene3dBridge::load(&resolved, opts)
                    .and_then(|mut bridge| bridge.render_at(0.0))
                {
                    Ok(frame) => Scene3dAudit {
                        path: path.clone(),
                        src: src.clone(),
                        width: layer_w.round().max(1.0) as u32,
                        height: layer_h.round().max(1.0) as u32,
                        probe_width: probe_w,
                        probe_height: probe_h,
                        strict_pass: frame.audit.strict_pass,
                        failures: frame.audit.failures.clone(),
                        nan_count: frame.audit.nan_count,
                        clip_border_px: frame.audit.clip_border_px,
                        cam_clear_m: frame.audit.cam_clear_m,
                        cam_inside: frame.audit.cam_inside,
                        y_p05: frame.audit.y_p05,
                        y_p50: frame.audit.y_p50,
                        y_p95: frame.audit.y_p95,
                        black_pct: frame.audit.black_pct,
                        blown_pct: frame.audit.blown_pct,
                        summary: frame.summary,
                    },
                    Err(e) => Scene3dAudit {
                        path: path.clone(),
                        src: src.clone(),
                        width: layer_w.round().max(1.0) as u32,
                        height: layer_h.round().max(1.0) as u32,
                        probe_width: probe_w,
                        probe_height: probe_h,
                        strict_pass: false,
                        failures: vec![format!("render failed: {e}")],
                        nan_count: 0,
                        clip_border_px: 0,
                        cam_clear_m: 0.0,
                        cam_inside: false,
                        y_p05: 0.0,
                        y_p50: 0.0,
                        y_p95: 0.0,
                        black_pct: 0.0,
                        blown_pct: 0.0,
                        summary: String::new(),
                    },
                };
                out.push(audit);
            }
            LayerKind::Container { children, .. } => {
                walk_layers(children, &format!("{path}.children"), base_dir, out);
            }
            _ => {}
        }
    }
}
