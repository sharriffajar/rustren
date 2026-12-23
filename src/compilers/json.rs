//! JSON -> CompiledScene compiler with recursive `include` expansion and `{{var|default}}` templates.

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

use super::substitute_variables;
use super::{Compiler, json_scalar_to_string};
use crate::ir::CompiledScene;
use crate::schema::Scene;

const MAX_INCLUDE_DEPTH: usize = 8;

pub struct JsonCompiler;

impl Compiler for JsonCompiler {
    fn compile(&self, path: &Path) -> Result<CompiledScene> {
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read JSON file: {:?}", path))?;
        Ok(CompiledScene::Static(parse_json_scene_with_base(
            &content,
            path.parent(),
            path,
        )?))
    }

    fn format_name(&self) -> &'static str {
        "json"
    }
}

/// Parse a scene JSON string and recursively expand any `include` layer blocks
/// into a self-contained JSON AST (without deserializing into `Scene` yet).
pub fn expand_scene_json(
    content: &str,
    base_dir: Option<&Path>,
    source_path: &Path,
) -> Result<Value> {
    let mut root: Value = serde_json::from_str(content).map_err(|e| {
        anyhow::anyhow!(
            "JSON syntax error in {:?} (line {}, column {}): {}",
            source_path,
            e.line(),
            e.column(),
            e
        )
    })?;

    if let Some(layers) = root.get_mut("layers").and_then(|v| v.as_array_mut()) {
        *layers = expand_json_layers(layers, base_dir, 0, &HashMap::new())?;
    }

    Ok(root)
}

pub fn parse_json_scene_with_base(
    content: &str,
    base_dir: Option<&Path>,
    source_path: &Path,
) -> Result<Scene> {
    let root = expand_scene_json(content, base_dir, source_path)?;

    let mut track = serde_path_to_error::Track::new();
    let de = serde_path_to_error::Deserializer::new(root, &mut track);
    Scene::deserialize(de).map_err(|e| {
        let path = track.path().to_string();
        let loc = json_value_position(content, &path)
            .map(|(line, col)| format!(" (line {line}, column {col})"))
            .unwrap_or_default();
        anyhow::anyhow!(
            "JSON schema error in {:?} at `{}`{}: {}",
            source_path,
            path,
            loc,
            e
        )
    })
}

/// Find the 1-based `(line, column)` of a serde path (e.g. `layers[0].x`) in raw JSON text.
fn json_value_position(content: &str, path: &str) -> Option<(usize, usize)> {
    let bytes = content.as_bytes();
    let mut offsets: Vec<(String, usize)> = Vec::new();

    fn skip_ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    }

    fn scan_string(b: &[u8], i: &mut usize) -> Option<String> {
        if *b.get(*i)? != b'"' {
            return None;
        }
        *i += 1;
        let mut out = String::new();
        while let Some(&c) = b.get(*i) {
            *i += 1;
            if c == b'"' {
                return Some(out);
            }
            out.push(c as char);
            if c == b'\\'
                && let Some(&esc) = b.get(*i)
            {
                out.push(esc as char);
                *i += 1;
            }
        }
        None
    }

    fn walk(
        b: &[u8],
        i: &mut usize,
        path: &mut String,
        out: &mut Vec<(String, usize)>,
    ) -> Option<()> {
        skip_ws(b, i);
        out.push((path.clone(), *i));
        match *b.get(*i)? {
            b'{' => {
                *i += 1;
                loop {
                    skip_ws(b, i);
                    match *b.get(*i)? {
                        b'}' => {
                            *i += 1;
                            return Some(());
                        }
                        b',' => {
                            *i += 1;
                        }
                        b'"' => {
                            let key = scan_string(b, i)?;
                            skip_ws(b, i);
                            *i += 1; // ':'
                            let saved = path.len();
                            if !path.is_empty() {
                                path.push('.');
                            }
                            path.push_str(&key);
                            walk(b, i, path, out)?;
                            path.truncate(saved);
                        }
                        _ => return Some(()),
                    }
                }
            }
            b'[' => {
                *i += 1;
                let mut idx = 0usize;
                loop {
                    skip_ws(b, i);
                    match *b.get(*i)? {
                        b']' => {
                            *i += 1;
                            return Some(());
                        }
                        b',' => {
                            *i += 1;
                        }
                        _ => {
                            let saved = path.len();
                            path.push_str(&format!("[{idx}]"));
                            walk(b, i, path, out)?;
                            path.truncate(saved);
                            idx += 1;
                        }
                    }
                }
            }
            b'"' => {
                scan_string(b, i)?;
                Some(())
            }
            _ => {
                while let Some(&c) = b.get(*i) {
                    if matches!(c, b',' | b'}' | b']') || c.is_ascii_whitespace() {
                        break;
                    }
                    *i += 1;
                }
                Some(())
            }
        }
    }

    let (mut i, mut p) = (0usize, String::new());
    walk(bytes, &mut i, &mut p, &mut offsets)?;
    let offset = offsets
        .iter()
        .find(|(k, _)| k == path)
        .or_else(|| offsets.iter().find(|(k, _)| k.starts_with(path)))?
        .1;
    Some(crate::source_map::SourceMap::new(content).line_col(offset))
}

fn expand_json_layers(
    layers: &[Value],
    base_dir: Option<&Path>,
    depth: usize,
    parent_vars: &HashMap<String, String>,
) -> Result<Vec<Value>> {
    let mut out = Vec::with_capacity(layers.len());
    for item in layers {
        if item.get("type").and_then(|t| t.as_str()) == Some("include") {
            let src = item.get("src").and_then(|s| s.as_str()).ok_or_else(|| {
                anyhow::anyhow!("JSON layer 'include' wajib memiliki field 'src'")
            })?;
            if depth >= MAX_INCLUDE_DEPTH {
                anyhow::bail!(
                    "Max include depth ({MAX_INCLUDE_DEPTH}) exceeded while including '{src}'"
                );
            }

            let rel = Path::new(src);
            if rel.is_absolute()
                || rel.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir
                            | std::path::Component::RootDir
                            | std::path::Component::Prefix(_)
                    )
                })
            {
                anyhow::bail!(
                    "JSON: include src \"{src}\" must be a relative path within the scene directory"
                );
            }
            let inc_path = base_dir
                .map(|d| d.join(rel))
                .unwrap_or_else(|| rel.to_path_buf());
            let inc_raw = std::fs::read_to_string(&inc_path).with_context(|| {
                format!("Failed to read included JSON file '{src}' ({inc_path:?})")
            })?;

            let mut child_vars = parent_vars.clone();
            if let Some(vars_obj) = item
                .get("vars")
                .or_else(|| item.get("variables"))
                .and_then(|v| v.as_object())
            {
                for (k, v) in vars_obj {
                    child_vars.insert(k.clone(), json_scalar_to_string(v));
                }
            }

            let resolved = if child_vars.is_empty() {
                inc_raw
            } else {
                substitute_variables(&inc_raw, &child_vars)
            };
            let inc_val: Value = serde_json::from_str(&resolved).map_err(|e| {
                anyhow::anyhow!(
                    "JSON syntax error in included file {:?} (line {}, column {}): {}",
                    inc_path,
                    e.line(),
                    e.column(),
                    e
                )
            })?;
            let raw_inc_layers = inc_val
                .as_array()
                .or_else(|| inc_val.get("layers").and_then(|v| v.as_array()))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Included JSON file {:?} must be an array of layers or an object with a 'layers' field",
                        inc_path
                    )
                })?;

            out.extend(expand_json_layers(
                raw_inc_layers,
                inc_path.parent(),
                depth + 1,
                &child_vars,
            )?);
            continue;
        }

        let mut cloned = item.clone();
        if let Some(children) = cloned.get_mut("children").and_then(|c| c.as_array_mut()) {
            *children = expand_json_layers(children, base_dir, depth, parent_vars)?;
        }
        out.push(cloned);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::LayerKind;

    #[test]
    fn test_json_include_component_with_variables() {
        let dir = std::env::temp_dir().join("rustren_test_json_include");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let card_json = r##"{
            "layers": [
                { "type": "rect", "x": 0, "y": 0, "width": 200, "height": 100, "color": "{{bg|#111111}}" },
                { "type": "text", "x": 10, "y": 20, "content": "{{label|Default}}", "font_size": 24, "color": "#FFFFFF" }
            ]
        }"##;
        std::fs::write(dir.join("card.json"), card_json).unwrap();

        let main_json = r##"{
            "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 2.0 },
            "layers": [
                { "type": "include", "src": "card.json", "vars": { "bg": "#238636", "label": "Card 1" } },
                { "type": "include", "src": "card.json", "vars": { "label": "Card 2" } }
            ]
        }"##;
        let main_path = dir.join("main.json");
        std::fs::write(&main_path, main_json).unwrap();

        let compiled = JsonCompiler.compile(&main_path).unwrap();
        let scene = compiled.as_static();
        assert_eq!(scene.layers.len(), 4);

        match &scene.layers[0].kind {
            LayerKind::Rect { color, .. } => assert_eq!(color, "#238636"),
            _ => panic!("Expected Rect"),
        }
        match &scene.layers[1].kind {
            LayerKind::Text { content, .. } => assert_eq!(content, "Card 1"),
            _ => panic!("Expected Text"),
        }
        match &scene.layers[2].kind {
            LayerKind::Rect { color, .. } => assert_eq!(color, "#111111"),
            _ => panic!("Expected Rect"),
        }
        match &scene.layers[3].kind {
            LayerKind::Text { content, .. } => assert_eq!(content, "Card 2"),
            _ => panic!("Expected Text"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_value_position_reports_line_and_column() {
        let src = "{\"canvas\": {\"width\": 640},\n \"layers\": [{\"x\": 10}]}";
        assert_eq!(json_value_position(src, "canvas.width"), Some((1, 22)));
        assert_eq!(json_value_position(src, "layers[0].x"), Some((2, 19)));
        assert_eq!(json_value_position(src, "canvas"), Some((1, 12)));
        assert_eq!(json_value_position(src, "missing.path"), None);
    }

    #[test]
    fn schema_error_for_typed_field_carries_path_and_location() {
        let source = std::path::Path::new("scene.json");
        let content = "{\"canvas\":{\"width\":\"640\",\"height\":360,\"fps\":30,\"duration_secs\":1},\"layers\":[]}";
        let err = parse_json_scene_with_base(content, None, source).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("`canvas.width`"), "{msg}");
        assert!(msg.contains("line 1, column 20"), "{msg}");
    }
}
