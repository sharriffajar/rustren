use super::LintWarning;
use crate::schema::{
    AnchorSpec, AnimProperty, AnimValue, Layer, LayerKind, PositionSpec, Scene, TextAlignSpec,
};
use std::collections::BTreeMap;

/// Collect grouped, profile-aware lint warnings for a scene (plain text).
pub fn collect_lint_warnings(scene: &Scene) -> Vec<String> {
    collect_lint_warnings_structured(scene)
        .into_iter()
        .map(|w| w.to_text())
        .collect()
}

/// Collect structured lint warnings for a scene.
pub fn collect_lint_warnings_structured(scene: &Scene) -> Vec<LintWarning> {
    let min_font_px = if scene.canvas.height > scene.canvas.width {
        26.0
    } else {
        14.0
    };
    let profile_label = if scene.canvas.height > scene.canvas.width {
        "9:16"
    } else {
        "landscape/square"
    };

    let mut groups: BTreeMap<&'static str, Vec<(String, String)>> = BTreeMap::new();

    lint_layers(
        &scene.layers,
        scene.canvas.width as f32,
        scene.canvas.height as f32,
        scene.canvas.duration_secs,
        min_font_px,
        false,
        "layers",
        &mut groups,
    );

    for (i, track) in scene.audio.iter().enumerate() {
        if track.trim_end_sec.is_none() {
            let path = format!("audio[{i}]");
            groups.entry("AUDIO_MISSING_TRIM_END").or_default().push((
                path.clone(),
                format!(
                    "{path} ({}) has no trim_end_sec; muxed container duration may extend past canvas.duration_secs ({:.2}s)",
                    track.src, scene.canvas.duration_secs
                ),
            ));
        }
    }

    let mut out = Vec::new();
    for (category, items) in groups {
        if items.len() <= 3 {
            for (path, msg) in items {
                out.push(LintWarning {
                    code: category,
                    path,
                    message: msg,
                    fix: fix_for(category),
                    affected_paths: Vec::new(),
                });
            }
        } else {
            let preview: String = items[..2]
                .iter()
                .map(|(_, m)| m.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            let path = items[0].0.clone();
            let summary = match category {
                "font_size" => format!(
                    "{} layers have font_size < {min_font_px}px ({profile_label} profile; e.g.: {preview})",
                    items.len()
                ),
                "end_sec" => format!(
                    "{} layers have end_sec > canvas.duration_secs (e.g.: {preview})",
                    items.len()
                ),
                "missing_max_width" => format!(
                    "{} text layers inside a container are missing max_width (e.g.: {preview})",
                    items.len()
                ),
                "out_of_canvas" => format!(
                    "{} layers are outside the canvas bounds (e.g.: {preview})",
                    items.len()
                ),
                "low_contrast" => format!(
                    "{} text layers have low color contrast (e.g.: {preview})",
                    items.len()
                ),
                "CIRCLE_XY_ANIMATION" => format!(
                    "{} circle layers animate `x`/`y` instead of `cx`/`cy` (e.g.: {preview})",
                    items.len()
                ),
                "POSITION_KEYFRAME_AT_ORIGIN" => format!(
                    "{} layers animate `x`/`y` toward the canvas origin while their static position is elsewhere (e.g.: {preview})",
                    items.len()
                ),
                "FLEX_CHILD_XY_IGNORED" => format!(
                    "{} relative container children specify static x/y (or cx/cy) ignored by flex layout (e.g.: {preview})",
                    items.len()
                ),
                "AUDIO_MISSING_TRIM_END" => format!(
                    "{} audio tracks are missing trim_end_sec (e.g.: {preview})",
                    items.len()
                ),
                "TEXT_ANCHOR_VS_ALIGN" => format!(
                    "{} centered-anchor text layers with max_width use text_align=\"left\" (e.g.: {preview})",
                    items.len()
                ),
                "SVG_MISSING_VIEWBOX" => format!(
                    "{} inline <svg> layers declare width/height without a viewBox attribute (e.g.: {preview})",
                    items.len()
                ),
                _ => format!("{} {category} warnings (e.g.: {preview})", items.len()),
            };
            out.push(LintWarning {
                code: category,
                path,
                message: summary,
                fix: fix_for(category),
                affected_paths: items.iter().map(|(p, _)| p.clone()).collect(),
            });
        }
    }

    // Phase 1 pre-flight 2.5D QA: EDGE_REVEAL & PACING_STAGNATION
    collect_25d_preflight_qa(scene, &mut out);

    out
}

fn collect_25d_preflight_qa(scene: &Scene, out: &mut Vec<LintWarning>) {
    let cw = scene.canvas.width as f32;
    let ch = scene.canvas.height as f32;
    let dur = scene.canvas.duration_secs;

    if let Some(world) = &scene.world {
        for (i, layer) in scene.layers.iter().enumerate() {
            if layer.space != crate::schema::LayerSpace::World {
                continue;
            }
            if layer.depth_slot != Some(crate::schema::DepthSlot::Backdrop) {
                continue;
            }
            let Some((lx, ly, lw, lh)) = static_layer_bounds(layer) else {
                continue;
            };
            let layer_z = layer.effective_depth_z();
            for &sample_t in &[0.0, dur * 0.5, dur] {
                let cam = world.eval_at(sample_t, dur);
                let tf = crate::renderer::camera25d::compute_plane_camera_transform(
                    cam, layer_z, cw, ch,
                );
                let x0 = lx * tf.sx + tf.tx;
                let y0 = ly * tf.sy + tf.ty;
                let x1 = (lx + lw) * tf.sx + tf.tx;
                let y1 = (ly + lh) * tf.sy + tf.ty;
                if x0 > 1.0 || y0 > 1.0 || x1 < cw - 1.0 || y1 < ch - 1.0 {
                    out.push(LintWarning {
                        code: "EDGE_REVEAL",
                        path: format!("layers[{i}]"),
                        message: format!(
                            "layers[{i}] (backdrop) exposes canvas void at t={sample_t:.2}s under world camera (projected [{x0:.0}..{x1:.0}, {y0:.0}..{y1:.0}] vs {cw:.0}x{ch:.0})"
                        ),
                        fix: Some("overscale the backdrop plane (e.g. 1.15x) or reduce camera truck/zoom amplitude".to_string()),
                        affected_paths: Vec::new(),
                    });
                    break;
                }
            }
        }
    }

    // PACING_STAGNATION: warn when a >8s contiguous window has zero layer cues and zero animations
    if dur > 8.0 && !scene.layers.is_empty() {
        let mut events: Vec<f32> = vec![0.0, dur];
        let mut has_any_anim = scene
            .world
            .as_ref()
            .map(|w| w.preset.is_some() || !w.animations.is_empty())
            .unwrap_or(false);
        for l in &scene.layers {
            events.push(l.start_sec.clamp(0.0, dur));
            if let Some(e) = l.end_sec {
                events.push(e.clamp(0.0, dur));
            }
            if !l.animations.is_empty() {
                has_any_anim = true;
            }
        }
        if !has_any_anim {
            events.sort_by(|a, b| a.total_cmp(b));
            for win in events.windows(2) {
                let gap = win[1] - win[0];
                if gap > 8.0 {
                    out.push(LintWarning {
                        code: "PACING_STAGNATION",
                        path: "canvas".to_string(),
                        message: format!(
                            "Static hold of {gap:.1}s ({:.1}s..{:.1}s) with zero layer transitions or animations (>8s retention risk)",
                            win[0], win[1]
                        ),
                        fix: Some("add a camera preset, layer transition, or secondary motion every 3-6 seconds".to_string()),
                        affected_paths: Vec::new(),
                    });
                    break;
                }
            }
        }
    }

    // 9:16 Safe-Zone HUD check (TikTok / Reels / Shorts top 15% and bottom 22% UI danger zones)
    if ch > cw {
        let top_safe = ch * 0.15;
        let bot_safe = ch * 0.78;
        for (i, layer) in scene.layers.iter().enumerate() {
            let text_y = match &layer.kind {
                LayerKind::Text { y, .. } | LayerKind::Caption { y, .. } => Some(*y),
                _ => None,
            };
            if let Some(y) = text_y
                && (y < top_safe || y > bot_safe)
            {
                out.push(LintWarning {
                    code: "SAFE_ZONE_9_16",
                    path: format!("layers[{i}]"),
                    message: format!(
                        "layers[{i}] text at y={y:.0} is outside 9:16 safe band [{top_safe:.0}..{bot_safe:.0}] (risks TikTok/Reels HUD occlusion)"
                    ),
                    fix: Some("place 9:16 readable text within the 15%-78% vertical safe band (avoid the top 15% and bottom 22% HUD zones); prefer the 25%-70% center band for hero copy and keep decorative shapes in the outer bands".to_string()),
                    affected_paths: Vec::new(),
                });
            }
        }
    }

    // Warn if a long scene (>30s) explicitly uses `grain_mode: "fine"` (1x1 per-pixel 30fps noise explodes H.264 bitrate 5-10x)
    if scene.canvas.duration_secs > 30.0 {
        for (i, layer) in scene.layers.iter().enumerate() {
            if layer.grain > 0.0 && layer.grain_mode == crate::schema::GrainMode::Fine {
                out.push(LintWarning {
                    code: "FINE_GRAIN_HIGH_BITRATE",
                    path: format!("layers[{i}]"),
                    message: format!(
                        "layers[{i}] uses grain={:.2} with grain_mode=\"fine\" on a {:.1}s scene, which breaks H.264 inter-frame compression and inflates file size 5-10x",
                        layer.grain, scene.canvas.duration_secs
                    ),
                    fix: Some("switch to \"grain_mode\": \"film\" (default) or omit grain_mode for organic 16mm grain at normal bitrate".to_string()),
                    affected_paths: Vec::new(),
                });
                break;
            }
        }
    }
}

/// Suggested remediation for a warning category, or `None` when there is no
/// single obvious fix.
fn fix_for(code: &str) -> Option<String> {
    match code {
        "font_size" => Some("increase font_size above the profile minimum".to_string()),
        "end_sec" => Some("lower end_sec to <= canvas.duration_secs".to_string()),
        "missing_max_width" => Some("add max_width to the text layer".to_string()),
        "out_of_canvas" => Some("move or resize the layer so it intersects the canvas".to_string()),
        "low_contrast" => Some("change the text color or the background behind it".to_string()),
        "static_monolithic_svg" => Some(
            "split into modular Container/Include rigs with pivot_x/pivot_y or use a curated Lottie layer with progress/color_overrides"
                .to_string(),
        ),
        "CIRCLE_XY_ANIMATION" => Some(
            "animate `cx`/`cy` instead of `x`/`y` for absolute Circle center motion, or wrap the circle in a <container> if animating relative offsets"
                .to_string(),
        ),
        "POSITION_KEYFRAME_AT_ORIGIN" => Some(
            "position keyframes are absolute: for an offset of d px, animate base+d -> base instead of d -> 0"
                .to_string(),
        ),
        "FLEX_CHILD_XY_IGNORED" => Some(
            "set position=\"absolute\" on the child to honor static x/y (or cx/cy), or remove static coordinates and use flex alignment/gap/padding"
                .to_string(),
        ),
        "AUDIO_MISSING_TRIM_END" => Some(
            "set trim_end_sec <= canvas.duration_secs (or trim-end in HTML) on each audio track"
                .to_string(),
        ),
        "TEXT_ANCHOR_VS_ALIGN" => Some(
            "add text_align=\"center\" (or text-align=\"center\" in HTML) to center-align wrapped text lines"
                .to_string(),
        ),
        "SVG_MISSING_VIEWBOX" => Some(
            "add viewBox=\"0 0 W H\" (exact camelCase) on the <svg> opening tag so width/height scaling works"
                .to_string(),
        ),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn lint_layers(
    layers: &[Layer],
    canvas_w: f32,
    canvas_h: f32,
    duration_secs: f32,
    min_font_px: f32,
    in_container: bool,
    prefix: &str,
    groups: &mut BTreeMap<&'static str, Vec<(String, String)>>,
) {
    for (i, layer) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        if let Some(end) = layer.end_sec
            && end > duration_secs + 1e-3
        {
            groups.entry("end_sec").or_default().push((
                path.clone(),
                format!("{path} end_sec ({end}) > canvas.duration_secs ({duration_secs})"),
            ));
        }

        if let Some((lx, ly, lw, lh)) = static_layer_bounds(layer)
            && !has_xy_animation(layer)
            && (lx + lw <= 0.0 || ly + lh <= 0.0 || lx >= canvas_w || ly >= canvas_h)
        {
            groups.entry("out_of_canvas").or_default().push((
                path.clone(),
                format!("{path} outside canvas bounds ({lx:.0},{ly:.0} {lw:.0}x{lh:.0})"),
            ));
        }

        check_position_origin_keyframes(layer, &path, in_container, groups);

        if in_container
            && layer.position == PositionSpec::Relative
            && let Some((sx, sy)) = static_layer_xy(layer)
            && (sx.abs() > 1e-3 || sy.abs() > 1e-3)
        {
            groups.entry("FLEX_CHILD_XY_IGNORED").or_default().push((
                path.clone(),
                format!(
                    "{path} is a relative child inside a container with static coordinates ({sx:.0}, {sy:.0}), which flex layout ignores"
                ),
            ));
        }

        match &layer.kind {
            LayerKind::Text {
                font_size,
                max_width,
                text_align,
                ..
            } => {
                if max_width.is_some()
                    && matches!(
                        layer.anchor,
                        AnchorSpec::Center | AnchorSpec::TopCenter | AnchorSpec::BottomCenter
                    )
                    && *text_align == TextAlignSpec::Left
                {
                    groups.entry("TEXT_ANCHOR_VS_ALIGN").or_default().push((
                        path.clone(),
                        format!(
                            "{path} text has centered anchor with max_width but text_align=\"left\"; text lines will stay left-aligned inside the box"
                        ),
                    ));
                }
                if *font_size < min_font_px {
                    groups.entry("font_size").or_default().push((
                        path.clone(),
                        format!("{path} font_size ({font_size}) < {min_font_px}px"),
                    ));
                }
                if in_container && max_width.is_none() {
                    groups.entry("missing_max_width").or_default().push((
                        path.clone(),
                        format!("{path} text inside container missing max_width"),
                    ));
                }
            }
            LayerKind::Container { children, .. } => {
                lint_layers(
                    children,
                    canvas_w,
                    canvas_h,
                    duration_secs,
                    min_font_px,
                    true,
                    &format!("{path}.children"),
                    groups,
                );
            }
            LayerKind::Circle { .. } => {
                if layer
                    .animations
                    .iter()
                    .any(|a| matches!(a.property, AnimProperty::X | AnimProperty::Y))
                {
                    groups.entry("CIRCLE_XY_ANIMATION").or_default().push((
                        path.clone(),
                        format!(
                            "{path} (Circle) animates `x`/`y`, which acts as an additive offset on `cx`/`cy` rather than setting the absolute circle center"
                        ),
                    ));
                }
            }
            LayerKind::Svg {
                src, width, height, ..
            } => {
                if (width.is_some() || height.is_some()) && inline_svg_missing_viewbox(src) {
                    groups.entry("SVG_MISSING_VIEWBOX").or_default().push((
                        path.clone(),
                        format!(
                            "{path} inline <svg> declares width/height without a case-sensitive viewBox=\"...\" attribute; SVG will render 1:1 instead of scaling"
                        ),
                    ));
                }
                let trimmed = src.trim_start();
                if trimmed.starts_with('<')
                    && layer.animations.is_empty()
                    && layer.wave_warp.is_none()
                    && layer.uv_warp.is_none()
                {
                    let shape_count = trimmed.matches("<path").count()
                        + trimmed.matches("<circle").count()
                        + trimmed.matches("<rect").count()
                        + trimmed.matches("<polygon").count()
                        + trimmed.matches("<ellipse").count();
                    if trimmed.len() > 8192 || shape_count >= 40 {
                        groups.entry("static_monolithic_svg").or_default().push((
                            path.clone(),
                            format!(
                                "{path} is a complex static monolithic SVG ({shape_count} shapes, {} bytes); split into modular Container/Include rigs or use a curated Lottie layer with progress/color_overrides",
                                trimmed.len()
                            ),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
}

fn has_xy_animation(layer: &Layer) -> bool {
    layer.animations.iter().any(|a| {
        matches!(
            a.property,
            AnimProperty::X | AnimProperty::Y | AnimProperty::Cx | AnimProperty::Cy
        )
    })
}

/// `x`/`y` keyframes are absolute canvas (or container) coordinates, never
/// offsets from the static layer position. A settle written as offsets
/// (`6 -> 0` on a layer whose `y` is 78) is schema-legal and renders, but
/// teleports the layer to the canvas edge. No other check catches it.
const POSITION_ORIGIN_SNAP_PX: f32 = 24.0;

fn check_position_origin_keyframes(
    layer: &Layer,
    path: &str,
    in_container: bool,
    groups: &mut BTreeMap<&'static str, Vec<(String, String)>>,
) {
    // Flex layout ignores a relative child's static x/y, so the rule's premise
    // (a static position elsewhere that the keyframe jumps away from) is false;
    // FLEX_CHILD_XY_IGNORED already reports the real mistake.
    if in_container && layer.position == PositionSpec::Relative {
        return;
    }
    // Circle `x`/`y` are additive offsets (see CIRCLE_XY_ANIMATION), so only
    // its `cx`/`cy` are absolute; every other kind keeps `x`/`y` absolute.
    let is_circle = matches!(layer.kind, LayerKind::Circle { .. });
    let Some((sx, sy)) = static_layer_xy(layer) else {
        return;
    };
    for anim in &layer.animations {
        let (name, base) = match anim.property {
            AnimProperty::X if !is_circle => ("x", sx),
            AnimProperty::Y if !is_circle => ("y", sy),
            AnimProperty::Cx if is_circle => ("cx", sx),
            AnimProperty::Cy if is_circle => ("cy", sy),
            _ => continue,
        };
        if anim.expr.is_some() || base.abs() <= POSITION_ORIGIN_SNAP_PX {
            continue;
        }
        // `from`/`to` default to 0 for keyframe-only animations, so they are
        // only trusted when no explicit keyframes exist.
        let values: Vec<f32> = if anim.keyframes.is_empty() {
            match (&anim.from, &anim.to) {
                (AnimValue::Number(f), AnimValue::Number(t)) => vec![*f, *t],
                _ => continue,
            }
        } else {
            let numeric: Option<Vec<f32>> = anim
                .keyframes
                .iter()
                .map(|k| match &k.value {
                    AnimValue::Number(n) => Some(*n),
                    AnimValue::Color(_) => None,
                })
                .collect();
            let Some(v) = numeric else { continue };
            v
        };
        if values.len() < 2 || !values.iter().all(|v| v.abs() <= POSITION_ORIGIN_SNAP_PX) {
            continue;
        }
        let first = values[0];
        let last = values[values.len() - 1];
        let delta = last - first;
        groups
            .entry("POSITION_KEYFRAME_AT_ORIGIN")
            .or_default()
            .push((
                path.to_string(),
                format!(
                    "{path} animates `{name}` {first:.0} -> {last:.0} while the layer's static {name} is {base:.0}; position keyframes are absolute coordinates, not offsets, so this places the layer at the canvas edge instead of nudging it ({:.0}px settle on this layer is {:.0} -> {base:.0})",
                    delta.abs(),
                    base - delta,
                ),
            ));
    }
}

fn static_layer_xy(layer: &Layer) -> Option<(f32, f32)> {
    match &layer.kind {
        LayerKind::Rect { x, y, .. }
        | LayerKind::Text { x, y, .. }
        | LayerKind::Image { x, y, .. }
        | LayerKind::Svg { x, y, .. }
        | LayerKind::Video { x, y, .. }
        | LayerKind::Waveform { x, y, .. }
        | LayerKind::Particles { x, y, .. }
        | LayerKind::Caption { x, y, .. }
        | LayerKind::Path { x, y, .. }
        | LayerKind::Lottie { x, y, .. }
        | LayerKind::Container { x, y, .. } => Some((*x, *y)),
        LayerKind::Circle { cx, cy, .. } => Some((*cx, *cy)),
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { x, y, .. } => Some((*x, *y)),
    }
}

fn inline_svg_missing_viewbox(src: &str) -> bool {
    let mut s = src.trim_start();
    if s.len() >= 5 && s[..5].eq_ignore_ascii_case("<?xml") {
        let Some(end_prolog) = s.find("?>") else {
            return false;
        };
        s = s[end_prolog + 2..].trim_start();
    }
    if s.len() < 4 || !s[..4].eq_ignore_ascii_case("<svg") {
        return false;
    }
    let next_ch = s.as_bytes().get(4).copied();
    if !matches!(next_ch, Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')) {
        return false;
    }
    let Some(tag_end) = s.find('>') else {
        return false;
    };
    let open_tag = &s[..=tag_end];
    let has_viewbox = open_tag
        .match_indices("viewBox=")
        .any(|(idx, _)| idx > 0 && open_tag.as_bytes()[idx - 1].is_ascii_whitespace());
    !has_viewbox
}

fn static_layer_bounds(layer: &Layer) -> Option<(f32, f32, f32, f32)> {
    match &layer.kind {
        LayerKind::Rect {
            x,
            y,
            width,
            height,
            ..
        } => Some((*x, *y, *width, *height)),
        LayerKind::Circle { cx, cy, r, .. } => Some((*cx - *r, *cy - *r, *r * 2.0, *r * 2.0)),
        LayerKind::Svg {
            x,
            y,
            width: Some(w),
            height: Some(h),
            ..
        }
        | LayerKind::Image {
            x,
            y,
            width: Some(w),
            height: Some(h),
            ..
        }
        | LayerKind::Video {
            x,
            y,
            width: Some(w),
            height: Some(h),
            ..
        }
        | LayerKind::Waveform {
            x,
            y,
            width: w,
            height: h,
            ..
        }
        | LayerKind::Particles {
            x,
            y,
            width: w,
            height: h,
            ..
        }
        | LayerKind::Lottie {
            x,
            y,
            width: Some(w),
            height: Some(h),
            ..
        }
        | LayerKind::Container {
            x,
            y,
            width: Some(w),
            height: Some(h),
            ..
        } => Some((*x, *y, *w, *h)),
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d {
            x,
            y,
            width,
            height,
            ..
        } => Some((*x, *y, *width, *height)),
        LayerKind::Text {
            x,
            y,
            font_size,
            max_width: Some(w),
            ..
        } => Some((*x, *y, *w, *font_size * 1.2)),
        _ => None,
    }
}
