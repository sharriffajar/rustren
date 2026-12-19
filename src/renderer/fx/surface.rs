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
        self.vx.reserve(w);
        self.txs.reserve(w);
        let half_w = (w as f32 * 0.5).max(1.0);
        for x in 0..w {
            let nx = (x as f32 + 0.5 - half_w) / half_w;
            self.vx.push(nx * nx);
            self.txs.push(((bx + x as i32 + grain_ox) & 255) as usize);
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
        let data = pm.data_mut();

        // Pure-integer fast path when only film grain is active.
        if vig <= 0.0 && !has_ht && gr > 0.0 {
            let scale_q8 = (gr * grain_amp * 65536.0 / (127.0 * 255.0)).round() as i32;
            for y in 0..h {
                let gy = if is_film_grain {
                    (by + y as i32) >> 1
                } else {
                    by + y as i32
                };
                let ty = (((gy + grain_oy) & 255) as usize) << 8;
                let row = &mut data[y * w * 4..(y + 1) * w * 4];
                for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let a = px[3];
                    if a == 0 {
                        continue;
                    }
                    let tx = if is_film_grain {
                        (((bx + x as i32) >> 1) + grain_ox) as usize & 255
                    } else {
                        txs[x]
                    };
                    let delta = (lut[ty | tx] as i32 * scale_q8 * (a as i32)) >> 16;
                    let ai = a as i32;
                    px[0] = (px[0] as i32 + delta).clamp(0, ai) as u8;
                    px[1] = (px[1] as i32 + delta).clamp(0, ai) as u8;
                    px[2] = (px[2] as i32 + delta).clamp(0, ai) as u8;
                }
            }
            return;
        }

        // Fast integer path for vignette (+ optional film grain) without halftone.
        if vig > 0.0 && !has_ht {
            let half_h = (h as f32 * 0.5).max(1.0);
            let scale_q8 = if gr > 0.0 {
                (gr * grain_amp * 65536.0 / (127.0 * 255.0)).round() as i32
            } else {
                0
            };
            let vig_k = vig * 0.375;
            for y in 0..h {
                let ny = (y as f32 + 0.5 - half_h) / half_h;
                let ny_sq = ny * ny;
                let gy = if is_film_grain {
                    (by + y as i32) >> 1
                } else {
                    by + y as i32
                };
                let ty = (((gy + grain_oy) & 255) as usize) << 8;
                let row = &mut data[y * w * 4..(y + 1) * w * 4];
                for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let a = px[3];
                    if a == 0 {
                        continue;
                    }
                    let fac_q8 =
                        ((1.0 - ((vx[x] + ny_sq) * vig_k).min(vig)).max(0.0) * 256.0) as i32;
                    let delta = if scale_q8 != 0 {
                        let tx = if is_film_grain {
                            (((bx + x as i32) >> 1) + grain_ox) as usize & 255
                        } else {
                            txs[x]
                        };
                        (lut[ty | tx] as i32 * scale_q8 * (a as i32)) >> 16
                    } else {
                        0
                    };
                    let ai = a as i32;
                    px[0] = (((px[0] as i32 * fac_q8) >> 8) + delta).clamp(0, ai) as u8;
                    px[1] = (((px[1] as i32 * fac_q8) >> 8) + delta).clamp(0, ai) as u8;
                    px[2] = (((px[2] as i32 * fac_q8) >> 8) + delta).clamp(0, ai) as u8;
                }
            }
            return;
        }

        // Halftone (+ optional vignette + optional grain) fast path:
        // incremental fractional UV stepping eliminates 2x floor()/px,
        // LUTs eliminate per-pixel float division and luma sqrt().
        let half_h = (h as f32 * 0.5).max(1.0);
        let wx0 = bx as f32 + 0.5;
        let gr_amp = gr * (grain_amp / (127.0 * 255.0));
        let has_vig = vig > 0.0;
        let has_gr = gr > 0.0;
        let vig_k = vig * 0.375;
        let inv_a_lut = &*INV_ALPHA_LUT;
        let dot_r_lut = &*HALFTONE_DOT_R_LUT;

        for y in 0..h {
            let ny = (y as f32 + 0.5 - half_h) / half_h;
            let ny_sq = ny * ny;
            let wyf = (by + y as i32) as f32 + 0.5;
            let mut u = ((wx0 + wyf) * step_uv).rem_euclid(1.0);
            let mut v = ((wyf - wx0) * step_uv).rem_euclid(1.0);
            let ty = (((by + y as i32 + grain_oy) & 255) as usize) << 8;
            let row = &mut data[y * w * 4..(y + 1) * w * 4];
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let fx = u - 0.5;
                let fy = v - 0.5;
                u += step_uv;
                if u >= 1.0 {
                    u -= 1.0;
                }
                v -= step_uv;
                if v < 0.0 {
                    v += 1.0;
                }

                let a = px[3];
                if a == 0 {
                    continue;
                }
                let af = a as f32;
                let mut r = px[0] as f32;
                let mut g = px[1] as f32;
                let mut b = px[2] as f32;

                if has_vig {
                    let factor = (1.0 - ((vx[x] + ny_sq) * vig_k).min(vig)).max(0.0);
                    r *= factor;
                    g *= factor;
                    b *= factor;
                }

                let dist = (fx * fx + fy * fy).sqrt() * std::f32::consts::SQRT_2;
                let luma_idx = ((0.299 * r + 0.587 * g + 0.114 * b) * inv_a_lut[a as usize] * 255.0)
                    .clamp(0.0, 255.0) as usize;
                let dot_r = dot_r_lut[luma_idx];
                let cov = ((dot_r - dist) * ht_scale + 0.5).clamp(0.15, 1.0);
                r *= cov;
                g *= cov;
                b *= cov;

                if has_gr {
                    let delta = (lut[ty | txs[x]] as f32) * gr_amp * af;
                    r = (r + delta).clamp(0.0, af);
                    g = (g + delta).clamp(0.0, af);
                    b = (b + delta).clamp(0.0, af);
                }

                px[0] = (r + 0.5).min(af) as u8;
                px[1] = (g + 0.5).min(af) as u8;
                px[2] = (b + 0.5).min(af) as u8;
            }
        }
    });
}
