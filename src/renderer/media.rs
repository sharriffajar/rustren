use anyhow::{Context, Result, anyhow};
use std::sync::atomic::Ordering;
#[cfg(feature = "exp-3d")]
use tiny_skia::Color;
use tiny_skia::{FillRule, FilterQuality, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

use super::cache::{
    MAX_SVG_RASTER_CACHE_ENTRIES, SVG_CACHE_HITS, SVG_CACHE_MISSES, THREAD_SVG_CACHE,
    THREAD_SVG_RASTER_CACHE, cache_disabled,
};
use super::layout::{LayoutBox, apply_anchor, build_pivot_transform_with_skew, resolve_xy};
use super::lottie;
#[cfg(feature = "exp-3d")]
use super::mesh3d::{Mesh, render_mesh3d_to_pixmap};
use super::svg_draw::render_usvg_group_animated;
use super::temporal::hash_bytes_fnv1a;
use crate::animation::eval_property;
use crate::assets::AssetStore;
#[cfg(feature = "exp-3d")]
use crate::schema::Mesh3dPrimitive;
use crate::schema::{AnimProperty, FitSpec, Layer, LayerKind};

#[allow(clippy::too_many_arguments)]
fn video_frame_index_at(
    local_t: f32,
    trim_start_sec: f32,
    trim_end_sec: Option<f32>,
    playback_rate: f32,
    loop_video: bool,
    fps: f32,
    frame_count: usize,
) -> usize {
    if frame_count == 0 {
        return 0;
    }
    let fps = if fps > 1e-6 { fps } else { 30.0 };
    let duration = frame_count as f32 / fps;
    let lo = trim_start_sec.clamp(0.0, duration);
    let hi = trim_end_sec.unwrap_or(duration).clamp(lo, duration);
    let span = (hi - lo).max(1.0 / fps);
    let rate = if playback_rate.abs() < 1e-6 {
        1.0
    } else {
        playback_rate
    };
    let mut pos = if rate >= 0.0 {
        lo + local_t * rate
    } else {
        hi + local_t * rate
    };
    if loop_video {
        let wrapped = (pos - lo).rem_euclid(span);
        // A reverse loop starts on the last frame of the segment, not the first.
        pos = if rate < 0.0 && wrapped < 1e-6 {
            hi
        } else {
            lo + wrapped
        };
    } else {
        pos = pos.clamp(lo, hi);
    }
    let max_idx = frame_count.saturating_sub(1) as isize;
    ((pos * fps).floor() as isize).clamp(0, max_idx) as usize
}

/// Convert a straight-alpha frame into premultiplied RGBA, using luminance as
/// the alpha key so black (or darker-than-threshold) pixels become transparent.
fn apply_luma_key(raw: &[u8], key: f32) -> Vec<u8> {
    let key = key.clamp(0.0, 1.0);
    let inv = (1.0 - key).max(1e-6);
    let mut out = Vec::with_capacity(raw.len());
    for px in raw.as_chunks::<4>().0 {
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let a = (px[3] as f32 / 255.0) * ((luma - key) / inv).clamp(0.0, 1.0);
        out.push((r * a * 255.0).round() as u8);
        out.push((g * a * 255.0).round() as u8);
        out.push((b * a * 255.0).round() as u8);
        out.push((a * 255.0).round() as u8);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_rgba_frame(
    pixmap: &mut Pixmap,
    layer: &Layer,
    layout_override: Option<LayoutBox>,
    time_sec: f32,
    parent_opacity: f32,
    x: f32,
    y: f32,
    width: Option<f32>,
    height: Option<f32>,
    opacity: f32,
    rotation: f32,
    scale: f32,
    fit: FitSpec,
    focal_x: f32,
    focal_y: f32,
    src_w: u32,
    src_h: u32,
    raw_rgba: &[u8],
) -> Result<()> {
    let target_w = layout_override
        .map(|b| b.w)
        .or(width)
        .unwrap_or(src_w as f32);
    let target_h = layout_override
        .map(|b| b.h)
        .or(height)
        .unwrap_or(src_h as f32);

    let (x, y) = resolve_xy(layer, layout_override, x, y, time_sec);
    let w = eval_property(&layer.animations, AnimProperty::Width, time_sec, target_w);
    let h = eval_property(&layer.animations, AnimProperty::Height, time_sec, target_h);
    let op =
        eval_property(&layer.animations, AnimProperty::Opacity, time_sec, opacity) * parent_opacity;
    let rot = eval_property(
        &layer.animations,
        AnimProperty::Rotation,
        time_sec,
        rotation,
    );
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
    let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, scale);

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

    if w <= 0.0 || h <= 0.0 || op <= 0.0 || eff_sx <= 0.0 || eff_sy <= 0.0 {
        return Ok(());
    }

    let (x, y) = apply_anchor(x, y, w, h, layer.anchor);
    let src_pixmap = tiny_skia::PixmapRef::from_bytes(raw_rgba, src_w, src_h)
        .ok_or_else(|| anyhow!("Failed to create PixmapRef from media frame"))?;

    let paint = PixmapPaint {
        opacity: op.clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    let pivot_xf = build_pivot_transform_with_skew(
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

    // Axis-aligned SIMD fast-path (AVX2/SSE4.1/NEON via `fast_image_resize`) for Fill, Contain & Cover.
    if rot.abs() < 1e-4
        && sk_x.abs() < 1e-4
        && sk_y.abs() < 1e-4
        && (eff_sx - eff_sy).abs() < 1e-6
        && (layer.pivot_x - 0.5).abs() < 1e-6
        && (layer.pivot_y - 0.5).abs() < 1e-6
    {
        let s = eff_sx;
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let (eff_sx, eff_sy, img_x0, img_y0, box_x0, box_y0, box_x1, box_y1) = match fit {
            FitSpec::Fill => {
                let half_w = w * 0.5 * s;
                let half_h = h * 0.5 * s;
                (
                    (w / src_w as f32) * s,
                    (h / src_h as f32) * s,
                    cx - half_w,
                    cy - half_h,
                    cx - half_w,
                    cy - half_h,
                    cx + half_w,
                    cy + half_h,
                )
            }
            FitSpec::Contain => {
                let u = (w / src_w as f32).min(h / src_h as f32);
                let half_dw = src_w as f32 * u * 0.5 * s;
                let half_dh = src_h as f32 * u * 0.5 * s;
                (
                    u * s,
                    u * s,
                    cx - half_dw,
                    cy - half_dh,
                    cx - half_dw,
                    cy - half_dh,
                    cx + half_dw,
                    cy + half_dh,
                )
            }
            FitSpec::Cover => {
                let u = (w / src_w as f32).max(h / src_h as f32);
                let half_w = w * 0.5 * s;
                let half_h = h * 0.5 * s;
                let crop_x = (src_w as f32 * u - w) * s * focal_x;
                let crop_y = (src_h as f32 * u - h) * s * focal_y;
                (
                    u * s,
                    u * s,
                    cx - half_w - crop_x,
                    cy - half_h - crop_y,
                    cx - half_w,
                    cy - half_h,
                    cx + half_w,
                    cy + half_h,
                )
            }
        };

        let canvas_w = pixmap.width();
        let canvas_h = pixmap.height();
        let dst_x0 = box_x0.max(0.0).floor() as i32;
        let dst_y0 = box_y0.max(0.0).floor() as i32;
        let dst_x1 = box_x1.min(canvas_w as f32).ceil() as i32;
        let dst_y1 = box_y1.min(canvas_h as f32).ceil() as i32;
        if dst_x1 <= dst_x0 || dst_y1 <= dst_y0 {
            return Ok(());
        }
        let dst_w = (dst_x1 - dst_x0) as u32;
        let dst_h = (dst_y1 - dst_y0) as u32;
        let src_crop_x = ((dst_x0 as f32 - img_x0) / eff_sx).clamp(0.0, (src_w - 1) as f32);
        let src_crop_y = ((dst_y0 as f32 - img_y0) / eff_sy).clamp(0.0, (src_h - 1) as f32);
        let src_crop_w = ((dst_w as f32) / eff_sx)
            .max(1e-3)
            .min(src_w as f32 - src_crop_x);
        let src_crop_h = ((dst_h as f32) / eff_sy)
            .max(1e-3)
            .min(src_h as f32 - src_crop_y);

        // 1:1 exact-size fast path: skip SIMD Bilinear convolution when no scaling/cropping is needed.
        if (eff_sx - 1.0).abs() < 1e-4
            && (eff_sy - 1.0).abs() < 1e-4
            && dst_w == src_w
            && dst_h == src_h
            && src_crop_x.abs() < 1e-3
            && src_crop_y.abs() < 1e-3
        {
            let blit_paint = PixmapPaint {
                opacity: op.clamp(0.0, 1.0),
                quality: FilterQuality::Nearest,
                ..PixmapPaint::default()
            };
            pixmap.draw_pixmap(
                dst_x0,
                dst_y0,
                src_pixmap,
                &blit_paint,
                Transform::identity(),
                None,
            );
            return Ok(());
        }

        if src_crop_w > 0.0 && src_crop_h > 0.0 {
            use fast_image_resize::images::{Image, ImageRef};
            use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
            use std::cell::RefCell;

            thread_local! {
                static SIMD_RESIZER: RefCell<(Resizer, Vec<u8>)> =
                    RefCell::new((Resizer::new(), Vec::new()));
            }

            if let Ok(src_img) = ImageRef::new(src_w, src_h, raw_rgba, PixelType::U8x4) {
                let opts = ResizeOptions::new()
                    .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear))
                    .use_alpha(false)
                    .crop(
                        src_crop_x as f64,
                        src_crop_y as f64,
                        src_crop_w as f64,
                        src_crop_h as f64,
                    );
                let ok = SIMD_RESIZER.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let (resizer, scratch) = &mut *borrow;
                    let needed = (dst_w as usize) * (dst_h as usize) * 4;
                    if scratch.len() < needed {
                        scratch.resize(needed, 0);
                    }
                    if let Ok(mut dst_img) =
                        Image::from_slice_u8(dst_w, dst_h, &mut scratch[..needed], PixelType::U8x4)
                        && resizer.resize(&src_img, &mut dst_img, Some(&opts)).is_ok()
                        && let Some(resized_ref) =
                            tiny_skia::PixmapRef::from_bytes(&scratch[..needed], dst_w, dst_h)
                    {
                        let blit_paint = PixmapPaint {
                            opacity: op.clamp(0.0, 1.0),
                            quality: FilterQuality::Nearest,
                            ..PixmapPaint::default()
                        };
                        pixmap.draw_pixmap(
                            dst_x0,
                            dst_y0,
                            resized_ref,
                            &blit_paint,
                            Transform::identity(),
                            None,
                        );
                        return true;
                    }
                    false
                });
                if ok {
                    return Ok(());
                }
            }
        }
    }

    match fit {
        FitSpec::Fill => {
            let sx = w / src_w as f32;
            let sy = h / src_h as f32;
            let transform = Transform::from_scale(sx, sy)
                .post_translate(x, y)
                .post_concat(pivot_xf);
            pixmap.draw_pixmap(0, 0, src_pixmap, &paint, transform, None);
        }
        FitSpec::Contain => {
            let u = (w / src_w as f32).min(h / src_h as f32);
            let draw_w = src_w as f32 * u;
            let draw_h = src_h as f32 * u;
            let ox = x + (w - draw_w) * 0.5;
            let oy = y + (h - draw_h) * 0.5;
            let transform = Transform::from_scale(u, u)
                .post_translate(ox, oy)
                .post_concat(pivot_xf);
            pixmap.draw_pixmap(0, 0, src_pixmap, &paint, transform, None);
        }
        FitSpec::Cover => {
            let u = (w / src_w as f32).max(h / src_h as f32);
            let draw_w = src_w as f32 * u;
            let draw_h = src_h as f32 * u;
            let ox = -(draw_w - w) * focal_x;
            let oy = -(draw_h - h) * focal_y;
            let direct_xf = Transform::from_scale(u, u)
                .post_translate(x + ox, y + oy)
                .post_concat(pivot_xf);
            let mut mask = Mask::new(pixmap.width(), pixmap.height())
                .ok_or_else(|| anyhow!("Failed to allocate cover clip mask"))?;
            if let Some(rect) = Rect::from_xywh(x, y, w, h) {
                let mut pb = PathBuilder::new();
                pb.push_rect(rect);
                if let Some(path) = pb.finish() {
                    mask.fill_path(&path, FillRule::Winding, false, pivot_xf);
                }
            }
            pixmap.draw_pixmap(0, 0, src_pixmap, &paint, direct_xf, Some(&mask));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_image_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Image {
            x,
            y,
            width,
            height,
            src,
            fit,
            opacity,
            rotation,
            scale,
        } => {
            let img = assets
                .images
                .get(src)
                .ok_or_else(|| anyhow!("Image not preloaded: {}", src))?;
            draw_rgba_frame(
                pixmap,
                layer,
                layout_override,
                time_sec,
                parent_opacity,
                *x,
                *y,
                *width,
                *height,
                *opacity,
                *rotation,
                *scale,
                *fit,
                0.5,
                0.5,
                img.width(),
                img.height(),
                img.as_raw(),
            )?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_lottie_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Lottie {
            x,
            y,
            width,
            height,
            src,
            loop_animation,
            speed,
            progress,
            color_overrides,
            opacity,
            rotation,
            scale,
        } => {
            let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let target_w = layout_override.map(|b| b.w).or(*width).unwrap_or(200.0);
            let target_h = layout_override.map(|b| b.h).or(*height).unwrap_or(200.0);
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let eff_sx = eval_property(
                &layer.animations,
                AnimProperty::ScaleX,
                time_sec,
                layer.scale_x,
            );
            let eff_sy = eval_property(
                &layer.animations,
                AnimProperty::ScaleY,
                time_sec,
                layer.scale_y,
            );
            let w = eval_property(&layer.animations, AnimProperty::Width, time_sec, target_w) * s;
            let h = eval_property(&layer.animations, AnimProperty::Height, time_sec, target_h) * s;
            let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                * parent_opacity;
            let rot = eval_property(
                &layer.animations,
                AnimProperty::Rotation,
                time_sec,
                *rotation,
            );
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
            let has_progress_anim = layer
                .animations
                .iter()
                .any(|a| a.property == AnimProperty::Progress);
            let progress_override = if progress.is_some() || has_progress_anim {
                Some(
                    eval_property(
                        &layer.animations,
                        AnimProperty::Progress,
                        time_sec,
                        progress.unwrap_or(0.0),
                    )
                    .clamp(0.0, 1.0),
                )
            } else {
                None
            };

            if op > 0.0 && w > 0.0 && h > 0.0 && eff_sx > 0.0 && eff_sy > 0.0 {
                let xform = build_pivot_transform_with_skew(
                    rx,
                    ry,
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
                let dst_tf = Transform::from_translate(rx, ry)
                    .post_concat(xform)
                    .post_concat(parent_transform);
                let rendered = assets
                    .lotties
                    .get(src)
                    .map(|doc| {
                        lottie::render_lottie_doc_ex(
                            pixmap,
                            doc,
                            time_sec,
                            *loop_animation,
                            *speed,
                            progress_override,
                            color_overrides.as_ref(),
                            w,
                            h,
                            dst_tf,
                            op,
                        )
                    })
                    .unwrap_or(false);
                if !rendered {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(70, 130, 180, (140.0 * op) as u8);
                    paint.anti_alias = true;
                    let tf = xform.post_concat(parent_transform);
                    if let Some(rect) = Rect::from_xywh(rx, ry, w, h) {
                        let mut pb = PathBuilder::new();
                        pb.push_rect(rect);
                        if let Some(path) = pb.finish() {
                            pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
                        }
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_video_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Video {
            x,
            y,
            width,
            height,
            src,
            fit,
            trim_start_sec,
            trim_end_sec,
            playback_rate,
            loop_video,
            focal_x,
            focal_y,
            luma_key,
            opacity,
            rotation,
            scale,
            ..
        } => {
            let video = assets
                .videos
                .get(src)
                .ok_or_else(|| anyhow!("Video not preloaded: {}", src))?;
            let local_t = (time_sec - layer.start_sec).max(0.0);
            let frame_idx = video_frame_index_at(
                local_t,
                *trim_start_sec,
                *trim_end_sec,
                *playback_rate,
                *loop_video,
                video.fps,
                video.frame_count,
            );
            let eff_focal_x =
                eval_property(&layer.animations, AnimProperty::FocalX, time_sec, *focal_x)
                    .clamp(0.0, 1.0);
            let eff_focal_y =
                eval_property(&layer.animations, AnimProperty::FocalY, time_sec, *focal_y)
                    .clamp(0.0, 1.0);
            let frame = video.frame(frame_idx)?;
            let keyed_frame = luma_key
                .as_ref()
                .map(|k| apply_luma_key(frame.as_slice(), *k));
            let frame_data: &[u8] = keyed_frame.as_deref().unwrap_or(frame.as_slice());
            draw_rgba_frame(
                pixmap,
                layer,
                layout_override,
                time_sec,
                parent_opacity,
                *x,
                *y,
                *width,
                *height,
                *opacity,
                *rotation,
                *scale,
                *fit,
                eff_focal_x,
                eff_focal_y,
                video.width,
                video.height,
                frame_data,
            )?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_svg_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Svg {
            x,
            y,
            width,
            height,
            src,
            path_progress,
            stroke_dashoffset,
            stroke_dasharray,
            opacity,
            rotation,
            scale,
        } => {
            let svg_bytes = assets
                .svgs
                .get(src)
                .ok_or_else(|| anyhow!("SVG not preloaded: {}", src))?;

            let svg_key = (hash_bytes_fnv1a(svg_bytes), svg_bytes.len());
            THREAD_SVG_CACHE.with(|cell| -> Result<()> {
                let mut cache = cell.borrow_mut();
                if let std::collections::hash_map::Entry::Vacant(e) = cache.entry(svg_key) {
                    let parsed =
                        resvg::usvg::Tree::from_data(svg_bytes, &resvg::usvg::Options::default())
                            .context("Failed to parse SVG")?;
                    e.insert(parsed);
                }
                let tree = cache.get(&svg_key).unwrap();

                let svg_size = tree.size();
                let target_w = layout_override
                    .map(|b| b.w)
                    .or(*width)
                    .unwrap_or(svg_size.width());
                let target_h = layout_override
                    .map(|b| b.h)
                    .or(*height)
                    .unwrap_or(svg_size.height());

                let (x, y) = resolve_xy(layer, layout_override, *x, *y, time_sec);
                let w = eval_property(&layer.animations, AnimProperty::Width, time_sec, target_w);
                let h = eval_property(&layer.animations, AnimProperty::Height, time_sec, target_h);
                let op =
                    eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                        * parent_opacity;
                let rot = eval_property(
                    &layer.animations,
                    AnimProperty::Rotation,
                    time_sec,
                    *rotation,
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

                if w <= 0.0 || h <= 0.0 || op <= 0.0 {
                    return Ok(());
                }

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
                let uniform_scale =
                    eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
                let scale_x = eval_property(
                    &layer.animations,
                    AnimProperty::ScaleX,
                    time_sec,
                    layer.scale_x,
                ) * uniform_scale;
                let scale_y = eval_property(
                    &layer.animations,
                    AnimProperty::ScaleY,
                    time_sec,
                    layer.scale_y,
                ) * uniform_scale;
                let sx = w / svg_size.width().max(1.0);
                let sy = h / svg_size.height().max(1.0);
                let animated_stroke =
                    prog < 1.0 || dash_offset.is_some() || stroke_dasharray.is_some();

                let pw = (w.ceil() as u32).max(1);
                let ph = (h.ceil() as u32).max(1);

                if !animated_stroke {
                    let raster_key = (svg_key.0, svg_key.1, pw, ph);
                    return THREAD_SVG_RASTER_CACHE.with(|rcell| -> Result<()> {
                        let mut rcache = rcell.borrow_mut();
                        if cache_disabled("svg") || !rcache.contains_key(&raster_key) {
                            SVG_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
                            let mut svg_pixmap = Pixmap::new(pw, ph).ok_or_else(|| {
                                anyhow!("Failed to allocate SVG pixmap {}x{}", pw, ph)
                            })?;
                            let scale_xform = Transform::from_scale(sx, sy);
                            resvg::render(tree, scale_xform, &mut svg_pixmap.as_mut());
                            if rcache.len() >= MAX_SVG_RASTER_CACHE_ENTRIES {
                                rcache.clear();
                            }
                            rcache.insert(raster_key, svg_pixmap);
                        } else {
                            SVG_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
                        }
                        let cached = rcache.get(&raster_key).unwrap();
                        let paint = PixmapPaint {
                            opacity: op.clamp(0.0, 1.0),
                            quality: FilterQuality::Bilinear,
                            ..PixmapPaint::default()
                        };
                        let pivot_xf = build_pivot_transform_with_skew(
                            x,
                            y,
                            w,
                            h,
                            scale_x,
                            scale_y,
                            rot,
                            sk_x,
                            sk_y,
                            layer.pivot_x,
                            layer.pivot_y,
                        );
                        let xform = Transform::from_translate(x, y).post_concat(pivot_xf);
                        pixmap.draw_pixmap(0, 0, cached.as_ref(), &paint, xform, None);
                        Ok(())
                    });
                }

                let mut svg_pixmap = Pixmap::new(pw, ph)
                    .ok_or_else(|| anyhow!("Failed to allocate SVG pixmap {}x{}", pw, ph))?;
                let scale_xform = Transform::from_scale(sx, sy);
                render_usvg_group_animated(
                    tree.root(),
                    &mut svg_pixmap,
                    scale_xform,
                    prog,
                    dash_offset,
                    stroke_dasharray.as_deref(),
                );

                let paint = PixmapPaint {
                    opacity: op.clamp(0.0, 1.0),
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                };
                let pivot_xf = build_pivot_transform_with_skew(
                    x,
                    y,
                    w,
                    h,
                    scale_x,
                    scale_y,
                    rot,
                    sk_x,
                    sk_y,
                    layer.pivot_x,
                    layer.pivot_y,
                );
                let xform = Transform::from_translate(x, y).post_concat(pivot_xf);
                pixmap.draw_pixmap(0, 0, svg_pixmap.as_ref(), &paint, xform, None);
                Ok(())
            })?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[cfg(feature = "exp-3d")]
#[allow(clippy::too_many_arguments)]
pub(super) fn render_mesh3d_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Mesh3d {
            x,
            y,
            width,
            height,
            primitive,
            src,
            texture,
            opacity,
            scale,
            rotate_x,
            rotate_y,
            rotate_z,
            fov,
            color,
            light_dir,
            wireframe,
        } => {
            let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                .clamp(0.0, 1.0)
                * parent_opacity;
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let w = *width * s;
            let h = *height * s;

            let rot_x = eval_property(
                &layer.animations,
                AnimProperty::RotateX,
                time_sec,
                *rotate_x,
            );
            let rot_y = eval_property(
                &layer.animations,
                AnimProperty::RotateY,
                time_sec,
                *rotate_y,
            );
            let rot_z = eval_property(
                &layer.animations,
                AnimProperty::RotateZ,
                time_sec,
                *rotate_z,
            );

            if op <= 0.0 || w <= 0.0 || h <= 0.0 {
                return Ok(());
            }

            let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);

            // Select mesh: a local `.glb`/`.gltf` when `src` is set, otherwise the
            // procedural primitive. Imported models are cached in `AssetStore`
            // so they parse once instead of on every frame.
            let mesh: std::sync::Arc<Mesh> = match src {
                Some(path) if !path.trim().is_empty() => assets
                    .mesh3d
                    .get(path)
                    .cloned()
                    .ok_or_else(|| anyhow!("Mesh3d model not preloaded: {path}"))?,
                _ => std::sync::Arc::new(match primitive {
                    Mesh3dPrimitive::Cube => Mesh::cube(),
                    Mesh3dPrimitive::Sphere => Mesh::sphere(16, 32),
                    Mesh3dPrimitive::Pyramid => Mesh::pyramid(),
                    Mesh3dPrimitive::Torus => Mesh::torus(0.5, 0.2, 24, 16),
                }),
            };

            // Texture is resolved lazily by path and cached in a `OnceLock`, so
            // repeated frames reuse one decoded RGBA buffer.
            let mesh_texture = match texture {
                Some(path) if !path.trim().is_empty() => {
                    Some(crate::renderer::mesh3d::load_texture(path)?)
                }
                _ => None,
            };

            let light_dir = light_dir.unwrap_or([0.5, -1.0, 0.5]);

            render_mesh3d_to_pixmap(
                &mut pixmap.as_mut(),
                &mesh,
                rx,
                ry,
                w,
                h,
                *fov,
                color,
                light_dir,
                *wireframe,
                op,
                s,
                rot_x,
                rot_y,
                rot_z,
                mesh_texture.as_deref(),
            );
        }
        _ => unreachable!(),
    }
    Ok(())
}
