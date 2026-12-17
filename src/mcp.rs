//! MCP (Model Context Protocol) stdio JSON-RPC 2.0 Server — Rustren AI Interface v1.
//!
//! Provides transactional scene editing (10 structured actions + RFC 6902 JSON Patch),
//! direct visual feedback (`snapshot_scene` returning MCP `image` content), draft preview
//! rendering (`render_preview`), strict tool input schemas, and unified validation.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use crate::actions::{ActionRequest, apply_action_to_json};
use crate::assets::AssetStore;
use crate::schema::{Layer, LayerKind, Scene};

const DEFAULT_MAX_INLINE_IMAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_MULTI_SNAPSHOT_INLINE_FRAMES: usize = 8;

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

const LAYER_TYPES: &[&str] = &[
    "rect",
    "circle",
    "text",
    "image",
    "svg",
    "video",
    "three",
    "waveform",
    "lottie",
    "particles",
    "caption",
    "path",
    "container",
    "scene3d",
    "mesh3d",
];

const FFMPEG_PRESETS: &[&str] = &[
    "ultrafast",
    "superfast",
    "veryfast",
    "faster",
    "fast",
    "medium",
    "slow",
    "slower",
    "veryslow",
];

const PATCH_OPS: &[&str] = &["add", "remove", "replace", "move", "copy", "test"];

pub fn run_mcp_server(scene_path: &Path) -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                writeln!(out, "{err_resp}")?;
                out.flush()?;
                continue;
            }
        };
        if let Some(resp) = handle_mcp_request(&req, scene_path) {
            writeln!(out, "{resp}")?;
            out.flush()?;
        }
    }
    shutdown_warm_three_daemon();
    Ok(())
}

/// Zero-dependency RFC 4648 Base64 encoder for MCP `image` content blocks.
pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(input.len().div_ceil(3) * 4);
    let mut chunks = input.chunks_exact(3);
    for chunk in chunks.by_ref() {
        let triple = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(TABLE[((triple >> 18) & 0x3F) as usize]);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize]);
        out.push(TABLE[((triple >> 6) & 0x3F) as usize]);
        out.push(TABLE[(triple & 0x3F) as usize]);
    }
    let rem = chunks.remainder();
    match rem.len() {
        1 => {
            let triple = (rem[0] as u32) << 16;
            out.push(TABLE[((triple >> 18) & 0x3F) as usize]);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize]);
            out.push(b'=');
            out.push(b'=');
        }
        2 => {
            let triple = ((rem[0] as u32) << 16) | ((rem[1] as u32) << 8);
            out.push(TABLE[((triple >> 18) & 0x3F) as usize]);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize]);
            out.push(TABLE[((triple >> 6) & 0x3F) as usize]);
            out.push(b'=');
        }
        _ => {}
    }
    String::from_utf8(out).expect("base64 output is strictly ASCII")
}

static MCP_ASSET_CACHE: OnceLock<Mutex<Option<(u64, Arc<AssetStore>)>>> = OnceLock::new();

fn hash_asset_path_meta(hasher: &mut DefaultHasher, base_dir: Option<&Path>, src: &str) {
    src.hash(hasher);
    if src.starts_with("http://") || src.starts_with("https://") {
        return;
    }
    let p = Path::new(src);
    let resolved = if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(dir) = base_dir {
        dir.join(p)
    } else {
        p.to_path_buf()
    };
    if let Ok(meta) = std::fs::metadata(&resolved) {
        meta.len().hash(hasher);
        if let Ok(mtime) = meta.modified()
            && let Ok(dur) = mtime.duration_since(UNIX_EPOCH)
        {
            dur.as_secs().hash(hasher);
            dur.subsec_nanos().hash(hasher);
        }
    }
}

fn hash_layer_assets(
    hasher: &mut DefaultHasher,
    base_dir: Option<&Path>,
    layers: &[Layer],
    has_three: &mut bool,
) {
    for l in layers {
        if let Some(uv) = &l.uv_warp
            && let Some(mask) = &uv.mask_src
        {
            "uv_mask".hash(hasher);
            hash_asset_path_meta(hasher, base_dir, mask);
        }
        match &l.kind {
            LayerKind::Image { src, .. } => {
                "img".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Svg { src, .. } => {
                "svg".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Video { src, .. } => {
                "vid".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Three {
                src,
                width,
                height,
                alpha,
                ..
            } => {
                *has_three = true;
                "three".hash(hasher);
                width.map(f32::to_bits).hash(hasher);
                height.map(f32::to_bits).hash(hasher);
                alpha.hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Scene3d { src, .. } => {
                "scene3d".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            #[cfg(feature = "exp-3d")]
            LayerKind::Mesh3d { src, texture, .. } => {
                if let Some(s) = src.as_deref() {
                    "mesh3d".hash(hasher);
                    hash_asset_path_meta(hasher, base_dir, s);
                }
                if let Some(tex) = texture.as_deref() {
                    "mesh3d_tex".hash(hasher);
                    hash_asset_path_meta(hasher, base_dir, tex);
                }
            }
            LayerKind::Waveform {
                audio_src: Some(src),
                ..
            } => {
                "wave".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Caption { src: Some(src), .. } => {
                "cap".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Lottie { src, .. } => {
                "lottie".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Container { children, .. } => {
                hash_layer_assets(hasher, base_dir, children, has_three);
            }
            _ => {}
        }
    }
}

pub(crate) fn mcp_asset_cache_fingerprint(
    scene: &Scene,
    base_dir: Option<&Path>,
    layout_only: bool,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    layout_only.hash(&mut hasher);
    if let Some(dir) = base_dir {
        dir.to_string_lossy().hash(&mut hasher);
    }
    for f in &scene.fonts {
        "font".hash(&mut hasher);
        hash_asset_path_meta(&mut hasher, base_dir, f);
    }
    for a in &scene.audio {
        "audio".hash(&mut hasher);
        hash_asset_path_meta(&mut hasher, base_dir, &a.src);
    }
    let mut has_three = false;
    hash_layer_assets(&mut hasher, base_dir, &scene.layers, &mut has_three);
    if has_three {
        scene.canvas.width.hash(&mut hasher);
        scene.canvas.height.hash(&mut hasher);
        scene.canvas.fps.hash(&mut hasher);
        scene.canvas.duration_secs.to_bits().hash(&mut hasher);
    }
    hasher.finish()
}

fn load_cached_assets(
    scene: &Scene,
    scene_path: &Path,
    layout_only: bool,
) -> Result<Arc<AssetStore>> {
    let base_dir = scene_path.parent();
    let fp = mcp_asset_cache_fingerprint(scene, base_dir, layout_only);
    let cache = MCP_ASSET_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((cached_fp, store)) = guard.as_ref()
        && *cached_fp == fp
    {
        return Ok(Arc::clone(store));
    }
    let loaded = if layout_only {
        AssetStore::load_for_layout_with_base(scene, Path::new(".rustren_cache"), base_dir)?
    } else {
        AssetStore::load_for_scene_with_base(scene, Path::new(".rustren_cache"), base_dir)?
    };
    let arc = Arc::new(loaded);
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((fp, Arc::clone(&arc)));
    }
    Ok(arc)
}

fn tool_def_schema(name: &str, description: &str, mut schema: Value) -> Value {
    if let Some(obj) = schema.as_object_mut() {
        obj.entry("type".to_string()).or_insert_with(|| json!("object"));
        obj.entry("additionalProperties".to_string()).or_insert_with(|| json!(false));
    }
    json!({ "name": name, "description": description, "inputSchema": schema })
}

fn tool_def(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    json!({ "name": name, "description": description, "inputSchema": schema })
}

fn target_layer_any_of() -> Value {
    json!([{ "required": ["index"] }, { "required": ["name"] }])
}

pub(crate) fn tool_definitions() -> Value {
    json!([
        tool_def(
            "get_scene_summary",
            "Get canvas dimensions, fps, duration, background, and list of layers in the scene.",
            json!({}),
            &[]
        ),
        tool_def_schema(
            "get_layer_details",
            "Inspect the full authored JSON and metadata of a single layer by index or name.",
            json!({
                "type": "object",
                "properties": {
                    "index": { "type": "integer", "minimum": 0, "description": "Zero-based layer index." },
                    "name": { "type": "string", "minLength": 1, "description": "Layer `name` identifier." }
                },
                "anyOf": target_layer_any_of(),
                "additionalProperties": false
            })
        ),
        tool_def(
            "add_layer",
            "Add a new layer to the JSON scene. Fully validated (unknown fields, types, capabilities) before atomic write; original file stays intact on error.",
            json!({
                "layer": {
                    "type": "object",
                    "required": ["type"],
                    "properties": {
                        "type": { "type": "string", "enum": LAYER_TYPES }
                    },
                    "additionalProperties": true
                },
                "index": { "type": "integer", "minimum": 0 }
            }),
            &["layer"]
        ),
        tool_def_schema(
            "remove_layer",
            "Remove a layer by index or name. Validated before atomic write; original file stays intact on error.",
            json!({
                "type": "object",
                "properties": {
                    "index": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "minLength": 1 }
                },
                "anyOf": target_layer_any_of(),
                "additionalProperties": false
            })
        ),
        tool_def_schema(
            "update_layer",
            "Shallow-merge properties into a target layer by index or name (use null to remove optional fields). Fully validated before atomic write.",
            json!({
                "type": "object",
                "properties": {
                    "index": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "minLength": 1 },
                    "patch": { "type": "object", "minProperties": 1, "additionalProperties": true }
                },
                "required": ["patch"],
                "anyOf": target_layer_any_of(),
                "additionalProperties": false
            })
        ),
        tool_def_schema(
            "add_animation",
            "Append an animation/keyframe object to a layer by index or name. Fully validated before atomic write.",
            json!({
                "type": "object",
                "properties": {
                    "index": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "minLength": 1 },
                    "animation": {
                        "type": "object",
                        "required": ["property"],
                        "properties": {
                            "property": { "type": "string", "minLength": 1 }
                        },
                        "additionalProperties": true
                    }
                },
                "required": ["animation"],
                "anyOf": target_layer_any_of(),
                "additionalProperties": false
            })
        ),
        tool_def_schema(
            "update_animation",
            "Update or remove an animation on a target layer by `animation_index`. Fully validated before atomic write.",
            json!({
                "type": "object",
                "properties": {
                    "index": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "minLength": 1 },
                    "animation_index": { "type": "integer", "minimum": 0 },
                    "patch": { "type": "object", "minProperties": 1, "additionalProperties": true },
                    "remove": { "type": "boolean" }
                },
                "required": ["animation_index"],
                "anyOf": target_layer_any_of(),
                "additionalProperties": false
            })
        ),
        tool_def_schema(
            "reorder_layers",
            "Reorder root layers either by moving one layer (`from_index`/`name` -> `to_index`) or supplying an exact `order` index permutation.",
            json!({
                "type": "object",
                "properties": {
                    "from_index": { "type": "integer", "minimum": 0 },
                    "name": { "type": "string", "minLength": 1 },
                    "to_index": { "type": "integer", "minimum": 0 },
                    "order": { "type": "array", "items": { "type": "integer", "minimum": 0 } }
                },
                "anyOf": [
                    { "required": ["from_index", "to_index"] },
                    { "required": ["name", "to_index"] },
                    { "required": ["order"] }
                ],
                "additionalProperties": false
            })
        ),
        tool_def(
            "update_canvas",
            "Update canvas properties (`width`, `height`, `fps`, `duration_secs`, `background`, etc.). Validated before atomic write.",
            json!({
                "patch": { "type": "object", "minProperties": 1, "additionalProperties": true }
            }),
            &["patch"]
        ),
        tool_def(
            "patch_scene",
            "Apply an atomic batch of RFC 6902 JSON Patch operations (`add`, `remove`, `replace`, `move`, `copy`, `test`). Fully validated before writing; rolls back on any error.",
            json!({
                "operations": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "required": ["op", "path"],
                        "properties": {
                            "op": { "type": "string", "enum": PATCH_OPS },
                            "path": { "type": "string", "pattern": "^(/|$)" },
                            "from": { "type": "string", "pattern": "^(/|$)" },
                            "value": {}
                        },
                        "additionalProperties": false
                    }
                }
            }),
            &["operations"]
        ),
        tool_def(
            "validate_scene",
            "Compile + lint the scene using the unified validation pipeline (unknown fields, capabilities, lint, assets, HTML source, optional determinism).",
            json!({
                "strict_determinism": { "type": "boolean" },
                "composition": { "type": "string", "minLength": 1 }
            }),
            &[]
        ),
        tool_def(
            "snapshot_scene",
            "Render one or more timestamp frames to PNG (or a contact sheet) and return BOTH JSON metadata and MCP image content (`image/png`) directly for visual inspection.",
            json!({
                "t": { "type": "number", "minimum": 0.0 },
                "times": { "type": "array", "minItems": 1, "items": { "type": "number", "minimum": 0.0 } },
                "output": { "type": "string", "minLength": 1 },
                "sheet": { "type": "boolean" },
                "cols": { "type": "integer", "minimum": 1, "maximum": 16 },
                "composition": { "type": "string", "minLength": 1 },
                "include_image": { "type": "boolean", "description": "Return inline base64 PNG MCP image content (default: true)." },
                "max_inline_bytes": { "type": "integer", "minimum": 1024, "description": "Safety cap in bytes for inline base64 PNG payloads (default: 4194304)." }
            }),
            &[]
        ),
        tool_def(
            "snapshot_three",
            "Fast keyframe PNG contact-sheet capture directly from a Three.js stage HTML via scripts/preview_three.mjs (skips full MP4 pre-render; returns inline MCP image/png content). Auto-detects the first `three` layer's `src` when omitted.",
            json!({
                "src": { "type": "string", "minLength": 1, "description": "Path to Three.js stage HTML (optional; defaults to first `three` layer in scene)." },
                "t": { "type": "number", "minimum": 0.0 },
                "times": { "type": "array", "minItems": 1, "items": { "type": "number", "minimum": 0.0 } },
                "width": { "type": "integer", "minimum": 64, "maximum": 3840 },
                "height": { "type": "integer", "minimum": 64, "maximum": 3840 },
                "cols": { "type": "integer", "minimum": 1, "maximum": 16 },
                "output": { "type": "string", "minLength": 1 },
                "reload": { "type": "boolean", "description": "Reload stage HTML if reusing a warm preview daemon (default: true)." },
                "include_image": { "type": "boolean", "description": "Return inline base64 PNG MCP image content (default: true)." },
                "max_inline_bytes": { "type": "integer", "minimum": 1024 }
            }),
            &[]
        ),
        tool_def(
            "inspect_layout",
            "Return computed bounding boxes and measured text sizes at a timestamp, optionally with overlap/clipping diagnostics.",
            json!({
                "t": { "type": "number", "minimum": 0.0 },
                "diagnose": { "type": "boolean" },
                "composition": { "type": "string", "minLength": 1 }
            }),
            &[]
        ),
        tool_def(
            "diff_scenes",
            "Compare this scene against another scene at a timestamp and return MAE/RMSE/changed-pixel metrics.",
            json!({
                "other_path": { "type": "string", "minLength": 1 },
                "t": { "type": "number", "minimum": 0.0 },
                "threshold": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
            }),
            &["other_path"]
        ),
        tool_def(
            "render_preview",
            "Render a fast draft preview MP4 (default 480p short-side, 12fps, crf 28, ultrafast) for cheap motion/pacing iteration without full-res encoding.",
            json!({
                "output": { "type": "string", "minLength": 1 },
                "max_short_side": { "type": "integer", "minimum": 64, "maximum": 4320 },
                "max_fps": { "type": "integer", "minimum": 1, "maximum": 120 },
                "crf": { "type": "integer", "minimum": 0, "maximum": 51 },
                "preset": { "type": "string", "enum": FFMPEG_PRESETS },
                "composition": { "type": "string", "minLength": 1 }
            }),
            &["output"]
        ),
        tool_def(
            "render_video",
            "Render the full-resolution scene to an MP4 file with optional crf, preset, and composition profile.",
            json!({
                "output": { "type": "string", "minLength": 1 },
                "crf": { "type": "integer", "minimum": 0, "maximum": 51 },
                "preset": { "type": "string", "enum": FFMPEG_PRESETS },
                "composition": { "type": "string", "minLength": 1 }
            }),
            &["output"]
        ),
        tool_def(
            "detect_beats",
            "Detect audio beat timestamps (in seconds) from an audio or video file for beat-sync automation.",
            json!({
                "audio_path": { "type": "string", "minLength": 1 },
                "sensitivity": { "type": "number", "exclusiveMinimum": 0.0 }
            }),
            &["audio_path"]
        ),
        tool_def(
            "qa_video",
            "Audit a rendered MP4/WebM video for visual & audio defects (black frames, frozen frames, EBU R128 loudness & true-peak clipping).",
            json!({
                "video_path": { "type": "string", "minLength": 1 }
            }),
            &["video_path"]
        ),
        tool_def(
            "check_update",
            "Check if a newer prebuilt rustren release is available (read-only; never mutates the binary automatically — inform the user to run `rustren update`).",
            json!({
                "live": { "type": "boolean", "description": "Query GitHub Releases immediately instead of reading the 24h local cache (default: false)." }
            }),
            &[]
        ),
    ])
}

fn text_content(text: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }] })
}

fn write_scene_atomically(scene_path: &Path, pretty: &str) -> Result<()> {
    let parent = scene_path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = scene_path.file_name().and_then(|n| n.to_str()).unwrap_or("scene.json");
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.rustren-tmp-{}-{seq}", std::process::id()));
    let body = if pretty.ends_with('\n') { pretty.to_string() } else { format!("{pretty}\n") };
    if let Err(e) = std::fs::write(&tmp, body.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("Failed to write temp scene: {}", tmp.display()));
    }
    if let Err(e) = std::fs::rename(&tmp, scene_path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("Failed to replace scene: {}", scene_path.display()));
    }
    Ok(())
}

fn attach_update_notice(payload: &mut Value, notice: Option<&crate::update::UpdateNotice>) {
    if let (Some(obj), Some(n)) = (payload.as_object_mut(), notice) {
        obj.insert("update_available".to_string(), json!(n));
    }
}

fn build_initialize_result(notice: Option<&crate::update::UpdateNotice>) -> Value {
    let mut server_info = json!({
        "name": "rustren-mcp",
        "version": env!("CARGO_PKG_VERSION")
    });
    let mut init_result = json!({
        "protocolVersion": "2024-11-05",
        "capabilities": { "tools": {} },
        "serverInfo": server_info
    });
    if let Some(n) = notice {
        server_info["update_available"] = json!(n);
        init_result["serverInfo"] = server_info;
        init_result["instructions"] = json!(n.message);
    }
    init_result
}

fn call_scene_action(scene_path: &Path, action_val: Value) -> Result<Value> {
    if !crate::cli::is_json_input(scene_path) {
        bail!(
            "MCP scene actions require a JSON scene file (.json); `{}` is not a JSON scene",
            scene_path.display()
        );
    }
    let is_summary = action_val.get("action").and_then(|v| v.as_str()) == Some("get_scene_summary");
    let raw = std::fs::read_to_string(scene_path)
        .with_context(|| format!("Failed to read scene: {}", scene_path.display()))?;
    let root: Value = serde_json::from_str(&raw)
        .with_context(|| format!("Scene file is not valid JSON: {}", scene_path.display()))?;
    let req: ActionRequest = serde_json::from_value(action_val)
        .context("Invalid MCP action arguments")?;

    // Transactional execution: candidate is cloned & fully validated (unknown fields + schema +
    // canvas bounds + capabilities) inside `apply_action_to_json` BEFORE any disk write.
    let outcome = apply_action_to_json(&root, req)?;
    if !outcome.mutated {
        let mut resp_val = serde_json::to_value(&outcome.response)?;
        if is_summary {
            attach_update_notice(
                &mut resp_val,
                crate::update::cached_update_notice().as_ref(),
            );
        }
        return Ok(text_content(serde_json::to_string_pretty(&resp_val)?));
    }

    let pretty = outcome
        .pretty_json
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Mutating action produced no serialized scene"))?;
    write_scene_atomically(scene_path, pretty)?;
    Ok(text_content(format!(
        "{}\npersisted to {}",
        serde_json::to_string_pretty(&outcome.response)?,
        scene_path.display()
    )))
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}
fn arg_f32(args: &Value, key: &str) -> Option<f32> {
    args.get(key).and_then(|v| v.as_f64()).map(|v| v as f32)
}
fn arg_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}

fn load_scene_with_format(scene_path: &Path, composition: Option<&str>) -> Result<(Scene, &'static str)> {
    if crate::cli::is_json_input(scene_path) {
        let raw = std::fs::read_to_string(scene_path)
            .with_context(|| format!("Failed to read scene: {}", scene_path.display()))?;
        crate::lint::validate_no_unknown_fields(&raw)?;
    }
    let compiler = crate::compilers::detect(scene_path)?;
    let mut compiled = compiler.compile(scene_path)?;
    let scene = compiled.as_static_mut();
    if let Some(name) = composition {
        scene.apply_profile(name)?;
    }
    crate::capabilities::validate_scene_capabilities(scene)?;
    Ok((scene.clone(), compiler.format_name()))
}

fn validate_scene_tool(scene_path: &Path, args: &Value) -> Result<Value> {
    let report = crate::lint::validate_scene_file(
        scene_path,
        arg_str(args, "composition"),
        arg_bool(args, "strict_determinism").unwrap_or(false),
        true,
        false,
    )?;
    let mut payload = json!({
        "valid": true,
        "format": report.format,
        "schema_version": report.scene.schema_version,
        "canvas": {
            "width": report.scene.canvas.width,
            "height": report.scene.canvas.height,
            "fps": report.scene.canvas.fps,
            "duration_secs": report.scene.canvas.duration_secs,
        },
        "root_layers": report.scene.layers.len(),
        "warning_count": report.warnings.len(),
        "warnings": report.warnings,
    });
    attach_update_notice(&mut payload, crate::update::cached_update_notice().as_ref());
    Ok(text_content(payload.to_string()))
}

fn saved_multi_snapshot_paths(output: &Path, times: &[f32]) -> Vec<PathBuf> {
    let is_dir = output.is_dir() || output.extension().is_none();
    if is_dir {
        times
            .iter()
            .map(|ts| output.join(format!("frame_{ts:.2}s.png")))
            .collect()
    } else {
        let stem = output.file_stem().and_then(|s| s.to_str()).unwrap_or("snapshot");
        let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("png");
        let parent = output.parent().unwrap_or_else(|| Path::new("."));
        times
            .iter()
            .map(|ts| parent.join(format!("{stem}_{ts:.2}s.{ext}")))
            .collect()
    }
}

fn snapshot_scene_tool(scene_path: &Path, args: &Value) -> Result<Value> {
    let (scene, _) = load_scene_with_format(scene_path, arg_str(args, "composition"))?;
    let times: Vec<f32> = args
        .get("times")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_f64()).map(|v| v as f32).collect())
        .unwrap_or_else(|| vec![arg_f32(args, "t").unwrap_or(0.0)]);
    if times.is_empty() {
        bail!("snapshot_scene: provide `t` or a non-empty `times` array");
    }
    if times.iter().any(|t| !t.is_finite()) {
        bail!("snapshot_scene: timestamps must be finite numbers");
    }
    let output = PathBuf::from(arg_str(args, "output").unwrap_or("snapshot.png"));
    let sheet = arg_bool(args, "sheet").unwrap_or(false);
    let cols = args.get("cols").and_then(|v| v.as_u64()).map(|v| v as u32);
    let include_image = arg_bool(args, "include_image").unwrap_or(true);
    let max_inline_bytes = args
        .get("max_inline_bytes")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(DEFAULT_MAX_INLINE_IMAGE_BYTES);

    let assets = load_cached_assets(&scene, scene_path, false)?;

    let mut image_blocks: Vec<Value> = Vec::new();
    let mut output_files: Vec<PathBuf> = Vec::new();
    let mut inline_bytes_total = 0usize;
    let mut omitted_reason: Option<String> = None;

    if sheet || times.len() == 1 {
        let png_bytes = crate::cli::render::render_snapshots_to_png_bytes(
            &scene, &assets, &times, sheet, cols,
        )?;
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&output, &png_bytes)
            .with_context(|| format!("Failed to write snapshot PNG: {}", output.display()))?;
        output_files.push(output.clone());
        if include_image {
            if png_bytes.len() <= max_inline_bytes {
                inline_bytes_total = png_bytes.len();
                image_blocks.push(json!({
                    "type": "image",
                    "data": encode_base64(&png_bytes),
                    "mimeType": "image/png"
                }));
            } else {
                omitted_reason = Some(format!(
                    "PNG size ({} bytes) exceeds max_inline_bytes ({max_inline_bytes}); inspect file at {}",
                    png_bytes.len(),
                    output.display()
                ));
            }
        }
    } else {
        crate::render_snapshots(&scene, &assets, &times, &output, false, cols)?;
        let paths = saved_multi_snapshot_paths(&output, &times);
        if include_image {
            for p in paths.iter().take(MAX_MULTI_SNAPSHOT_INLINE_FRAMES) {
                if let Ok(bytes) = std::fs::read(p) {
                    if inline_bytes_total + bytes.len() <= max_inline_bytes {
                        inline_bytes_total += bytes.len();
                        image_blocks.push(json!({
                            "type": "image",
                            "data": encode_base64(&bytes),
                            "mimeType": "image/png"
                        }));
                    } else {
                        omitted_reason = Some(format!(
                            "Remaining frames omitted after exceeding max_inline_bytes ({max_inline_bytes}); pass sheet=true for a compact contact sheet"
                        ));
                        break;
                    }
                }
            }
            if omitted_reason.is_none() && paths.len() > MAX_MULTI_SNAPSHOT_INLINE_FRAMES {
                omitted_reason = Some(format!(
                    "Returned first {MAX_MULTI_SNAPSHOT_INLINE_FRAMES}/{} frames inline; pass sheet=true for a full contact sheet",
                    paths.len()
                ));
            }
        }
        output_files = paths;
    }

    let mut meta = json!({
        "ok": true,
        "output": output,
        "output_files": output_files,
        "times": times,
        "count": times.len(),
        "sheet": sheet,
        "image_included": !image_blocks.is_empty(),
        "inline_image_count": image_blocks.len(),
        "inline_bytes": inline_bytes_total,
    });
    if let Some(reason) = omitted_reason {
        meta["image_omitted_reason"] = json!(reason);
    }

    let mut content = vec![json!({ "type": "text", "text": meta.to_string() })];
    content.extend(image_blocks);
    Ok(json!({ "content": content }))
}

fn find_first_three_src(layers: &[crate::schema::Layer]) -> Option<String> {
    for l in layers {
        match &l.kind {
            crate::schema::LayerKind::Three { src, .. } => return Some(src.clone()),
            crate::schema::LayerKind::Container { children, .. } => {
                if let Some(found) = find_first_three_src(children) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

/// Resolve `snapshot_three` output paths against the scene directory so a warm
/// daemon's working directory can never misplace the PNG. Absolute paths are
/// returned unchanged.
fn resolve_three_snapshot_output(scene_path: &Path, output: &str) -> PathBuf {
    let out = PathBuf::from(output);
    if out.is_absolute() {
        return out;
    }
    let base = match scene_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    base.join(out)
}

struct WarmThreeDaemon {
    html_path: PathBuf,
    state_path: PathBuf,
    port: u16,
    token: String,
    child: std::process::Child,
}

impl WarmThreeDaemon {
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn stop(mut self) {
        let agent = ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(2))
            .build();
        let _ = agent
            .post(&format!("http://127.0.0.1:{}/stop", self.port))
            .set("x-preview-token", &self.token)
            .send_string("{}");
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.state_path);
    }
}

static MCP_THREE_DAEMON: OnceLock<Mutex<Option<WarmThreeDaemon>>> = OnceLock::new();

pub(crate) fn shutdown_warm_three_daemon() {
    if let Some(lock) = MCP_THREE_DAEMON.get()
        && let Ok(mut guard) = lock.lock()
        && let Some(daemon) = guard.take()
    {
        daemon.stop();
    }
}

fn post_warm_three_snap(
    port: u16,
    token: &str,
    html_path: &Path,
    output: &Path,
    times: &[f32],
    width: u32,
    height: u32,
    cols: u32,
    reload: bool,
) -> Result<()> {
    let abs_out = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()?.join(output)
    };
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(60))
        .build();
    let payload = json!({
        "html": html_path,
        "times": times,
        "cols": cols,
        "reload": reload,
        "width": width,
        "height": height,
        "outPath": abs_out,
    });
    let resp = agent
        .post(&format!("http://127.0.0.1:{port}/snap"))
        .set("Content-Type", "application/json")
        .set("x-preview-token", token)
        .send_string(&payload.to_string())
        .context("warm preview daemon /snap request failed")?;
    let body: Value = serde_json::from_reader(resp.into_reader())
        .context("invalid JSON response from warm preview daemon")?;
    if body.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        bail!(
            "warm preview daemon error: {}",
            body.get("error").and_then(|v| v.as_str()).unwrap_or("unknown")
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn try_warm_three_snapshot(
    script: &Path,
    html_path: &Path,
    node_paths: &[PathBuf],
    output: &Path,
    times: &[f32],
    width: u32,
    height: u32,
    cols: u32,
    reload: bool,
) -> Result<()> {
    let canon_html = std::fs::canonicalize(html_path).unwrap_or_else(|_| html_path.to_path_buf());
    let lock = MCP_THREE_DAEMON.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());

    if let Some(daemon) = guard.as_mut() {
        if daemon.html_path == canon_html
            && daemon.is_alive()
            && post_warm_three_snap(
                daemon.port,
                &daemon.token,
                &canon_html,
                output,
                times,
                width,
                height,
                cols,
                reload,
            )
            .is_ok()
        {
            return Ok(());
        }
        if let Some(old) = guard.take() {
            old.stop();
        }
    }

    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let state_path = std::env::temp_dir().join(format!(
        "rustren_mcp_three_daemon_{}_{}.json",
        std::process::id(),
        seq
    ));
    let _ = std::fs::remove_file(&state_path);

    let mut cmd = std::process::Command::new("node");
    cmd.arg(script)
        .arg("serve")
        .arg("--html")
        .arg(&canon_html)
        .args([
            "--width",
            &width.to_string(),
            "--height",
            &height.to_string(),
            "--idle-timeout",
            "180000",
        ])
        .arg("--state")
        .arg(&state_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    for nm in node_paths {
        cmd.arg("--node-modules").arg(nm);
    }
    if !node_paths.is_empty()
        && let Ok(joined) = std::env::join_paths(node_paths)
    {
        cmd.env("NODE_PATH", joined);
    }

    let mut child = cmd.spawn().context("Failed to spawn warm preview_three daemon")?;
    let ready_line = {
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("warm preview daemon stdout unavailable"))?;
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        line
    };
    if !ready_line.starts_with("PREVIEW_READY ") {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&state_path);
        bail!("warm preview daemon did not report PREVIEW_READY");
    }
    let state_raw = std::fs::read_to_string(&state_path)
        .context("warm preview daemon did not write state file")?;
    let state_json: Value = serde_json::from_str(&state_raw)?;
    let port = state_json["port"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("missing port in daemon state"))? as u16;
    let token = state_json["token"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing token in daemon state"))?
        .to_string();

    // Freshly loaded page already reflects disk state, so skip redundant reload on the first snap.
    let res = post_warm_three_snap(
        port,
        &token,
        &canon_html,
        output,
        times,
        width,
        height,
        cols,
        false,
    );
    let daemon = WarmThreeDaemon {
        html_path: canon_html,
        state_path,
        port,
        token,
        child,
    };
    if res.is_ok() {
        *guard = Some(daemon);
        Ok(())
    } else {
        daemon.stop();
        res
    }
}

fn snapshot_three_tool(scene_path: &Path, args: &Value) -> Result<Value> {
    snapshot_three_tool_with_script(scene_path, args, None)
}

fn snapshot_three_tool_with_script(
    scene_path: &Path,
    args: &Value,
    script_override: Option<&Path>,
) -> Result<Value> {
    let (scene, _) = load_scene_with_format(scene_path, None)?;
    let src = match arg_str(args, "src") {
        Some(s) => s.to_string(),
        None => find_first_three_src(&scene.layers).ok_or_else(|| {
            anyhow::anyhow!("snapshot_three: no `src` provided and scene has no `three` layer")
        })?,
    };
    let trimmed = src.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        bail!("snapshot_three requires a local HTML file, got remote URL: {src}");
    }
    let html_path = crate::assets::resolve_to_path_with_base(
        trimmed,
        Path::new(".rustren_cache"),
        scene_path.parent(),
    )?;
    let script = match script_override {
        Some(p) => p.to_path_buf(),
        None => crate::assets::locate_preview_three_script(&html_path, scene_path.parent())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Could not locate scripts/preview_three.mjs for snapshot_three (set RUSTREN_THREE_PREVIEW_SCRIPT or run from repo root)"
                )
            })?,
    };

    let times: Vec<f32> = args
        .get("times")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_f64())
                .map(|v| v as f32)
                .filter(|t| t.is_finite())
                .collect()
        })
        .unwrap_or_else(|| vec![arg_f32(args, "t").unwrap_or(0.0)]);
    if times.is_empty() || times.iter().any(|t| !t.is_finite()) {
        bail!("snapshot_three: provide finite `t` or a non-empty `times` array");
    }

    // Default fast preview resolution preserving canvas aspect ratio (capped at 480px short side)
    let cw = scene.canvas.width.max(16) as f64;
    let ch = scene.canvas.height.max(16) as f64;
    let short = cw.min(ch);
    let scale = (480.0 / short).min(1.0);
    let default_w = (((cw * scale).round() as u32 + 1) & !1).max(64);
    let default_h = (((ch * scale).round() as u32 + 1) & !1).max(64);
    let width = args
        .get("width")
        .and_then(|v| v.as_u64())
        .map(|v| v.clamp(64, 3840) as u32)
        .unwrap_or(default_w);
    let height = args
        .get("height")
        .and_then(|v| v.as_u64())
        .map(|v| v.clamp(64, 3840) as u32)
        .unwrap_or(default_h);
    let cols = args
        .get("cols")
        .and_then(|v| v.as_u64())
        .map(|v| v.clamp(1, 16) as u32)
        .unwrap_or_else(|| (times.len() as u32).clamp(1, 4));
    let output = resolve_three_snapshot_output(
        scene_path,
        arg_str(args, "output").unwrap_or("three_snapshot.png"),
    );
    let reload = arg_bool(args, "reload").unwrap_or(true);
    let include_image = arg_bool(args, "include_image").unwrap_or(true);
    let max_inline_bytes = args
        .get("max_inline_bytes")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(DEFAULT_MAX_INLINE_IMAGE_BYTES);

    let times_csv = times
        .iter()
        .map(|t| format!("{t:.4}"))
        .collect::<Vec<_>>()
        .join(",");
    let node_paths = crate::assets::collect_three_node_paths(&html_path, &script, scene_path.parent());

    let use_warm_daemon = script_override.is_none()
        && std::env::var("RUSTREN_THREE_WARM_DAEMON").as_deref() != Ok("0");
    let warm_ok = use_warm_daemon
        && try_warm_three_snapshot(
            &script,
            &html_path,
            &node_paths,
            &output,
            &times,
            width,
            height,
            cols,
            reload,
        )
        .is_ok();

    if !warm_ok {
        let mut cmd = std::process::Command::new("node");
        cmd.arg(&script)
            .arg("snap")
            .arg("--html")
            .arg(&html_path)
            .arg("--out")
            .arg(&output)
            .arg("--times")
            .arg(&times_csv)
            .args([
                "--width",
                &width.to_string(),
                "--height",
                &height.to_string(),
                "--cols",
                &cols.to_string(),
            ]);
        if reload {
            cmd.arg("--reload");
        }
        for nm in &node_paths {
            cmd.arg("--node-modules").arg(nm);
        }
        if !node_paths.is_empty()
            && let Ok(joined) = std::env::join_paths(&node_paths)
        {
            cmd.env("NODE_PATH", joined);
        }

        let out = cmd
            .output()
            .with_context(|| format!("Failed to invoke node {}", script.display()))?;
        if !out.status.success() {
            let stderr_s = String::from_utf8_lossy(&out.stderr);
            let stdout_s = String::from_utf8_lossy(&out.stdout);
            bail!(
                "snapshot_three failed ({}): {}{}",
                out.status,
                stderr_s.trim(),
                if stdout_s.trim().is_empty() {
                    String::new()
                } else {
                    format!("\nstdout: {}", stdout_s.trim())
                }
            );
        }
    }

    let png_bytes = std::fs::read(&output)
        .with_context(|| format!("snapshot_three did not produce PNG at {}", output.display()))?;
    let mut image_blocks: Vec<Value> = Vec::new();
    let mut inline_bytes = 0usize;
    let mut omitted_reason: Option<String> = None;
    if include_image {
        if png_bytes.len() <= max_inline_bytes {
            inline_bytes = png_bytes.len();
            image_blocks.push(json!({
                "type": "image",
                "data": encode_base64(&png_bytes),
                "mimeType": "image/png"
            }));
        } else {
            omitted_reason = Some(format!(
                "PNG size ({} bytes) exceeds max_inline_bytes ({max_inline_bytes}); inspect file at {}",
                png_bytes.len(),
                output.display()
            ));
        }
    }

    let mut meta = json!({
        "ok": true,
        "src": src,
        "output": output,
        "width": width,
        "height": height,
        "times": times,
        "count": times.len(),
        "cols": cols,
        "image_included": !image_blocks.is_empty(),
        "inline_bytes": inline_bytes,
    });
    if let Some(reason) = omitted_reason {
        meta["image_omitted_reason"] = json!(reason);
    }
    let mut content = vec![json!({ "type": "text", "text": meta.to_string() })];
    content.extend(image_blocks);
    Ok(json!({ "content": content }))
}

fn inspect_layout_tool(scene_path: &Path, args: &Value) -> Result<Value> {
    let t = arg_f32(args, "t").unwrap_or(0.0);
    let (scene, _) = load_scene_with_format(scene_path, arg_str(args, "composition"))?;
    let assets = load_cached_assets(&scene, scene_path, true)?;
    let layout = crate::renderer::inspect_layout_at_time(&scene, &assets, t)?;
    let payload = if arg_bool(args, "diagnose").unwrap_or(false) {
        json!({ "layout": layout, "diagnostics": crate::renderer::diagnose_layout_at_time(&scene, &assets, t)? })
    } else {
        json!({ "layout": layout })
    };
    Ok(text_content(payload.to_string()))
}

fn diff_scenes_tool(scene_path: &Path, args: &Value) -> Result<Value> {
    let other = arg_str(args, "other_path")
        .ok_or_else(|| anyhow::anyhow!("diff_scenes: missing `other_path`"))?;
    let t = arg_f32(args, "t").unwrap_or(0.0);
    let threshold = arg_f32(args, "threshold").unwrap_or(0.01);
    let report = crate::run_diff(scene_path, Path::new(other), t, threshold, None, Path::new(".rustren_cache"))?;
    Ok(text_content(
        json!({
            "ok": report.mae as f32 <= threshold,
            "t": t,
            "other_path": other,
            "mae": report.mae,
            "rmse": report.rmse,
            "changed_pixels_pct": report.changed_pct,
            "threshold": threshold,
        })
        .to_string(),
    ))
}

fn render_preview_tool(scene_path: &Path, args: &Value) -> Result<Value> {
    let output = PathBuf::from(
        arg_str(args, "output")
            .ok_or_else(|| anyhow::anyhow!("render_preview: missing `output`"))?,
    );
    let max_short_side = args
        .get("max_short_side")
        .and_then(|v| v.as_u64())
        .unwrap_or(480)
        .clamp(64, 4320) as u32;
    let max_fps = args
        .get("max_fps")
        .and_then(|v| v.as_u64())
        .unwrap_or(12)
        .clamp(1, 120) as u32;
    let crf = args
        .get("crf")
        .and_then(|v| v.as_u64())
        .unwrap_or(28)
        .min(51) as u8;
    let preset = arg_str(args, "preset").unwrap_or("ultrafast");
    if !FFMPEG_PRESETS.contains(&preset) {
        bail!("render_preview: unsupported preset `{preset}`");
    }

    let (mut scene, _) = load_scene_with_format(scene_path, arg_str(args, "composition"))?;
    scene.apply_draft_preview(max_short_side, max_fps);
    crate::render_scene_to_file_with_base(
        &scene,
        &output,
        Path::new(".rustren_cache"),
        scene_path.parent(),
        crf,
        preset,
        false,
    )?;
    Ok(text_content(
        json!({
            "ok": true,
            "draft": true,
            "output": output,
            "width": scene.canvas.width,
            "height": scene.canvas.height,
            "fps": scene.canvas.fps,
            "duration_secs": scene.canvas.duration_secs,
            "crf": crf,
            "preset": preset,
        })
        .to_string(),
    ))
}

fn render_video_tool(scene_path: &Path, args: &Value) -> Result<Value> {
    let output = PathBuf::from(
        arg_str(args, "output")
            .ok_or_else(|| anyhow::anyhow!("render_video: missing `output`"))?,
    );
    let crf = args
        .get("crf")
        .and_then(|v| v.as_u64())
        .unwrap_or(18)
        .min(51) as u8;
    let preset = arg_str(args, "preset").unwrap_or("medium");
    if !FFMPEG_PRESETS.contains(&preset) {
        bail!("render_video: unsupported preset `{preset}`");
    }
    let (scene, _) = load_scene_with_format(scene_path, arg_str(args, "composition"))?;
    crate::render_scene_to_file_with_base(&scene, &output, Path::new(".rustren_cache"), scene_path.parent(), crf, preset, false)?;
    Ok(text_content(json!({ "ok": true, "output": output, "crf": crf, "preset": preset }).to_string()))
}

pub fn handle_mcp_request(req: &Value, scene_path: &Path) -> Option<Value> {
    let id = req.get("id")?.clone();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

    let result = match method {
        "initialize" => Ok(build_initialize_result(
            crate::update::cached_update_notice().as_ref(),
        )),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(json!({}));
            let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let mut args = match params.get("arguments").cloned() {
                Some(v) if !v.is_null() => v,
                _ => json!({}),
            };
            match tool_name {
                "validate_scene" => validate_scene_tool(scene_path, &args),
                "snapshot_scene" => snapshot_scene_tool(scene_path, &args),
                "snapshot_three" => snapshot_three_tool(scene_path, &args),
                "inspect_layout" => inspect_layout_tool(scene_path, &args),
                "diff_scenes" => diff_scenes_tool(scene_path, &args),
                "render_preview" => render_preview_tool(scene_path, &args),
                "render_video" => render_video_tool(scene_path, &args),
                "detect_beats" => crate::encoder::detect_audio_beats(
                    Path::new(arg_str(&args, "audio_path").unwrap_or("")),
                    arg_f32(&args, "sensitivity").unwrap_or(1.5),
                )
                .map(|b| text_content(serde_json::to_string_pretty(&b).unwrap_or_default())),
                "qa_video" => crate::qa::run_qa_silent(Path::new(arg_str(&args, "video_path").unwrap_or("")))
                    .map(|r| text_content(serde_json::to_string_pretty(&r).unwrap_or_default())),
                "check_update" => crate::update::check_update_status(arg_bool(&args, "live").unwrap_or(false))
                    .map(|r| text_content(serde_json::to_string_pretty(&r).unwrap_or_default())),
                other => {
                    if let Some(obj) = args.as_object_mut() {
                        obj.insert("action".to_string(), Value::String(other.to_string()));
                    }
                    call_scene_action(scene_path, args)
                }
            }
        }
        other => Err(anyhow::anyhow!("Method not found: {other}")),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": format!("{e:#}") } }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_scene_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustren_mcp_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn test_resolve_three_snapshot_output_relative_to_scene_parent() {
        let dir = std::env::temp_dir().join(format!("rustren_mcp_out_{}", std::process::id()));
        let scene = dir.join("scene.json");
        assert_eq!(
            resolve_three_snapshot_output(&scene, "three_snap.png"),
            dir.join("three_snap.png")
        );

        let absolute = dir.join("nested").join("absolute_snap.png");
        assert_eq!(
            resolve_three_snapshot_output(&scene, absolute.to_str().unwrap()),
            absolute
        );

        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            resolve_three_snapshot_output(Path::new("scene.json"), "three_snap.png"),
            cwd.join("three_snap.png")
        );
    }

    const MINIMAL_SCENE: &str = r##"{
  "canvas": { "width": 640, "height": 360, "fps": 30, "duration_secs": 2.0, "background": "#000000" },
  "layers": []
}"##;

    fn call(scene_path: &Path, tool: &str, args: Value) -> Value {
        let req = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": args }
        });
        handle_mcp_request(&req, scene_path).unwrap()
    }

    #[test]
    fn test_mcp_initialize_and_tools_list() {
        let dummy = Path::new("nonexistent.json");
        let init_resp = handle_mcp_request(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }), dummy).unwrap();
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "rustren-mcp");

        let list_resp = handle_mcp_request(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }), dummy).unwrap();
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 20);
        for name in [
            "get_scene_summary",
            "get_layer_details",
            "add_layer",
            "remove_layer",
            "update_layer",
            "add_animation",
            "update_animation",
            "reorder_layers",
            "update_canvas",
            "patch_scene",
            "validate_scene",
            "snapshot_scene",
            "snapshot_three",
            "inspect_layout",
            "diff_scenes",
            "render_preview",
            "render_video",
            "detect_beats",
            "qa_video",
            "check_update",
        ] {
            let tool = tools
                .iter()
                .find(|t| t["name"] == name)
                .unwrap_or_else(|| panic!("missing MCP tool {name}"));
            assert_eq!(
                tool["inputSchema"]["additionalProperties"],
                json!(false),
                "tool {name} must set additionalProperties: false"
            );
        }
    }

    #[test]
    fn test_mcp_update_notice_surfaces_in_initialize_and_tool_payload() {
        let none_init = build_initialize_result(None);
        assert!(none_init.get("instructions").is_none());
        assert!(none_init["serverInfo"].get("update_available").is_none());

        let notice = crate::update::UpdateNotice::new(
            "0.7.0",
            "0.7.1",
            "https://github.com/sharriffajar/rustren/releases/tag/v0.7.1".to_string(),
        );
        let init = build_initialize_result(Some(&notice));
        assert_eq!(init["serverInfo"]["update_available"]["latest_version"], "0.7.1");
        let instr = init["instructions"].as_str().unwrap();
        assert!(instr.contains("v0.7.1") && instr.contains("rustren update"));

        let mut payload = json!({ "valid": true });
        attach_update_notice(&mut payload, Some(&notice));
        assert_eq!(payload["update_available"]["upgrade_command"], "rustren update");
        assert!(payload["update_available"]["message"].as_str().unwrap().contains("v0.7.1"));
    }

    #[test]
    fn test_mcp_add_layer_persists_to_disk() {
        let path = temp_scene_path("persist.json");
        std::fs::write(&path, MINIMAL_SCENE).unwrap();

        let layer = json!({ "type": "rect", "x": 10.0, "y": 10.0, "width": 100.0, "height": 50.0, "color": "#FF0000" });
        let resp = call(&path, "add_layer", json!({ "layer": layer }));
        assert!(resp.get("error").is_none(), "{resp}");
        assert!(resp["result"]["content"][0]["text"].as_str().unwrap().contains("persisted to"));

        let on_disk: Scene = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk.layers.len(), 1);
        assert!(matches!(on_disk.layers[0].kind, crate::schema::LayerKind::Rect { .. }));

        let resp = call(&path, "remove_layer", json!({ "index": 0 }));
        assert!(resp.get("error").is_none(), "{resp}");
        let on_disk: Scene = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(on_disk.layers.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_mcp_mutation_rolls_back_and_preserves_disk_bytes_on_validation_failure() {
        let path = temp_scene_path("rollback.json");
        let initial = r##"{
  "canvas": { "width": 640, "height": 360, "fps": 30, "duration_secs": 2.0, "background": "#0B1020" },
  "layers": [{ "name": "box", "type": "rect", "x": 10, "y": 10, "width": 80, "height": 80, "color": "#38BDF8" }]
}
"##;
        std::fs::write(&path, initial).unwrap();

        // 1. Unknown field typo `colour` in add_layer MUST error & leave file byte-identical!
        let bad_add = call(
            &path,
            "add_layer",
            json!({ "layer": { "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "colour": "#FF0000" } }),
        );
        assert!(bad_add.get("error").is_some(), "expected unknown-field rejection: {bad_add}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);

        // 2. Unknown field in add_animation MUST error & leave file byte-identical!
        let bad_anim = call(
            &path,
            "add_animation",
            json!({ "index": 0, "animation": { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0, "bogus_ease": true } }),
        );
        assert!(bad_anim.get("error").is_some(), "expected animation unknown-field rejection: {bad_anim}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);

        // 3. Multi-op patch_scene where op[0] mutates canvas and op[1] introduces invalid field MUST leave file byte-identical!
        let bad_patch = call(
            &path,
            "patch_scene",
            json!({
                "operations": [
                    { "op": "replace", "path": "/canvas/fps", "value": 60 },
                    { "op": "add", "path": "/layers/0/bogus_prop", "value": 999 }
                ]
            }),
        );
        assert!(bad_patch.get("error").is_some(), "expected patch_scene validation rollback: {bad_patch}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);

        // 4. Zero canvas width in update_canvas MUST error & leave file byte-identical!
        let bad_canvas = call(&path, "update_canvas", json!({ "patch": { "width": 0 } }));
        assert!(bad_canvas.get("error").is_some(), "{bad_canvas}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_mcp_snapshot_returns_inline_base64_png_image_content() {
        let dir = std::env::temp_dir().join(format!("rustren_mcp_snap_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("snap_scene.json");
        let png_out = dir.join("snap.png");
        let sheet_out = dir.join("sheet.png");
        std::fs::write(
            &path,
            r##"{
  "canvas": { "width": 160, "height": 90, "fps": 30, "duration_secs": 1.0, "background": "#0F172A" },
  "layers": [{ "type": "rect", "x": 20, "y": 20, "width": 60, "height": 40, "color": "#22D3EE" }]
}"##,
        )
        .unwrap();

        // Single frame snapshot: returns [text, image] with exact base64 of saved PNG!
        let resp = call(&path, "snapshot_scene", json!({ "t": 0.0, "output": png_out }));
        assert!(resp.get("error").is_none(), "{resp}");
        let content = resp["result"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2, "expected [text, image] content blocks");
        let meta: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(meta["ok"], true);
        assert_eq!(meta["image_included"], true);
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["mimeType"], "image/png");
        let disk_bytes = std::fs::read(&png_out).unwrap();
        assert!(disk_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(content[1]["data"].as_str().unwrap(), encode_base64(&disk_bytes));

        // Contact sheet snapshot: returns [text, image]
        let sheet_resp = call(
            &path,
            "snapshot_scene",
            json!({ "times": [0.0, 0.5], "sheet": true, "output": sheet_out }),
        );
        assert!(sheet_resp.get("error").is_none(), "{sheet_resp}");
        let sc = sheet_resp["result"]["content"].as_array().unwrap();
        assert_eq!(sc.len(), 2);
        assert_eq!(sc[1]["type"], "image");
        assert_eq!(sc[1]["mimeType"], "image/png");

        // Opt-out `include_image: false` returns only text
        let no_img = call(
            &path,
            "snapshot_scene",
            json!({ "t": 0.0, "output": png_out, "include_image": false }),
        );
        assert_eq!(no_img["result"]["content"].as_array().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mcp_validate_and_layout_return_json() {
        let path = temp_scene_path("validate.json");
        std::fs::write(&path, MINIMAL_SCENE).unwrap();

        let resp = call(&path, "validate_scene", json!({}));
        assert!(resp.get("error").is_none(), "{resp}");
        let payload: Value = serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["valid"], true);
        assert_eq!(payload["root_layers"], 0);

        let resp = call(&path, "inspect_layout", json!({ "t": 0.0 }));
        assert!(resp.get("error").is_none(), "{resp}");
        let payload: Value = serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(payload["layout"].is_array(), "{payload}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_mcp_writes_pretty_json_and_keeps_authored_shape() {
        let path = temp_scene_path("pretty.json");
        std::fs::write(&path, MINIMAL_SCENE).unwrap();
        let layer = json!({ "type": "circle", "cx": 100.0, "cy": 100.0, "r": 40.0, "color": "#38BDF8" });
        let resp = call(&path, "add_layer", json!({ "layer": layer }));
        assert!(resp.get("error").is_none(), "{resp}");
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.starts_with("{\n"), "scene is pretty-printed: {raw}");
        assert!(!raw.contains("null"), "{raw}");
        assert!(!raw.contains("backface_visible"), "{raw}");
        let on_disk: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(on_disk["layers"][0]["color"], "#38BDF8");
        assert_eq!(on_disk["canvas"]["background"], "#000000");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_mcp_add_animation_persists() {
        let path = temp_scene_path("anim.json");
        std::fs::write(
            &path,
            r##"{
  "canvas": { "width": 640, "height": 360, "fps": 30, "duration_secs": 2.0, "background": "#000000" },
  "layers": [{ "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "color": "#FFFFFF" }]
}"##,
        )
        .unwrap();
        let animation = json!({ "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0 });
        let resp = call(&path, "add_animation", json!({ "index": 0, "animation": animation }));
        assert!(resp.get("error").is_none(), "{resp}");
        let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk["layers"][0]["animations"].as_array().unwrap().len(), 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_mcp_three_fast_inspect_layout_and_snapshot_three_inline_png() {
        let dir = std::env::temp_dir().join(format!("rustren_mcp_three_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stage_path = dir.join("stage.html");
        let scene_path = dir.join("scene.json");
        let out_png = dir.join("three_snap.png");

        std::fs::write(
            &stage_path,
            r#"<!doctype html><html><body style="margin:0;overflow:hidden;background:#0B1020">
            <canvas id="c" width="320" height="180" style="width:100vw;height:100vh;display:block"></canvas>
            <script>
              const c = document.getElementById('c');
              const ctx = c.getContext('2d');
              window.renderFrame = (t) => {
                c.width = window.innerWidth; c.height = window.innerHeight;
                ctx.fillStyle = '#0F172A'; ctx.fillRect(0, 0, c.width, c.height);
                ctx.fillStyle = '#F97316';
                ctx.beginPath();
                ctx.arc(c.width * (0.25 + 0.5 * Math.min(1, t)), c.height * 0.5, 36, 0, Math.PI * 2);
                ctx.fill();
              };
              window.renderFrame(0);
              window.__SCENE_READY__ = true;
            </script></body></html>"#,
        )
        .unwrap();

        std::fs::write(
            &scene_path,
            r##"{
  "canvas": { "width": 1280, "height": 720, "fps": 24, "duration_secs": 3.0, "background": "#0B1020" },
  "layers": [
    { "name": "bg3d", "type": "three", "src": "stage.html", "x": 0, "y": 0 },
    { "name": "label", "type": "text", "x": 80, "y": 80, "content": "3D Fast Path", "font_size": 48, "color": "#FFFFFF" }
  ]
}"##,
        )
        .unwrap();

        // 1. inspect_layout MUST NOT render a 3D video — must complete fast and report full 1280x720 box!
        let t0 = std::time::Instant::now();
        let lay_resp = call(&scene_path, "inspect_layout", json!({ "t": 0.5, "diagnose": true }));
        let elapsed_ms = t0.elapsed().as_millis();
        assert!(lay_resp.get("error").is_none(), "{lay_resp}");
        assert!(elapsed_ms < 2000, "inspect_layout on <three> was too slow ({elapsed_ms}ms)");
        let lay_payload: Value =
            serde_json::from_str(lay_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let three_box = &lay_payload["layout"][0];
        assert_eq!(three_box["type"], "three");
        assert_eq!(three_box["w"], 1280.0);
        assert_eq!(three_box["h"], 720.0);

        // 2. snapshot_three auto-discovers `stage.html`, passes exact CLI args, and returns inline base64 PNG!
        // Always verified with a zero-dependency Node mock script (CI-safe without Chrome/puppeteer).
        let mock_script = dir.join("mock_preview_three.mjs");
        std::fs::write(
            &mock_script,
            r#"import fs from 'fs';
const args = process.argv.slice(2);
const outIdx = args.indexOf('--out');
const htmlIdx = args.indexOf('--html');
if (args[0] !== 'snap' || outIdx < 0 || htmlIdx < 0 || !fs.existsSync(args[htmlIdx + 1])) {
  console.error('invalid args:', args);
  process.exit(2);
}
// Minimal valid 1x1 PNG
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aRX0AAAAASUVORK5CYII=', 'base64');
fs.writeFileSync(args[outIdx + 1], png);
"#,
        )
        .unwrap();
        let mock_out = dir.join("mock_three_snap.png");
        let mock_res = snapshot_three_tool_with_script(
            &scene_path,
            &json!({ "times": [0.0, 1.0], "width": 320, "height": 180, "cols": 2, "output": mock_out }),
            Some(&mock_script),
        )
        .unwrap();
        let mock_content = mock_res["content"].as_array().unwrap();
        assert_eq!(mock_content.len(), 2, "expected [text, image] from snapshot_three");
        assert_eq!(mock_content[1]["type"], "image");
        assert_eq!(mock_content[1]["mimeType"], "image/png");
        let mock_bytes = std::fs::read(&mock_out).unwrap();
        assert!(mock_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(mock_content[1]["data"].as_str().unwrap(), encode_base64(&mock_bytes));

        // 3. When local puppeteer-core is installed, ALSO exercise real scripts/preview_three.mjs + Chromium!
        // Browser availability is environment-dependent (missing Chromium, unusable sandbox);
        // skip only on launch/environment errors so real script regressions still fail the test.
        if Path::new("node_modules/puppeteer-core").exists() {
            let snap_resp = call(
                &scene_path,
                "snapshot_three",
                json!({ "times": [0.0, 1.0], "width": 320, "height": 180, "cols": 2, "output": out_png }),
            );
            let env_launch_failure = snap_resp
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .is_some_and(|msg| {
                    [
                        "Failed to launch the browser process",
                        "Could not find Chrome",
                        "No usable sandbox",
                        "error while loading shared libraries",
                    ]
                    .iter()
                    .any(|needle| msg.contains(needle))
                });
            if env_launch_failure {
                eprintln!(
                    "skipping real Chromium snapshot_three assertion: browser unavailable in this environment"
                );
            } else {
                assert!(snap_resp.get("error").is_none(), "{snap_resp}");
                let content = snap_resp["result"]["content"].as_array().unwrap();
                assert_eq!(content.len(), 2, "expected [text, image] from snapshot_three");
                assert_eq!(content[1]["type"], "image");
                assert_eq!(content[1]["mimeType"], "image/png");
                let disk_bytes = std::fs::read(&out_png).unwrap();
                assert!(disk_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
                assert_eq!(content[1]["data"].as_str().unwrap(), encode_base64(&disk_bytes));
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_encode_base64_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
        assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64(&[0xFF, 0x00, 0xAB, 0xCD]), "/wCrzQ==");
    }

    #[test]
    fn test_mcp_asset_cache_fingerprint_invalidation() {
        let dir = std::env::temp_dir().join(format!("rustren_mcp_fp_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let img = dir.join("pic.png");
        std::fs::write(&img, b"v1-bytes").unwrap();

        let scene_a: Scene = serde_json::from_value(json!({
            "canvas": { "width": 640, "height": 360, "fps": 30, "duration_secs": 2.0 },
            "layers": [
                { "type": "image", "src": "pic.png", "x": 10.0, "y": 10.0, "width": 100.0, "height": 100.0 }
            ]
        }))
        .unwrap();
        let mut scene_moved = scene_a.clone();
        if let LayerKind::Image { x, .. } = &mut scene_moved.layers[0].kind {
            *x = 220.0;
        }
        // Moving a layer without changing asset paths or files MUST keep the same asset fingerprint.
        let fp1 = mcp_asset_cache_fingerprint(&scene_a, Some(&dir), false);
        let fp2 = mcp_asset_cache_fingerprint(&scene_moved, Some(&dir), false);
        assert_eq!(fp1, fp2);
        assert_ne!(fp1, mcp_asset_cache_fingerprint(&scene_a, Some(&dir), true));

        // Modifying the asset file size on disk MUST invalidate the fingerprint.
        std::fs::write(&img, b"v2-longer-bytes-changed").unwrap();
        let fp3 = mcp_asset_cache_fingerprint(&scene_a, Some(&dir), false);
        assert_ne!(fp1, fp3);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
