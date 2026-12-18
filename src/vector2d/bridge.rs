//! Clipen-Pipe evaluation + analytical raster bridge for `vector2d` layers.

use clipen_dsl::{EvalOptions, eval_script_with_vars};
use clipen_render::render_document;
use clipen_scene::Document;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Vector2dOptions {
    pub width: u32,
    pub height: u32,
    pub transparent: bool,
    pub strict: bool,
    pub vars: BTreeMap<String, f64>,
}

impl Default for Vector2dOptions {
    fn default() -> Self {
        Self {
            width: 640,
            height: 360,
            transparent: true,
            strict: false,
            vars: BTreeMap::new(),
        }
    }
}

pub struct Vector2dFrame {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

/// Evaluate a Clipen-Pipe script with `vars` injected into Clipen's evaluator environment and
/// rasterize the resulting document to straight-alpha RGBA8.
pub fn render(script: &str, opts: &Vector2dOptions) -> Result<Vector2dFrame, String> {
    let base = Document::default();
    let mut doc = eval_script_with_vars(
        script,
        &base,
        EvalOptions {
            strict: opts.strict,
        },
        &opts.vars,
    )
    .map_err(|e| format!("vector2d Clipen error: {e}"))?;
    if opts.transparent {
        doc.artboard.background = None;
    }
    let img = render_document(&doc, opts.width.max(1), opts.height.max(1));
    Ok(Vector2dFrame {
        width: img.width,
        height: img.height,
        rgba8: img.pixels,
    })
}

/// Bilinear RGBA8 upscale used for draft-mode vector2d compositing (0.5x raster -> full layer size).
pub fn upscale_rgba_bilinear(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src.len() != (sw as usize * sh as usize * 4) {
        return vec![0; (dw as usize * dh as usize * 4).max(4)];
    }
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw as usize * dh as usize * 4];
    let sx_scale = sw as f64 / dw as f64;
    let sy_scale = sh as f64 / dh as f64;
    for y in 0..dh as usize {
        let fy = ((y as f64 + 0.5) * sy_scale - 0.5).clamp(0.0, (sh - 1) as f64);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(sh as usize - 1);
        let wy = fy - y0 as f64;
        for x in 0..dw as usize {
            let fx = ((x as f64 + 0.5) * sx_scale - 0.5).clamp(0.0, (sw - 1) as f64);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(sw as usize - 1);
            let wx = fx - x0 as f64;
            let p00 = (y0 * sw as usize + x0) * 4;
            let p10 = (y0 * sw as usize + x1) * 4;
            let p01 = (y1 * sw as usize + x0) * 4;
            let p11 = (y1 * sw as usize + x1) * 4;
            let o = (y * dw as usize + x) * 4;
            for c in 0..4 {
                let top = f64::from(src[p00 + c]) * (1.0 - wx) + f64::from(src[p10 + c]) * wx;
                let bot = f64::from(src[p01 + c]) * (1.0 - wx) + f64::from(src[p11 + c]) * wx;
                out[o + c] = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(w: u32, h: u32, transparent: bool) -> Vector2dOptions {
        Vector2dOptions {
            width: w,
            height: h,
            transparent,
            strict: false,
            vars: BTreeMap::new(),
        }
    }

    fn pixel(frame: &Vector2dFrame, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * frame.width + x) * 4) as usize;
        [frame.rgba8[i], frame.rgba8[i + 1], frame.rgba8[i + 2], frame.rgba8[i + 3]]
    }

    #[test]
    fn evaluates_script_and_preserves_transparent_rgba() {
        let script = r##"artboard(w=100, h=80, bg="#112233"); flag = rect(50, 36, at=(25, 22)) | fill("#ff8800");"##;
        let frame = render(script, &opts(100, 80, true)).unwrap();
        assert_eq!(frame.rgba8.len(), 100 * 80 * 4);
        assert_eq!(pixel(&frame, 0, 0)[3], 0, "forced transparent background expected");
        let center = pixel(&frame, 50, 40);
        assert!(center[3] > 200, "shape should be visible, got {center:?}");
        assert!(center[0] > center[2], "fill color should be orange");

        let opaque = render(script, &opts(100, 80, false)).unwrap();
        assert_eq!(pixel(&opaque, 0, 0), [0x11, 0x22, 0x33, 255]);
    }

    #[test]
    fn injects_t_and_layer_vars_for_animation() {
        let script = r##"artboard(w=120, h=80, bg="#000000"); slab = rect(w, 30, at=(10 + t * 40, 25 + cy)) | fill("#00ff00");"##;
        let mut o = opts(120, 80, true);
        o.vars.insert("w".into(), 30.0);
        o.vars.insert("cy".into(), 0.0);
        o.vars.insert("t".into(), 0.0);
        let a = render(script, &o).unwrap();
        let mut red_a = 0usize;
        for px in a.rgba8.chunks_exact(4) {
            if px[1] > 200 && px[0] < 40 { red_a += 1; }
        }
        o.vars.insert("t".into(), 1.0);
        let b = render(script, &o).unwrap();
        assert_ne!(a.rgba8, b.rgba8, "t variable must move the shape");
        assert!(red_a > 50);

        let up = upscale_rgba_bilinear(&[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255], 2, 2, 4, 4);
        assert_eq!(up.len(), 4 * 4 * 4);
        assert_eq!(&up[0..4], &[255, 0, 0, 255]);
    }
}
