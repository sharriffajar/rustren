use anyhow::{Result, anyhow};
use tiny_skia::Pixmap;

use crate::schema::{WaveAxisSpec, WaveWarpSpec};

/// Deterministic per-pixel sine displacement over the cropped foreground.
/// `ox`/`oy` are the canvas-space origin of `pm`, so the wave stays stable
/// when the crop window changes.
pub(in crate::renderer) fn apply_wave_warp(
    pm: &mut Pixmap,
    ox: i32,
    oy: i32,
    spec: &WaveWarpSpec,
    time_sec: f32,
) {
    if spec.amplitude.abs() < 1e-6 || spec.wavelength.abs() < 1e-6 {
        return;
    }
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let src = pm.data().to_vec();
    let dst = pm.data_mut();
    let k = std::f32::consts::TAU / spec.wavelength;
    let phase = spec.phase + spec.speed * time_sec;
    let row_bytes = w * 4;

    #[inline(always)]
    fn lerp_rgba(p0: &[u8], p1: &[u8], w0: u32, w1: u32, out: &mut [u8]) {
        out[0] = ((p0[0] as u32 * w0 + p1[0] as u32 * w1 + 128) >> 8) as u8;
        out[1] = ((p0[1] as u32 * w0 + p1[1] as u32 * w1 + 128) >> 8) as u8;
        out[2] = ((p0[2] as u32 * w0 + p1[2] as u32 * w1 + 128) >> 8) as u8;
        out[3] = ((p0[3] as u32 * w0 + p1[3] as u32 * w1 + 128) >> 8) as u8;
    }

    #[inline(always)]
    fn sample_1d_params(f: f32, limit: usize) -> Option<(usize, usize, u32, u32)> {
        if !(f >= 0.0 && f < limit as f32) {
            return None;
        }
        let i0 = f as usize;
        let i1 = (i0 + 1).min(limit - 1);
        let w1 = ((f - i0 as f32) * 256.0).round() as u32;
        let w0 = 256 - w1;
        Some((i0, i1, w0, w1))
    }

    match spec.axis {
        WaveAxisSpec::StretchX => {
            let x_lut: Vec<Option<(usize, usize, u32, u32)>> = (0..w)
                .map(|x| {
                    let wave = (k * (ox + x as i32) as f32 + phase).sin();
                    sample_1d_params(x as f32 - spec.amplitude * wave, w)
                })
                .collect();

            for y in 0..h {
                let row_off = y * row_bytes;
                let src_row = &src[row_off..row_off + row_bytes];
                let dst_row = &mut dst[row_off..row_off + row_bytes];
                if src_row.iter().all(|&b| b == 0) {
                    dst_row.fill(0);
                    continue;
                }
                for (x, entry) in x_lut.iter().enumerate() {
                    let d = &mut dst_row[x * 4..x * 4 + 4];
                    if let Some(&(x0, x1, w0, w1)) = entry.as_ref() {
                        lerp_rgba(&src_row[x0 * 4..], &src_row[x1 * 4..], w0, w1, d);
                    } else {
                        d.fill(0);
                    }
                }
            }
        }
        WaveAxisSpec::X => {
            for y in 0..h {
                let row_off = y * row_bytes;
                let src_row = &src[row_off..row_off + row_bytes];
                let dst_row = &mut dst[row_off..row_off + row_bytes];
                if src_row.iter().all(|&b| b == 0) {
                    dst_row.fill(0);
                    continue;
                }
                let shift = spec.amplitude * (k * (oy + y as i32) as f32 + phase).sin();
                for x in 0..w {
                    let d = &mut dst_row[x * 4..x * 4 + 4];
                    if let Some((x0, x1, w0, w1)) = sample_1d_params(x as f32 - shift, w) {
                        lerp_rgba(&src_row[x0 * 4..], &src_row[x1 * 4..], w0, w1, d);
                    } else {
                        d.fill(0);
                    }
                }
            }
        }
        WaveAxisSpec::StretchY => {
            let y_lut: Vec<Option<(usize, usize, u32, u32)>> = (0..h)
                .map(|y| {
                    let wave = (k * (oy + y as i32) as f32 + phase).sin();
                    sample_1d_params(y as f32 - spec.amplitude * wave, h)
                })
                .collect();

            for (y, entry) in y_lut.iter().enumerate() {
                let dst_row = &mut dst[y * row_bytes..(y + 1) * row_bytes];
                if let Some(&(y0, y1, w0, w1)) = entry.as_ref() {
                    let r0 = &src[y0 * row_bytes..(y0 + 1) * row_bytes];
                    let r1 = &src[y1 * row_bytes..(y1 + 1) * row_bytes];
                    for x in 0..w {
                        let o = x * 4;
                        lerp_rgba(&r0[o..], &r1[o..], w0, w1, &mut dst_row[o..o + 4]);
                    }
                } else {
                    dst_row.fill(0);
                }
            }
        }
        WaveAxisSpec::Y => {
            let shifts: Vec<f32> = (0..w)
                .map(|x| spec.amplitude * (k * (ox + x as i32) as f32 + phase).sin())
                .collect();

            for y in 0..h {
                let dst_row = &mut dst[y * row_bytes..(y + 1) * row_bytes];
                let yf = y as f32;
                for (x, &shift) in shifts.iter().enumerate() {
                    let o = x * 4;
                    let d = &mut dst_row[o..o + 4];
                    if let Some((y0, y1, w0, w1)) = sample_1d_params(yf - shift, h) {
                        lerp_rgba(
                            &src[y0 * row_bytes + o..],
                            &src[y1 * row_bytes + o..],
                            w0,
                            w1,
                            d,
                        );
                    } else {
                        d.fill(0);
                    }
                }
            }
        }
    }
}

/// Perform exact analytical ray-plane inverse homography warp for 2.5D `scale`, `rotate_x`,
/// `rotate_y`, and `perspective`, operating strictly on the tight cropped `src` bounding box.
/// Returns `Ok(None)` when culled (backface invisible or outside bounds).
#[allow(clippy::too_many_arguments)]
pub(in crate::renderer) fn warp_perspective_3d_cropped(
    src: &Pixmap,
    bx: i32,
    by: i32,
    pivot_x: f32,
    pivot_y: f32,
    scale: f32,
    rotate_x_deg: f32,
    rotate_y_deg: f32,
    perspective: f32,
    backface_visible: bool,
    canvas_w: u32,
    canvas_h: u32,
) -> Result<Option<(Pixmap, i32, i32)>> {
    if scale <= 0.0 {
        return Ok(None);
    }
    let rx = rotate_x_deg.to_radians();
    let ry = rotate_y_deg.to_radians();
    let d = if perspective > 1.0 {
        perspective
    } else {
        800.0
    };

    let (srx, crx) = rx.sin_cos();
    let (sry, cry) = ry.sin_cos();

    let eu = (cry, 0.0, -sry);
    let ev = (srx * sry, crx, srx * cry);
    let n = (crx * sry, -srx, crx * cry);

    if !backface_visible && n.2 <= 1e-5 {
        return Ok(None);
    }
    if n.2.abs() <= 1e-5 {
        return Ok(None);
    }

    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let x0 = bx as f32;
    let y0 = by as f32;
    let x1 = (bx + sw) as f32;
    let y1 = (by + sh) as f32;
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];

    let mut min_px = f32::INFINITY;
    let mut min_py = f32::INFINITY;
    let mut max_px = f32::NEG_INFINITY;
    let mut max_py = f32::NEG_INFINITY;

    for (cx_corner, cy_corner) in corners {
        let u = (cx_corner - pivot_x) * scale;
        let v = (cy_corner - pivot_y) * scale;
        let x3 = u * eu.0 + v * ev.0;
        let y3 = u * eu.1 + v * ev.1;
        let z3 = u * eu.2 + v * ev.2;
        let denom = (d + z3).max(d * 0.08);
        let px = pivot_x + d * x3 / denom;
        let py = pivot_y + d * y3 / denom;
        min_px = min_px.min(px);
        min_py = min_py.min(py);
        max_px = max_px.max(px);
        max_py = max_py.max(py);
    }

    let cw_i = canvas_w as i32;
    let ch_i = canvas_h as i32;
    let dst_x0 = (min_px.floor() as i32 - 2).clamp(-cw_i, cw_i * 2);
    let dst_y0 = (min_py.floor() as i32 - 2).clamp(-ch_i, ch_i * 2);
    let dst_x1 = (max_px.ceil() as i32 + 2).clamp(-cw_i, cw_i * 2);
    let dst_y1 = (max_py.ceil() as i32 + 2).clamp(-ch_i, ch_i * 2);

    if dst_x1 <= dst_x0 || dst_y1 <= dst_y0 {
        return Ok(None);
    }

    let dst_w = (dst_x1 - dst_x0) as u32;
    let dst_h = (dst_y1 - dst_y0) as u32;
    let mut out = Pixmap::new(dst_w, dst_h)
        .ok_or_else(|| anyhow!("Failed to allocate 2.5D warped pixmap {}x{}", dst_w, dst_h))?;

    let src_data = src.data();
    let dst_data = out.data_mut();
    let sw_i = sw;
    let sh_i = sh;
    let sw_u = sw as usize;
    let dw_u = dst_w as usize;
    let ox_in_src = pivot_x - bx as f32;
    let oy_in_src = pivot_y - by as f32;

    let inv_s = 1.0 / scale.max(1e-4);
    let dn2 = d * n.2;
    let eu0_s = eu.0 * inv_s;
    let eu1_s = eu.1 * inv_s;
    let eu2_sd = eu.2 * d * inv_s;
    let ev0_s = ev.0 * inv_s;
    let ev1_s = ev.1 * inv_s;
    let ev2_sd = ev.2 * d * inv_s;
    let const_u = ox_in_src - 0.5 - eu2_sd;
    let const_v = oy_in_src - 0.5 - ev2_sd;
    let sx_scr0 = dst_x0 as f32 + 0.5 - pivot_x;

    let sample_src_u32 = |ix: i32, iy: i32| -> [u32; 4] {
        if ix < 0 || iy < 0 || ix >= sw_i || iy >= sh_i {
            [0; 4]
        } else {
            let idx = ((iy as usize) * sw_u + (ix as usize)) * 4;
            [
                src_data[idx] as u32,
                src_data[idx + 1] as u32,
                src_data[idx + 2] as u32,
                src_data[idx + 3] as u32,
            ]
        }
    };

    #[inline(always)]
    fn bilinear_weights(fx: f32, fy: f32, x_lo: i32, y_lo: i32) -> (u32, u32, u32, u32) {
        let wx_i = (((fx - x_lo as f32) * 256.0) as i32).clamp(0, 255) as u32;
        let wy_i = (((fy - y_lo as f32) * 256.0) as i32).clamp(0, 255) as u32;
        let wx0 = 256 - wx_i;
        let wy0 = 256 - wy_i;
        (wx0 * wy0, wx_i * wy0, wx0 * wy_i, wx_i * wy_i)
    }

    let step_denom = n.0;
    let step_u = eu0_s;
    let step_v = ev0_s;

    for dy in 0..(dst_h as i32) {
        let sy_scr = (dst_y0 + dy) as f32 + 0.5 - pivot_y;
        let base_denom = sy_scr * n.1 + dn2;
        let base_u = sy_scr * eu1_s + eu2_sd;
        let base_v = sy_scr * ev1_s + ev2_sd;
        let row_out_base = (dy as usize) * dw_u * 4;

        let mut denom = sx_scr0 * n.0 + base_denom;
        let mut num_u = sx_scr0 * eu0_s + base_u;
        let mut num_v = sx_scr0 * ev0_s + base_v;

        for dx in 0..(dst_w as i32) {
            let cur_denom = denom;
            let cur_u = num_u;
            let cur_v = num_v;
            denom += step_denom;
            num_u += step_u;
            num_v += step_v;

            if cur_denom.abs() <= 1e-5 {
                continue;
            }
            let t = dn2 / cur_denom;
            if t <= 0.05 {
                continue;
            }
            let fx = t * cur_u + const_u;
            let fy = t * cur_v + const_v;
            if fx < -1.0 || fy < -1.0 || fx >= sw_i as f32 || fy >= sh_i as f32 {
                continue;
            }

            let x_lo = ((fx + 2.0) as i32) - 2;
            let y_lo = ((fy + 2.0) as i32) - 2;
            let out_idx = row_out_base + (dx as usize) * 4;

            if x_lo >= 0 && x_lo + 1 < sw_i && y_lo >= 0 && y_lo + 1 < sh_i {
                let r0 = ((y_lo as usize) * sw_u + (x_lo as usize)) * 4;
                let r1 = r0 + sw_u * 4;
                let p00 = u32::from_ne_bytes(src_data[r0..r0 + 4].try_into().unwrap());
                let p10 = u32::from_ne_bytes(src_data[r0 + 4..r0 + 8].try_into().unwrap());
                let p01 = u32::from_ne_bytes(src_data[r1..r1 + 4].try_into().unwrap());
                let p11 = u32::from_ne_bytes(src_data[r1 + 4..r1 + 8].try_into().unwrap());
                if (p00 | p10 | p01 | p11) == 0 {
                    continue;
                }
                if p00 == p10 && p00 == p01 && p00 == p11 {
                    dst_data[out_idx..out_idx + 4].copy_from_slice(&p00.to_ne_bytes());
                    continue;
                }
                let (w00, w10, w01, w11) = bilinear_weights(fx, fy, x_lo, y_lo);
                for ch in 0..4 {
                    let v = src_data[r0 + ch] as u32 * w00
                        + src_data[r0 + 4 + ch] as u32 * w10
                        + src_data[r1 + ch] as u32 * w01
                        + src_data[r1 + 4 + ch] as u32 * w11;
                    dst_data[out_idx + ch] = ((v + 32768) >> 16) as u8;
                }
            } else {
                let (w00, w10, w01, w11) = bilinear_weights(fx, fy, x_lo, y_lo);
                let c00 = sample_src_u32(x_lo, y_lo);
                let c10 = sample_src_u32(x_lo + 1, y_lo);
                let c01 = sample_src_u32(x_lo, y_lo + 1);
                let c11 = sample_src_u32(x_lo + 1, y_lo + 1);
                for ch in 0..4 {
                    let v = c00[ch] * w00 + c10[ch] * w10 + c01[ch] * w01 + c11[ch] * w11;
                    dst_data[out_idx + ch] = ((v + 32768) >> 16) as u8;
                }
            }
        }
    }

    Ok(Some((out, dst_x0, dst_y0)))
}
