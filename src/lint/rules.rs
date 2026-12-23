use super::LintWarning;
use crate::schema::{
    AnchorSpec, AnimProperty, AnimValue, DepthSlot, GrainMode, Layer, LayerKind, LayerSpace,
    PositionSpec, Scene, TextAlignSpec,
};
use std::collections::BTreeMap;

type WarningGroups = BTreeMap<&'static str, Vec<(String, String)>>;

fn push_group(groups: &mut WarningGroups, code: &'static str, path: &str, msg: String) {
    groups
        .entry(code)
        .or_default()
        .push((path.to_string(), msg));
}

/// Collect grouped, profile-aware lint warnings for a scene (plain text).
pub fn collect_lint_warnings(scene: &Scene) -> Vec<String> {
    collect_lint_warnings_structured(scene)
        .into_iter()
        .map(|w| w.to_text())
        .collect()
}

/// Collect structured lint warnings for a scene.
pub fn collect_lint_warnings_structured(scene: &Scene) -> Vec<LintWarning> {
    let is_portrait = scene.canvas.height > scene.canvas.width;
    let min_font_px = if is_portrait { 26.0 } else { 14.0 };
    let profile_label = if is_portrait {
        "9:16"
    } else {
        "landscape/square"
    };

    let ctx = LintCtx {
        canvas_w: scene.canvas.width as f32,
        canvas_h: scene.canvas.height as f32,
        duration_secs: scene.canvas.duration_secs,
        min_font_px,
    };
    let mut groups = WarningGroups::new();
    lint_layers(&scene.layers, &ctx, false, "layers", &mut groups);

    // 9:16 Safe-Zone HUD check (top 15% and bottom 22% UI danger zones)
    let (top_safe, bot_safe) = (ctx.canvas_h * 0.15, ctx.canvas_h * 0.78);
    if is_portrait {
        for (i, layer) in scene.layers.iter().enumerate() {
            let path = format!("layers[{i}]");
            match &layer.kind {
                LayerKind::Text { y, .. } | LayerKind::Caption { y, .. } => {
                    if *y < top_safe || *y > bot_safe {
                        push_group(
                            &mut groups,
                            "SAFE_ZONE_9_16",
                            &path,
                            format!(
                                "{path} text at y={y:.0} is outside 9:16 safe band [{top_safe:.0}..{bot_safe:.0}] (risks TikTok/Reels HUD occlusion)"
                            ),
                        );
                    }
                }
                LayerKind::Rect { .. }
                | LayerKind::Image { .. }
                | LayerKind::Svg { .. }
                | LayerKind::Lottie { .. }
                | LayerKind::Container { .. } => {
                    if let Some((_lx, ly, lw, lh)) = static_layer_bounds(layer) {
                        let is_full_backdrop = lw >= ctx.canvas_w * 0.9 && lh >= ctx.canvas_h * 0.9;
                        let entirely_in_hud = ly + lh <= top_safe || ly >= bot_safe;
                        if !is_full_backdrop && lw > 0.0 && lh > 0.0 && entirely_in_hud {
                            push_group(
                                &mut groups,
                                "SAFE_ZONE_9_16",
                                &path,
                                format!(
                                    "{path} graphic (y={ly:.0}..{:.0}) sits inside 9:16 HUD danger zone outside [{top_safe:.0}..{bot_safe:.0}]",
                                    ly + lh
                                ),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Beat-cut simultaneous opacity=0 check: detect cut boundaries where all active foreground
    // layers start at opacity <= 0.05 simultaneously, producing a 1-frame dead black dip.
    check_beat_cut_black_dips(scene, &ctx, &mut groups);

    for (i, track) in scene.audio.iter().enumerate() {
        if track.trim_end_sec.is_none() {
            let path = format!("audio[{i}]");
            push_group(
                &mut groups,
                "AUDIO_MISSING_TRIM_END",
                &path,
                format!(
                    "{path} ({}) has no trim_end_sec; muxed container duration may extend past canvas.duration_secs ({:.2}s)",
                    track.src, scene.canvas.duration_secs
                ),
            );
        }
    }

    let mut out = Vec::new();
    for (category, items) in groups {
        if items.len() <= 3 {
            for (path, msg) in items {
                out.push(LintWarning::new(category, path, msg, fix_for(category)));
            }
        } else {
            let preview: String = items[..2]
                .iter()
                .map(|(_, m)| m.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            let n = items.len();
            let summary = match category {
                "font_size" => format!(
                    "{n} layers have font_size < {min_font_px}px ({profile_label} profile; e.g.: {preview})"
                ),
                "end_sec" => {
                    format!("{n} layers have end_sec > canvas.duration_secs (e.g.: {preview})")
                }
                "missing_max_width" => format!(
                    "{n} text layers inside a container are missing max_width (e.g.: {preview})"
                ),
                "out_of_canvas" => {
                    format!("{n} layers are outside the canvas bounds (e.g.: {preview})")
                }
                "POSITION_KEYFRAME_AT_ORIGIN" => format!(
                    "{n} layers animate `x`/`y` toward the canvas origin while their static position is elsewhere (e.g.: {preview})"
                ),
                "FLEX_CHILD_XY_IGNORED" => format!(
                    "{n} relative container children specify static x/y (or cx/cy) ignored by flex layout (e.g.: {preview})"
                ),
                "AUDIO_MISSING_TRIM_END" => {
                    format!("{n} audio tracks are missing trim_end_sec (e.g.: {preview})")
                }
                "TEXT_ANCHOR_VS_ALIGN" => format!(
                    "{n} centered-anchor text layers with max_width use text_align=\"left\" (e.g.: {preview})"
                ),
                "TEXT_ALIGN_NEEDS_MAX_WIDTH" => format!(
                    "{n} root text layers use text_align without max_width or matching anchor (e.g.: {preview})"
                ),
                "SVG_MISSING_VIEWBOX" => format!(
                    "{n} inline <svg> layers declare width/height without a viewBox attribute (e.g.: {preview})"
                ),
                "SAFE_ZONE_9_16" => format!(
                    "{n} layers place text outside 9:16 safe band [{top_safe:.0}..{bot_safe:.0}] (risks TikTok/Reels HUD occlusion; e.g.: {preview})"
                ),
                _ => format!("{n} {category} warnings (e.g.: {preview})"),
            };
            out.push(LintWarning {
                code: category,
                path: items[0].0.clone(),
                message: summary,
                fix: fix_for(category),
                affected_paths: items.into_iter().map(|(p, _)| p).collect(),
            });
        }
    }

    collect_25d_preflight_qa(scene, &mut out);
    out
}

fn collect_25d_preflight_qa(scene: &Scene, out: &mut Vec<LintWarning>) {
    let (cw, ch, dur) = (
        scene.canvas.width as f32,
        scene.canvas.height as f32,
        scene.canvas.duration_secs,
    );

    if let Some(world) = &scene.world {
        for (i, layer) in scene.layers.iter().enumerate() {
            if layer.space != LayerSpace::World || layer.depth_slot != Some(DepthSlot::Backdrop) {
                continue;
            }
            let Some((lx, ly, lw, lh)) = static_layer_bounds(layer) else {
                continue;
            };
            let layer_z = layer.effective_depth_z();
            for sample_t in [0.0, dur * 0.5, dur] {
                let cam = world.eval_at(sample_t, dur);
                let tf = crate::renderer::camera25d::compute_plane_camera_transform(
                    cam, layer_z, cw, ch,
                );
                let (x0, y0) = (lx * tf.sx + tf.tx, ly * tf.sy + tf.ty);
                let (x1, y1) = ((lx + lw) * tf.sx + tf.tx, (ly + lh) * tf.sy + tf.ty);
                if x0 > 1.0 || y0 > 1.0 || x1 < cw - 1.0 || y1 < ch - 1.0 {
                    out.push(LintWarning::new(
                        "EDGE_REVEAL",
                        format!("layers[{i}]"),
                        format!(
                            "layers[{i}] (backdrop) exposes canvas void at t={sample_t:.2}s under world camera (projected [{x0:.0}..{x1:.0}, {y0:.0}..{y1:.0}] vs {cw:.0}x{ch:.0})"
                        ),
                        Some("overscale the backdrop plane (e.g. 1.15x) or reduce camera truck/zoom amplitude".to_string()),
                    ));
                    break;
                }
            }
        }
    }

    // PACING_STAGNATION: warn when a >8s contiguous window has zero layer cues and zero animations
    if dur > 8.0 && !scene.layers.is_empty() {
        let mut events = vec![0.0, dur];
        let mut has_any_anim = scene
            .world
            .as_ref()
            .is_some_and(|w| w.preset.is_some() || !w.animations.is_empty());
        for l in &scene.layers {
            events.push(l.start_sec.clamp(0.0, dur));
            if let Some(e) = l.end_sec {
                events.push(e.clamp(0.0, dur));
            }
            has_any_anim |= !l.animations.is_empty();
        }
        if !has_any_anim {
            events.sort_by(f32::total_cmp);
            if let Some(win) = events.windows(2).find(|w| w[1] - w[0] > 8.0) {
                out.push(LintWarning::new(
                    "PACING_STAGNATION",
                    "canvas",
                    format!(
                        "Static hold of {:.1}s ({:.1}s..{:.1}s) with zero layer transitions or animations (>8s retention risk)",
                        win[1] - win[0], win[0], win[1]
                    ),
                    Some("add a camera preset, layer transition, or secondary motion every 3-6 seconds".to_string()),
                ));
            }
        }
    }

    // Warn if a long scene (>30s) explicitly uses `grain_mode: "fine"`
    if dur > 30.0
        && let Some((i, layer)) = scene
            .layers
            .iter()
            .enumerate()
            .find(|(_, l)| l.grain > 0.0 && l.grain_mode == GrainMode::Fine)
    {
        out.push(LintWarning::new(
            "FINE_GRAIN_HIGH_BITRATE",
            format!("layers[{i}]"),
            format!(
                "layers[{i}] uses grain={:.2} with grain_mode=\"fine\" on a {dur:.1}s scene, which breaks H.264 inter-frame compression and inflates file size 5-10x",
                layer.grain
            ),
            Some("switch to \"grain_mode\": \"film\" (default) or omit grain_mode for organic 16mm grain at normal bitrate".to_string()),
        ));
    }
}

fn fix_for(code: &str) -> Option<String> {
    let s = match code {
        "font_size" => "increase font_size above the profile minimum",
        "end_sec" => "lower end_sec to <= canvas.duration_secs",
        "missing_max_width" => "add max_width to the text layer",
        "out_of_canvas" => "move or resize the layer so it intersects the canvas",
        "static_monolithic_svg" => {
            "split into modular Container/Include rigs with pivot_x/pivot_y or use a curated Lottie layer with progress/color_overrides"
        }
        "POSITION_KEYFRAME_AT_ORIGIN" => {
            "position keyframes are absolute: for an offset of d px, animate base+d -> base instead of d -> 0"
        }
        "FLEX_CHILD_XY_IGNORED" => {
            "set position=\"absolute\" on the child to honor static x/y (or cx/cy), or remove static coordinates and use flex alignment/gap/padding"
        }
        "AUDIO_MISSING_TRIM_END" => {
            "set trim_end_sec <= canvas.duration_secs (or trim-end in HTML) on each audio track"
        }
        "TEXT_ANCHOR_VS_ALIGN" => {
            "add text_align=\"center\" (or text-align=\"center\" in HTML) to center-align wrapped text lines"
        }
        "TEXT_ALIGN_NEEDS_MAX_WIDTH" => {
            "add max_width to give text_align a layout box, or set a matching anchor (e.g. anchor=\"center\" or \"top_right\")"
        }
        "SVG_MISSING_VIEWBOX" => {
            "add viewBox=\"0 0 W H\" (exact camelCase) on the <svg> opening tag so width/height scaling works"
        }
        "WEB_ODD_DIMENSIONS" => {
            "set web layer width/height to even pixel dimensions (cef-rs-renderer requires even dimensions for yuv420p); rustren rounds up and crops edge pixels as a safe fallback"
        }
        "CYCLORAMA_TRANSPARENT_CONFLICT" => {
            "set transparent: false to acknowledge the opaque studio cyclorama backdrop, or disable studio_cyclorama to keep alpha compositing"
        }
        "SAFE_ZONE_9_16" => {
            "place 9:16 readable text and hero graphics within the 15%-78% vertical safe band (avoid the top 15% and bottom 22% HUD zones); prefer the 25%-70% center band for hero copy"
        }
        "BEAT_CUT_BLACK_DIP" => {
            "avoid fading all foreground layers from opacity 0 simultaneously at a beat cut; use hard cuts (opacity 1 with slide/scale), overlap outgoing layers by ~0.1s, or start the incoming card/backdrop at opacity >= 0.35"
        }
        _ => return None,
    };
    Some(s.to_string())
}

struct LintCtx {
    canvas_w: f32,
    canvas_h: f32,
    duration_secs: f32,
    min_font_px: f32,
}

fn lint_layers(
    layers: &[Layer],
    ctx: &LintCtx,
    in_container: bool,
    prefix: &str,
    groups: &mut WarningGroups,
) {
    for (i, layer) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        if let Some(end) = layer.end_sec
            && end > ctx.duration_secs + 1e-3
        {
            push_group(
                groups,
                "end_sec",
                &path,
                format!(
                    "{path} end_sec ({end}) > canvas.duration_secs ({})",
                    ctx.duration_secs
                ),
            );
        }

        if let Some((lx, ly, lw, lh)) = static_layer_bounds(layer)
            && !has_xy_animation(layer)
            && (lx + lw <= 0.0 || ly + lh <= 0.0 || lx >= ctx.canvas_w || ly >= ctx.canvas_h)
        {
            push_group(
                groups,
                "out_of_canvas",
                &path,
                format!("{path} outside canvas bounds ({lx:.0},{ly:.0} {lw:.0}x{lh:.0})"),
            );
        }

        check_position_origin_keyframes(layer, &path, in_container, groups);

        if in_container && layer.position == PositionSpec::Relative {
            let (sx, sy) = layer.xy();
            if sx.abs() > 1e-3 || sy.abs() > 1e-3 {
                push_group(
                    groups,
                    "FLEX_CHILD_XY_IGNORED",
                    &path,
                    format!(
                        "{path} is a relative child inside a container with static coordinates ({sx:.0}, {sy:.0}), which flex layout ignores"
                    ),
                );
            }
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
                    push_group(
                        groups,
                        "TEXT_ANCHOR_VS_ALIGN",
                        &path,
                        format!(
                            "{path} text has centered anchor with max_width but text_align=\"left\"; text lines will stay left-aligned inside the box"
                        ),
                    );
                }
                let align_without_box = !in_container
                    && max_width.is_none()
                    && match text_align {
                        TextAlignSpec::Center => !matches!(
                            layer.anchor,
                            AnchorSpec::TopCenter | AnchorSpec::Center | AnchorSpec::BottomCenter
                        ),
                        TextAlignSpec::Right | TextAlignSpec::End => !matches!(
                            layer.anchor,
                            AnchorSpec::TopRight
                                | AnchorSpec::CenterRight
                                | AnchorSpec::BottomRight
                        ),
                        TextAlignSpec::Left | TextAlignSpec::Start => false,
                    };
                if align_without_box {
                    push_group(
                        groups,
                        "TEXT_ALIGN_NEEDS_MAX_WIDTH",
                        &path,
                        format!(
                            "{path} text uses text_align without max_width or matching anchor; without a box width it renders left-aligned starting at x"
                        ),
                    );
                }
                if *font_size < ctx.min_font_px {
                    push_group(
                        groups,
                        "font_size",
                        &path,
                        format!("{path} font_size ({font_size}) < {}px", ctx.min_font_px),
                    );
                }
                if in_container && max_width.is_none() {
                    push_group(
                        groups,
                        "missing_max_width",
                        &path,
                        format!("{path} text inside container missing max_width"),
                    );
                }
            }
            LayerKind::Scene3d {
                studio_cyclorama,
                transparent,
                ..
            } => {
                if *studio_cyclorama && *transparent {
                    push_group(
                        groups,
                        "CYCLORAMA_TRANSPARENT_CONFLICT",
                        &path,
                        format!(
                            "{path} combines studio_cyclorama: true with transparent: true; the solid cyclorama backdrop fills the frame with opaque alpha, overriding transparent compositing"
                        ),
                    );
                }
            }
            LayerKind::Web { width, height, .. } => {
                if width.is_finite() && height.is_finite() && *width > 0.0 && *height > 0.0 {
                    let w = width.round() as u32;
                    let h = height.round() as u32;
                    if !w.is_multiple_of(2) || !h.is_multiple_of(2) {
                        let (even_w, even_h) = crate::cef::even_sidecar_dimensions(w, h);
                        push_group(
                            groups,
                            "WEB_ODD_DIMENSIONS",
                            &path,
                            format!(
                                "{path} web layer dimensions {w}x{h} include odd width/height; cef-rs-renderer requires even dimensions for yuv420p (rustren will request {even_w}x{even_h} and crop the extra edge during compositing)"
                            ),
                        );
                    }
                }
            }
            LayerKind::Container { children, .. } => {
                lint_layers(children, ctx, true, &format!("{path}.children"), groups);
            }
            LayerKind::Svg {
                src, width, height, ..
            } => {
                if (width.is_some() || height.is_some()) && inline_svg_missing_viewbox(src) {
                    push_group(
                        groups,
                        "SVG_MISSING_VIEWBOX",
                        &path,
                        format!(
                            "{path} inline <svg> declares width/height without a case-sensitive viewBox=\"...\" attribute; SVG will render 1:1 instead of scaling"
                        ),
                    );
                }
                let trimmed = src.trim_start();
                if trimmed.starts_with('<')
                    && layer.animations.is_empty()
                    && layer.wave_warp.is_none()
                    && layer.uv_warp.is_none()
                {
                    let shape_count: usize = ["<path", "<circle", "<rect", "<polygon", "<ellipse"]
                        .iter()
                        .map(|t| trimmed.matches(t).count())
                        .sum();
                    if trimmed.len() > 8192 || shape_count >= 40 {
                        push_group(
                            groups,
                            "static_monolithic_svg",
                            &path,
                            format!(
                                "{path} is a complex static monolithic SVG ({shape_count} shapes, {} bytes); split into modular Container/Include rigs or use a curated Lottie layer with progress/color_overrides",
                                trimmed.len()
                            ),
                        );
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

const POSITION_ORIGIN_SNAP_PX: f32 = 24.0;

fn check_position_origin_keyframes(
    layer: &Layer,
    path: &str,
    in_container: bool,
    groups: &mut WarningGroups,
) {
    if in_container && layer.position == PositionSpec::Relative {
        return;
    }
    let (sx, sy) = layer.xy();
    for anim in &layer.animations {
        let (name, base) = match anim.property {
            AnimProperty::X => ("x", sx),
            AnimProperty::Y => ("y", sy),
            _ => continue,
        };
        if anim.expr.is_some() || base.abs() <= POSITION_ORIGIN_SNAP_PX {
            continue;
        }
        let values: Vec<f32> = if anim.keyframes.is_empty() {
            match (&anim.from, &anim.to) {
                (AnimValue::Number(f), AnimValue::Number(t)) => vec![*f, *t],
                _ => continue,
            }
        } else {
            let Some(v) = anim
                .keyframes
                .iter()
                .map(|k| match k.value {
                    AnimValue::Number(n) => Some(n),
                    AnimValue::Color(_) => None,
                })
                .collect()
            else {
                continue;
            };
            v
        };
        if values.len() < 2 || !values.iter().all(|v| v.abs() <= POSITION_ORIGIN_SNAP_PX) {
            continue;
        }
        let (first, last) = (values[0], *values.last().unwrap());
        let delta = last - first;
        push_group(
            groups,
            "POSITION_KEYFRAME_AT_ORIGIN",
            path,
            format!(
                "{path} animates `{name}` {first:.0} -> {last:.0} while the layer's static {name} is {base:.0}; position keyframes are absolute coordinates, not offsets, so this places the layer at the canvas edge instead of nudging it ({:.0}px settle on this layer is {:.0} -> {base:.0})",
                delta.abs(),
                base - delta,
            ),
        );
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
    if s.len() < 4
        || !s[..4].eq_ignore_ascii_case("<svg")
        || !matches!(
            s.as_bytes().get(4),
            Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')
        )
    {
        return false;
    }
    let Some(tag_end) = s.find('>') else {
        return false;
    };
    let open_tag = &s[..=tag_end];
    !open_tag
        .match_indices("viewBox=")
        .any(|(idx, _)| idx > 0 && open_tag.as_bytes()[idx - 1].is_ascii_whitespace())
}

fn is_full_canvas_backdrop(layer: &Layer, ctx: &LintCtx) -> bool {
    if let LayerKind::Rect {
        x,
        y,
        width,
        height,
        ..
    } = &layer.kind
    {
        return *x <= 1.0
            && *y <= 1.0
            && *width >= ctx.canvas_w - 2.0
            && *height >= ctx.canvas_h - 2.0;
    }
    false
}

fn layer_base_opacity(layer: &Layer) -> f32 {
    match &layer.kind {
        LayerKind::Rect { opacity, .. }
        | LayerKind::Text { opacity, .. }
        | LayerKind::Image { opacity, .. }
        | LayerKind::Video { opacity, .. }
        | LayerKind::Svg { opacity, .. }
        | LayerKind::Lottie { opacity, .. }
        | LayerKind::Caption { opacity, .. }
        | LayerKind::Scene3d { opacity, .. }
        | LayerKind::Vector2d { opacity, .. }
        | LayerKind::Web { opacity, .. }
        | LayerKind::Container { opacity, .. } => *opacity,
    }
}

fn check_beat_cut_black_dips(scene: &Scene, ctx: &LintCtx, groups: &mut WarningGroups) {
    let mut cut_times: Vec<f32> = Vec::new();
    for layer in &scene.layers {
        let t = layer.start_sec;
        if t > 0.05
            && t < ctx.duration_secs - 0.05
            && !is_full_canvas_backdrop(layer, ctx)
            && !cut_times.iter().any(|&c| (c - t).abs() < 0.02)
        {
            cut_times.push(t);
        }
    }
    cut_times.sort_by(f32::total_cmp);

    for t_cut in cut_times {
        let mut starting_here = 0usize;
        let mut active_foreground = 0usize;
        let mut any_visible = false;
        let mut first_idx = 0usize;

        for (i, layer) in scene.layers.iter().enumerate() {
            let end = layer.end_sec.unwrap_or(ctx.duration_secs);
            if t_cut < layer.start_sec - 1e-4 || t_cut >= end - 1e-4 {
                continue;
            }
            if is_full_canvas_backdrop(layer, ctx) {
                continue;
            }
            active_foreground += 1;
            if (layer.start_sec - t_cut).abs() < 0.02 {
                if starting_here == 0 {
                    first_idx = i;
                }
                starting_here += 1;
            }
            let base_op = layer_base_opacity(layer);
            let eff_op = crate::animation::eval_property(
                &layer.animations,
                AnimProperty::Opacity,
                t_cut,
                base_op,
            );
            if eff_op > 0.05 {
                any_visible = true;
                break;
            }
        }

        if starting_here >= 2 && active_foreground > 0 && !any_visible {
            let path = format!("layers[{first_idx}]");
            push_group(
                groups,
                "BEAT_CUT_BLACK_DIP",
                &path,
                format!(
                    "beat cut at t={t_cut:.2}s starts {starting_here} foreground layers with all active layers at opacity <= 0.05 (causes a 1-frame dead black dip)"
                ),
            );
        }
    }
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
        LayerKind::Scene3d {
            x,
            y,
            width,
            height,
            ..
        }
        | LayerKind::Vector2d {
            x,
            y,
            width,
            height,
            ..
        }
        | LayerKind::Web {
            x,
            y,
            width,
            height,
            ..
        } => Some((*x, *y, *width, *height)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_flags_beat_cut_black_dip_and_9_16_hud_graphics() {
        let raw = r##"{
            "schema_version": "1.2",
            "canvas": { "width": 1080, "height": 1920, "fps": 24, "duration_secs": 4.0, "background": "#0A0E17" },
            "layers": [
                { "type": "rect", "name": "bg", "x": 0, "y": 0, "width": 1080, "height": 1920, "color": "#0A0E17" },
                { "type": "rect", "name": "hud_bar", "x": 200, "y": 1560, "width": 680, "height": 40, "color": "#38BDF8", "start_sec": 0.0, "end_sec": 1.98 },
                {
                    "type": "rect", "name": "b2_card", "x": 100, "y": 500, "width": 880, "height": 400, "color": "#1E293B",
                    "start_sec": 2.0, "end_sec": 4.0,
                    "animations": [{ "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 2.0, "end_sec": 2.3 }]
                },
                {
                    "type": "text", "name": "b2_title", "x": 140, "y": 600, "content": "BEAT 2", "font_size": 48, "color": "#FFFFFF",
                    "start_sec": 2.0, "end_sec": 4.0,
                    "animations": [{ "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 2.0, "end_sec": 2.3 }]
                }
            ]
        }"##;
        let scene: Scene = serde_json::from_str(raw).unwrap();
        let warnings = collect_lint_warnings_structured(&scene);
        assert!(
            warnings.iter().any(|w| w.code == "BEAT_CUT_BLACK_DIP"),
            "expected BEAT_CUT_BLACK_DIP warning, got: {warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.code == "SAFE_ZONE_9_16" && w.path == "layers[1]"),
            "expected SAFE_ZONE_9_16 warning on bottom HUD graphic, got: {warnings:?}"
        );
    }
}
