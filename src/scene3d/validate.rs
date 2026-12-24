use super::bridge::{Scene3dBridge, Scene3dOptions, map_uv_bbox_to_canvas};
use crate::animation::eval_property;
use crate::schema::{AnimProperty, Layer, LayerKind, Scene, parse_hex_linear};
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
    /// Projected subject bbox in canvas pixels, clamped to layer/canvas rect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject_screen_bbox: Option<[f32; 4]>,
    pub strict_pass: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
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
    walk_layers(
        &scene.layers,
        "layers",
        scene.canvas.duration_secs,
        scene.canvas.width as f32,
        scene.canvas.height as f32,
        base_dir,
        &mut out,
    );
    out
}

fn walk_layers(
    layers: &[Layer],
    prefix: &str,
    duration_secs: f32,
    canvas_w: f32,
    canvas_h: f32,
    base_dir: Option<&Path>,
    out: &mut Vec<Scene3dAudit>,
) {
    for (i, layer) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        match &layer.kind {
            LayerKind::Scene3d {
                x,
                y,
                width,
                height,
                scale: layer_scale,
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
                let t0 = layer.start_sec.clamp(0.0, duration_secs.max(0.0));
                let t1 = layer
                    .end_sec
                    .unwrap_or(duration_secs)
                    .clamp(t0, duration_secs.max(t0));
                let has_motion = !layer.animations.is_empty()
                    || !node_transforms.is_empty()
                    || !node_visible.is_empty()
                    || !node_emissive.is_empty();
                let sample_times: Vec<f32> = if has_motion && (t1 - t0) > 0.05 {
                    let span = t1 - t0;
                    vec![t0 + span * 0.15, t0 + span * 0.50, t0 + span * 0.85]
                } else {
                    vec![t0]
                };

                let audit = match Scene3dBridge::load(&resolved, opts).and_then(|mut bridge| {
                    let times = if sample_times.len() == 1 && bridge.animated() && (t1 - t0) > 0.05
                    {
                        let span = t1 - t0;
                        vec![t0 + span * 0.15, t0 + span * 0.50, t0 + span * 0.85]
                    } else {
                        sample_times.clone()
                    };
                    let mut all_pass = true;
                    let mut failures = Vec::new();
                    let mut nan_count = 0u32;
                    let mut clip_border_px = 0u32;
                    let mut cam_clear_m = f32::INFINITY;
                    let mut cam_inside = false;
                    let mut y_p05 = f32::INFINITY;
                    let mut y_p50_sum = 0.0f32;
                    let mut y_p95 = 0.0f32;
                    let mut black_pct = 0.0f32;
                    let mut blown_pct = 0.0f32;
                    let mut subject_screen_bbox: Option<[f32; 4]> = None;
                    let has_dist_anim = camera_dist.is_some()
                        || layer
                            .animations
                            .iter()
                            .any(|a| a.property == AnimProperty::CameraDist);
                    let has_target_anim = camera_target.is_some()
                        || layer.animations.iter().any(|a| {
                            matches!(
                                a.property,
                                AnimProperty::CameraTargetX
                                    | AnimProperty::CameraTargetY
                                    | AnimProperty::CameraTargetZ
                            )
                        });
                    let target_base = camera_target.unwrap_or([0.0; 3]);

                    for &st in &times {
                        let orbit_y = eval_property(
                            &layer.animations,
                            AnimProperty::RotateY,
                            st,
                            layer.rotate_y,
                        );
                        let orbit_x = eval_property(
                            &layer.animations,
                            AnimProperty::RotateX,
                            st,
                            layer.rotate_x,
                        );
                        let eff_az = eval_property(
                            &layer.animations,
                            AnimProperty::CameraAz,
                            st,
                            *camera_az,
                        ) + orbit_y;
                        let eff_el = (eval_property(
                            &layer.animations,
                            AnimProperty::CameraEl,
                            st,
                            *camera_el,
                        ) + orbit_x)
                            .clamp(-85.0, 85.0);
                        let eff_fov = eval_property(
                            &layer.animations,
                            AnimProperty::CameraFov,
                            st,
                            *camera_fov,
                        );
                        let eff_dist = has_dist_anim.then(|| {
                            eval_property(
                                &layer.animations,
                                AnimProperty::CameraDist,
                                st,
                                camera_dist.unwrap_or(0.0),
                            )
                        });
                        let eff_target = has_target_anim.then(|| {
                            [
                                eval_property(
                                    &layer.animations,
                                    AnimProperty::CameraTargetX,
                                    st,
                                    target_base[0],
                                ),
                                eval_property(
                                    &layer.animations,
                                    AnimProperty::CameraTargetY,
                                    st,
                                    target_base[1],
                                ),
                                eval_property(
                                    &layer.animations,
                                    AnimProperty::CameraTargetZ,
                                    st,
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
                        if let Some(uv) = bridge.subject_screen_bbox_at(st) {
                            let s = eval_property(
                                &layer.animations,
                                AnimProperty::Scale,
                                st,
                                *layer_scale,
                            );
                            let eff_w =
                                eval_property(&layer.animations, AnimProperty::Width, st, layer_w)
                                    * s;
                            let eff_h =
                                eval_property(&layer.animations, AnimProperty::Height, st, layer_h)
                                    * s;
                            let lx = eval_property(&layer.animations, AnimProperty::X, st, *x);
                            let ly = eval_property(&layer.animations, AnimProperty::Y, st, *y);
                            let (af_x, af_y) = layer.anchor.factors();
                            let ax = lx - af_x * eff_w;
                            let ay = ly - af_y * eff_h;
                            if let Some(bbox) =
                                map_uv_bbox_to_canvas(uv, ax, ay, eff_w, eff_h, canvas_w, canvas_h)
                            {
                                subject_screen_bbox = Some(match subject_screen_bbox {
                                    Some(prev) => [
                                        prev[0].min(bbox[0]),
                                        prev[1].min(bbox[1]),
                                        prev[2].max(bbox[2]),
                                        prev[3].max(bbox[3]),
                                    ],
                                    None => bbox,
                                });
                            }
                        }
                        let frame = bridge.render_at(st)?;
                        all_pass &= frame.audit.strict_pass;
                        for f in &frame.audit.failures {
                            let msg = if times.len() > 1 {
                                format!("t={st:.2}s: {f}")
                            } else {
                                f.clone()
                            };
                            if !failures.contains(&msg) {
                                failures.push(msg);
                            }
                        }
                        nan_count = nan_count.saturating_add(frame.audit.nan_count);
                        clip_border_px = clip_border_px.max(frame.audit.clip_border_px);
                        cam_clear_m = cam_clear_m.min(frame.audit.cam_clear_m);
                        cam_inside |= frame.audit.cam_inside;
                        y_p05 = y_p05.min(frame.audit.y_p05);
                        y_p50_sum += frame.audit.y_p50;
                        y_p95 = y_p95.max(frame.audit.y_p95);
                        black_pct = black_pct.max(frame.audit.black_pct);
                        blown_pct = blown_pct.max(frame.audit.blown_pct);
                    }
                    let n = times.len().max(1) as f32;
                    let clear = if cam_clear_m.is_finite() {
                        cam_clear_m
                    } else {
                        0.0
                    };
                    let y_p05_val = if y_p05.is_finite() { y_p05 } else { 0.0 };
                    let mut summary = format!(
                        "strict={} clip={}px nan={} clear={:.2}m Y={:.2}/{:.2}/{:.2} black={:.1}% blown={:.1}%",
                        if all_pass { "PASS" } else { "FAIL" },
                        clip_border_px,
                        nan_count,
                        clear,
                        y_p05_val,
                        y_p50_sum / n,
                        y_p95,
                        black_pct,
                        blown_pct
                    );
                    if times.len() > 1 {
                        summary.push_str(&format!(
                            " samples={} [{:.2}s..{:.2}s]",
                            times.len(),
                            times[0],
                            times[times.len() - 1]
                        ));
                    }
                    Ok(Scene3dAudit {
                        path: path.clone(),
                        src: src.clone(),
                        width: layer_w.round().max(1.0) as u32,
                        height: layer_h.round().max(1.0) as u32,
                        probe_width: probe_w,
                        probe_height: probe_h,
                        subject_screen_bbox,
                        strict_pass: all_pass,
                        failures,
                        nan_count,
                        clip_border_px,
                        cam_clear_m: clear,
                        cam_inside,
                        y_p05: y_p05_val,
                        y_p50: y_p50_sum / n,
                        y_p95,
                        black_pct,
                        blown_pct,
                        summary,
                    })
                }) {
                    Ok(audit) => audit,
                    Err(e) => Scene3dAudit {
                        path: path.clone(),
                        src: src.clone(),
                        width: layer_w.round().max(1.0) as u32,
                        height: layer_h.round().max(1.0) as u32,
                        probe_width: probe_w,
                        probe_height: probe_h,
                        subject_screen_bbox: None,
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
                walk_layers(
                    children,
                    &format!("{path}.children"),
                    duration_secs,
                    canvas_w,
                    canvas_h,
                    base_dir,
                    out,
                );
            }
            _ => {}
        }
    }
}
