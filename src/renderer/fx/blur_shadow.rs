use anyhow::{Result, anyhow};
use tiny_skia::Pixmap;

use super::super::parse_hex_color;

use std::cell::RefCell;

thread_local! {
    static BLUR_TMP_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static BLUR_DOWN_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static BLUR_COL_SUMS: RefCell<Vec<[u32; 4]>> = const { RefCell::new(Vec::new()) };
}

/// Exact fixed-point reciprocal multiplier for integer division `sum / win`
/// where `win = 2 * r + 1` and `sum <= 255 * win`.
///
/// Exactness: for `mul = ceil(2^32 / win)` and `win <= 4096`, `((sum * mul) >> 32) == sum / win`
/// for every `0 <= sum <= 255 * win`.
#[inline(always)]
pub(crate) fn fixed_point_div_mul(win: u32) -> u64 {
    (1u64 << 32).div_ceil(win as u64)
}

#[inline(always)]
pub(crate) fn div_by_win(sum: u32, win: u32, mul: u64) -> u8 {
    if win <= 4096 {
        ((sum as u64 * mul) >> 32) as u8
    } else {
        (sum / win) as u8
    }
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 || r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let win = (r * 2 + 1) as u32;
    let mul = fixed_point_div_mul(win);
    let last_x = w - 1;
    let row_bytes = w * 4;
    let fast_interior = w > r * 2 + 1;

    for y in 0..h {
        let row = y * row_bytes;
        let s_row = &src[row..row + row_bytes];
        let d_row = &mut dst[row..row + row_bytes];

        let mut sum = [0u32; 4];
        // Left clamped portion of initial window: [-r..=0] repeats pixel 0 (r + 1) times.
        let p0 = &s_row[0..4];
        let rep = (r + 1) as u32;
        sum[0] = p0[0] as u32 * rep;
        sum[1] = p0[1] as u32 * rep;
        sum[2] = p0[2] as u32 * rep;
        sum[3] = p0[3] as u32 * rep;
        for dx in 1..=r {
            let sx = dx.min(last_x) * 4;
            sum[0] += s_row[sx] as u32;
            sum[1] += s_row[sx + 1] as u32;
            sum[2] += s_row[sx + 2] as u32;
            sum[3] += s_row[sx + 3] as u32;
        }

        if fast_interior {
            let right_start = w - r - 1;
            // Left border: rem_x clamps to 0, add_x = x + r + 1 is in-bounds.
            let p0_0 = s_row[0] as u32;
            let p0_1 = s_row[1] as u32;
            let p0_2 = s_row[2] as u32;
            let p0_3 = s_row[3] as u32;
            for x in 0..r {
                let out = x * 4;
                d_row[out] = div_by_win(sum[0], win, mul);
                d_row[out + 1] = div_by_win(sum[1], win, mul);
                d_row[out + 2] = div_by_win(sum[2], win, mul);
                d_row[out + 3] = div_by_win(sum[3], win, mul);
                let add = (x + r + 1) * 4;
                sum[0] = sum[0] + s_row[add] as u32 - p0_0;
                sum[1] = sum[1] + s_row[add + 1] as u32 - p0_1;
                sum[2] = sum[2] + s_row[add + 2] as u32 - p0_2;
                sum[3] = sum[3] + s_row[add + 3] as u32 - p0_3;
            }
            // Branchless interior: both rem_x = x - r and add_x = x + r + 1 are strictly in-bounds.
            for x in r..right_start {
                let out = x * 4;
                d_row[out] = div_by_win(sum[0], win, mul);
                d_row[out + 1] = div_by_win(sum[1], win, mul);
                d_row[out + 2] = div_by_win(sum[2], win, mul);
                d_row[out + 3] = div_by_win(sum[3], win, mul);
                let rem = (x - r) * 4;
                let add = (x + r + 1) * 4;
                sum[0] = sum[0] + s_row[add] as u32 - s_row[rem] as u32;
                sum[1] = sum[1] + s_row[add + 1] as u32 - s_row[rem + 1] as u32;
                sum[2] = sum[2] + s_row[add + 2] as u32 - s_row[rem + 2] as u32;
                sum[3] = sum[3] + s_row[add + 3] as u32 - s_row[rem + 3] as u32;
            }
            // Right border: rem_x = x - r is in-bounds, add_x clamps to last_x.
            let plast = last_x * 4;
            let pl_0 = s_row[plast] as u32;
            let pl_1 = s_row[plast + 1] as u32;
            let pl_2 = s_row[plast + 2] as u32;
            let pl_3 = s_row[plast + 3] as u32;
            for x in right_start..w {
                let out = x * 4;
                d_row[out] = div_by_win(sum[0], win, mul);
                d_row[out + 1] = div_by_win(sum[1], win, mul);
                d_row[out + 2] = div_by_win(sum[2], win, mul);
                d_row[out + 3] = div_by_win(sum[3], win, mul);
                let rem = (x - r) * 4;
                sum[0] = sum[0] + pl_0 - s_row[rem] as u32;
                sum[1] = sum[1] + pl_1 - s_row[rem + 1] as u32;
                sum[2] = sum[2] + pl_2 - s_row[rem + 2] as u32;
                sum[3] = sum[3] + pl_3 - s_row[rem + 3] as u32;
            }
        } else {
            for x in 0..w {
                let out = x * 4;
                d_row[out] = div_by_win(sum[0], win, mul);
                d_row[out + 1] = div_by_win(sum[1], win, mul);
                d_row[out + 2] = div_by_win(sum[2], win, mul);
                d_row[out + 3] = div_by_win(sum[3], win, mul);
                let rem_x = x.saturating_sub(r) * 4;
                let add_x = (x + r + 1).min(last_x) * 4;
                sum[0] = sum[0] + s_row[add_x] as u32 - s_row[rem_x] as u32;
                sum[1] = sum[1] + s_row[add_x + 1] as u32 - s_row[rem_x + 1] as u32;
                sum[2] = sum[2] + s_row[add_x + 2] as u32 - s_row[rem_x + 2] as u32;
                sum[3] = sum[3] + s_row[add_x + 3] as u32 - s_row[rem_x + 3] as u32;
            }
        }
    }
}

/// Row-major cache-friendly vertical sliding box blur.
/// Processes rows sequentially using a reusable column-accumulator slice of length `w`,
/// avoiding strided column-major L1/L2 cache misses and eliminating integer divisions.
fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    if w == 0 || h == 0 || r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let win = (r * 2 + 1) as u32;
    let mul = fixed_point_div_mul(win);
    let last_y = h - 1;
    let row_bytes = w * 4;

    BLUR_COL_SUMS.with(|cell| {
        let mut sums = cell.borrow_mut();
        sums.resize(w, [0u32; 4]);

        // Initialize column sums for y = 0: row 0 repeated (r + 1) times + rows 1..=r.
        let row0 = &src[0..row_bytes];
        let rep = (r + 1) as u32;
        for (acc, px) in sums[..w].iter_mut().zip(row0.as_chunks::<4>().0.iter()) {
            acc[0] = px[0] as u32 * rep;
            acc[1] = px[1] as u32 * rep;
            acc[2] = px[2] as u32 * rep;
            acc[3] = px[3] as u32 * rep;
        }
        for dy in 1..=r {
            let sy = dy.min(last_y);
            let s_row = &src[sy * row_bytes..(sy + 1) * row_bytes];
            for (acc, px) in sums[..w].iter_mut().zip(s_row.as_chunks::<4>().0.iter()) {
                acc[0] += px[0] as u32;
                acc[1] += px[1] as u32;
                acc[2] += px[2] as u32;
                acc[3] += px[3] as u32;
            }
        }

        // Slide row-by-row from y = 0..h with sequential memory access on src, dst, and sums.
        for y in 0..h {
            let d_row = &mut dst[y * row_bytes..(y + 1) * row_bytes];
            let rem_y = y.saturating_sub(r);
            let add_y = (y + r + 1).min(last_y);
            let rem_row = &src[rem_y * row_bytes..(rem_y + 1) * row_bytes];
            let add_row = &src[add_y * row_bytes..(add_y + 1) * row_bytes];

            let rem_px = rem_row.as_chunks::<4>().0;
            let add_px = add_row.as_chunks::<4>().0;
            let dst_px = d_row.as_chunks_mut::<4>().0;

            for (((acc, d), rp), ap) in sums[..w]
                .iter_mut()
                .zip(dst_px.iter_mut())
                .zip(rem_px.iter())
                .zip(add_px.iter())
            {
                d[0] = div_by_win(acc[0], win, mul);
                d[1] = div_by_win(acc[1], win, mul);
                d[2] = div_by_win(acc[2], win, mul);
                d[3] = div_by_win(acc[3], win, mul);
                acc[0] = acc[0] + ap[0] as u32 - rp[0] as u32;
                acc[1] = acc[1] + ap[1] as u32 - rp[1] as u32;
                acc[2] = acc[2] + ap[2] as u32 - rp[2] as u32;
                acc[3] = acc[3] + ap[3] as u32 - rp[3] as u32;
            }
        }
    });
}

/// Fast 1D directional sliding box blur (2 passes each for horizontal `rx` and vertical `ry`).
/// Used by velocity-driven `motion_blur` so fast whips/slides smear smoothly with 0 stepping.
pub(in crate::renderer) fn fast_blur_1d_rgba(data: &mut [u8], w: u32, h: u32, rx: f32, ry: f32) {
    let w = w as usize;
    let h = h as usize;
    let rx_i = if rx.is_finite() && rx > 0.0 {
        (rx.round() as usize).min(64)
    } else {
        0
    };
    let ry_i = if ry.is_finite() && ry > 0.0 {
        (ry.round() as usize).min(64)
    } else {
        0
    };
    if w == 0 || h == 0 || (rx_i == 0 && ry_i == 0) {
        return;
    }
    BLUR_TMP_BUF.with(|cell| {
        let mut tmp = cell.borrow_mut();
        if tmp.len() < data.len() {
            tmp.resize(data.len(), 0);
        }
        let tmp_slice = &mut tmp[..data.len()];
        if rx_i > 0 {
            box_blur_h(data, tmp_slice, w, h, rx_i);
            box_blur_h(tmp_slice, data, w, h, rx_i);
        }
        if ry_i > 0 {
            box_blur_v(data, tmp_slice, w, h, ry_i);
            box_blur_v(tmp_slice, data, w, h, ry_i);
        }
    });
}

/// 3-pass separable box blur approximating a Gaussian blur on premultiplied RGBA.
/// For large radii (>= 8.0), uses 2x downsampling + integer fixed-point bilinear upsampling.
pub(in crate::renderer) fn fast_blur_rgba(data: &mut [u8], w: u32, h: u32, radius: f32) {
    if !radius.is_finite() || radius <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let radius = radius.min(512.0);
    if radius >= 8.0 && w >= 64 && h >= 64 {
        let dw = (w / 2).max(1) as usize;
        let dh = (h / 2).max(1) as usize;
        let sw = w as usize;
        let sh = h as usize;
        let down_len = dw * dh * 4;

        BLUR_DOWN_BUF.with(|cell| {
            let mut down_vec = cell.borrow_mut();
            if down_vec.len() < down_len {
                down_vec.resize(down_len, 0);
            }
            let down = &mut down_vec[..down_len];
            let sw_bytes = sw * 4;
            let dw_bytes = dw * 4;

            for dy in 0..dh {
                let sy0 = (dy * 2).min(sh - 1);
                let sy1 = (sy0 + 1).min(sh - 1);
                let row0 = &data[sy0 * sw_bytes..(sy0 + 1) * sw_bytes];
                let row1 = &data[sy1 * sw_bytes..(sy1 + 1) * sw_bytes];
                let out_row = &mut down[dy * dw_bytes..(dy + 1) * dw_bytes];
                for dx in 0..dw {
                    let sx0 = (dx * 2).min(sw - 1) * 4;
                    let sx1 = ((dx * 2 + 1).min(sw - 1)) * 4;
                    let out = dx * 4;
                    for c in 0..4 {
                        out_row[out + c] = ((row0[sx0 + c] as u16
                            + row0[sx1 + c] as u16
                            + row1[sx0 + c] as u16
                            + row1[sx1 + c] as u16
                            + 2)
                            >> 2) as u8;
                    }
                }
            }

            fast_blur_rgba_direct(down, dw as u32, dh as u32, radius * 0.5);

            // Exact integer quarter-weight bilinear upsample back to w x h.
            // For half-texel mapping `f = (i + 0.5) * 0.5 - 0.5`, fractional weights are always
            // exact quarters (0, 1, 3, or 4 out of 4), so product weights sum to 16.
            let mut x_tap: Vec<(usize, usize, u16, u16)> = Vec::with_capacity(sw);
            let max_dx = dw - 1;
            for x in 0..sw {
                let (x0, x1, wx1) = if x == 0 {
                    (0, 0, 0u16)
                } else {
                    let num = x - 1; // corresponds to 2*(fx + 0.25)
                    let i0 = (num >> 1).min(max_dx);
                    let i1 = (i0 + 1).min(max_dx);
                    if i0 == i1 {
                        (i0, i0, 0u16)
                    } else if (x & 1) == 1 {
                        // fx = i0 + 0.25 -> wx1 = 1/4
                        (i0, i1, 1u16)
                    } else {
                        // fx = i0 + 0.75 -> wx1 = 3/4
                        (i0, i1, 3u16)
                    }
                };
                x_tap.push((x0 * 4, x1 * 4, 4 - wx1, wx1));
            }

            let max_dy = dh - 1;
            for y in 0..sh {
                let (y0, y1, wy1) = if y == 0 {
                    (0, 0, 0u16)
                } else {
                    let num = y - 1;
                    let i0 = (num >> 1).min(max_dy);
                    let i1 = (i0 + 1).min(max_dy);
                    if i0 == i1 {
                        (i0, i0, 0u16)
                    } else if (y & 1) == 1 {
                        (i0, i1, 1u16)
                    } else {
                        (i0, i1, 3u16)
                    }
                };
                let wy0 = 4 - wy1;
                let r0 = &down[y0 * dw_bytes..(y0 + 1) * dw_bytes];
                let r1 = &down[y1 * dw_bytes..(y1 + 1) * dw_bytes];
                let out_row = &mut data[y * sw_bytes..(y + 1) * sw_bytes];

                for (x, &(x0, x1, wx0, wx1)) in x_tap.iter().enumerate() {
                    let w00 = wx0 * wy0;
                    let w10 = wx1 * wy0;
                    let w01 = wx0 * wy1;
                    let w11 = wx1 * wy1;
                    let out = x * 4;
                    for c in 0..4 {
                        let v = r0[x0 + c] as u16 * w00
                            + r0[x1 + c] as u16 * w10
                            + r1[x0 + c] as u16 * w01
                            + r1[x1 + c] as u16 * w11;
                        out_row[out + c] = ((v + 8) >> 4) as u8;
                    }
                }
            }
        });
        return;
    }
    fast_blur_rgba_direct(data, w, h, radius);
}

fn fast_blur_rgba_direct(data: &mut [u8], w: u32, h: u32, radius: f32) {
    if !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let r = ((radius * 0.5).round() as usize).min(256);
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    BLUR_TMP_BUF.with(|cell| {
        let mut tmp = cell.borrow_mut();
        if tmp.len() < data.len() {
            tmp.resize(data.len(), 0);
        }
        let tmp_slice = &mut tmp[..data.len()];
        for _ in 0..3 {
            box_blur_h(data, tmp_slice, w, h, r);
            box_blur_v(tmp_slice, data, w, h, r);
        }
    });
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
pub(in crate::renderer) fn clear_pixmap_rect(
    pixmap: &mut Pixmap,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) {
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
pub(in crate::renderer) fn hash_silhouette_alpha(
    src: &Pixmap,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> u64 {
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
    let safe_blur = if blur_radius.is_finite() && blur_radius > 0.0 {
        blur_radius.min(512.0)
    } else {
        0.0
    };
    let pad = if safe_blur > 0.0 {
        (safe_blur * 1.6).ceil() as u32 + 2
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

    // Precompute exact premultiplied shadow RGBA for all 256 possible source alpha values.
    // Preserves premultiplied invariant `r, g, b <= a` for every entry.
    let mut lut = [[0u8; 4]; 256];
    for (alpha_in, entry) in lut.iter_mut().enumerate().skip(1) {
        let a = (alpha_in as f32 / 255.0) * sa;
        if a > 0.0 {
            let pa = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            let pr = (sr * a * 255.0).round().clamp(0.0, pa as f32) as u8;
            let pg = (sg * a * 255.0).round().clamp(0.0, pa as f32) as u8;
            let pb = (sb * a * 255.0).round().clamp(0.0, pa as f32) as u8;
            *entry = [pr, pg, pb, pa];
        }
    }

    for row in 0..(content_h as usize) {
        let s_off = ((y0 as usize + row) * sw + (x0 as usize)) * 4;
        let d_off = ((pad as usize + row) * dw + (pad as usize)) * 4;
        let s_row = &src_data[s_off..s_off + (content_w as usize) * 4];
        let d_row = &mut dst_data[d_off..d_off + (content_w as usize) * 4];
        for (s, d) in s_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(d_row.as_chunks_mut::<4>().0.iter_mut())
        {
            let a = s[3];
            if a != 0 {
                *d = lut[a as usize];
            }
        }
    }
    if safe_blur > 0.0 {
        fast_blur_rgba(shadow.data_mut(), crop_w, crop_h, safe_blur);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ref_box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
        let win = (r * 2 + 1) as u32;
        for y in 0..h {
            let row = y * w * 4;
            for x in 0..w {
                let mut sum = [0u32; 4];
                for dx in -(r as isize)..=(r as isize) {
                    let sx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                    for c in 0..4 {
                        sum[c] += src[row + sx * 4 + c] as u32;
                    }
                }
                for c in 0..4 {
                    dst[row + x * 4 + c] = (sum[c] / win) as u8;
                }
            }
        }
    }

    fn ref_box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
        let win = (r * 2 + 1) as u32;
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 4];
                for dy in -(r as isize)..=(r as isize) {
                    let sy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                    for c in 0..4 {
                        sum[c] += src[(sy * w + x) * 4 + c] as u32;
                    }
                }
                for c in 0..4 {
                    dst[(y * w + x) * 4 + c] = (sum[c] / win) as u8;
                }
            }
        }
    }

    fn make_premul_pattern(w: usize, h: usize) -> Vec<u8> {
        let mut data = vec![0u8; w * h * 4];
        let mut s: u64 = 0x1234_5678_9ABC_DEF0;
        for px in data.chunks_exact_mut(4) {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let a = (s >> 56) as u8;
            let r = ((s >> 48) as u8).min(a);
            let g = ((s >> 40) as u8).min(a);
            let b = ((s >> 32) as u8).min(a);
            px.copy_from_slice(&[r, g, b, a]);
        }
        data
    }

    #[test]
    fn test_fixed_point_div_exact_for_all_blur_radii() {
        for r in 1..=256usize {
            let win = (r * 2 + 1) as u32;
            let mul = fixed_point_div_mul(win);
            let max_sum = 255 * win;
            // Verify every exact multiple boundary `k*win - 1`, `k*win`, `k*win + 1` for all k in 0..=255.
            for k in 0..=255u32 {
                let base = k * win;
                for sum in [base.saturating_sub(1), base, (base + 1).min(max_sum)] {
                    assert_eq!(
                        div_by_win(sum, win, mul),
                        (sum / win) as u8,
                        "mismatch for win={win}, sum={sum}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_box_blur_h_and_v_bit_exact_against_oracle() {
        for &(w, h) in &[(1, 1), (3, 5), (7, 4), (16, 16), (65, 33), (97, 63)] {
            let src = make_premul_pattern(w, h);
            for &r in &[1, 2, 3, 7, 15, 32] {
                let mut fast_h = vec![0u8; src.len()];
                let mut ref_h = vec![0u8; src.len()];
                box_blur_h(&src, &mut fast_h, w, h, r);
                ref_box_blur_h(&src, &mut ref_h, w, h, r);
                assert_eq!(fast_h, ref_h, "box_blur_h diverged at {w}x{h} r={r}");

                let mut fast_v = vec![0u8; src.len()];
                let mut ref_v = vec![0u8; src.len()];
                box_blur_v(&src, &mut fast_v, w, h, r);
                ref_box_blur_v(&src, &mut ref_v, w, h, r);
                assert_eq!(fast_v, ref_v, "box_blur_v diverged at {w}x{h} r={r}");
            }
        }
    }

    #[test]
    fn test_blur_and_shadow_preserve_premul_invariant_and_guard_non_finite() {
        for &(w, h, rad) in &[(19u32, 13u32, 4.0f32), (80, 68, 18.0), (129, 77, 24.0)] {
            let mut data = make_premul_pattern(w as usize, h as usize);
            let orig = data.clone();
            // Non-finite or negative radii must be a safe no-op.
            fast_blur_rgba(&mut data, w, h, f32::NAN);
            fast_blur_rgba(&mut data, w, h, f32::INFINITY);
            fast_blur_rgba(&mut data, w, h, -10.0);
            fast_blur_1d_rgba(&mut data, w, h, f32::NAN, f32::NEG_INFINITY);
            assert_eq!(data, orig);

            fast_blur_rgba(&mut data, w, h, rad);
            for px in data.chunks_exact(4) {
                assert!(
                    px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3],
                    "premul invariant violated after fast_blur_rgba ({w}x{h} r={rad}): {:?}",
                    px
                );
            }
        }

        let mut pm = Pixmap::new(64, 64).unwrap();
        pm.data_mut().copy_from_slice(&make_premul_pattern(64, 64));
        let (sh, _, _) = build_shadow_pixmap_cropped(&pm, 4, 4, 60, 60, "#16131080", 16.0).unwrap();
        for px in sh.data().chunks_exact(4) {
            assert!(
                px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3],
                "premul invariant violated in shadow pixmap: {:?}",
                px
            );
        }
        // NaN blur radius on shadow must not panic or allocate huge padding.
        let (sh_nan, _, _) =
            build_shadow_pixmap_cropped(&pm, 4, 4, 60, 60, "#FF00AA80", f32::NAN).unwrap();
        assert_eq!(sh_nan.width(), 56);
        assert_eq!(sh_nan.height(), 56);
    }
}
