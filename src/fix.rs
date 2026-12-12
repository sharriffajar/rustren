//! Safe, conservative auto-fixes for common AI-authoring mistakes in scenes.
//!
//! Each fix is only applied when the intent is unambiguous:
//! - numeric fields authored as strings with a `px`/`s` suffix (`"48px"` -> `48`)
//! - named CSS colors (`"white"`) or shorthand hex (`"#F00"`) -> long hex (`"#FFFFFF"`)
//! - an invalid `position` value (`"center"`) moves the intent into `anchor`

use serde_json::Value;

/// A single applied fix, in machine-readable form.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AppliedFix {
    pub path: String,
    pub field: String,
    pub before: String,
    pub after: String,
}

const NUMERIC_FIELDS: &[&str] = &[
    "x", "y", "width", "height", "radius", "cx", "cy", "r", "opacity", "scale", "scale_x",
    "scale_y", "pivot_x", "pivot_y", "focal_x", "focal_y", "luma_key", "rotation", "border_width",
    "font_size", "line_height", "letter_spacing", "blur", "skew_x", "skew_y", "rotate_x",
    "rotate_y", "perspective", "z_index", "z", "grain", "vignette", "halftone", "clip_feather",
    "path_progress", "stroke_dashoffset", "overlap_secs", "flex_grow", "margin", "margin_top",
    "margin_right", "margin_bottom", "margin_left", "start_sec", "end_sec", "duration_secs",
    "offset_x", "offset_y", "stagger_secs", "speed", "gravity", "spread", "angle", "size",
    "bar_gap", "volume", "playback_rate", "trim_start_sec", "trim_end_sec", "fade_in_secs",
    "fade_out_secs", "padding", "padding_top", "padding_right", "padding_bottom", "padding_left",
    "gap", "row_gap", "column_gap", "from_sec", "to_sec",
];

const COLOR_FIELDS: &[&str] = &[
    "color", "background", "border_color", "fill", "stroke", "shadow_color",
];

const HTML_NUMERIC_ATTRS: &[&str] = &[
    "x", "y", "width", "height", "radius", "border-radius", "cx", "cy", "r", "opacity", "scale",
    "scale-x", "scale-y", "pivot-x", "pivot-y", "focal-x", "focal-y", "luma-key", "rotation",
    "border-width", "stroke-width", "font-size", "line-height", "letter-spacing", "blur",
    "shadow-blur", "shadow-x", "shadow-y", "skew-x", "skew-y", "rotate-x", "rotate-y",
    "perspective", "z-index", "z", "grain", "vignette", "halftone", "path-progress",
    "stroke-dashoffset", "overlap", "overlap-secs", "flex-grow", "margin", "margin-top",
    "margin-right", "margin-bottom", "margin-left", "start", "start-sec", "end", "end-sec",
    "duration", "duration-secs", "stagger", "speed", "gravity", "spread", "angle", "size",
    "bar-gap", "volume", "playback-rate", "trim-start", "trim-end", "fade-in", "fade-out",
    "padding", "padding-top", "padding-right", "padding-bottom", "padding-left", "gap", "row-gap",
    "column-gap", "max-width", "opacity-threshold",
];

const HTML_COLOR_ATTRS: &[&str] = &[
    "color", "background", "bg", "border-color", "fill", "stroke", "shadow-color", "outline-color",
];

/// Minimal named-color map for the names most often produced by LLMs.
pub(crate) fn named_color_to_hex(name: &str) -> Option<&'static str> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "white" => "#FFFFFF",
        "black" => "#000000",
        "red" => "#FF0000",
        "green" => "#008000",
        "blue" => "#0000FF",
        "yellow" => "#FFFF00",
        "orange" => "#FFA500",
        "purple" => "#800080",
        "gray" | "grey" => "#808080",
        "transparent" => "#00000000",
        "cyan" | "aqua" => "#00FFFF",
        "magenta" | "fuchsia" => "#FF00FF",
        "silver" => "#C0C0C0",
        "navy" => "#000080",
        "teal" => "#008080",
        "lime" => "#00FF00",
        "maroon" => "#800000",
        "olive" => "#808000",
        "pink" => "#FFC0CB",
        _ => return None,
    })
}

/// Strip a trailing CSS/time unit (`px`, `deg`, `%`, `s`) when present.
pub(crate) fn strip_unit_suffix(s: &str) -> Option<&str> {
    let t = s.trim();
    ["px", "deg", "%", "s"]
        .into_iter()
        .find_map(|u| t.strip_suffix(u))
        .map(str::trim)
}

fn strip_numeric_units(s: &str) -> Option<f64> {
    strip_unit_suffix(s)
        .unwrap_or(s.trim())
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn is_hex_color(s: &str) -> bool {
    let body = s.trim().strip_prefix('#').unwrap_or(s.trim());
    matches!(body.len(), 3 | 4 | 6 | 8) && body.chars().all(|c| c.is_ascii_hexdigit())
}

fn normalize_color(s: &str) -> Option<String> {
    if !is_hex_color(s) {
        return named_color_to_hex(s).map(str::to_string);
    }
    let body = s.trim().strip_prefix('#')?;
    if !matches!(body.len(), 3 | 4) {
        return None;
    }
    let expanded: String = body.chars().flat_map(|c| [c, c]).collect();
    Some(format!("#{}", expanded.to_ascii_uppercase()))
}

fn anchor_from_position(v: &str) -> Option<&'static str> {
    match v.trim().to_ascii_lowercase().as_str() {
        "center" | "middle" | "centre" => Some("center"),
        "top" => Some("top_center"),
        "bottom" => Some("bottom_center"),
        "left" => Some("center_left"),
        "right" => Some("center_right"),
        _ => None,
    }
}

/// Walk a JSON value and apply safe fixes, collecting them into `applied`.
pub fn fix_json_value(root: &mut Value) -> Vec<AppliedFix> {
    let mut applied = Vec::new();
    walk(root, "root", &mut applied);
    applied
}

fn walk(node: &mut Value, path: &str, applied: &mut Vec<AppliedFix>) {
    match node {
        Value::Object(map) => {
            for &key in NUMERIC_FIELDS {
                if let Some(Value::String(s)) = map.get(key)
                    && let Some(n) = strip_numeric_units(s)
                {
                    let before = s.clone();
                    let after_val = if n.fract() == 0.0 && n.abs() < 9.0e15 {
                        Value::from(n as i64)
                    } else {
                        Value::from(n)
                    };
                    let after = after_val.to_string();
                    map.insert(key.to_string(), after_val);
                    applied.push(AppliedFix { path: path.into(), field: key.into(), before, after });
                }
            }

            for &key in COLOR_FIELDS {
                if let Some(Value::String(s)) = map.get(key)
                    && let Some(after) = normalize_color(s)
                {
                    let before = s.clone();
                    map.insert(key.to_string(), Value::String(after.clone()));
                    applied.push(AppliedFix { path: path.into(), field: key.into(), before, after });
                }
            }

            if let Some(Value::String(pos)) = map.get("position")
                && let Some(anchor) = anchor_from_position(pos)
            {
                let before = pos.clone();
                map.remove("position");
                map.entry("anchor".to_string())
                    .or_insert_with(|| Value::String(anchor.to_string()));
                applied.push(AppliedFix {
                    path: path.into(),
                    field: "position".into(),
                    before,
                    after: format!("anchor: \"{anchor}\""),
                });
            }

            for (k, v) in map.iter_mut() {
                walk(v, &format!("{path}.{k}"), applied);
            }
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter_mut().enumerate() {
                walk(v, &format!("{path}[{i}]"), applied);
            }
        }
        _ => {}
    }
}

/// Apply fixes to a raw JSON string. When nothing needs fixing the original text
/// is returned byte-for-byte.
pub fn fix_json_str(raw: &str) -> Option<(String, Vec<AppliedFix>)> {
    let mut root: Value = serde_json::from_str(raw).ok()?;
    let applied = fix_json_value(&mut root);
    if applied.is_empty() {
        return Some((raw.to_string(), applied));
    }
    Some((serde_json::to_string_pretty(&root).ok()?, applied))
}

struct HtmlAttr<'a> {
    leading_ws: &'a str,
    name: &'a str,
    value: Option<&'a str>,
    quote: Option<char>,
}

fn parse_html_attrs(body: &str) -> Vec<HtmlAttr<'_>> {
    let bytes = body.as_bytes();
    let n = bytes.len();
    let mut attrs = Vec::new();
    let mut i = 0;

    while i < n {
        let ws_start = i;
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let leading_ws = &body[ws_start..i];
        if i >= n {
            if !leading_ws.is_empty() {
                attrs.push(HtmlAttr { leading_ws, name: "", value: None, quote: None });
            }
            break;
        }

        let name_start = i;
        while i < n && !matches!(bytes[i], b'=' | b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>') {
            i += 1;
        }
        let name = &body[name_start..i];
        if name.is_empty() {
            attrs.push(HtmlAttr { leading_ws, name: &body[i..i + 1], value: None, quote: None });
            i += 1;
            continue;
        }
        if i >= n || bytes[i] != b'=' {
            attrs.push(HtmlAttr { leading_ws, name, value: None, quote: None });
            continue;
        }
        i += 1;

        let (value, quote) = match bytes.get(i) {
            Some(&q @ (b'"' | b'\'')) => {
                let vstart = i + 1;
                i += 1;
                while i < n && bytes[i] != q {
                    i += 1;
                }
                let v = &body[vstart..i];
                i = (i + 1).min(n);
                (Some(v), Some(char::from(q)))
            }
            _ => {
                let vstart = i;
                while i < n && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'>') {
                    i += 1;
                }
                (Some(&body[vstart..i]), None)
            }
        };
        attrs.push(HtmlAttr { leading_ws, name, value, quote });
    }
    attrs
}

fn render_attr(name: &str, value: &str, quote: Option<char>) -> String {
    match quote {
        Some(q) => format!("{name}={q}{value}{q}"),
        None => format!("{name}={value}"),
    }
}

fn fix_html_attrs(tag: &str, path: &str, applied: &mut Vec<AppliedFix>) -> String {
    let mut out = String::with_capacity(tag.len() + 32);

    for attr in parse_html_attrs(tag) {
        out.push_str(attr.leading_ws);
        let Some(value) = attr.value else {
            out.push_str(attr.name);
            continue;
        };
        let lower = attr.name.to_ascii_lowercase();

        let replacement: Option<(String, String, Option<char>, String, String)> =
            if let Some(kebab) = crate::source_map::kebab_case_for(&lower) {
                Some((kebab.into(), value.into(), attr.quote, attr.name.into(), kebab.into()))
            } else if HTML_NUMERIC_ATTRS.contains(&lower.as_str())
                && let Some(raw_num) = strip_unit_suffix(value)
                && let Ok(num) = raw_num.parse::<f64>()
            {
                let after = if num.fract() == 0.0 && num.abs() < 9.0e15 {
                    format!("{}", num as i64)
                } else {
                    format!("{num}")
                };
                (after != value).then(|| {
                    (attr.name.into(), after.clone(), attr.quote, value.into(), after)
                })
            } else if HTML_COLOR_ATTRS.contains(&lower.as_str())
                && let Some(hex) = normalize_color(value)
            {
                Some((attr.name.into(), hex.clone(), attr.quote, value.into(), hex))
            } else if lower == "position"
                && let Some(anchor) = anchor_from_position(value)
            {
                Some((
                    "anchor".into(),
                    anchor.into(),
                    attr.quote.or(Some('"')),
                    value.into(),
                    format!("anchor=\"{anchor}\""),
                ))
            } else {
                None
            };

        if let Some((new_name, new_val, q, before, after)) = replacement {
            applied.push(AppliedFix {
                path: path.into(),
                field: attr.name.into(),
                before,
                after,
            });
            out.push_str(&render_attr(&new_name, &new_val, q));
        } else {
            out.push_str(&render_attr(attr.name, value, attr.quote));
        }
    }
    out
}

/// Apply conservative fixes to a raw HTML scene string, preserving tag structure,
/// whitespace, and comments verbatim.
pub fn fix_html_str(raw: &str) -> (String, Vec<AppliedFix>) {
    let mut applied = Vec::new();
    let bytes = raw.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n + 64);
    let mut i = 0;
    let mut tag_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut svg_depth = 0usize;

    while i < n {
        if bytes[i] != b'<' {
            let start = i;
            i += 1;
            while i < n && bytes[i] != b'<' {
                i += 1;
            }
            out.push_str(&raw[start..i]);
            continue;
        }
        let start = i;
        i += 1;
        let mut in_quote: Option<u8> = None;
        while i < n {
            let b = bytes[i];
            if let Some(q) = in_quote {
                if b == q { in_quote = None; }
            } else if b == b'"' || b == b'\'' {
                in_quote = Some(b);
            } else if b == b'>' {
                i += 1;
                break;
            }
            i += 1;
        }
        let tag = &raw[start..i];
        let is_closing = tag.starts_with("</");
        let name_from = if is_closing { 2 } else { 1 }.min(tag.len());
        let name_end = tag[name_from..]
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .map(|p| p + name_from)
            .unwrap_or(tag.len());
        let tag_name = tag[name_from..name_end].trim();
        if tag.starts_with("<!") || tag.starts_with("<?") || tag_name.is_empty() {
            out.push_str(tag);
            continue;
        }

        let is_svg = tag_name.eq_ignore_ascii_case("svg");
        if is_svg {
            if is_closing {
                svg_depth = svg_depth.saturating_sub(1);
            } else if !tag.trim_end().ends_with("/>") {
                svg_depth += 1;
            }
        }
        if is_svg || svg_depth > 0 {
            out.push_str(tag);
            continue;
        }

        let index = tag_index.entry(tag_name.to_string()).or_insert(0);
        let path = format!("{tag_name}[{index}]");
        *index += 1;

        let body_end = tag
            .rfind('>')
            .map(|p| if tag[..p].ends_with('/') { p - 1 } else { p })
            .unwrap_or(tag.len());
        if body_end <= name_end {
            out.push_str(tag);
            continue;
        }
        out.push_str(&tag[..name_end]);
        out.push_str(&fix_html_attrs(&tag[name_end..body_end], &path, &mut applied));
        out.push_str(&tag[body_end..]);
    }
    (out, applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_paths_are_indexed_per_tag_name() {
        let raw =
            r##"<scene width="640"><rect x="10px" y="20px"/><rect x="30px" color="red"/></scene>"##;
        let (_, applied) = fix_html_str(raw);
        assert_eq!(applied[0].path, "rect[0]");
        assert_eq!(applied[1].path, "rect[0]");
        assert_eq!(applied[2].path, "rect[1]");
    }

    #[test]
    fn fixes_numeric_units_and_named_colors() {
        let raw = r##"{"canvas":{"width":"1280px","height":"720px","fps":30,"duration_secs":"2.0s"},"layers":[{"type":"rect","x":"0px","y":"0px","width":"100px","height":"100px","color":"white"}]}"##;
        let (fixed, applied) = fix_json_str(raw).unwrap();
        assert!(applied.iter().any(|f| f.path == "root.canvas" && f.field == "width" && f.after == "1280"));
        assert!(applied.iter().any(|f| f.path == "root.layers[0]" && f.field == "color" && f.after == "#FFFFFF"));
        let v: Value = serde_json::from_str(&fixed).unwrap();
        assert_eq!(v["canvas"]["width"], 1280);
        assert_eq!(v["layers"][0]["color"], "#FFFFFF");
    }

    #[test]
    fn expands_shorthand_hex_colors() {
        let raw = r##"{"canvas":{"background":"#FFF"},"layers":[{"type":"rect","color":"#F00","border_color":"#0f08"}]}"##;
        let (fixed, applied) = fix_json_str(raw).unwrap();
        let v: Value = serde_json::from_str(&fixed).unwrap();
        assert_eq!(v["canvas"]["background"], "#FFFFFF");
        assert_eq!(v["layers"][0]["color"], "#FF0000");
        assert_eq!(v["layers"][0]["border_color"], "#00FF0088");
        assert_eq!(applied.len(), 3, "{applied:?}");
    }

    #[test]
    fn expands_shorthand_hex_in_html_attributes() {
        let raw = r##"<scene width="640"><rect x="0" y="0" width="20" height="20" color="#F00"/></scene>"##;
        let (fixed, applied) = fix_html_str(raw);
        assert!(fixed.contains(r##"color="#FF0000""##), "{fixed}");
        assert_eq!(applied.len(), 1, "{applied:?}");
        assert_eq!(applied[0].before, "#F00");
    }

    #[test]
    fn moves_invalid_position_into_anchor() {
        let raw = r#"{"layers":[{"type":"text","content":"hi","position":"center"}]}"#;
        let (fixed, applied) = fix_json_str(raw).unwrap();
        let v: Value = serde_json::from_str(&fixed).unwrap();
        let layer = &v["layers"][0];
        assert!(layer.get("position").is_none());
        assert_eq!(layer["anchor"], "center");
        assert!(applied.iter().any(|f| f.field == "position"));
    }

    #[test]
    fn leaves_valid_data_untouched() {
        let raw = r##"{"canvas":{"width":1280},"layers":[{"type":"rect","x":0,"color":"#FFFFFF","position":"absolute"}]}"##;
        let (fixed, applied) = fix_json_str(raw).unwrap();
        assert!(applied.is_empty());
        let v: Value = serde_json::from_str(&fixed).unwrap();
        assert_eq!(v["layers"][0]["color"], "#FFFFFF");
        assert_eq!(v["layers"][0]["position"], "absolute");
    }

    #[test]
    fn fixes_html_numeric_units_and_named_colors() {
        let raw = r#"<scene width="640" height="360" fps="30" duration="2.0">
  <rect x="10px" y="20px" width="100px" height="50px" color="white" border-color="red" />
</scene>"#;
        let (fixed, applied) = fix_html_str(raw);
        assert!(fixed.contains(r##"width="640""##));
        assert!(fixed.contains(r##"x="10""##), "{fixed}");
        assert!(fixed.contains(r##"color="#FFFFFF""##), "{fixed}");
        assert!(fixed.contains(r##"border-color="#FF0000""##), "{fixed}");
        assert!(applied.iter().any(|f| f.field == "x" && f.after == "10"));
        assert!(applied.iter().any(|f| f.field == "color" && f.after == "#FFFFFF"));
        assert!(
            fixed.starts_with("<scene width=\"640\" height=\"360\" fps=\"30\" duration=\"2.0\">\n  <rect"),
            "{fixed}"
        );
        assert!(fixed.ends_with("</scene>"), "{fixed}");
    }

    #[test]
    fn fixes_html_position_into_anchor() {
        let raw = r#"<scene><text x="0" y="0" position="center">hi</text></scene>"#;
        let (fixed, applied) = fix_html_str(raw);
        assert!(!fixed.contains("position="), "{fixed}");
        assert!(fixed.contains(r##"anchor="center""##), "{fixed}");
        assert!(applied.iter().any(|f| f.field == "position" && f.after.contains("center")));
    }

    #[test]
    fn renames_snake_case_html_attributes() {
        let raw = "<scene width=\"640\">\n  <text font_size=\"32\" max_width=\"200\">Hi</text>\n</scene>";
        let (fixed, applied) = fix_html_str(raw);
        assert!(fixed.contains("font-size=\"32\""), "{fixed}");
        assert!(fixed.contains("max-width=\"200\""), "{fixed}");
        assert!(!fixed.contains("font_size"), "{fixed}");
        assert_eq!(applied.len(), 2);
        assert_eq!(applied[0].path, "text[0]");
        assert_eq!(applied[0].after, "font-size");
    }

    #[test]
    fn fixes_attributes_after_a_closing_svg_tag() {
        let raw = "<container>\n  <svg width=\"32\" height=\"32\"><path d=\"M0 0\" /></svg>\n  <text font_size=\"22\">Hi</text>\n</container>";
        let (fixed, applied) = fix_html_str(raw);
        assert!(fixed.contains("font-size=\"22\""), "{fixed}");
        assert_eq!(applied.len(), 1);
    }

    #[test]
    fn leaves_valid_html_untouched() {
        let raw = r##"<scene width="640" height="360"><rect x="10" y="20" color="#FFFFFF" position="absolute" /></scene>"##;
        let (fixed, applied) = fix_html_str(raw);
        assert!(applied.is_empty(), "{applied:?}");
        assert_eq!(fixed, raw);
    }

    #[test]
    fn keeps_html_comments_and_doctype_untouched() {
        let raw = "<!DOCTYPE html><!-- x=\"1px\" --><scene><rect x=\"2px\" /></scene>";
        let (fixed, applied) = fix_html_str(raw);
        assert!(fixed.starts_with("<!DOCTYPE html><!-- x=\"1px\" -->"), "{fixed}");
        assert!(fixed.contains(r##"x="2""##), "{fixed}");
        assert_eq!(applied.len(), 1);
    }

    #[test]
    fn leaves_svg_content_untouched() {
        let raw = r##"<scene><svg x="10" width="200" height="120" src="<svg><radialGradient id="g" cx="18%" cy="22%" r="55%"/></svg>"/><rect x="4px" /></scene>"##;
        let (fixed, applied) = fix_html_str(raw);
        assert!(fixed.contains("cx=\"18%\""), "{fixed}");
        assert!(fixed.contains("x=\"4\""), "{fixed}");
        assert_eq!(applied.len(), 1, "{applied:?}");
    }

    #[test]
    fn does_not_hang_on_unclosed_or_odd_tags() {
        for raw in [
            r#"<scene><text x="1">a<b</text></scene>"#,
            "<scene><text x=\"1\">a<b</text><rect x=\"2px\"/></scene>",
            "<scene></scene>>",
            "<scene></>",
        ] {
            let (fixed, applied) = fix_html_str(raw);
            assert!(!fixed.is_empty());
            let _ = applied;
        }
    }
}
