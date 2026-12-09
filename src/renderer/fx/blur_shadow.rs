use anyhow::{Result, anyhow};
use tiny_skia::Pixmap;

use super::super::parse_hex_color;

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let win = (r * 2 + 1) as u32;
    for y in 0..h {
        let row = y * w * 4;
        let mut sum = [0u32; 4];
        for dx in -(r as isize)..=(r as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            let idx = row + sx * 4;
            for c in 0..4 {
                sum[c] += src[idx + c] as u32;
            }
        }
        for x in 0..w {
            let out = row + x * 4;
            for c in 0..4 {
                dst[out + c] = (sum[c] / win) as u8;
            }
            let rem_x = (x as isize - r as isize).clamp(0, (w - 1) as isize) as usize;
            let add_x = (x as isize + r as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let rem_idx = row + rem_x * 4;
            let add_idx = row + add_x * 4;
            for c in 0..4 {
                sum[c] = sum[c] + src[add_idx + c] as u32 - src[rem_idx + c] as u32;
            }
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let win = (r * 2 + 1) as u32;
    for x in 0..w {
        let mut sum = [0u32; 4];
        for dy in -(r as isize)..=(r as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            let idx = (sy * w + x) * 4;
            for c in 0..4 {
                sum[c] += src[idx + c] as u32;
            }
        }
        for y in 0..h {
            let out = (y * w + x) * 4;
            for c in 0..4 {
                dst[out + c] = (sum[c] / win) as u8;
            }
            let rem_y = (y as isize - r as isize).clamp(0, (h - 1) as isize) as usize;
            let add_y = (y as isize + r as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let rem_idx = (rem_y * w + x) * 4;
            let add_idx = (add_y * w + x) * 4;
            for c in 0..4 {
                sum[c] = sum[c] + src[add_idx + c] as u32 - src[rem_idx + c] as u32;
            }
        }
    }
}

/// 3-pass separable box blur approximating a Gaussian blur on premultiplied RGBA.
/// For large radii (>= 20.0), uses 2x downsampling + bilinear upsampling for ~4x speedup.
/// Fast 1D directional sliding box blur (2 passes each for horizontal `rx` and vertical `ry`).
/// Used by velocity-driven `motion_blur` so fast whips/slides smear smoothly with 0 stepping.
pub(in crate::renderer) fn fast_blur_1d_rgba(data: &mut [u8], w: u32, h: u32, rx: f32, ry: f32) {
    let w = w as usize;
    let h = h as usize;
    let rx_i = (rx.round() as usize).min(64);
    let ry_i = (ry.round() as usize).min(64);
    if w == 0 || h == 0 || (rx_i == 0 && ry_i == 0) {
        return;
    }
    let mut tmp = vec![0u8; data.len()];
    if rx_i > 0 {
        box_blur_h(data, &mut tmp, w, h, rx_i);
        box_blur_h(&tmp, data, w, h, rx_i);
    }
    if ry_i > 0 {
        box_blur_v(data, &mut tmp, w, h, ry_i);
        box_blur_v(&tmp, data, w, h, ry_i);
    }
}

pub(in crate::renderer) fn fast_blur_rgba(data: &mut [u8], w: u32, h: u32, radius: f32) {
    if radius >= 8.0 && w >= 64 && h >= 64 {
        let dw = (w / 2).max(1) as usize;
        let dh = (h / 2).max(1) as usize;
        let sw = w as usize;
        let sh = h as usize;
        let mut down = vec![0u8; dw * dh * 4];
        for dy in 0..dh {
            let sy0 = (dy * 2).min(sh - 1);
            let sy1 = (sy0 + 1).min(sh - 1);
            for dx in 0..dw {
                let sx0 = (dx * 2).min(sw - 1);
                let sx1 = (sx0 + 1).min(sw - 1);
                let i00 = (sy0 * sw + sx0) * 4;
                let i10 = (sy0 * sw + sx1) * 4;
                let i01 = (sy1 * sw + sx0) * 4;
                let i11 = (sy1 * sw + sx1) * 4;
                let out = (dy * dw + dx) * 4;
                for c in 0..4 {
                    down[out + c] = ((data[i00 + c] as u16
                        + data[i10 + c] as u16
                        + data[i01 + c] as u16
                        + data[i11 + c] as u16
                        + 2)
                        >> 2) as u8;
                }
            }
        }
        fast_blur_rgba_direct(&mut down, dw as u32, dh as u32, radius * 0.5);
        // Bilinear upsample back to w x h
        for y in 0..sh {
            let fy = ((y as f32 + 0.5) * 0.5 - 0.5).clamp(0.0, (dh - 1) as f32);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(dh - 1);
            let wy = fy - y0 as f32;
            let wy0 = 1.0 - wy;
            for x in 0..sw {
                let fx = ((x as f32 + 0.5) * 0.5 - 0.5).clamp(0.0, (dw - 1) as f32);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(dw - 1);
                let wx = fx - x0 as f32;
                let wx0 = 1.0 - wx;
                let w00 = wx0 * wy0;
                let w10 = wx * wy0;
                let w01 = wx0 * wy;
                let w11 = wx * wy;
                let i00 = (y0 * dw + x0) * 4;
                let i10 = (y0 * dw + x1) * 4;
                let i01 = (y1 * dw + x0) * 4;
                let i11 = (y1 * dw + x1) * 4;
                let out = (y * sw + x) * 4;
                for c in 0..4 {
                    data[out + c] = (down[i00 + c] as f32 * w00
                        + down[i10 + c] as f32 * w10
                        + down[i01 + c] as f32 * w01
                        + down[i11 + c] as f32 * w11)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
        return;
    }
    fast_blur_rgba_direct(data, w, h, radius);
}

fn fast_blur_rgba_direct(data: &mut [u8], w: u32, h: u32, radius: f32) {
    let r = (radius * 0.5).round() as usize;
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    let mut tmp = vec![0u8; data.len()];
    for _ in 0..3 {
        box_blur_h(data, &mut tmp, w, h, r);
        box_blur_v(&tmp, data, w, h, r);
    }
}

pub(in crate::renderer) fn find_alpha_bounds(pixmap: &Pixmap) -> Option<(u32, u32, u32, u32)> {
    let w = pixmap.width();
    let h = pixmap.height();
    let data = pixmap.data();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let wu = w as usize;

    for y in 0..h {
        let row_start = (y as usize) * wu * 4;
        let row = &data[row_start..row_start + wu * 4];
        let mut chunks = row.chunks_exact(8);
        let has_nonzero_chunk = chunks
            .by_ref()
            .any(|c| u64::from_ne_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]) != 0);
        let has_nonzero = has_nonzero_chunk || chunks.remainder().iter().any(|&b| b != 0);
        if !has_nonzero {
            continue;
        }
        // Fast check from left and right edges for non-zero alpha
        let mut left = 0usize;
        while left < wu {
            if row[left * 4 + 3] != 0 {
                break;
            }
            left += 1;
        }
        if left < wu {
            let mut right = wu;
            while right > left + 1 {
                if row[(right - 1) * 4 + 3] != 0 {
                    break;
                }
                right -= 1;
            }
            if y < min_y {
                min_y = y;
            }
            max_y = y + 1;
            if (left as u32) < min_x {
                min_x = left as u32;
            }
            if (right as u32) > max_x {
                max_x = right as u32;
            }
        }
    }

    if min_x < max_x && min_y < max_y {
        Some((min_x, min_y, max_x, max_y))
    } else {
        None
    }
}

/// Zero out only the `[x0..x1, y0..y1]` dirty rectangle of a reusable scratch `Pixmap`.
pub(in crate::renderer) fn clear_pixmap_rect(pixmap: &mut Pixmap, x0: u32, y0: u32, x1: u32, y1: u32) {
    let pw = pixmap.width();
    let ph = pixmap.height();
    let cx0 = x0.min(pw) as usize;
    let cy0 = y0.min(ph) as usize;
    let cx1 = x1.min(pw) as usize;
    let cy1 = y1.min(ph) as usize;
    if cx1 <= cx0 || cy1 <= cy0 {
        return;
    }
    let stride = (pw as usize) * 4;
    let row_bytes = (cx1 - cx0) * 4;
    let data = pixmap.data_mut();
    for y in cy0..cy1 {
        let off = y * stride + cx0 * 4;
        data[off..off + row_bytes].fill(0);
    }
}

pub(in crate::renderer) fn crop_pixmap_padded(
    src: &Pixmap,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    pad: u32,
) -> Result<(Pixmap, i32, i32)> {
    let content_w = x1 - x0;
    let content_h = y1 - y0;
    let crop_w = (content_w + pad * 2).max(1);
    let crop_h = (content_h + pad * 2).max(1);
    let mut out = Pixmap::new(crop_w, crop_h)
        .ok_or_else(|| anyhow!("Failed to allocate cropped pixmap {}x{}", crop_w, crop_h))?;
    let sw = src.width() as usize;
    let dw = crop_w as usize;
    let src_data = src.data();
    let dst_data = out.data_mut();
    let row_bytes = (content_w as usize) * 4;
    for row in 0..(content_h as usize) {
        let s_off = ((y0 as usize + row) * sw + (x0 as usize)) * 4;
        let d_off = ((pad as usize + row) * dw + (pad as usize)) * 4;
        dst_data[d_off..d_off + row_bytes].copy_from_slice(&src_data[s_off..s_off + row_bytes]);
    }
    Ok((out, x0 as i32 - pad as i32, y0 as i32 - pad as i32))
}

/// FNV-1a hash over the alpha channel of the `[x0..x1, y0..y1]` region.
///
/// Used as part of the shadow-cache key: anti-aliased edges make two frames with the
/// *same* integer alpha bounds have *different* coverage. Keying on bounds alone let a
/// frame reuse a silhouette built from another frame's edge coverage, which produced
/// ±1..4 RGB drift that depended on thread scheduling. Hashing the mask makes the key
/// imply an identical silhouette.
pub(in crate::renderer) fn hash_silhouette_alpha(src: &Pixmap, x0: u32, y0: u32, x1: u32, y1: u32) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let sw = src.width() as usize;
    let data = src.data();
    let cx1 = (x1 as usize).min(sw);
    let cx0 = (x0 as usize).min(cx1);
    let rows = (y1 as usize).min(src.height() as usize);
    for y in (y0 as usize)..rows {
        let base = (y * sw + cx0) * 4;
        let end = (y * sw + cx1) * 4;
        for i in (base..end).step_by(4) {
            h ^= data[i + 3] as u64;
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
    }
    h
}

pub(in crate::renderer) fn build_shadow_pixmap_cropped(
    src: &Pixmap,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    color_hex: &str,
    blur_radius: f32,
) -> Result<(Pixmap, i32, i32)> {
    let sc = parse_hex_color(color_hex, 1.0)?;
    let pad = if blur_radius > 0.0 {
        (blur_radius * 1.6).ceil() as u32 + 2
    } else {
        0
    };
    let content_w = x1 - x0;
    let content_h = y1 - y0;
    let crop_w = (content_w + pad * 2).max(1);
    let crop_h = (content_h + pad * 2).max(1);
    let mut shadow = Pixmap::new(crop_w, crop_h)
        .ok_or_else(|| anyhow!("Failed to allocate shadow pixmap {}x{}", crop_w, crop_h))?;
    let sw = src.width() as usize;
    let dw = crop_w as usize;
    let src_data = src.data();
    let dst_data = shadow.data_mut();
    let sr = sc.red();
    let sg = sc.green();
    let sb = sc.blue();
    let sa = sc.alpha();

    for row in 0..(content_h as usize) {
        let s_off = ((y0 as usize + row) * sw + (x0 as usize)) * 4;
        let d_off = ((pad as usize + row) * dw + (pad as usize)) * 4;
        let s_row = &src_data[s_off..s_off + (content_w as usize) * 4];
        let d_row = &mut dst_data[d_off..d_off + (content_w as usize) * 4];
        for (s, d) in s_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(d_row.chunks_exact_mut(4))
        {
            let a = (s[3] as f32 / 255.0) * sa;
            if a > 0.0 {
                d[0] = (sr * a * 255.0).round().clamp(0.0, 255.0) as u8;
                d[1] = (sg * a * 255.0).round().clamp(0.0, 255.0) as u8;
                d[2] = (sb * a * 255.0).round().clamp(0.0, 255.0) as u8;
                d[3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    if blur_radius > 0.0 {
        fast_blur_rgba(shadow.data_mut(), crop_w, crop_h, blur_radius);
    }
    Ok((shadow, x0 as i32 - pad as i32, y0 as i32 - pad as i32))
}

/// Composite an optional cropped shadow pixmap beneath a cropped foreground pixmap into one tight pixmap.
#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn combine_shadow_and_foreground(
    shadow: Option<(&Pixmap, f32, f32)>,
    fg: Pixmap,
    fx: i32,
    fy: i32,
) -> Result<(Pixmap, i32, i32)> {
    let Some((sh_pm, sx, sy)) = shadow else {
        return Ok((fg, fx, fy));
    };
    let sw = sh_pm.width() as f32;
    let sh_h = sh_pm.height() as f32;
    let fw = fg.width() as i32;
    let fh = fg.height() as i32;

    let min_x = (sx.floor() as i32).min(fx);
    let min_y = (sy.floor() as i32).min(fy);
    let max_x = ((sx + sw).ceil() as i32).max(fx + fw);
    let max_y = ((sy + sh_h).ceil() as i32).max(fy + fh);

    let cw = (max_x - min_x).max(1) as u32;
    let ch = (max_y - min_y).max(1) as u32;
    let mut combined = Pixmap::new(cw, ch)
        .ok_or_else(|| anyhow!("Failed to allocate combined FX pixmap {}x{}", cw, ch))?;

    let paint = tiny_skia::PixmapPaint::default();
    combined.draw_pixmap(
        0,
        0,
        sh_pm.as_ref(),
        &paint,
        tiny_skia::Transform::from_translate(sx - min_x as f32, sy - min_y as f32),
        None,
    );
    combined.draw_pixmap(
        0,
        0,
        fg.as_ref(),
        &paint,
        tiny_skia::Transform::from_translate((fx - min_x) as f32, (fy - min_y) as f32),
        None,
    );
    Ok((combined, min_x, min_y))
}
