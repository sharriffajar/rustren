use anyhow::{Result, anyhow};
use std::cell::RefCell;
use tiny_skia::Pixmap;

use crate::schema::{WaveAxisSpec, WaveWarpSpec};

thread_local! {
    static WAVE_SCRATCH_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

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
    if !spec.amplitude.is_finite()
        || !spec.wavelength.is_finite()
        || spec.amplitude.abs() < 1e-6
        || spec.wavelength.abs() < 1e-6
    {
        return;
    }
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 {
        return;
    }

    WAVE_SCRATCH_BUF.with(|cell| {
        let mut src_buf = cell.borrow_mut();
        let needed = pm.data().len();
        if src_buf.len() < needed {
            src_buf.resize(needed, 0);
        }
        src_buf[..needed].copy_from_slice(pm.data());
        let (_, src_u32, _) = unsafe { src_buf[..needed].align_to::<u32>() };
        let (_, dst_u32, _) = unsafe { pm.data_mut().align_to_mut::<u32>() };
        let k = std::f32::consts::TAU / spec.wavelength;
        let phase = spec.phase + spec.speed * time_sec;

        #[inline(always)]
        fn lerp_u32(p0: u32, p1: u32, w0: u32, w1: u32) -> u32 {
            if p0 == p1 {
                return p0;
            }
            let rb = (((p0 & 0x00FF_00FF) * w0 + (p1 & 0x00FF_00FF) * w1 + 0x0080_0080) >> 8)
                & 0x00FF_00FF;
            let ga = (((p0 >> 8) & 0x00FF_00FF) * w0
                + ((p1 >> 8) & 0x00FF_00FF) * w1
                + 0x0080_0080)
                & 0xFF00_FF00;
            rb | ga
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
                    let src_row = &src_u32[y * w..(y + 1) * w];
                    let dst_row = &mut dst_u32[y * w..(y + 1) * w];
                    if src_row.iter().all(|&p| p == 0) {
                        dst_row.fill(0);
                        continue;
                    }
                    for (dst_px, entry) in dst_row.iter_mut().zip(x_lut.iter()) {
                        if let Some(&(x0, x1, w0, w1)) = entry.as_ref() {
                            *dst_px = lerp_u32(src_row[x0], src_row[x1], w0, w1);
                        } else {
                            *dst_px = 0;
                        }
                    }
                }
            }
            WaveAxisSpec::X => {
                let wi = w as isize;
                let last_x = w - 1;
                for y in 0..h {
                    let src_row = &src_u32[y * w..(y + 1) * w];
                    let dst_row = &mut dst_u32[y * w..(y + 1) * w];
                    if src_row.iter().all(|&p| p == 0) {
                        dst_row.fill(0);
                        continue;
                    }
                    // Shift is constant across the row, so fractional weights (w0, w1) are identical
                    // for every pixel in the row. Clip valid x range once per row to keep inner loop branchless.
                    let shift = spec.amplitude * (k * (oy + y as i32) as f32 + phase).sin();
                    let neg_shift = -shift;
                    let base_floor = neg_shift.floor() as isize;
                    let frac = neg_shift - base_floor as f32;
                    let w1 = (frac * 256.0).round() as u32;
                    let w0 = 256 - w1;
                    let x_start = (-base_floor).clamp(0, wi) as usize;
                    let x_end = (wi - base_floor).clamp(0, wi) as usize;
                    if x_start > 0 {
                        dst_row[..x_start].fill(0);
                    }
                    if x_end < w {
                        dst_row[x_end..].fill(0);
                    }
                    for (x, dst_px) in dst_row.iter_mut().enumerate().take(x_end).skip(x_start) {
                        let i0 = (x as isize + base_floor) as usize;
                        let i1 = (i0 + 1).min(last_x);
                        *dst_px = lerp_u32(src_row[i0], src_row[i1], w0, w1);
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
                    let dst_row = &mut dst_u32[y * w..(y + 1) * w];
                    if let Some(&(y0, y1, w0, w1)) = entry.as_ref() {
                        let r0 = &src_u32[y0 * w..(y0 + 1) * w];
                        let r1 = &src_u32[y1 * w..(y1 + 1) * w];
                        for ((dst_px, &p0), &p1) in
                            dst_row.iter_mut().zip(r0.iter()).zip(r1.iter())
                        {
                            *dst_px = lerp_u32(p0, p1, w0, w1);
                        }
                    } else {
                        dst_row.fill(0);
                    }
                }
            }
            WaveAxisSpec::Y => {
                // Vertical shift is constant per column: precompute `(base_y, w0, w1)` once per column
                // instead of calling `sample_1d_params` `w * h` times.
                let hi = h as isize;
                let last_y = h - 1;
                let col_lut: Vec<(isize, u32, u32)> = (0..w)
                    .map(|x| {
                        let neg_shift =
                            -(spec.amplitude * (k * (ox + x as i32) as f32 + phase).sin());
                        let base_y = neg_shift.floor() as isize;
                        let w1 = ((neg_shift - base_y as f32) * 256.0).round() as u32;
                        (base_y, 256 - w1, w1)
                    })
                    .collect();

                for y in 0..h {
                    let yi = y as isize;
                    let dst_row = &mut dst_u32[y * w..(y + 1) * w];
                    for (x, &(base_y, w0, w1)) in col_lut.iter().enumerate() {
                        let sy0 = yi + base_y;
                        if sy0 >= 0 && sy0 < hi {
                            let i0 = sy0 as usize;
                            let i1 = (i0 + 1).min(last_y);
                            dst_row[x] = lerp_u32(src_u32[i0 * w + x], src_u32[i1 * w + x], w0, w1);
                        } else {
                            dst_row[x] = 0;
                        }
                    }
                }
            }
        }
    });
}

/// Tighten `[lo, hi]` to satisfy `a * x + b >= 0` (when `ge_zero` is true) or `<= 0`.
#[inline(always)]
fn clip_linear_interval(a: f32, b: f32, lo: &mut f32, hi: &mut f32) -> bool {
    if a.abs() <= 1e-9 {
        return b >= 0.0;
    }
    let root = -b / a;
    if a > 0.0 {
        if root > *lo {
            *lo = root;
        }
    } else if root < *hi {
        *hi = root;
    }
    *lo <= *hi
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
    if !scale.is_finite() || scale <= 0.0 || !rotate_x_deg.is_finite() || !rotate_y_deg.is_finite()
    {
        return Ok(None);
    }
    let rx = rotate_x_deg.to_radians();
    let ry = rotate_y_deg.to_radians();
    let d = if perspective.is_finite() && perspective > 1.0 {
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
    let sw_f = sw_i as f32;
    let sh_f = sh_i as f32;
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

    #[inline(always)]
    fn write_sample_bilinear(
        src_data: &[u8],
        sw_u: usize,
        sw_i: i32,
        sh_i: i32,
        fx: f32,
        fy: f32,
        out_px: &mut [u8],
        sample_src_u32: &impl Fn(i32, i32) -> [u32; 4],
    ) {
        let x_lo = ((fx + 2.0) as i32) - 2;
        let y_lo = ((fy + 2.0) as i32) - 2;

        if x_lo >= 0 && x_lo + 1 < sw_i && y_lo >= 0 && y_lo + 1 < sh_i {
            let r0 = ((y_lo as usize) * sw_u + (x_lo as usize)) * 4;
            let r1 = r0 + sw_u * 4;
            let p00 = u32::from_ne_bytes(src_data[r0..r0 + 4].try_into().unwrap());
            let p10 = u32::from_ne_bytes(src_data[r0 + 4..r0 + 8].try_into().unwrap());
            let p01 = u32::from_ne_bytes(src_data[r1..r1 + 4].try_into().unwrap());
            let p11 = u32::from_ne_bytes(src_data[r1 + 4..r1 + 8].try_into().unwrap());
            if (p00 | p10 | p01 | p11) == 0 {
                return;
            }
            if p00 == p10 && p00 == p01 && p00 == p11 {
                out_px.copy_from_slice(&p00.to_ne_bytes());
                return;
            }
            let (w00, w10, w01, w11) = bilinear_weights(fx, fy, x_lo, y_lo);
            let b00 = p00.to_ne_bytes();
            let b10 = p10.to_ne_bytes();
            let b01 = p01.to_ne_bytes();
            let b11 = p11.to_ne_bytes();
            for ch in 0..4 {
                let v = b00[ch] as u32 * w00
                    + b10[ch] as u32 * w10
                    + b01[ch] as u32 * w01
                    + b11[ch] as u32 * w11;
                out_px[ch] = ((v + 32768) >> 16) as u8;
            }
        } else {
            let (w00, w10, w01, w11) = bilinear_weights(fx, fy, x_lo, y_lo);
            let c00 = sample_src_u32(x_lo, y_lo);
            let c10 = sample_src_u32(x_lo + 1, y_lo);
            let c01 = sample_src_u32(x_lo, y_lo + 1);
            let c11 = sample_src_u32(x_lo + 1, y_lo + 1);
            for ch in 0..4 {
                let v = c00[ch] * w00 + c10[ch] * w10 + c01[ch] * w01 + c11[ch] * w11;
                out_px[ch] = ((v + 32768) >> 16) as u8;
            }
        }
    }

    let step_denom = n.0;
    let step_u = eu0_s;
    let step_v = ev0_s;
    let const_denom_row = step_denom.abs() <= 1e-7;
    let sign_dn2 = if dn2 >= 0.0 { 1.0f32 } else { -1.0f32 };
    let dst_w_i = dst_w as i32;

    for dy in 0..(dst_h as i32) {
        let sy_scr = (dst_y0 + dy) as f32 + 0.5 - pivot_y;
        let base_denom = sy_scr * n.1 + dn2;
        let base_u = sy_scr * eu1_s + eu2_sd;
        let base_v = sy_scr * ev1_s + ev2_sd;
        let row_out_base = (dy as usize) * dw_u * 4;

        let denom0 = sx_scr0 * step_denom + base_denom;
        let u0 = sx_scr0 * step_u + base_u;
        let v0 = sx_scr0 * step_v + base_v;

        // Pure rotate_x fast path: denom is constant across the row -> 1 division per row instead of dst_w.
        if const_denom_row {
            if denom0.abs() <= 1e-5 {
                continue;
            }
            let t = dn2 / denom0;
            if t <= 0.05 {
                continue;
            }
            let fx_step = t * step_u;
            let fy_step = t * step_v;
            let fx0 = t * u0 + const_u;
            let fy0 = t * v0 + const_v;

            let mut lo = 0.0f32;
            let mut hi = (dst_w_i - 1) as f32;
            if !clip_linear_interval(fx_step, fx0 + 1.0, &mut lo, &mut hi)
                || !clip_linear_interval(-fx_step, sw_f - fx0, &mut lo, &mut hi)
                || !clip_linear_interval(fy_step, fy0 + 1.0, &mut lo, &mut hi)
                || !clip_linear_interval(-fy_step, sh_f - fy0, &mut lo, &mut hi)
            {
                continue;
            }
            let dx_start = (lo.floor() as i32 - 1).clamp(0, dst_w_i);
            let dx_end = (hi.ceil() as i32 + 2).clamp(0, dst_w_i);
            if dx_start >= dx_end {
                continue;
            }
            let mut fx = fx0 + dx_start as f32 * fx_step;
            let mut fy = fy0 + dx_start as f32 * fy_step;
            for dx in dx_start..dx_end {
                if fx >= -1.0 && fy >= -1.0 && fx < sw_f && fy < sh_f {
                    let out_idx = row_out_base + (dx as usize) * 4;
                    write_sample_bilinear(
                        src_data,
                        sw_u,
                        sw_i,
                        sh_i,
                        fx,
                        fy,
                        &mut dst_data[out_idx..out_idx + 4],
                        &sample_src_u32,
                    );
                }
                fx += fx_step;
                fy += fy_step;
            }
            continue;
        }

        // General 3D perspective path: analytically clip active horizontal span [dx_start..dx_end]
        // where t > 0.05 and (fx, fy) in [-1, sw) x [-1, sh).
        // Since t = dn2 / denom > 0.05 implies sign(denom) == sign(dn2), multiplying through by
        // |denom| = sign_dn2 * denom keeps every inequality linear in dx.
        let mut lo = 0.0f32;
        let mut hi = (dst_w_i - 1) as f32;
        let sd = sign_dn2 * step_denom;
        let d0 = sign_dn2 * denom0;
        let abs_dn2 = dn2.abs();
        let active = clip_linear_interval(sd, d0 - 1e-5, &mut lo, &mut hi)
            && clip_linear_interval(-0.05 * sd, abs_dn2 - 0.05 * d0, &mut lo, &mut hi)
            && clip_linear_interval(
                abs_dn2 * step_u + (const_u + 1.0) * sd,
                abs_dn2 * u0 + (const_u + 1.0) * d0,
                &mut lo,
                &mut hi,
            )
            && clip_linear_interval(
                (sw_f - const_u) * sd - abs_dn2 * step_u,
                (sw_f - const_u) * d0 - abs_dn2 * u0,
                &mut lo,
                &mut hi,
            )
            && clip_linear_interval(
                abs_dn2 * step_v + (const_v + 1.0) * sd,
                abs_dn2 * v0 + (const_v + 1.0) * d0,
                &mut lo,
                &mut hi,
            )
            && clip_linear_interval(
                (sh_f - const_v) * sd - abs_dn2 * step_v,
                (sh_f - const_v) * d0 - abs_dn2 * v0,
                &mut lo,
                &mut hi,
            );
        if !active {
            continue;
        }
        let dx_start = (lo.floor() as i32 - 1).clamp(0, dst_w_i);
        let dx_end = (hi.ceil() as i32 + 2).clamp(0, dst_w_i);
        if dx_start >= dx_end {
            continue;
        }

        let mut denom = denom0 + dx_start as f32 * step_denom;
        let mut num_u = u0 + dx_start as f32 * step_u;
        let mut num_v = v0 + dx_start as f32 * step_v;

        for dx in dx_start..dx_end {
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
            if fx < -1.0 || fy < -1.0 || fx >= sw_f || fy >= sh_f {
                continue;
            }

            let out_idx = row_out_base + (dx as usize) * 4;
            write_sample_bilinear(
                src_data,
                sw_u,
                sw_i,
                sh_i,
                fx,
                fy,
                &mut dst_data[out_idx..out_idx + 4],
                &sample_src_u32,
            );
        }
    }

    Ok(Some((out, dst_x0, dst_y0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive_warp_oracle(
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
    ) -> Option<(Vec<u8>, u32, u32, i32, i32)> {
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
        if (!backface_visible && n.2 <= 1e-5) || n.2.abs() <= 1e-5 {
            return None;
        }
        let sw = src.width() as i32;
        let sh = src.height() as i32;
        let corners = [
            (bx as f32, by as f32),
            ((bx + sw) as f32, by as f32),
            ((bx + sw) as f32, (by + sh) as f32),
            (bx as f32, (by + sh) as f32),
        ];
        let (mut min_px, mut min_py) = (f32::INFINITY, f32::INFINITY);
        let (mut max_px, mut max_py) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for (cx, cy) in corners {
            let u = (cx - pivot_x) * scale;
            let v = (cy - pivot_y) * scale;
            let x3 = u * eu.0 + v * ev.0;
            let y3 = u * eu.1 + v * ev.1;
            let z3 = u * eu.2 + v * ev.2;
            let denom = (d + z3).max(d * 0.08);
            min_px = min_px.min(pivot_x + d * x3 / denom);
            min_py = min_py.min(pivot_y + d * y3 / denom);
            max_px = max_px.max(pivot_x + d * x3 / denom);
            max_py = max_py.max(pivot_y + d * y3 / denom);
        }
        let cw_i = canvas_w as i32;
        let ch_i = canvas_h as i32;
        let dst_x0 = (min_px.floor() as i32 - 2).clamp(-cw_i, cw_i * 2);
        let dst_y0 = (min_py.floor() as i32 - 2).clamp(-ch_i, ch_i * 2);
        let dst_x1 = (max_px.ceil() as i32 + 2).clamp(-cw_i, cw_i * 2);
        let dst_y1 = (max_py.ceil() as i32 + 2).clamp(-ch_i, ch_i * 2);
        if dst_x1 <= dst_x0 || dst_y1 <= dst_y0 {
            return None;
        }
        let dst_w = (dst_x1 - dst_x0) as u32;
        let dst_h = (dst_y1 - dst_y0) as u32;
        let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];
        let src_data = src.data();
        let sw_u = sw as usize;
        let inv_s = 1.0 / scale.max(1e-4);
        let dn2 = d * n.2;
        let const_u = (pivot_x - bx as f32) - 0.5 - eu.2 * d * inv_s;
        let const_v = (pivot_y - by as f32) - 0.5 - ev.2 * d * inv_s;

        for dy in 0..(dst_h as i32) {
            let sy_scr = (dst_y0 + dy) as f32 + 0.5 - pivot_y;
            for dx in 0..(dst_w as i32) {
                let sx_scr = (dst_x0 + dx) as f32 + 0.5 - pivot_x;
                let denom = sx_scr * n.0 + sy_scr * n.1 + dn2;
                if denom.abs() <= 1e-5 {
                    continue;
                }
                let t = dn2 / denom;
                if t <= 0.05 {
                    continue;
                }
                let num_u = sx_scr * eu.0 * inv_s + sy_scr * eu.1 * inv_s + eu.2 * d * inv_s;
                let num_v = sx_scr * ev.0 * inv_s + sy_scr * ev.1 * inv_s + ev.2 * d * inv_s;
                let fx = t * num_u + const_u;
                let fy = t * num_v + const_v;
                if fx < -1.0 || fy < -1.0 || fx >= sw as f32 || fy >= sh as f32 {
                    continue;
                }
                let x_lo = ((fx + 2.0) as i32) - 2;
                let y_lo = ((fy + 2.0) as i32) - 2;
                let wx_i = (((fx - x_lo as f32) * 256.0) as i32).clamp(0, 255) as u32;
                let wy_i = (((fy - y_lo as f32) * 256.0) as i32).clamp(0, 255) as u32;
                let (wx0, wy0) = (256 - wx_i, 256 - wy_i);
                let (w00, w10, w01, w11) = (wx0 * wy0, wx_i * wy0, wx0 * wy_i, wx_i * wy_i);
                let sample = |ix: i32, iy: i32| -> [u32; 4] {
                    if ix < 0 || iy < 0 || ix >= sw || iy >= sh {
                        [0; 4]
                    } else {
                        let o = ((iy as usize) * sw_u + (ix as usize)) * 4;
                        [
                            src_data[o] as u32,
                            src_data[o + 1] as u32,
                            src_data[o + 2] as u32,
                            src_data[o + 3] as u32,
                        ]
                    }
                };
                let (c00, c10, c01, c11) = (
                    sample(x_lo, y_lo),
                    sample(x_lo + 1, y_lo),
                    sample(x_lo, y_lo + 1),
                    sample(x_lo + 1, y_lo + 1),
                );
                let out_idx = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 4;
                for ch in 0..4 {
                    let v = c00[ch] * w00 + c10[ch] * w10 + c01[ch] * w01 + c11[ch] * w11;
                    dst[out_idx + ch] = ((v + 32768) >> 16) as u8;
                }
            }
        }
        Some((dst, dst_w, dst_h, dst_x0, dst_y0))
    }

    #[test]
    fn test_warp_perspective_3d_matches_naive_oracle_front_and_backface() {
        let mut src = Pixmap::new(48, 36).unwrap();
        for y in 0..36usize {
            for x in 0..48usize {
                let o = (y * 48 + x) * 4;
                let a = if (x + y) % 5 == 0 { 180 } else { 255 };
                let r = ((x * 5) as u8).min(a);
                let g = ((y * 7) as u8).min(a);
                let b = (((x ^ y) * 3) as u8).min(a);
                src.data_mut()[o..o + 4].copy_from_slice(&[r, g, b, a]);
            }
        }

        // Cover pure rotate_x (const_denom_row), pure rotate_y, compound angles, negative angles,
        // and backface-visible angles (>90 deg where dn2 < 0).
        let cases = [
            (25.0f32, 0.0f32, 1.0f32, 900.0f32, false),
            (-35.0, 0.0, 1.2, 700.0, false),
            (0.0, 32.0, 1.0, 1000.0, false),
            (18.0, -24.0, 0.9, 1100.0, false),
            (135.0, 20.0, 1.0, 950.0, true),
            (15.0, 145.0, 1.1, 850.0, true),
        ];

        for &(rx, ry, sc, persp, backface) in &cases {
            let (fast_pm, fx0, fy0) = warp_perspective_3d_cropped(
                &src, 100, 80, 124.0, 98.0, sc, rx, ry, persp, backface, 640, 360,
            )
            .unwrap()
            .unwrap();
            let (ref_data, rw, rh, rx0, ry0) = naive_warp_oracle(
                &src, 100, 80, 124.0, 98.0, sc, rx, ry, persp, backface, 640, 360,
            )
            .unwrap();
            assert_eq!(
                (fast_pm.width(), fast_pm.height(), fx0, fy0),
                (rw, rh, rx0, ry0)
            );
            let max_diff = fast_pm
                .data()
                .iter()
                .zip(ref_data.iter())
                .map(|(&a, &b)| a.abs_diff(b))
                .max()
                .unwrap_or(0);
            assert!(
                max_diff <= 1,
                "warp_perspective_3d diverged by {max_diff} for rx={rx}, ry={ry}, backface={backface}"
            );
        }

        // Non-finite parameters must cleanly return None.
        assert!(
            warp_perspective_3d_cropped(
                &src,
                0,
                0,
                24.0,
                18.0,
                f32::NAN,
                10.0,
                10.0,
                800.0,
                false,
                640,
                360
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn test_wave_warp_x_and_non_finite_guard() {
        let mut pm = Pixmap::new(32, 24).unwrap();
        for (i, px) in pm.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[(i * 7) as u8, (i * 13) as u8, (i * 3) as u8, 255]);
        }
        let orig = pm.data().to_vec();
        let bad = WaveWarpSpec {
            axis: WaveAxisSpec::X,
            amplitude: f32::NAN,
            wavelength: 20.0,
            phase: 0.0,
            speed: 1.0,
        };
        apply_wave_warp(&mut pm, 0, 0, &bad, 1.0);
        assert_eq!(pm.data(), orig.as_slice());

        let spec = WaveWarpSpec {
            axis: WaveAxisSpec::X,
            amplitude: 4.25,
            wavelength: 18.0,
            phase: 0.3,
            speed: 2.0,
        };
        apply_wave_warp(&mut pm, 10, 5, &spec, 0.75);
        assert_ne!(pm.data(), orig.as_slice());
    }
}
