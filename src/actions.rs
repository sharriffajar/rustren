//! Unified Action Registry & Transactional JSON Patch Engine (MCP & AI Copilot Core).
//!
//! Every mutating action operates on an isolated clone of the authored JSON `Value`
//! and must pass full validation (`validate_no_unknown_fields`, typed `Scene`
//! deserialization, canvas sanity checks, and `validate_scene_capabilities`) before
//! any caller may persist it to disk.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::schema::Scene;

/// RFC 6902 JSON Patch operation.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum JsonPatchOp {
    Add { path: String, value: Value },
    Remove { path: String },
    Replace { path: String, value: Value },
    Move { from: String, path: String },
    Copy { from: String, path: String },
    Test { path: String, value: Value },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionRequest {
    GetSceneSummary,
    GetLayerDetails {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
    },
    AddLayer {
        layer: Value,
        #[serde(default)]
        index: Option<usize>,
    },
    RemoveLayer {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
    },
    UpdateLayer {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
        patch: Value,
    },
    AddAnimation {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
        animation: Value,
    },
    UpdateAnimation {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
        animation_index: usize,
        #[serde(default)]
        patch: Option<Value>,
        #[serde(default)]
        remove: bool,
    },
    ReorderLayers {
        #[serde(default)]
        from_index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        to_index: Option<usize>,
        #[serde(default)]
        order: Option<Vec<usize>>,
    },
    UpdateCanvas {
        patch: Value,
    },
    PatchScene {
        operations: Vec<JsonPatchOp>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct ActionResponse {
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ActionResponse {
    fn ok(message: String, data: Value) -> Self {
        Self {
            ok: true,
            message,
            data: Some(data),
        }
    }
}

/// Result of applying an `ActionRequest` transactionally to a JSON scene root.
#[derive(Debug, Clone)]
pub struct ActionOutcome {
    pub mutated: bool,
    pub pretty_json: Option<String>,
    #[allow(dead_code)]
    pub scene: Scene,
    pub response: ActionResponse,
}

/// Full pre-commit validation gate for any candidate JSON scene document.
///
/// Rejects unknown/typo fields, invalid types/enums, non-positive canvas dimensions,
/// and incompatible schema capabilities before any byte is written to disk.
pub fn validate_candidate_scene_json(candidate: &Value) -> Result<(String, Scene)> {
    let pretty = serde_json::to_string_pretty(candidate)
        .context("Failed to serialize candidate scene JSON")?;
    crate::lint::validate_no_unknown_fields(&pretty)?;
    let mut de = serde_json::Deserializer::from_str(&pretty);
    let scene: Scene = serde_path_to_error::deserialize(&mut de).map_err(|e| {
        anyhow!(
            "Candidate scene schema error at `{}`: {}",
            e.path(),
            e.inner()
        )
    })?;
    if scene.canvas.width == 0 || scene.canvas.height == 0 {
        bail!(
            "Invalid canvas dimensions {}x{}: width and height must be > 0",
            scene.canvas.width,
            scene.canvas.height
        );
    }
    if scene.canvas.fps == 0 {
        bail!("Invalid canvas fps 0: fps must be > 0");
    }
    if !scene.canvas.duration_secs.is_finite() || scene.canvas.duration_secs <= 0.0 {
        bail!(
            "Invalid canvas duration_secs {}: must be finite and > 0",
            scene.canvas.duration_secs
        );
    }
    crate::capabilities::validate_scene_capabilities(&scene)?;
    Ok((pretty, scene))
}

fn layers_slice(root: &Value) -> Result<&[Value]> {
    root.get("layers")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .ok_or_else(|| anyhow!("Scene JSON has no `layers` array"))
}

fn layers_mut(root: &mut Value) -> Result<&mut Vec<Value>> {
    root.get_mut("layers")
        .and_then(|v| v.as_array_mut())
        .ok_or_else(|| anyhow!("Scene JSON has no `layers` array"))
}

fn resolve_layer_index_json(
    layers: &[Value],
    index: Option<usize>,
    name: Option<&str>,
) -> Result<usize> {
    if let Some(idx) = index {
        if idx < layers.len() {
            return Ok(idx);
        }
        bail!("Layer index {idx} out of bounds (total: {})", layers.len());
    }
    if let Some(target_name) = name {
        return layers
            .iter()
            .position(|l| l.get("name").and_then(|n| n.as_str()) == Some(target_name))
            .ok_or_else(|| anyhow!("Layer with name '{target_name}' not found"));
    }
    bail!("Either 'index' or 'name' must be provided")
}

fn merge_patch_object(
    target: &mut Map<String, Value>,
    patch: &Value,
    label: &str,
) -> Result<Vec<String>> {
    let patch_obj = patch
        .as_object()
        .ok_or_else(|| anyhow!("{label}: `patch` must be a JSON object"))?;
    if patch_obj.is_empty() {
        bail!("{label}: `patch` object must not be empty");
    }
    let mut keys = Vec::with_capacity(patch_obj.len());
    for (k, v) in patch_obj {
        keys.push(k.clone());
        if v.is_null() {
            target.remove(k);
        } else {
            target.insert(k.clone(), v.clone());
        }
    }
    Ok(keys)
}

// ============================================================================
// RFC 6901 JSON Pointer + RFC 6902 JSON Patch (zero external dependencies)
// ============================================================================

fn parse_json_pointer(pointer: &str) -> Result<Vec<String>> {
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    if !pointer.starts_with('/') {
        bail!("Invalid JSON Pointer '{pointer}': must be empty or start with '/'");
    }
    let mut tokens = Vec::new();
    for raw in pointer[1..].split('/') {
        let mut unescaped = String::with_capacity(raw.len());
        let mut chars = raw.chars();
        while let Some(ch) = chars.next() {
            if ch == '~' {
                match chars.next() {
                    Some('0') => unescaped.push('~'),
                    Some('1') => unescaped.push('/'),
                    other => bail!(
                        "Invalid escape '~{}' in JSON Pointer '{pointer}'",
                        other.map(|c| c.to_string()).unwrap_or_default()
                    ),
                }
            } else {
                unescaped.push(ch);
            }
        }
        tokens.push(unescaped);
    }
    Ok(tokens)
}

fn parse_array_index(token: &str, len: usize, allow_dash: bool) -> Result<usize> {
    if allow_dash && token == "-" {
        return Ok(len);
    }
    if token.len() > 1 && token.starts_with('0') {
        bail!("Invalid array index '{token}': leading zeros are not allowed in RFC 6901");
    }
    let idx: usize = token
        .parse()
        .map_err(|_| anyhow!("Invalid array index '{token}'"))?;
    let limit = if allow_dash {
        len
    } else {
        len.saturating_sub(1)
    };
    if (!allow_dash && len == 0) || idx > limit {
        bail!("Array index {idx} out of bounds (len={len})");
    }
    Ok(idx)
}

fn pointer_get<'a>(doc: &'a Value, tokens: &[String]) -> Result<&'a Value> {
    let mut cur = doc;
    for tok in tokens {
        cur = match cur {
            Value::Object(map) => map
                .get(tok)
                .ok_or_else(|| anyhow!("JSON Pointer key '{tok}' not found"))?,
            Value::Array(arr) => {
                let idx = parse_array_index(tok, arr.len(), false)?;
                &arr[idx]
            }
            _ => bail!("Cannot traverse token '{tok}' through scalar value"),
        };
    }
    Ok(cur)
}

fn pointer_get_parent_mut<'a>(
    doc: &'a mut Value,
    tokens: &[String],
) -> Result<(&'a mut Value, String)> {
    let (last, parent_tokens) = tokens
        .split_last()
        .ok_or_else(|| anyhow!("JSON Pointer has no parent (root path '')"))?;
    let mut cur = doc;
    for tok in parent_tokens {
        cur = match cur {
            Value::Object(map) => map
                .get_mut(tok)
                .ok_or_else(|| anyhow!("JSON Pointer parent key '{tok}' not found"))?,
            Value::Array(arr) => {
                let idx = parse_array_index(tok, arr.len(), false)?;
                &mut arr[idx]
            }
            _ => bail!("Cannot traverse token '{tok}' through scalar value"),
        };
    }
    Ok((cur, last.clone()))
}

fn patch_add(doc: &mut Value, tokens: &[String], value: Value) -> Result<()> {
    if tokens.is_empty() {
        *doc = value;
        return Ok(());
    }
    let (parent, key) = pointer_get_parent_mut(doc, tokens)?;
    match parent {
        Value::Object(map) => {
            map.insert(key, value);
            Ok(())
        }
        Value::Array(arr) => {
            let idx = parse_array_index(&key, arr.len(), true)?;
            arr.insert(idx, value);
            Ok(())
        }
        _ => bail!("Cannot add '{key}' to non-container value"),
    }
}

fn patch_remove(doc: &mut Value, tokens: &[String]) -> Result<Value> {
    if tokens.is_empty() {
        bail!("Cannot remove document root ''");
    }
    let (parent, key) = pointer_get_parent_mut(doc, tokens)?;
    match parent {
        Value::Object(map) => map
            .shift_remove(&key)
            .ok_or_else(|| anyhow!("Cannot remove missing key '{key}'")),
        Value::Array(arr) => {
            let idx = parse_array_index(&key, arr.len(), false)?;
            Ok(arr.remove(idx))
        }
        _ => bail!("Cannot remove '{key}' from non-container value"),
    }
}

fn patch_replace(doc: &mut Value, tokens: &[String], value: Value) -> Result<()> {
    if tokens.is_empty() {
        *doc = value;
        return Ok(());
    }
    let (parent, key) = pointer_get_parent_mut(doc, tokens)?;
    match parent {
        Value::Object(map) => {
            if !map.contains_key(&key) {
                bail!("Cannot replace missing key '{key}'");
            }
            map.insert(key, value);
            Ok(())
        }
        Value::Array(arr) => {
            let idx = parse_array_index(&key, arr.len(), false)?;
            arr[idx] = value;
            Ok(())
        }
        _ => bail!("Cannot replace '{key}' on non-container value"),
    }
}

fn apply_json_patch_op(doc: &mut Value, op: &JsonPatchOp) -> Result<()> {
    match op {
        JsonPatchOp::Add { path, value } => {
            let tokens = parse_json_pointer(path)?;
            patch_add(doc, &tokens, value.clone())
        }
        JsonPatchOp::Remove { path } => {
            let tokens = parse_json_pointer(path)?;
            let _ = patch_remove(doc, &tokens)?;
            Ok(())
        }
        JsonPatchOp::Replace { path, value } => {
            let tokens = parse_json_pointer(path)?;
            patch_replace(doc, &tokens, value.clone())
        }
        JsonPatchOp::Move { from, path } => {
            let from_tokens = parse_json_pointer(from)?;
            let path_tokens = parse_json_pointer(path)?;
            if path_tokens.len() > from_tokens.len()
                && path_tokens[..from_tokens.len()] == from_tokens[..]
            {
                bail!("Cannot move '{from}' into its own descendant '{path}'");
            }
            if from_tokens == path_tokens {
                let _ = pointer_get(doc, &from_tokens)?;
                return Ok(());
            }
            let val = patch_remove(doc, &from_tokens)?;
            patch_add(doc, &path_tokens, val)
        }
        JsonPatchOp::Copy { from, path } => {
            let from_tokens = parse_json_pointer(from)?;
            let path_tokens = parse_json_pointer(path)?;
            let val = pointer_get(doc, &from_tokens)?.clone();
            patch_add(doc, &path_tokens, val)
        }
        JsonPatchOp::Test { path, value } => {
            let tokens = parse_json_pointer(path)?;
            let actual = pointer_get(doc, &tokens)?;
            if actual != value {
                bail!("JSON Patch test failed at '{path}': expected {value}, found {actual}");
            }
            Ok(())
        }
    }
}

/// Apply an `ActionRequest` transactionally to an authored JSON scene document.
///
/// The input `root` is never mutated; if any step or post-mutation validation fails,
/// an error is returned with zero side effects.
pub fn apply_action_to_json(root: &Value, req: ActionRequest) -> Result<ActionOutcome> {
    // Handle read-only queries first without mutating or rewriting disk.
    match &req {
        ActionRequest::GetSceneSummary => {
            let scene: Scene = serde_json::from_value(root.clone())
                .context("Scene JSON failed to deserialize for get_scene_summary")?;
            let layers: Vec<Value> = scene
                .layers
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    json!({
                        "index": i,
                        "name": l.name,
                        "type": l.kind_name(),
                        "start_sec": l.start_sec,
                        "duration_secs": l.duration_secs,
                        "animations_count": l.animations.len(),
                    })
                })
                .collect();
            let resp = ActionResponse::ok(
                format!("Scene has {} layers", scene.layers.len()),
                json!({
                    "width": scene.canvas.width,
                    "height": scene.canvas.height,
                    "fps": scene.canvas.fps,
                    "duration_secs": scene.canvas.duration_secs,
                    "background": scene.canvas.background,
                    "layers": layers,
                }),
            );
            return Ok(ActionOutcome {
                mutated: false,
                pretty_json: None,
                scene,
                response: resp,
            });
        }
        ActionRequest::GetLayerDetails { index, name } => {
            let scene: Scene = serde_json::from_value(root.clone())
                .context("Scene JSON failed to deserialize for get_layer_details")?;
            let layers = layers_slice(root)?;
            let idx = resolve_layer_index_json(layers, *index, name.as_deref())?;
            let raw_layer = layers[idx].clone();
            let typed = &scene.layers[idx];
            let children_count = match &typed.kind {
                crate::schema::LayerKind::Container { children, .. } => children.len(),
                _ => 0,
            };
            let resp = ActionResponse::ok(
                format!("Layer {idx} ({})", typed.kind_name()),
                json!({
                    "index": idx,
                    "name": typed.name,
                    "type": typed.kind_name(),
                    "animations_count": typed.animations.len(),
                    "children_count": children_count,
                    "layer": raw_layer,
                }),
            );
            return Ok(ActionOutcome {
                mutated: false,
                pretty_json: None,
                scene,
                response: resp,
            });
        }
        _ => {}
    }

    // Mutating path: work on an isolated clone and validate completely before returning Ok.
    let mut candidate = root.clone();
    let response = match req {
        ActionRequest::AddLayer { layer, index } => {
            if !layer.is_object() {
                bail!("add_layer: `layer` must be a JSON object");
            }
            let layers = layers_mut(&mut candidate)?;
            let at = index.unwrap_or(layers.len()).min(layers.len());
            layers.insert(at, layer);
            ActionResponse::ok(
                format!("Added layer at index {at}"),
                json!({ "index": at, "total_layers": layers.len() }),
            )
        }
        ActionRequest::RemoveLayer { index, name } => {
            let layers = layers_mut(&mut candidate)?;
            let idx = resolve_layer_index_json(layers, index, name.as_deref())?;
            layers.remove(idx);
            ActionResponse::ok(
                format!("Removed layer at index {idx}"),
                json!({ "removed_index": idx, "total_layers": layers.len() }),
            )
        }
        ActionRequest::UpdateLayer { index, name, patch } => {
            let layers = layers_mut(&mut candidate)?;
            let idx = resolve_layer_index_json(layers, index, name.as_deref())?;
            let layer_obj = layers[idx]
                .as_object_mut()
                .ok_or_else(|| anyhow!("Layer {idx} is not a JSON object"))?;
            let updated_fields = merge_patch_object(layer_obj, &patch, "update_layer")?;
            ActionResponse::ok(
                format!("Updated layer {idx} ({} field(s))", updated_fields.len()),
                json!({ "index": idx, "updated_fields": updated_fields }),
            )
        }
        ActionRequest::AddAnimation {
            index,
            name,
            animation,
        } => {
            if !animation.is_object() {
                bail!("add_animation: `animation` must be a JSON object");
            }
            let layers = layers_mut(&mut candidate)?;
            let idx = resolve_layer_index_json(layers, index, name.as_deref())?;
            let layer_obj = layers[idx]
                .as_object_mut()
                .ok_or_else(|| anyhow!("Layer {idx} is not a JSON object"))?;
            let animations = layer_obj
                .entry("animations")
                .or_insert_with(|| Value::Array(Vec::new()));
            let arr = animations
                .as_array_mut()
                .ok_or_else(|| anyhow!("Layer {idx} `animations` field is not an array"))?;
            arr.push(animation);
            let count = arr.len();
            ActionResponse::ok(
                format!("Added animation to layer {idx}"),
                json!({ "layer_index": idx, "animation_index": count - 1, "animations_count": count }),
            )
        }
        ActionRequest::UpdateAnimation {
            index,
            name,
            animation_index,
            patch,
            remove,
        } => {
            let layers = layers_mut(&mut candidate)?;
            let idx = resolve_layer_index_json(layers, index, name.as_deref())?;
            let arr = layers[idx]
                .get_mut("animations")
                .and_then(|v| v.as_array_mut())
                .ok_or_else(|| anyhow!("Layer {idx} has no `animations` array"))?;
            if animation_index >= arr.len() {
                bail!(
                    "update_animation: animation_index {animation_index} out of bounds (total: {})",
                    arr.len()
                );
            }
            if remove {
                arr.remove(animation_index);
                ActionResponse::ok(
                    format!("Removed animation {animation_index} from layer {idx}"),
                    json!({
                        "layer_index": idx,
                        "removed_animation_index": animation_index,
                        "animations_count": arr.len(),
                    }),
                )
            } else {
                let patch_val = patch.ok_or_else(|| {
                    anyhow!("update_animation: provide `patch` object or set `remove: true`")
                })?;
                let anim_obj = arr[animation_index]
                    .as_object_mut()
                    .ok_or_else(|| anyhow!("Animation {animation_index} is not a JSON object"))?;
                let updated_fields = merge_patch_object(anim_obj, &patch_val, "update_animation")?;
                ActionResponse::ok(
                    format!("Updated animation {animation_index} on layer {idx}"),
                    json!({
                        "layer_index": idx,
                        "animation_index": animation_index,
                        "updated_fields": updated_fields,
                    }),
                )
            }
        }
        ActionRequest::ReorderLayers {
            from_index,
            name,
            to_index,
            order,
        } => {
            let layers = layers_mut(&mut candidate)?;
            let len = layers.len();
            if let Some(perm) = order {
                if perm.len() != len {
                    bail!(
                        "reorder_layers: `order` length ({}) must match layer count ({len})",
                        perm.len()
                    );
                }
                let mut seen = vec![false; len];
                for &idx in &perm {
                    if idx >= len {
                        bail!("reorder_layers: index {idx} out of bounds (total: {len})");
                    }
                    if seen[idx] {
                        bail!("reorder_layers: duplicate index {idx} in `order`");
                    }
                    seen[idx] = true;
                }
                let old = std::mem::take(layers);
                for &idx in &perm {
                    layers.push(old[idx].clone());
                }
                ActionResponse::ok(
                    format!("Reordered {len} layers"),
                    json!({ "order": perm, "total_layers": len }),
                )
            } else {
                let src = resolve_layer_index_json(layers, from_index, name.as_deref())?;
                let dst = to_index.ok_or_else(|| {
                    anyhow!("reorder_layers: `to_index` is required when moving a single layer")
                })?;
                if dst >= len {
                    bail!("reorder_layers: `to_index` {dst} out of bounds (total: {len})");
                }
                let item = layers.remove(src);
                layers.insert(dst, item);
                ActionResponse::ok(
                    format!("Moved layer from index {src} to {dst}"),
                    json!({ "from_index": src, "to_index": dst, "total_layers": len }),
                )
            }
        }
        ActionRequest::UpdateCanvas { patch } => {
            let canvas_obj = candidate
                .get_mut("canvas")
                .and_then(|v| v.as_object_mut())
                .ok_or_else(|| anyhow!("Scene JSON has no `canvas` object"))?;
            let updated_fields = merge_patch_object(canvas_obj, &patch, "update_canvas")?;
            ActionResponse::ok(
                format!("Updated canvas ({} field(s))", updated_fields.len()),
                json!({ "updated_fields": updated_fields }),
            )
        }
        ActionRequest::PatchScene { operations } => {
            if operations.is_empty() {
                bail!("patch_scene: `operations` must not be empty");
            }
            for (step, op) in operations.iter().enumerate() {
                apply_json_patch_op(&mut candidate, op)
                    .with_context(|| format!("patch_scene failed at operation[{step}]"))?;
            }
            ActionResponse::ok(
                format!("Applied {} JSON Patch operation(s)", operations.len()),
                json!({ "operations_applied": operations.len() }),
            )
        }
        ActionRequest::GetSceneSummary | ActionRequest::GetLayerDetails { .. } => unreachable!(),
    };

    // Full post-mutation validation gate BEFORE returning Ok!
    let (pretty_json, scene) = validate_candidate_scene_json(&candidate)?;
    Ok(ActionOutcome {
        mutated: true,
        pretty_json: Some(pretty_json),
        scene,
        response,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unified_action_registry_crud() {
        let json_str = r##"{
            "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
            "layers": []
        }"##;
        let mut root: Value = serde_json::from_str(json_str).unwrap();

        let add_req: ActionRequest = serde_json::from_str(
            r##"{
                "action": "add_layer",
                "layer": { "name": "hero_box", "type": "rect", "x": 100, "y": 100, "width": 200, "height": 200, "color": "#38BDF8" }
            }"##,
        )
        .unwrap();
        let out = apply_action_to_json(&root, add_req).unwrap();
        assert!(out.mutated && out.response.ok);
        root = serde_json::from_str(out.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(out.scene.layers.len(), 1);

        let anim_req = ActionRequest::AddAnimation {
            index: None,
            name: Some("hero_box".to_string()),
            animation: json!({
                "property": "opacity",
                "from": 0.0,
                "to": 1.0,
                "start_sec": 0.0,
                "end_sec": 1.0,
                "easing": "ease_out"
            }),
        };
        let out = apply_action_to_json(&root, anim_req).unwrap();
        assert!(out.mutated && out.response.ok);
        root = serde_json::from_str(out.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(out.scene.layers[0].animations.len(), 1);

        // Update layer & animation
        let upd_layer = apply_action_to_json(
            &root,
            ActionRequest::UpdateLayer {
                index: None,
                name: Some("hero_box".into()),
                patch: json!({ "color": "#F97316", "x": 250 }),
            },
        )
        .unwrap();
        root = serde_json::from_str(upd_layer.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(root["layers"][0]["color"], "#F97316");

        let upd_anim = apply_action_to_json(
            &root,
            ActionRequest::UpdateAnimation {
                index: Some(0),
                name: None,
                animation_index: 0,
                patch: Some(json!({ "end_sec": 2.0 })),
                remove: false,
            },
        )
        .unwrap();
        root = serde_json::from_str(upd_anim.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(root["layers"][0]["animations"][0]["end_sec"], 2.0);

        // Get details & summary
        let details = apply_action_to_json(
            &root,
            ActionRequest::GetLayerDetails {
                index: None,
                name: Some("hero_box".into()),
            },
        )
        .unwrap();
        assert!(!details.mutated);
        assert_eq!(details.response.data.unwrap()["type"], "rect");

        assert!(
            apply_action_to_json(&root, ActionRequest::GetSceneSummary)
                .unwrap()
                .response
                .ok
        );

        // Update canvas & patch_scene
        let upd_canvas = apply_action_to_json(
            &root,
            ActionRequest::UpdateCanvas {
                patch: json!({ "fps": 24, "background": "#0B1020" }),
            },
        )
        .unwrap();
        root = serde_json::from_str(upd_canvas.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(upd_canvas.scene.canvas.fps, 24);

        let patched = apply_action_to_json(
            &root,
            ActionRequest::PatchScene {
                operations: vec![
                    JsonPatchOp::Test { path: "/canvas/fps".into(), value: json!(24) },
                    JsonPatchOp::Replace { path: "/layers/0/width".into(), value: json!(320) },
                    JsonPatchOp::Add {
                        path: "/layers/-".into(),
                        value: json!({ "name": "second", "type": "rect", "x": 50, "y": 50, "width": 50, "height": 50, "color": "#22D3EE" }),
                    },
                ],
            },
        )
        .unwrap();
        root = serde_json::from_str(patched.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(patched.scene.layers.len(), 2);

        // Reorder layers both ways
        let reord = apply_action_to_json(
            &root,
            ActionRequest::ReorderLayers {
                from_index: None,
                name: Some("second".into()),
                to_index: Some(0),
                order: None,
            },
        )
        .unwrap();
        root = serde_json::from_str(reord.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(reord.scene.layers[0].name.as_deref(), Some("second"));

        let reord2 = apply_action_to_json(
            &root,
            ActionRequest::ReorderLayers {
                from_index: None,
                name: None,
                to_index: None,
                order: Some(vec![1, 0]),
            },
        )
        .unwrap();
        root = serde_json::from_str(reord2.pretty_json.as_deref().unwrap()).unwrap();
        assert_eq!(reord2.scene.layers[0].name.as_deref(), Some("hero_box"));

        // Remove layer
        let rm = apply_action_to_json(
            &root,
            ActionRequest::RemoveLayer {
                index: None,
                name: Some("hero_box".into()),
            },
        )
        .unwrap();
        assert_eq!(rm.scene.layers.len(), 1);
    }

    #[test]
    fn test_unknown_field_and_invalid_patch_rejected_without_corrupting_root() {
        let root: Value = serde_json::from_str(
            r##"{
                "canvas": { "width": 640, "height": 360, "fps": 30, "duration_secs": 2.0, "background": "#000000" },
                "layers": [{ "name": "bg", "type": "rect", "x": 0, "y": 0, "width": 640, "height": 360, "color": "#111111" }]
            }"##,
        )
        .unwrap();
        let snapshot = root.clone();

        // Typo `colour` MUST be rejected before commit!
        assert!(
            apply_action_to_json(
                &root,
                ActionRequest::AddLayer {
                    layer: json!({ "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "colour": "#FF0000" }),
                    index: None,
                },
            )
            .is_err()
        );
        // Typo on update_layer rejected
        assert!(
            apply_action_to_json(
                &root,
                ActionRequest::UpdateLayer {
                    index: Some(0),
                    name: None,
                    patch: json!({ "nonexistent_field": 123 }),
                },
            )
            .is_err()
        );
        // Zero canvas width rejected
        assert!(
            apply_action_to_json(
                &root,
                ActionRequest::UpdateCanvas {
                    patch: json!({ "width": 0 })
                },
            )
            .is_err()
        );
        // Patch with failing `test` op rejected atomically
        assert!(
            apply_action_to_json(
                &root,
                ActionRequest::PatchScene {
                    operations: vec![
                        JsonPatchOp::Replace {
                            path: "/canvas/fps".into(),
                            value: json!(60)
                        },
                        JsonPatchOp::Test {
                            path: "/canvas/fps".into(),
                            value: json!(24)
                        },
                    ],
                },
            )
            .is_err()
        );
        assert_eq!(root, snapshot);
    }
}
