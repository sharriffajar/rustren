use anyhow::Result;
use tiny_skia::{Pixmap, Transform};

use super::layout::{LayoutBox, apply_anchor, build_pivot_transform_with_skew, resolve_xy};
use super::svg_draw::{build_progress_stroke_dash, build_rounded_rect, draw_styled_path};
use crate::animation::{eval_color_property, eval_property};
use crate::schema::{AnimProperty, Layer, LayerKind};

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

