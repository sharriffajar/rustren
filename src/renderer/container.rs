use anyhow::{Result, anyhow};
use cosmic_text::{FontSystem, SwashCache};
use tiny_skia::{FillRule, FilterQuality, Mask, Pixmap, PixmapPaint, Transform};

use super::cache;
use super::layout::{
    LayoutBox, apply_anchor, build_pivot_transform_with_skew, compute_flex_layout,
    effective_end_sec, resolve_child_timelines, resolve_xy,
};
use super::svg_draw::{build_rounded_rect, draw_styled_path};
use super::text;
use crate::animation::{eval_color_property, eval_property};
use crate::assets::AssetStore;
use crate::schema::{AnimProperty, Layer, LayerKind};

/// Soften the edge of a container clip mask so it fades out over `radius`
/// pixels instead of a hard cut (rack-focus / vignette / scrim looks).
/// Samples outside the mask count as transparent, so the outer boundary fades.
fn feather_mask_alpha(mask: &mut Mask, radius: f32) {
    let w = mask.width() as i32;
    let h = mask.height() as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let r = radius.round().clamp(1.0, 64.0) as i32;
    let cnt = (2 * r + 1) as u32;
    let data = mask.data_mut();
    let mut tmp = vec![0u8; data.len()];

    for y in 0..h {
        let row = (y * w) as usize;
        let mut sum: u32 = 0;
        for dx in -r..=r {
            if dx >= 0 && dx < w {
                sum += data[row + dx as usize] as u32;
            }
        }
        for x in 0..w {
            tmp[row + x as usize] = (sum / cnt) as u8;
            let out_x = x - r;
            if out_x >= 0 && out_x < w {
                sum -= data[row + out_x as usize] as u32;
            }
            let in_x = x + r + 1;
            if in_x >= 0 && in_x < w {
                sum += data[row + in_x as usize] as u32;
            }
        }
    }

    for x in 0..w {
        let mut sum: u32 = 0;
        for dy in 0..=2 * r {
            let sy = dy - r;
            if sy >= 0 && sy < h {
                sum += tmp[(sy * w + x) as usize] as u32;
            }
        }
        for y in 0..h {
            data[(y * w + x) as usize] = (sum / cnt) as u8;
            let out_y = y - r;
            if out_y >= 0 && out_y < h {
                sum -= tmp[(out_y * w + x) as usize] as u32;
            }
            let in_y = y + r + 1;
            if in_y >= 0 && in_y < h {
                sum += tmp[(in_y * w + x) as usize] as u32;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_caption_layer(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Caption {
            x,
            y,
            src,
            cues,
            preset,
            font_size,
            line_height,
            font_family,
            font_weight,
            text_align,
            color,
            highlight_color,
            background,
            padding,
            radius,
            outline,
            max_width,
            opacity,
            scale,
        } => {
            let cue_slice: &[crate::schema::CaptionCue] = if !cues.is_empty() {
                cues.as_slice()
            } else if let Some(s) = src.as_deref()
                && let Some(loaded) = assets.captions.get(s)
            {
                loaded.as_slice()
            } else {
                &[]
            };
            if let Some(cue) = crate::captions::active_cue_at(cue_slice, time_sec) {
                let eff_op =
                    (eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                        * parent_opacity)
                        .clamp(0.0, 1.0);
                if eff_op > 0.001 {
                    let eff_scale =
                        eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
                    let eff_max_w =
                        max_width.unwrap_or_else(|| (pixmap.width() as f32 * 0.84).max(120.0));
                    let spans: Vec<crate::schema::TextSpan> =
                        if !cue.words.is_empty() && preset == "karaoke" {
                            cue.words
                                .iter()
                                .enumerate()
                                .map(|(wi, w)| {
                                    let active = time_sec >= w.start_sec && time_sec < w.end_sec;
                                    let txt = if wi + 1 < cue.words.len() {
                                        format!("{} ", w.text)
                                    } else {
                                        w.text.clone()
                                    };
                                    crate::schema::TextSpan {
                                        text: txt,
                                        color: Some(if active {
                                            highlight_color.clone()
                                        } else {
                                            color.clone()
                                        }),
                                        font_weight: None,
                                        font_family: None,
                                        font_size: None,
                                    }
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };

                    let (tw, th) = text::measure_text_size(
                        font_system,
                        &cue.text,
                        &spans,
                        *font_size,
                        *line_height,
                        0.0,
                        font_family.as_deref(),
                        *font_weight,
                        Some(eff_max_w),
                        eff_scale,
                    );
                    let box_w = text::resolve_text_box_width(
                        layout_override,
                        Some(eff_max_w),
                        tw,
                        *text_align,
                    );
                    let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
                    let (box_x, box_y) = match layer.anchor {
                        crate::schema::AnchorSpec::TopLeft => (rx, ry),
                        crate::schema::AnchorSpec::TopCenter => (rx - box_w * 0.5, ry),
                        crate::schema::AnchorSpec::TopRight => (rx - box_w, ry),
                        crate::schema::AnchorSpec::CenterLeft => (rx, ry - th * 0.5),
                        crate::schema::AnchorSpec::Center => (rx - box_w * 0.5, ry - th * 0.5),
                        crate::schema::AnchorSpec::CenterRight => (rx - box_w, ry - th * 0.5),
                        crate::schema::AnchorSpec::BottomLeft => (rx, ry - th),
                        crate::schema::AnchorSpec::BottomCenter => (rx - box_w * 0.5, ry - th),
                        crate::schema::AnchorSpec::BottomRight => (rx - box_w, ry - th),
                    };
                    let tx = match *text_align {
                        crate::schema::TextAlignSpec::Left
                        | crate::schema::TextAlignSpec::Start => box_x,
                        crate::schema::TextAlignSpec::Center => box_x + (box_w - tw).max(0.0) * 0.5,
                        crate::schema::TextAlignSpec::Right | crate::schema::TextAlignSpec::End => {
                            box_x + (box_w - tw).max(0.0)
                        }
                    };
                    let ty = box_y;

                    if preset != "clean"
                        && let Some(bg) = background.as_deref()
                    {
                        let pad = (*padding).max(0.0) * eff_scale;
                        let bx = tx - pad;
                        let by = ty - pad * 0.65;
                        let bw = tw + pad * 2.0;
                        let bh = th + pad * 1.3;
                        if bw > 1.0
                            && bh > 1.0
                            && let Some(path) =
                                build_rounded_rect(bx, by, bw, bh, (*radius).max(0.0) * eff_scale)
                        {
                            draw_styled_path(
                                pixmap,
                                &path,
                                bx,
                                by,
                                bw,
                                bh,
                                Some(bg),
                                None,
                                None,
                                0.0,
                                None,
                                eff_op,
                                parent_transform,
                            )?;
                        }
                    }

                    let mut synth = layer.clone();
                    synth.kind = LayerKind::Text {
                        x: *x,
                        y: *y,
                        content: cue.text.clone(),
                        spans,
                        dynamic: None,
                        text_animator: None,
                        direction: crate::schema::TextDirectionSpec::Auto,
                        font_size: *font_size,
                        line_height: *line_height,
                        letter_spacing: 0.0,
                        font_family: font_family.clone(),
                        font_weight: *font_weight,
                        text_align: *text_align,
                        color: color.clone(),
                        gradient: None,
                        outline: outline.clone(),
                        opacity: *opacity,
                        scale: *scale,
                        max_width: Some(eff_max_w),
                    };
                    text::render_text_layer(
                        &synth,
                        scene_duration,
                        time_sec,
                        font_system,
                        swash_cache,
                        pixmap,
                        layout_override,
                        parent_opacity,
                        parent_transform,
                    )?;
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_container_layer(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Container {
            x,
            y,
            width,
            height,
            layout,
            background,
            gradient,
            border_color,
            border_width,
            radius,
            opacity,
            scale,
            rotation,
            clip,
            clip_feather,
            cascade_opacity,
            timeline,
            stagger_secs,
            children,
        } => {
            let (cx, cy) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let has_w_anim = layer
                .animations
                .iter()
                .any(|a| a.property == AnimProperty::Width);
            let has_h_anim = layer
                .animations
                .iter()
                .any(|a| a.property == AnimProperty::Height);
            let target_w = if let Some(b) = layout_override {
                Some(if has_w_anim {
                    eval_property(&layer.animations, AnimProperty::Width, time_sec, b.w)
                } else {
                    b.w
                })
            } else {
                width.map(|w| eval_property(&layer.animations, AnimProperty::Width, time_sec, w))
            };
            let target_h = if let Some(b) = layout_override {
                Some(if has_h_anim {
                    eval_property(&layer.animations, AnimProperty::Height, time_sec, b.h)
                } else {
                    b.h
                })
            } else {
                height.map(|h| eval_property(&layer.animations, AnimProperty::Height, time_sec, h))
            };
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

            if op <= 0.0 || eff_sx <= 0.0 || eff_sy <= 0.0 {
                return Ok(());
            }

            let (cw, ch, child_boxes) =
                compute_flex_layout(target_w, target_h, layout, children, font_system, time_sec)?;

            if cw <= 0.0 || ch <= 0.0 {
                return Ok(());
            }

            let (cx, cy) = apply_anchor(cx, cy, cw, ch, layer.anchor);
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
            let xform = build_pivot_transform_with_skew(
                cx,
                cy,
                cw,
                ch,
                eff_sx,
                eff_sy,
                rot,
                sk_x,
                sk_y,
                layer.pivot_x,
                layer.pivot_y,
            );

            let eff_bg = eval_color_property(
                &layer.animations,
                AnimProperty::Color,
                time_sec,
                background.as_deref(),
            );
            let eff_border = eval_color_property(
                &layer.animations,
                AnimProperty::BorderColor,
                time_sec,
                border_color.as_deref(),
            );

            let eff_radius =
                eval_property(&layer.animations, AnimProperty::Radius, time_sec, *radius).max(0.0);
            if (eff_bg.is_some() || gradient.is_some() || eff_border.is_some())
                && let Some(path) = build_rounded_rect(cx, cy, cw, ch, eff_radius)
            {
                draw_styled_path(
                    pixmap,
                    &path,
                    cx,
                    cy,
                    cw,
                    ch,
                    eff_bg.as_deref(),
                    gradient.as_ref(),
                    eff_border.as_deref(),
                    *border_width,
                    None,
                    op,
                    xform.post_concat(parent_transform),
                )?;
            }

            let container_end = effective_end_sec(layer, scene_duration);
            let child_timelines = resolve_child_timelines(
                *timeline,
                layer.start_sec,
                container_end,
                time_sec,
                scene_duration,
                *stagger_secs,
                children,
            );
            let mut active_children: Vec<(&Layer, LayoutBox, f32, f32, bool, f32)> = children
                .iter()
                .zip(child_boxes)
                .zip(child_timelines)
                .filter_map(|((child, cbox), c_time)| {
                    c_time.map(|(ct, cdur, skip_win)| {
                        let z = eval_property(
                            &child.animations,
                            AnimProperty::ZIndex,
                            ct,
                            child.z_index,
                        );
                        (child, cbox, ct, cdur, skip_win, z)
                    })
                })
                .collect();
            if active_children.iter().any(|(_, _, _, _, _, z)| *z != 0.0) {
                active_children.sort_by(|a, b| a.5.total_cmp(&b.5));
            }

            if *clip {
                let pw = (cw.ceil() as u32).max(1);
                let ph = (ch.ceil() as u32).max(1);
                let mut child_pixmap = cache::ScratchPixmap::new(pw, ph)
                    .ok_or_else(|| anyhow!("Failed to allocate container pixmap {}x{}", pw, ph))?;
                for (child, cbox, ct, cdur, skip_win, _) in active_children {
                    let local_box = LayoutBox {
                        x: cbox.x,
                        y: cbox.y,
                        w: cbox.w,
                        h: cbox.h,
                        parent_x: 0.0,
                        parent_y: 0.0,
                    };
                    super::render_layer_with_transform_scoped(
                        child,
                        cdur,
                        ct,
                        assets,
                        font_system,
                        swash_cache,
                        &mut child_pixmap,
                        Some(local_box),
                        if *cascade_opacity { op } else { 1.0 },
                        skip_win,
                        Transform::identity(),
                    )?;
                }
                if let Some(mask_path) = build_rounded_rect(0.0, 0.0, cw, ch, eff_radius)
                    && let Some(mut mask) = Mask::new(pw, ph)
                {
                    mask.fill_path(&mask_path, FillRule::Winding, true, Transform::identity());
                    if *clip_feather > 0.0 {
                        feather_mask_alpha(&mut mask, *clip_feather);
                    }
                    child_pixmap.apply_mask(&mask);
                }
                let paint = PixmapPaint {
                    opacity: 1.0,
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                };
                let composite_xform = Transform::from_translate(cx, cy)
                    .post_concat(xform)
                    .post_concat(parent_transform);
                pixmap.draw_pixmap(0, 0, child_pixmap.as_ref(), &paint, composite_xform, None);
            } else {
                let child_parent_xform = xform.post_concat(parent_transform);
                for (child, cbox, ct, cdur, skip_win, _) in active_children {
                    let abs_box = LayoutBox {
                        x: cx + cbox.x,
                        y: cy + cbox.y,
                        w: cbox.w,
                        h: cbox.h,
                        parent_x: cx,
                        parent_y: cy,
                    };
                    super::render_layer_with_transform_scoped(
                        child,
                        cdur,
                        ct,
                        assets,
                        font_system,
                        swash_cache,
                        pixmap,
                        Some(abs_box),
                        if *cascade_opacity { op } else { 1.0 },
                        skip_win,
                        child_parent_xform,
                    )?;
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
