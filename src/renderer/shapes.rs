use anyhow::Result;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};

use super::fx::splitmix64;
use super::layout::{LayoutBox, apply_anchor, build_pivot_transform_with_skew, resolve_xy};
use super::parse_hex_color;
use super::svg_draw::{build_progress_stroke_dash, build_rounded_rect, draw_styled_path};
use crate::animation::{eval_color_property, eval_property};
use crate::assets::AssetStore;
use crate::schema::{AnimProperty, Layer, LayerKind, ParticleShapeSpec};

fn eval_morphed_path_points(
    base: &[[f32; 2]],
    keyframes: &[crate::schema::PathKeyframe],
    time_sec: f32,
) -> Vec<[f32; 2]> {
    if keyframes.is_empty() {
        return base.to_vec();
    }
    if time_sec <= keyframes[0].time || keyframes.len() == 1 {
        return keyframes[0].points.clone();
    }
    let last = &keyframes[keyframes.len() - 1];
    if time_sec >= last.time {
        return last.points.clone();
    }
    for win in keyframes.windows(2) {
        let (a, b) = (&win[0], &win[1]);
        if time_sec >= a.time && time_sec <= b.time {
            let span = (b.time - a.time).max(1e-6);
            let raw_t = ((time_sec - a.time) / span).clamp(0.0, 1.0);
            let eased = crate::animation::apply_easing(raw_t, b.easing);
            let len = a.points.len().min(b.points.len());
            return (0..len)
                .map(|i| {
                    [
                        a.points[i][0] + (b.points[i][0] - a.points[i][0]) * eased,
                        a.points[i][1] + (b.points[i][1] - a.points[i][1]) * eased,
                    ]
                })
                .collect();
        }
    }
    last.points.clone()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_rect_layer(
    layer: &Layer,
    time_sec: f32,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Rect {
            x,
            y,
            width: w,
            height: h,
            radius,
            color,
            gradient,
            border_color,
            border_width,
            path_progress,
            stroke_dashoffset,
            opacity,
            scale,
            rotation,
        } => {
            let base_w = layout_override.map(|b| b.w).unwrap_or(*w);
            let base_h = layout_override.map(|b| b.h).unwrap_or(*h);

            let (x, y) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let w = eval_property(&layer.animations, AnimProperty::Width, time_sec, base_w);
            let h = eval_property(&layer.animations, AnimProperty::Height, time_sec, base_h);
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                * parent_opacity;
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let eff_sx = s * eval_property(
                &layer.animations,
                AnimProperty::ScaleX,
                time_sec,
                layer.scale_x,
            );
            let eff_sy = s * eval_property(
                &layer.animations,
                AnimProperty::ScaleY,
                time_sec,
                layer.scale_y,
            );
            let rot = eval_property(
                &layer.animations,
                AnimProperty::Rotation,
                time_sec,
                *rotation,
            );
            let eff_color = eval_color_property(
                &layer.animations,
                AnimProperty::Color,
                time_sec,
                Some(color),
            )
            .unwrap_or_else(|| color.clone());
            let eff_border_color = eval_color_property(
                &layer.animations,
                AnimProperty::BorderColor,
                time_sec,
                border_color.as_deref(),
            );
            let prog = eval_property(
                &layer.animations,
                AnimProperty::PathProgress,
                time_sec,
                *path_progress,
            )
            .clamp(0.0, 1.0);
            let has_offset_anim = layer
                .animations
                .iter()
                .any(|a| a.property == AnimProperty::StrokeDashoffset);
            let dash_offset = if stroke_dashoffset.is_some() || has_offset_anim {
                Some(eval_property(
                    &layer.animations,
                    AnimProperty::StrokeDashoffset,
                    time_sec,
                    stroke_dashoffset.unwrap_or(0.0),
                ))
            } else {
                None
            };

            if w <= 0.0 || h <= 0.0 || op <= 0.0 || eff_sx <= 0.0 || eff_sy <= 0.0 {
                return Ok(());
            }

            let eff_radius =
                eval_property(&layer.animations, AnimProperty::Radius, time_sec, *radius).max(0.0);
            let (x, y) = apply_anchor(x, y, w, h, layer.anchor);
            let sk_x = eval_property(
                &layer.animations,
                AnimProperty::SkewX,
                time_sec,
                layer.skew_x,
            );
            let sk_y = eval_property(
                &layer.animations,
                AnimProperty::SkewY,
                time_sec,
                layer.skew_y,
            );
            if let Some(path) = build_rounded_rect(x, y, w, h, eff_radius) {
                let xform = build_pivot_transform_with_skew(
                    x,
                    y,
                    w,
                    h,
                    eff_sx,
                    eff_sy,
                    rot,
                    sk_x,
                    sk_y,
                    layer.pivot_x,
                    layer.pivot_y,
                );
                let perimeter = 2.0 * (w + h);
                let stroke_dash = build_progress_stroke_dash(perimeter, prog, dash_offset, None);
                draw_styled_path(
                    pixmap,
                    &path,
                    x,
                    y,
                    w,
                    h,
                    Some(&eff_color),
                    gradient.as_ref(),
                    eff_border_color.as_deref(),
                    *border_width,
                    stroke_dash,
                    op,
                    xform.post_concat(parent_transform),
                )?;
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_circle_layer(
    layer: &Layer,
    time_sec: f32,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Circle {
            cx,
            cy,
            r,
            color,
            gradient,
            border_color,
            border_width,
            path_progress,
            stroke_dashoffset,
            opacity,
            scale,
        } => {
            let cx_base_offset = layout_override
                .map(|b| b.x + b.w * 0.5 - *cx)
                .unwrap_or(0.0);
            let cy_base_offset = layout_override
                .map(|b| b.y + b.h * 0.5 - *cy)
                .unwrap_or(0.0);

            let cx = cx_base_offset
                + eval_property(&layer.animations, AnimProperty::Cx, time_sec, *cx)
                + eval_property(&layer.animations, AnimProperty::X, time_sec, 0.0);
            let cy = cy_base_offset
                + eval_property(&layer.animations, AnimProperty::Cy, time_sec, *cy)
                + eval_property(&layer.animations, AnimProperty::Y, time_sec, 0.0);
            let scale_val = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let scale_x = eval_property(
                &layer.animations,
                AnimProperty::ScaleX,
                time_sec,
                layer.scale_x,
            );
            let scale_y = eval_property(
                &layer.animations,
                AnimProperty::ScaleY,
                time_sec,
                layer.scale_y,
            );
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                * parent_opacity;
            let r = eval_property(&layer.animations, AnimProperty::R, time_sec, *r) * scale_val;
            let eff_color = eval_color_property(
                &layer.animations,
                AnimProperty::Color,
                time_sec,
                Some(color),
            )
            .unwrap_or_else(|| color.clone());
            let eff_border_color = eval_color_property(
                &layer.animations,
                AnimProperty::BorderColor,
                time_sec,
                border_color.as_deref(),
            );
            let prog = eval_property(
                &layer.animations,
                AnimProperty::PathProgress,
                time_sec,
                *path_progress,
            )
            .clamp(0.0, 1.0);
            let has_offset_anim = layer
                .animations
                .iter()
                .any(|a| a.property == AnimProperty::StrokeDashoffset);
            let dash_offset = if stroke_dashoffset.is_some() || has_offset_anim {
                Some(eval_property(
                    &layer.animations,
                    AnimProperty::StrokeDashoffset,
                    time_sec,
                    stroke_dashoffset.unwrap_or(0.0),
                ))
            } else {
                None
            };

            if r <= 0.0 || op <= 0.0 || scale_x <= 0.0 || scale_y <= 0.0 {
                return Ok(());
            }

            let xform = build_pivot_transform_with_skew(
                cx - r,
                cy - r,
                r * 2.0,
                r * 2.0,
                scale_x,
                scale_y,
                0.0,
                0.0,
                0.0,
                layer.pivot_x,
                layer.pivot_y,
            );

            if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
                let circumference = 2.0 * std::f32::consts::PI * r;
                let stroke_dash =
                    build_progress_stroke_dash(circumference, prog, dash_offset, None);
                draw_styled_path(
                    pixmap,
                    &path,
                    cx - r,
                    cy - r,
                    r * 2.0,
                    r * 2.0,
                    Some(&eff_color),
                    gradient.as_ref(),
                    eff_border_color.as_deref(),
                    *border_width,
                    stroke_dash,
                    op,
                    xform.post_concat(parent_transform),
                )?;
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_path_layer(
    layer: &Layer,
    time_sec: f32,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Path {
            x,
            y,
            points,
            morph_keyframes,
            closed,
            smooth,
            color,
            gradient,
            border_color,
            border_width,
            opacity,
            rotation,
            scale,
        } => {
            let eff_pts = eval_morphed_path_points(points, morph_keyframes, time_sec);
            if eff_pts.len() >= 2 {
                let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
                let sc = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
                let sx = eval_property(
                    &layer.animations,
                    AnimProperty::ScaleX,
                    time_sec,
                    layer.scale_x,
                ) * sc;
                let sy = eval_property(
                    &layer.animations,
                    AnimProperty::ScaleY,
                    time_sec,
                    layer.scale_y,
                ) * sc;
                let rot = eval_property(
                    &layer.animations,
                    AnimProperty::Rotation,
                    time_sec,
                    *rotation,
                );
                let op =
                    (eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                        * parent_opacity)
                        .clamp(0.0, 1.0);
                if op > 0.001 {
                    let mut pb = PathBuilder::new();
                    let (mut min_x, mut min_y, mut max_x, mut max_y) =
                        (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                    for p in &eff_pts {
                        min_x = min_x.min(p[0]);
                        min_y = min_y.min(p[1]);
                        max_x = max_x.max(p[0]);
                        max_y = max_y.max(p[1]);
                    }
                    pb.move_to(eff_pts[0][0], eff_pts[0][1]);
                    if *smooth && eff_pts.len() >= 3 {
                        for i in 1..eff_pts.len() - 1 {
                            let mx = (eff_pts[i][0] + eff_pts[i + 1][0]) * 0.5;
                            let my = (eff_pts[i][1] + eff_pts[i + 1][1]) * 0.5;
                            pb.quad_to(eff_pts[i][0], eff_pts[i][1], mx, my);
                        }
                        let last = eff_pts[eff_pts.len() - 1];
                        pb.line_to(last[0], last[1]);
                    } else {
                        for p in &eff_pts[1..] {
                            pb.line_to(p[0], p[1]);
                        }
                    }
                    if *closed {
                        pb.close();
                    }
                    if let Some(path) = pb.finish() {
                        let bw = (max_x - min_x).max(1.0);
                        let bh = (max_y - min_y).max(1.0);
                        let px = min_x + bw * layer.pivot_x;
                        let py = min_y + bh * layer.pivot_y;
                        let local_tf = Transform::from_translate(-px, -py)
                            .post_scale(sx, sy)
                            .post_rotate(rot)
                            .post_translate(rx + px, ry + py);
                        let eff_color = eval_color_property(
                            &layer.animations,
                            AnimProperty::Color,
                            time_sec,
                            color.as_deref(),
                        );
                        let eff_border = eval_color_property(
                            &layer.animations,
                            AnimProperty::BorderColor,
                            time_sec,
                            border_color.as_deref(),
                        );
                        draw_styled_path(
                            pixmap,
                            &path,
                            min_x,
                            min_y,
                            bw,
                            bh,
                            eff_color.as_deref(),
                            gradient.as_ref(),
                            eff_border.as_deref(),
                            *border_width,
                            None,
                            op,
                            local_tf.post_concat(parent_transform),
                        )?;
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_waveform_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Waveform {
            x,
            y,
            width,
            height,
            bars,
            bar_gap,
            color,
            seed,
            speed,
            audio_src,
            audio_offset_sec,
            sensitivity,
            opacity,
            rotation,
            scale,
        } => {
            let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let base_w = layout_override.map(|b| b.w).unwrap_or(*width);
            let base_h = layout_override.map(|b| b.h).unwrap_or(*height);
            let sc = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let w = eval_property(&layer.animations, AnimProperty::Width, time_sec, base_w) * sc;
            let h = eval_property(&layer.animations, AnimProperty::Height, time_sec, base_h) * sc;
            let op = (eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                * parent_opacity)
                .clamp(0.0, 1.0);
            let rot = eval_property(
                &layer.animations,
                AnimProperty::Rotation,
                time_sec,
                *rotation,
            );

            let num_bars = (*bars).max(1);
            let gap = (*bar_gap).max(0.0);
            let total_gap = gap * (num_bars.saturating_sub(1) as f32);
            let bar_w = ((w - total_gap) / (num_bars as f32)).max(1.0);

            let eff_color = eval_color_property(
                &layer.animations,
                AnimProperty::Color,
                time_sec,
                Some(color),
            )
            .unwrap_or_else(|| color.clone());
            let col = parse_hex_color(&eff_color, op)?;
            let mut paint = Paint::default();
            paint.set_color(col);
            paint.anti_alias = true;

            let tf = Transform::from_rotate_at(rot, rx + w * 0.5, ry + h * 0.5);

            let audio_amps = audio_src
                .as_deref()
                .and_then(|s| assets.audio_envelopes.get(s))
                .map(|pcm| {
                    crate::encoder::sample_waveform_bars(
                        pcm,
                        8000,
                        time_sec + *audio_offset_sec,
                        num_bars,
                        *sensitivity,
                    )
                });

            for i in 0..num_bars {
                let amp = if let Some(ref amps) = audio_amps {
                    amps[i]
                } else {
                    let phase = ((*seed as f32) * 0.137 + (i as f32) * 0.73)
                        + time_sec * (*speed) * (2.5 + ((i % 5) as f32) * 0.45);
                    0.18 + 0.82 * (0.5 + 0.5 * phase.sin() * (phase * 0.41).cos()).abs()
                };
                let bh = (h * amp).max(2.0);
                let bx = rx + (i as f32) * (bar_w + gap);
                let by = ry + (h - bh) * 0.5;
                if let Some(rect) = Rect::from_xywh(bx, by, bar_w, bh) {
                    let mut pb = PathBuilder::new();
                    pb.push_rect(rect);
                    if let Some(path) = pb.finish() {
                        pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_particles_layer(
    layer: &Layer,
    time_sec: f32,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Particles {
            x,
            y,
            width,
            height,
            count,
            seed,
            speed,
            gravity,
            spread,
            angle,
            size,
            color,
            colors,
            shape,
            opacity,
            rotation,
            scale,
        } => {
            let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let base_w = layout_override.map(|b| b.w).unwrap_or(*width);
            let base_h = layout_override.map(|b| b.h).unwrap_or(*height);
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let w = eval_property(&layer.animations, AnimProperty::Width, time_sec, base_w) * s;
            let h = eval_property(&layer.animations, AnimProperty::Height, time_sec, base_h) * s;
            let op = (eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                * parent_opacity)
                .clamp(0.0, 1.0);
            let rot = eval_property(
                &layer.animations,
                AnimProperty::Rotation,
                time_sec,
                *rotation,
            );
            if op <= 0.0 || w <= 0.0 || h <= 0.0 || *count == 0 {
                return Ok(());
            }

            let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);
            let ox = rx + w * 0.5;
            let oy = ry + h * 0.5;
            let local_t = (time_sec - layer.start_sec).max(0.0);

            const DEFAULT_CONFETTI_COLORS: [&str; 5] =
                ["#f59e0b", "#38bdf8", "#ec4899", "#22c55e", "#a855f7"];
            let palette: Vec<Color> = if !colors.is_empty() {
                colors
                    .iter()
                    .map(|c| parse_hex_color(c, op))
                    .collect::<Result<Vec<_>>>()?
            } else if *shape == ParticleShapeSpec::Confetti && color == "#FFFFFF" {
                DEFAULT_CONFETTI_COLORS
                    .iter()
                    .map(|c| parse_hex_color(c, op))
                    .collect::<Result<Vec<_>>>()?
            } else {
                vec![parse_hex_color(color, op)?]
            };

            let mut paint = Paint {
                anti_alias: true,
                ..Paint::default()
            };

            for i in 0..*count {
                let h0 = splitmix64(*seed ^ (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let h1 = splitmix64(h0);
                let h2 = splitmix64(h1);
                let h3 = splitmix64(h2);

                let u0 = ((h0 & 0xFFFF) as f32) / 65535.0;
                let u1 = ((h1 & 0xFFFF) as f32) / 65535.0;
                let u2 = ((h2 & 0xFFFF) as f32) / 65535.0;
                let u3 = ((h3 & 0xFFFF) as f32) / 65535.0;

                let theta = (angle + (u0 - 0.5) * spread).to_radians();
                let v0 = (80.0 + u1 * 180.0) * speed;
                let vx = theta.cos() * v0;
                let vy = theta.sin() * v0;

                let px0 = ox + (u2 - 0.5) * w * 0.12;
                let py0 = oy + (u3 - 0.5) * h * 0.12;
                let px = px0 + vx * local_t;
                let py = py0 + vy * local_t + 0.5 * gravity * local_t * local_t;
                let ps = (size * (0.65 + 0.7 * u2) * s).max(1.5);

                paint.set_color(palette[(h1 as usize) % palette.len()]);
                match shape {
                    ParticleShapeSpec::Circle => {
                        if let Some(path) = PathBuilder::from_circle(px, py, ps * 0.5) {
                            pixmap.fill_path(
                                &path,
                                &paint,
                                FillRule::Winding,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                    ParticleShapeSpec::Rect | ParticleShapeSpec::Confetti => {
                        let p_rot = rot + (u2 - 0.5) * 360.0 + (u3 - 0.5) * 540.0 * local_t;
                        let (rw, rh) = if *shape == ParticleShapeSpec::Confetti {
                            let flutter = (p_rot * 2.0).to_radians().cos().abs().max(0.25);
                            (ps * 1.4, ps * 0.65 * flutter)
                        } else {
                            (ps, ps)
                        };
                        if let Some(rect) = Rect::from_xywh(px - rw * 0.5, py - rh * 0.5, rw, rh) {
                            let mut pb = PathBuilder::new();
                            pb.push_rect(rect);
                            if let Some(path) = pb.finish() {
                                let tf = Transform::from_rotate_at(p_rot, px, py);
                                pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
                            }
                        }
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
