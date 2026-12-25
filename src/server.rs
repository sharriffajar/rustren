use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Path as AxumPath, Query, State},
    http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{RwLock, Semaphore, mpsc};
use uuid::Uuid;

use crate::{
    collect_lint_warnings,
    remote::{MAX_BUNDLE_ZIP_BYTES, extract_scene_bundle, validate_bundle_scene_paths},
    render_scene_to_file, render_scene_to_file_with_base,
    schema::Scene,
    security::{
        ServiceLimits, build_safe_http_agent, validate_remote_url, validate_scene_for_service,
    },
};

#[derive(Clone)]
pub struct ServeConfig {
    pub host: String,
    pub port: u16,
    pub workers: usize,
    pub output_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub ttl_secs: u64,
    pub rate_limit_per_min: usize,
    pub api_key: Option<String>,
    pub limits: ServiceLimits,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "snake_case")]
enum JobStatus {
    Queued,
    Processing,
    Completed,
    Failed,
}

#[derive(Clone)]
struct JobRecord {
    id: String,
    status: JobStatus,
    created_at: Instant,
    finished_at: Option<Instant>,
    render_secs: Option<f32>,
    output_path: Option<PathBuf>,
    error: Option<String>,
}

struct QueuedJob {
    id: String,
    scene: Scene,
    webhook_url: Option<String>,
    bundle_dir: Option<PathBuf>,
    crf: Option<u8>,
    preset: Option<String>,
}

struct TempDirGuard(Option<PathBuf>);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(ref dir) = self.0 {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct BundleJobQuery {
    crf: Option<u8>,
    preset: Option<String>,
    draft: Option<bool>,
    final_quality: Option<bool>,
    composition: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct BundleSnapshotQuery {
    t: Option<String>,
    sheet: Option<bool>,
    cols: Option<u32>,
    composition: Option<String>,
    draft: Option<bool>,
}

fn cached_worker_capabilities() -> &'static (String, String) {
    static CAPS: OnceLock<(String, String)> = OnceLock::new();
    CAPS.get_or_init(|| {
        let (gpu_3d, _) = crate::scene3d::gpu_3d_summary();
        let video_encoder = crate::encoder::detect_video_encoder().to_string();
        (gpu_3d, video_encoder)
    })
}

fn validate_bundle_preset(preset: &str) -> Result<(), Response> {
    const ALLOWED: &[&str] = &[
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
    if ALLOWED.contains(&preset) {
        Ok(())
    } else {
        Err(api_error(
            StatusCode::BAD_REQUEST,
            format!("Invalid preset '{preset}'"),
        ))
    }
}

async fn extract_and_validate_bundle(
    body: Bytes,
    bundle_dir: PathBuf,
    composition: Option<String>,
    limits: ServiceLimits,
) -> Result<Scene, Response> {
    let dir_clone = bundle_dir.clone();
    let res = tokio::task::spawn_blocking(move || -> anyhow::Result<Scene> {
        let scene_path = extract_scene_bundle(&body, &dir_clone)?;
        let content = std::fs::read_to_string(&scene_path)?;
        let mut scene = crate::compilers::json::parse_json_scene_with_base(
            &content,
            Some(&dir_clone),
            &scene_path,
        )?;
        if let Some(comp_name) = composition {
            scene.apply_profile(&comp_name)?;
        }
        crate::capabilities::validate_scene_capabilities(&scene)?;
        validate_bundle_scene_paths(&scene, &dir_clone)?;
        let mut bundle_limits = limits;
        bundle_limits.allow_local_paths = true;
        validate_scene_for_service(&scene, &bundle_limits)?;
        Ok(scene)
    })
    .await;

    match res {
        Ok(Ok(scene)) => Ok(scene),
        Ok(Err(e)) => {
            let _ = tokio::fs::remove_dir_all(&bundle_dir).await;
            Err(api_error(StatusCode::BAD_REQUEST, format!("{e:#}")))
        }
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&bundle_dir).await;
            Err(api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Bundle extraction panicked: {e}"),
            ))
        }
    }
}

#[derive(Clone)]
struct AppState {
    config: ServeConfig,
    jobs: Arc<RwLock<HashMap<String, JobRecord>>>,
    rate_limits: Arc<RwLock<HashMap<IpAddr, Vec<Instant>>>>,
    tx: mpsc::Sender<QueuedJob>,
    semaphore: Arc<Semaphore>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ScenePayload<E> {
    Wrapped {
        scene: Scene,
        #[serde(default)]
        composition: Option<String>,
        #[serde(flatten)]
        extra: E,
    },
    Direct(Scene),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct JobExtra {
    webhook_url: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SnapshotExtra {
    time: Option<f32>,
    times: Option<Vec<f32>>,
    sheet: Option<bool>,
    cols: Option<u32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LayoutExtra {
    time: Option<f32>,
}

#[derive(Deserialize)]
struct LlmProxyRequest {
    target_url: String,
    #[serde(default)]
    api_key: String,
    body: serde_json::Value,
}

const EMBEDDED_SCHEMA_JSON: &str = include_str!("../schema.json");
const EMBEDDED_GUIDE_MD: &str = include_str!("../SCHEMA.md");
const MAX_RATE_LIMIT_IPS: usize = 10_000;
const MAX_SNAPSHOT_FRAMES: usize = 16;

fn extract_clean_json(raw: &str) -> String {
    let no_bom = raw.trim_start_matches('\u{FEFF}').trim();
    if serde_json::from_str::<serde_json::Value>(no_bom).is_ok() {
        return no_bom.to_string();
    }
    if let (Some(start), Some(end)) = (no_bom.find('{'), no_bom.rfind('}'))
        && end >= start
    {
        let sliced = &no_bom[start..=end];
        if serde_json::from_str::<serde_json::Value>(sliced).is_ok() {
            return sliced.to_string();
        }
        return sliced
            .replace(['\u{201C}', '\u{201D}'], "\"")
            .replace(['\u{2018}', '\u{2019}'], "'");
    }
    no_bom.to_string()
}

fn api_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

fn proxy_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (
        status,
        Json(serde_json::json!({ "error": { "message": msg.into() } })),
    )
        .into_response()
}

fn ok_response(content_type: &'static str, body: impl Into<Body>) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .body(body.into())
        .unwrap_or_else(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Response error"))
}

fn constant_time_eq_str(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

fn check_auth(headers: &HeaderMap, expected: &Option<String>) -> Result<(), Response> {
    let Some(secret) = expected else {
        return Ok(());
    };
    let bearer_ok = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .is_some_and(|t| constant_time_eq_str(t, secret));
    let header_ok = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| constant_time_eq_str(t, secret));
    if bearer_ok || header_ok {
        Ok(())
    } else {
        Err(api_error(
            StatusCode::UNAUTHORIZED,
            "Invalid or missing API key",
        ))
    }
}

fn prune_rate_limits(map: &mut HashMap<IpAddr, Vec<Instant>>, now: Instant) {
    let window = Duration::from_secs(60);
    map.retain(|_, ts| {
        ts.retain(|t| now.duration_since(*t) < window);
        !ts.is_empty()
    });
}

async fn check_rate_limit(state: &AppState, ip: IpAddr) -> Result<(), Response> {
    let mut map = state.rate_limits.write().await;
    let now = Instant::now();
    if map.len() >= MAX_RATE_LIMIT_IPS && !map.contains_key(&ip) {
        prune_rate_limits(&mut map, now);
        if map.len() >= MAX_RATE_LIMIT_IPS {
            return Err(api_error(
                StatusCode::TOO_MANY_REQUESTS,
                "Rate limit table full, please retry later",
            ));
        }
    }
    let timestamps = map.entry(ip).or_default();
    let window = Duration::from_secs(60);
    timestamps.retain(|t| now.duration_since(*t) < window);
    if timestamps.len() >= state.config.rate_limit_per_min {
        return Err(api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "Rate limit exceeded, please retry later",
        ));
    }
    timestamps.push(now);
    Ok(())
}

async fn auth_and_limit(state: &AppState, headers: &HeaderMap, ip: IpAddr) -> Result<(), Response> {
    check_auth(headers, &state.config.api_key)?;
    check_rate_limit(state, ip).await
}

fn parse_json_body<T: DeserializeOwned>(body: &Bytes, label: &str) -> Result<T, Response> {
    let raw = std::str::from_utf8(body)
        .map(extract_clean_json)
        .map_err(|_| api_error(StatusCode::BAD_REQUEST, "Request body must be valid UTF-8"))?;
    serde_json::from_str(&raw).map_err(|e| {
        api_error(
            StatusCode::BAD_REQUEST,
            format!("Invalid {label} JSON: {e}"),
        )
    })
}

fn prepare_scene(
    mut scene: Scene,
    composition: Option<String>,
    limits: &ServiceLimits,
) -> Result<Scene, Response> {
    if let Some(comp_name) = composition {
        scene
            .apply_profile(&comp_name)
            .map_err(|e| api_error(StatusCode::BAD_REQUEST, e.to_string()))?;
    }
    crate::capabilities::validate_scene_capabilities(&scene)
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e.to_string()))?;
    validate_scene_for_service(&scene, limits)
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(scene)
}

async fn get_index(State(state): State<AppState>) -> Response {
    let version = env!("CARGO_PKG_VERSION");
    let auth_note = if state.config.api_key.is_some() {
        "Required for `/validate` and `/jobs*`. Send `Authorization: Bearer <API_KEY>` or `x-api-key: <API_KEY>`."
    } else {
        "Not required on this server (no API key configured)."
    };
    let notice_block = std::env::var("RUSTREN_API_NOTICE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| format!("\n> **Note:** {s}\n"))
        .unwrap_or_default();
    let base_url = std::env::var("RUSTREN_PUBLIC_BASE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("http://localhost:{}", state.config.port));
    let limits = &state.config.limits;
    let body = format!(
        r##"# Rustren Video Rendering API (v{version})
{notice_block}
Headless, programmatic MP4 video rendering API. Submit a JSON scene description and download the rendered MP4 video.

**Base URL:** `{base_url}` (e.g. `GET {base_url}/health`, `POST {base_url}/snapshot`, `POST {base_url}/jobs`).

## Authentication
{auth_note}

## Quickstart Workflow for AI Agents
1. **Learn the Scene Format**: Fetch `GET ./guide` (human/LLM authoring guide), `GET ./schema` (JSON Schema), and `GET ./capabilities` (supported layers, effects, transitions, easing).
2. **Validate & Preview Fast (Zero-Encode)**:
   - `POST ./validate` with your Scene JSON to catch schema, capability, or lint issues.
   - `POST ./layout` with `{{"scene": <Scene>, "time": 2.0}}` to inspect computed bounding boxes and overlap/clipping diagnostics.
   - `POST ./snapshot` with `{{"scene": <Scene>, "times": [0.5, 2.0, 4.0], "sheet": true}}` to get a PNG contact sheet in ~1s without encoding MP4!
3. **Submit Render Job**: `POST ./jobs` with either a raw Scene JSON object or `{{"scene": <Scene>, "composition": "<optional_profile>", "webhook_url": "<optional_https_url>"}}`. Returns `202 Accepted` with `{{"job_id": "...", "status": "queued", "warnings": [...]}}`.
4. **Poll & Download**: Poll `GET ./jobs/{{job_id}}` until `status` is `"completed"` (or `"failed"`), then download the MP4 from `GET ./jobs/{{job_id}}/video` (include the same auth header).

## Endpoints
| Method | Path | Auth | Description |
| --- | --- | --- | --- |
| `GET` | `./` or `./llms.txt` | Public | This API discovery guide (Markdown) |
| `GET` | `./health` | Public | Server status, worker count, active jobs, `gpu_3d`, and `video_encoder` |
| `GET` | `./capabilities` | Public | Supported layer types, effects, transitions, easing (JSON) |
| `GET` | `./schema` | Public | Full Scene JSON Schema |
| `GET` | `./guide` | Public | Detailed Scene authoring guide (`SCHEMA.md`) |
| `POST` | `./validate` | Auth | Validate Scene JSON and return lint warnings |
| `POST` | `./layout` | Auth | Inspect bounding boxes & overlap/clip diagnostics at `time` (JSON) |
| `POST` | `./snapshot` | Auth | Render single frame or contact sheet grid as `image/png` (max 16 timestamps) |
| `POST` | `./snapshot/bundle` | Auth (key required) | Render frame(s) from a self-contained ZIP scene+assets bundle (`<=100 MiB`) |
| `POST` | `./jobs` | Auth | Queue a video render job (`202 Accepted`) |
| `POST` | `./jobs/bundle` | Auth (key required) | Queue a video render job from a self-contained ZIP scene+assets bundle (`<=100 MiB`) |
| `GET` | `./jobs/{{id}}` | Auth | Check job status (`queued`, `processing`, `completed`, `failed`) |
| `GET` | `./jobs/{{id}}/video` | Auth | Download rendered `video/mp4` once completed |

## Server Limits
- Max resolution: `{max_w}x{max_h}` @ `{max_fps}` fps
- Max duration: `{max_dur}`
- Workers: `{workers}` | Rate limit: `{rl}` req/min | Video TTL: `{ttl}s`
- Local filesystem paths in scenes: `{local_paths}` (use `https://` URLs or inline SVG/Canvas/Text layers when `false`)

## Minimal Example
```bash
# 1. Submit a 3-second test video
curl -sS -X POST "{base_url}/jobs" \
  -H "Authorization: Bearer $API_KEY" \
  -H "Content-Type: application/json" \
  -d '{{
    "canvas": {{
      "width": 1280,
      "height": 720,
      "fps": 30,
      "duration_secs": 3.0,
      "background": "#0f172a"
    }},
    "layers": [
      {{
        "type": "text",
        "content": "Hello from Rustren!",
        "x": 640,
        "y": 360,
        "font_size": 64,
        "color": "#ffffff",
        "anchor": "center"
      }}
    ]
  }}'

# 2. Poll status
curl -sS -H "Authorization: Bearer $API_KEY" "{base_url}/jobs/$JOB_ID"

# 3. Download MP4
curl -sS -H "Authorization: Bearer $API_KEY" "{base_url}/jobs/$JOB_ID/video" -o out.mp4
```

## Public Visual Asset Catalog (Free, Ready for `image.src` & `matte_layer`)
- Manifest: https://nvm.web.id/rustren/studio/assets/catalog/catalog.json
- Media base: https://nvm.web.id/rustren/studio/assets/catalog/media/<id>.jpg
- Includes 18 lightweight 1280x720 assets: 8 neutral 3D/glass backdrops, 6 monochrome optical overlays (`screen`/`overlay`/`multiply`), and 4 high-contrast luma mattes (`track_matte: "luma"`).

## Authoring Rules (Modular Rigs & Curated Lottie)
- **Avoid monolithic static `<svg>`**: Split characters/diagrams into modular `<container>` + `<include>` rigs with `pivot_x`/`pivot_y` and `expr` (`sin`/`cos`) — unclipped containers propagate `parent_transform` directly without clipping or resampling blur.
- **Lottie read-only policy**: Never hand-generate or edit raw Bodymovin Lottie JSON. Use curated `.json` assets with `progress` (animatable `0.0..1.0` for beat-sync scrubbing) and `color_overrides` (matches `sid`, `nm`, or exact `#rrggbb`).
- **Radial gradients & transitions**: `Circle`, `Rect`, and `Container` support `radial-gradient(circle at X% Y%, ...)` and `cx`/`cy`/`fx`/`fy`/`r`; `<container timeline="series" transition="fade|pan-up|pan-left|iris">` lowers automatically to `overlap_secs` + animations/mattes.
"##,
        max_w = limits.max_width,
        max_h = limits.max_height,
        max_fps = limits.max_fps,
        max_dur = if limits.max_duration_secs <= 0.0 {
            "unlimited".to_string()
        } else {
            format!("{}s", limits.max_duration_secs)
        },
        workers = state.config.workers,
        rl = state.config.rate_limit_per_min,
        ttl = state.config.ttl_secs,
        local_paths = limits.allow_local_paths,
    );
    ok_response("text/markdown; charset=utf-8", body)
}

async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    let jobs = state.jobs.read().await;
    let active_jobs = jobs
        .values()
        .filter(|j| matches!(j.status, JobStatus::Queued | JobStatus::Processing))
        .count();
    let (gpu_3d, video_encoder) = cached_worker_capabilities();
    let limits = &state.config.limits;
    Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "workers": state.config.workers,
        "active_jobs": active_jobs,
        "total_tracked_jobs": jobs.len(),
        "gpu_3d": gpu_3d,
        "video_encoder": video_encoder,
        "limits": {
            "max_duration_secs": if limits.max_duration_secs <= 0.0 { None } else { Some(limits.max_duration_secs) },
            "max_width": limits.max_width,
            "max_height": limits.max_height,
            "max_pixels": limits.max_pixels,
            "max_fps": limits.max_fps,
        },
    }))
}

async fn validate_endpoint(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(resp) = check_auth(&headers, &state.config.api_key) {
        return resp;
    }
    if let Ok(raw_str) = std::str::from_utf8(&body) {
        let cleaned = extract_clean_json(raw_str);
        if let Err(e) = crate::lint::validate_no_unknown_fields(&cleaned) {
            return api_error(StatusCode::BAD_REQUEST, e.to_string());
        }
    }
    let scene: Scene = match parse_json_body(&body, "scene") {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let scene = match prepare_scene(scene, None, &state.config.limits) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let warnings: Vec<String> = crate::lint::collect_scene_warnings(&scene, false, false, None)
        .into_iter()
        .map(|w| w.to_text())
        .collect();
    Json(serde_json::json!({ "valid": true, "warnings": warnings })).into_response()
}

async fn accept_scene_request<E: DeserializeOwned + Default>(
    state: &AppState,
    headers: &HeaderMap,
    ip: IpAddr,
    body: &Bytes,
    label: &str,
) -> Result<(Scene, E), Response> {
    auth_and_limit(state, headers, ip).await?;
    let (raw_scene, composition, extra) = match parse_json_body::<ScenePayload<E>>(body, label)? {
        ScenePayload::Wrapped {
            scene,
            composition,
            extra,
        } => (scene, composition, extra),
        ScenePayload::Direct(scene) => (scene, None, E::default()),
    };
    let scene = prepare_scene(raw_scene, composition, &state.config.limits)?;
    Ok((scene, extra))
}

async fn snapshot_endpoint(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (scene, extra) =
        match accept_scene_request::<SnapshotExtra>(&state, &headers, addr.ip(), &body, "snapshot")
            .await
        {
            Ok(v) => v,
            Err(resp) => return resp,
        };
    let times = match extra.times {
        Some(v) if !v.is_empty() => v,
        _ => vec![extra.time.unwrap_or(0.0)],
    };
    if times.len() > MAX_SNAPSHOT_FRAMES {
        return api_error(
            StatusCode::BAD_REQUEST,
            format!("Too many snapshot timestamps (max {MAX_SNAPSHOT_FRAMES})"),
        );
    }
    let sheet = extra.sheet.unwrap_or(times.len() > 1);
    let cols = extra.cols;
    let Ok(_permit) = state.semaphore.clone().acquire_owned().await else {
        return api_error(StatusCode::SERVICE_UNAVAILABLE, "Render queue is closed");
    };
    let cache_dir = state.config.cache_dir.clone();
    let res = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        let assets = crate::assets::AssetStore::load_for_scene_with_base(&scene, &cache_dir, None)?;
        crate::render_snapshots_to_png_bytes(&scene, &assets, &times, sheet, cols)
    })
    .await;
    match res {
        Ok(Ok(png)) => ok_response("image/png", png),
        Ok(Err(e)) => api_error(StatusCode::BAD_REQUEST, format!("Snapshot failed: {e}")),
        Err(e) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Snapshot worker panicked: {e}"),
        ),
    }
}

async fn layout_endpoint(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (scene, extra) =
        match accept_scene_request::<LayoutExtra>(&state, &headers, addr.ip(), &body, "layout")
            .await
        {
            Ok(v) => v,
            Err(resp) => return resp,
        };
    let time = extra.time.unwrap_or(0.0);
    let Ok(_permit) = state.semaphore.clone().acquire_owned().await else {
        return api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Render worker pool unavailable",
        );
    };
    let cache_dir = state.config.cache_dir.clone();
    let res = tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        let assets = crate::assets::AssetStore::load_for_scene_with_base(&scene, &cache_dir, None)?;
        let layers = crate::renderer::inspect_layout_at_time(&scene, &assets, time)?;
        let diagnostics = crate::renderer::diagnose_layout_at_time(&scene, &assets, time)?;
        Ok(serde_json::json!({ "time": time, "layers": layers, "diagnostics": diagnostics }))
    })
    .await;
    match res {
        Ok(Ok(val)) => Json(val).into_response(),
        Ok(Err(e)) => api_error(
            StatusCode::BAD_REQUEST,
            format!("Layout inspect failed: {e}"),
        ),
        Err(e) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Layout worker panicked: {e}"),
        ),
    }
}

async fn submit_job(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (scene, extra) =
        match accept_scene_request::<JobExtra>(&state, &headers, addr.ip(), &body, "job").await {
            Ok(v) => v,
            Err(resp) => return resp,
        };
    let webhook_url = extra.webhook_url;
    if let Some(ref url) = webhook_url
        && let Err(e) = validate_remote_url(url)
    {
        return api_error(StatusCode::BAD_REQUEST, format!("Invalid webhook_url: {e}"));
    }

    let warnings = collect_lint_warnings(&scene);
    let job_id = Uuid::new_v4().to_string();
    state.jobs.write().await.insert(
        job_id.clone(),
        JobRecord {
            id: job_id.clone(),
            status: JobStatus::Queued,
            created_at: Instant::now(),
            finished_at: None,
            render_secs: None,
            output_path: None,
            error: None,
        },
    );
    if state
        .tx
        .send(QueuedJob {
            id: job_id.clone(),
            scene,
            webhook_url,
            bundle_dir: None,
            crf: None,
            preset: None,
        })
        .await
        .is_err()
    {
        return api_error(StatusCode::SERVICE_UNAVAILABLE, "Render queue is closed");
    }
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "job_id": job_id, "status": JobStatus::Queued, "warnings": warnings })),
    )
        .into_response()
}

async fn submit_job_bundle(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<BundleJobQuery>,
    body: Bytes,
) -> Response {
    if state.config.api_key.is_none() {
        return api_error(
            StatusCode::FORBIDDEN,
            "Bundle offload endpoints require RUSTREN_API_KEY to be configured on the server",
        );
    }
    if let Err(resp) = auth_and_limit(&state, &headers, addr.ip()).await {
        return resp;
    }
    if let Some(crf) = query.crf
        && crf > 51
    {
        return api_error(StatusCode::BAD_REQUEST, "crf must be between 0 and 51");
    }
    if let Some(ref preset) = query.preset
        && let Err(resp) = validate_bundle_preset(preset)
    {
        return resp;
    }

    let job_id = Uuid::new_v4().to_string();
    let bundle_dir = state.config.output_dir.join("bundles").join(&job_id);
    let mut scene = match extract_and_validate_bundle(
        body,
        bundle_dir.clone(),
        query.composition,
        state.config.limits.clone(),
    )
    .await
    {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let draft = query.draft.unwrap_or(false);
    let final_quality = query.final_quality.unwrap_or(false);
    if draft {
        scene.apply_draft_preview(480, 12);
    }
    let crf = query.crf.unwrap_or(if draft {
        28
    } else if final_quality {
        18
    } else {
        22
    });
    let preset = query.preset.unwrap_or_else(|| {
        if draft {
            "ultrafast"
        } else if final_quality {
            "medium"
        } else {
            "fast"
        }
        .to_string()
    });

    let warnings = collect_lint_warnings(&scene);
    state.jobs.write().await.insert(
        job_id.clone(),
        JobRecord {
            id: job_id.clone(),
            status: JobStatus::Queued,
            created_at: Instant::now(),
            finished_at: None,
            render_secs: None,
            output_path: None,
            error: None,
        },
    );
    if state
        .tx
        .send(QueuedJob {
            id: job_id.clone(),
            scene,
            webhook_url: None,
            bundle_dir: Some(bundle_dir.clone()),
            crf: Some(crf),
            preset: Some(preset),
        })
        .await
        .is_err()
    {
        let _ = tokio::fs::remove_dir_all(&bundle_dir).await;
        return api_error(StatusCode::SERVICE_UNAVAILABLE, "Render queue is closed");
    }
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "job_id": job_id, "status": JobStatus::Queued, "warnings": warnings })),
    )
        .into_response()
}

async fn snapshot_bundle_endpoint(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<BundleSnapshotQuery>,
    body: Bytes,
) -> Response {
    if state.config.api_key.is_none() {
        return api_error(
            StatusCode::FORBIDDEN,
            "Bundle offload endpoints require RUSTREN_API_KEY to be configured on the server",
        );
    }
    if let Err(resp) = auth_and_limit(&state, &headers, addr.ip()).await {
        return resp;
    }

    let times: Vec<f32> = match query.t.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let mut out = Vec::new();
            for part in raw.split(',') {
                match part.trim().parse::<f32>() {
                    Ok(v) if v.is_finite() => out.push(v),
                    _ => {
                        return api_error(
                            StatusCode::BAD_REQUEST,
                            format!("Invalid snapshot timestamp '{part}'"),
                        );
                    }
                }
            }
            if out.is_empty() { vec![0.0] } else { out }
        }
        None => vec![0.0],
    };
    if times.len() > MAX_SNAPSHOT_FRAMES {
        return api_error(
            StatusCode::BAD_REQUEST,
            format!("Too many snapshot timestamps (max {MAX_SNAPSHOT_FRAMES})"),
        );
    }

    let bundle_dir = state
        .config
        .output_dir
        .join("bundles")
        .join(format!("snap_{}", Uuid::new_v4()));
    let mut scene = match extract_and_validate_bundle(
        body,
        bundle_dir.clone(),
        query.composition,
        state.config.limits.clone(),
    )
    .await
    {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    if query.draft.unwrap_or(false) {
        scene.apply_draft_preview(480, 12);
    }

    let sheet = query.sheet.unwrap_or(false);
    let cols = query.cols;
    let Ok(_permit) = state.semaphore.clone().acquire_owned().await else {
        let _ = tokio::fs::remove_dir_all(&bundle_dir).await;
        return api_error(StatusCode::SERVICE_UNAVAILABLE, "Render queue is closed");
    };
    let cache_dir = state.config.cache_dir.clone();
    let res = tokio::task::spawn_blocking(move || -> anyhow::Result<(&'static str, Vec<u8>)> {
        let _guard = TempDirGuard(Some(bundle_dir.clone()));
        let assets = crate::assets::AssetStore::load_for_scene_with_base(
            &scene,
            &cache_dir,
            Some(&bundle_dir),
        )?;
        if sheet || times.len() == 1 {
            let png = crate::render_snapshots_to_png_bytes(&scene, &assets, &times, sheet, cols)?;
            Ok(("image/png", png))
        } else {
            let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let stored = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for &ts in &times {
                let png =
                    crate::render_snapshots_to_png_bytes(&scene, &assets, &[ts], false, None)?;
                writer.start_file(format!("frame_{ts:.2}s.png"), stored)?;
                writer.write_all(&png)?;
            }
            let zip_bytes = writer.finish()?.into_inner();
            Ok(("application/zip", zip_bytes))
        }
    })
    .await;

    match res {
        Ok(Ok((ctype, bytes))) => ok_response(ctype, bytes),
        Ok(Err(e)) => api_error(StatusCode::BAD_REQUEST, format!("Snapshot failed: {e}")),
        Err(e) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Snapshot worker panicked: {e}"),
        ),
    }
}

async fn get_job_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(resp) = check_auth(&headers, &state.config.api_key) {
        return resp;
    }
    let jobs = state.jobs.read().await;
    let Some(job) = jobs.get(&id) else {
        return api_error(StatusCode::NOT_FOUND, "Job not found");
    };
    let video_url =
        matches!(job.status, JobStatus::Completed).then(|| format!("/jobs/{}/video", job.id));
    Json(serde_json::json!({
        "job_id": job.id,
        "status": job.status,
        "render_secs": job.render_secs,
        "video_url": video_url,
        "error": job.error,
    }))
    .into_response()
}

async fn download_job_video(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(resp) = check_auth(&headers, &state.config.api_key) {
        return resp;
    }
    let output_path = {
        let jobs = state.jobs.read().await;
        let Some(job) = jobs.get(&id) else {
            return api_error(StatusCode::NOT_FOUND, "Job not found");
        };
        if !matches!(job.status, JobStatus::Completed) {
            return api_error(StatusCode::CONFLICT, "Video is not ready yet");
        }
        job.output_path.clone()
    };
    let Some(path) = output_path else {
        return api_error(StatusCode::NOT_FOUND, "Output file missing");
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "video/mp4")
            .header(
                header::CONTENT_DISPOSITION,
                format!("inline; filename=\"{id}.mp4\""),
            )
            .body(Body::from(bytes))
            .unwrap_or_else(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Response error")),
        Err(_) => api_error(StatusCode::NOT_FOUND, "Output file expired or deleted"),
    }
}

async fn process_job(state: AppState, job: QueuedJob) {
    let _bundle_guard = TempDirGuard(job.bundle_dir.clone());
    let Ok(permit) = state.semaphore.clone().acquire_owned().await else {
        return;
    };
    if let Some(rec) = state.jobs.write().await.get_mut(&job.id) {
        rec.status = JobStatus::Processing;
    }

    let output_path = state.config.output_dir.join(format!("{}.mp4", job.id));
    let (cache_dir, scene, out_clone, bundle_dir, crf, preset) = (
        state.config.cache_dir.clone(),
        job.scene,
        output_path.clone(),
        job.bundle_dir,
        job.crf,
        job.preset,
    );
    let started = Instant::now();
    let render_res = tokio::task::spawn_blocking(move || {
        if let Some(ref bdir) = bundle_dir {
            render_scene_to_file_with_base(
                &scene,
                &out_clone,
                &cache_dir,
                Some(bdir.as_path()),
                crf.unwrap_or(22),
                preset.as_deref().unwrap_or("fast"),
                false,
            )
        } else {
            render_scene_to_file(&scene, &out_clone, &cache_dir)
        }
    })
    .await;
    drop(permit);
    drop(_bundle_guard);
    let elapsed = started.elapsed().as_secs_f32();

    let (final_status, err_msg) = match render_res {
        Ok(Ok(())) => (JobStatus::Completed, None),
        Ok(Err(e)) => (JobStatus::Failed, Some(e.to_string())),
        Err(e) => (JobStatus::Failed, Some(format!("Worker panicked: {e}"))),
    };

    if let Some(rec) = state.jobs.write().await.get_mut(&job.id) {
        rec.status = final_status.clone();
        rec.finished_at = Some(Instant::now());
        rec.render_secs = Some(elapsed);
        rec.error = err_msg.clone();
        if matches!(final_status, JobStatus::Completed) {
            rec.output_path = Some(output_path);
        }
    }

    if let Some(webhook_url) = job.webhook_url {
        let payload = serde_json::json!({
            "job_id": job.id,
            "status": final_status,
            "render_secs": elapsed,
            "video_url": matches!(final_status, JobStatus::Completed).then(|| format!("/jobs/{}/video", job.id)),
            "error": err_msg,
        });
        let _ = tokio::task::spawn_blocking(move || {
            let agent = build_safe_http_agent(Duration::from_secs(5), Duration::from_secs(10));
            let _ = agent
                .post(&webhook_url)
                .set("Content-Type", "application/json")
                .send_string(&payload.to_string());
        })
        .await;
    }
}

async fn cleanup_loop(state: AppState) {
    let ttl = Duration::from_secs(state.config.ttl_secs);
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    loop {
        interval.tick().await;
        let now = Instant::now();
        let mut to_delete = Vec::new();
        state.jobs.write().await.retain(|_, rec| {
            let expired = matches!(rec.status, JobStatus::Completed | JobStatus::Failed)
                && now.duration_since(rec.finished_at.unwrap_or(rec.created_at)) > ttl;
            if expired {
                if let Some(p) = &rec.output_path {
                    to_delete.push(p.clone());
                }
                false
            } else {
                true
            }
        });
        for path in to_delete {
            let _ = tokio::fs::remove_file(path).await;
        }
        prune_rate_limits(&mut *state.rate_limits.write().await, now);
    }
}

pub async fn run_server(config: ServeConfig) -> anyhow::Result<()> {
    tokio::fs::create_dir_all(&config.output_dir).await?;
    tokio::fs::create_dir_all(&config.cache_dir).await?;

    let (tx, mut rx) = mpsc::channel::<QueuedJob>(128);
    let state = AppState {
        semaphore: Arc::new(Semaphore::new(config.workers.max(1))),
        config: config.clone(),
        jobs: Arc::new(RwLock::new(HashMap::new())),
        rate_limits: Arc::new(RwLock::new(HashMap::new())),
        tx,
    };

    let worker_state = state.clone();
    tokio::spawn(async move {
        while let Some(job) = rx.recv().await {
            tokio::spawn(process_job(worker_state.clone(), job));
        }
    });
    tokio::spawn(cleanup_loop(state.clone()));

    // Pre-probe GPU / video encoder capabilities on a blocking thread so GET /health stays lock-free.
    let (gpu_3d, video_encoder) =
        tokio::task::spawn_blocking(|| cached_worker_capabilities().clone())
            .await
            .unwrap_or_else(|_| ("unknown".to_string(), "libx264".to_string()));

    let dur_label = if config.limits.max_duration_secs <= 0.0 {
        "unlimited".to_string()
    } else {
        format!("{}s", config.limits.max_duration_secs)
    };
    let addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    println!(
        "rustren: listening on http://{addr} (workers={}, ttl={}s, max={}x{}@{}fps/{dur_label}, local_paths={}, gpu_3d={gpu_3d}, encoder={video_encoder})",
        config.workers,
        config.ttl_secs,
        config.limits.max_width,
        config.limits.max_height,
        config.limits.max_fps,
        config.limits.allow_local_paths
    );
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        build_router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

async fn cors_middleware(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let mut resp = if req.method() == Method::OPTIONS {
        Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .unwrap()
    } else {
        next.run(req).await
    };
    let h = resp.headers_mut();
    if let Ok(origin) = std::env::var("RUSTREN_CORS_ORIGIN")
        && let Ok(val) = HeaderValue::from_str(origin.trim())
    {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
    } else if state.config.api_key.is_none() {
        h.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
    }
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type"),
    );
    resp
}

async fn llm_proxy_endpoint(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<LlmProxyRequest>,
) -> impl IntoResponse {
    if state.config.api_key.is_none() {
        return proxy_error(
            StatusCode::FORBIDDEN,
            "LLM proxy is disabled unless RUSTREN_API_KEY is configured on the server",
        );
    }
    if let Err(resp) = auth_and_limit(&state, &headers, addr.ip()).await {
        return resp;
    }
    let url = req.target_url.trim().to_string();
    if !url.starts_with("https://") || url.contains('\\') {
        return proxy_error(
            StatusCode::BAD_REQUEST,
            "Proxy only allows clean https:// endpoints",
        );
    }
    let path_only = url.split(['?', '#']).next().unwrap_or("");
    if !(path_only.ends_with("/chat/completions") || path_only.ends_with("/models")) {
        return proxy_error(
            StatusCode::BAD_REQUEST,
            "Proxy only allows OpenAI-compatible /chat/completions or /models endpoints",
        );
    }
    if let Err(e) = validate_remote_url(&url) {
        return proxy_error(StatusCode::FORBIDDEN, format!("Blocked target URL: {e}"));
    }

    let (api_key, body_str) = (req.api_key, req.body.to_string());
    let result = tokio::task::spawn_blocking(move || {
        let agent = build_safe_http_agent(Duration::from_secs(10), Duration::from_secs(90));
        let mut r = agent.post(&url).set("Content-Type", "application/json");
        if !api_key.trim().is_empty() {
            r = r.set("Authorization", &format!("Bearer {}", api_key.trim()));
        }
        let read_capped = |resp: ureq::Response| -> String {
            let mut buf = Vec::new();
            let _ = resp
                .into_reader()
                .take(4 * 1024 * 1024)
                .read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        };
        match r.send_string(&body_str) {
            Ok(resp) => Ok((resp.status(), read_capped(resp))),
            Err(ureq::Error::Status(code, resp)) => Ok((code, read_capped(resp))),
            Err(e) => Err(e.to_string()),
        }
    })
    .await;

    match result {
        Ok(Ok((status, text))) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            [(header::CONTENT_TYPE, "application/json")],
            text,
        )
            .into_response(),
        Ok(Err(e)) => proxy_error(StatusCode::BAD_GATEWAY, format!("Upstream error: {e}")),
        Err(e) => proxy_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Proxy task error: {e}"),
        ),
    }
}

fn build_router(state: AppState) -> Router {
    crate::renderer::set_allow_lottie_fs_reads(state.config.limits.allow_local_paths);
    let json_routes = Router::new()
        .route("/", get(get_index))
        .route("/llms.txt", get(get_index))
        .route("/health", get(health))
        .route(
            "/schema",
            get(|| async { ok_response("application/json; charset=utf-8", EMBEDDED_SCHEMA_JSON) }),
        )
        .route(
            "/guide",
            get(|| async { ok_response("text/markdown; charset=utf-8", EMBEDDED_GUIDE_MD) }),
        )
        .route(
            "/capabilities",
            get(|| async { Json(crate::capabilities::CapabilityRegistry::current()) }),
        )
        .route("/validate", post(validate_endpoint))
        .route("/snapshot", post(snapshot_endpoint))
        .route("/layout", post(layout_endpoint))
        .route("/llm-proxy", post(llm_proxy_endpoint))
        .route("/jobs", post(submit_job))
        .route("/jobs/:id", get(get_job_status))
        .route("/jobs/:id/video", get(download_job_video))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024));

    let bundle_routes = Router::new()
        .route("/jobs/bundle", post(submit_job_bundle))
        .route("/snapshot/bundle", post(snapshot_bundle_endpoint))
        .layer(DefaultBodyLimit::max(MAX_BUNDLE_ZIP_BYTES));

    json_routes
        .merge(bundle_routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            cors_middleware,
        ))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_clean_json_strips_chatbot_wrapper() {
        let noisy = "\u{FEFF}Berikut JSON-nya bro:\n```json\n{\"a\": 1}\n```\nSemoga membantu!";
        assert_eq!(extract_clean_json(noisy), "{\"a\": 1}");
    }

    #[tokio::test]
    async fn test_http_server_endpoints_and_auth() {
        let tmp = std::env::temp_dir().join(format!("rustren_srv_test_{}", Uuid::new_v4()));
        let (out_dir, cache_dir) = (tmp.join("jobs"), tmp.join("cache"));
        tokio::fs::create_dir_all(&out_dir).await.unwrap();
        tokio::fs::create_dir_all(&cache_dir).await.unwrap();

        let (tx, _rx) = mpsc::channel::<QueuedJob>(8);
        let state = AppState {
            config: ServeConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                output_dir: out_dir,
                cache_dir,
                ttl_secs: 60,
                rate_limit_per_min: 60,
                api_key: Some("test-secret".to_string()),
                limits: ServiceLimits::default(),
            },
            jobs: Arc::new(RwLock::new(HashMap::new())),
            rate_limits: Arc::new(RwLock::new(HashMap::new())),
            tx,
            semaphore: Arc::new(Semaphore::new(1)),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_router(state);
        let handle = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let base = format!("http://{addr}");
        let res = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let idx = ureq::get(&format!("{base}/")).call()?;
            assert_eq!(idx.status(), 200);
            assert!(idx.into_string()?.contains("Rustren Video Rendering API"));
            assert_eq!(ureq::get(&format!("{base}/health")).call()?.status(), 200);

            let unauth = ureq::post(&format!("{base}/validate"))
                .set("Content-Type", "application/json")
                .send_string("{}");
            assert!(matches!(unauth, Err(ureq::Error::Status(401, _))));

            let scene_json = r##"{"schema_version":"1.1","canvas":{"width":160,"height":90,"fps":30,"duration_secs":1.0,"background":"#0F172A"},"layers":[{"type":"rect","x":10,"y":10,"width":40,"height":40,"color":"#38BDF8"}]}"##;
            let val = ureq::post(&format!("{base}/validate"))
                .set("Authorization", "Bearer test-secret")
                .set("Content-Type", "application/json")
                .send_string(scene_json)?;
            assert_eq!(val.status(), 200);

            let lay = ureq::post(&format!("{base}/layout"))
                .set("Authorization", "Bearer test-secret")
                .set("Content-Type", "application/json")
                .send_string(&format!(r#"{{"scene":{scene_json},"time":0.0}}"#))?;
            assert_eq!(lay.status(), 200);
            assert!(lay.into_string()?.contains("\"layers\""));

            let snap = ureq::post(&format!("{base}/snapshot"))
                .set("Authorization", "Bearer test-secret")
                .set("Content-Type", "application/json")
                .send_string(&format!(r#"{{"scene":{scene_json},"time":0.0}}"#))?;
            assert_eq!(snap.status(), 200);
            let mut png = Vec::new();
            snap.into_reader().read_to_end(&mut png)?;
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            Ok(())
        })
        .await
        .unwrap();

        handle.abort();
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        res.unwrap();
    }

    #[tokio::test]
    async fn test_llm_proxy_requires_configured_api_key() {
        let tmp = std::env::temp_dir().join(format!("rustren_proxy_test_{}", Uuid::new_v4()));
        let (out_dir, cache_dir) = (tmp.join("jobs"), tmp.join("cache"));
        tokio::fs::create_dir_all(&out_dir).await.unwrap();
        tokio::fs::create_dir_all(&cache_dir).await.unwrap();

        let payload = r#"{"target_url":"https://api.openai.com/v1/models","api_key":"","body":{}}"#;

        // 1. Without RUSTREN_API_KEY configured, /llm-proxy must refuse with 403 (never open relay).
        let (tx1, _rx1) = mpsc::channel::<QueuedJob>(4);
        let state_no_key = AppState {
            config: ServeConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                output_dir: out_dir.clone(),
                cache_dir: cache_dir.clone(),
                ttl_secs: 60,
                rate_limit_per_min: 60,
                api_key: None,
                limits: ServiceLimits::default(),
            },
            jobs: Arc::new(RwLock::new(HashMap::new())),
            rate_limits: Arc::new(RwLock::new(HashMap::new())),
            tx: tx1,
            semaphore: Arc::new(Semaphore::new(1)),
        };
        let listener1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr1 = listener1.local_addr().unwrap();
        let handle1 = tokio::spawn(async move {
            let _ = axum::serve(
                listener1,
                build_router(state_no_key).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        // 2. With RUSTREN_API_KEY configured, unauthenticated calls get 401 and bad URLs get 400.
        let (tx2, _rx2) = mpsc::channel::<QueuedJob>(4);
        let state_with_key = AppState {
            config: ServeConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                output_dir: out_dir,
                cache_dir,
                ttl_secs: 60,
                rate_limit_per_min: 60,
                api_key: Some("proxy-secret".to_string()),
                limits: ServiceLimits::default(),
            },
            jobs: Arc::new(RwLock::new(HashMap::new())),
            rate_limits: Arc::new(RwLock::new(HashMap::new())),
            tx: tx2,
            semaphore: Arc::new(Semaphore::new(1)),
        };
        let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let handle2 = tokio::spawn(async move {
            let _ = axum::serve(
                listener2,
                build_router(state_with_key).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let res = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let disabled = ureq::post(&format!("http://{addr1}/llm-proxy"))
                .set("Content-Type", "application/json")
                .send_string(payload);
            assert!(
                matches!(disabled, Err(ureq::Error::Status(403, _))),
                "expected 403 when RUSTREN_API_KEY is unset, got {disabled:?}"
            );

            let unauth = ureq::post(&format!("http://{addr2}/llm-proxy"))
                .set("Content-Type", "application/json")
                .send_string(payload);
            assert!(
                matches!(unauth, Err(ureq::Error::Status(401, _))),
                "expected 401 without Bearer token, got {unauth:?}"
            );

            let bad_scheme = ureq::post(&format!("http://{addr2}/llm-proxy"))
                .set("Authorization", "Bearer proxy-secret")
                .set("Content-Type", "application/json")
                .send_string(
                    r#"{"target_url":"http://127.0.0.1/v1/models","api_key":"","body":{}}"#,
                );
            assert!(
                matches!(bad_scheme, Err(ureq::Error::Status(400, _))),
                "expected 400 for non-https URL, got {bad_scheme:?}"
            );
            Ok(())
        })
        .await
        .unwrap();

        handle1.abort();
        handle2.abort();
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        res.unwrap();
    }

    #[tokio::test]
    async fn test_bundle_endpoints_e2e_and_security() {
        let tmp = std::env::temp_dir().join(format!("rustren_bundle_srv_{}", Uuid::new_v4()));
        let (out_dir, cache_dir, proj_dir) =
            (tmp.join("jobs"), tmp.join("cache"), tmp.join("project"));
        tokio::fs::create_dir_all(&out_dir).await.unwrap();
        tokio::fs::create_dir_all(&cache_dir).await.unwrap();
        tokio::fs::create_dir_all(proj_dir.join("assets"))
            .await
            .unwrap();

        // Create a tiny local PNG asset referenced by the scene to verify bundling + sandboxed extraction
        let png_path = proj_dir.join("assets/swatch.png");
        image::RgbaImage::from_pixel(16, 16, image::Rgba([56, 189, 248, 255]))
            .save(&png_path)
            .unwrap();
        let scene_path = proj_dir.join("scene.json");
        let scene_json = serde_json::json!({
            "schema_version": "1.2",
            "canvas": { "width": 160, "height": 90, "fps": 12, "duration_secs": 0.5, "background": "#0F172A" },
            "layers": [
                { "type": "image", "src": "assets/swatch.png", "x": 16, "y": 16, "width": 48, "height": 48 },
                { "type": "rect", "x": 80, "y": 20, "width": 50, "height": 50, "color": "#F97316" }
            ]
        });
        std::fs::write(&scene_path, serde_json::to_string(&scene_json).unwrap()).unwrap();
        let packed = crate::remote::pack_scene_bundle(&scene_path).unwrap();
        assert_eq!(packed.asset_count, 1);

        // 1. Server WITHOUT api_key must refuse /jobs/bundle and /snapshot/bundle with 403
        let (tx_nokey, _rx_nokey) = mpsc::channel::<QueuedJob>(4);
        let state_nokey = AppState {
            config: ServeConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                output_dir: out_dir.clone(),
                cache_dir: cache_dir.clone(),
                ttl_secs: 60,
                rate_limit_per_min: 60,
                api_key: None,
                limits: ServiceLimits::default(),
            },
            jobs: Arc::new(RwLock::new(HashMap::new())),
            rate_limits: Arc::new(RwLock::new(HashMap::new())),
            tx: tx_nokey,
            semaphore: Arc::new(Semaphore::new(1)),
        };
        let l1 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_nokey = l1.local_addr().unwrap();
        let h1 = tokio::spawn(async move {
            let _ = axum::serve(
                l1,
                build_router(state_nokey).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        // 2. Server WITH api_key + live worker loop
        let (tx, mut rx) = mpsc::channel::<QueuedJob>(8);
        let state = AppState {
            config: ServeConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                output_dir: out_dir.clone(),
                cache_dir: cache_dir.clone(),
                ttl_secs: 60,
                rate_limit_per_min: 60,
                api_key: Some("bundle-secret".to_string()),
                limits: ServiceLimits::default(),
            },
            jobs: Arc::new(RwLock::new(HashMap::new())),
            rate_limits: Arc::new(RwLock::new(HashMap::new())),
            tx,
            semaphore: Arc::new(Semaphore::new(1)),
        };
        let worker_state = state.clone();
        let worker_handle = tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                tokio::spawn(process_job(worker_state.clone(), job));
            }
        });
        let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_ok = l2.local_addr().unwrap();
        let h2 = tokio::spawn(async move {
            let _ = axum::serve(
                l2,
                build_router(state).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });

        let zip_bytes = packed.zip_bytes;
        let out_snap_single = tmp.join("out_single.png");
        let out_snap_dir = tmp.join("out_multi");
        let out_mp4 = tmp.join("out_remote.mp4");
        let out_snap_single_c = out_snap_single.clone();
        let out_snap_dir_c = out_snap_dir.clone();
        let out_mp4_c = out_mp4.clone();

        let res = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            // Check 403 when server has no api_key
            let disabled = ureq::post(&format!("http://{addr_nokey}/jobs/bundle"))
                .set("Content-Type", "application/zip")
                .send_bytes(&zip_bytes);
            assert!(matches!(disabled, Err(ureq::Error::Status(403, _))));

            // Check 401 when client omits key
            let unauth = ureq::post(&format!("http://{addr_ok}/snapshot/bundle"))
                .set("Content-Type", "application/zip")
                .send_bytes(&zip_bytes);
            assert!(matches!(unauth, Err(ureq::Error::Status(401, _))));

            let target = crate::remote::RemoteTarget {
                base_url: format!("http://{addr_ok}"),
                api_key: Some("bundle-secret".to_string()),
            };

            // Health exposes gpu_3d and video_encoder
            let health = crate::remote::remote_health(&target)?;
            assert_eq!(health.status, "ok");
            assert!(health.gpu_3d.is_some());
            assert!(health.video_encoder.is_some());

            // Single snapshot via /snapshot/bundle
            let s1 = crate::remote::remote_snapshot(
                &target,
                &zip_bytes,
                &[0.0],
                false,
                None,
                false,
                None,
                &out_snap_single_c,
            )?;
            assert_eq!(s1.output_paths.len(), 1);
            assert!(std::fs::read(&out_snap_single_c)?.starts_with(b"\x89PNG\r\n\x1a\n"));

            // Multi-frame non-sheet snapshot (ZIP response) via /snapshot/bundle
            let s2 = crate::remote::remote_snapshot(
                &target,
                &zip_bytes,
                &[0.0, 0.25],
                false,
                None,
                false,
                None,
                &out_snap_dir_c,
            )?;
            assert_eq!(s2.output_paths.len(), 2);
            for p in &s2.output_paths {
                assert!(std::fs::read(p)?.starts_with(b"\x89PNG\r\n\x1a\n"));
            }

            // Full MP4 render via /jobs/bundle (if ffmpeg exists on host)
            if std::process::Command::new("ffmpeg")
                .arg("-version")
                .output()
                .is_ok_and(|o| o.status.success())
            {
                let r = crate::remote::remote_render(
                    &target,
                    &zip_bytes,
                    &crate::remote::RemoteRenderOptions {
                        draft: true,
                        ..Default::default()
                    },
                    &out_mp4_c,
                    true,
                )?;
                assert!(r.bytes_written > 1000);
                assert!(out_mp4_c.is_file());
            }

            Ok(())
        })
        .await
        .unwrap();

        h1.abort();
        h2.abort();
        worker_handle.abort();
        let _ = tokio::fs::remove_dir_all(&tmp).await;
        res.unwrap();
    }

    #[test]
    fn test_check_auth_bearer_x_api_key_and_rejections() {
        let empty = HeaderMap::new();
        assert!(check_auth(&empty, &None).is_ok());

        let secret = Some("top-secret".to_string());
        let err = check_auth(&empty, &secret).unwrap_err();
        assert_eq!(err.status(), StatusCode::UNAUTHORIZED);

        let mut bearer = HeaderMap::new();
        bearer.insert(header::AUTHORIZATION, "Bearer top-secret".parse().unwrap());
        assert!(check_auth(&bearer, &secret).is_ok());

        let mut xkey = HeaderMap::new();
        xkey.insert("x-api-key", "top-secret".parse().unwrap());
        assert!(check_auth(&xkey, &secret).is_ok());

        let mut wrong = HeaderMap::new();
        wrong.insert(header::AUTHORIZATION, "Bearer nope".parse().unwrap());
        assert_eq!(
            check_auth(&wrong, &secret).unwrap_err().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn test_validate_bundle_preset_and_parse_json_body() {
        assert!(validate_bundle_preset("ultrafast").is_ok());
        assert!(validate_bundle_preset("fast").is_ok());
        assert_eq!(
            validate_bundle_preset("-c:v copy").unwrap_err().status(),
            StatusCode::BAD_REQUEST
        );

        let bad_utf8 = Bytes::from_static(&[0xff, 0xfe]);
        assert_eq!(
            parse_json_body::<serde_json::Value>(&bad_utf8, "scene")
                .unwrap_err()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let bad_json = Bytes::from_static(b"{not valid json");
        assert_eq!(
            parse_json_body::<serde_json::Value>(&bad_json, "scene")
                .unwrap_err()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn test_prepare_scene_enforces_limits_and_unlimited_duration() {
        let long_scene: Scene = serde_json::from_str(
            r#"{"schema_version":"1.2","canvas":{"width":320,"height":180,"fps":24,"duration_secs":120.0},"layers":[]}"#,
        )
        .unwrap();

        let bounded = ServiceLimits {
            max_duration_secs: 60.0,
            ..ServiceLimits::default()
        };
        assert_eq!(
            prepare_scene(long_scene.clone(), None, &bounded)
                .unwrap_err()
                .status(),
            StatusCode::BAD_REQUEST
        );

        let unlimited = ServiceLimits {
            max_duration_secs: 0.0,
            ..ServiceLimits::default()
        };
        assert!(prepare_scene(long_scene, None, &unlimited).is_ok());

        let too_wide: Scene = serde_json::from_str(
            r#"{"schema_version":"1.2","canvas":{"width":4096,"height":180,"fps":24,"duration_secs":1.0},"layers":[]}"#,
        )
        .unwrap();
        assert_eq!(
            prepare_scene(too_wide, None, &bounded)
                .unwrap_err()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn test_check_rate_limit_enforces_per_minute_cap() {
        let (tx, _rx) = mpsc::channel::<QueuedJob>(1);
        let state = AppState {
            config: ServeConfig {
                host: "127.0.0.1".to_string(),
                port: 0,
                workers: 1,
                output_dir: std::env::temp_dir(),
                cache_dir: std::env::temp_dir(),
                ttl_secs: 60,
                rate_limit_per_min: 2,
                api_key: None,
                limits: ServiceLimits::default(),
            },
            jobs: Arc::new(RwLock::new(HashMap::new())),
            rate_limits: Arc::new(RwLock::new(HashMap::new())),
            tx,
            semaphore: Arc::new(Semaphore::new(1)),
        };
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        assert!(check_rate_limit(&state, ip).await.is_ok());
        assert!(check_rate_limit(&state, ip).await.is_ok());
        assert_eq!(
            check_rate_limit(&state, ip).await.unwrap_err().status(),
            StatusCode::TOO_MANY_REQUESTS
        );
    }
}
