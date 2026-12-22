mod animator;
mod dynamic;
mod raster;
mod shaping;
mod system_fonts;

use anyhow::Result;
use cosmic_text::{FontSystem, SwashCache};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::animation::{eval_color_property, eval_property};
use crate::schema::{AnimProperty, Layer, LayerKind, TextAlignSpec, TextSpan};

use super::layout::{LayoutBox, apply_anchor, build_pivot_transform_with_skew, resolve_xy};

pub(super) use dynamic::resolve_dynamic_text;
pub(super) use raster::{clear_text_raster_cache, get_text_cache_stats, reset_text_cache_stats};
pub(super) use shaping::{
    clear_text_measure_cache, is_rtl_content, measure_text_size, measure_text_size_and_lines,
    resolve_text_box_width,
};
pub(super) use system_fonts::load_android_system_font_fallback;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_text_layer(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    let LayerKind::Text {
        x,
        y,
        content,
        dynamic,
        spans,
        font_size,
        line_height,
        letter_spacing,
        font_family,
        font_weight,
        text_align,
        direction,
        color,
        gradient,
        outline,
        opacity,
        max_width,
        scale,
        text_animator,
    } = &layer.kind
    else {
        return Ok(());
    };

    let effective_max_w = max_width.or_else(|| layout_override.map(|b| b.w));

    let (x, y) = resolve_xy(layer, layout_override, *x, *y, time_sec);
    let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
        * parent_opacity;
    let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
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

    if op <= 0.0 || s <= 0.0 || scale_x <= 0.0 || scale_y <= 0.0 {
        return Ok(());
    }

    let eff_color = eval_color_property(
        &layer.animations,
        AnimProperty::Color,
        time_sec,
        Some(color),
    )
    .unwrap_or_else(|| color.clone());
    let resolved_content =
        resolve_dynamic_text(layer, content, dynamic.as_ref(), time_sec, scene_duration);
    let effective_spans: &[TextSpan] = if dynamic.is_some() { &[] } else { spans };
    let (mw, mh) = measure_text_size(
        font_system,
        &resolved_content,
        effective_spans,
        *font_size,
        *line_height,
        *letter_spacing,
        font_family.as_deref(),
        *font_weight,
        effective_max_w,
        s,
    );
    let bw = resolve_text_box_width(layout_override, effective_max_w, mw, *text_align);
    let (x, y) = apply_anchor(x, y, bw, mh, layer.anchor);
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
    let text_xform = build_pivot_transform_with_skew(
        x,
        y,
        bw,
        mh,
        scale_x,
        scale_y,
        0.0,
        sk_x,
        sk_y,
        layer.pivot_x,
        layer.pivot_y,
    );

    let is_rtl_text = is_rtl_content(&resolved_content, effective_spans, *direction);
    let use_fx_buffer = gradient.is_some() || outline.as_ref().is_some_and(|o| o.width > 0.0);
    let aligned_nontrivial = match text_align {
        TextAlignSpec::Left => false,
        TextAlignSpec::Center | TextAlignSpec::Right => true,
        TextAlignSpec::Start => is_rtl_text,
        TextAlignSpec::End => !is_rtl_text,
    };
    let buf_w = if let Some(mw) = effective_max_w {
        mw
    } else if let Some(b) = layout_override {
        b.w
    } else if aligned_nontrivial {
        // Center/right alignment must be measured against the text box itself;
        // using the canvas width here shifts the glyphs away from the anchor.
        bw.max(1.0)
    } else {
        (bw + 16.0).max(64.0)
    };
    // Always rasterize FX buffers (outline/gradient) at full opacity and apply
    // layer opacity when compositing `final_pm`. Baking `op` into both fill and
    // outline causes outlines to bleed through translucent glyphs and busts the
    // raster cache on every fade frame.
    let (op_key, raster_op) = (255u8, 1.0);

    let entry = raster::get_or_rasterize_text(
        font_system,
        swash_cache,
        &resolved_content,
        effective_spans,
        *font_size,
        *line_height,
        *letter_spacing,
        font_family.as_deref(),
        *font_weight,
        *text_align,
        *direction,
        is_rtl_text,
        &eff_color,
        gradient.as_ref(),
        outline.as_ref(),
        buf_w,
        s,
        op_key,
        raster_op,
        use_fx_buffer,
        bw,
        mh,
    )?;

    if let Some(anim) = text_animator.as_ref() {
        return animator::render_animated_text(
            anim,
            entry,
            font_system,
            pixmap,
            &resolved_content,
            effective_spans,
            *font_size,
            *line_height,
            font_family.as_deref(),
            *font_weight,
            *text_align,
            *direction,
            &eff_color,
            raster_op,
            buf_w,
            s,
            use_fx_buffer,
            x,
            y,
            op,
            layer.start_sec,
            time_sec,
            text_xform,
            parent_transform,
        );
    }

    if let Some((pm_arc, ox, oy, needs_op)) = entry {
        let base_x = if use_fx_buffer {
            x + ox
        } else {
            (x as i32) as f32 + ox
        };
        let base_y = if use_fx_buffer {
            y + oy
        } else {
            (y as i32) as f32 + oy
        };
        let dst_xform = if sk_x == 0.0
            && sk_y == 0.0
            && (scale_x - 1.0).abs() < 1e-6
            && (scale_y - 1.0).abs() < 1e-6
        {
            Transform::from_translate(base_x, base_y).post_concat(parent_transform)
        } else {
            Transform::from_translate(base_x, base_y)
                .post_concat(text_xform)
                .post_concat(parent_transform)
        };
        let paint = PixmapPaint {
            opacity: if needs_op { op.clamp(0.0, 1.0) } else { 1.0 },
            quality: if sk_x == 0.0
                && sk_y == 0.0
                && (scale_x - 1.0).abs() < 1e-6
                && (scale_y - 1.0).abs() < 1e-6
            {
                FilterQuality::Nearest
            } else {
                FilterQuality::Bilinear
            },
            ..PixmapPaint::default()
        };
        pixmap.draw_pixmap(0, 0, pm_arc.as_ref().as_ref(), &paint, dst_xform, None);
    }
    Ok(())
}
