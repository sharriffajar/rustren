use tiny_skia::Pixmap;

#[inline]
pub(in crate::renderer) fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

static GRAIN_LUT_256: std::sync::LazyLock<[i8; 256 * 256]> = std::sync::LazyLock::new(|| {
    let mut lut = [0i8; 256 * 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let h = splitmix64((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5_5A5A);
        *slot = (((h & 0xFFFF) as i32 * 254) / 65535 - 127) as i8;
    }
    lut
});

/// Per-column lookup tables for surface effects.
///
/// Every term the per-pixel loop needs depends only on the column offset inside the
/// cropped box (or on the box origin plus a per-frame grain offset), never on the row.
/// Recomputing them for all `w * h` pixels per frame cost ~35 CPU cycles/pixel; building
/// them once per `(w, bx, grain_ox, step_uv)` keeps the arithmetic identical while
/// removing the redundant work. Bounded to one entry, so memory stays flat.
#[derive(Default)]
struct SurfaceXLut {
    key: Option<(usize, i32, i32)>,
    width: usize,
    vx: Vec<f32>,
    txs: Vec<usize>,
    txs_film: Vec<usize>,
}

impl SurfaceXLut {
    fn ensure(&mut self, w: usize, bx: i32, grain_ox: i32) {
        let key = (w, bx, grain_ox);
        if self.key == Some(key) && self.width == w {
            return;
        }
        self.key = Some(key);
        self.width = w;
        self.vx.clear();
        self.txs.clear();
        self.txs_film.clear();
        self.vx.reserve(w);
        self.txs.reserve(w);
        self.txs_film.reserve(w);
        let half_w = (w as f32 * 0.5).max(1.0);
        for x in 0..w {
            let nx = (x as f32 + 0.5 - half_w) / half_w;
            self.vx.push(nx * nx);
            self.txs.push(((bx + x as i32 + grain_ox) & 255) as usize);
            self.txs_film
                .push((((bx + x as i32) >> 1) + grain_ox) as usize & 255);
        }
    }
}

thread_local! {
    static SURFACE_X_LUT: std::cell::RefCell<SurfaceXLut> =
        std::cell::RefCell::new(SurfaceXLut::default());
}

static INV_ALPHA_LUT: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
    let mut lut = [0.0f32; 256];
    for (i, slot) in lut.iter_mut().enumerate().skip(1) {
        *slot = 1.0 / (i as f32);
    }
    lut
});

/// Precomputed `sqrt(luma) * 0.95` for quantized luma in `0..=255`.
static HALFTONE_DOT_R_LUT: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
    let mut lut = [0.0f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = (i as f32 / 255.0).sqrt() * 0.95;
    }
    lut
});

/// 64×64 L1-resident distance table (`sqrt((u - 0.5)^2 + (v - 0.5)^2) * sqrt(2)`) eliminating
/// per-pixel `sqrt()` and wrap branches in the halftone loop.
static HALFTONE_DIST_64X64: std::sync::LazyLock<[f32; 64 * 64]> = std::sync::LazyLock::new(|| {
    let mut lut = [0.0f32; 64 * 64];
    for iu in 0..64 {
        let fx = (iu as f32 + 0.5) * (1.0 / 64.0) - 0.5;
        for iv in 0..64 {
            let fy = (iv as f32 + 0.5) * (1.0 / 64.0) - 0.5;
            lut[(iu << 6) | iv] = (fx * fx + fy * fy).sqrt() * std::f32::consts::SQRT_2;
        }
    }
    lut
});

/// Apply deterministic per-pixel surface effects (vignette, halftone, film grain)
/// strictly within the cropped bounding box `(bx, by, pw, ph)`.
pub(in crate::renderer) fn apply_surface_effects_cropped(
    pm: &mut Pixmap,
    bx: i32,
    by: i32,
    grain: f32,
    grain_mode: crate::schema::GrainMode,
    vignette: f32,
    halftone: f32,
    time_sec: f32,
) {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 || (grain <= 0.0 && vignette <= 0.0 && halftone <= 0.0) {
        return;
    }
    let vig = if vignette.is_finite() {
        vignette.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gr = if grain.is_finite() {
        grain.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let has_ht = halftone.is_finite() && halftone > 0.0;
    let is_film_grain = grain_mode == crate::schema::GrainMode::Film;

    let frame_seed = if is_film_grain {
        // Temporal hold: keep one grain plate for the whole render. After the
        // first frame the plate adds no new entropy, so libx264 only pays for
        // motion; at this amplitude the fixed pattern is imperceptible.
        0
    } else {
        (time_sec * 30.0).round() as i64 as u64
    };
    let frame_hash = splitmix64(frame_seed.wrapping_mul(83_492_791));
    let grain_ox = (frame_hash & 255) as i32;
    let grain_oy = ((frame_hash >> 8) & 255) as i32;
    let lut = &*GRAIN_LUT_256;
    // Film grain uses a softer amplitude so the held plate stays cheap to
    // encode; fine grain keeps the original higher amplitude.
    let grain_amp = if is_film_grain { 26.0 } else { 48.0 };

    let cell = if has_ht {
        if halftone <= 1.0 {
            (halftone * 10.0).max(3.0)
        } else {
            halftone.clamp(2.0, 32.0)
        }
    } else {
        1.0
    };
    let step_uv = 0.707_106_77 / cell;
    let ht_scale = cell * 1.5;

    SURFACE_X_LUT.with(|cell_ref| {
        let mut xlut = cell_ref.borrow_mut();
        xlut.ensure(w, bx, grain_ox);
        let vx: &[f32] = &xlut.vx;
        let txs: &[usize] = &xlut.txs;
        let active_txs: &[usize] = if is_film_grain {
            &xlut.txs_film
        } else {
            &xlut.txs
        };
        let data = pm.data_mut();

        // Pure-integer fast path when only film/fine grain is active.
        if vig <= 0.0 && !has_ht && gr > 0.0 {
            let scale_q8 = (gr * grain_amp * 65536.0 / (127.0 * 255.0)).round() as i32;
            for y in 0..h {
                let gy = if is_film_grain {
                    (by + y as i32) >> 1
                } else {
                    by + y as i32
                };
                let ty = (((gy + grain_oy) & 255) as usize) << 8;
                let grain_row = &lut[ty..ty + 256];
                let row = &mut data[y * w * 4..(y + 1) * w * 4];
                for (px, &tx) in row.as_chunks_mut::<4>().0.iter_mut().zip(active_txs.iter()) {
                    let a = px[3];
                    if a == 0 {
                        continue;
                    }
                    let ai = a as i32;
                    let delta = (grain_row[tx] as i32 * scale_q8 * ai) >> 16;
                    px[0] = (px[0] as i32 + delta).clamp(0, ai) as u8;
                    px[1] = (px[1] as i32 + delta).clamp(0, ai) as u8;
                    px[2] = (px[2] as i32 + delta).clamp(0, ai) as u8;
                }
            }
            return;
        }

        // Fast integer path for vignette (+ optional film/fine grain) without halftone.
        if vig > 0.0 && !has_ht {
            let half_h = (h as f32 * 0.5).max(1.0);
            let scale_q8 = if gr > 0.0 {
                (gr * grain_amp * 65536.0 / (127.0 * 255.0)).round() as i32
            } else {
                0
            };
            let vig_k = vig * 0.375;
            let min_fac_q8 = ((1.0 - vig).max(0.0) * 256.0) as i32;
            if scale_q8 == 0 {
                for y in 0..h {
                    let ny = (y as f32 + 0.5 - half_h) / half_h;
                    let ny_sq = ny * ny;
                    let row = &mut data[y * w * 4..(y + 1) * w * 4];
                    for (px, &vx_val) in row.as_chunks_mut::<4>().0.iter_mut().zip(vx.iter()) {
                        let a = px[3];
                        if a == 0 {
                            continue;
                        }
                        let fac_q8 =
                            (((1.0 - (vx_val + ny_sq) * vig_k) * 256.0) as i32).max(min_fac_q8);
                        px[0] = ((px[0] as i32 * fac_q8) >> 8) as u8;
                        px[1] = ((px[1] as i32 * fac_q8) >> 8) as u8;
                        px[2] = ((px[2] as i32 * fac_q8) >> 8) as u8;
                    }
                }
            } else {
                for y in 0..h {
                    let ny = (y as f32 + 0.5 - half_h) / half_h;
                    let ny_sq = ny * ny;
                    let gy = if is_film_grain {
                        (by + y as i32) >> 1
                    } else {
                        by + y as i32
                    };
                    let ty = (((gy + grain_oy) & 255) as usize) << 8;
                    let grain_row = &lut[ty..ty + 256];
                    let row = &mut data[y * w * 4..(y + 1) * w * 4];
                    for ((px, &vx_val), &tx) in row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(vx.iter())
                        .zip(active_txs.iter())
                    {
                        let a = px[3];
                        if a == 0 {
                            continue;
                        }
                        let fac_q8 =
                            (((1.0 - (vx_val + ny_sq) * vig_k) * 256.0) as i32).max(min_fac_q8);
                        let ai = a as i32;
                        let delta = (grain_row[tx] as i32 * scale_q8 * ai) >> 16;
                        px[0] = (((px[0] as i32 * fac_q8) >> 8) + delta).clamp(0, ai) as u8;
                        px[1] = (((px[1] as i32 * fac_q8) >> 8) + delta).clamp(0, ai) as u8;
                        px[2] = (((px[2] as i32 * fac_q8) >> 8) + delta).clamp(0, ai) as u8;
                    }
                }
            }
            return;
        }

        // Halftone (+ optional vignette + optional grain) fast path:
        // 0.32 wrapping fixed-point UV stepping + 64×64 L1 distance LUT eliminates
        // per-pixel `sqrt()` and wrap branches; integer luma fast-path handles opaque pixels.
        let half_h = (h as f32 * 0.5).max(1.0);
        let wx0 = bx as f32 + 0.5;
        let gr_amp = gr * (grain_amp / (127.0 * 255.0));
        let gr_amp_255 = gr_amp * 255.0;
        let has_vig = vig > 0.0;
        let has_gr = gr > 0.0;
        let vig_k = vig * 0.375;
        let min_fac = (1.0 - vig).max(0.0);
        let inv_a_lut = &*INV_ALPHA_LUT;
        let dot_r_lut = &*HALFTONE_DOT_R_LUT;
        let dist_lut = &*HALFTONE_DIST_64X64;
        let step_fp = ((step_uv as f64) * 4_294_967_296.0).round() as u32;

        for y in 0..h {
            let ny = (y as f32 + 0.5 - half_h) / half_h;
            let ny_sq = ny * ny;
            let wyf = (by + y as i32) as f32 + 0.5;
            let mut u_fp =
                (((wx0 + wyf) * step_uv).rem_euclid(1.0) as f64 * 4_294_967_296.0) as u32;
            let mut v_fp =
                (((wyf - wx0) * step_uv).rem_euclid(1.0) as f64 * 4_294_967_296.0) as u32;
            let ty = (((by + y as i32 + grain_oy) & 255) as usize) << 8;
            let grain_row = &lut[ty..ty + 256];
            let row = &mut data[y * w * 4..(y + 1) * w * 4];
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let dist_idx = (((u_fp >> 26) << 6) | (v_fp >> 26)) as usize;
                u_fp = u_fp.wrapping_add(step_fp);
                v_fp = v_fp.wrapping_sub(step_fp);

                let a = px[3];
                if a == 0 {
                    continue;
                }
                let dist = dist_lut[dist_idx];

                if a == 255 {
                    let mut r = px[0] as f32;
                    let mut g = px[1] as f32;
                    let mut b = px[2] as f32;
                    if has_vig {
                        let factor = (1.0 - (vx[x] + ny_sq) * vig_k).max(min_fac);
                        r *= factor;
                        g *= factor;
                        b *= factor;
                    }
                    let luma_idx = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 255.0) as usize;
                    let cov = ((dot_r_lut[luma_idx] - dist) * ht_scale + 0.5).clamp(0.15, 1.0);
                    r *= cov;
                    g *= cov;
                    b *= cov;
                    if has_gr {
                        let delta = (grain_row[txs[x]] as f32) * gr_amp_255;
                        r = (r + delta).clamp(0.0, 255.0);
                        g = (g + delta).clamp(0.0, 255.0);
                        b = (b + delta).clamp(0.0, 255.0);
                    }
                    px[0] = (r + 0.5).min(255.0) as u8;
                    px[1] = (g + 0.5).min(255.0) as u8;
                    px[2] = (b + 0.5).min(255.0) as u8;
                } else {
                    let af = a as f32;
                    let mut r = px[0] as f32;
                    let mut g = px[1] as f32;
                    let mut b = px[2] as f32;
                    if has_vig {
                        let factor = (1.0 - (vx[x] + ny_sq) * vig_k).max(min_fac);
                        r *= factor;
                        g *= factor;
                        b *= factor;
                    }
                    let luma_idx = ((0.299 * r + 0.587 * g + 0.114 * b)
                        * inv_a_lut[a as usize]
                        * 255.0)
                        .clamp(0.0, 255.0) as usize;
                    let cov = ((dot_r_lut[luma_idx] - dist) * ht_scale + 0.5).clamp(0.15, 1.0);
                    r *= cov;
                    g *= cov;
                    b *= cov;
                    if has_gr {
                        let delta = (grain_row[txs[x]] as f32) * gr_amp * af;
                        r = (r + delta).clamp(0.0, af);
                        g = (g + delta).clamp(0.0, af);
                        b = (b + delta).clamp(0.0, af);
                    }
                    px[0] = (r + 0.5).min(af) as u8;
                    px[1] = (g + 0.5).min(af) as u8;
                    px[2] = (b + 0.5).min(af) as u8;
                }
            }
        }
    });
}
