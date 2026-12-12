//! Unified Action Registry (MCP & AI Copilot Core).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::schema::{Animation, Layer, Scene};

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ActionRequest {
    GetSceneSummary,
    AddLayer {
        layer: Layer,
        #[serde(default)]
        index: Option<usize>,
    },
    RemoveLayer {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
    },
    AddAnimation {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        name: Option<String>,
        animation: Animation,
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
        Self { ok: true, message, data: Some(data) }
    }
}

fn resolve_layer_index(scene: &Scene, index: Option<usize>, name: Option<&str>) -> Result<usize> {
    if let Some(idx) = index {
        if idx < scene.layers.len() {
            return Ok(idx);
        }
        anyhow::bail!("Layer index {idx} out of bounds (total: {})", scene.layers.len());
    }
    if let Some(target_name) = name {
        return scene
            .layers
            .iter()
            .position(|l| l.name.as_deref() == Some(target_name))
            .ok_or_else(|| anyhow::anyhow!("Layer with name '{target_name}' not found"));
    }
    anyhow::bail!("Either 'index' or 'name' must be provided")
}

pub fn execute_action(scene: &mut Scene, req: ActionRequest) -> Result<ActionResponse> {
    Ok(match req {
        ActionRequest::GetSceneSummary => {
            let layers: Vec<Value> = scene
                .layers
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    json!({
                        "index": i,
                        "name": l.name,
                        "start_sec": l.start_sec,
                        "duration_secs": l.duration_secs,
                        "animations_count": l.animations.len(),
                    })
                })
                .collect();
            ActionResponse::ok(
                format!("Scene has {} layers", scene.layers.len()),
                json!({
                    "width": scene.canvas.width,
                    "height": scene.canvas.height,
                    "fps": scene.canvas.fps,
                    "duration_secs": scene.canvas.duration_secs,
                    "layers": layers,
                }),
            )
        }
        ActionRequest::AddLayer { layer, index } => {
            let idx = index.unwrap_or(scene.layers.len()).min(scene.layers.len());
            scene.layers.insert(idx, layer);
            ActionResponse::ok(
                format!("Added layer at index {idx}"),
                json!({ "index": idx, "total_layers": scene.layers.len() }),
            )
        }
        ActionRequest::RemoveLayer { index, name } => {
            let idx = resolve_layer_index(scene, index, name.as_deref())?;
            scene.layers.remove(idx);
            ActionResponse::ok(
                format!("Removed layer at index {idx}"),
                json!({ "removed_index": idx, "total_layers": scene.layers.len() }),
            )
        }
        ActionRequest::AddAnimation { index, name, animation } => {
            let idx = resolve_layer_index(scene, index, name.as_deref())?;
            scene.layers[idx].animations.push(animation);
            ActionResponse::ok(
                format!("Added animation to layer {idx}"),
                json!({ "layer_index": idx, "animations_count": scene.layers[idx].animations.len() }),
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{AnimProperty, Easing};

    #[test]
    fn test_unified_action_registry_crud() {
        let json = r##"{
            "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
            "layers": []
        }"##;
        let mut scene: Scene = serde_json::from_str(json).unwrap();

        let add_req: ActionRequest = serde_json::from_str(
            r##"{
                "action": "add_layer",
                "layer": { "name": "hero_box", "type": "rect", "x": 100, "y": 100, "width": 200, "height": 200, "color": "#38BDF8" }
            }"##,
        )
        .unwrap();
        assert!(execute_action(&mut scene, add_req).unwrap().ok);
        assert_eq!(scene.layers.len(), 1);

        let anim_req = ActionRequest::AddAnimation {
            index: None,
            name: Some("hero_box".to_string()),
            animation: Animation::simple(AnimProperty::Opacity, 0.0, 1.0, 0.0, 1.0, Easing::EaseOut),
        };
        assert!(execute_action(&mut scene, anim_req).unwrap().ok);
        assert_eq!(scene.layers[0].animations.len(), 1);

        assert!(execute_action(&mut scene, ActionRequest::GetSceneSummary).unwrap().ok);

        let rm_req = ActionRequest::RemoveLayer { index: None, name: Some("hero_box".to_string()) };
        assert!(execute_action(&mut scene, rm_req).unwrap().ok);
        assert_eq!(scene.layers.len(), 0);
    }
}
