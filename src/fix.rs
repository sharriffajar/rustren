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
    "x",
    "y",
    "width",
    "height",
    "radius",
    "cx",
    "cy",
    "r",
    "opacity",
    "scale",
    "scale_x",
    "scale_y",
    "pivot_x",
    "pivot_y",
    "focal_x",
    "focal_y",
    "luma_key",
    "rotation",
    "border_width",
    "font_size",
    "line_height",
    "letter_spacing",
    "blur",
    "skew_x",
    "skew_y",
    "rotate_x",
    "rotate_y",
    "perspective",
    "z_index",
    "z",
    "grain",
    "vignette",
    "halftone",
    "clip_feather",
    "path_progress",
    "stroke_dashoffset",
    "overlap_secs",
    "flex_grow",
    "margin",
    "margin_top",
    "margin_right",
    "margin_bottom",
    "margin_left",
    "start_sec",
    "end_sec",
    "duration_secs",
    "offset_x",
    "offset_y",
    "stagger_secs",
    "speed",
    "gravity",
    "spread",
    "angle",
    "size",
    "bar_gap",
    "volume",
    "playback_rate",
    "trim_start_sec",
    "trim_end_sec",
    "fade_in_secs",
    "fade_out_secs",
    "padding",
    "padding_top",
    "padding_right",
    "padding_bottom",
    "padding_left",
    "gap",
    "row_gap",
    "column_gap",
    "from_sec",
    "to_sec",
];

const COLOR_FIELDS: &[&str] = &[
    "color",
    "background",
    "border_color",
    "fill",
    "stroke",
    "shadow_color",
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
    fix_layer_ids(root, "root", &mut applied);
    applied
}

/// Rename `id` -> `name` only on layer objects and their recursive `children`,
/// leaving `audio[].id` (which is a valid schema field) untouched.
fn fix_layer_ids(root: &mut Value, root_path: &str, applied: &mut Vec<AppliedFix>) {
    let Value::Object(map) = root else {
        return;
    };
    let Some(Value::Array(layers)) = map.get_mut("layers") else {
        return;
    };
    for (idx, layer) in layers.iter_mut().enumerate() {
        fix_layer_id_node(layer, &format!("{root_path}.layers[{idx}]"), applied);
    }
}

fn fix_layer_id_node(node: &mut Value, path: &str, applied: &mut Vec<AppliedFix>) {
    let Value::Object(map) = node else {
        return;
    };
    if !map.contains_key("name")
        && let Some(id) = map.remove("id")
    {
        let before = id.to_string();
        let after = format!("name: {before}");
        map.insert("name".to_string(), id);
        applied.push(AppliedFix {
            path: path.into(),
            field: "id".into(),
            before,
            after,
        });
    }
    if let Some(Value::Array(children)) = map.get_mut("children") {
        for (idx, child) in children.iter_mut().enumerate() {
            fix_layer_id_node(child, &format!("{path}.children[{idx}]"), applied);
        }
    }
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
                    applied.push(AppliedFix {
                        path: path.into(),
                        field: key.into(),
                        before,
                        after,
                    });
                }
            }

            for &key in COLOR_FIELDS {
                if let Some(Value::String(s)) = map.get(key)
                    && let Some(after) = normalize_color(s)
                {
                    let before = s.clone();
                    map.insert(key.to_string(), Value::String(after.clone()));
                    applied.push(AppliedFix {
                        path: path.into(),
                        field: key.into(),
                        before,
                        after,
                    });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixes_numeric_units_and_named_colors() {
        let raw = r##"{"canvas":{"width":"1280px","height":"720px","fps":30,"duration_secs":"2.0s"},"layers":[{"type":"rect","x":"0px","y":"0px","width":"100px","height":"100px","color":"white"}]}"##;
        let (fixed, applied) = fix_json_str(raw).unwrap();
        assert!(
            applied
                .iter()
                .any(|f| f.path == "root.canvas" && f.field == "width" && f.after == "1280")
        );
        assert!(
            applied
                .iter()
                .any(|f| f.path == "root.layers[0]" && f.field == "color" && f.after == "#FFFFFF")
        );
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
    fn renames_layer_and_child_id_to_name_but_preserves_audio_id() {
        let raw = r##"{
          "audio":[{"id":"voice","src":"voice.mp3"}],
          "layers":[
            {"id":"root","type":"rect","width":10,"height":10,"color":"#FFFFFF"},
            {"id":"panel","type":"container","children":[
              {"id":"child","type":"text","content":"hi"},
              {"name":"already_named","id":"kept_unknown","type":"rect"}
            ]}
          ]
        }"##;
        let (fixed, applied) = fix_json_str(raw).unwrap();
        let v: Value = serde_json::from_str(&fixed).unwrap();
        assert_eq!(v["audio"][0]["id"], "voice");
        assert!(v["audio"][0].get("name").is_none());
        assert_eq!(v["layers"][0]["name"], "root");
        assert!(v["layers"][0].get("id").is_none());
        assert_eq!(v["layers"][1]["name"], "panel");
        assert_eq!(v["layers"][1]["children"][0]["name"], "child");
        assert!(v["layers"][1]["children"][0].get("id").is_none());
        // An existing `name` wins; the stray `id` is left for unknown-field validation.
        assert_eq!(v["layers"][1]["children"][1]["name"], "already_named");
        assert_eq!(v["layers"][1]["children"][1]["id"], "kept_unknown");
        let paths: Vec<&str> = applied.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "root.layers[0]",
                "root.layers[1]",
                "root.layers[1].children[0]"
            ]
        );
        assert!(applied.iter().all(|f| f.field == "id"));
    }
}
