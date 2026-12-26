use anyhow::{Context, Result, anyhow};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock, RwLock};
use tiny_skia::{
    FillRule, FilterQuality, IntSize, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect,
    Transform,
};

use super::cache::{
    MAX_SVG_RASTER_CACHE_ENTRIES, SVG_CACHE_HITS, SVG_CACHE_MISSES, THREAD_SVG_CACHE,
    cache_disabled,
};
use super::layout::{LayoutBox, apply_anchor, build_pivot_transform_with_skew, resolve_xy};
use super::lottie;
use super::svg_draw::render_usvg_group_animated;
use super::temporal::hash_bytes_fnv1a;
use crate::animation::{eval_property, eval_var_property};
use crate::assets::AssetStore;
use crate::scene3d::{Scene3dOptions, cache as scene3d_cache};
use crate::schema::{
    AnimProperty, BlendModeSpec, FitSpec, Layer, LayerKind, TrackMatteMode, parse_hex_linear,
};
use crate::vector2d::{bridge as vector2d_bridge, cache as vector2d_cache};

/// Rasterized SVG cropped to its tight non-zero alpha bounding box (plus a 1px
/// transparent safety border on cropped edges so bilinear edge clamping matches
/// the untrimmed pixmap identically).
pub(super) struct CachedSvgRaster {
    pixmap: Pixmap,
    trim_x: u32,
    trim_y: u32,
    orig_w: u32,
    orig_h: u32,
    is_fully_opaque: bool,
    is_empty: bool,
}

impl CachedSvgRaster {
    fn from_pixmap(pm: Pixmap) -> Self {
        let orig_w = pm.width();
        let orig_h = pm.height();
        let data = pm.data();
        let stride = orig_w as usize * 4;

        let mut all_opaque = true;
        let mut min_x = orig_w;
        let mut min_y = orig_h;
        let mut max_x = 0u32;
        let mut max_y = 0u32;

        for y in 0..orig_h {
            let row = &data[y as usize * stride..(y as usize + 1) * stride];
            for x in 0..orig_w {
                let a = row[x as usize * 4 + 3];
                if a != 255 {
                    all_opaque = false;
                }
                if a != 0 {
                    if x < min_x {
                        min_x = x;
                    }
                    if x + 1 > max_x {
                        max_x = x + 1;
                    }
                    if y < min_y {
                        min_y = y;
                    }
                    max_y = y + 1;
                }
            }
        }

        if all_opaque && orig_w > 0 && orig_h > 0 {
            return Self {
                pixmap: pm,
                trim_x: 0,
                trim_y: 0,
                orig_w,
                orig_h,
                is_fully_opaque: true,
                is_empty: false,
            };
        }

        if min_x >= max_x || min_y >= max_y {
            let empty_pm = Pixmap::new(1, 1).expect("1x1 pixmap");
            return Self {
                pixmap: empty_pm,
                trim_x: 0,
                trim_y: 0,
                orig_w,
                orig_h,
                is_fully_opaque: false,
                is_empty: true,
            };
        }

        // Preserve a 1px transparent ring on every trimmed edge so bilinear
        // edge clamping behaves identically to the untrimmed SVG.
        let tx0 = min_x.saturating_sub(1);
        let ty0 = min_y.saturating_sub(1);
        let tx1 = (max_x + 1).min(orig_w);
        let ty1 = (max_y + 1).min(orig_h);
        let tw = tx1 - tx0;
        let th = ty1 - ty0;

        if tw == orig_w && th == orig_h {
            return Self {
                pixmap: pm,
                trim_x: 0,
                trim_y: 0,
                orig_w,
                orig_h,
                is_fully_opaque: false,
                is_empty: false,
            };
        }

        let mut cropped_buf = vec![0u8; (tw as usize) * (th as usize) * 4];
        let dst_stride = tw as usize * 4;
        let src_x_off = tx0 as usize * 4;
        for ry in 0..th {
            let sy = (ty0 + ry) as usize;
            let src_row = &data[sy * stride + src_x_off..sy * stride + src_x_off + dst_stride];
            let dst_row =
                &mut cropped_buf[ry as usize * dst_stride..(ry as usize + 1) * dst_stride];
            dst_row.copy_from_slice(src_row);
        }
        let trimmed_pm = IntSize::from_wh(tw, th)
            .and_then(|sz| Pixmap::from_vec(cropped_buf, sz))
            .unwrap_or(pm);

        Self {
            pixmap: trimmed_pm,
            trim_x: tx0,
            trim_y: ty0,
            orig_w,
            orig_h,
            is_fully_opaque: false,
            is_empty: false,
        }
    }
}

static GLOBAL_SVG_RASTER_CACHE: LazyLock<
    RwLock<HashMap<(u64, usize, u32, u32), Arc<CachedSvgRaster>>>,
> = LazyLock::new(|| RwLock::new(HashMap::new()));

pub(super) fn clear_svg_raster_cache() {
    GLOBAL_SVG_RASTER_CACHE
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// Returns `true` if `layer` is guaranteed to overwrite 100% of the canvas
/// pixels opaquely at `time_sec`, allowing callers to skip clearing/copying
/// the background pixmap beforehand.
pub(super) fn layer_overwrites_full_canvas_opaquely(
    layer: &Layer,
    assets: &AssetStore,
    _scene_duration: f32,
    time_sec: f32,
    canvas_w: u32,
    canvas_h: u32,
) -> bool {
    if layer.blend_mode != BlendModeSpec::Normal
        || layer.blur > 0.0
        || layer.motion_blur > 0.01
        || layer.shadow.is_some()
        || layer.grain > 0.0
        || layer.vignette > 0.0
        || layer.halftone > 0.0
        || layer.wave_warp.is_some()
        || layer.track_matte != TrackMatteMode::None
        || layer.uv_warp.is_some()
        || layer.relight.is_some()
        || layer.echo.is_some()
        || layer.parent.is_some()
        || layer.rotate_x.abs() > 1e-4
        || layer.rotate_y.abs() > 1e-4
        || layer.skew_x.abs() > 1e-4
        || layer.skew_y.abs() > 1e-4
        || layer.animations.iter().any(|a| {
            matches!(
                a.property,
                AnimProperty::RotateX
                    | AnimProperty::RotateY
                    | AnimProperty::RotateZ
                    | AnimProperty::SkewX
                    | AnimProperty::SkewY
            )
        })
    {
        return false;
    }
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
            if stroke_dashoffset.is_some()
                || stroke_dasharray.is_some()
                || *path_progress < 1.0
                || layer.animations.iter().any(|a| {
                    matches!(
                        a.property,
                        AnimProperty::PathProgress | AnimProperty::StrokeDashoffset
                    )
                })
            {
                return false;
            }
            let Some(svg_bytes) = assets.svgs.get(src) else {
                return false;
            };
            let Some(w_opt) = *width else {
                return false;
            };
            let Some(h_opt) = *height else {
                return false;
            };
            let w = eval_property(&layer.animations, AnimProperty::Width, time_sec, w_opt);
            let h = eval_property(&layer.animations, AnimProperty::Height, time_sec, h_opt);
            let pw = (w.ceil() as u32).max(1);
            let ph = (h.ceil() as u32).max(1);
            if pw != canvas_w || ph != canvas_h {
                return false;
            }
            let (rx, ry) = resolve_xy(layer, None, *x, *y, time_sec);
            let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity);
            let rot = eval_property(
                &layer.animations,
                AnimProperty::Rotation,
                time_sec,
                *rotation,
            );
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let sx = eval_property(
                &layer.animations,
                AnimProperty::ScaleX,
                time_sec,
                layer.scale_x,
            ) * s;
            let sy = eval_property(
                &layer.animations,
                AnimProperty::ScaleY,
                time_sec,
                layer.scale_y,
            ) * s;
            if rx.abs() >= 1e-3
                || ry.abs() >= 1e-3
                || op < 1.0 - 1e-4
                || rot.abs() >= 1e-4
                || (sx - 1.0).abs() >= 1e-4
                || (sy - 1.0).abs() >= 1e-4
            {
                return false;
            }
            let svg_key = (hash_bytes_fnv1a(svg_bytes), svg_bytes.len(), pw, ph);
            GLOBAL_SVG_RASTER_CACHE
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&svg_key)
                .is_some_and(|c| c.is_fully_opaque)
        }
        LayerKind::Video {
            x,
            y,
            width,
            height,
            src,
            fit,
            luma_key,
            opacity,
            rotation,
            scale,
            ..
        } => {
            if luma_key.is_some() || *fit == FitSpec::Contain {
                return false;
            }
            video_like_overwrites_full_canvas(
                layer, *x, *y, *width, *height, src, *opacity, *rotation, *scale, time_sec, assets,
                canvas_w, canvas_h,
            )
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn video_like_overwrites_full_canvas(
    layer: &Layer,
    x: f32,
    y: f32,
    width: Option<f32>,
    height: Option<f32>,
    src: &str,
    opacity: f32,
    rotation: f32,
    scale: f32,
    time_sec: f32,
    assets: &AssetStore,
    canvas_w: u32,
    canvas_h: u32,
) -> bool {
    let Some(video) = assets.videos.get(src) else {
        return false;
    };
    if video.has_alpha {
        return false;
    }
    let w = eval_property(
        &layer.animations,
        AnimProperty::Width,
        time_sec,
        width.unwrap_or(video.width as f32),
    );
    let h = eval_property(
        &layer.animations,
        AnimProperty::Height,
        time_sec,
        height.unwrap_or(video.height as f32),
    );
    let (rx, ry) = resolve_xy(layer, None, x, y, time_sec);
    let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);
    let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, opacity);
    let rot = eval_property(
        &layer.animations,
        AnimProperty::Rotation,
        time_sec,
        rotation,
    );
    let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, scale);
    let sx = eval_property(
        &layer.animations,
        AnimProperty::ScaleX,
        time_sec,
        layer.scale_x,
    ) * s;
    let sy = eval_property(
        &layer.animations,
        AnimProperty::ScaleY,
        time_sec,
        layer.scale_y,
    ) * s;
    rx.abs() < 1e-3
        && ry.abs() < 1e-3
        && (w - canvas_w as f32).abs() < 1e-3
        && (h - canvas_h as f32).abs() < 1e-3
        && op >= 1.0 - 1e-4
        && rot.abs() < 1e-4
        && (sx - 1.0).abs() < 1e-4
        && (sy - 1.0).abs() < 1e-4
}

/// Fast row-wise memcpy for an opaque rectangle placed at integer `(dst_x, dst_y)`.
fn copy_opaque_rect(dst: &mut Pixmap, src: &Pixmap, dst_x: i32, dst_y: i32) {
    let cw = dst.width() as i32;
    let ch = dst.height() as i32;
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let x_start = dst_x.max(0);
    let y_start = dst_y.max(0);
    let x_end = (dst_x + sw).min(cw);
    let y_end = (dst_y + sh).min(ch);
    if x_start >= x_end || y_start >= y_end {
        return;
    }
    let dst_stride = cw as usize * 4;
    let src_stride = sw as usize * 4;
    let sx0 = (x_start - dst_x) as usize * 4;
    let dx0 = x_start as usize * 4;
    let row_bytes = (x_end - x_start) as usize * 4;
    let src_data = src.data();
    let dst_data = dst.data_mut();
    for dy in y_start..y_end {
        let sy = (dy - dst_y) as usize;
        let s_off = sy * src_stride + sx0;
        let d_off = dy as usize * dst_stride + dx0;
        dst_data[d_off..d_off + row_bytes].copy_from_slice(&src_data[s_off..s_off + row_bytes]);
    }
}

pub(super) fn safe_usvg_options() -> resvg::usvg::Options<'static> {
    let mut opt = resvg::usvg::Options::default();
    // Never read arbitrary local filesystem paths from inline `<svg><image href="..."/>`.
    // Embedded `data:` URIs remain supported via `resolve_data`.
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    opt
}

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
    is_opaque: bool,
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
            if is_opaque
                && dst_x0 == 0
                && dst_y0 == 0
                && dst_w == canvas_w
                && dst_h == canvas_h
                && op >= 1.0 - 1e-4
                && raw_rgba.len() == pixmap.data().len()
            {
                pixmap.data_mut().copy_from_slice(raw_rgba);
                return Ok(());
            }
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
                // Direct-into-pixmap SIMD resize when covering the entire canvas opaquely!
                if is_opaque
                    && op >= 1.0 - 1e-4
                    && dst_x0 == 0
                    && dst_y0 == 0
                    && dst_w == canvas_w
                    && dst_h == canvas_h
                {
                    let ok = SIMD_RESIZER.with(|cell| {
                        let mut borrow = cell.borrow_mut();
                        let (resizer, _) = &mut *borrow;
                        if let Ok(mut dst_img) =
                            Image::from_slice_u8(dst_w, dst_h, pixmap.data_mut(), PixelType::U8x4)
                        {
                            return resizer.resize(&src_img, &mut dst_img, Some(&opts)).is_ok();
                        }
                        false
                    });
                    if ok {
                        return Ok(());
                    }
                }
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
                false,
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
    _scene_duration: f32,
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
                !video.has_alpha && luma_key.is_none(),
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
                    let parsed = resvg::usvg::Tree::from_data(svg_bytes, &safe_usvg_options())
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
                    let cached: Arc<CachedSvgRaster> = if !cache_disabled("svg") {
                        let existing = GLOBAL_SVG_RASTER_CACHE
                            .read()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&raster_key)
                            .cloned();
                        if let Some(hit) = existing {
                            SVG_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
                            hit
                        } else {
                            SVG_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
                            let mut svg_pixmap = Pixmap::new(pw, ph).ok_or_else(|| {
                                anyhow!("Failed to allocate SVG pixmap {}x{}", pw, ph)
                            })?;
                            let scale_xform = Transform::from_scale(sx, sy);
                            resvg::render(tree, scale_xform, &mut svg_pixmap.as_mut());
                            let entry = Arc::new(CachedSvgRaster::from_pixmap(svg_pixmap));
                            let mut guard = GLOBAL_SVG_RASTER_CACHE
                                .write()
                                .unwrap_or_else(|e| e.into_inner());
                            if guard.len() >= MAX_SVG_RASTER_CACHE_ENTRIES {
                                guard.clear();
                            }
                            guard.insert(raster_key, entry.clone());
                            entry
                        }
                    } else {
                        SVG_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
                        let mut svg_pixmap = Pixmap::new(pw, ph).ok_or_else(|| {
                            anyhow!("Failed to allocate SVG pixmap {}x{}", pw, ph)
                        })?;
                        let scale_xform = Transform::from_scale(sx, sy);
                        resvg::render(tree, scale_xform, &mut svg_pixmap.as_mut());
                        Arc::new(CachedSvgRaster::from_pixmap(svg_pixmap))
                    };

                    if cached.is_empty {
                        return Ok(());
                    }

                    let canvas_w = pixmap.width();
                    let canvas_h = pixmap.height();

                    // Axis-aligned SVG fast-paths (no rotation or skew).
                    if rot.abs() < 1e-4 && sk_x.abs() < 1e-4 && sk_y.abs() < 1e-4 {
                        // Fast path 1: Full-screen opaque 1:1 overwrite (memcpy).
                        if cached.is_fully_opaque
                            && (scale_x - 1.0).abs() < 1e-4
                            && (scale_y - 1.0).abs() < 1e-4
                            && op >= 1.0 - 1e-4
                            && x.abs() < 1e-3
                            && y.abs() < 1e-3
                            && cached.orig_w == canvas_w
                            && cached.orig_h == canvas_h
                            && cached.pixmap.data().len() == pixmap.data().len()
                        {
                            pixmap.data_mut().copy_from_slice(cached.pixmap.data());
                            return Ok(());
                        }

                        // Fast path 2: 1:1 translation (offscreen cull + trimmed SIMD blit).
                        if (scale_x - 1.0).abs() < 1e-4 && (scale_y - 1.0).abs() < 1e-4 {
                            let dx = x + cached.trim_x as f32;
                            let dy = y + cached.trim_y as f32;
                            let tw = cached.pixmap.width() as f32;
                            let th = cached.pixmap.height() as f32;
                            if dx >= canvas_w as f32
                                || dy >= canvas_h as f32
                                || dx + tw <= 0.0
                                || dy + th <= 0.0
                            {
                                return Ok(());
                            }
                            if (dx - dx.round()).abs() < 1e-3 && (dy - dy.round()).abs() < 1e-3 {
                                let ix = dx.round() as i32;
                                let iy = dy.round() as i32;
                                if cached.is_fully_opaque && op >= 1.0 - 1e-4 {
                                    copy_opaque_rect(pixmap, &cached.pixmap, ix, iy);
                                } else {
                                    let blit_paint = PixmapPaint {
                                        opacity: op.clamp(0.0, 1.0),
                                        quality: FilterQuality::Nearest,
                                        ..PixmapPaint::default()
                                    };
                                    pixmap.draw_pixmap(
                                        ix,
                                        iy,
                                        cached.pixmap.as_ref(),
                                        &blit_paint,
                                        Transform::identity(),
                                        None,
                                    );
                                }
                            } else {
                                let blit_paint = PixmapPaint {
                                    opacity: op.clamp(0.0, 1.0),
                                    quality: FilterQuality::Bilinear,
                                    ..PixmapPaint::default()
                                };
                                pixmap.draw_pixmap(
                                    0,
                                    0,
                                    cached.pixmap.as_ref(),
                                    &blit_paint,
                                    Transform::from_translate(dx, dy),
                                    None,
                                );
                            }
                            return Ok(());
                        }

                        // Fast path 3: Axis-aligned positive scaling via SIMD `fast_image_resize`.
                        if scale_x > 1e-4 && scale_y > 1e-4 {
                            let px_piv = x + w * layer.pivot_x;
                            let py_piv = y + h * layer.pivot_y;
                            let tw = cached.pixmap.width();
                            let th = cached.pixmap.height();
                            let img_x0 = px_piv + (x + cached.trim_x as f32 - px_piv) * scale_x;
                            let img_y0 = py_piv + (y + cached.trim_y as f32 - py_piv) * scale_y;
                            let img_x1 = img_x0 + tw as f32 * scale_x;
                            let img_y1 = img_y0 + th as f32 * scale_y;
                            if img_x0 >= canvas_w as f32
                                || img_y0 >= canvas_h as f32
                                || img_x1 <= 0.0
                                || img_y1 <= 0.0
                            {
                                return Ok(());
                            }
                            let safe_left = img_x0 <= 0.0
                                || cached.trim_x > 0
                                || (img_x0 - img_x0.round()).abs() < 0.05;
                            let safe_top = img_y0 <= 0.0
                                || cached.trim_y > 0
                                || (img_y0 - img_y0.round()).abs() < 0.05;
                            if safe_left && safe_top {
                                let dst_x0 = if img_x0 > 0.0 && cached.trim_x > 0 {
                                    img_x0.ceil() as i32
                                } else {
                                    img_x0.max(0.0).round() as i32
                                };
                                let dst_y0 = if img_y0 > 0.0 && cached.trim_y > 0 {
                                    img_y0.ceil() as i32
                                } else {
                                    img_y0.max(0.0).round() as i32
                                };
                                let dst_x1 = if img_x1 < canvas_w as f32
                                    && cached.trim_x + tw < cached.orig_w
                                {
                                    img_x1.floor() as i32
                                } else {
                                    img_x1.min(canvas_w as f32).round() as i32
                                };
                                let dst_y1 = if img_y1 < canvas_h as f32
                                    && cached.trim_y + th < cached.orig_h
                                {
                                    img_y1.floor() as i32
                                } else {
                                    img_y1.min(canvas_h as f32).round() as i32
                                };
                                if dst_x1 > dst_x0 && dst_y1 > dst_y0 {
                                    let dst_w = (dst_x1 - dst_x0) as u32;
                                    let dst_h = (dst_y1 - dst_y0) as u32;
                                    let src_crop_x = ((dst_x0 as f32 - img_x0) / scale_x)
                                        .clamp(0.0, (tw - 1) as f32);
                                    let src_crop_y = ((dst_y0 as f32 - img_y0) / scale_y)
                                        .clamp(0.0, (th - 1) as f32);
                                    let src_crop_w = (dst_w as f32 / scale_x)
                                        .max(1e-3)
                                        .min(tw as f32 - src_crop_x);
                                    let src_crop_h = (dst_h as f32 / scale_y)
                                        .max(1e-3)
                                        .min(th as f32 - src_crop_y);

                                    use fast_image_resize::images::{Image, ImageRef};
                                    use fast_image_resize::{
                                        FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
                                    };
                                    use std::cell::RefCell;

                                    thread_local! {
                                        static SVG_SIMD_RESIZER: RefCell<(Resizer, Vec<u8>)> =
                                            RefCell::new((Resizer::new(), Vec::new()));
                                    }

                                    if let Ok(src_img) =
                                        ImageRef::new(tw, th, cached.pixmap.data(), PixelType::U8x4)
                                    {
                                        let opts = ResizeOptions::new()
                                            .resize_alg(ResizeAlg::Convolution(
                                                FilterType::Bilinear,
                                            ))
                                            .use_alpha(false)
                                            .crop(
                                                src_crop_x as f64,
                                                src_crop_y as f64,
                                                src_crop_w as f64,
                                                src_crop_h as f64,
                                            );
                                        let ok = SVG_SIMD_RESIZER.with(|cell| {
                                            let mut borrow = cell.borrow_mut();
                                            let (resizer, scratch) = &mut *borrow;
                                            let needed = (dst_w as usize) * (dst_h as usize) * 4;
                                            if scratch.len() < needed {
                                                scratch.resize(needed, 0);
                                            }
                                            if let Ok(mut dst_img) = Image::from_slice_u8(
                                                dst_w,
                                                dst_h,
                                                &mut scratch[..needed],
                                                PixelType::U8x4,
                                            ) && resizer
                                                .resize(&src_img, &mut dst_img, Some(&opts))
                                                .is_ok()
                                                && let Some(resized_ref) =
                                                    tiny_skia::PixmapRef::from_bytes(
                                                        &scratch[..needed],
                                                        dst_w,
                                                        dst_h,
                                                    )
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
                        }
                    }

                    // General rotated / skewed / fallback path (still uses tight trimmed pixmap).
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
                    let xform = Transform::from_translate(
                        x + cached.trim_x as f32,
                        y + cached.trim_y as f32,
                    )
                    .post_concat(pivot_xf);
                    pixmap.draw_pixmap(0, 0, cached.pixmap.as_ref(), &paint, xform, None);
                    return Ok(());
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

pub(super) fn render_scene3d_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Scene3d {
            x,
            y,
            width,
            height,
            src,
            opacity,
            scale,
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
        } => {
            let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                .clamp(0.0, 1.0)
                * parent_opacity;
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let w = *width * s;
            let h = *height * s;
            if op <= 0.0 || w <= 0.0 || h <= 0.0 {
                return Ok(());
            }
            let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);
            let x0 = rx as i32;
            let y0 = ry as i32;
            let region_w = ((rx + w) as i32 - x0).max(1) as u32;
            let region_h = ((ry + h) as i32 - y0).max(1) as u32;

            let path = assets
                .scene3d_paths
                .get(src)
                .cloned()
                .ok_or_else(|| anyhow!("Scene3d asset not preloaded: {src}"))?;
            let engine_kind = match engine.as_str() {
                "realtime" | "rt" => jolteon_ir::RenderEngineKind::Realtime,
                "path" | "pt" | "cycles" => jolteon_ir::RenderEngineKind::Path,
                _ => jolteon_ir::RenderEngineKind::Fast,
            };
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
                width: region_w,
                height: region_h,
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
            let t_load = std::time::Instant::now();
            let key = scene3d_cache::Scene3dCacheKey::new(&path, env, &opts);
            let entry = scene3d_cache::load_or_get(key, &path, opts).map_err(anyhow::Error::msg)?;
            let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
            let mut bridge = entry.lock().unwrap_or_else(|e| e.into_inner());
            // Animate the 3D camera with first-class camera_* channels plus the legacy
            // layer rotate_y (azimuth) / rotate_x (elevation) orbit channels; BVH/IBL stay cached.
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
            let (rgba8, timings) = bridge.render_rgba8_at(time_sec).map_err(anyhow::Error::msg)?;
            let t_composite = std::time::Instant::now();
            if rgba8.len() != (region_w as usize) * (region_h as usize) * 4 {
                return Err(anyhow!(
                    "Scene3d renderer returned {} bytes for {}x{}",
                    rgba8.len(),
                    region_w,
                    region_h
                ));
            }
            let mut rgba = rgba8;
            for px in rgba.chunks_exact_mut(4) {
                let a = px[3] as u32;
                px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
                px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
                px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
            }
            let Some(size) = IntSize::from_wh(region_w, region_h) else {
                return Ok(());
            };
            let Some(source) = Pixmap::from_vec(rgba, size) else {
                return Ok(());
            };
            let paint = PixmapPaint {
                opacity: op,
                ..Default::default()
            };
            pixmap.draw_pixmap(x0, y0, source.as_ref(), &paint, Transform::identity(), None);
            let composite_ms = t_composite.elapsed().as_secs_f64() * 1000.0;
            crate::scene3d::profile::record_frame(
                load_ms + timings.bvh_or_load_ms,
                timings.ibl_setup_ms,
                timings.render_pixels_ms,
                composite_ms,
            );
            Ok(())
        }
        _ => unreachable!(),
    }
}

pub(super) fn render_web_layer(
    layer: &Layer,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Web {
            x,
            y,
            width,
            height,
            src,
            opacity,
            scale,
            draft_viewport,
        } => {
            let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                .clamp(0.0, 1.0)
                * parent_opacity;
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let w = *width * s;
            let h = *height * s;
            if op <= 0.0 || w <= 0.0 || h <= 0.0 {
                return Ok(());
            }
            if src.trim().is_empty() {
                return Err(anyhow!("Web layer requires a non-empty HTML 'src' path"));
            }
            let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);
            let x0 = rx as i32;
            let y0 = ry as i32;
            let region_w = ((rx + w) as i32 - x0).max(1) as u32;
            let region_h = ((ry + h) as i32 - y0).max(1) as u32;
            let path = assets
                .web_paths
                .get(src)
                .cloned()
                .ok_or_else(|| anyhow!("Web layer HTML asset not preloaded: {src}"))?;
            let fps = assets.scene_fps.max(1);
            let frame_index = (time_sec.max(0.0) * fps as f32).round() as i64;
            let (cef_w, cef_h) = draft_viewport.unwrap_or((region_w, region_h));
            let source_pixmap = if let Some(video) = assets.web_clips.get(&(src.clone(), cef_w, cef_h)) {
                let idx = (frame_index.max(0) as usize).min(video.frame_count.saturating_sub(1));
                let raw = video.frame(idx)?;
                let premul = if video.width != cef_w || video.height != cef_h {
                    crate::cef::crop_rgba_to_logical(
                        raw.as_ref().clone(),
                        video.width,
                        video.height,
                        cef_w,
                        cef_h,
                    )
                } else {
                    raw.as_ref().clone()
                };
                let Some(size) = IntSize::from_wh(cef_w, cef_h) else {
                    return Ok(());
                };
                let Some(pm) = Pixmap::from_vec(premul, size) else {
                    return Ok(());
                };
                pm
            } else {
                let frame = crate::cef::render_frame(&path, frame_index, cef_w, cef_h, fps)
                    .map_err(|error| anyhow!("{error}"))?;
                if frame.width != cef_w
                    || frame.height != cef_h
                    || frame.rgba8.len() != (cef_w as usize) * (cef_h as usize) * 4
                {
                    return Err(anyhow!(
                        "cef-rs-renderer returned {}x{} for requested {}x{}",
                        frame.width,
                        frame.height,
                        cef_w,
                        cef_h
                    ));
                }
                let mut rgba = frame.rgba8;
                for px in rgba.chunks_exact_mut(4) {
                    let a = px[3] as u32;
                    px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
                    px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
                    px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
                }
                let Some(size) = IntSize::from_wh(cef_w, cef_h) else {
                    return Ok(());
                };
                let Some(pm) = Pixmap::from_vec(rgba, size) else {
                    return Ok(());
                };
                pm
            };
            if cef_w != region_w || cef_h != region_h {
                let paint = PixmapPaint {
                    opacity: op,
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                };
                let tf = Transform::from_scale(
                    region_w as f32 / cef_w as f32,
                    region_h as f32 / cef_h as f32,
                )
                .post_translate(x0 as f32, y0 as f32);
                pixmap.draw_pixmap(0, 0, source_pixmap.as_ref(), &paint, tf, None);
            } else {
                let paint = PixmapPaint {
                    opacity: op,
                    ..Default::default()
                };
                pixmap.draw_pixmap(
                    x0,
                    y0,
                    source_pixmap.as_ref(),
                    &paint,
                    Transform::identity(),
                    None,
                );
            }
            Ok(())
        }
        _ => unreachable!(),
    }
}

struct Vector2dRaster {
    pixmap: Arc<Pixmap>,
    x0: i32,
    y0: i32,
    region_w: u32,
    region_h: u32,
    opacity: f32,
}

fn rasterize_vector2d_layer(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
) -> Result<Option<Vector2dRaster>> {
    match &layer.kind {
        LayerKind::Vector2d {
            x,
            y,
            width,
            height,
            src,
            script,
            transparent,
            strict,
            vars,
            opacity,
            scale,
            draft,
        } => {
            let (rx, ry) = resolve_xy(layer, layout_override, *x, *y, time_sec);
            let op = eval_property(&layer.animations, AnimProperty::Opacity, time_sec, *opacity)
                .clamp(0.0, 1.0)
                * parent_opacity;
            let s = eval_property(&layer.animations, AnimProperty::Scale, time_sec, *scale);
            let w = *width * s;
            let h = *height * s;
            if op <= 0.0 || w <= 0.0 || h <= 0.0 {
                return Ok(None);
            }
            let (rx, ry) = apply_anchor(rx, ry, w, h, layer.anchor);
            let x0 = rx as i32;
            let y0 = ry as i32;
            let region_w = ((rx + w) as i32 - x0).max(1) as u32;
            let region_h = ((ry + h) as i32 - y0).max(1) as u32;

            let source = if !script.trim().is_empty() {
                script.clone()
            } else if !src.trim().is_empty() {
                assets
                    .vector2d_scripts
                    .get(src)
                    .cloned()
                    .ok_or_else(|| anyhow!("Vector2d script asset not preloaded: {src}"))?
            } else {
                return Err(anyhow!("Vector2d layer requires either 'src' or 'script'"));
            };

            let mut env_vars: BTreeMap<String, f64> =
                vars.iter().map(|(k, v)| (k.clone(), *v)).collect();
            for anim in &layer.animations {
                if anim.property == AnimProperty::Vars
                    && let Some(key) = &anim.var_key
                {
                    let base = env_vars.get(key).copied().unwrap_or(0.0);
                    let val =
                        eval_var_property(&layer.animations, key, time_sec, base as f32) as f64;
                    env_vars.insert(key.clone(), val);
                }
            }
            env_vars.insert("t".into(), time_sec as f64);
            let progress = if scene_duration > 0.0 {
                (time_sec / scene_duration).clamp(0.0, 1.0) as f64
            } else {
                0.0
            };
            env_vars.insert("progress".into(), progress);

            let (raster_w, raster_h) = if *draft {
                (
                    ((region_w as f32) * 0.5).ceil().max(1.0) as u32,
                    ((region_h as f32) * 0.5).ceil().max(1.0) as u32,
                )
            } else {
                (region_w, region_h)
            };
            let opts = vector2d_bridge::Vector2dOptions {
                width: raster_w,
                height: raster_h,
                transparent: *transparent,
                strict: *strict,
                vars: env_vars,
            };
            let frame_pm =
                vector2d_cache::render_cached_pixmap(&source, &opts).map_err(anyhow::Error::msg)?;
            if frame_pm.width() != raster_w || frame_pm.height() != raster_h {
                return Err(anyhow!(
                    "Vector2d renderer returned {}x{} for raster {}x{}",
                    frame_pm.width(),
                    frame_pm.height(),
                    raster_w,
                    raster_h
                ));
            }
            Ok(Some(Vector2dRaster {
                pixmap: frame_pm,
                x0,
                y0,
                region_w,
                region_h,
                opacity: op,
            }))
        }
        _ => unreachable!(),
    }
}

pub(super) fn vector2d_ink_bbox(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
) -> Result<Option<[f32; 4]>> {
    let Some(raster) = rasterize_vector2d_layer(
        layer,
        scene_duration,
        time_sec,
        assets,
        layout_override,
        parent_opacity,
    )?
    else {
        return Ok(None);
    };
    let w = raster.pixmap.width();
    let h = raster.pixmap.height();
    let data = raster.pixmap.data();
    let stride = w as usize * 4;
    let (mut min_x, mut min_y) = (w, h);
    let (mut max_x, mut max_y) = (0u32, 0u32);
    for y in 0..h {
        let row = &data[y as usize * stride..(y as usize + 1) * stride];
        for x in 0..w {
            if row[x as usize * 4 + 3] > 0 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x + 1);
                max_y = max_y.max(y + 1);
            }
        }
    }
    if max_x <= min_x || max_y <= min_y {
        return Ok(None);
    }
    let sx = raster.region_w as f32 / w.max(1) as f32;
    let sy = raster.region_h as f32 / h.max(1) as f32;
    Ok(Some([
        raster.x0 as f32 + min_x as f32 * sx,
        raster.y0 as f32 + min_y as f32 * sy,
        raster.x0 as f32 + max_x as f32 * sx,
        raster.y0 as f32 + max_y as f32 * sy,
    ]))
}

pub(super) fn render_vector2d_layer(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    _parent_transform: Transform,
) -> Result<()> {
    let Some(raster) = rasterize_vector2d_layer(
        layer,
        scene_duration,
        time_sec,
        assets,
        layout_override,
        parent_opacity,
    )?
    else {
        return Ok(());
    };
    if raster.pixmap.width() != raster.region_w || raster.pixmap.height() != raster.region_h {
        let paint = PixmapPaint {
            opacity: raster.opacity,
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        let sx = raster.region_w as f32 / raster.pixmap.width() as f32;
        let sy = raster.region_h as f32 / raster.pixmap.height() as f32;
        pixmap.draw_pixmap(
            0,
            0,
            Pixmap::as_ref(&raster.pixmap),
            &paint,
            Transform::from_scale(sx, sy).post_translate(raster.x0 as f32, raster.y0 as f32),
            None,
        );
    } else {
        let paint = PixmapPaint {
            opacity: raster.opacity,
            ..Default::default()
        };
        pixmap.draw_pixmap(
            raster.x0,
            raster.y0,
            Pixmap::as_ref(&raster.pixmap),
            &paint,
            Transform::identity(),
            None,
        );
    }
    Ok(())
}
