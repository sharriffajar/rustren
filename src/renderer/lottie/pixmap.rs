use std::cell::RefCell;

use tiny_skia::{BlendMode, FilterQuality, Pixmap, PixmapPaint, PremultipliedColorU8, Transform};

thread_local! {
    /// Per-thread reusable zeroed Pixmap pool to avoid repeated 5+ MB heap alloc/zero/free per layer.
    static LOTTIE_SCRATCH_POOL: RefCell<Vec<Pixmap>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn acquire_zeroed_pixmap(w: u32, h: u32) -> Option<Pixmap> {
    let reused = LOTTIE_SCRATCH_POOL.with(|pool| {
        let mut p = pool.borrow_mut();
        p.iter()
            .position(|pm| pm.width() == w && pm.height() == h)
            .map(|pos| p.swap_remove(pos))
    });
    if let Some(pm) = reused {
        return Some(pm);
    }
    Pixmap::new(w, h)
}

fn clear_pixmap_rect(pm: &mut Pixmap, bounds: (u32, u32, u32, u32)) {
    let w = pm.width() as usize;
    let (x0, y0, x1, y1) = (
        bounds.0 as usize,
        bounds.1 as usize,
        bounds.2 as usize,
        bounds.3 as usize,
    );
    let row_bytes = (x1 - x0 + 1) * 4;
    let data = pm.data_mut();
    for y in y0..=y1 {
        let start = (y * w + x0) * 4;
        data[start..start + row_bytes].fill(0);
    }
}

pub(super) fn release_zeroed_pixmap(mut pm: Pixmap, dirty: Option<(u32, u32, u32, u32)>) {
    if let Some(b) = dirty {
        clear_pixmap_rect(&mut pm, b);
    }
    LOTTIE_SCRATCH_POOL.with(|pool| {
        let mut p = pool.borrow_mut();
        if p.len() < 16 {
            p.push(pm);
        }
    });
}

/// Fast tight bounding box of all non-transparent pixels in a Pixmap: `(min_x, min_y, max_x, max_y)` inclusive.
pub(super) fn find_alpha_bounds(pm: &Pixmap) -> Option<(u32, u32, u32, u32)> {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    let data = pm.data();
    let (_, pixels, _) = unsafe { data.align_to::<u32>() };
    if pixels.len() != w * h {
        return Some((
            0,
            0,
            pm.width().saturating_sub(1),
            pm.height().saturating_sub(1),
        ));
    }

    let mut min_y = h;
    let mut max_y = 0usize;
    let mut min_x = w;
    let mut max_x = 0usize;

    for y in 0..h {
        let row = &pixels[y * w..(y + 1) * w];
        // Fast scan for first non-zero pixel in row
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
        // Scan backwards from right edge for last non-zero pixel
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
        Some((min_x as u32, min_y as u32, max_x as u32, max_y as u32))
    } else {
        None
    }
}

fn expand_bounds(bounds: (u32, u32, u32, u32), pad: u32, w: u32, h: u32) -> (u32, u32, u32, u32) {
    (
        bounds.0.saturating_sub(pad),
        bounds.1.saturating_sub(pad),
        (bounds.2 + pad).min(w.saturating_sub(1)),
        (bounds.3 + pad).min(h.saturating_sub(1)),
    )
}

pub(super) fn blur_pixmap_subrect(
    pm: &mut Pixmap,
    bounds: (u32, u32, u32, u32),
    radius: f32,
) -> (u32, u32, u32, u32) {
    let pw = pm.width();
    let ph = pm.height();
    let pad = (radius * 2.0).ceil() as u32 + 2;
    let expanded = expand_bounds(bounds, pad, pw, ph);
    let (x0, y0, x1, y1) = expanded;
    let cw = (x1 - x0 + 1) as usize;
    let ch = (y1 - y0 + 1) as usize;
    let full_w = pw as usize;

    // If cropped rect covers nearly the whole canvas, blur in-place
    if cw * ch * 4 >= (full_w * ph as usize) * 3 {
        super::super::fx::fast_blur_rgba(pm.data_mut(), pw, ph, radius);
        return (0, 0, pw.saturating_sub(1), ph.saturating_sub(1));
    }

    let mut sub = vec![0u8; cw * ch * 4];
    let src = pm.data();
    let row_bytes = cw * 4;
    for row in 0..ch {
        let sy = y0 as usize + row;
        let s_off = (sy * full_w + x0 as usize) * 4;
        let d_off = row * row_bytes;
        sub[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
    }

    super::super::fx::fast_blur_rgba(&mut sub, cw as u32, ch as u32, radius);

    let dst = pm.data_mut();
    for row in 0..ch {
        let sy = y0 as usize + row;
        let d_off = (sy * full_w + x0 as usize) * 4;
        let s_off = row * row_bytes;
        dst[d_off..d_off + row_bytes].copy_from_slice(&sub[s_off..s_off + row_bytes]);
    }
    expanded
}

pub(super) fn blit_subrect(
    dst: &mut Pixmap,
    src: &Pixmap,
    bounds: (u32, u32, u32, u32),
    blend_mode: BlendMode,
) {
    let (x0, y0, x1, y1) = bounds;
    let cw = x1 - x0 + 1;
    let ch = y1 - y0 + 1;

    if blend_mode == BlendMode::SourceOver {
        let w = dst.width() as usize;
        let dst_px = dst.pixels_mut();
        let src_px = src.pixels();
        for y in y0 as usize..=y1 as usize {
            let row_start = y * w;
            for x in x0 as usize..=x1 as usize {
                let idx = row_start + x;
                let s = src_px[idx];
                let sa = s.alpha();
                if sa == 0 {
                    continue;
                }
                if sa == 255 {
                    dst_px[idx] = s;
                    continue;
                }
                let d = dst_px[idx];
                let inv_a = 255 - sa as u16;
                let out_r =
                    (s.red() as u16 + ((d.red() as u16 * inv_a + 127) / 255)).min(255) as u8;
                let out_g =
                    (s.green() as u16 + ((d.green() as u16 * inv_a + 127) / 255)).min(255) as u8;
                let out_b =
                    (s.blue() as u16 + ((d.blue() as u16 * inv_a + 127) / 255)).min(255) as u8;
                let out_a = (sa as u16 + ((d.alpha() as u16 * inv_a + 127) / 255)).min(255) as u8;
                dst_px[idx] = PremultipliedColorU8::from_rgba(
                    out_r.min(out_a),
                    out_g.min(out_a),
                    out_b.min(out_a),
                    out_a,
                )
                .unwrap_or(s);
            }
        }
        return;
    }

    // Non-SourceOver blend mode: copy tight subrect to small Pixmap and use tiny_skia blend
    let Some(mut sub) = Pixmap::new(cw, ch) else {
        return;
    };
    let full_w = src.width() as usize;
    let row_bytes = cw as usize * 4;
    let sdata = src.data();
    let ddata = sub.data_mut();
    for row in 0..ch as usize {
        let sy = y0 as usize + row;
        let s_off = (sy * full_w + x0 as usize) * 4;
        let d_off = row * row_bytes;
        ddata[d_off..d_off + row_bytes].copy_from_slice(&sdata[s_off..s_off + row_bytes]);
    }
    let paint = PixmapPaint {
        opacity: 1.0,
        blend_mode,
        quality: FilterQuality::Nearest,
    };
    dst.draw_pixmap(
        x0 as i32,
        y0 as i32,
        sub.as_ref(),
        &paint,
        Transform::identity(),
        None,
    );
}
