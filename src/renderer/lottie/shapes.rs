use serde_json::Value;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, StrokeDash, Transform,
};

use super::eval::{eval_color, eval_scalar, eval_shape_points, eval_vec2, eval_vec_n};
use super::render::eval_ks;
use super::resolve_color_override;

fn group_has_paint(items: &[Value]) -> bool {
    items.iter().any(|it| {
        !it.get("hd").and_then(|v| v.as_bool()).unwrap_or(false)
            && matches!(
                it.get("ty").and_then(|v| v.as_str()),
                Some("fl" | "gf" | "st" | "gs")
            )
    })
}

fn collect_unpainted_group_paths(
    items: &[Value],
    frame: f32,
    local_tf: Transform,
    out: &mut Vec<Path>,
) {
    let mut tf = local_tf;
    for item in items {
        if item.get("ty").and_then(|v| v.as_str()) == Some("tr") {
            let (tr_tf, _) = eval_ks(item, frame);
            tf = tr_tf.post_concat(tf);
        }
    }
    for item in items {
        if item.get("hd").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let ty = item.get("ty").and_then(|v| v.as_str()).unwrap_or("");
        let maybe_path = match ty {
            "gr" => {
                if let Some(sub) = item.get("it").and_then(|v| v.as_array())
                    && !group_has_paint(sub)
                {
                    collect_unpainted_group_paths(sub, frame, tf, out);
                }
                None
            }
            "rc" => build_rect_path(item, frame),
            "el" => build_ellipse_path(item, frame),
            "sr" => build_polystar_path(item, frame),
            "sh" => build_bezier_path(item, frame),
            _ => None,
        };
        if let Some(path) = maybe_path
            && let Some(transformed) = path.transform(tf)
        {
            out.push(transformed);
        }
    }
}

pub(super) fn render_shape_group(
    pixmap: &mut Pixmap,
    items: &[Value],
    frame: f32,
    parent_tf: Transform,
    parent_op: f32,
    parent_trim: Option<(f32, f32, f32)>,
) {
    // Check for group transform (`tr`) and trim paths (`tm`) in this item list
    let mut tf = parent_tf;
    let mut group_op = parent_op;
    let mut trim_paths: Option<(f32, f32, f32)> = parent_trim;
    for item in items {
        match item.get("ty").and_then(|v| v.as_str()) {
            Some("tr") => {
                let (tr_tf, tr_op) = eval_ks(item, frame);
                tf = tr_tf.post_concat(tf);
                group_op = (group_op * tr_op).clamp(0.0, 1.0);
            }
            Some("tm") if !item.get("hd").and_then(|v| v.as_bool()).unwrap_or(false) => {
                let s = item
                    .get("s")
                    .map(|v| eval_scalar(v, frame, 0.0))
                    .unwrap_or(0.0);
                let e = item
                    .get("e")
                    .map(|v| eval_scalar(v, frame, 100.0))
                    .unwrap_or(100.0);
                let o = item
                    .get("o")
                    .map(|v| eval_scalar(v, frame, 0.0))
                    .unwrap_or(0.0);
                trim_paths = Some((s, e, o));
            }
            _ => {}
        }
    }

    // Collect geometry paths in this group (including unpainted nested groups for parent-level fills)
    let mut paths: Vec<Path> = Vec::new();
    for item in items {
        if item.get("hd").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let ty = item.get("ty").and_then(|v| v.as_str()).unwrap_or("");
        match ty {
            "gr" => {
                if let Some(sub) = item.get("it").and_then(|v| v.as_array())
                    && !group_has_paint(sub)
                {
                    collect_unpainted_group_paths(sub, frame, Transform::identity(), &mut paths);
                }
            }
            "rc" => {
                if let Some(path) = build_rect_path(item, frame) {
                    paths.push(path);
                }
            }
            "el" => {
                if let Some(path) = build_ellipse_path(item, frame) {
                    paths.push(path);
                }
            }
            "sr" => {
                if let Some(path) = build_polystar_path(item, frame) {
                    paths.push(path);
                }
            }
            "sh" => {
                if let Some(path) = build_bezier_path(item, frame) {
                    paths.push(path);
                }
            }
            _ => {}
        }
    }

    // Render items in reverse order (Lottie lists shapes/subgroups top-to-bottom)
    for item in items.iter().rev() {
        if item.get("hd").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let ty = item.get("ty").and_then(|v| v.as_str()).unwrap_or("");
        match ty {
            "gr" => {
                if let Some(sub) = item.get("it").and_then(|v| v.as_array())
                    && group_has_paint(sub)
                {
                    render_shape_group(pixmap, sub, frame, tf, group_op, trim_paths);
                }
            }
            "fl" => {
                let c = resolve_color_override(
                    item,
                    item.get("c")
                        .map(|v| eval_color(v, frame))
                        .unwrap_or([1.0, 1.0, 1.0, 1.0]),
                );
                let o = item
                    .get("o")
                    .map(|v| eval_scalar(v, frame, 100.0))
                    .unwrap_or(100.0)
                    / 100.0;
                let alpha = (c[3] * o * group_op).clamp(0.0, 1.0);
                if alpha > 0.001 && !paths.is_empty() {
                    let mut paint = Paint::default();
                    paint.set_color(
                        Color::from_rgba(c[0], c[1], c[2], alpha).unwrap_or(Color::WHITE),
                    );
                    paint.anti_alias = true;
                    let rule = if item.get("r").and_then(|v| v.as_i64()) == Some(2) {
                        FillRule::EvenOdd
                    } else {
                        FillRule::Winding
                    };
                    fill_paths_combined(pixmap, &paths, &paint, rule, tf);
                }
            }
            "gf" => {
                let o = item
                    .get("o")
                    .map(|v| eval_scalar(v, frame, 100.0))
                    .unwrap_or(100.0)
                    / 100.0;
                let alpha = (o * group_op).clamp(0.0, 1.0);
                if alpha > 0.001
                    && !paths.is_empty()
                    && let Some(shader) = build_gradient_shader(item, frame, alpha)
                {
                    let paint = Paint {
                        shader,
                        anti_alias: true,
                        ..Paint::default()
                    };
                    let rule = if item.get("r").and_then(|v| v.as_i64()) == Some(2) {
                        FillRule::EvenOdd
                    } else {
                        FillRule::Winding
                    };
                    fill_paths_combined(pixmap, &paths, &paint, rule, tf);
                }
            }
            "st" => {
                let c = resolve_color_override(
                    item,
                    item.get("c")
                        .map(|v| eval_color(v, frame))
                        .unwrap_or([1.0, 1.0, 1.0, 1.0]),
                );
                let o = item
                    .get("o")
                    .map(|v| eval_scalar(v, frame, 100.0))
                    .unwrap_or(100.0)
                    / 100.0;
                let sw = item
                    .get("w")
                    .map(|v| eval_scalar(v, frame, 2.0))
                    .unwrap_or(2.0);
                let alpha = (c[3] * o * group_op).clamp(0.0, 1.0);
                if alpha > 0.001 && sw > 0.0 && !paths.is_empty() {
                    let mut paint = Paint::default();
                    paint.set_color(
                        Color::from_rgba(c[0], c[1], c[2], alpha).unwrap_or(Color::WHITE),
                    );
                    paint.anti_alias = true;
                    let stroke = build_stroke_style(item, sw);
                    stroke_paths_with_trim(pixmap, &paths, &paint, &stroke, tf, trim_paths);
                }
            }
            "gs" => {
                let o = item
                    .get("o")
                    .map(|v| eval_scalar(v, frame, 100.0))
                    .unwrap_or(100.0)
                    / 100.0;
                let sw = item
                    .get("w")
                    .map(|v| eval_scalar(v, frame, 2.0))
                    .unwrap_or(2.0);
                let alpha = (o * group_op).clamp(0.0, 1.0);
                if alpha > 0.001
                    && sw > 0.0
                    && !paths.is_empty()
                    && let Some(shader) = build_gradient_shader(item, frame, alpha)
                {
                    let paint = Paint {
                        shader,
                        anti_alias: true,
                        ..Paint::default()
                    };
                    let stroke = build_stroke_style(item, sw);
                    stroke_paths_with_trim(pixmap, &paths, &paint, &stroke, tf, trim_paths);
                }
            }
            _ => {}
        }
    }
}

fn fill_paths_combined(
    pixmap: &mut Pixmap,
    paths: &[Path],
    paint: &Paint,
    rule: FillRule,
    tf: Transform,
) {
    if paths.len() == 1 {
        pixmap.fill_path(&paths[0], paint, rule, tf, None);
        return;
    }
    let mut pb = PathBuilder::new();
    for p in paths {
        pb.push_path(p);
    }
    if let Some(combined) = pb.finish() {
        pixmap.fill_path(&combined, paint, rule, tf, None);
    }
}

fn build_stroke_style(item: &Value, sw: f32) -> Stroke {
    let mut stroke = Stroke {
        width: sw,
        line_cap: match item.get("lc").and_then(|v| v.as_i64()) {
            Some(2) => LineCap::Round,
            Some(3) => LineCap::Square,
            _ => LineCap::Butt,
        },
        line_join: match item.get("lj").and_then(|v| v.as_i64()) {
            Some(2) => LineJoin::Round,
            Some(3) => LineJoin::Bevel,
            _ => LineJoin::Miter,
        },
        ..Stroke::default()
    };
    if let Some(ml) = item.get("ml").and_then(|v| v.as_f64()) {
        stroke.miter_limit = ml as f32;
    }
    stroke
}

fn stroke_paths_with_trim(
    pixmap: &mut Pixmap,
    paths: &[Path],
    paint: &Paint,
    stroke: &Stroke,
    tf: Transform,
    trim_paths: Option<(f32, f32, f32)>,
) {
    for path in paths {
        if let Some((ts, te, to)) = trim_paths {
            let lo = ts.min(te).clamp(0.0, 100.0) / 100.0;
            let hi = ts.max(te).clamp(0.0, 100.0) / 100.0;
            let span = (hi - lo).clamp(0.0, 1.0);
            if span <= 0.0005 {
                continue;
            }
            if span < 0.9995 {
                let b = path.bounds();
                let perim = (2.0 * (b.width() + b.height())).max(1.0);
                let seg_len = (perim * span).max(0.5);
                let off_frac = (lo + (to / 360.0)).rem_euclid(1.0);
                let mut trimmed = stroke.clone();
                trimmed.dash = StrokeDash::new(vec![seg_len, perim * 2.0], -perim * off_frac);
                pixmap.stroke_path(path, paint, &trimmed, tf, None);
                continue;
            }
        }
        pixmap.stroke_path(path, paint, stroke, tf, None);
    }
}

fn sample_color_stops(stops: &[(f32, f32, f32, f32)], pos: f32) -> (f32, f32, f32) {
    if stops.is_empty() {
        return (1.0, 1.0, 1.0);
    }
    if pos <= stops[0].0 {
        return (stops[0].1, stops[0].2, stops[0].3);
    }
    let last = stops[stops.len() - 1];
    if pos >= last.0 {
        return (last.1, last.2, last.3);
    }
    for w in stops.windows(2) {
        if pos >= w[0].0 && pos <= w[1].0 {
            let denom = (w[1].0 - w[0].0).max(1e-6);
            let t = ((pos - w[0].0) / denom).clamp(0.0, 1.0);
            return (
                w[0].1 + (w[1].1 - w[0].1) * t,
                w[0].2 + (w[1].2 - w[0].2) * t,
                w[0].3 + (w[1].3 - w[0].3) * t,
            );
        }
    }
    (last.1, last.2, last.3)
}

fn sample_alpha_stops(stops: &[(f32, f32)], pos: f32) -> f32 {
    if stops.is_empty() {
        return 1.0;
    }
    if pos <= stops[0].0 {
        return stops[0].1;
    }
    let last = stops[stops.len() - 1];
    if pos >= last.0 {
        return last.1;
    }
    for w in stops.windows(2) {
        if pos >= w[0].0 && pos <= w[1].0 {
            let denom = (w[1].0 - w[0].0).max(1e-6);
            let t = ((pos - w[0].0) / denom).clamp(0.0, 1.0);
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    last.1
}

fn build_gradient_shader(item: &Value, frame: f32, opacity: f32) -> Option<Shader<'static>> {
    let g_obj = item.get("g")?;
    let p_count = g_obj.get("p").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let k_prop = g_obj.get("k")?;
    let vals = eval_vec_n(k_prop, frame, &[]);
    if p_count == 0 || vals.len() < p_count * 4 {
        return None;
    }

    let mut color_stops: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(p_count);
    for i in 0..p_count {
        let base = i * 4;
        let off = vals[base].clamp(0.0, 1.0);
        let mut r = vals[base + 1];
        let mut g = vals[base + 2];
        let mut b = vals[base + 3];
        if r > 1.0 || g > 1.0 || b > 1.0 {
            r /= 255.0;
            g /= 255.0;
            b /= 255.0;
        }
        color_stops.push((off, r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)));
    }
    color_stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut alpha_stops: Vec<(f32, f32)> = Vec::new();
    let alpha_start = p_count * 4;
    if vals.len() >= alpha_start + 2 {
        let mut idx = alpha_start;
        while idx + 1 < vals.len() {
            alpha_stops.push((vals[idx].clamp(0.0, 1.0), vals[idx + 1].clamp(0.0, 1.0)));
            idx += 2;
        }
        alpha_stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }

    let mut all_offsets: Vec<f32> = color_stops.iter().map(|s| s.0).collect();
    for a in &alpha_stops {
        all_offsets.push(a.0);
    }
    all_offsets.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    all_offsets.dedup_by(|a, b| (*a - *b).abs() < 1e-4);

    let stops: Vec<GradientStop> = all_offsets
        .into_iter()
        .filter_map(|pos| {
            let (r, g, b) = sample_color_stops(&color_stops, pos);
            let a = (sample_alpha_stops(&alpha_stops, pos) * opacity).clamp(0.0, 1.0);
            let color = Color::from_rgba(r, g, b, a)?;
            Some(GradientStop::new(pos, color))
        })
        .collect();

    if stops.is_empty() {
        return None;
    }

    let s = item
        .get("s")
        .map(|v| eval_vec2(v, frame, [0.0, 0.0]))
        .unwrap_or([0.0, 0.0]);
    let e = item
        .get("e")
        .map(|v| eval_vec2(v, frame, [100.0, 0.0]))
        .unwrap_or([100.0, 0.0]);
    let grad_type = item.get("t").and_then(|v| v.as_i64()).unwrap_or(1);

    let dist = (e[0] - s[0]).hypot(e[1] - s[1]);
    if dist < 1e-4 {
        let (r, g, b) = sample_color_stops(&color_stops, 0.0);
        let a = (sample_alpha_stops(&alpha_stops, 0.0) * opacity).clamp(0.0, 1.0);
        return Color::from_rgba(r, g, b, a).map(Shader::SolidColor);
    }

    if grad_type == 2 {
        // Radial gradient
        let h_len = item
            .get("h")
            .map(|v| eval_scalar(v, frame, 0.0))
            .unwrap_or(0.0)
            .clamp(-99.0, 99.0)
            / 100.0;
        let h_ang = item
            .get("a")
            .map(|v| eval_scalar(v, frame, 0.0))
            .unwrap_or(0.0)
            .to_radians();
        let base_ang = (e[1] - s[1]).atan2(e[0] - s[0]);
        let fx = s[0] + h_len * dist * (base_ang + h_ang).cos();
        let fy = s[1] + h_len * dist * (base_ang + h_ang).sin();
        RadialGradient::new(
            Point::from_xy(fx, fy),
            Point::from_xy(s[0], s[1]),
            dist,
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        )
    } else {
        // Linear gradient
        LinearGradient::new(
            Point::from_xy(s[0], s[1]),
            Point::from_xy(e[0], e[1]),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        )
    }
}

fn build_rect_path(item: &Value, frame: f32) -> Option<Path> {
    let p = item
        .get("p")
        .map(|v| eval_vec2(v, frame, [0.0, 0.0]))
        .unwrap_or([0.0, 0.0]);
    let s = item
        .get("s")
        .map(|v| eval_vec2(v, frame, [100.0, 100.0]))
        .unwrap_or([100.0, 100.0]);
    let r = item
        .get("r")
        .map(|v| eval_scalar(v, frame, 0.0))
        .unwrap_or(0.0)
        .max(0.0);
    let w = s[0].abs();
    let h = s[1].abs();
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let x = p[0] - w * 0.5;
    let y = p[1] - h * 0.5;
    let rad = r.min(w * 0.5).min(h * 0.5);
    let mut pb = PathBuilder::new();
    if rad <= 0.01 {
        pb.push_rect(Rect::from_xywh(x, y, w, h)?);
    } else {
        let k = rad * 0.552_284_8;
        pb.move_to(x + rad, y);
        pb.line_to(x + w - rad, y);
        pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
        pb.line_to(x + w, y + h - rad);
        pb.cubic_to(
            x + w,
            y + h - rad + k,
            x + w - rad + k,
            y + h,
            x + w - rad,
            y + h,
        );
        pb.line_to(x + rad, y + h);
        pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
        pb.line_to(x, y + rad);
        pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
        pb.close();
    }
    pb.finish()
}

fn build_ellipse_path(item: &Value, frame: f32) -> Option<Path> {
    let p = item
        .get("p")
        .map(|v| eval_vec2(v, frame, [0.0, 0.0]))
        .unwrap_or([0.0, 0.0]);
    let s = item
        .get("s")
        .map(|v| eval_vec2(v, frame, [100.0, 100.0]))
        .unwrap_or([100.0, 100.0]);
    let rx = s[0].abs() * 0.5;
    let ry = s[1].abs() * 0.5;
    if rx <= 0.0 || ry <= 0.0 {
        return None;
    }
    let kx = rx * 0.552_284_8;
    let ky = ry * 0.552_284_8;
    let cx = p[0];
    let cy = p[1];
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - ry);
    pb.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    pb.close();
    pb.finish()
}

fn build_polystar_path(item: &Value, frame: f32) -> Option<Path> {
    let p = item
        .get("p")
        .map(|v| eval_vec2(v, frame, [0.0, 0.0]))
        .unwrap_or([0.0, 0.0]);
    let pts = item
        .get("pt")
        .map(|v| eval_scalar(v, frame, 5.0))
        .unwrap_or(5.0)
        .round()
        .max(3.0) as usize;
    let or = item
        .get("or")
        .map(|v| eval_scalar(v, frame, 50.0))
        .unwrap_or(50.0);
    let ir = item
        .get("ir")
        .map(|v| eval_scalar(v, frame, 25.0))
        .unwrap_or(25.0);
    let rot = item
        .get("r")
        .map(|v| eval_scalar(v, frame, 0.0))
        .unwrap_or(0.0)
        .to_radians();
    let is_star = item.get("sy").and_then(|v| v.as_i64()).unwrap_or(1) == 1;
    let total = if is_star { pts * 2 } else { pts };
    let mut pb = PathBuilder::new();
    for i in 0..total {
        let ang =
            rot - std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / (total as f32);
        let rad = if is_star && i % 2 == 1 { ir } else { or };
        let px = p[0] + rad * ang.cos();
        let py = p[1] + rad * ang.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.close();
    pb.finish()
}

fn build_bezier_path(item: &Value, frame: f32) -> Option<Path> {
    let ks = item.get("ks")?;
    let (v_pts, i_pts, o_pts, closed) = eval_shape_points(ks, frame)?;
    let n = v_pts.len();
    if n == 0 || i_pts.len() < n || o_pts.len() < n {
        return None;
    }
    let mut pb = PathBuilder::new();
    let p0 = v_pts[0];
    pb.move_to(p0[0], p0[1]);
    let segs = if closed { n } else { n.saturating_sub(1) };
    for idx in 0..segs {
        let next = (idx + 1) % n;
        let a = v_pts[idx];
        let oa = o_pts[idx];
        let b = v_pts[next];
        let ib = i_pts[next];
        pb.cubic_to(
            a[0] + oa[0],
            a[1] + oa[1],
            b[0] + ib[0],
            b[1] + ib[1],
            b[0],
            b[1],
        );
    }
    if closed {
        pb.close();
    }
    pb.finish()
}

