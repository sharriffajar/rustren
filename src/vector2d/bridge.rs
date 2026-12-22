//! Clipen-Pipe evaluation + analytical raster bridge for `vector2d` layers.

#[cfg(test)]
use super::raster::pixmap_to_straight_rgba8;
use super::raster::render_document_pixmap;
use clipen_dsl::{EvalOptions, eval_script_with_vars};
use clipen_scene::Document;
use std::collections::BTreeMap;
use tiny_skia::Pixmap;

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

#[cfg(test)]
pub struct Vector2dFrame {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

/// Evaluate a Clipen-Pipe script with `vars` injected into Clipen's evaluator environment and
/// rasterize the resulting document directly into a premultiplied `tiny-skia` [`Pixmap`].
pub fn render_pixmap(script: &str, opts: &Vector2dOptions) -> Result<Pixmap, String> {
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
    render_document_pixmap(&doc, opts.width.max(1), opts.height.max(1))
}

/// Evaluate a Clipen-Pipe script with `vars` injected into Clipen's evaluator environment and
/// rasterize the resulting document to straight-alpha RGBA8.
#[cfg(test)]
pub fn render(script: &str, opts: &Vector2dOptions) -> Result<Vector2dFrame, String> {
    let pm = render_pixmap(script, opts)?;
    Ok(Vector2dFrame {
        width: pm.width(),
        height: pm.height(),
        rgba8: pixmap_to_straight_rgba8(&pm),
    })
}

/// Bilinear RGBA8 upscale helper kept for regression test coverage of straight-alpha edges.
#[cfg(test)]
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
            let sample = |sx: usize, sy: usize| -> (f64, f64, f64, f64) {
                let idx = (sy * sw as usize + sx) * 4;
                let a = f64::from(src[idx + 3]) / 255.0;
                (
                    f64::from(src[idx]) * a,
                    f64::from(src[idx + 1]) * a,
                    f64::from(src[idx + 2]) * a,
                    a,
                )
            };
            let (r00, g00, b00, a00) = sample(x0, y0);
            let (r10, g10, b10, a10) = sample(x1, y0);
            let (r01, g01, b01, a01) = sample(x0, y1);
            let (r11, g11, b11, a11) = sample(x1, y1);
            let w00 = (1.0 - wx) * (1.0 - wy);
            let w10 = wx * (1.0 - wy);
            let w01 = (1.0 - wx) * wy;
            let w11 = wx * wy;
            let a = a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11;
            let pr = r00 * w00 + r10 * w10 + r01 * w01 + r11 * w11;
            let pg = g00 * w00 + g10 * w10 + g01 * w01 + g11 * w11;
            let pb = b00 * w00 + b10 * w10 + b01 * w01 + b11 * w11;
            let o = (y * dw as usize + x) * 4;
            if a > 1e-9 {
                out[o] = (pr / a).round().clamp(0.0, 255.0) as u8;
                out[o + 1] = (pg / a).round().clamp(0.0, 255.0) as u8;
                out[o + 2] = (pb / a).round().clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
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
        [
            frame.rgba8[i],
            frame.rgba8[i + 1],
            frame.rgba8[i + 2],
            frame.rgba8[i + 3],
        ]
    }

    #[test]
    fn evaluates_script_and_preserves_transparent_rgba() {
        let script = r##"artboard(w=100, h=80, bg="#112233"); flag = rect(50, 36, at=(25, 22)) | fill("#ff8800");"##;
        let frame = render(script, &opts(100, 80, true)).unwrap();
        assert_eq!((frame.width, frame.height), (100, 80));
        assert_eq!(frame.rgba8.len(), 100 * 80 * 4);
        assert_eq!(
            pixel(&frame, 0, 0)[3],
            0,
            "forced transparent background expected"
        );
        let center = pixel(&frame, 50, 40);
        assert!(center[3] > 200, "shape should be visible, got {center:?}");
        assert!(center[0] > center[2], "fill color should be orange");

        let opaque = render(script, &opts(100, 80, false)).unwrap();
        assert_eq!(pixel(&opaque, 0, 0), [0x11, 0x22, 0x33, 255]);
    }

    #[test]
    fn scalar_bindings_and_default_text_outlines_render() {
        let script = r##"artboard(w=160, h=100, bg="#000000"); h0 = 10 + grow * 40; bar = rect(30, h0, at=(15, 85 - h0)) | fill("#00ff00"); label = text("HI", size=24, at=(70, 42)) | fill("#ffffff");"##;
        let mut o = opts(160, 100, true);
        o.vars.insert("grow".into(), 1.0);
        let frame = render(script, &o).unwrap();
        let bar_px = pixel(&frame, 20, 50);
        assert!(
            bar_px[1] > 200 && bar_px[0] < 40,
            "scalar binding bar visible: {bar_px:?}"
        );
        let white = frame
            .rgba8
            .chunks_exact(4)
            .filter(|p| p[3] > 200 && p[0] > 180 && p[1] > 180 && p[2] > 180)
            .count();
        assert!(
            white > 30,
            "default text outlines should be readable white text, got {white} white px"
        );
    }

    #[test]
    fn clipen_arrows_and_default_text_weight_render() {
        let count_white = |frame: &Vector2dFrame| {
            frame
                .rgba8
                .chunks_exact(4)
                .filter(|p| p[3] > 200 && p[0] > 180 && p[1] > 180 && p[2] > 180)
                .count()
        };
        let with_arrow = render(r##"artboard(w=200, h=80, bg="#000000"); label = text("A -> B", size=20, at=(10, 48)) | fill("#ffffff");"##, &opts(200, 80, true)).unwrap();
        let without_arrow = render(r##"artboard(w=200, h=80, bg="#000000"); label = text("A - B", size=20, at=(10, 48)) | fill("#ffffff");"##, &opts(200, 80, true)).unwrap();
        let arrow_px = count_white(&with_arrow);
        let plain_px = count_white(&without_arrow);
        assert!(
            arrow_px > plain_px + 20,
            "Clipen text must draw '<' / '>' arrow glyphs: arrow={arrow_px}, plain={plain_px}"
        );

        let default_weight = render(r##"artboard(w=240, h=60, bg="#000000"); label = text("READABLE", size=14, at=(8, 40)) | fill("#ffffff");"##, &opts(240, 60, true)).unwrap();
        let thin_weight = render(r##"artboard(w=240, h=60, bg="#000000"); label = text("READABLE", size=14, weight=0.5, at=(8, 40)) | fill("#ffffff");"##, &opts(240, 60, true)).unwrap();
        let default_px = count_white(&default_weight);
        let thin_px = count_white(&thin_weight);
        assert!(
            default_px > thin_px * 3 / 2,
            "default Clipen text weight should be solid at small sizes: default={default_px}, thin={thin_px}"
        );
    }

    #[test]
    fn clipen_text_defaults_to_fill_only_without_black_stroke() {
        let script = r##"artboard(w=240, h=120, bg="#F59E0B"); label = text("SLOT 0: KEY A", size=40, at=(12, 80)) | fill("#FFFFFF");"##;
        let frame = render(script, &opts(240, 120, false)).unwrap();
        let mut black = 0usize;
        let mut orange = 0usize;
        let mut white = 0usize;
        for p in frame.rgba8.chunks_exact(4) {
            if p[0] == 0 && p[1] == 0 && p[2] == 0 {
                black += 1;
            }
            if p[0] > 200 && p[1] > 120 && p[1] < 190 && p[2] < 80 {
                orange += 1;
            }
            if p[0] > 240 && p[1] > 240 && p[2] > 240 {
                white += 1;
            }
        }
        assert_eq!(
            black, 0,
            "filled Clipen text must not draw black counters/strokes"
        );
        assert!(
            orange > 1000,
            "orange pill/background should remain visible through glyph counters: {orange}"
        );
        assert!(white > 100, "filled Clipen text should be white: {white}");

        let doc = eval_script_with_vars(
            r##"artboard(w=120, h=100); filled = text("O0", size=20, at=(4, 40)) | fill("#ffffff"); stroked = text("O0", size=20, at=(4, 80), outlines=false) | stroke("#ffffff", width=1);"##,
            &Document::default(),
            EvalOptions { strict: false },
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(doc.shapes.len(), 2);
        assert!(!doc.shapes[0].fill.is_none(), "filled text keeps its fill");
        assert!(
            doc.shapes[0].stroke.is_none(),
            "filled text must not inherit a black stroke"
        );
        assert!(
            doc.shapes[1].fill.is_none(),
            "outline=false stroke text must have fill=none"
        );
        assert!(
            doc.shapes[1].stroke.is_some(),
            "stroke text keeps explicit stroke"
        );
    }

    #[test]
    fn upscale_preserves_color_over_transparent_edges() {
        let src = [255, 255, 255, 255, 0, 0, 0, 0];
        let up = upscale_rgba_bilinear(&src, 2, 1, 4, 1);
        let mid = [up[4], up[5], up[6], up[7]];
        assert!(
            mid[3] > 0 && mid[3] < 255,
            "edge alpha should interpolate: {mid:?}"
        );
        assert!(
            mid[0] > 240 && mid[1] > 240 && mid[2] > 240,
            "straight-alpha upscale must not darken white toward transparent black: {mid:?}"
        );
    }

    #[test]
    fn underscore_helper_masks_do_not_render_as_stray_shapes() {
        let script = r##"artboard(w=100, h=100); _mask = rect(40, 40, at=(10, 10)) | fill("#ff0000"); line = line((0, 30), (100, 30)) | stroke("#ffffff", width=4) | clip(_mask);"##;
        let frame = render(script, &opts(100, 100, true)).unwrap();
        assert_eq!(
            pixel(&frame, 20, 20)[3],
            0,
            "mask helper shape must not be emitted"
        );
        let inside_line = pixel(&frame, 25, 30);
        assert!(
            inside_line[3] > 100 && inside_line[0] > 150,
            "clipped stroke visible inside mask: {inside_line:?}"
        );
        assert_eq!(pixel(&frame, 75, 30)[3], 0, "stroke clipped outside mask");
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
            if px[1] > 200 && px[0] < 40 {
                red_a += 1;
            }
        }
        o.vars.insert("t".into(), 1.0);
        let b = render(script, &o).unwrap();
        assert_ne!(a.rgba8, b.rgba8, "t variable must move the shape");
        assert!(red_a > 50);

        let up = upscale_rgba_bilinear(
            &[
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ],
            2,
            2,
            4,
            4,
        );
        assert_eq!(up.len(), 4 * 4 * 4);
        assert_eq!(&up[0..4], &[255, 0, 0, 255]);
    }
}
