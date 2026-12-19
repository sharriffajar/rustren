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
    "text",
    "image",
    "svg",
    "video",
    "lottie",
    "caption",
    "container",
    "scene3d",
    "vector2d",
    "web",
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

fn hash_layer_assets(hasher: &mut DefaultHasher, base_dir: Option<&Path>, layers: &[Layer]) {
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
            LayerKind::Scene3d { src, .. } => {
                "scene3d".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Web { src, .. } => {
                "web".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
            }
            LayerKind::Vector2d {
                src,
                script,
                vars,
                transparent,
                strict,
                ..
            } => {
                "vector2d".hash(hasher);
                hash_asset_path_meta(hasher, base_dir, src);
                script.hash(hasher);
                transparent.hash(hasher);
                strict.hash(hasher);
                for (k, v) in vars {
                    k.hash(hasher);
                    v.to_bits().hash(hasher);
                }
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
                hash_layer_assets(hasher, base_dir, children);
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
    hash_layer_assets(&mut hasher, base_dir, &scene.layers);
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
        obj.entry("type".to_string())
            .or_insert_with(|| json!("object"));
        obj.entry("additionalProperties".to_string())
            .or_insert_with(|| json!(false));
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
    let file_name = scene_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("scene.json");
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{file_name}.rustren-tmp-{}-{seq}",
        std::process::id()
    ));
    let body = if pretty.ends_with('\n') {
        pretty.to_string()
    } else {
        format!("{pretty}\n")
    };
    if let Err(e) = std::fs::write(&tmp, body.as_bytes()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("Failed to write temp scene: {}", tmp.display()));
    }
    if let Err(e) = std::fs::rename(&tmp, scene_path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e)
            .with_context(|| format!("Failed to replace scene: {}", scene_path.display()));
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
    let req: ActionRequest =
        serde_json::from_value(action_val).context("Invalid MCP action arguments")?;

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

fn load_scene_with_format(
    scene_path: &Path,
    composition: Option<&str>,
) -> Result<(Scene, &'static str)> {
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
        let stem = output
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("snapshot");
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
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_f64())
                .map(|v| v as f32)
                .collect()
        })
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
    let report = crate::run_diff(
        scene_path,
        Path::new(other),
        t,
        threshold,
        None,
        Path::new(".rustren_cache"),
    )?;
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
        arg_str(args, "output").ok_or_else(|| anyhow::anyhow!("render_video: missing `output`"))?,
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
        json!({ "ok": true, "output": output, "crf": crf, "preset": preset }).to_string(),
    ))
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
                "inspect_layout" => inspect_layout_tool(scene_path, &args),
                "diff_scenes" => diff_scenes_tool(scene_path, &args),
                "render_preview" => render_preview_tool(scene_path, &args),
                "render_video" => render_video_tool(scene_path, &args),
                "detect_beats" => crate::encoder::detect_audio_beats(
                    Path::new(arg_str(&args, "audio_path").unwrap_or("")),
                    arg_f32(&args, "sensitivity").unwrap_or(1.5),
                )
                .map(|b| text_content(serde_json::to_string_pretty(&b).unwrap_or_default())),
                "qa_video" => {
                    crate::qa::run_qa_silent(Path::new(arg_str(&args, "video_path").unwrap_or("")))
                        .map(|r| text_content(serde_json::to_string_pretty(&r).unwrap_or_default()))
                }
                "check_update" => {
                    crate::update::check_update_status(arg_bool(&args, "live").unwrap_or(false))
                        .map(|r| text_content(serde_json::to_string_pretty(&r).unwrap_or_default()))
                }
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
        Err(e) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": format!("{e:#}") } })
        }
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
        let init_resp = handle_mcp_request(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
            dummy,
        )
        .unwrap();
        assert_eq!(init_resp["result"]["serverInfo"]["name"], "rustren-mcp");

        let list_resp = handle_mcp_request(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            dummy,
        )
        .unwrap();
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 19);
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
        assert_eq!(
            init["serverInfo"]["update_available"]["latest_version"],
            "0.7.1"
        );
        let instr = init["instructions"].as_str().unwrap();
        assert!(instr.contains("v0.7.1") && instr.contains("rustren update"));

        let mut payload = json!({ "valid": true });
        attach_update_notice(&mut payload, Some(&notice));
        assert_eq!(
            payload["update_available"]["upgrade_command"],
            "rustren update"
        );
        assert!(
            payload["update_available"]["message"]
                .as_str()
                .unwrap()
                .contains("v0.7.1")
        );
    }

    #[test]
    fn test_mcp_add_layer_persists_to_disk() {
        let path = temp_scene_path("persist.json");
        std::fs::write(&path, MINIMAL_SCENE).unwrap();

        let layer = json!({ "type": "rect", "x": 10.0, "y": 10.0, "width": 100.0, "height": 50.0, "color": "#FF0000" });
        let resp = call(&path, "add_layer", json!({ "layer": layer }));
        assert!(resp.get("error").is_none(), "{resp}");
        assert!(
            resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("persisted to")
        );

        let on_disk: Scene =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk.layers.len(), 1);
        assert!(matches!(
            on_disk.layers[0].kind,
            crate::schema::LayerKind::Rect { .. }
        ));

        let resp = call(&path, "remove_layer", json!({ "index": 0 }));
        assert!(resp.get("error").is_none(), "{resp}");
        let on_disk: Scene =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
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
        assert!(
            bad_add.get("error").is_some(),
            "expected unknown-field rejection: {bad_add}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), initial);

        // 2. Unknown field in add_animation MUST error & leave file byte-identical!
        let bad_anim = call(
            &path,
            "add_animation",
            json!({ "index": 0, "animation": { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0, "bogus_ease": true } }),
        );
        assert!(
            bad_anim.get("error").is_some(),
            "expected animation unknown-field rejection: {bad_anim}"
        );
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
        assert!(
            bad_patch.get("error").is_some(),
            "expected patch_scene validation rollback: {bad_patch}"
        );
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
        let resp = call(
            &path,
            "snapshot_scene",
            json!({ "t": 0.0, "output": png_out }),
        );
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
        assert_eq!(
            content[1]["data"].as_str().unwrap(),
            encode_base64(&disk_bytes)
        );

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
        let payload: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["valid"], true);
        assert_eq!(payload["root_layers"], 0);

        let resp = call(&path, "inspect_layout", json!({ "t": 0.0 }));
        assert!(resp.get("error").is_none(), "{resp}");
        let payload: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(payload["layout"].is_array(), "{payload}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_mcp_writes_pretty_json_and_keeps_authored_shape() {
        let path = temp_scene_path("pretty.json");
        std::fs::write(&path, MINIMAL_SCENE).unwrap();
        let layer = json!({ "type": "rect", "x": 80.0, "y": 80.0, "width": 80.0, "height": 80.0, "color": "#38BDF8" });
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
        let resp = call(
            &path,
            "add_animation",
            json!({ "index": 0, "animation": animation }),
        );
        assert!(resp.get("error").is_none(), "{resp}");
        let on_disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            on_disk["layers"][0]["animations"].as_array().unwrap().len(),
            1
        );
        let _ = std::fs::remove_file(&path);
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
