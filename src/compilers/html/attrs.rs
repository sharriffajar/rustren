use scraper::ElementRef;

use crate::schema::*;

pub(super) fn parse_gradient_from_str(s: &str) -> Option<LinearGradientSpec> {
    let s = s.trim();
    let (kind, inner) = if let Some(rest) = s.strip_prefix("linear-gradient(").and_then(|r| r.strip_suffix(')')) {
        (GradientTypeSpec::Linear, rest.trim())
    } else {
        let rest = s.strip_prefix("radial-gradient(").and_then(|r| r.strip_suffix(')'))?;
        (GradientTypeSpec::Radial, rest.trim())
    };
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    let first = *parts.first()?;

    let (mut angle, mut cx, mut cy, mut color_idx) = (0.0f32, None, None, 0usize);
    if kind == GradientTypeSpec::Linear {
        if let Some(a) = first.strip_suffix("deg").and_then(|v| v.trim().parse::<f32>().ok()) {
            angle = a;
            color_idx = 1;
        } else if let Some(a) = match first {
            "to right" => Some(0.0),
            "to bottom" => Some(90.0),
            "to left" => Some(180.0),
            "to top" => Some(270.0),
            "to bottom right" | "to right bottom" => Some(45.0),
            _ => None,
        } {
            angle = a;
            color_idx = 1;
        }
    } else {
        let lower = first.to_ascii_lowercase();
        if lower.starts_with("circle") || lower.starts_with("ellipse") || lower.starts_with("at ") {
            if let Some(at_pos) = lower.find("at ") {
                let mut coords = lower[at_pos + 3..].split_whitespace();
                let parse_pct = |t: Option<&str>| t?.strip_suffix('%')?.parse::<f32>().ok().map(|p| p / 100.0);
                cx = parse_pct(coords.next());
                cy = parse_pct(coords.next());
            }
            color_idx = 1;
        }
    }

    let color_parts = &parts[color_idx..];
    if color_parts.is_empty() {
        return None;
    }
    let count = color_parts.len();
    let stops: Vec<GradientStopSpec> = color_parts
        .iter()
        .enumerate()
        .filter_map(|(i, cp)| {
            let mut toks = cp.split_whitespace();
            let color = toks.next()?.to_string();
            let offset = match toks.next().and_then(|t| t.strip_suffix('%')) {
                Some(p) => p.parse::<f32>().unwrap_or(0.0) / 100.0,
                None if count == 1 => 0.0,
                None => i as f32 / (count - 1) as f32,
            };
            Some(GradientStopSpec { offset, color })
        })
        .collect();

    Some(LinearGradientSpec {
        kind,
        from: stops.first().map(|s| s.color.clone()),
        to: stops.last().map(|s| s.color.clone()),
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

fn split_css_color(s: &str) -> (&str, Option<&str>) {
    let t = s.trim();
    match t.find('#').or_else(|| t.find("rgba(")).or_else(|| t.find("rgb(")) {
        Some(idx) => (t[..idx].trim(), Some(t[idx..].trim())),
        None => (t, None),
    }
}

/// Resolve per-side `(top, right, bottom, left)` box spacing from shorthand + axis + side attributes.
pub(super) fn resolve_box_sides(
    elem: &ElementRef,
    prefix: &str,
) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>) {
    let vals: Vec<f32> = get_attr_str(elem, prefix)
        .map(|v| v.split_whitespace().filter_map(parse_px_f32).collect())
        .unwrap_or_default();
    let (mut t, mut r, mut b, mut l) = match vals.as_slice() {
        [a] => (Some(*a), Some(*a), Some(*a), Some(*a)),
        [v, h] => (Some(*v), Some(*h), Some(*v), Some(*h)),
        [top, h, bot] => (Some(*top), Some(*h), Some(*bot), Some(*h)),
        [top, right, bot, left] => (Some(*top), Some(*right), Some(*bot), Some(*left)),
        _ => (None, None, None, None),
    };
    if let Some(vx) = get_attr_f32(elem, &format!("{prefix}-x")) { l = Some(vx); r = Some(vx); }
    if let Some(vy) = get_attr_f32(elem, &format!("{prefix}-y")) { t = Some(vy); b = Some(vy); }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-top")) { t = Some(v); }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-right")) { r = Some(v); }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-bottom")) { b = Some(v); }
    if let Some(v) = get_attr_f32(elem, &format!("{prefix}-left")) { l = Some(v); }
    (t, r, b, l)
}

pub(super) fn resolve_border_style(elem: &ElementRef, allow_stroke_alias: bool) -> (Option<String>, f32) {
    let (sh_w, sh_c) = get_attr_str(elem, "border")
        .map(|s| {
            let (prefix, color) = split_css_color(&s);
            (prefix.split_whitespace().find_map(parse_px_f32), color.map(str::to_string))
        })
        .unwrap_or((None, None));
    let color = get_attr_str(elem, "border-color")
        .or_else(|| allow_stroke_alias.then(|| get_attr_str(elem, "stroke")).flatten())
        .or(sh_c);
    let width = get_attr_f32(elem, "border-width")
        .or_else(|| allow_stroke_alias.then(|| get_attr_f32(elem, "stroke-width")).flatten())
        .or(sh_w)
        .unwrap_or(0.0);
    (color, width)
}

/// Resolve color + gradient attributes for shapes/containers, supporting CSS gradients in color attrs.
pub(super) fn resolve_color_and_gradient(
    elem: &ElementRef,
    color_attrs: &[&str],
) -> (Option<String>, Option<LinearGradientSpec>) {
    let mut gradient = get_attr_str(elem, "gradient").and_then(|g| parse_gradient_from_str(&g));
    let raw = attr_str(elem, color_attrs);
    let color = match raw {
        Some(c) if c.trim().starts_with("linear-gradient(") || c.trim().starts_with("radial-gradient(") => {
            gradient = parse_gradient_from_str(&c);
            None
        }
        other => other,
    };
    (color, gradient)
}

pub(super) fn parse_shadow_shorthand(s: &str) -> Option<ShadowSpec> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed == "none" {
        return None;
    }
    let (nums_part, color) = split_css_color(trimmed);
    let nums: Vec<f32> = nums_part.split_whitespace().filter_map(parse_px_f32).collect();
    (nums.len() >= 2).then(|| ShadowSpec {
        color: color.unwrap_or("#00000080").to_string(),
        offset_x: nums[0],
        offset_y: nums[1],
        blur: nums.get(2).copied().unwrap_or(4.0),
    })
}

pub(super) fn parse_dash_array(val: Option<&str>) -> Option<Vec<f32>> {
    let nums: Vec<f32> = val?
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    (!nums.is_empty()).then_some(nums)
}

pub(super) fn parse_font_weight(val: Option<&str>) -> FontWeightSpec {
    val.and_then(FontWeightSpec::from_str_loose).unwrap_or(FontWeightSpec::Normal)
}

pub(super) fn parse_easing_attr(val: Option<&str>) -> Easing {
    let Some(s) = val else { return Easing::Linear };
    match s.replace('-', "_").as_str() {
        "ease_in" => Easing::EaseIn,
        "ease_out" => Easing::EaseOut,
        "ease_in_out" => Easing::EaseInOut,
        "ease_in_quad" => Easing::EaseInQuad,
        "ease_out_quad" => Easing::EaseOutQuad,
        "ease_in_out_quad" => Easing::EaseInOutQuad,
        "ease_in_expo" => Easing::EaseInExpo,
        "ease_out_expo" => Easing::EaseOutExpo,
        "ease_in_out_expo" => Easing::EaseInOutExpo,
        "ease_in_back" => Easing::EaseInBack,
        "ease_out_back" => Easing::EaseOutBack,
        "ease_in_out_back" => Easing::EaseInOutBack,
        "ease_out_bounce" => Easing::EaseOutBounce,
        "cubic_bezier" => Easing::CubicBezier,
        "spring" => Easing::Spring,
        _ => Easing::Linear,
    }
}

fn clean_inline_text_node(raw: &str) -> String {
    if !raw.contains(['\n', '\r']) {
        return raw.to_string();
    }
    let trimmed = raw.trim_matches(['\n', '\r', ' ', '\t']);
    if trimmed.is_empty() {
        return String::new();
    }
    let lead = !raw.starts_with(['\n', '\r']) && raw.starts_with(char::is_whitespace);
    let trail = !raw.ends_with(['\n', '\r']) && raw.ends_with(char::is_whitespace);
    let middle = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}{}{}", if lead { " " } else { "" }, middle, if trail { " " } else { "" })
}

pub(super) fn parse_inline_text_spans(elem: &ElementRef) -> (String, Vec<TextSpan>) {
    let has_inline = elem
        .children()
        .filter_map(ElementRef::wrap)
        .any(|el| matches!(el.value().name(), "span" | "b" | "strong"));
    if !has_inline {
        let mut content = attr_str(elem, &["content", "text"]).unwrap_or_default();
        if content.is_empty() {
            content = elem.text().collect::<String>().trim().to_string();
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
                if let Some(el) = ElementRef::wrap(node)
                    && matches!(el.value().name(), "span" | "b" | "strong")
                {
                    let text: String = el.text().collect();
                    if text.is_empty() {
                        continue;
                    }
                    let tag = el.value().name();
                    spans.push(TextSpan {
                        text,
                        color: attr_str(&el, &["color", "fill"]),
                        font_weight: if tag == "b" || tag == "strong" {
                            Some(FontWeightSpec::Bold)
                        } else {
                            get_attr_str(&el, "font-weight").map(|w| parse_font_weight(Some(&w)))
                        },
                        font_family: attr_str(&el, &["font-family", "font"]),
                        font_size: attr_f32(&el, &["font-size", "size"]),
                    });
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
    Some(match val?.replace('-', "_").as_str() {
        "start" | "flex_start" => AlignSpec::Start,
        "center" => AlignSpec::Center,
        "end" | "flex_end" => AlignSpec::End,
        "space_between" => AlignSpec::SpaceBetween,
        "space_around" => AlignSpec::SpaceAround,
        "stretch" => AlignSpec::Stretch,
        _ => return None,
    })
}

pub(super) fn parse_anchor(val: Option<&str>) -> AnchorSpec {
    let Some(s) = val else { return AnchorSpec::TopLeft };
    match s.replace('-', "_").as_str() {
        "top_center" => AnchorSpec::TopCenter,
        "top_right" => AnchorSpec::TopRight,
        "center_left" => AnchorSpec::CenterLeft,
        "center" => AnchorSpec::Center,
        "center_right" => AnchorSpec::CenterRight,
        "bottom_left" => AnchorSpec::BottomLeft,
        "bottom_center" => AnchorSpec::BottomCenter,
        "bottom_right" => AnchorSpec::BottomRight,
        _ => AnchorSpec::TopLeft,
    }
}

fn lookup_style_key<'a>(style: &'a str, key: &str) -> Option<&'a str> {
    let mut found = None;
    let (mut depth, mut start) = (0usize, 0usize);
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
            if let Some((k, v)) = style[start..i].trim().split_once(':')
                && k.trim().eq_ignore_ascii_case(key)
                && !v.trim().is_empty()
            {
                found = Some(v.trim());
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
        "background" => "background-color",
        "x" => "left",
        "y" => "top",
        "radius" => "border-radius",
        "layout" => "flex-direction",
        _ => return None,
    };
    lookup_style_key(style, alias).map(str::to_string)
}

pub(super) fn get_attr_str(elem: &ElementRef, name: &str) -> Option<String> {
    elem.value().attr(name).map(str::to_string).or_else(|| get_style_prop(elem, name))
}

pub(super) fn get_attr_f32(elem: &ElementRef, name: &str) -> Option<f32> {
    if let Some(v) = elem.value().attr(name) {
        return v.trim().parse::<f32>().ok();
    }
    let style_val = get_style_prop(elem, name)?;
    let t = style_val.trim();
    t.strip_suffix("px").or_else(|| t.strip_suffix("PX")).unwrap_or(t).trim().parse::<f32>().ok()
}

pub(super) fn attr_str(elem: &ElementRef, names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| get_attr_str(elem, n))
}

pub(super) fn attr_f32(elem: &ElementRef, names: &[&str]) -> Option<f32> {
    names.iter().find_map(|n| get_attr_f32(elem, n))
}

pub(super) fn attr_flag(elem: &ElementRef, names: &[&str]) -> bool {
    names.iter().any(|n| get_attr_str(elem, n).is_some())
}

pub(super) fn attr_bool(elem: &ElementRef, names: &[&str]) -> bool {
    for n in names {
        if let Some(val) = get_attr_str(elem, n) {
            let v = val.trim().to_ascii_lowercase();
            return !matches!(v.as_str(), "false" | "0" | "no" | "off");
        }
    }
    false
}
