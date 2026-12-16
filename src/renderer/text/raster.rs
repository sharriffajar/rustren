use anyhow::{Result, anyhow};
use cosmic_text::{Buffer, Color as CosmicColor, FontSystem, SwashCache};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, RwLock};
use tiny_skia::{BlendMode as SkiaBlendMode, Paint, Pixmap, PixmapPaint, Rect, Transform};

use crate::schema::{
    FontWeightSpec, GradientTypeSpec, LinearGradientSpec, TextAlignSpec, TextDirectionSpec,
    TextOutlineSpec, TextSpan,
};

use super::super::parse_hex_color;
use super::super::svg_draw::build_gradient_shader;
use super::shaping::build_text_buffer;

const MAX_TEXT_RASTER_CACHE_ENTRIES: usize = 1024;

pub(super) type TextRasterEntry = Option<(Arc<Pixmap>, f32, f32, bool)>;

static TEXT_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static TEXT_CACHE_MISSES: AtomicU64 = AtomicU64::new(0);

static GLOBAL_TEXT_RASTER_CACHE: LazyLock<
    RwLock<HashMap<(u64, usize, u32, u32), TextRasterEntry>>,
> = LazyLock::new(|| RwLock::new(HashMap::new()));

pub(in super::super) fn clear_text_raster_cache() {
    GLOBAL_TEXT_RASTER_CACHE
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

pub(in super::super) fn reset_text_cache_stats() {
    TEXT_CACHE_HITS.store(0, Ordering::Relaxed);
    TEXT_CACHE_MISSES.store(0, Ordering::Relaxed);
    clear_text_raster_cache();
}

pub(in super::super) fn get_text_cache_stats() -> (u64, u64) {
    (
        TEXT_CACHE_HITS.load(Ordering::Relaxed),
        TEXT_CACHE_MISSES.load(Ordering::Relaxed),
    )
}

/// Exact rounded `v / 255` for all `v in 0..=65025` (avoids hardware division in glyph loops).
#[inline(always)]
fn div255_round(v: u32) -> u32 {
    let t = v + 128;
    (t + (t >> 8)) >> 8
}

#[inline]
fn blend_glyph_rect_premul(
    dst: &mut [u8],
    pm_w: usize,
    pm_h: usize,
    gx: i32,
    gy: i32,
    w: u32,
    h: u32,
    col: CosmicColor,
) {
    let sa = col.a() as u32;
    if sa == 0 || w == 0 || h == 0 {
        return;
    }
    let x_start = gx.max(0) as usize;
    let y_start = gy.max(0) as usize;
    let x_end = (gx + w as i32).min(pm_w as i32).max(0) as usize;
    let y_end = (gy + h as i32).min(pm_h as i32).max(0) as usize;
    if x_start >= x_end || y_start >= y_end {
        return;
    }

    if sa == 255 {
        let px_bytes = [col.r(), col.g(), col.b(), 255u8];
        for py in y_start..y_end {
            let row_off = py * pm_w;
            for px in x_start..x_end {
                let idx = (row_off + px) * 4;
                dst[idx..idx + 4].copy_from_slice(&px_bytes);
            }
        }
        return;
    }

    let pr = div255_round(col.r() as u32 * sa);
    let pg = div255_round(col.g() as u32 * sa);
    let pb = div255_round(col.b() as u32 * sa);
    let inv_a = 255 - sa;
    let px_bytes = [pr as u8, pg as u8, pb as u8, sa as u8];
    for py in y_start..y_end {
        let row_off = py * pm_w;
        for px in x_start..x_end {
            let idx = (row_off + px) * 4;
            let da = dst[idx + 3] as u32;
            if da == 0 {
                dst[idx..idx + 4].copy_from_slice(&px_bytes);
            } else {
                dst[idx] = (pr + div255_round(dst[idx] as u32 * inv_a)).min(255) as u8;
                dst[idx + 1] = (pg + div255_round(dst[idx + 1] as u32 * inv_a)).min(255) as u8;
                dst[idx + 2] = (pb + div255_round(dst[idx + 2] as u32 * inv_a)).min(255) as u8;
                dst[idx + 3] = (sa + div255_round(da * inv_a)).min(255) as u8;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_text_buffer<F>(
    buffer: &Buffer,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    text_color: CosmicColor,
    letter_spacing: f32,
    text_align: TextAlignSpec,
    is_rtl_text: bool,
    mut plot_local: F,
) where
    F: FnMut(i32, i32, u32, u32, CosmicColor),
{
    if letter_spacing.abs() < 1e-4 {
        buffer.draw(font_system, swash_cache, text_color, |px, py, w, h, col| {
            plot_local(px, py, w, h, col);
        });
    } else {
        for run in buffer.layout_runs() {
            let glyph_count = run.glyphs.len();
            let extra_w = (glyph_count.saturating_sub(1) as f32) * letter_spacing;
            let align_shift = match text_align {
                TextAlignSpec::Left => 0.0,
                TextAlignSpec::Center => -extra_w * 0.5,
                TextAlignSpec::Right => -extra_w,
                TextAlignSpec::Start => {
                    if is_rtl_text {
                        -extra_w
                    } else {
                        0.0
                    }
                }
                TextAlignSpec::End => {
                    if is_rtl_text {
                        0.0
                    } else {
                        -extra_w
                    }
                }
            };
            for (idx, glyph) in run.glyphs.iter().enumerate() {
                let physical_glyph = glyph.physical((0., 0.), 1.0);
                let glyph_color = glyph.color_opt.unwrap_or(text_color);
                let shift_x = (align_shift + (idx as f32) * letter_spacing).round() as i32;
                swash_cache.with_pixels(
                    font_system,
                    physical_glyph.cache_key,
                    glyph_color,
                    |px, py, col| {
                        plot_local(
                            physical_glyph.x + shift_x + px,
                            run.line_y as i32 + physical_glyph.y + py,
                            1,
                            1,
                            col,
                        );
                    },
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_text_raster_key(
    font_face_count: usize,
    content: &str,
    spans: &[TextSpan],
    font_size: f32,
    line_height: Option<f32>,
    letter_spacing: f32,
    font_family: Option<&str>,
    font_weight: FontWeightSpec,
    text_align: TextAlignSpec,
    direction: TextDirectionSpec,
    is_rtl: bool,
    eff_color: &str,
    gradient: Option<&LinearGradientSpec>,
    outline: Option<&TextOutlineSpec>,
    buf_w: f32,
    scale: f32,
    op_key: u8,
    use_fx_buffer: bool,
    bw: f32,
    mh: f32,
) -> (u64, usize, u32, u32) {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    feed(&(font_face_count as u64).to_le_bytes());
    feed(content.as_bytes());
    feed(&[0xff]);
    for sp in spans {
        feed(sp.text.as_bytes());
        feed(&[0xfe]);
        if let Some(ref c) = sp.color {
            feed(c.as_bytes());
        }
        feed(&[0xfd]);
        if let Some(fw) = sp.font_weight {
            feed(&fw.to_u16().to_le_bytes());
        }
        if let Some(ref ff) = sp.font_family {
            feed(ff.as_bytes());
        }
        feed(&[0xfc]);
        feed(&sp.font_size.map(f32::to_bits).unwrap_or(0).to_le_bytes());
    }
    feed(&font_size.to_bits().to_le_bytes());
    feed(&line_height.map(f32::to_bits).unwrap_or(0).to_le_bytes());
    feed(&letter_spacing.to_bits().to_le_bytes());
    if let Some(ff) = font_family {
        feed(ff.as_bytes());
    }
    feed(&font_weight.to_u16().to_le_bytes());
    feed(&[match text_align {
        TextAlignSpec::Left => 1,
        TextAlignSpec::Center => 2,
        TextAlignSpec::Right => 3,
        TextAlignSpec::Start => 4,
        TextAlignSpec::End => 5,
    }]);
    feed(&[match direction {
        TextDirectionSpec::Auto => 1,
        TextDirectionSpec::Ltr => 2,
        TextDirectionSpec::Rtl => 3,
    }]);
    feed(&[u8::from(is_rtl), op_key, u8::from(use_fx_buffer)]);
    feed(eff_color.as_bytes());
    feed(&[0xfb]);
    if let Some(g) = gradient {
        feed(&[match g.kind {
            GradientTypeSpec::Linear => 1,
            GradientTypeSpec::Radial => 2,
        }]);
        if let Some(ref f) = g.from {
            feed(f.as_bytes());
        }
        feed(&[0xfa]);
        if let Some(ref t) = g.to {
            feed(t.as_bytes());
        }
        feed(&g.angle.to_bits().to_le_bytes());
        for opt in [g.cx, g.cy, g.fx, g.fy, g.r] {
            feed(&opt.map(f32::to_bits).unwrap_or(u32::MAX).to_le_bytes());
        }
        for st in &g.stops {
            feed(&st.offset.to_bits().to_le_bytes());
            feed(st.color.as_bytes());
        }
    }
    feed(&[0xf9]);
    if let Some(o) = outline {
        feed(o.color.as_bytes());
        feed(&o.width.to_bits().to_le_bytes());
    }
    feed(&buf_w.to_bits().to_le_bytes());
    feed(&scale.to_bits().to_le_bytes());
    (h, content.len(), bw.to_bits(), mh.to_bits())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn get_or_rasterize_text(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    content: &str,
    spans: &[TextSpan],
    font_size: f32,
    line_height: Option<f32>,
    letter_spacing: f32,
    font_family: Option<&str>,
    font_weight: FontWeightSpec,
    text_align: TextAlignSpec,
    direction: TextDirectionSpec,
    is_rtl_text: bool,
    eff_color: &str,
    gradient: Option<&LinearGradientSpec>,
    outline: Option<&TextOutlineSpec>,
    buf_w: f32,
    scale: f32,
    op_key: u8,
    raster_op: f32,
    use_fx_buffer: bool,
    bw: f32,
    mh: f32,
) -> Result<TextRasterEntry> {
    let cache_key = compute_text_raster_key(
        font_system.db().faces().count(),
        content,
        spans,
        font_size,
        line_height,
        letter_spacing,
        font_family,
        font_weight,
        text_align,
        direction,
        is_rtl_text,
        eff_color,
        gradient,
        outline,
        buf_w,
        scale,
        op_key,
        use_fx_buffer,
        bw,
        mh,
    );

    let cached = if super::super::cache::cache_disabled("text") {
        None
    } else {
        GLOBAL_TEXT_RASTER_CACHE
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cache_key)
            .cloned()
    };
    if let Some(hit) = cached {
        TEXT_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
        return Ok(hit);
    }

    TEXT_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    let c = parse_hex_color(eff_color, raster_op)?;
    let text_color = CosmicColor::rgba(
        (c.red() * 255.0) as u8,
        (c.green() * 255.0) as u8,
        (c.blue() * 255.0) as u8,
        (c.alpha() * 255.0) as u8,
    );
    let buffer = build_text_buffer(
        font_system,
        content,
        spans,
        font_size,
        line_height,
        font_family,
        font_weight,
        text_align,
        direction,
        text_color,
        raster_op,
        Some(buf_w),
        None,
        scale,
    )?;
    let ls = letter_spacing * scale;

    let built: TextRasterEntry = if !use_fx_buffer {
        let mut spans_drawn: Vec<(i32, i32, u32, u32, CosmicColor)> = Vec::with_capacity(256);
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;

        rasterize_text_buffer(
            &buffer,
            font_system,
            swash_cache,
            text_color,
            ls,
            text_align,
            is_rtl_text,
            |lx, ly, w, h, col| {
                if w == 0 || h == 0 || col.a() == 0 {
                    return;
                }
                min_x = min_x.min(lx);
                min_y = min_y.min(ly);
                max_x = max_x.max(lx + w as i32);
                max_y = max_y.max(ly + h as i32);
                spans_drawn.push((lx, ly, w, h, col));
            },
        );

        if spans_drawn.is_empty() || max_x <= min_x || max_y <= min_y {
            None
        } else {
            let tw = (max_x - min_x) as u32;
            let th = (max_y - min_y) as u32;
            let mut pm = Pixmap::new(tw, th)
                .ok_or_else(|| anyhow!("Failed to allocate text cache pixmap {}x{}", tw, th))?;
            let pm_w = tw as usize;
            let pm_h = th as usize;
            let dst = pm.data_mut();
            for (lx, ly, w, h, col) in spans_drawn {
                blend_glyph_rect_premul(dst, pm_w, pm_h, lx - min_x, ly - min_y, w, h, col);
            }
            Some((Arc::new(pm), min_x as f32, min_y as f32, true))
        }
    } else {
        let pad = outline
            .map(|o| o.width.ceil().max(0.0) as i32)
            .unwrap_or(0);
        let tb_w = (bw.ceil() as i32 + pad * 2 + 4).max(1) as u32;
        let tb_h = (mh.ceil() as i32 + pad * 2 + 4).max(1) as u32;
        let mut fill_pm = Pixmap::new(tb_w, tb_h)
            .ok_or_else(|| anyhow!("Failed to allocate text fx pixmap {}x{}", tb_w, tb_h))?;
        let pm_w = tb_w as usize;
        let pm_h = tb_h as usize;

        {
            let dst = fill_pm.data_mut();
            rasterize_text_buffer(
                &buffer,
                font_system,
                swash_cache,
                text_color,
                ls,
                text_align,
                is_rtl_text,
                |lx, ly, w, h, col| {
                    blend_glyph_rect_premul(dst, pm_w, pm_h, lx + pad, ly + pad, w, h, col);
                },
            );
        }

        if let Some(grad) = gradient
            && let Some(shader) =
                build_gradient_shader(grad, pad as f32, pad as f32, bw, mh, raster_op)?
        {
            let mut gp = Paint {
                shader,
                blend_mode: SkiaBlendMode::SourceIn,
                ..Paint::default()
            };
            gp.anti_alias = true;
            if let Some(r) = Rect::from_xywh(0.0, 0.0, tb_w as f32, tb_h as f32) {
                fill_pm.fill_rect(r, &gp, Transform::identity(), None);
            }
        }

        let final_pm = if let Some(out_spec) = outline.filter(|o| o.width > 0.0) {
            let oc = parse_hex_color(&out_spec.color, raster_op)?;
            let mut out_pm = Pixmap::new(tb_w, tb_h).ok_or_else(|| {
                anyhow!("Failed to allocate text outline pixmap {}x{}", tb_w, tb_h)
            })?;
            let r_px = out_spec.width.ceil() as i32;
            let r2 = (out_spec.width * out_spec.width) + 0.5;
            let src_d = fill_pm.data();
            let dst_d = out_pm.data_mut();
            let uw = tb_w as i32;
            let uh = tb_h as i32;
            for oy in 0..uh {
                for ox in 0..uw {
                    let mut max_a = 0u8;
                    for dy in -r_px..=r_px {
                        let sy = oy + dy;
                        if sy < 0 || sy >= uh {
                            continue;
                        }
                        for dx in -r_px..=r_px {
                            if (dx * dx + dy * dy) as f32 > r2 {
                                continue;
                            }
                            let sx = ox + dx;
                            if sx < 0 || sx >= uw {
                                continue;
                            }
                            let a = src_d[((sy * uw + sx) * 4 + 3) as usize];
                            if a > max_a {
                                max_a = a;
                                if max_a == 255 {
                                    break;
                                }
                            }
                        }
                        if max_a == 255 {
                            break;
                        }
                    }
                    if max_a > 0 {
                        let a_f = (max_a as f32 / 255.0) * oc.alpha();
                        let idx = ((oy * uw + ox) * 4) as usize;
                        dst_d[idx] = (oc.red() * a_f * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst_d[idx + 1] =
                            (oc.green() * a_f * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst_d[idx + 2] = (oc.blue() * a_f * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst_d[idx + 3] = (a_f * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
            out_pm.draw_pixmap(
                0,
                0,
                fill_pm.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            out_pm
        } else {
            fill_pm
        };

        Some((Arc::new(final_pm), -(pad as f32), -(pad as f32), false))
    };

    if !super::super::cache::cache_disabled("text") {
        let mut guard = GLOBAL_TEXT_RASTER_CACHE
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_TEXT_RASTER_CACHE_ENTRIES {
            guard.clear();
        }
        guard.insert(cache_key, built.clone());
    }
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_div255_round_exact_across_all_byte_products() {
        for a in 0u32..=255 {
            for b in 0u32..=255 {
                let prod = a * b;
                assert_eq!(
                    div255_round(prod),
                    (prod + 127) / 255,
                    "div255_round mismatch for {a} * {b} = {prod}"
                );
            }
        }
    }
}
