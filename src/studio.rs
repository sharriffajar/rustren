use anyhow::Result;
use axum::{
    Router,
    extract::{State, ws::{Message, WebSocket, WebSocketUpgrade}},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse},
    routing::get,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::assets::AssetStore;
use crate::schema::Scene;
use crate::{capabilities, compilers, lint, premul_to_rgba_image, render_scene_to_file, renderer};

const DEFAULT_STUDIO_SCENE: &str = r##"{
  "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 4.0, "background": { "color": "#0b0d13" } },
  "layers": [
    { "type": "rect", "x": 340, "y": 210, "width": 600, "height": 300, "color": "#1e293b" },
    { "type": "text", "x": 640, "y": 360, "anchor": "center", "content": "RUSTREN STUDIO", "font_size": 48, "color": "#60a5fa" }
  ]
}"##;

/// Launch the browser-based Rustren live studio web server and WebSocket handler.
pub async fn run_studio(
    input_path: Option<&Path>,
    host: &str,
    port: u16,
    cache_dir: &Path,
) -> Result<()> {
    #[derive(Clone)]
    struct StudioState {
        cache_dir: PathBuf,
        input_path: Option<PathBuf>,
    }

    let state = StudioState {
        cache_dir: cache_dir.to_path_buf(),
        input_path: input_path.map(Path::to_path_buf),
    };

    let app = Router::new()
        .route("/", get(|| async { Html(include_str!("studio.html")) }))
        .route(
            "/logo.png",
            get(|| async {
                ([(header::CONTENT_TYPE, "image/png")], include_bytes!("../assets/logo.png").as_slice())
            }),
        )
        .route(
            "/ws",
            get(|headers: HeaderMap, ws: WebSocketUpgrade, State(state): State<StudioState>| async move {
                if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
                    let ok = origin.starts_with("http://127.0.0.1")
                        || origin.starts_with("http://localhost")
                        || origin.starts_with("http://[::1]");
                    if !ok {
                        return (StatusCode::FORBIDDEN, "Cross-origin WebSocket rejected").into_response();
                    }
                }
                ws.on_upgrade(move |socket| handle_studio_ws(socket, state.cache_dir, state.input_path))
                    .into_response()
            }),
        )
        .with_state(state);

    let addr = format!("{host}:{port}");
    println!("🦀 rustren studio / preview listening at http://{addr}");
    if let Some(p) = input_path {
        println!("   Loading scene: {}", p.display());
    }
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    open_browser(&format!("http://{addr}"));
    axum::serve(listener, app).await?;
    Ok(())
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[derive(serde::Deserialize)]
struct StudioReq {
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    scene: Option<String>,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    t: Option<f32>,
    #[serde(default)]
    variables: Option<Map<String, Value>>,
    #[serde(default)]
    layer_index: Option<usize>,
    #[serde(default)]
    dx: Option<f32>,
    #[serde(default)]
    dy: Option<f32>,
    #[serde(default)]
    ds: Option<f32>,
    #[serde(default)]
    drot: Option<f32>,
}

async fn send_json(socket: &mut WebSocket, payload: Value) {
    let _ = socket.send(Message::Text(payload.to_string())).await;
}

async fn send_err(socket: &mut WebSocket, msg: impl Into<String>) {
    send_json(socket, json!({ "error": msg.into() })).await;
}

fn parse_scene_from_str(
    raw_content: &str,
    name_or_path: &str,
    vars: Option<&Map<String, Value>>,
) -> Result<(Scene, String, Vec<Value>, Value)> {
    let detected_vars: Vec<Value> = scraper::Html::parse_document(raw_content)
        .select(&scraper::Selector::parse("html[data-composition-variables]").unwrap())
        .next()
        .and_then(|el| el.value().attr("data-composition-variables"))
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    let mut sub_vars = HashMap::new();
    for dv in &detected_vars {
        if let (Some(id), Some(def)) = (dv.get("id").and_then(|v| v.as_str()), dv.get("default")) {
            let val = vars.and_then(|m| m.get(id)).unwrap_or(def);
            sub_vars.insert(id.to_string(), compilers::json_scalar_to_string(val));
        }
    }
    if let Some(v_map) = vars {
        for (k, val) in v_map {
            sub_vars.insert(k.clone(), compilers::json_scalar_to_string(val));
        }
    }
    let content = if sub_vars.is_empty() {
        raw_content.to_string()
    } else {
        compilers::html::substitute_variables(raw_content, &sub_vars)
    };

    let is_html = name_or_path.ends_with(".html") || name_or_path.ends_with(".htm");
    let scene = if is_html {
        compilers::html::parse_html_scene(&content)?
    } else {
        serde_json::from_str::<Scene>(&content)?
    };
    let scene_val = json!({
        "canvas": {
            "width": scene.canvas.width,
            "height": scene.canvas.height,
            "fps": scene.canvas.fps,
            "duration_secs": scene.canvas.duration_secs,
        },
        "layers": scene.layers.iter().map(|l| json!({
            "name": l.name,
            "type": l.kind_name(),
            "start_sec": l.start_sec,
            "duration_secs": l.duration_secs,
            "animations": l.animations.iter().map(|a| json!({
                "start_sec": a.start_sec,
                "end_sec": a.end_sec,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>()
    });
    Ok((scene, name_or_path.to_string(), detected_vars, scene_val))
}

fn load_current_scene(
    dropped: Option<&(String, String)>,
    input_path: Option<&Path>,
    vars: Option<&Map<String, Value>>,
) -> Result<(Scene, String, Vec<Value>, Value)> {
    if let Some((fname, fcontent)) = dropped {
        parse_scene_from_str(fcontent, fname, vars)
    } else if let Some(path) = input_path {
        let content = std::fs::read_to_string(path)?;
        parse_scene_from_str(&content, &path.display().to_string(), vars)
    } else {
        let scene: Scene = serde_json::from_str(DEFAULT_STUDIO_SCENE)?;
        let scene_val = json!({
            "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 4.0 },
            "layers": [
                { "id": "background", "type": "rect", "start_sec": 0.0, "duration_secs": 4.0 },
                { "id": "title", "type": "text", "start_sec": 0.0, "duration_secs": 4.0 }
            ]
        });
        Ok((scene, "default_scene.json".to_string(), vec![], scene_val))
    }
}

async fn handle_studio_ws(mut socket: WebSocket, cache_dir: PathBuf, input_path: Option<PathBuf>) {
    let mut dropped_file: Option<(String, String)> = None;
    let mut layer_offsets: HashMap<usize, (f32, f32)> = HashMap::new();
    let mut layer_scales: HashMap<usize, f32> = HashMap::new();
    let mut layer_rots: HashMap<usize, f32> = HashMap::new();

    while let Some(Ok(msg)) = socket.recv().await {
        let Message::Text(txt) = msg else { continue };
        let req: StudioReq = match serde_json::from_str(&txt) {
            Ok(r) => r,
            Err(e) => {
                send_err(&mut socket, format!("Invalid request: {e}")).await;
                continue;
            }
        };

        match req.action.as_deref() {
            Some("transform_layer") => {
                let idx = req.layer_index.unwrap_or(0);
                if let Some(ds) = req.ds {
                    let s = layer_scales.entry(idx).or_insert(1.0);
                    *s = (*s + ds).clamp(0.05, 10.0);
                }
                if let Some(drot) = req.drot {
                    *layer_rots.entry(idx).or_insert(0.0) += drot;
                }
                send_json(&mut socket, json!({ "type": "layer_transformed", "layer_index": idx })).await;
                continue;
            }
            Some("move_layer") => {
                let idx = req.layer_index.unwrap_or(0);
                let entry = layer_offsets.entry(idx).or_insert((0.0, 0.0));
                entry.0 += req.dx.unwrap_or(0.0);
                entry.1 += req.dy.unwrap_or(0.0);
                send_json(&mut socket, json!({ "type": "layer_moved", "layer_index": idx })).await;
                continue;
            }
            Some("load_file") => {
                layer_offsets.clear();
                if let (Some(fname), Some(fcontent)) = (req.filename, req.content) {
                    match parse_scene_from_str(&fcontent, &fname, None) {
                        Ok((_, path_str, vars, scene_val)) => {
                            dropped_file = Some((fname, fcontent));
                            send_json(&mut socket, json!({ "type": "init", "scene": scene_val, "path": path_str, "variables": vars })).await;
                        }
                        Err(e) => send_err(&mut socket, format!("Failed to parse dropped file: {e:#}")).await,
                    }
                }
                continue;
            }
            Some("export_mp4") => {
                match load_current_scene(dropped_file.as_ref(), input_path.as_deref(), req.variables.as_ref()) {
                    Ok((scene, _, _, _)) => {
                        let out_path = PathBuf::from("rustren_studio_export.mp4");
                        let (cache_clone, out_clone) = (cache_dir.clone(), out_path.clone());
                        match tokio::task::spawn_blocking(move || render_scene_to_file(&scene, &out_clone, &cache_clone)).await {
                            Ok(Ok(())) => send_json(&mut socket, json!({ "type": "export_done", "path": out_path.display().to_string() })).await,
                            Ok(Err(e)) => send_err(&mut socket, format!("Export failed: {e:#}")).await,
                            Err(e) => send_err(&mut socket, format!("Export task panicked: {e}")).await,
                        }
                    }
                    Err(e) => send_err(&mut socket, format!("Export failed: {e:#}")).await,
                }
                continue;
            }
            Some("get_scene") => {
                match load_current_scene(dropped_file.as_ref(), input_path.as_deref(), None) {
                    Ok((_, path_str, vars, scene_val)) => {
                        send_json(&mut socket, json!({ "type": "init", "scene": scene_val, "path": path_str, "variables": vars })).await;
                    }
                    Err(e) => send_err(&mut socket, format!("Failed to load scene: {e:#}")).await,
                }
                continue;
            }
            _ => {}
        }

        let t = req.t.unwrap_or(0.0);
        let start = std::time::Instant::now();
        let render_res: Result<(Vec<u8>, u32, u32)> = (|| {
            let mut scene = if let Some(ref s_str) = req.scene {
                lint::validate_no_unknown_fields(s_str)?;
                serde_json::from_str::<Scene>(s_str)?
            } else {
                load_current_scene(dropped_file.as_ref(), input_path.as_deref(), req.variables.as_ref())?.0
            };
            for (&idx, &(ox, oy)) in &layer_offsets {
                if let Some(layer) = scene.layers.get_mut(idx) { layer.translate(ox, oy); }
            }
            for (&idx, &smul) in &layer_scales {
                if let Some(layer) = scene.layers.get_mut(idx) { layer.scale_by(smul); }
            }
            for (&idx, &drot) in &layer_rots {
                if let Some(layer) = scene.layers.get_mut(idx) { layer.rotate_by(drot); }
            }
            capabilities::validate_scene_capabilities(&scene)?;
            let assets = AssetStore::load_for_scene(&scene, &cache_dir)?;
            let rgba = renderer::render_frame_at_time(&scene, &assets, t)?;
            let img = premul_to_rgba_image(scene.canvas.width, scene.canvas.height, rgba)?;
            let mut png_bytes = Vec::new();
            img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)?;
            Ok((png_bytes, scene.canvas.width, scene.canvas.height))
        })();

        match render_res {
            Ok((png_bytes, width, height)) => {
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                let _ = socket.send(Message::Binary(png_bytes)).await;
                send_json(&mut socket, json!({ "type": "stats", "width": width, "height": height, "ms": ms })).await;
            }
            Err(e) => send_err(&mut socket, format!("{e:#}")).await,
        }
    }
}
