//! Fast `tiny-skia` SIMD analytic-AA rasterizer for Clipen [`Document`]s.
//!
//! Replaces the single-threaded 4×4 supersampled `f64` scanline loop in `clipen-render` while
//! preserving full Clipen semantics: closed-only fills, `NonZero`/`EvenOdd` winding, all 16 W3C
//! blend modes, `StrokeAlign` (`Center`/`Inside`/`Outside`), dashes, arrowheads, `Classic` and
//! `Perceptual` (OKLab) gradients with Illustrator diamond midpoints, `FreeformGradient` OKLab
//! Shepard diffusion, `clip_path`, and `opacity_mask` (with `invert`).

use clipen_geom::{Affine2, Path2D, Segment, Vec2};
use clipen_scene::{
    BlendMode, Color, Document, FillRule, FreeformPoint, GradientInterp, GradientStop, Paint,
    StrokeAlign, StrokeStyle,
};
use clipen_topo::{ArrowStyle, CapStyle, JoinStyle, OffsetOptions, build_arrowhead, offset_curve};
use tiny_skia::{
    BlendMode as SkiaBlendMode, Color as SkiaColor, FillRule as SkiaFillRule,
    GradientStop as SkiaGradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint as SkiaPaint,
    Path as SkiaPath, PathBuilder, Pixmap, Point, RadialGradient, Shader, SpreadMode, Stroke,
    StrokeDash, Transform,
};

/// Number of LUT samples when baking perceptual (OKLab) or non-0.5 midpoint gradients for
/// `tiny-skia`'s linear sRGB stop interpolator.
const RESAMPLED_GRADIENT_STOPS: usize = 32;

/// Tolerance (in pixels) when converting exact rational conics / NURBS curves into cubic Beziers.
const CURVE_TO_CUBIC_TOL_PX: f64 = 0.25;

/// Rasterize a Clipen [`Document`] directly into a premultiplied RGBA8 `tiny-skia` [`Pixmap`].
pub fn render_document_pixmap(doc: &Document, width: u32, height: u32) -> Result<Pixmap, String> {
    let w = width.max(1);
    let h = height.max(1);
    let mut pixmap =
        Pixmap::new(w, h).ok_or_else(|| format!("vector2d pixmap allocation failed ({w}x{h})"))?;

    let ab = &doc.artboard;
    if let Some(bg) = ab.background
        && bg.a > 0.0
    {
        pixmap.fill(to_skia_color(bg, 1.0));
    }

    let sx = f64::from(w) / ab.width.max(1e-6);
    let sy = f64::from(h) / ab.height.max(1e-6);
    let scale = sx.min(sy);
    let ox = (f64::from(w) - ab.width * scale) * 0.5;
    let oy = (f64::from(h) - ab.height * scale) * 0.5;

    let doc_to_px = Affine2::translate(ox, oy)
        .then(Affine2::scale(scale, scale))
        .then(ab.to_svg_transform());
    let px_to_doc_inv =
        Affine2::scale(1.0 / scale, 1.0 / scale).then(Affine2::translate(-ox, -oy));
    let svg_to_px = Affine2::translate(ox, oy).then(Affine2::scale(scale, scale));

    let mut scratch_mask: Option<Mask> = None;

    for shape in &doc.shapes {
        if !shape.visible || shape.path.is_empty() || shape.opacity <= 0.0 {
            continue;
        }
        let opacity = shape.opacity.clamp(0.0, 1.0);
        let blend_mode = map_blend_mode(shape.blend_mode);
        let fill_rule = map_fill_rule(shape.fill_rule);

        let has_mask = build_shape_mask(
            &mut scratch_mask,
            w,
            h,
            shape.clip_path.as_ref(),
            shape.opacity_mask.as_ref(),
            doc_to_px,
        );
        let mask_ref = if has_mask {
            scratch_mask.as_ref()
        } else {
            None
        };

        // 1. Fills (only closed subpaths, matching clipen-render's `if !sp.closed { continue; }`)
        let mut fill_skia_path: Option<Option<SkiaPath>> = None;
        for fill in shape.all_fills() {
            let path_opt = fill_skia_path
                .get_or_insert_with(|| build_skia_path(&shape.path, doc_to_px, PathMode::FillOnly));
            let Some(skia_path) = path_opt.as_ref() else {
                continue;
            };
            draw_filled_path(
                &mut pixmap,
                skia_path,
                fill,
                fill_rule,
                opacity,
                blend_mode,
                mask_ref,
                svg_to_px,
                px_to_doc_inv,
                scale,
            );
        }

        // 2. Strokes + arrowheads
        let mut transformed_px_path: Option<Path2D> = None;
        let mut center_stroke_skia_path: Option<Option<SkiaPath>> = None;
        for st in shape.all_strokes() {
            let stroke_w_px = (st.width * scale).max(0.75);
            let skia_stroke = build_skia_stroke(st, stroke_w_px, scale);

            match st.align {
                StrokeAlign::Center => {
                    let path_opt = center_stroke_skia_path.get_or_insert_with(|| {
                        build_skia_path(&shape.path, doc_to_px, PathMode::Stroke)
                    });
                    if let Some(skia_path) = path_opt.as_ref() {
                        draw_stroked_path(
                            &mut pixmap,
                            skia_path,
                            &skia_stroke,
                            &st.paint,
                            opacity,
                            blend_mode,
                            mask_ref,
                            svg_to_px,
                            px_to_doc_inv,
                            scale,
                        );
                    }
                }
                StrokeAlign::Inside | StrokeAlign::Outside => {
                    let px_path =
                        transformed_px_path.get_or_insert_with(|| shape.path.transform(doc_to_px));
                    let offset_dist = match st.align {
                        StrokeAlign::Inside => stroke_w_px * 0.5,
                        StrokeAlign::Outside => -stroke_w_px * 0.5,
                        StrokeAlign::Center => 0.0,
                    };
                    let aligned_path = offset_curve(
                        px_path,
                        offset_dist,
                        OffsetOptions {
                            join: st.join,
                            cap: st.cap,
                            ..Default::default()
                        },
                    );
                    if let Some(skia_path) =
                        build_skia_path(&aligned_path, Affine2::IDENTITY, PathMode::Stroke)
                    {
                        draw_stroked_path(
                            &mut pixmap,
                            &skia_path,
                            &skia_stroke,
                            &st.paint,
                            opacity,
                            blend_mode,
                            mask_ref,
                            svg_to_px,
                            px_to_doc_inv,
                            scale,
                        );
                    }
                }
            }

            // Render vector arrowheads on open subpaths (exact clipen-topo geometry).
            if st.arrow_start != ArrowStyle::None || st.arrow_end != ArrowStyle::None {
                let px_path =
                    transformed_px_path.get_or_insert_with(|| shape.path.transform(doc_to_px));
                for sp in &px_path.subpaths {
                    if sp.closed || sp.segments.is_empty() {
                        continue;
                    }
                    if st.arrow_start != ArrowStyle::None
                        && let (Some(p0), Some(seg0)) = (sp.start(), sp.segments.first())
                        && let Some(ah) = build_arrowhead(
                            p0,
                            -seg0.tangent(0.0),
                            st.arrow_start,
                            stroke_w_px,
                            st.arrow_scale,
                            false,
                        )
                        && let Some(ah_skia) =
                            build_skia_path(&ah, Affine2::IDENTITY, PathMode::FillOnly)
                    {
                        draw_filled_path(
                            &mut pixmap,
                            &ah_skia,
                            &st.paint,
                            SkiaFillRule::Winding,
                            opacity,
                            blend_mode,
                            mask_ref,
                            svg_to_px,
                            px_to_doc_inv,
                            scale,
                        );
                    }
                    if st.arrow_end != ArrowStyle::None
                        && let (Some(p1), Some(seg1)) = (sp.end(), sp.segments.last())
                        && let Some(ah) = build_arrowhead(
                            p1,
                            seg1.tangent(1.0),
                            st.arrow_end,
                            stroke_w_px,
                            st.arrow_scale,
                            false,
                        )
                        && let Some(ah_skia) =
                            build_skia_path(&ah, Affine2::IDENTITY, PathMode::FillOnly)
                    {
                        draw_filled_path(
                            &mut pixmap,
                            &ah_skia,
                            &st.paint,
                            SkiaFillRule::Winding,
                            opacity,
                            blend_mode,
                            mask_ref,
                            svg_to_px,
                            px_to_doc_inv,
                            scale,
                        );
                    }
                }
            }
        }
    }

    Ok(pixmap)
}

/// Convert a premultiplied `tiny-skia` [`Pixmap`] to straight-alpha RGBA8 bytes.
#[cfg(test)]
pub fn pixmap_to_straight_rgba8(pixmap: &Pixmap) -> Vec<u8> {
    let src = pixmap.data();
    let mut out = vec![0u8; src.len()];
    for (s, d) in src.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        let a = s[3];
        if a == 0 {
            continue;
        }
        if a == 255 {
            d.copy_from_slice(s);
        } else {
            let a32 = u32::from(a);
            let half = a32 / 2;
            d[0] = ((u32::from(s[0]) * 255 + half) / a32).min(255) as u8;
            d[1] = ((u32::from(s[1]) * 255 + half) / a32).min(255) as u8;
            d[2] = ((u32::from(s[2]) * 255 + half) / a32).min(255) as u8;
            d[3] = a;
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathMode {
    FillOnly,
    Stroke,
    Mask,
}

#[inline]
fn to_skia_point(p: Vec2) -> Option<(f32, f32)> {
    if p.x.is_finite() && p.y.is_finite() {
        Some((p.x as f32, p.y as f32))
    } else {
        None
    }
}

fn build_skia_path(path: &Path2D, xf: Affine2, mode: PathMode) -> Option<SkiaPath> {
    let mut pb = PathBuilder::new();
    let mut any = false;
    let identity = xf == Affine2::IDENTITY;
    let map = |p: Vec2| if identity { p } else { xf.apply(p) };

    for sp in &path.subpaths {
        if sp.segments.is_empty() {
            continue;
        }
        if mode == PathMode::FillOnly && !sp.closed {
            continue;
        }
        let first_start = map(sp.segments[0].start());
        let Some((sx, sy)) = to_skia_point(first_start) else {
            continue;
        };
        pb.move_to(sx, sy);
        let mut cur = first_start;
        let mut seg_pushed = false;

        for seg in &sp.segments {
            let s0 = map(seg.start());
            if s0.dist_sq(cur) > 1e-6
                && let Some((x, y)) = to_skia_point(s0)
            {
                pb.line_to(x, y);
            }
            match seg {
                Segment::Line(s) => {
                    let p1 = map(s.p1);
                    if let Some((x, y)) = to_skia_point(p1) {
                        pb.line_to(x, y);
                        cur = p1;
                        seg_pushed = true;
                    }
                }
                Segment::Quad(s) => {
                    let p1 = map(s.p1);
                    let p2 = map(s.p2);
                    if let (Some((x1, y1)), Some((x2, y2))) =
                        (to_skia_point(p1), to_skia_point(p2))
                    {
                        pb.quad_to(x1, y1, x2, y2);
                        cur = p2;
                        seg_pushed = true;
                    }
                }
                Segment::Cubic(s) => {
                    let p1 = map(s.p1);
                    let p2 = map(s.p2);
                    let p3 = map(s.p3);
                    if let (Some((x1, y1)), Some((x2, y2)), Some((x3, y3))) =
                        (to_skia_point(p1), to_skia_point(p2), to_skia_point(p3))
                    {
                        pb.cubic_to(x1, y1, x2, y2, x3, y3);
                        cur = p3;
                        seg_pushed = true;
                    }
                }
                Segment::Conic(_) | Segment::Nurbs(_) => {
                    let seg_px = if identity {
                        seg.clone()
                    } else {
                        seg.transform(xf)
                    };
                    for c in seg_px.to_cubics(CURVE_TO_CUBIC_TOL_PX) {
                        if let (Some((x1, y1)), Some((x2, y2)), Some((x3, y3))) = (
                            to_skia_point(c.p1),
                            to_skia_point(c.p2),
                            to_skia_point(c.p3),
                        ) {
                            pb.cubic_to(x1, y1, x2, y2, x3, y3);
                            cur = c.p3;
                            seg_pushed = true;
                        }
                    }
                }
            }
        }

        if seg_pushed {
            if sp.closed || mode == PathMode::Mask {
                pb.close();
            }
            any = true;
        }
    }

    if any { pb.finish() } else { None }
}

fn build_shape_mask(
    scratch: &mut Option<Mask>,
    w: u32,
    h: u32,
    clip_path: Option<&Path2D>,
    opacity_mask: Option<&(Path2D, bool)>,
    doc_to_px: Affine2,
) -> bool {
    if clip_path.is_none() && opacity_mask.is_none() {
        return false;
    }
    let mask = match scratch {
        Some(existing) if existing.width() == w && existing.height() == h => {
            existing.clear();
            existing
        }
        _ => {
            let Some(m) = Mask::new(w, h) else {
                return false;
            };
            scratch.insert(m)
        }
    };

    match (clip_path, opacity_mask) {
        (Some(clip), None) => {
            if let Some(p) = build_skia_path(clip, doc_to_px, PathMode::Mask) {
                mask.fill_path(&p, SkiaFillRule::EvenOdd, true, Transform::identity());
            }
            true
        }
        (None, Some((op_path, invert))) => {
            if let Some(p) = build_skia_path(op_path, doc_to_px, PathMode::Mask) {
                mask.fill_path(&p, SkiaFillRule::EvenOdd, true, Transform::identity());
            }
            if *invert {
                mask.invert();
            }
            true
        }
        (Some(clip), Some((op_path, invert))) => {
            if let Some(p) = build_skia_path(op_path, doc_to_px, PathMode::Mask) {
                mask.fill_path(&p, SkiaFillRule::EvenOdd, true, Transform::identity());
            }
            if *invert {
                mask.invert();
            }
            if let Some(cp) = build_skia_path(clip, doc_to_px, PathMode::Mask) {
                mask.intersect_path(&cp, SkiaFillRule::EvenOdd, true, Transform::identity());
            } else {
                mask.clear();
            }
            true
        }
        (None, None) => false,
    }
}

fn build_skia_stroke(st: &StrokeStyle, stroke_w_px: f64, scale: f64) -> Stroke {
    let mut dash_vals: Vec<f32> = st
        .dash
        .iter()
        .copied()
        .map(|d| (d * scale) as f32)
        .filter(|d| d.is_finite() && *d >= 0.0)
        .collect();
    if dash_vals.len() % 2 == 1 {
        let orig = dash_vals.clone();
        dash_vals.extend_from_slice(&orig);
    }
    let dash = if dash_vals.len() >= 2 && dash_vals.iter().sum::<f32>() > 0.0 {
        StrokeDash::new(dash_vals, 0.0)
    } else {
        None
    };

    Stroke {
        width: stroke_w_px as f32,
        miter_limit: st.miter_limit.max(1.0) as f32,
        line_cap: match st.cap {
            CapStyle::Butt => LineCap::Butt,
            CapStyle::Round => LineCap::Round,
            CapStyle::Square => LineCap::Square,
        },
        line_join: match st.join {
            JoinStyle::Sharp => LineJoin::Miter,
            JoinStyle::Round => LineJoin::Round,
            JoinStyle::Bevel => LineJoin::Bevel,
        },
        dash,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_filled_path(
    pixmap: &mut Pixmap,
    path: &SkiaPath,
    paint: &Paint,
    fill_rule: SkiaFillRule,
    opacity: f64,
    blend_mode: SkiaBlendMode,
    mask: Option<&Mask>,
    svg_to_px: Affine2,
    px_to_doc_inv: Affine2,
    scale: f64,
) {
    match paint {
        Paint::None => {}
        Paint::FreeformGradient { points } => {
            draw_freeform_filled(
                pixmap,
                path,
                points,
                fill_rule,
                opacity,
                blend_mode,
                mask,
                px_to_doc_inv,
            );
        }
        other => {
            let Some(skia_paint) = build_skia_paint(other, opacity, blend_mode, svg_to_px, scale)
            else {
                return;
            };
            pixmap.fill_path(path, &skia_paint, fill_rule, Transform::identity(), mask);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_stroked_path(
    pixmap: &mut Pixmap,
    path: &SkiaPath,
    stroke: &Stroke,
    paint: &Paint,
    opacity: f64,
    blend_mode: SkiaBlendMode,
    mask: Option<&Mask>,
    svg_to_px: Affine2,
    px_to_doc_inv: Affine2,
    scale: f64,
) {
    match paint {
        Paint::None => {}
        Paint::FreeformGradient { points } => {
            if let Some(stroked) = path.stroke(stroke, 1.0) {
                draw_freeform_filled(
                    pixmap,
                    &stroked,
                    points,
                    SkiaFillRule::Winding,
                    opacity,
                    blend_mode,
                    mask,
                    px_to_doc_inv,
                );
            }
        }
        other => {
            let Some(skia_paint) = build_skia_paint(other, opacity, blend_mode, svg_to_px, scale)
            else {
                return;
            };
            pixmap.stroke_path(path, &skia_paint, stroke, Transform::identity(), mask);
        }
    }
}

fn build_skia_paint<'a>(
    paint: &Paint,
    opacity: f64,
    blend_mode: SkiaBlendMode,
    svg_to_px: Affine2,
    scale: f64,
) -> Option<SkiaPaint<'a>> {
    let shader = match paint {
        Paint::None | Paint::FreeformGradient { .. } => return None,
        Paint::Solid(c) => Shader::SolidColor(to_skia_color(*c, opacity)),
        Paint::LinearGradient {
            p0,
            p1,
            stops,
            interp,
        } => {
            if stops.is_empty() {
                return None;
            }
            if stops.len() == 1 || p0.dist_sq(*p1) <= 1e-12 {
                Shader::SolidColor(to_skia_color(stops[0].color, opacity))
            } else {
                let sp0 = svg_to_px.apply(*p0);
                let sp1 = svg_to_px.apply(*p1);
                let skia_stops = build_skia_stops(stops, *interp, opacity);
                LinearGradient::new(
                    Point::from_xy(sp0.x as f32, sp0.y as f32),
                    Point::from_xy(sp1.x as f32, sp1.y as f32),
                    skia_stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                )
                .unwrap_or_else(|| Shader::SolidColor(to_skia_color(stops[0].color, opacity)))
            }
        }
        Paint::RadialGradient {
            center,
            radius,
            focal,
            stops,
            interp,
        } => {
            if stops.is_empty() {
                return None;
            }
            let r_px = (*radius * scale) as f32;
            if stops.len() == 1 || !r_px.is_finite() || r_px <= 1e-6 {
                Shader::SolidColor(to_skia_color(stops[0].color, opacity))
            } else {
                // Match clipen_scene::Paint::sample_at: distance is measured radially from
                // `focal.unwrap_or(center)` with uniform radius `radius`.
                let origin = svg_to_px.apply(focal.unwrap_or(*center));
                let pt = Point::from_xy(origin.x as f32, origin.y as f32);
                let skia_stops = build_skia_stops(stops, *interp, opacity);
                RadialGradient::new(pt, pt, r_px, skia_stops, SpreadMode::Pad, Transform::identity())
                    .unwrap_or_else(|| Shader::SolidColor(to_skia_color(stops[0].color, opacity)))
            }
        }
    };

    Some(SkiaPaint {
        shader,
        blend_mode,
        anti_alias: true,
        force_hq_pipeline: false,
    })
}

fn build_skia_stops(
    stops: &[GradientStop],
    interp: GradientInterp,
    opacity: f64,
) -> Vec<SkiaGradientStop> {
    let needs_resample = interp == GradientInterp::Perceptual
        || stops.iter().any(|s| (s.midpoint - 0.5).abs() >= 1e-4);

    if !needs_resample {
        return stops
            .iter()
            .map(|s| {
                SkiaGradientStop::new(
                    s.offset.clamp(0.0, 1.0) as f32,
                    to_skia_color(s.color, opacity),
                )
            })
            .collect();
    }

    let mut out = Vec::with_capacity(RESAMPLED_GRADIENT_STOPS + 1);
    for i in 0..=RESAMPLED_GRADIENT_STOPS {
        let t = i as f64 / RESAMPLED_GRADIENT_STOPS as f64;
        let c = sample_clipen_stops(stops, t, interp);
        out.push(SkiaGradientStop::new(t as f32, to_skia_color(c, opacity)));
    }
    out
}

fn sample_clipen_stops(stops: &[GradientStop], t: f64, interp: GradientInterp) -> Color {
    if stops.is_empty() {
        return Color::TRANSPARENT;
    }
    if t <= stops[0].offset {
        return stops[0].color;
    }
    for w in stops.windows(2) {
        if t <= w[1].offset {
            let span = (w[1].offset - w[0].offset).max(1e-9);
            let raw = ((t - w[0].offset) / span).clamp(0.0, 1.0);
            let mid = w[0].midpoint.clamp(0.13, 0.87);
            let frac = if (mid - 0.5).abs() < 1e-4 {
                raw
            } else {
                raw.powf(0.5_f64.ln() / mid.ln())
            };
            return match interp {
                GradientInterp::Classic => w[0].color.lerp(w[1].color, frac),
                GradientInterp::Perceptual => w[0].color.lerp_oklab(w[1].color, frac),
            };
        }
    }
    stops[stops.len() - 1].color
}

/// Render an Illustrator Freeform Gradient (OKLab Shepard diffusion) using a tight `tiny-skia`
/// coverage mask and precomputed OKLab nodes, then composite into `pixmap` with `blend_mode` and
/// optional clip/opacity `mask`.
#[allow(clippy::too_many_arguments)]
fn draw_freeform_filled(
    pixmap: &mut Pixmap,
    path: &SkiaPath,
    points: &[FreeformPoint],
    fill_rule: SkiaFillRule,
    opacity: f64,
    blend_mode: SkiaBlendMode,
    mask: Option<&Mask>,
    px_to_doc_inv: Affine2,
) {
    if points.is_empty() {
        return;
    }
    let bounds = path.bounds();
    let x0 = (bounds.left().floor() as i32).max(0);
    let y0 = (bounds.top().floor() as i32).max(0);
    let x1 = (bounds.right().ceil() as i32).min(pixmap.width() as i32);
    let y1 = (bounds.bottom().ceil() as i32).min(pixmap.height() as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let bw = (x1 - x0) as u32;
    let bh = (y1 - y0) as u32;

    let Some(mut cov_mask) = Mask::new(bw, bh) else {
        return;
    };
    cov_mask.fill_path(
        path,
        fill_rule,
        true,
        Transform::from_translate(-(x0 as f32), -(y0 as f32)),
    );

    let Some(mut patch) = Pixmap::new(bw, bh) else {
        return;
    };

    // Precompute OKLab coordinates and spread^2 once per node (avoids per-pixel cbrt).
    struct PreNode {
        x: f64,
        y: f64,
        s2: f64,
        l: f64,
        a: f64,
        b: f64,
        alpha: f64,
    }
    let nodes: Vec<PreNode> = points
        .iter()
        .map(|pt| {
            let (l, a, b) = pt.color.to_oklab();
            let sp = pt.spread.max(1.0);
            PreNode {
                x: pt.pos.x,
                y: pt.pos.y,
                s2: sp * sp,
                l,
                a,
                b,
                alpha: pt.color.a,
            }
        })
        .collect();

    let mask_data = cov_mask.data();
    let patch_data = patch.data_mut();
    let bw_usize = bw as usize;

    for ly in 0..bh as usize {
        let py = f64::from(y0 + ly as i32) + 0.5;
        let row_off = ly * bw_usize;
        for lx in 0..bw_usize {
            let cov_u8 = mask_data[row_off + lx];
            if cov_u8 == 0 {
                continue;
            }
            let px = f64::from(x0 + lx as i32) + 0.5;
            let doc_p = px_to_doc_inv.apply(Vec2::new(px, py));

            let mut sum_w = 0.0;
            let mut l_acc = 0.0;
            let mut a_acc = 0.0;
            let mut b_acc = 0.0;
            let mut alpha_acc = 0.0;
            for n in &nodes {
                let dx = doc_p.x - n.x;
                let dy = doc_p.y - n.y;
                let d2_s2 = dx * dx + dy * dy + n.s2;
                let w = 1.0 / (d2_s2 * d2_s2);
                l_acc += n.l * w;
                a_acc += n.a * w;
                b_acc += n.b * w;
                alpha_acc += n.alpha * w;
                sum_w += w;
            }
            let color = if sum_w > 1e-18 {
                Color::from_oklab(
                    l_acc / sum_w,
                    a_acc / sum_w,
                    b_acc / sum_w,
                    alpha_acc / sum_w,
                )
            } else {
                points[0].color
            };

            let cov = (f64::from(cov_u8) / 255.0) * opacity;
            let a = (color.a * cov).clamp(0.0, 1.0);
            let idx = (row_off + lx) * 4;
            // tiny-skia Pixmap stores premultiplied RGBA8.
            patch_data[idx] = (color.r.clamp(0.0, 1.0) * a * 255.0).round() as u8;
            patch_data[idx + 1] = (color.g.clamp(0.0, 1.0) * a * 255.0).round() as u8;
            patch_data[idx + 2] = (color.b.clamp(0.0, 1.0) * a * 255.0).round() as u8;
            patch_data[idx + 3] = (a * 255.0).round() as u8;
        }
    }

    let paint = tiny_skia::PixmapPaint {
        opacity: 1.0,
        blend_mode,
        quality: tiny_skia::FilterQuality::Nearest,
    };
    pixmap.draw_pixmap(x0, y0, patch.as_ref(), &paint, Transform::identity(), mask);
}

#[inline]
fn to_skia_color(c: Color, opacity: f64) -> SkiaColor {
    let r = c.r.clamp(0.0, 1.0) as f32;
    let g = c.g.clamp(0.0, 1.0) as f32;
    let b = c.b.clamp(0.0, 1.0) as f32;
    let a = (c.a * opacity).clamp(0.0, 1.0) as f32;
    SkiaColor::from_rgba(r, g, b, a).unwrap_or(SkiaColor::TRANSPARENT)
}

#[inline]
fn map_fill_rule(rule: FillRule) -> SkiaFillRule {
    match rule {
        FillRule::NonZero => SkiaFillRule::Winding,
        FillRule::EvenOdd => SkiaFillRule::EvenOdd,
    }
}

#[inline]
fn map_blend_mode(mode: BlendMode) -> SkiaBlendMode {
    match mode {
        BlendMode::Normal => SkiaBlendMode::SourceOver,
        BlendMode::Multiply => SkiaBlendMode::Multiply,
        BlendMode::Screen => SkiaBlendMode::Screen,
        BlendMode::Overlay => SkiaBlendMode::Overlay,
        BlendMode::Darken => SkiaBlendMode::Darken,
        BlendMode::Lighten => SkiaBlendMode::Lighten,
        BlendMode::ColorDodge => SkiaBlendMode::ColorDodge,
        BlendMode::ColorBurn => SkiaBlendMode::ColorBurn,
        BlendMode::HardLight => SkiaBlendMode::HardLight,
        BlendMode::SoftLight => SkiaBlendMode::SoftLight,
        BlendMode::Difference => SkiaBlendMode::Difference,
        BlendMode::Exclusion => SkiaBlendMode::Exclusion,
        BlendMode::Hue => SkiaBlendMode::Hue,
        BlendMode::Saturation => SkiaBlendMode::Saturation,
        BlendMode::Color => SkiaBlendMode::Color,
        BlendMode::Luminosity => SkiaBlendMode::Luminosity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clipen_dsl::{EvalOptions, eval_script_with_vars};
    use clipen_render::render_document as render_reference;
    use clipen_scene::{Document, Shape};
    use std::collections::BTreeMap;

    /// Compute mean per-channel absolute error in premultiplied RGBA8 space (avoids meaningless
    /// RGB diffs on fully transparent pixels and allows tiny 1-px analytical vs 4x4 SS AA delta).
    fn premul_mae(a_straight: &[u8], b_straight: &[u8]) -> f64 {
        assert_eq!(a_straight.len(), b_straight.len());
        let mut sum = 0u64;
        for (pa, pb) in a_straight.chunks_exact(4).zip(b_straight.chunks_exact(4)) {
            let aa = u32::from(pa[3]);
            let ab = u32::from(pb[3]);
            for c in 0..3 {
                let va = (u32::from(pa[c]) * aa + 127) / 255;
                let vb = (u32::from(pb[c]) * ab + 127) / 255;
                sum += u64::from(va.abs_diff(vb));
            }
            sum += u64::from(aa.abs_diff(ab));
        }
        sum as f64 / a_straight.len() as f64
    }

    fn assert_script_parity(label: &str, script: &str, w: u32, h: u32, max_mae: f64) {
        let mut vars = BTreeMap::new();
        vars.insert("t".into(), 0.35);
        vars.insert("progress".into(), 0.35);
        let doc = eval_script_with_vars(script, &Document::default(), EvalOptions::default(), &vars)
            .unwrap_or_else(|e| panic!("{label}: eval failed: {e}"));
        let ref_img = render_reference(&doc, w, h);
        let skia_pm = render_document_pixmap(&doc, w, h).expect("tiny-skia render ok");
        let skia_rgba = pixmap_to_straight_rgba8(&skia_pm);
        let mae = premul_mae(&ref_img.pixels, &skia_rgba);
        assert!(
            mae <= max_mae,
            "{label}: tiny-skia vs clipen-render MAE {mae:.3} exceeded threshold {max_mae:.3}"
        );
    }

    #[test]
    fn parity_fills_gradients_strokes_and_arrows() {
        let script = r##"
            artboard(w=320, h=200, bg="#0f172a");
            bg = rect(300, 180, r=14, at=(10, 10))
               | fill(linear((10, 10), (310, 190), "#1e293b", "#312e81", interp="perceptual"))
               | stroke("#38bdf8", width=3);
            orb = circle(46, at=(95, 100))
                | fill(radial((95, 100), 46, "#f97316", "#f9731600"))
                | no_stroke();
            star_eo = star(5, 42, 18, at=(220, 95))
                    | fill("#fbbf24")
                    | stroke("#ffffff", width=2);
            arr = line((30, 165), (290, 165))
                | no_fill()
                | stroke("#38bdf8", width=4, arrow_start="dot", arrow_end="stealth");
        "##;
        assert_script_parity("fills_gradients_strokes_arrows", script, 320, 200, 2.5);
    }

    #[test]
    fn parity_freeform_gradient_and_illustrator_showcase() {
        let script = r##"
            artboard(w=420, h=280, bg="#0f172a");
            seed(7);
            ticket = rect(140, 76, at=(24, 24))
                   | fillet(all, 14, shape="inverted")
                   | fill(freeform([(40, 40, "#38bdf8", 45), (140, 80, "#a855f7", 45), (90, 30, "#f472b6", 35)]))
                   | stroke("#f8fafc", width=2.2)
                   | add_stroke("#0f172a", width=0.8);
            banner = text("ILLUSTRATOR", size=14, at=(200, 72), outlines=true)
                   | warp("flag", bend=45)
                   | fill(linear((200, 40), (380, 90), "#38bdf8", "#f472b6", interp="perceptual"))
                   | no_stroke();
            motif = poly(6, 9, at=(38, 146))
                  | repeat_grid(4, 3, 24, 20, tile="brick_row", offset=0.5, flip_row="h")
                  | fill("#34d399")
                  | opacity(0.85)
                  | blend_mode("screen")
                  | stroke("#064e3b", width=0.7);
            arrow_l = line((310, 140), (395, 140))
                    | no_fill()
                    | stroke("#38bdf8", width=2.0, arrow_start="dot", arrow_end="stealth", arrow_scale=1.3);
        "##;
        assert_script_parity("illustrator_showcase", script, 420, 280, 3.0);
    }

    #[test]
    fn parity_clip_path_opacity_mask_and_invert() {
        let script = r##"
            artboard(w=240, h=160, bg="#111827");
            _clip = rect(120, 100, at=(20, 30));
            _mask = circle(44, at=(150, 80));
            a = rect(180, 120, at=(10, 20)) | fill("#38bdf8") | no_stroke() | clip(_clip);
            b = rect(160, 120, at=(70, 20)) | fill("#f97316") | no_stroke() | opacity(0.8) | mask(_mask);
            c = rect(120, 80, at=(100, 40)) | fill("#34d399") | no_stroke() | opacity(0.7) | mask(_mask, invert=true);
        "##;
        assert_script_parity("clip_and_opacity_mask", script, 240, 160, 2.5);
    }

    #[test]
    fn parity_all_16_blend_modes() {
        let modes = [
            BlendMode::Normal,
            BlendMode::Multiply,
            BlendMode::Screen,
            BlendMode::Overlay,
            BlendMode::Darken,
            BlendMode::Lighten,
            BlendMode::ColorDodge,
            BlendMode::ColorBurn,
            BlendMode::HardLight,
            BlendMode::SoftLight,
            BlendMode::Difference,
            BlendMode::Exclusion,
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
        ];
        for mode in modes {
            let mut doc = Document::default();
            doc.artboard.width = 64.0;
            doc.artboard.height = 64.0;
            doc.artboard.background = Some(Color::rgb(0.25, 0.45, 0.72));

            let mut s = Shape::new(
                "blend_rect",
                Path2D::from_subpath(clipen_geom::Subpath::from_polyline(
                    &[
                        Vec2::new(8.0, 8.0),
                        Vec2::new(56.0, 8.0),
                        Vec2::new(56.0, 56.0),
                        Vec2::new(8.0, 56.0),
                    ],
                    true,
                )),
            );
            s.fill = Paint::Solid(Color::rgba(0.88, 0.36, 0.18, 0.78));
            s.stroke = None;
            s.opacity = 0.85;
            s.blend_mode = mode;
            doc.shapes.push(s);

            let ref_img = render_reference(&doc, 64, 64);
            let skia_pm = render_document_pixmap(&doc, 64, 64).expect("tiny-skia blend ok");
            let skia_rgba = pixmap_to_straight_rgba8(&skia_pm);
            let mae = premul_mae(&ref_img.pixels, &skia_rgba);
            assert!(
                mae <= 2.5,
                "blend mode {mode:?}: MAE {mae:.3} exceeded 2.5"
            );
        }
    }

    #[test]
    fn parity_open_subpath_not_filled_and_stroke_align() {
        let mut doc = Document::default();
        doc.artboard.width = 120.0;
        doc.artboard.height = 80.0;
        doc.artboard.background = Some(Color::BLACK);

        // Open chevron with an accidental fill must NOT draw a filled triangle.
        let mut open = Shape::new(
            "open_chevron",
            Path2D::from_subpath(clipen_geom::Subpath::from_polyline(
                &[
                    Vec2::new(10.0, 60.0),
                    Vec2::new(60.0, 10.0),
                    Vec2::new(110.0, 60.0),
                ],
                false,
            )),
        );
        open.fill = Paint::Solid(Color::rgb(1.0, 0.0, 0.0));
        open.stroke = None;
        doc.shapes.push(open);

        let pm = render_document_pixmap(&doc, 120, 80).unwrap();
        let rgba = pixmap_to_straight_rgba8(&pm);
        let center = ((40 * 120 + 60) * 4) as usize;
        assert_eq!(&rgba[center..center + 3], &[0, 0, 0]);

        // Inside and outside aligned strokes match reference closely.
        let script = r##"
            artboard(w=160, h=100, bg="#0b1120");
            a = rect(50, 50, at=(15, 25)) | no_fill() | stroke("#38bdf8", width=6, align="inside");
            b = rect(50, 50, at=(95, 25)) | no_fill() | stroke("#f97316", width=6, align="outside");
        "##;
        assert_script_parity("stroke_align_inside_outside", script, 160, 100, 3.0);
    }
}
