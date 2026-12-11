use scraper::ElementRef;

use crate::schema::*;

pub(super) fn parse_gradient_from_str(s: &str) -> Option<LinearGradientSpec> {
    let s = s.trim();
    let (kind, inner) = if s.starts_with("linear-gradient(") && s.ends_with(')') {
        (
            GradientTypeSpec::Linear,
            s["linear-gradient(".len()..s.len() - 1].trim(),
        )
    } else if s.starts_with("radial-gradient(") && s.ends_with(')') {
        (
            GradientTypeSpec::Radial,
            s["radial-gradient(".len()..s.len() - 1].trim(),
        )
    } else {
        return None;
    };
    let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
    if parts.is_empty() {
        return None;
    }

    let mut angle = 0.0f32;
    let mut cx: Option<f32> = None;
    let mut cy: Option<f32> = None;
    let mut color_idx = 0;

    let first = parts[0];
    if kind == GradientTypeSpec::Linear {
        if first.ends_with("deg") {
            if let Ok(a) = first.trim_end_matches("deg").trim().parse::<f32>() {
                angle = a;
                color_idx = 1;
            }
        } else if first == "to right" {
            angle = 0.0;
            color_idx = 1;
        } else if first == "to bottom" {
            angle = 90.0;
            color_idx = 1;
        } else if first == "to left" {
            angle = 180.0;
            color_idx = 1;
        } else if first == "to top" {
            angle = 270.0;
            color_idx = 1;
        } else if first == "to bottom right" || first == "to right bottom" {
            angle = 45.0;
            color_idx = 1;
        }
    } else {
        // Optional radial-gradient shape/position prefix, e.g. "circle", "circle at 30% 30%", "at 40% 60%"
        let first_lower = first.to_ascii_lowercase();
        if first_lower.starts_with("circle")
            || first_lower.starts_with("ellipse")
            || first_lower.starts_with("at ")
        {
            if let Some(at_pos) = first_lower.find("at ") {
                let coords: Vec<&str> = first_lower[at_pos + 3..].split_whitespace().collect();
                if let Some(x_tok) = coords.first()
                    && let Some(pct) = x_tok.strip_suffix('%').and_then(|v| v.parse::<f32>().ok())
                {
                    cx = Some(pct / 100.0);
                }
                if let Some(y_tok) = coords.get(1)
                    && let Some(pct) = y_tok.strip_suffix('%').and_then(|v| v.parse::<f32>().ok())
                {
                    cy = Some(pct / 100.0);
                }
            }
            color_idx = 1;
        }
    }

    let color_parts = &parts[color_idx..];
    if color_parts.is_empty() {
        return None;
    }

    let count = color_parts.len();
    let mut stops = Vec::with_capacity(count);
    for (i, cp) in color_parts.iter().enumerate() {
        let tokens: Vec<&str> = cp.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let color = tokens[0].to_string();
        let offset = if tokens.len() > 1 && tokens[1].ends_with('%') {
            tokens[1]
                .trim_end_matches('%')
                .parse::<f32>()
                .unwrap_or(0.0)
                / 100.0
        } else if count == 1 {
            0.0
        } else {
            i as f32 / (count - 1) as f32
        };
        stops.push(GradientStopSpec { offset, color });
    }

    let from = stops.first().map(|s| s.color.clone());
    let to = stops.last().map(|s| s.color.clone());

    Some(LinearGradientSpec {
        kind,
        from,
        to,
        stops,
        angle,
        cx,
        cy,
        fx: cx,
        fy: cy,
        r: None,
    })
}

pub(super) fn parse_px_f32(s: &str) -> Option<f32> {
    s.trim().trim_end_matches("px").trim().parse::<f32>().ok()
}

/// Parse CSS box shorthand (`"10"`, `"4 10"`, `"4 10 8"`, `"4 10 8 12"`) into `(top, right, bottom, left)`.
fn parse_box_shorthand(val: Option<&str>) -> Option<(f32, f32, f32, f32)> {
    let vals: Vec<f32> = val?.split_whitespace().filter_map(parse_px_f32).collect();
    match vals.len() {
        1 => Some((vals[0], vals[0], vals[0], vals[0])),
        2 => Some((vals[0], vals[1], vals[0], vals[1])),
        3 => Some((vals[0], vals[1], vals[2], vals[1])),
        4 => Some((vals[0], vals[1], vals[2], vals[3])),
        _ => None,
    }
}

/// Resolve per-side `(top, right, bottom, left)` box spacing from shorthand + axis + side attributes.
pub(super) fn resolve_box_sides(
    elem: &ElementRef,
    prefix: &str,
) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>) {
    let shorthand = parse_box_shorthand(get_attr_str(elem, prefix).as_deref());
    let (mut t, mut r, mut b, mut l) = match shorthand {
        Some((st, sr, sb, sl)) => (Some(st), Some(sr), Some(sb), Some(sl)),
        None => (None, None, None, None),
    };
    if let Some(vx) = get_attr_f32(elem, &format!("{prefix}-x")) {
        l = Some(vx);
        r = Some(vx);
    }
    if let Some(vy) = get_attr_f32(elem, &format!("{prefix}-y")) {
        t = Some(vy);
        b = Some(vy);
    }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-top")) {
        t = Some(v);
    }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-right")) {
        r = Some(v);
    }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-bottom")) {
        b = Some(v);
    }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-left")) {
        l = Some(v);
    }
    (t, r, b, l)
}

fn parse_border_shorthand(s: &str) -> (Option<f32>, Option<String>) {
    let trimmed = s.trim();
    let color_idx = trimmed
        .find('#')
        .or_else(|| trimmed.find("rgba("))
        .or_else(|| trimmed.find("rgb("));
    let (prefix, color) = match color_idx {
        Some(idx) => (&trimmed[..idx], Some(trimmed[idx..].trim().to_string())),
        None => (trimmed, None),
    };
    let width = prefix.split_whitespace().find_map(parse_px_f32);
    (width, color)
}

pub(super) fn resolve_border_style(elem: &ElementRef, allow_stroke_alias: bool) -> (Option<String>, f32) {
    let (sh_w, sh_c) = get_attr_str(elem, "border")
        .map(|s| parse_border_shorthand(&s))
        .unwrap_or((None, None));
    let color = get_attr_str(elem, "border-color")
        .or_else(|| {
            if allow_stroke_alias {
                get_attr_str(elem, "stroke")
            } else {
                None
            }
        })
        .or(sh_c);
    let width = get_attr_f32(elem, "border-width")
        .or_else(|| {
            if allow_stroke_alias {
                get_attr_f32(elem, "stroke-width")
            } else {
                None
            }
        })
        .or(sh_w)
        .unwrap_or(0.0);
    (color, width)
}

pub(super) fn parse_shadow_shorthand(s: &str) -> Option<ShadowSpec> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed == "none" {
        return None;
    }
    let color_idx = trimmed
        .find('#')
        .or_else(|| trimmed.find("rgba("))
        .or_else(|| trimmed.find("rgb("));
    let (nums_part, color) = match color_idx {
        Some(idx) => (trimmed[..idx].trim(), trimmed[idx..].trim().to_string()),
        None => (trimmed, "#00000080".to_string()),
    };
    let nums: Vec<f32> = nums_part
        .split_whitespace()
        .filter_map(parse_px_f32)
        .collect();
    if nums.len() < 2 {
        return None;
    }
    Some(ShadowSpec {
        color,
        offset_x: nums[0],
        offset_y: nums[1],
        blur: nums.get(2).copied().unwrap_or(4.0),
    })
}

pub(super) fn parse_dash_array(val: Option<&str>) -> Option<Vec<f32>> {
    let nums: Vec<f32> = val?
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.is_empty() { None } else { Some(nums) }
}

pub(super) fn parse_font_weight(val: Option<&str>) -> FontWeightSpec {
    val.and_then(FontWeightSpec::from_str_loose)
        .unwrap_or(FontWeightSpec::Normal)
}

pub(super) fn parse_easing_attr(val: Option<&str>) -> Easing {
    match val {
        Some("ease_in") | Some("ease-in") => Easing::EaseIn,
        Some("ease_out") | Some("ease-out") => Easing::EaseOut,
        Some("ease_in_out") | Some("ease-in-out") => Easing::EaseInOut,
        Some("ease_in_quad") | Some("ease-in-quad") => Easing::EaseInQuad,
        Some("ease_out_quad") | Some("ease-out-quad") => Easing::EaseOutQuad,
        Some("ease_in_out_quad") | Some("ease-in-out-quad") => Easing::EaseInOutQuad,
        Some("ease_in_expo") | Some("ease-in-expo") => Easing::EaseInExpo,
        Some("ease_out_expo") | Some("ease-out-expo") => Easing::EaseOutExpo,
        Some("ease_in_out_expo") | Some("ease-in-out-expo") => Easing::EaseInOutExpo,
        Some("ease_in_back") | Some("ease-in-back") => Easing::EaseInBack,
        Some("ease_out_back") | Some("ease-out-back") => Easing::EaseOutBack,
        Some("ease_in_out_back") | Some("ease-in-out-back") => Easing::EaseInOutBack,
        Some("ease_out_bounce") | Some("ease-out-bounce") => Easing::EaseOutBounce,
        Some("cubic_bezier") | Some("cubic-bezier") => Easing::CubicBezier,
        Some("spring") => Easing::Spring,
        _ => Easing::Linear,
    }
}

fn clean_inline_text_node(raw: &str) -> String {
    if !raw.contains('\n') && !raw.contains('\r') {
        return raw.to_string();
    }
    let trimmed_start = raw.trim_start_matches(['\n', '\r', ' ', '\t']);
    let had_leading_inline_space =
        !raw.starts_with('\n') && !raw.starts_with('\r') && raw.starts_with(char::is_whitespace);
    let trimmed = trimmed_start.trim_end_matches(['\n', '\r', ' ', '\t']);
    if trimmed.is_empty() {
        return String::new();
    }
    let had_trailing_inline_space =
        !raw.ends_with('\n') && !raw.ends_with('\r') && raw.ends_with(char::is_whitespace);
    let middle = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    if had_leading_inline_space {
        out.push(' ');
    }
    out.push_str(&middle);
    if had_trailing_inline_space {
        out.push(' ');
    }
    out
}

pub(super) fn parse_inline_text_spans(elem: &ElementRef) -> (String, Vec<TextSpan>) {
    let has_inline_elem = elem.children().any(|c| {
        ElementRef::wrap(c).is_some_and(|el| matches!(el.value().name(), "span" | "b" | "strong"))
    });
    if !has_inline_elem {
        let mut content = get_attr_str(elem, "content")
            .or_else(|| get_attr_str(elem, "text"))
            .unwrap_or_default();
        if content.is_empty() {
            let inner: String = elem.text().collect();
            content = inner.trim().to_string();
        }
        return (content, Vec::new());
    }

    let mut spans = Vec::new();
    for node in elem.children() {
        match node.value() {
            scraper::Node::Text(t) => {
                let cleaned = clean_inline_text_node(t.text.as_ref());
                if !cleaned.is_empty() {
                    spans.push(TextSpan {
                        text: cleaned,
                        color: None,
                        font_weight: None,
                        font_family: None,
                        font_size: None,
                    });
                }
            }
            scraper::Node::Element(_) => {
                if let Some(el) = ElementRef::wrap(node) {
                    let tag = el.value().name();
                    if matches!(tag, "span" | "b" | "strong") {
                        let text: String = el.text().collect();
                        if text.is_empty() {
                            continue;
                        }
                        let color =
                            get_attr_str(&el, "color").or_else(|| get_attr_str(&el, "fill"));
                        let font_weight = if tag == "b" || tag == "strong" {
                            Some(FontWeightSpec::Bold)
                        } else {
                            get_attr_str(&el, "font-weight").map(|w| parse_font_weight(Some(&w)))
                        };
                        let font_family =
                            get_attr_str(&el, "font-family").or_else(|| get_attr_str(&el, "font"));
                        let font_size =
                            get_attr_f32(&el, "font-size").or_else(|| get_attr_f32(&el, "size"));
                        spans.push(TextSpan {
                            text,
                            color,
                            font_weight,
                            font_family,
                            font_size,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    (String::new(), spans)
}


pub(super) fn parse_fit(val: Option<&str>) -> FitSpec {
    match val {
        Some("contain") => FitSpec::Contain,
        Some("fill") => FitSpec::Fill,
        _ => FitSpec::Cover,
    }
}

pub(super) fn parse_align(val: Option<&str>) -> Option<AlignSpec> {
    match val {
        Some("start") | Some("flex_start") | Some("flex-start") => Some(AlignSpec::Start),
        Some("center") => Some(AlignSpec::Center),
        Some("end") | Some("flex_end") | Some("flex-end") => Some(AlignSpec::End),
        Some("space_between") | Some("space-between") => Some(AlignSpec::SpaceBetween),
        Some("space_around") | Some("space-around") => Some(AlignSpec::SpaceAround),
        Some("stretch") => Some(AlignSpec::Stretch),
        _ => None,
    }
}

pub(super) fn parse_anchor(val: Option<&str>) -> AnchorSpec {
    match val {
        Some("top_center") | Some("top-center") => AnchorSpec::TopCenter,
        Some("top_right") | Some("top-right") => AnchorSpec::TopRight,
        Some("center_left") | Some("center-left") => AnchorSpec::CenterLeft,
        Some("center") => AnchorSpec::Center,
        Some("center_right") | Some("center-right") => AnchorSpec::CenterRight,
        Some("bottom_left") | Some("bottom-left") => AnchorSpec::BottomLeft,
        Some("bottom_center") | Some("bottom-center") => AnchorSpec::BottomCenter,
        Some("bottom_right") | Some("bottom-right") => AnchorSpec::BottomRight,
        _ => AnchorSpec::TopLeft,
    }
}

fn lookup_style_key<'a>(style: &'a str, key: &str) -> Option<&'a str> {
    let mut found = None;
    let mut depth = 0usize;
    let mut start = 0usize;
    let bytes = style.as_bytes();
    for i in 0..=bytes.len() {
        let at_end = i == bytes.len();
        if !at_end {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if at_end || (bytes[i] == b';' && depth == 0) {
            let decl = style[start..i].trim();
            if let Some((k, v)) = decl.split_once(':') {
                if k.trim().eq_ignore_ascii_case(key) {
                    let val = v.trim();
                    if !val.is_empty() {
                        found = Some(val);
                    }
                }
            }
            start = i + 1;
        }
    }
    found
}

fn get_style_prop(elem: &ElementRef, name: &str) -> Option<String> {
    let style = elem.value().attr("style")?;
    if let Some(v) = lookup_style_key(style, name) {
        return Some(v.to_string());
    }
    let alias = match name {
        "background" => Some("background-color"),
        "x" => Some("left"),
        "y" => Some("top"),
        "radius" => Some("border-radius"),
        "layout" => Some("flex-direction"),
        _ => None,
    }?;
    lookup_style_key(style, alias).map(|v| v.to_string())
}

pub(super) fn get_attr_str(elem: &ElementRef, name: &str) -> Option<String> {
    if let Some(v) = elem.value().attr(name) {
        return Some(v.to_string());
    }
    get_style_prop(elem, name)
}

pub(super) fn get_attr_f32(elem: &ElementRef, name: &str) -> Option<f32> {
    if let Some(v) = elem.value().attr(name) {
        return v.trim().parse::<f32>().ok();
    }
    let style_val = get_style_prop(elem, name)?;
    let trimmed = style_val.trim();
    let num = trimmed
        .strip_suffix("px")
        .or_else(|| trimmed.strip_suffix("PX"))
        .unwrap_or(trimmed)
        .trim();
    num.parse::<f32>().ok()
}

