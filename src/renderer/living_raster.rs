use std::cell::RefCell;

use image::RgbaImage;
use tiny_skia::{Pixmap, PremultipliedColorU8};

use crate::schema::{RelightSpec, UvWarpSpec};

thread_local! {
    /// Per-thread reusable scratch buffer for UV warp source copy (avoids per-frame multi-MB allocs).
    static UV_WARP_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Per-thread reusable x-lookup tables to avoid per-frame small Vec allocations.
    static X_INDEX_BUF_A: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static X_INDEX_BUF_B: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static WX_WAVE_BUF: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

/// Fast tight bounding box of non-transparent pixels in a Pixmap: `(min_x, min_y, max_x, max_y)` inclusive.
pub(crate) fn find_alpha_bounds(pm: &Pixmap) -> Option<(usize, usize, usize, usize)> {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let data = pm.data();
    let (_, pixels, _) = unsafe { data.align_to::<u32>() };
    if pixels.len() != w * h {
        return Some((0, 0, w - 1, h - 1));
    }

    let mut min_y = h;
    let mut max_y = 0usize;
    let mut min_x = w;
    let mut max_x = 0usize;

    for y in 0..h {
        let row = &pixels[y * w..(y + 1) * w];
        let mut first = None;
        for (x, &px) in row.iter().enumerate() {
            if px != 0 {
                first = Some(x);
                break;
            }
        }
        let Some(fx) = first else {
            continue;
        };
        if y < min_y {
            min_y = y;
        }
        max_y = y;
        if fx < min_x {
            min_x = fx;
        }
        let mut lx = fx;
        for x in (fx.max(max_x)..w).rev() {
            if row[x] != 0 {
                lx = x;
                break;
            }
        }
        if lx > max_x {
            max_x = lx;
        }
    }

    if min_y <= max_y && min_x <= max_x {
        Some((min_x, min_y, max_x, max_y))
    } else {
        None
    }
}

#[inline(always)]
fn lerp_rgba_2tap_u32(p0: u32, p1: u32, inv_fx: u32, fx: u32) -> u32 {
    if p0 == p1 {
        return p0;
    }
    // Packed 2-channel SWAR: each 16-bit lane holds max 255*256 + 128 = 65408 < 65536 (exact, zero overflow).
    let rb = (((p0 & 0x00FF_00FF) * inv_fx + (p1 & 0x00FF_00FF) * fx + 0x0080_0080) >> 8)
        & 0x00FF_00FF;
    let ga = (((p0 >> 8) & 0x00FF_00FF) * inv_fx
        + ((p1 >> 8) & 0x00FF_00FF) * fx
        + 0x0080_0080)
        & 0xFF00_FF00;
    rb | ga
}

#[inline(always)]
fn lerp_rgba_4tap_u32(
    p00: u32,
    p10: u32,
    p01: u32,
    p11: u32,
    w00: u32,
    w10: u32,
    w01: u32,
    w11: u32,
) -> u32 {
    if p00 == p10 && p00 == p01 && p00 == p11 {
        return p00;
    }
    // Packed 2-channel u64 SWAR: each 32-bit half holds max 255*65536 + 32768 < 2^24 (bit-exact, zero overflow).
    let w00 = w00 as u64;
    let w10 = w10 as u64;
    let w01 = w01 as u64;
    let w11 = w11 as u64;
    let rb = ((((p00 & 0xFF) as u64) | ((((p00 >> 16) & 0xFF) as u64) << 32)) * w00
        + (((p10 & 0xFF) as u64) | ((((p10 >> 16) & 0xFF) as u64) << 32)) * w10
        + (((p01 & 0xFF) as u64) | ((((p01 >> 16) & 0xFF) as u64) << 32)) * w01
        + (((p11 & 0xFF) as u64) | ((((p11 >> 16) & 0xFF) as u64) << 32)) * w11
        + 0x0000_8000_0000_8000)
        >> 16;
    let ga = (((((p00 >> 8) & 0xFF) as u64) | (((p00 >> 24) as u64) << 32)) * w00
        + ((((p10 >> 8) & 0xFF) as u64) | (((p10 >> 24) as u64) << 32)) * w10
        + ((((p01 >> 8) & 0xFF) as u64) | (((p01 >> 24) as u64) << 32)) * w01
        + ((((p11 >> 8) & 0xFF) as u64) | (((p11 >> 24) as u64) << 32)) * w11
        + 0x0000_8000_0000_8000)
        >> 16;
    let r = (rb & 0xFF) as u32;
    let b = ((rb >> 32) & 0xFF) as u32;
    let g = (ga & 0xFF) as u32;
    let a = ((ga >> 32) & 0xFF) as u32;
    r | (g << 8) | (b << 16) | (a << 24)
}

/// Rigidity-masked procedural UV warp (replaces CPU skeletal mesh rigging for
/// swaying curtains, drifting hair/cloth, rustling foliage, and breathing motion).
///
/// `mask` is an optional 1-channel weight map (sampled from R channel: 0 = pinned, 255 = full motion).
pub fn apply_rigidity_uv_warp(
    pm: &mut Pixmap,
    spec: &UvWarpSpec,
    mask: Option<&RgbaImage>,
    time_sec: f32,
) {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w < 2
        || h < 2
        || !time_sec.is_finite()
        || !spec.amplitude_x.is_finite()
        || !spec.amplitude_y.is_finite()
        || !spec.wavelength.is_finite()
        || !spec.speed.is_finite()
        || !spec.freq.is_finite()
        || !spec.phase.is_finite()
        || (spec.amplitude_x.abs() < 1e-3 && spec.amplitude_y.abs() < 1e-3)
    {
        return;
    }

    let Some((b_x0, b_y0, b_x1, b_y1)) = find_alpha_bounds(pm) else {
        return;
    };

    let pad_x = (spec.amplitude_x.abs().min(w as f32).ceil() as usize).saturating_add(2);
    let pad_y = (spec.amplitude_y.abs().min(h as f32).ceil() as usize).saturating_add(2);
    let x0 = b_x0.saturating_sub(pad_x);
    let y0 = b_y0.saturating_sub(pad_y);
    let x1 = b_x1.saturating_add(pad_x).min(w - 1);
    let y1 = b_y1.saturating_add(pad_y).min(h - 1);

    let wl = spec.wavelength.max(4.0);
    let inv_wl_tau = std::f32::consts::TAU / wl;
    let freq_t = time_sec * spec.speed * std::f32::consts::TAU * spec.freq;
    let wf = (w - 1) as f32;
    let hf = (h - 1) as f32;
    let amp_x = spec.amplitude_x;
    let amp_y = spec.amplitude_y;
    let phase = spec.phase;
    let has_y_warp = amp_y.abs() >= 1e-3;

    // Precompute cos wave table across active columns
    WX_WAVE_BUF.with(|wx_cell| {
        let mut wx_table = wx_cell.borrow_mut();
        if has_y_warp {
            wx_table.resize(w, 0.0);
            for (x, slot) in wx_table.iter_mut().enumerate().take(x1 + 1).skip(x0) {
                *slot = (freq_t + (x as f32) * inv_wl_tau + phase).cos() * amp_y;
            }
        }

        // Precompute mask column byte offsets (R channel of RGBA mask)
        X_INDEX_BUF_A.with(|mx_cell| {
            let mut mx_table = mx_cell.borrow_mut();
            let mask_info = mask.map(|m| {
                let mw = m.width() as usize;
                let mh = m.height() as usize;
                let mw_m1 = mw.saturating_sub(1);
                let mh_m1 = mh.saturating_sub(1);
                mx_table.resize(w, 0);
                let scale_x = mw_m1 as f32 / wf;
                for (x, slot) in mx_table.iter_mut().enumerate().take(x1 + 1).skip(x0) {
                    let mx = ((x as f32) * scale_x).round() as usize;
                    *slot = mx.min(mw_m1) * 4;
                }
                (m.as_raw().as_slice(), mw * 4, mh_m1, mh_m1 as f32 / hf)
            });

            // Copy only the active rows [y0..=y1] into thread-local scratch buffer
            UV_WARP_SCRATCH.with(|scratch_cell| {
                let mut src_buf = scratch_cell.borrow_mut();
                let active_rows = y1 - y0 + 1;
                let needed_px = active_rows * w;
                let needed_bytes = needed_px * 4;
                if src_buf.len() < needed_bytes {
                    src_buf.resize(needed_bytes, 0);
                }
                let src_start = y0 * w * 4;
                src_buf[..needed_bytes]
                    .copy_from_slice(&pm.data()[src_start..src_start + needed_bytes]);
                let (_, src_u32, _) = unsafe { src_buf[..needed_bytes].align_to::<u32>() };
                let (_, dst_u32, _) = unsafe { pm.data_mut().align_to_mut::<u32>() };
                debug_assert_eq!(src_u32.len(), needed_px);
                debug_assert_eq!(dst_u32.len(), w * h);
                let y0_f = y0 as f32;
                let max_local_y = y1 - y0;
                let max_local_y_f = max_local_y as f32;
                let w_m1 = w - 1;
                const INV_255: f32 = 1.0 / 255.0;

                if !has_y_warp {
                    // Fast 1D horizontal-only SWAR linear interpolation path (2 taps instead of 4)
                    for y in y0..=y1 {
                        let yf = y as f32;
                        let wy_amp = (freq_t + yf * inv_wl_tau + phase).sin() * amp_x;
                        if wy_amp.abs() < 1e-3 {
                            continue;
                        }
                        let src_row = &src_u32[(y - y0) * w..(y - y0 + 1) * w];
                        let dst_row = &mut dst_u32[y * w..(y + 1) * w];

                        if let Some((raw, stride, mh_m1, scale_y)) = mask_info {
                            let my = (yf * scale_y).round() as usize;
                            let row_off = my.min(mh_m1) * stride;
                            let mrow = &raw[row_off..row_off + stride];
                            let wy_scaled = wy_amp * INV_255;
                            for x in x0..=x1 {
                                let r_val = mrow[mx_table[x]];
                                if r_val == 0 {
                                    continue;
                                }
                                let su = ((x as f32) + (r_val as f32) * wy_scaled).clamp(0.0, wf);
                                let sx0 = su as usize;
                                let sx1 = (sx0 + 1).min(w_m1);
                                let p0 = src_row[sx0];
                                let p1 = src_row[sx1];
                                if ((p0 | p1) & 0xFF00_0000) == 0 {
                                    dst_row[x] = 0;
                                    continue;
                                }
                                let fx = ((su - sx0 as f32) * 256.0 + 0.5) as u32;
                                dst_row[x] = lerp_rgba_2tap_u32(p0, p1, 256 - fx, fx);
                            }
                        } else {
                            for x in x0..=x1 {
                                let su = ((x as f32) + wy_amp).clamp(0.0, wf);
                                let sx0 = su as usize;
                                let sx1 = (sx0 + 1).min(w_m1);
                                let p0 = src_row[sx0];
                                let p1 = src_row[sx1];
                                if ((p0 | p1) & 0xFF00_0000) == 0 {
                                    dst_row[x] = 0;
                                    continue;
                                }
                                let fx = ((su - sx0 as f32) * 256.0 + 0.5) as u32;
                                dst_row[x] = lerp_rgba_2tap_u32(p0, p1, 256 - fx, fx);
                            }
                        }
                    }
                    return;
                }

                // 2D SWAR fixed-point bilinear path (hoisted mask branch + u32 pixel loads/stores)
                let wx_slice: &[f32] = &wx_table;
                for y in y0..=y1 {
                    let yf = y as f32;
                    let local_yf = (y - y0) as f32;
                    let wy_amp = (freq_t + yf * inv_wl_tau + phase).sin() * amp_x;
                    let dst_row = &mut dst_u32[y * w..(y + 1) * w];

                    if let Some((raw, stride, mh_m1, scale_y)) = mask_info {
                        let my = (yf * scale_y).round() as usize;
                        let row_off = my.min(mh_m1) * stride;
                        let mrow = &raw[row_off..row_off + stride];
                        let mx_slice: &[usize] = &mx_table;
                        for x in x0..=x1 {
                            let r_val = mrow[mx_slice[x]];
                            if r_val == 0 {
                                continue;
                            }
                            let weight = r_val as f32 * INV_255;
                            let su = ((x as f32) + weight * wy_amp).clamp(0.0, wf);
                            let sv_local =
                                (local_yf + weight * wx_slice[x]).clamp(0.0, max_local_y_f);

                            let sx0 = su as usize;
                            let sy0_local = sv_local as usize;
                            let sx1 = (sx0 + 1).min(w_m1);
                            let sy1_local = (sy0_local + 1).min(max_local_y);

                            let r0 = sy0_local * w;
                            let r1 = sy1_local * w;
                            let p00 = src_u32[r0 + sx0];
                            let p10 = src_u32[r0 + sx1];
                            let p01 = src_u32[r1 + sx0];
                            let p11 = src_u32[r1 + sx1];
                            if ((p00 | p10 | p01 | p11) & 0xFF00_0000) == 0 {
                                dst_row[x] = 0;
                                continue;
                            }

                            let fx = ((su - sx0 as f32) * 256.0 + 0.5) as u32;
                            let fy = ((sv_local - sy0_local as f32) * 256.0 + 0.5) as u32;
                            let inv_fx = 256 - fx;
                            let inv_fy = 256 - fy;
                            dst_row[x] = lerp_rgba_4tap_u32(
                                p00,
                                p10,
                                p01,
                                p11,
                                inv_fx * inv_fy,
                                fx * inv_fy,
                                inv_fx * fy,
                                fx * fy,
                            );
                        }
                    } else {
                        for x in x0..=x1 {
                            let su = ((x as f32) + wy_amp).clamp(0.0, wf);
                            let sv_local = (local_yf + wx_slice[x]).clamp(0.0, max_local_y_f);

                            let sx0 = su as usize;
                            let sy0_local = sv_local as usize;
                            let sx1 = (sx0 + 1).min(w_m1);
                            let sy1_local = (sy0_local + 1).min(max_local_y);

                            let r0 = sy0_local * w;
                            let r1 = sy1_local * w;
                            let p00 = src_u32[r0 + sx0];
                            let p10 = src_u32[r0 + sx1];
                            let p01 = src_u32[r1 + sx0];
                            let p11 = src_u32[r1 + sx1];
                            if ((p00 | p10 | p01 | p11) & 0xFF00_0000) == 0 {
                                dst_row[x] = 0;
                                continue;
                            }

                            let fx = ((su - sx0 as f32) * 256.0 + 0.5) as u32;
                            let fy = ((sv_local - sy0_local as f32) * 256.0 + 0.5) as u32;
                            let inv_fx = 256 - fx;
                            let inv_fy = 256 - fy;
                            dst_row[x] = lerp_rgba_4tap_u32(
                                p00,
                                p10,
                                p01,
                                p11,
                                inv_fx * inv_fy,
                                fx * inv_fy,
                                inv_fx * fy,
                                fx * fy,
                            );
                        }
                    }
                }
                let _ = y0_f;
            });
        });
    });
}

fn parse_hex_rgb_f32(hex: &str) -> (f32, f32, f32) {
    if let Some([r, g, b, _]) = crate::animation::parse_rgba_u8(hex) {
        return (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    }
    (1.0, 0.88, 0.67)
}

#[inline(always)]
fn div255_round(v: u32) -> u32 {
    let t = v + 128;
    (t + (t >> 8)) >> 8
}

#[inline(always)]
fn modulate_pixel_no_emit(
    px: PremultipliedColorU8,
    lr_q8: u32,
    lg_q8: u32,
    lb_q8: u32,
) -> PremultipliedColorU8 {
    let a = px.alpha() as u32;
    if a == 0 {
        return px;
    }
    let out_r = ((px.red() as u32 * lr_q8 + 128) >> 8).min(a) as u8;
    let out_g = ((px.green() as u32 * lg_q8 + 128) >> 8).min(a) as u8;
    let out_b = ((px.blue() as u32 * lb_q8 + 128) >> 8).min(a) as u8;
    PremultipliedColorU8::from_rgba(out_r, out_g, out_b, a as u8).unwrap_or(px)
}

#[inline(always)]
fn modulate_pixel_with_emit(
    px: PremultipliedColorU8,
    lr_q8: u32,
    lg_q8: u32,
    lb_q8: u32,
    er_u8: u32,
    eg_u8: u32,
    eb_u8: u32,
) -> PremultipliedColorU8 {
    let a = px.alpha() as u32;
    if a == 0 {
        return px;
    }
    let out_r = (((px.red() as u32 * lr_q8 + 128) >> 8) + div255_round(er_u8 * a)).min(a) as u8;
    let out_g = (((px.green() as u32 * lg_q8 + 128) >> 8) + div255_round(eg_u8 * a)).min(a) as u8;
    let out_b = (((px.blue() as u32 * lb_q8 + 128) >> 8) + div255_round(eb_u8 * a)).min(a) as u8;
    PremultipliedColorU8::from_rgba(out_r, out_g, out_b, a as u8).unwrap_or(px)
}

/// Fast Quake-style single-iteration Newton-Raphson reciprocal square root (~12-bit -> ~23-bit exact).
#[inline(always)]
fn fast_rsqrt(x: f32) -> f32 {
    let half_x = 0.5 * x;
    let y = f32::from_bits(0x5f37_5a86u32.wrapping_sub(x.to_bits() >> 1));
    let y = y * (1.5 - half_x * y * y);
    y * (1.5 - half_x * y * y)
}

/// Half-res 2D normal & emission relighting pass.
///
/// Evaluates smooth lighting (`ambient + sum_i max(0, dot(N, L_i)) * atten * intensity * flicker`)
/// on a 2x2 half-resolution grid (matching half-res normal maps) while modulating full-resolution
/// premultiplied RGBA pixels so edges and alpha remain crisp at ~4x lower CPU cost.
pub fn apply_2d_normal_relight(
    pm: &mut Pixmap,
    spec: &RelightSpec,
    normal_map: Option<&RgbaImage>,
    emission_map: Option<&RgbaImage>,
    time_sec: f32,
) {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 || !time_sec.is_finite() || !spec.ambient.is_finite() {
        return;
    }

    let Some((x0, y0, x1, y1)) = find_alpha_bounds(pm) else {
        return;
    };

    struct EvalLight {
        lx: f32,
        ly: f32,
        lz: f32,
        lz_sq: f32,
        r: f32,
        g: f32,
        b: f32,
        inv_radius_sq: f32,
    }

    let lights: Vec<EvalLight> = spec
        .lights
        .iter()
        .filter(|l| {
            l.x.is_finite()
                && l.y.is_finite()
                && l.z.is_finite()
                && l.radius.is_finite()
                && l.intensity.is_finite()
                && l.flicker_amp.is_finite()
                && l.flicker_freq.is_finite()
        })
        .map(|l| {
            let (r, g, b) = parse_hex_rgb_f32(&l.color);
            let flicker = if l.flicker_amp > 0.0 && l.flicker_freq > 0.0 {
                let s1 = (time_sec * l.flicker_freq * std::f32::consts::TAU).sin();
                let s2 = (time_sec * l.flicker_freq * 2.37 * std::f32::consts::TAU).cos();
                (1.0 + l.flicker_amp * (0.65 * s1 + 0.35 * s2)).max(0.05)
            } else {
                1.0
            };
            let rad = l.radius.max(0.05);
            let lz = l.z.max(0.05);
            let intensity = l.intensity.max(0.0) * flicker;
            EvalLight {
                lx: l.x,
                ly: l.y,
                lz,
                lz_sq: lz * lz,
                r: r * intensity,
                g: g * intensity,
                b: b * intensity,
                inv_radius_sq: 1.0 / (rad * rad),
            }
        })
        .collect();

    let ambient = spec.ambient.clamp(0.0, 2.0);
    let inv_wf = 1.0 / (w.max(2) - 1) as f32;
    let inv_hf = 1.0 / (h.max(2) - 1) as f32;
    const INV_127_5: f32 = 1.0 / 127.5;

    X_INDEX_BUF_A.with(|nm_x_cell| {
        let mut nm_x = nm_x_cell.borrow_mut();
        let nm_info = normal_map.map(|nm| {
            let nw = nm.width() as usize;
            let nh = nm.height() as usize;
            let nw_m1 = nw.saturating_sub(1);
            let nh_m1 = nh.saturating_sub(1);
            nm_x.resize(w, 0);
            let sx = nw_m1 as f32 * inv_wf;
            for x in x0..=x1 {
                nm_x[x] = ((x as f32) * sx).round().min(nw_m1 as f32) as usize * 4;
            }
            (nm.as_raw().as_slice(), nw * 4, nh_m1, nh_m1 as f32 * inv_hf)
        });

        X_INDEX_BUF_B.with(|em_x_cell| {
            let mut em_x = em_x_cell.borrow_mut();
            let em_info = emission_map.map(|em| {
                let ew = em.width() as usize;
                let eh = em.height() as usize;
                let ew_m1 = ew.saturating_sub(1);
                let eh_m1 = eh.saturating_sub(1);
                em_x.resize(w, 0);
                let sx = ew_m1 as f32 * inv_wf;
                for x in x0..=x1 {
                    em_x[x] = ((x as f32) * sx).round().min(ew_m1 as f32) as usize * 4;
                }
                (em.as_raw().as_slice(), ew * 4, eh_m1, eh_m1 as f32 * inv_hf)
            });

            let pixels = pm.pixels_mut();
            let mut row_lights: Vec<(f32, f32, f32, f32, f32, f32, f32, f32)> =
                Vec::with_capacity(lights.len());

            // Process in 2x2 tiles for ~4x fewer sqrt/div lighting evaluations while keeping full-res albedo/alpha
            let mut y = y0;
            while y <= y1 {
                let has_y1 = y < y1;
                let y_sample = if has_y1 { y as f32 + 0.5 } else { y as f32 };
                let ny_uv = y_sample * inv_hf;

                // Hoist row-invariant light terms (dy, dy^2, dy^2 + lz^2) out of the inner x loop
                row_lights.clear();
                for light in &lights {
                    let dy = light.ly - ny_uv;
                    let dy_sq = dy * dy;
                    row_lights.push((
                        light.lx,
                        dy,
                        light.lz,
                        dy_sq + light.lz_sq,
                        1.0 + dy_sq * light.inv_radius_sq,
                        light.inv_radius_sq,
                        light.r,
                        light.g,
                    ));
                }

                let nm_row = nm_info.map(|(raw, stride, nh_m1, sy)| {
                    let my = (y_sample * sy).round().min(nh_m1 as f32) as usize;
                    let off = my * stride;
                    &raw[off..off + stride]
                });
                let em_row = em_info.map(|(raw, stride, eh_m1, sy)| {
                    let my = (y_sample * sy).round().min(eh_m1 as f32) as usize;
                    let off = my * stride;
                    &raw[off..off + stride]
                });

                let row0 = y * w;
                let row1 = if has_y1 { (y + 1) * w } else { row0 };

                let mut x = x0;
                while x <= x1 {
                    let has_x1 = x < x1;
                    let idx00 = row0 + x;
                    let p00 = pixels[idx00];
                    let p10 = if has_x1 {
                        pixels[idx00 + 1]
                    } else {
                        PremultipliedColorU8::TRANSPARENT
                    };
                    let p01 = if has_y1 {
                        pixels[row1 + x]
                    } else {
                        PremultipliedColorU8::TRANSPARENT
                    };
                    let p11 = if has_x1 && has_y1 {
                        pixels[row1 + x + 1]
                    } else {
                        PremultipliedColorU8::TRANSPARENT
                    };

                    if (p00.alpha() | p10.alpha() | p01.alpha() | p11.alpha()) == 0 {
                        x += 2;
                        continue;
                    }

                    let nx_uv = (if has_x1 { x as f32 + 0.5 } else { x as f32 }) * inv_wf;

                    let mut lr = ambient;
                    let mut lg = ambient;
                    let mut lb = ambient;

                    if !lights.is_empty() {
                        if let Some(nrow) = nm_row {
                            let off = nm_x[x];
                            let x_n = nrow[off] as f32 * INV_127_5 - 1.0;
                            let y_n = nrow[off + 1] as f32 * INV_127_5 - 1.0;
                            let z_n = (nrow[off + 2] as f32 * INV_127_5 - 1.0).max(0.1);
                            let inv_n = fast_rsqrt((x_n * x_n + y_n * y_n + z_n * z_n).max(1e-8));
                            let nx = x_n * inv_n;
                            let ny = y_n * inv_n;
                            let nz = z_n * inv_n;

                            for (idx_l, &(lx, dy, lz, dy2_lz2, base_atten, inv_r2, r_l, g_l)) in
                                row_lights.iter().enumerate()
                            {
                                let dx = lx - nx_uv;
                                let dot_raw = nx * dx + ny * dy + nz * lz;
                                if dot_raw > 0.0 {
                                    let dx2 = dx * dx;
                                    let inv_len = fast_rsqrt((dx2 + dy2_lz2).max(1e-8));
                                    let contrib =
                                        (dot_raw * inv_len) / (base_atten + dx2 * inv_r2);
                                    lr += r_l * contrib;
                                    lg += g_l * contrib;
                                    lb += lights[idx_l].b * contrib;
                                }
                            }
                        } else {
                            // Flat normal (0, 0, 1): skip normal decoding and normalization
                            for (idx_l, &(lx, _dy, lz, dy2_lz2, base_atten, inv_r2, r_l, g_l)) in
                                row_lights.iter().enumerate()
                            {
                                let dx = lx - nx_uv;
                                let dx2 = dx * dx;
                                let inv_len = fast_rsqrt((dx2 + dy2_lz2).max(1e-8));
                                let contrib = (lz * inv_len) / (base_atten + dx2 * inv_r2);
                                lr += r_l * contrib;
                                lg += g_l * contrib;
                                lb += lights[idx_l].b * contrib;
                            }
                        }
                    }

                    let lr_q8 = (lr.clamp(0.0, 16.0) * 256.0 + 0.5) as u32;
                    let lg_q8 = (lg.clamp(0.0, 16.0) * 256.0 + 0.5) as u32;
                    let lb_q8 = (lb.clamp(0.0, 16.0) * 256.0 + 0.5) as u32;

                    let (er, eg, eb) = if let Some(erow) = em_row {
                        let off = em_x[x];
                        (erow[off] as u32, erow[off + 1] as u32, erow[off + 2] as u32)
                    } else {
                        (0, 0, 0)
                    };

                    if (er | eg | eb) == 0 {
                        if p00.alpha() != 0 {
                            pixels[idx00] = modulate_pixel_no_emit(p00, lr_q8, lg_q8, lb_q8);
                        }
                        if has_x1 && p10.alpha() != 0 {
                            pixels[idx00 + 1] = modulate_pixel_no_emit(p10, lr_q8, lg_q8, lb_q8);
                        }
                        if has_y1 && p01.alpha() != 0 {
                            pixels[row1 + x] = modulate_pixel_no_emit(p01, lr_q8, lg_q8, lb_q8);
                        }
                        if has_x1 && has_y1 && p11.alpha() != 0 {
                            pixels[row1 + x + 1] = modulate_pixel_no_emit(p11, lr_q8, lg_q8, lb_q8);
                        }
                    } else {
                        if p00.alpha() != 0 {
                            pixels[idx00] =
                                modulate_pixel_with_emit(p00, lr_q8, lg_q8, lb_q8, er, eg, eb);
                        }
                        if has_x1 && p10.alpha() != 0 {
                            pixels[idx00 + 1] =
                                modulate_pixel_with_emit(p10, lr_q8, lg_q8, lb_q8, er, eg, eb);
                        }
                        if has_y1 && p01.alpha() != 0 {
                            pixels[row1 + x] =
                                modulate_pixel_with_emit(p01, lr_q8, lg_q8, lb_q8, er, eg, eb);
                        }
                        if has_x1 && has_y1 && p11.alpha() != 0 {
                            pixels[row1 + x + 1] =
                                modulate_pixel_with_emit(p11, lr_q8, lg_q8, lb_q8, er, eg, eb);
                        }
                    }

                    x += 2;
                }
                y += 2;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Light2DSpec;

    #[test]
    fn test_uv_warp_and_relight_guard_non_finite_and_preserve_premul_invariant() {
        let mut pm = Pixmap::new(32, 32).unwrap();
        for p in pm.pixels_mut() {
            *p = PremultipliedColorU8::from_rgba(120, 80, 40, 200).unwrap();
        }
        let orig = pm.data().to_vec();

        // Non-finite UV warp parameters must no-op cleanly without panic or corruption.
        let bad_uv = UvWarpSpec {
            mask_src: None,
            amplitude_x: f32::INFINITY,
            amplitude_y: f32::NAN,
            freq: 1.0,
            wavelength: 32.0,
            phase: 0.0,
            speed: 1.0,
        };
        apply_rigidity_uv_warp(&mut pm, &bad_uv, None, 0.5);
        assert_eq!(pm.data(), orig.as_slice());

        // Relight with both valid and non-finite lights must preserve premultiplied invariant (r,g,b <= a).
        let relight = RelightSpec {
            normal_src: None,
            emission_src: None,
            ambient: 0.4,
            lights: vec![
                Light2DSpec {
                    x: f32::NAN,
                    y: 0.5,
                    z: 0.3,
                    color: "#FFFFFF".to_string(),
                    intensity: 2.0,
                    radius: 0.5,
                    flicker_amp: 0.0,
                    flicker_freq: 0.0,
                },
                Light2DSpec {
                    x: 0.5,
                    y: 0.5,
                    z: 0.25,
                    color: "#FFE0AA".to_string(),
                    intensity: 3.0,
                    radius: 0.6,
                    flicker_amp: 0.1,
                    flicker_freq: 2.0,
                },
            ],
        };
        apply_2d_normal_relight(&mut pm, &relight, None, None, 1.0);
        for px in pm.pixels() {
            assert!(px.red() <= px.alpha());
            assert!(px.green() <= px.alpha());
            assert!(px.blue() <= px.alpha());
        }
    }
}
