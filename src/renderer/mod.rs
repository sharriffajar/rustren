mod cache;
pub(crate) mod camera25d;
mod compositing;
mod container;
mod fx;
pub mod inspect;
mod layout;
mod living_raster;
pub(crate) mod lottie;
#[cfg(feature = "server")]
pub use lottie::set_allow_lottie_fs_reads;
mod media;
pub mod mesh3d;
mod shapes;
mod svg_draw;
mod temporal;
#[cfg(test)]
mod tests;
mod text;
#[cfg(feature = "gpu-3d")]
pub mod wgpu3d;
mod yuv;

pub use cache::{
    begin_render_cache_session, get_cache_stats, get_frame_dedup_stats, get_text_cache_stats,
    record_frame_dedup_hits, recycle_frame_buffer,
};
#[cfg(test)]
pub use cache::clear_render_caches;
#[cfg(test)]
pub use cache::RENDER_CACHE_SESSION_TEST_LOCK;
#[allow(unused_imports)]
pub use inspect::{
    LayerLayoutInfo, LayoutDiagnostic, LayoutDiagnosticKind, TextMeasureInfo,
    diagnose_layout_at_time, inspect_layout_at_time,
};
pub use temporal::{
    build_static_prefix_pixmap, compute_frame_temporal_signature_with_hash,
    compute_scene_content_hash,
};
#[cfg(test)]
pub use temporal::compute_frame_temporal_signature;

use anyhow::{Result, anyhow};
use cosmic_text::{FontSystem, SwashCache};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

#[cfg(test)]
use self::cache::GLOBAL_BLUR_CACHE;
use self::cache::{
    FRAME_DEDUP_HITS, FRAME_DEDUP_MISSES, GLOBAL_FRAME_DEDUP_CACHE, MAX_FRAME_DEDUP_CACHE_ENTRIES,
    ScratchPixmap, take_pooled_pixmap, take_pooled_yuv_buffer, take_scratch_rgba,
    with_thread_font_system,
};
use self::compositing::render_layer_scoped;
use self::layout::{LayoutBox, apply_anchor, effective_end_sec};
use self::yuv::rgba_to_yuv420p_into;

use crate::animation::{eval_color_property, eval_property};
use crate::assets::AssetStore;
use crate::encoder::{DirectOverlayBase, DirectOverlayRegion, DirectOverlaySpec};
use crate::schema::{
    AnimProperty, AnimValue, BlendModeSpec, Easing, FitSpec, Layer, LayerKind, Scene,
    TrackMatteMode,
};

/// Clear extra renderer caches owned by `media.rs` (shared SVG raster cache)
/// alongside `clear_render_caches()`.
pub fn clear_extra_render_caches() {
    media::clear_svg_raster_cache();
    crate::scene3d::clear_cache();
    #[cfg(feature = "gpu-3d")]
    wgpu3d::layer::clear_cache();
}

/// Fast SIMD-accelerated BT.601 planar YUV420p conversion (bit-identical to
/// `yuv::rgba_to_yuv420p_into`). Uses AVX2 on x86_64 when available.
pub(crate) fn rgba_to_yuv420p_fast(rgba: &[u8], width: u32, height: u32, out: &mut Vec<u8>) {
    let needed = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .expect("RGBA dimensions overflow usize");
    assert!(
        rgba.len() >= needed,
        "RGBA buffer too short for {}x{}: {} < {}",
        width,
        height,
        rgba.len(),
        needed
    );
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") && width >= 8 && height >= 2 {
            // SAFETY: AVX2 support verified at runtime via `is_x86_feature_detected!`,
            // and `rgba.len() >= width * height * 4` was checked above.
            unsafe {
                rgba_to_yuv420p_avx2(rgba, width, height, out);
            }
            return;
        }
    }
    rgba_to_yuv420p_into(rgba, width, height, out);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn rgba_to_yuv420p_avx2(rgba: &[u8], width: u32, height: u32, out: &mut Vec<u8>) {
    use std::arch::x86_64::*;

    let w = width as usize;
    let h = height as usize;
    let y_len = w * h;
    let uv_len = (w / 2) * (h / 2);
    let total_len = y_len + uv_len * 2;
    if out.len() != total_len {
        out.resize(total_len, 0);
    }
    let (y_plane, uv_planes) = out.split_at_mut(y_len);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);

    let row_stride = w * 4;
    let half_w = w / 2;
    let half_h = h / 2;
    let vec_blocks = half_w / 4; // 4 horizontal 2x2 blocks = 8 pixels per row

    let mask_ff = _mm256_set1_epi32(0xFF);
    let c128 = _mm256_set1_epi32(128);
    let c16 = _mm256_set1_epi32(16);

    let u_r = _mm_set1_epi32(-38);
    let u_g = _mm_set1_epi32(-74);
    let u_b = _mm_set1_epi32(112);
    let v_r = _mm_set1_epi32(112);
    let v_g = _mm_set1_epi32(-94);
    let v_b = _mm_set1_epi32(-18);
    let uv_round = _mm_set1_epi32(512);
    let uv_bias = _mm_set1_epi32(128);
    let uv_min = _mm_set1_epi32(16);
    let uv_max = _mm_set1_epi32(240);

    for by in 0..half_h {
        let r0_off = (by * 2) * row_stride;
        let r1_off = r0_off + row_stride;
        let y0_off = (by * 2) * w;
        let y1_off = y0_off + w;
        let uv_row_off = by * half_w;

        let mut bx = 0usize;
        for _ in 0..vec_blocks {
            let x_px = bx * 2;
            let src0 = unsafe { rgba.as_ptr().add(r0_off + x_px * 4) as *const __m256i };
            let src1 = unsafe { rgba.as_ptr().add(r1_off + x_px * 4) as *const __m256i };
            let p0 = unsafe { _mm256_loadu_si256(src0) };
            let p1 = unsafe { _mm256_loadu_si256(src1) };

            let r0 = _mm256_and_si256(p0, mask_ff);
            let g0 = _mm256_and_si256(_mm256_srli_epi32::<8>(p0), mask_ff);
            let b0 = _mm256_and_si256(_mm256_srli_epi32::<16>(p0), mask_ff);

            let r1 = _mm256_and_si256(p1, mask_ff);
            let g1 = _mm256_and_si256(_mm256_srli_epi32::<8>(p1), mask_ff);
            let b1 = _mm256_and_si256(_mm256_srli_epi32::<16>(p1), mask_ff);

            // Y = ((66*r + 129*g + 25*b + 128) >> 8) + 16
            let y0_sum = _mm256_add_epi32(
                _mm256_add_epi32(
                    _mm256_add_epi32(_mm256_slli_epi32::<6>(r0), _mm256_slli_epi32::<1>(r0)),
                    _mm256_add_epi32(_mm256_slli_epi32::<7>(g0), g0),
                ),
                _mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_add_epi32(_mm256_slli_epi32::<4>(b0), _mm256_slli_epi32::<3>(b0)),
                        b0,
                    ),
                    c128,
                ),
            );
            let y0_i32 = _mm256_add_epi32(_mm256_srli_epi32::<8>(y0_sum), c16);
            let y0_16 = _mm_packus_epi32(
                _mm256_castsi256_si128(y0_i32),
                _mm256_extracti128_si256::<1>(y0_i32),
            );
            let y0_8 = _mm_packus_epi16(y0_16, y0_16);
            unsafe {
                _mm_storel_epi64(
                    y_plane.as_mut_ptr().add(y0_off + x_px) as *mut __m128i,
                    y0_8,
                );
            }

            let y1_sum = _mm256_add_epi32(
                _mm256_add_epi32(
                    _mm256_add_epi32(_mm256_slli_epi32::<6>(r1), _mm256_slli_epi32::<1>(r1)),
                    _mm256_add_epi32(_mm256_slli_epi32::<7>(g1), g1),
                ),
                _mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_add_epi32(_mm256_slli_epi32::<4>(b1), _mm256_slli_epi32::<3>(b1)),
                        b1,
                    ),
                    c128,
                ),
            );
            let y1_i32 = _mm256_add_epi32(_mm256_srli_epi32::<8>(y1_sum), c16);
            let y1_16 = _mm_packus_epi32(
                _mm256_castsi256_si128(y1_i32),
                _mm256_extracti128_si256::<1>(y1_i32),
            );
            let y1_8 = _mm_packus_epi16(y1_16, y1_16);
            unsafe {
                _mm_storel_epi64(
                    y_plane.as_mut_ptr().add(y1_off + x_px) as *mut __m128i,
                    y1_8,
                );
            }

            // 2x2 chroma sums for 4 horizontal blocks.
            let rs_h = _mm256_hadd_epi32(_mm256_add_epi32(r0, r1), _mm256_setzero_si256());
            let r_sum4 = _mm_unpacklo_epi64(
                _mm256_castsi256_si128(rs_h),
                _mm256_extracti128_si256::<1>(rs_h),
            );
            let gs_h = _mm256_hadd_epi32(_mm256_add_epi32(g0, g1), _mm256_setzero_si256());
            let g_sum4 = _mm_unpacklo_epi64(
                _mm256_castsi256_si128(gs_h),
                _mm256_extracti128_si256::<1>(gs_h),
            );
            let bs_h = _mm256_hadd_epi32(_mm256_add_epi32(b0, b1), _mm256_setzero_si256());
            let b_sum4 = _mm_unpacklo_epi64(
                _mm256_castsi256_si128(bs_h),
                _mm256_extracti128_si256::<1>(bs_h),
            );

            let u_acc = _mm_add_epi32(
                _mm_add_epi32(_mm_mullo_epi32(u_r, r_sum4), _mm_mullo_epi32(u_g, g_sum4)),
                _mm_add_epi32(_mm_mullo_epi32(u_b, b_sum4), uv_round),
            );
            let u_val = _mm_min_epi32(
                _mm_max_epi32(_mm_add_epi32(_mm_srai_epi32::<10>(u_acc), uv_bias), uv_min),
                uv_max,
            );
            let u_16 = _mm_packus_epi32(u_val, u_val);
            let u_8 = _mm_packus_epi16(u_16, u_16);
            let u_bytes = (_mm_cvtsi128_si32(u_8) as u32).to_ne_bytes();
            u_plane[uv_row_off + bx..uv_row_off + bx + 4].copy_from_slice(&u_bytes);

            let v_acc = _mm_add_epi32(
                _mm_add_epi32(_mm_mullo_epi32(v_r, r_sum4), _mm_mullo_epi32(v_g, g_sum4)),
                _mm_add_epi32(_mm_mullo_epi32(v_b, b_sum4), uv_round),
            );
            let v_val = _mm_min_epi32(
                _mm_max_epi32(_mm_add_epi32(_mm_srai_epi32::<10>(v_acc), uv_bias), uv_min),
                uv_max,
            );
            let v_16 = _mm_packus_epi32(v_val, v_val);
            let v_8 = _mm_packus_epi16(v_16, v_16);
            let v_bytes = (_mm_cvtsi128_si32(v_8) as u32).to_ne_bytes();
            v_plane[uv_row_off + bx..uv_row_off + bx + 4].copy_from_slice(&v_bytes);

            bx += 4;
        }

        // Scalar tail for widths not divisible by 8.
        while bx < half_w {
            let i00 = r0_off + bx * 8;
            let i01 = i00 + 4;
            let i10 = r1_off + bx * 8;
            let i11 = i10 + 4;

            let (r00, g00, b00) = (rgba[i00] as i32, rgba[i00 + 1] as i32, rgba[i00 + 2] as i32);
            let (r01, g01, b01) = (rgba[i01] as i32, rgba[i01 + 1] as i32, rgba[i01 + 2] as i32);
            let (r10, g10, b10) = (rgba[i10] as i32, rgba[i10 + 1] as i32, rgba[i10 + 2] as i32);
            let (r11, g11, b11) = (rgba[i11] as i32, rgba[i11 + 1] as i32, rgba[i11 + 2] as i32);

            let y_x0 = bx * 2;
            y_plane[y0_off + y_x0] = (((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16) as u8;
            y_plane[y0_off + y_x0 + 1] =
                (((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16) as u8;
            y_plane[y1_off + y_x0] = (((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16) as u8;
            y_plane[y1_off + y_x0 + 1] =
                (((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16) as u8;

            let r_sum = r00 + r01 + r10 + r11;
            let g_sum = g00 + g01 + g10 + g11;
            let b_sum = b00 + b01 + b10 + b11;

            let uv_idx = uv_row_off + bx;
            u_plane[uv_idx] =
                (((-38 * r_sum - 74 * g_sum + 112 * b_sum + 512) >> 10) + 128).clamp(16, 240) as u8;
            v_plane[uv_idx] =
                (((112 * r_sum - 94 * g_sum - 18 * b_sum + 512) >> 10) + 128).clamp(16, 240) as u8;
            bx += 1;
        }
    }
}

/// Fast table-driven in-place conversion from premultiplied RGBA8 (tiny-skia)
/// to straight-alpha RGBA8 (FFmpeg `overlay` filter input).
pub fn unpremultiply_rgba_in_place(data: &mut [u8]) {
    static RECIP_LUT: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| {
        let mut lut = [0u32; 256];
        for a in 1..255u32 {
            // Fixed-point 16-bit scale factor: round((255 * 65536) / a).
            lut[a as usize] = (255 * 65536 + a / 2) / a;
        }
        lut
    });
    let lut = &*RECIP_LUT;
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 0 || a == 255 {
            continue;
        }
        let scale = lut[a as usize];
        px[0] = ((px[0] as u32 * scale + 32768) >> 16).min(255) as u8;
        px[1] = ((px[1] as u32 * scale + 32768) >> 16).min(255) as u8;
        px[2] = ((px[2] as u32 * scale + 32768) >> 16).min(255) as u8;
    }
}

/// One prepared overlay region owning its subset of overlay layers shifted into
/// region-local coordinates `(0..width, 0..height)`.
pub struct PreparedOverlayRegion {
    pub spec: DirectOverlayRegion,
    pub layers: Vec<Layer>,
}

/// Complete execution plan for the FFmpeg Direct-Overlay Fast-Path.
pub struct DirectOverlayPlan {
    pub encoder_spec: DirectOverlaySpec,
    pub regions: Vec<PreparedOverlayRegion>,
    pub all_overlays_static: bool,
}

fn all_layers_normal_blend(layers: &[Layer]) -> bool {
    layers.iter().all(|l| {
        if l.blend_mode != BlendModeSpec::Normal {
            return false;
        }
        if let LayerKind::Container { children, .. } = &l.kind
            && !all_layers_normal_blend(children)
        {
            return false;
        }
        true
    })
}

fn easing_can_overshoot(e: Easing) -> bool {
    matches!(
        e,
        Easing::EaseInBack
            | Easing::EaseOutBack
            | Easing::EaseInOutBack
            | Easing::CubicBezier
            | Easing::Spring
    )
}

fn prop_bounds(layer: &Layer, prop: AnimProperty, base: f32) -> Option<(f32, f32)> {
    let mut lo = base;
    let mut hi = base;
    for a in &layer.animations {
        if a.property != prop {
            continue;
        }
        if a.expr.is_some()
            || a.spring.is_some()
            || a.bezier.is_some()
            || easing_can_overshoot(a.easing)
        {
            return None;
        }
        if !a.keyframes.is_empty() {
            for kf in &a.keyframes {
                if kf.bezier.is_some() || easing_can_overshoot(kf.easing) {
                    return None;
                }
                match kf.value {
                    AnimValue::Number(v) if v.is_finite() => {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                    _ => return None,
                }
            }
        } else {
            let (AnimValue::Number(f), AnimValue::Number(t)) = (&a.from, &a.to) else {
                return None;
            };
            if !f.is_finite() || !t.is_finite() {
                return None;
            }
            lo = lo.min(*f).min(*t);
            hi = hi.max(*f).max(*t);
        }
    }
    Some((lo, hi))
}

fn shift_layer_coords(layer: &Layer, dx: f32, dy: f32) -> Layer {
    let mut shifted = layer.clone();
    if dx.abs() < 1e-6 && dy.abs() < 1e-6 {
        return shifted;
    }
    let is_circle = matches!(shifted.kind, LayerKind::Circle { .. });
    match &mut shifted.kind {
        LayerKind::Rect { x, y, .. } | LayerKind::Text { x, y, .. } => {
            *x -= dx;
            *y -= dy;
        }
        LayerKind::Circle { cx, cy, .. } => {
            *cx -= dx;
            *cy -= dy;
        }
        _ => {}
    }
    for a in &mut shifted.animations {
        // For `Circle`, `AnimProperty::X`/`Y` are additive offsets on top of `(cx, cy)`,
        // so only `Cx`/`Cy` are absolute positions to shift (shifting `X`/`Y` too would
        // double-subtract `dx`/`dy`).
        let delta = match (is_circle, a.property) {
            (true, AnimProperty::Cx) | (false, AnimProperty::X | AnimProperty::Cx) => Some(dx),
            (true, AnimProperty::Cy) | (false, AnimProperty::Y | AnimProperty::Cy) => Some(dy),
            _ => None,
        };
        if let Some(d) = delta {
            if let AnimValue::Number(ref mut v) = a.from {
                *v -= d;
            }
            if let AnimValue::Number(ref mut v) = a.to {
                *v -= d;
            }
            for kf in &mut a.keyframes {
                if let AnimValue::Number(ref mut v) = kf.value {
                    *v -= d;
                }
            }
        }
    }
    shifted
}

/// Compute a conservative axis-aligned bounding box `[x0, y0, x1, y1]` for a
/// simple overlay layer, returning `None` if bounds cannot be safely bounded
/// tightly (caller falls back to full canvas).
fn conservative_overlay_layer_bbox(
    layer: &Layer,
    font_system: &mut FontSystem,
) -> Option<[f32; 4]> {
    if layer.parent.is_some()
        || layer.echo.is_some()
        || layer.wave_warp.is_some()
        || layer.uv_warp.is_some()
        || layer.relight.is_some()
        || layer.track_matte != TrackMatteMode::None
        || layer.grain > 0.0
        || layer.vignette > 0.0
        || layer.halftone > 0.0
        || layer.motion_blur > 0.01
        || layer.rotate_x.abs() > 1e-4
        || layer.rotate_y.abs() > 1e-4
        || layer.skew_x.abs() > 1e-4
        || layer.skew_y.abs() > 1e-4
        || (layer.scale_x - 1.0).abs() > 1e-4
        || (layer.scale_y - 1.0).abs() > 1e-4
    {
        return None;
    }
    if layer.animations.iter().any(|a| {
        matches!(
            a.property,
            AnimProperty::Rotation
                | AnimProperty::SkewX
                | AnimProperty::SkewY
                | AnimProperty::Scale
                | AnimProperty::ScaleX
                | AnimProperty::ScaleY
                | AnimProperty::RotateX
                | AnimProperty::RotateY
                | AnimProperty::RotateZ
                | AnimProperty::Perspective
        )
    }) {
        return None;
    }

    let mut extra_pad = 4.0f32 + layer.blur.max(0.0) * 3.0;
    let (mut sx_lo, mut sy_lo, mut sx_hi, mut sy_hi) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    if let Some(ref sh) = layer.shadow {
        let sb = sh.blur.max(0.0) * 3.0;
        sx_lo = (sh.offset_x - sb).min(0.0);
        sy_lo = (sh.offset_y - sb).min(0.0);
        sx_hi = (sh.offset_x + sb).max(0.0);
        sy_hi = (sh.offset_y + sb).max(0.0);
    }

    let (x0, y0, x1, y1) = match &layer.kind {
        LayerKind::Rect {
            x,
            y,
            width,
            height,
            border_width,
            rotation,
            scale,
            ..
        } => {
            if rotation.abs() > 1e-4 || (*scale - 1.0).abs() > 1e-4 {
                return None;
            }
            let (x_min, x_max) = prop_bounds(layer, AnimProperty::X, *x)?;
            let (y_min, y_max) = prop_bounds(layer, AnimProperty::Y, *y)?;
            let (w_min, w_max) = prop_bounds(layer, AnimProperty::Width, *width)?;
            let (h_min, h_max) = prop_bounds(layer, AnimProperty::Height, *height)?;
            extra_pad += border_width.max(0.0);
            let (ax, ay) = layer.anchor.factors();
            let bx0 = x_min - ax * w_max.max(0.0);
            let by0 = y_min - ay * h_max.max(0.0);
            let bx1 = x_max + (1.0 - ax) * w_max.max(w_min).max(0.0);
            let by1 = y_max + (1.0 - ay) * h_max.max(h_min).max(0.0);
            (bx0, by0, bx1, by1)
        }
        LayerKind::Circle {
            cx,
            cy,
            r,
            border_width,
            scale,
            ..
        } => {
            if (*scale - 1.0).abs() > 1e-4 {
                return None;
            }
            let (cx_min, cx_max) = prop_bounds(layer, AnimProperty::Cx, *cx)?;
            let (cy_min, cy_max) = prop_bounds(layer, AnimProperty::Cy, *cy)?;
            // `Circle` applies `AnimProperty::X`/`Y` as additive offsets on top of `(cx, cy)`.
            let (ox_min, ox_max) = prop_bounds(layer, AnimProperty::X, 0.0)?;
            let (oy_min, oy_max) = prop_bounds(layer, AnimProperty::Y, 0.0)?;
            let (_, r_max) = prop_bounds(layer, AnimProperty::R, *r)?;
            let rad = r_max.max(0.0) + border_width.max(0.0);
            (
                cx_min + ox_min - rad,
                cy_min + oy_min - rad,
                cx_max + ox_max + rad,
                cy_max + oy_max + rad,
            )
        }
        LayerKind::Text {
            x,
            y,
            content,
            spans,
            font_size,
            line_height,
            letter_spacing,
            font_family,
            font_weight,
            text_align,
            max_width,
            scale,
            outline,
            text_animator,
            dynamic,
            ..
        } => {
            if text_animator.is_some()
                || dynamic.is_some()
                || (*scale - 1.0).abs() > 1e-4
                || *text_align != crate::schema::TextAlignSpec::Left
            {
                return None;
            }
            let (x_min, x_max) = prop_bounds(layer, AnimProperty::X, *x)?;
            let (y_min, y_max) = prop_bounds(layer, AnimProperty::Y, *y)?;
            let (mw, mh) = text::measure_text_size(
                font_system,
                content,
                spans,
                *font_size,
                *line_height,
                *letter_spacing,
                font_family.as_deref(),
                *font_weight,
                *max_width,
                1.0,
            );
            let box_w = text::resolve_text_box_width(None, *max_width, mw, *text_align);
            let out_pad = outline.as_ref().map(|o| o.width.max(0.0) * 2.0).unwrap_or(0.0);
            extra_pad += out_pad + 12.0;
            let (ax, ay) = layer.anchor.factors();
            let bx0 = x_min - ax * box_w;
            let by0 = y_min - ay * mh;
            let bx1 = x_max + (1.0 - ax) * box_w + (*font_size * 0.5).max(8.0);
            let by1 = y_max + (1.0 - ay) * mh + (*font_size * 0.5).max(8.0);
            (bx0, by0, bx1, by1)
        }
        _ => return None,
    };

    Some([
        x0 + sx_lo - extra_pad,
        y0 + sy_lo - extra_pad,
        x1 + sx_hi + extra_pad,
        y1 + sy_hi + extra_pad,
    ])
}

fn is_overlay_layer_fully_static(layer: &Layer, scene_duration: f32) -> bool {
    temporal::is_layer_fully_static(layer, scene_duration)
}

/// Detect whether `scene` qualifies for the FFmpeg Direct-Overlay Fast-Path
/// (bottom layer is a full-screen untransformed opaque `<video>` covering the
/// full duration, and all overlay layers use `Normal` blend mode).
pub fn detect_direct_overlay_plan(
    scene: &Scene,
    assets: &AssetStore,
    total_frames: u32,
) -> Option<DirectOverlayPlan> {
    if std::env::var("RUSTREN_DISABLE_DIRECT_OVERLAY")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    {
        return None;
    }
    if scene.world.is_some() || scene.layers.is_empty() || total_frames == 0 {
        return None;
    }
    let cw = scene.canvas.width;
    let ch = scene.canvas.height;
    if !cw.is_multiple_of(2) || !ch.is_multiple_of(2) {
        return None;
    }

    let dur = scene.canvas.duration_secs;
    let base_layer = &scene.layers[0];
    let overlays = &scene.layers[1..];

    if base_layer.start_sec > 1e-4
        || effective_end_sec(base_layer, dur) < dur - 1e-4
        || !base_layer.animations.is_empty()
        || base_layer.parent.is_some()
        || base_layer.blend_mode != BlendModeSpec::Normal
        || base_layer.blur > 0.0
        || base_layer.motion_blur > 0.01
        || base_layer.shadow.is_some()
        || base_layer.grain > 0.0
        || base_layer.vignette > 0.0
        || base_layer.halftone > 0.0
        || base_layer.wave_warp.is_some()
        || base_layer.track_matte != TrackMatteMode::None
        || base_layer.uv_warp.is_some()
        || base_layer.relight.is_some()
        || base_layer.echo.is_some()
        || base_layer.skew_x.abs() > 1e-4
        || base_layer.skew_y.abs() > 1e-4
        || base_layer.rotate_x.abs() > 1e-4
        || base_layer.rotate_y.abs() > 1e-4
        || (base_layer.scale_x - 1.0).abs() > 1e-4
        || (base_layer.scale_y - 1.0).abs() > 1e-4
    {
        return None;
    }

    let (x, y, width, height, video_key, fit, focal_x, focal_y, opacity, rotation, scale) =
        match &base_layer.kind {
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
                if luma_key.is_some()
                    || trim_start_sec.abs() > 1e-4
                    || trim_end_sec.is_some()
                    || (*playback_rate - 1.0).abs() > 1e-4
                    || *loop_video
                {
                    return None;
                }
                (
                    x,
                    y,
                    width,
                    height,
                    src.clone(),
                    fit,
                    focal_x,
                    focal_y,
                    opacity,
                    rotation,
                    scale,
                )
            }
            LayerKind::Three {
                x,
                y,
                width,
                height,
                src,
                alpha,
                fit,
                focal_x,
                focal_y,
                opacity,
                rotation,
                scale,
                ..
            } => {
                if *alpha {
                    return None;
                }
                let key = crate::assets::three_video_store_key(
                    src,
                    base_layer,
                    scene.canvas.duration_secs,
                    *width,
                    *height,
                    *alpha,
                );
                (
                    x, y, width, height, key, fit, focal_x, focal_y, opacity, rotation, scale,
                )
            }
            _ => return None,
        };

    if *opacity < 1.0 - 1e-4 || rotation.abs() > 1e-4 || (*scale - 1.0).abs() > 1e-4 {
        return None;
    }

    let video = assets.videos.get(&video_key)?;
    if video.has_alpha || video.frame_count == 0 || !video.path.exists() {
        return None;
    }

    let w = width.unwrap_or(video.width as f32);
    let h = height.unwrap_or(video.height as f32);
    let (ax, ay) = apply_anchor(*x, *y, w, h, base_layer.anchor);
    if ax.abs() > 1e-3
        || ay.abs() > 1e-3
        || (w - cw as f32).abs() > 1e-3
        || (h - ch as f32).abs() > 1e-3
    {
        return None;
    }

    let src_ar = video.width as f64 / video.height.max(1) as f64;
    let dst_ar = cw as f64 / ch.max(1) as f64;
    if *fit == FitSpec::Contain && (src_ar - dst_ar).abs() >= 1e-3 {
        return None;
    }

    // Ensure no overlay can sort behind the base video, inherit its transform,
    // or require non-SrcOver blend modes against the base video pixels.
    let base_name = base_layer.name.as_deref();
    for ol in overlays {
        if ol.z_index < base_layer.z_index
            || ol
                .animations
                .iter()
                .any(|a| a.property == AnimProperty::ZIndex)
        {
            return None;
        }
        if let Some(bn) = base_name
            && ol.parent.as_deref() == Some(bn)
        {
            return None;
        }
    }
    if !all_layers_normal_blend(overlays) {
        return None;
    }

    let video_dur = video.frame_count as f64 / video.fps.max(1e-3) as f64;
    let target_dur = total_frames as f64 / scene.canvas.fps.max(1) as f64;
    let tail_pad_secs = if video_dur < target_dur + 0.1 {
        (target_dur - video_dur + 0.5).max(0.25)
    } else {
        0.0
    };

    let base_spec = DirectOverlayBase {
        video_path: video.path.clone(),
        src_width: video.width,
        src_height: video.height,
        fit: *fit,
        focal_x: *focal_x,
        focal_y: *focal_y,
        tail_pad_secs,
    };

    if overlays.is_empty() {
        return Some(DirectOverlayPlan {
            encoder_spec: DirectOverlaySpec {
                base: base_spec,
                strip_width: 0,
                strip_height: 0,
                regions: Vec::new(),
                total_frames,
                static_overlay_png: None,
            },
            regions: Vec::new(),
            all_overlays_static: true,
        });
    }

    let all_overlays_static = overlays
        .iter()
        .all(|l| is_overlay_layer_fully_static(l, dur));

    // Try conservative spatial bounding-box decomposition so disjoint small
    // overlays (e.g. top badge + bottom progress bar) pack into a tiny strip.
    let layer_bboxes: Option<Vec<[u32; 4]>> =
        with_thread_font_system(assets, |font_system, _swash| {
            let mut boxes = Vec::with_capacity(overlays.len());
            for ol in overlays {
                let Some([bx0, by0, bx1, by1]) = conservative_overlay_layer_bbox(ol, font_system)
                else {
                    return Ok(None);
                };
                let x0 = (bx0.floor().max(0.0) as u32).min(cw) & !1;
                let y0 = (by0.floor().max(0.0) as u32).min(ch) & !1;
                let x1 = ((bx1.ceil().max(0.0) as u32).min(cw).saturating_add(1) & !1).min(cw);
                let y1 = ((by1.ceil().max(0.0) as u32).min(ch).saturating_add(1) & !1).min(ch);
                boxes.push([x0, y0, x1.max(x0), y1.max(y0)]);
            }
            Ok(Some(boxes))
        })
        .ok()
        .flatten();

    let mut prepared_regions: Vec<PreparedOverlayRegion> = Vec::new();
    let mut use_packed_regions = false;

    if let Some(boxes) = layer_bboxes {
        // Group indices whose boxes overlap (or are within 16px) to guarantee
        // exact z-order for any intersecting layers.
        let mut groups: Vec<([u32; 4], Vec<usize>)> = Vec::new();
        for (idx, b) in boxes.iter().enumerate() {
            if b[2] <= b[0] || b[3] <= b[1] {
                continue;
            }
            groups.push((*b, vec![idx]));
        }
        loop {
            let mut merged = false;
            'outer: for i in 0..groups.len() {
                for j in (i + 1)..groups.len() {
                    let a = groups[i].0;
                    let b = groups[j].0;
                    let pad = 16u32;
                    let overlaps = a[0] <= b[2].saturating_add(pad)
                        && b[0] <= a[2].saturating_add(pad)
                        && a[1] <= b[3].saturating_add(pad)
                        && b[1] <= a[3].saturating_add(pad);
                    if overlaps {
                        let u = [
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[2].max(b[2]),
                            a[3].max(b[3]),
                        ];
                        let mut idxs = groups.remove(j).1;
                        groups[i].0 = u;
                        groups[i].1.append(&mut idxs);
                        groups[i].1.sort_unstable();
                        merged = true;
                        break 'outer;
                    }
                }
            }
            if !merged {
                break;
            }
        }

        if groups.is_empty() {
            return Some(DirectOverlayPlan {
                encoder_spec: DirectOverlaySpec {
                    base: base_spec,
                    strip_width: 0,
                    strip_height: 0,
                    regions: Vec::new(),
                    total_frames,
                    static_overlay_png: None,
                },
                regions: Vec::new(),
                all_overlays_static: true,
            });
        }

        if groups.len() <= 4 {
            // Sort top-to-bottom for deterministic packing.
            groups.sort_by_key(|(b, _)| (b[1], b[0]));
            let max_w = groups
                .iter()
                .map(|(b, _)| b[2] - b[0])
                .max()
                .unwrap_or(cw);
            let total_h: u32 = groups.iter().map(|(b, _)| b[3] - b[1]).sum();
            let packed_area = (max_w as u64) * (total_h as u64);
            let full_area = (cw as u64) * (ch as u64);
            if max_w > 0 && total_h > 0 && packed_area * 5 < full_area * 3 {
                let mut strip_y = 0u32;
                for (b, idxs) in groups {
                    let rw = b[2] - b[0];
                    let rh = b[3] - b[1];
                    let shifted_layers: Vec<Layer> = idxs
                        .into_iter()
                        .map(|li| shift_layer_coords(&overlays[li], b[0] as f32, b[1] as f32))
                        .collect();
                    prepared_regions.push(PreparedOverlayRegion {
                        spec: DirectOverlayRegion {
                            dst_x: b[0],
                            dst_y: b[1],
                            width: rw,
                            height: rh,
                            strip_y,
                        },
                        layers: shifted_layers,
                    });
                    strip_y += rh;
                }
                use_packed_regions = true;
            }
        }
    }

    if !use_packed_regions {
        prepared_regions.push(PreparedOverlayRegion {
            spec: DirectOverlayRegion {
                dst_x: 0,
                dst_y: 0,
                width: cw,
                height: ch,
                strip_y: 0,
            },
            layers: overlays.to_vec(),
        });
    }

    let strip_width = prepared_regions
        .iter()
        .map(|r| r.spec.width)
        .max()
        .unwrap_or(cw);
    let strip_height: u32 = prepared_regions.iter().map(|r| r.spec.height).sum();
    let encoder_regions: Vec<DirectOverlayRegion> =
        prepared_regions.iter().map(|r| r.spec.clone()).collect();

    Some(DirectOverlayPlan {
        encoder_spec: DirectOverlaySpec {
            base: base_spec,
            strip_width,
            strip_height,
            regions: encoder_regions,
            total_frames,
            static_overlay_png: None,
        },
        regions: prepared_regions,
        all_overlays_static,
    })
}

fn fnv1a_feed_u64(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

/// Compute a temporal signature for one prepared overlay region's active layers
/// so static regions (e.g. a top pill badge after its 0.5s fade-in) are cached
/// and copied verbatim across thousands of frames.
fn compute_region_signature(layers: &[Layer], time_sec: f32, dur: f32) -> Option<u64> {
    let mut h: u64 = 0xcbf29ce484222325;
    for (idx, l) in layers.iter().enumerate() {
        let end_sec = effective_end_sec(l, dur);
        if time_sec < l.start_sec || time_sec > end_sec {
            continue;
        }
        if l.grain > 0.0
            || l.echo.is_some()
            || l.uv_warp.is_some()
            || l.relight.is_some()
            || l.motion_blur > 0.01
            || l.track_matte != TrackMatteMode::None
            || l.parent.is_some()
            || l.wave_warp.as_ref().is_some_and(|w| w.speed.abs() > 1e-6)
        {
            return None;
        }
        match &l.kind {
            LayerKind::Video { .. }
            | LayerKind::Three { .. }
            | LayerKind::Waveform { .. }
            | LayerKind::Lottie { .. }
            | LayerKind::Caption { .. }
            | LayerKind::Container { .. } => return None,
            LayerKind::Particles { count, .. } if *count > 0 => return None,
            LayerKind::Path {
                morph_keyframes, ..
            } if !morph_keyframes.is_empty() => return None,
            LayerKind::Text {
                text_animator: Some(_),
                ..
            } => return None,
            LayerKind::Text {
                content, dynamic, ..
            } if dynamic.is_some() => {
                let resolved =
                    text::resolve_dynamic_text(l, content, dynamic.as_ref(), time_sec, dur);
                fnv1a_feed_u64(&mut h, resolved.as_bytes());
                fnv1a_feed_u64(&mut h, &[0xfd]);
            }
            _ => {}
        }
        fnv1a_feed_u64(&mut h, &(idx as u32).to_le_bytes());
        for a in &l.animations {
            if a.expr.is_some() {
                return None;
            }
            fnv1a_feed_u64(&mut h, &[a.property as u8]);
            if matches!(a.property, AnimProperty::Color | AnimProperty::BorderColor) {
                if let Some(col) = eval_color_property(&l.animations, a.property, time_sec, None) {
                    fnv1a_feed_u64(&mut h, col.as_bytes());
                }
            } else {
                let val = eval_property(&l.animations, a.property, time_sec, 0.0);
                fnv1a_feed_u64(&mut h, &((val * 100.0).round() as i32).to_le_bytes());
            }
            fnv1a_feed_u64(&mut h, &[0xfe]);
        }
    }
    Some(h)
}

/// Render all overlay regions for `time_sec` into a single packed straight-RGBA
/// strip buffer (`strip_width x strip_height x 4`), reusing per-region cached
/// straight-RGBA pixels whenever a region's temporal signature is unchanged.
pub fn render_direct_overlay_strip(
    plan: &DirectOverlayPlan,
    scene: &Scene,
    assets: &AssetStore,
    time_sec: f32,
    region_cache: &mut [Option<(u64, Vec<u8>)>],
) -> Result<Vec<u8>> {
    let strip_w = plan.encoder_spec.strip_width as usize;
    let strip_h = plan.encoder_spec.strip_height as usize;
    let total_bytes = strip_w * strip_h * 4;
    let mut strip = take_pooled_yuv_buffer(total_bytes);
    if strip.len() != total_bytes {
        strip.resize(total_bytes, 0);
    } else {
        strip.fill(0);
    }

    let dur = scene.canvas.duration_secs;
    let strip_stride = strip_w * 4;

    for (ri, region) in plan.regions.iter().enumerate() {
        let rw = region.spec.width;
        let rh = region.spec.height;
        let reg_stride = rw as usize * 4;
        let sig = compute_region_signature(&region.layers, time_sec, dur);

        let copy_into_strip = |src: &[u8], strip: &mut [u8]| {
            if rw as usize == strip_w {
                let dst_off = region.spec.strip_y as usize * strip_stride;
                strip[dst_off..dst_off + src.len()].copy_from_slice(src);
            } else {
                for row in 0..rh as usize {
                    let dst_off = (region.spec.strip_y as usize + row) * strip_stride;
                    let src_off = row * reg_stride;
                    strip[dst_off..dst_off + reg_stride]
                        .copy_from_slice(&src[src_off..src_off + reg_stride]);
                }
            }
        };

        if let Some(s) = sig
            && let Some((cached_sig, ref cached_bytes)) = region_cache[ri]
            && cached_sig == s
        {
            copy_into_strip(cached_bytes, &mut strip);
            continue;
        }

        let mut pm = ScratchPixmap::new(rw, rh)
            .ok_or_else(|| anyhow!("Failed to allocate overlay region pixmap {}x{}", rw, rh))?;
        with_thread_font_system(assets, |font_system, swash_cache| {
            let mut active: Vec<usize> = region
                .layers
                .iter()
                .enumerate()
                .filter_map(|(i, l)| {
                    let end_sec = effective_end_sec(l, dur);
                    if time_sec >= l.start_sec && time_sec <= end_sec {
                        Some(i)
                    } else {
                        None
                    }
                })
                .collect();
            if active.iter().any(|&i| region.layers[i].z_index != 0.0) {
                active.sort_by(|&a, &b| {
                    region.layers[a]
                        .z_index
                        .total_cmp(&region.layers[b].z_index)
                });
            }
            let has_parenting = region.layers.iter().any(|l| l.parent.is_some());
            let parent_lookup: std::collections::HashMap<&str, &Layer> = if has_parenting {
                region
                    .layers
                    .iter()
                    .filter_map(|l| l.name.as_deref().map(|n| (n, l)))
                    .collect()
            } else {
                std::collections::HashMap::new()
            };
            for idx in active {
                let layer = &region.layers[idx];
                let inherited_transform = if has_parenting && layer.parent.is_some() {
                    resolve_parent_chain_transform(layer, &parent_lookup, time_sec)
                } else {
                    Transform::identity()
                };
                render_layer_with_transform(
                    layer,
                    dur,
                    time_sec,
                    assets,
                    font_system,
                    swash_cache,
                    &mut pm,
                    None,
                    1.0,
                    inherited_transform,
                )?;
            }
            Ok(())
        })?;

        unpremultiply_rgba_in_place(pm.data_mut());
        copy_into_strip(pm.data(), &mut strip);
        if let Some(s) = sig {
            region_cache[ri] = Some((s, pm.data().to_vec()));
        }
    }

    Ok(strip)
}

pub fn parse_hex_color(hex: &str, opacity_override: f32) -> Result<Color> {
    let trimmed = hex.trim();
    // Accept the CSS named colors that LLM-authored scenes tend to produce,
    // so `color="white"` renders instead of failing during the render pass.
    let owned;
    let trimmed = match crate::fix::named_color_to_hex(trimmed) {
        Some(hex) => {
            owned = hex;
            owned
        }
        None => trimmed,
    };
    if let Some(inner) = trimmed
        .strip_prefix("rgba(")
        .or_else(|| trimmed.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let r: f32 = parts[0].parse()?;
            let g: f32 = parts[1].parse()?;
            let b: f32 = parts[2].parse()?;
            let a_raw: f32 = if parts.len() == 4 {
                parts[3].parse()?
            } else {
                1.0
            };
            let a_norm = if a_raw > 1.0 { a_raw / 255.0 } else { a_raw };
            let alpha = (a_norm * opacity_override.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            return Color::from_rgba(
                (r / 255.0).clamp(0.0, 1.0),
                (g / 255.0).clamp(0.0, 1.0),
                (b / 255.0).clamp(0.0, 1.0),
                alpha,
            )
            .ok_or_else(|| anyhow!("Invalid RGBA values in '{}'", hex));
        }
        return Err(anyhow!("Invalid rgb/rgba color: {}", hex));
    }

    let hex = trimmed.trim_start_matches('#');
    if !hex.is_ascii() {
        return Err(anyhow!("Invalid non-ASCII hex color: #{}", hex));
    }
    // CSS shorthand hex: expand `#RGB`/`#RGBA` by doubling each nibble so the
    // schema's `{3}` alternative renders instead of failing.
    let expanded;
    let hex = match hex.len() {
        3 | 4 => {
            expanded = hex.chars().flat_map(|c| [c, c]).collect::<String>();
            expanded.as_str()
        }
        _ => hex,
    };
    let (r, g, b, a) = match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16)?;
            let g = u8::from_str_radix(&hex[2..4], 16)?;
            let b = u8::from_str_radix(&hex[4..6], 16)?;
            (r, g, b, 255)
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16)?;
            let g = u8::from_str_radix(&hex[2..4], 16)?;
            let b = u8::from_str_radix(&hex[4..6], 16)?;
            let a = u8::from_str_radix(&hex[6..8], 16)?;
            (r, g, b, a)
        }
        _ => return Err(anyhow!("Invalid hex color: #{}", hex)),
    };
    let alpha = ((a as f32 / 255.0) * opacity_override.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    Color::from_rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, alpha)
        .ok_or_else(|| anyhow!("Invalid RGBA values"))
}

#[cfg(test)]
pub fn render_frame(scene: &Scene, assets: &AssetStore, frame_idx: u32) -> Result<Vec<u8>> {
    render_frame_with_base(scene, assets, frame_idx, 0, None)
}

#[cfg(test)]
pub fn render_frame_with_base(
    scene: &Scene,
    assets: &AssetStore,
    frame_idx: u32,
    static_prefix_len: usize,
    static_base: Option<&Pixmap>,
) -> Result<Vec<u8>> {
    let time_sec = frame_idx as f32 / scene.canvas.fps as f32;
    let (bytes, _) = render_frame_at_time_with_base_profile(
        scene,
        assets,
        time_sec,
        static_prefix_len,
        static_base,
        false,
    )?;
    Ok(bytes)
}

pub fn render_frame_arc_with_sig(
    scene: &Scene,
    assets: &AssetStore,
    time_sec: f32,
    sig: Option<u64>,
    static_prefix_len: usize,
    static_base: Option<&Pixmap>,
    collect_profile: bool,
) -> Result<(Arc<Vec<u8>>, Vec<u64>)> {
    if let Some(key) = sig
        && let Some(cached) = GLOBAL_FRAME_DEDUP_CACHE
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned()
    {
        FRAME_DEDUP_HITS.fetch_add(1, Ordering::Relaxed);
        return Ok((cached, Vec::new()));
    }
    FRAME_DEDUP_MISSES.fetch_add(1, Ordering::Relaxed);
    let (bytes, layer_ns) = render_frame_at_time_with_base_profile(
        scene,
        assets,
        time_sec,
        static_prefix_len,
        static_base,
        collect_profile,
    )?;
    let out_bytes = if scene.canvas.width.is_multiple_of(2) && scene.canvas.height.is_multiple_of(2)
    {
        let needed = (scene.canvas.width as usize * scene.canvas.height as usize * 3) / 2;
        let mut yuv = take_pooled_yuv_buffer(needed);
        rgba_to_yuv420p_fast(&bytes, scene.canvas.width, scene.canvas.height, &mut yuv);
        cache::recycle_rgba_buffer(bytes);
        yuv
    } else {
        bytes
    };
    let arc = Arc::new(out_bytes);
    if let Some(key) = sig {
        let mut drained: Vec<Arc<Vec<u8>>> = Vec::new();
        {
            let mut guard = GLOBAL_FRAME_DEDUP_CACHE
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if guard.len() >= MAX_FRAME_DEDUP_CACHE_ENTRIES {
                drained.extend(guard.drain().map(|(_, v)| v));
            }
            guard.insert(key, arc.clone());
        }
        for old_arc in drained {
            if let Ok(buf) = Arc::try_unwrap(old_arc) {
                recycle_frame_buffer(buf);
            }
        }
    }
    Ok((arc, layer_ns))
}

pub fn render_frame_at_time(scene: &Scene, assets: &AssetStore, time_sec: f32) -> Result<Vec<u8>> {
    let (bytes, _) =
        render_frame_at_time_with_base_profile(scene, assets, time_sec, 0, None, false)?;
    Ok(bytes)
}

pub fn render_frame_at_time_with_base_profile(
    scene: &Scene,
    assets: &AssetStore,
    time_sec: f32,
    static_prefix_len: usize,
    static_base: Option<&Pixmap>,
    collect_profile: bool,
) -> Result<(Vec<u8>, Vec<u64>)> {
    let width = scene.canvas.width;
    let height = scene.canvas.height;

    let slice = &scene.layers[static_prefix_len..];
    let dur = scene.canvas.duration_secs;
    let mut active_indices: Vec<usize> = slice
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let end_sec = effective_end_sec(l, dur);
            if time_sec >= l.start_sec && time_sec <= end_sec {
                Some(i)
            } else {
                None
            }
        })
        .collect();

    let needs_z_sort = active_indices.iter().any(|&i| {
        let l = &slice[i];
        l.z_index != 0.0
            || l.animations
                .iter()
                .any(|a| a.property == AnimProperty::ZIndex)
    });
    if needs_z_sort {
        let mut ranked: Vec<(usize, f32)> = active_indices
            .into_iter()
            .map(|i| {
                let l = &slice[i];
                (
                    i,
                    eval_property(&l.animations, AnimProperty::ZIndex, time_sec, l.z_index),
                )
            })
            .collect();
        ranked.sort_by(|a, b| a.1.total_cmp(&b.1));
        active_indices = ranked.into_iter().map(|(i, _)| i).collect();
    }

    let first_overwrites_all = static_prefix_len == 0
        && scene.world.is_none()
        && active_indices.first().is_some_and(|&i| {
            media::layer_overwrites_full_canvas_opaquely(
                &slice[i],
                assets,
                scene.canvas.duration_secs,
                time_sec,
                width,
                height,
            )
        });

    let mut pixmap = if first_overwrites_all {
        let needed = (width as usize) * (height as usize) * 4;
        let buf = take_scratch_rgba(needed, false);
        tiny_skia::IntSize::from_wh(width, height)
            .and_then(|sz| Pixmap::from_vec(buf, sz))
            .ok_or_else(|| anyhow!("Failed to allocate pixmap {}x{}", width, height))?
    } else {
        match static_base {
            Some(base) => take_pooled_pixmap(base).unwrap_or_else(|| base.clone()),
            None => {
                let mut p = Pixmap::new(width, height)
                    .ok_or_else(|| anyhow!("Failed to allocate pixmap {}x{}", width, height))?;
                let bg = parse_hex_color(&scene.canvas.background, 1.0)?;
                p.fill(bg);
                p
            }
        }
    };

    let mut layer_ns = if collect_profile {
        vec![0u64; scene.layers.len()]
    } else {
        Vec::new()
    };

    with_thread_font_system(assets, |font_system, swash_cache| {

        let world_cam = scene
            .world
            .as_ref()
            .map(|w| w.eval_at(time_sec, scene.canvas.duration_secs));
        let dt_frame = (1.0 / scene.canvas.fps.max(1) as f32).max(1e-4);
        let t_prev = (time_sec - dt_frame).max(0.0);
        let world_cam_prev = scene
            .world
            .as_ref()
            .filter(|_| world_cam.is_some_and(|c| c.motion_blur > 0.01))
            .map(|w| w.eval_at(t_prev, scene.canvas.duration_secs));

        let has_parenting = slice.iter().any(|l| l.parent.is_some());
        let parent_lookup: std::collections::HashMap<&str, &Layer> = if has_parenting {
            scene
                .layers
                .iter()
                .filter_map(|l| l.name.as_deref().map(|n| (n, l)))
                .collect()
        } else {
            std::collections::HashMap::new()
        };

        for idx in active_indices {
            let layer = &slice[idx];
            let inherited_transform = if has_parenting && layer.parent.is_some() {
                resolve_parent_chain_transform(layer, &parent_lookup, time_sec)
            } else {
                Transform::identity()
            };
            let t0 = if collect_profile {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let needs_living_raster =
                layer.uv_warp.is_some() || layer.relight.is_some() || layer.motion_blur > 0.01;
            if (world_cam.is_some() && layer.space == crate::schema::LayerSpace::World)
                || needs_living_raster
            {
                thread_local! {
                    static WORLD_LAYER_SCRATCH: std::cell::RefCell<Option<Pixmap>> =
                        const { std::cell::RefCell::new(None) };
                }
                WORLD_LAYER_SCRATCH.with(|cell| -> Result<()> {
                    let mut slot = cell.borrow_mut();
                    let needs_alloc = slot
                        .as_ref()
                        .is_none_or(|p| p.width() != width || p.height() != height);
                    if needs_alloc {
                        *slot = Some(Pixmap::new(width, height).ok_or_else(|| {
                            anyhow!("Failed to allocate world layer pixmap {}x{}", width, height)
                        })?);
                    }
                    let layer_pm = slot.as_mut().unwrap();
                    layer_pm.data_mut().fill(0);
                    render_layer_with_transform(
                        layer,
                        scene.canvas.duration_secs,
                        time_sec,
                        assets,
                        font_system,
                        swash_cache,
                        layer_pm,
                        None,
                        1.0,
                        inherited_transform,
                    )?;
                    if let Some(ref warp) = layer.uv_warp {
                        let mask = warp.mask_src.as_deref().and_then(|s| assets.images.get(s));
                        living_raster::apply_rigidity_uv_warp(layer_pm, warp, mask, time_sec);
                    }
                    if let Some(ref relight) = layer.relight {
                        let normal = relight
                            .normal_src
                            .as_deref()
                            .and_then(|s| assets.images.get(s));
                        let emission = relight
                            .emission_src
                            .as_deref()
                            .and_then(|s| assets.images.get(s));
                        living_raster::apply_2d_normal_relight(
                            layer_pm, relight, normal, emission, time_sec,
                        );
                    }
                    let mut mb_rx = 0.0f32;
                    let mut mb_ry = 0.0f32;
                    if layer.motion_blur > 0.01 {
                        let x_now =
                            eval_property(&layer.animations, AnimProperty::X, time_sec, 0.0);
                        let y_now =
                            eval_property(&layer.animations, AnimProperty::Y, time_sec, 0.0);
                        let x_prev = eval_property(&layer.animations, AnimProperty::X, t_prev, 0.0);
                        let y_prev = eval_property(&layer.animations, AnimProperty::Y, t_prev, 0.0);
                        mb_rx +=
                            ((x_now - x_prev).abs() * layer.motion_blur * 0.5).clamp(0.0, 96.0);
                        mb_ry +=
                            ((y_now - y_prev).abs() * layer.motion_blur * 0.5).clamp(0.0, 96.0);
                    }
                    if let (Some(cam), Some(prev_cam)) = (world_cam, world_cam_prev)
                        && layer.space == crate::schema::LayerSpace::World
                        && cam.motion_blur > 0.01
                    {
                        mb_rx +=
                            ((cam.x - prev_cam.x).abs() * cam.motion_blur * 0.5).clamp(0.0, 96.0);
                        mb_ry +=
                            ((cam.y - prev_cam.y).abs() * cam.motion_blur * 0.5).clamp(0.0, 96.0);
                    }
                    if mb_rx >= 1.0 || mb_ry >= 1.0 {
                        fx::fast_blur_1d_rgba(
                            layer_pm.data_mut(),
                            width,
                            height,
                            mb_rx.min(96.0),
                            mb_ry.min(96.0),
                        );
                    }
                    if let Some(cam) = world_cam
                        && layer.space == crate::schema::LayerSpace::World
                    {
                        camera25d::composite_world_layer(&mut pixmap, layer, layer_pm, cam)?;
                    } else {
                        let paint = PixmapPaint {
                            opacity: 1.0,
                            quality: FilterQuality::Nearest,
                            ..PixmapPaint::default()
                        };
                        pixmap.draw_pixmap(
                            0,
                            0,
                            layer_pm.as_ref(),
                            &paint,
                            Transform::identity(),
                            None,
                        );
                    }
                    Ok(())
                })?;
            } else {
                render_layer_with_transform(
                    layer,
                    scene.canvas.duration_secs,
                    time_sec,
                    assets,
                    font_system,
                    swash_cache,
                    &mut pixmap,
                    None,
                    1.0,
                    inherited_transform,
                )?;
            }
            if let Some(start) = t0 {
                layer_ns[static_prefix_len + idx] += start.elapsed().as_nanos() as u64;
            }
        }
        Ok(())
    })?;

    Ok((pixmap.take(), layer_ns))
}

fn layer_local_transform_at(layer: &Layer, time_sec: f32) -> Transform {
    let (bx, by, base_rot, base_scale) = match &layer.kind {
        LayerKind::Rect {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Image {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Video {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Three {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Waveform {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Lottie {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Particles {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Path {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Container {
            x,
            y,
            rotation,
            scale,
            ..
        } => (*x, *y, *rotation, *scale),
        LayerKind::Svg {
            x,
            y,
            rotation,
            scale,
            ..
        } => (*x, *y, *rotation, *scale),
        LayerKind::Text { x, y, scale, .. } | LayerKind::Caption { x, y, scale, .. } => {
            (*x, *y, 0.0, *scale)
        }
        LayerKind::Circle { cx, cy, scale, .. } => (*cx, *cy, 0.0, *scale),
        LayerKind::Scene3d { x, y, scale, .. } => (*x, *y, 0.0, *scale),
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { x, y, scale, .. } => (*x, *y, 0.0, *scale),
    };
    let (tx, ty) = match &layer.kind {
        LayerKind::Circle { cx, cy, .. } => (
            eval_property(&layer.animations, AnimProperty::Cx, time_sec, *cx),
            eval_property(&layer.animations, AnimProperty::Cy, time_sec, *cy),
        ),
        _ => (
            eval_property(&layer.animations, AnimProperty::X, time_sec, bx),
            eval_property(&layer.animations, AnimProperty::Y, time_sec, by),
        ),
    };
    let rot = eval_property(
        &layer.animations,
        AnimProperty::Rotation,
        time_sec,
        base_rot,
    );
    let sc = eval_property(&layer.animations, AnimProperty::Scale, time_sec, base_scale);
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
    Transform::from_scale(sx, sy)
        .post_rotate(rot)
        .post_translate(tx, ty)
}

fn resolve_parent_chain_transform(
    layer: &Layer,
    lookup: &std::collections::HashMap<&str, &Layer>,
    time_sec: f32,
) -> Transform {
    let mut chain = Vec::new();
    let mut visited = std::collections::HashSet::new();
    if let Some(self_name) = layer.name.as_deref() {
        visited.insert(self_name);
    }
    let mut cur = layer.parent.as_deref();
    let mut depth = 0usize;
    while let Some(pname) = cur
        && depth < 8
    {
        if !visited.insert(pname) {
            break;
        }
        let Some(&p_layer) = lookup.get(pname) else {
            break;
        };
        if p_layer.space != layer.space {
            break;
        }
        chain.push(p_layer);
        cur = p_layer.parent.as_deref();
        depth += 1;
    }
    let mut tf = Transform::identity();
    for p_layer in chain.into_iter().rev() {
        tf = layer_local_transform_at(p_layer, time_sec).post_concat(tf);
    }
    tf
}

#[allow(clippy::too_many_arguments)]
fn render_layer(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
) -> Result<()> {
    render_layer_with_transform(
        layer,
        scene_duration,
        time_sec,
        assets,
        font_system,
        swash_cache,
        pixmap,
        layout_override,
        parent_opacity,
        Transform::identity(),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_layer_with_transform(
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
    render_layer_with_transform_scoped(
        layer,
        scene_duration,
        time_sec,
        assets,
        font_system,
        swash_cache,
        pixmap,
        layout_override,
        parent_opacity,
        false,
        parent_transform,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_layer_with_transform_scoped(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    skip_window_check: bool,
    parent_transform: Transform,
) -> Result<()> {
    if let Some(ref echo) = layer.echo
        && echo.count > 0
    {
        let mut echo_layer = layer.clone();
        echo_layer.echo = None;
        for i in (1..=echo.count).rev() {
            let echo_t = (time_sec - (i as f32 * echo.step_sec)).max(0.0);
            let echo_opacity = parent_opacity * echo.decay.powi(i as i32);
            if !echo.tint_colors.is_empty() {
                let tint = &echo.tint_colors[(i as usize - 1) % echo.tint_colors.len()];
                match &mut echo_layer.kind {
                    LayerKind::Text { color, .. }
                    | LayerKind::Rect { color, .. }
                    | LayerKind::Circle { color, .. }
                    | LayerKind::Waveform { color, .. } => {
                        *color = tint.clone();
                    }
                    _ => {}
                }
            }
            render_layer_scoped(
                &echo_layer,
                scene_duration,
                echo_t,
                assets,
                font_system,
                swash_cache,
                pixmap,
                layout_override,
                echo_opacity,
                false,
                parent_transform,
            )?;
        }
    }

    if layer.track_matte != TrackMatteMode::None
        && let Some(ref matte) = layer.matte_layer
    {
        let w = pixmap.width();
        let h = pixmap.height();
        let mut layer_pm = cache::ScratchPixmap::new(w, h)
            .ok_or_else(|| anyhow::anyhow!("Failed to allocate matte layer pixmap"))?;
        let mut matte_pm = cache::ScratchPixmap::new(w, h)
            .ok_or_else(|| anyhow::anyhow!("Failed to allocate matte mask pixmap"))?;

        render_layer_scoped(
            layer,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            &mut layer_pm,
            layout_override,
            parent_opacity,
            skip_window_check,
            Transform::identity(),
        )?;
        render_layer_scoped(
            matte,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            &mut matte_pm,
            layout_override,
            1.0,
            skip_window_check,
            Transform::identity(),
        )?;

        let layer_data = layer_pm.data_mut();
        let matte_data = matte_pm.data();
        for (lp, mp) in layer_data
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(matte_data.chunks_exact(4))
        {
            let factor = match layer.track_matte {
                TrackMatteMode::Alpha => mp[3] as f32 / 255.0,
                TrackMatteMode::AlphaInverted => 1.0 - (mp[3] as f32 / 255.0),
                TrackMatteMode::Luma => {
                    (0.299 * mp[0] as f32 + 0.587 * mp[1] as f32 + 0.114 * mp[2] as f32) / 255.0
                }
                TrackMatteMode::LumaInverted => {
                    let a = mp[3] as f32 / 255.0;
                    let luma = (0.299 * mp[0] as f32 + 0.587 * mp[1] as f32 + 0.114 * mp[2] as f32)
                        / 255.0;
                    (a - luma).max(0.0)
                }
                TrackMatteMode::None => 1.0,
            };
            lp[0] = (lp[0] as f32 * factor).round().clamp(0.0, 255.0) as u8;
            lp[1] = (lp[1] as f32 * factor).round().clamp(0.0, 255.0) as u8;
            lp[2] = (lp[2] as f32 * factor).round().clamp(0.0, 255.0) as u8;
            lp[3] = (lp[3] as f32 * factor).round().clamp(0.0, 255.0) as u8;
        }

        pixmap.draw_pixmap(
            0,
            0,
            layer_pm.as_ref(),
            &PixmapPaint {
                quality: if parent_transform.is_identity() {
                    FilterQuality::Nearest
                } else {
                    FilterQuality::Bilinear
                },
                ..PixmapPaint::default()
            },
            parent_transform,
            None,
        );
        return Ok(());
    }

    render_layer_scoped(
        layer,
        scene_duration,
        time_sec,
        assets,
        font_system,
        swash_cache,
        pixmap,
        layout_override,
        parent_opacity,
        skip_window_check,
        parent_transform,
    )
}

#[allow(clippy::too_many_arguments)]
fn is_mesh3d_layer(layer: &Layer) -> bool {
    #[cfg(feature = "exp-3d")]
    {
        matches!(layer.kind, LayerKind::Mesh3d { .. })
    }
    #[cfg(not(feature = "exp-3d"))]
    {
        let _ = layer;
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn render_layer_inner(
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
        LayerKind::Rect { .. } => shapes::render_rect_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Circle { .. } => shapes::render_circle_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Text { .. } => text::render_text_layer(
            layer,
            scene_duration,
            time_sec,
            font_system,
            swash_cache,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Caption { .. } => container::render_caption_layer(
            layer,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Path { .. } => shapes::render_path_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Image { .. } => media::render_image_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Waveform { .. } => shapes::render_waveform_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Lottie { .. } => media::render_lottie_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Video { .. } | LayerKind::Three { .. } => media::render_video_layer(
            layer,
            scene_duration,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Svg { .. } => media::render_svg_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Particles { .. } => shapes::render_particles_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Container { .. } => container::render_container_layer(
            layer,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Scene3d { .. } => media::render_scene3d_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { .. } => media::render_mesh3d_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
    }
}

#[cfg(test)]
mod perf_unit_tests {
    use super::*;

    #[test]
    fn test_rgba_to_yuv420p_fast_matches_scalar_bit_exact() {
        // Test multiple widths including non-multiples of 8 (scalar tail).
        for (w, h) in [(8u32, 4u32), (14, 6), (64, 32), (108, 22)] {
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            let mut state: u64 = 0x9e3779b97f4a7c15;
            for b in &mut rgba {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                *b = (state >> 56) as u8;
            }
            // Inject extreme corner RGB values (0, 255).
            rgba[0..4].copy_from_slice(&[0, 0, 0, 255]);
            rgba[4..8].copy_from_slice(&[255, 255, 255, 255]);
            rgba[8..12].copy_from_slice(&[255, 0, 0, 255]);
            rgba[12..16].copy_from_slice(&[0, 255, 0, 255]);
            rgba[16..20].copy_from_slice(&[0, 0, 255, 255]);

            let mut expected = Vec::new();
            rgba_to_yuv420p_into(&rgba, w, h, &mut expected);
            let mut actual = Vec::new();
            rgba_to_yuv420p_fast(&rgba, w, h, &mut actual);
            assert_eq!(actual, expected, "mismatch at {w}x{h}");
        }
    }

    #[test]
    fn test_unpremultiply_rgba_in_place_accuracy() {
        let mut buf = vec![
            0, 0, 0, 0, // transparent
            12, 34, 56, 255, // opaque
            128, 64, 32, 128, // 50% alpha -> ~255, 128, 64
            25, 50, 75, 100, // ~39% alpha -> ~64, 128, 191
        ];
        unpremultiply_rgba_in_place(&mut buf);
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
        assert_eq!(&buf[4..8], &[12, 34, 56, 255]);
        assert!((buf[8] as i32 - 255).abs() <= 1);
        assert!((buf[9] as i32 - 128).abs() <= 1);
        assert!((buf[10] as i32 - 64).abs() <= 1);
        assert_eq!(buf[11], 128);
        assert!((buf[12] as i32 - 64).abs() <= 1);
        assert!((buf[13] as i32 - 128).abs() <= 1);
        assert!((buf[14] as i32 - 191).abs() <= 1);
        assert_eq!(buf[15], 100);
    }

    #[test]
    fn test_direct_overlay_plan_packs_disjoint_regions_and_rejects_non_normal_blend() {
        let tmp_vid = std::env::temp_dir().join(format!(
            "rustren_test_direct_overlay_{}.mp4",
            std::process::id()
        ));
        std::fs::write(&tmp_vid, b"dummy").unwrap();

        let scene_json = serde_json::json!({
            "schema_version": "1.2",
            "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration_secs": 10.0, "background": "#000000" },
            "layers": [
                { "type": "video", "start_sec": 0.0, "end_sec": 10.0, "x": 0, "y": 0, "width": 1080, "height": 1920, "src": "bg.mp4", "muted": true },
                { "type": "rect", "start_sec": 0.0, "end_sec": 10.0, "x": 50, "y": 60, "width": 300, "height": 60, "color": "#111111" },
                { "type": "rect", "start_sec": 0.0, "end_sec": 10.0, "x": 48, "y": 1872, "width": 984, "height": 10, "color": "#ffd166",
                  "animations": [{ "property": "width", "from": 0, "to": 984, "start_sec": 0.0, "end_sec": 10.0 }] }
            ]
        });
        let mut scene: Scene = serde_json::from_value(scene_json).unwrap();
        let mut assets = AssetStore {
            fonts: Vec::new(),
            images: std::collections::HashMap::new(),
            svgs: std::collections::HashMap::new(),
            lotties: std::collections::HashMap::new(),
            videos: std::collections::HashMap::new(),
            audio_paths: Vec::new(),
            audio_envelopes: std::collections::HashMap::new(),
            captions: std::collections::HashMap::new(),
            #[cfg(feature = "exp-3d")]
            mesh3d: std::collections::HashMap::new(),
            scene3d_paths: std::collections::HashMap::new(),
        };
        assets.videos.insert(
            "bg.mp4".to_string(),
            crate::assets::VideoAsset::from_frames(
                540,
                960,
                20.0,
                false,
                vec![vec![0u8; 4]],
                tmp_vid.clone(),
            ),
        );

        let plan = detect_direct_overlay_plan(&scene, &assets, 300).expect("should qualify");
        assert!(!plan.all_overlays_static);
        assert_eq!(plan.regions.len(), 2, "expected 2 disjoint packed regions");
        assert!(
            (plan.encoder_spec.strip_width as u64) * (plan.encoder_spec.strip_height as u64)
                < (1080u64 * 1920u64) / 10,
            "strip should be <10% of full canvas area"
        );

        // Non-normal blend mode on overlay MUST reject direct-overlay fast-path!
        scene.layers[1].blend_mode = BlendModeSpec::Multiply;
        assert!(detect_direct_overlay_plan(&scene, &assets, 300).is_none());

        // Video with alpha channel MUST reject direct-overlay fast-path!
        scene.layers[1].blend_mode = BlendModeSpec::Normal;
        assets.videos.get_mut("bg.mp4").unwrap().has_alpha = true;
        assert!(detect_direct_overlay_plan(&scene, &assets, 300).is_none());

        let _ = std::fs::remove_file(tmp_vid);
    }

    #[test]
    #[should_panic(expected = "RGBA buffer too short")]
    fn test_rgba_to_yuv420p_fast_rejects_short_buffer_safely() {
        let short = vec![0u8; 16];
        let mut out = Vec::new();
        rgba_to_yuv420p_fast(&short, 16, 4, &mut out);
    }

    #[test]
    fn test_circle_additive_xy_bounds_and_single_shift() {
        let tmp_vid = std::env::temp_dir().join(format!(
            "rustren_test_circle_xy_{}.mp4",
            std::process::id()
        ));
        std::fs::write(&tmp_vid, b"dummy").unwrap();

        let scene_json = serde_json::json!({
            "schema_version": "1.2",
            "canvas": { "width": 1080, "height": 1920, "fps": 30, "duration_secs": 4.0, "background": "#000000" },
            "layers": [
                { "type": "video", "start_sec": 0.0, "end_sec": 4.0, "x": 0, "y": 0, "width": 1080, "height": 1920, "src": "bg.mp4", "muted": true },
                {
                    "type": "circle",
                    "start_sec": 0.0,
                    "end_sec": 4.0,
                    "cx": 200,
                    "cy": 300,
                    "r": 40,
                    "color": "#ffd166",
                    "animations": [
                        { "property": "x", "from": 0, "to": 150, "start_sec": 0.0, "end_sec": 4.0 },
                        { "property": "y", "from": -20, "to": 60, "start_sec": 0.0, "end_sec": 4.0 }
                    ]
                }
            ]
        });
        let scene: Scene = serde_json::from_value(scene_json).unwrap();
        let mut assets = AssetStore {
            fonts: Vec::new(),
            images: std::collections::HashMap::new(),
            svgs: std::collections::HashMap::new(),
            lotties: std::collections::HashMap::new(),
            videos: std::collections::HashMap::new(),
            audio_paths: Vec::new(),
            audio_envelopes: std::collections::HashMap::new(),
            captions: std::collections::HashMap::new(),
            #[cfg(feature = "exp-3d")]
            mesh3d: std::collections::HashMap::new(),
            scene3d_paths: std::collections::HashMap::new(),
        };
        assets.videos.insert(
            "bg.mp4".to_string(),
            crate::assets::VideoAsset::from_frames(
                540,
                960,
                20.0,
                false,
                vec![vec![0u8; 4]],
                tmp_vid.clone(),
            ),
        );

        let plan = detect_direct_overlay_plan(&scene, &assets, 120).expect("should qualify");
        assert_eq!(plan.regions.len(), 1);
        let r = &plan.regions[0];
        // Max x reaches cx + 150 + r = 390, min y reaches cy - 20 - r = 240, max y reaches cy + 60 + r = 400.
        assert!(r.spec.dst_x <= 160, "dst_x={}", r.spec.dst_x);
        assert!(r.spec.dst_x + r.spec.width >= 390, "right edge={}", r.spec.dst_x + r.spec.width);
        assert!(r.spec.dst_y <= 240, "dst_y={}", r.spec.dst_y);
        assert!(r.spec.dst_y + r.spec.height >= 400, "bottom edge={}", r.spec.dst_y + r.spec.height);

        // Verify Circle's cx/cy shifted once, while additive X/Y animation values stayed untouched!
        let shifted = &r.layers[0];
        match shifted.kind {
            LayerKind::Circle { cx, cy, .. } => {
                assert!((cx - (200.0 - r.spec.dst_x as f32)).abs() < 1e-4);
                assert!((cy - (300.0 - r.spec.dst_y as f32)).abs() < 1e-4);
            }
            _ => panic!("expected circle"),
        }
        assert_eq!(shifted.animations[0].from, AnimValue::Number(0.0));
        assert_eq!(shifted.animations[0].to, AnimValue::Number(150.0));
        assert_eq!(shifted.animations[1].from, AnimValue::Number(-20.0));
        assert_eq!(shifted.animations[1].to, AnimValue::Number(60.0));

        let _ = std::fs::remove_file(tmp_vid);
    }

    #[test]
    fn test_expr_overlay_not_cached_and_staggered_or_series_container_not_static() {
        let expr_layer: Layer = serde_json::from_value(serde_json::json!({
            "type": "rect",
            "start_sec": 0.0,
            "end_sec": 5.0,
            "x": 10,
            "y": 10,
            "width": 100,
            "height": 20,
            "color": "#ffffff",
            "animations": [{ "property": "opacity", "expr": "0.5 + 0.5 * sin(t)", "start_sec": 0.0, "end_sec": 5.0 }]
        }))
        .unwrap();
        assert!(
            compute_region_signature(&[expr_layer], 1.0, 5.0).is_none(),
            "expr animations must bypass region signature cache"
        );

        let staggered: Layer = serde_json::from_value(serde_json::json!({
            "type": "container",
            "start_sec": 0.0,
            "end_sec": 5.0,
            "timeline": "local",
            "stagger_secs": 0.5,
            "children": [
                { "type": "rect", "start_sec": 0.0, "end_sec": 5.0, "x": 0, "y": 0, "width": 50, "height": 50, "color": "#fff" }
            ]
        }))
        .unwrap();
        assert!(!is_overlay_layer_fully_static(&staggered, 5.0));

        let series: Layer = serde_json::from_value(serde_json::json!({
            "type": "container",
            "start_sec": 0.0,
            "end_sec": 5.0,
            "timeline": "series",
            "children": [
                { "type": "rect", "start_sec": 0.0, "end_sec": 5.0, "x": 0, "y": 0, "width": 50, "height": 50, "color": "#fff" }
            ]
        }))
        .unwrap();
        assert!(!is_overlay_layer_fully_static(&series, 5.0));
    }

    #[test]
    fn test_video_with_animated_skew_or_3d_tilt_never_skips_bg_clear() {
        let video_layer: Layer = serde_json::from_value(serde_json::json!({
            "type": "video",
            "start_sec": 0.0,
            "end_sec": 5.0,
            "x": 0,
            "y": 0,
            "width": 1080,
            "height": 1920,
            "src": "bg.mp4",
            "animations": [
                { "property": "skew_x", "from": 0.0, "to": 25.0, "start_sec": 0.0, "end_sec": 5.0 }
            ]
        }))
        .unwrap();
        let mut assets = AssetStore {
            fonts: Vec::new(),
            images: std::collections::HashMap::new(),
            svgs: std::collections::HashMap::new(),
            lotties: std::collections::HashMap::new(),
            videos: std::collections::HashMap::new(),
            audio_paths: Vec::new(),
            audio_envelopes: std::collections::HashMap::new(),
            captions: std::collections::HashMap::new(),
            #[cfg(feature = "exp-3d")]
            mesh3d: std::collections::HashMap::new(),
            scene3d_paths: std::collections::HashMap::new(),
        };
        assets.videos.insert(
            "bg.mp4".to_string(),
            crate::assets::VideoAsset::from_frames(
                1080,
                1920,
                30.0,
                false,
                vec![vec![0u8; 4]],
                std::path::PathBuf::from("bg.mp4"),
            ),
        );
        assert!(!media::layer_overwrites_full_canvas_opaquely(
            &video_layer,
            &assets,
            5.0,
            2.5,
            1080,
            1920
        ));
    }
}
