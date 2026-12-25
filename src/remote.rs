//! Remote GPU worker offload client and self-contained scene bundle pack/unpack.
//!
//! Compiles on all targets (including `--no-default-features` Android/Termux slim
//! builds) using the existing `zip` and `ureq` crates with zero extra dependencies.

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use crate::schema::{Layer, LayerKind, Scene};

/// Maximum compressed ZIP bundle size accepted for upload / server ingestion (100 MiB).
pub const MAX_BUNDLE_ZIP_BYTES: usize = 100 * 1024 * 1024;
/// Maximum total uncompressed size when extracting a bundle (256 MiB zip-bomb guard).
#[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
pub const MAX_BUNDLE_UNCOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum number of ZIP entries allowed inside a single scene bundle.
#[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
pub const MAX_BUNDLE_ENTRIES: usize = 512;

/// Connection details for a remote `rustren serve` worker (e.g. Google Colab T4/L4).
#[derive(Debug, Clone)]
pub struct RemoteTarget {
    pub base_url: String,
    pub api_key: Option<String>,
}

/// Output of packing a scene JSON and all its local assets into a self-contained ZIP.
#[derive(Debug)]
pub struct BundlePackResult {
    pub zip_bytes: Vec<u8>,
    pub asset_count: usize,
}

/// Summary returned by a remote worker's `GET /health` endpoint.
#[derive(Debug, Clone, Deserialize)]
pub struct RemoteHealth {
    pub status: String,
    #[serde(default)]
    pub workers: Option<u64>,
    #[serde(default)]
    pub active_jobs: Option<u64>,
    #[serde(default)]
    pub gpu_3d: Option<String>,
    #[serde(default)]
    pub video_encoder: Option<String>,
}

/// Render options forwarded as query parameters to `POST /jobs/bundle`.
#[derive(Debug, Clone, Default)]
pub struct RemoteRenderOptions {
    pub crf: Option<u8>,
    pub preset: Option<String>,
    pub draft: bool,
    pub final_quality: bool,
    pub composition: Option<String>,
}

/// Metadata returned when a remote render finishes and the MP4 is saved locally.
#[derive(Debug, Clone)]
pub struct RemoteRenderResult {
    pub job_id: String,
    pub render_secs: Option<f32>,
    pub bytes_written: u64,
    pub warnings: Vec<String>,
}

/// Metadata returned when a remote snapshot finishes.
#[derive(Debug, Clone)]
pub struct RemoteSnapshotResult {
    pub output_paths: Vec<PathBuf>,
    pub bytes_received: usize,
}

/// Resolve remote worker URL + optional API key from CLI flags or environment variables
/// (`RUSTREN_REMOTE` and `RUSTREN_API_KEY`).
pub fn resolve_remote_target(
    remote_flag: Option<&str>,
    key_flag: Option<&str>,
) -> Result<RemoteTarget> {
    let raw_url = remote_flag
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            std::env::var("RUSTREN_REMOTE")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .ok_or_else(|| {
            anyhow!("Remote worker URL missing: pass `--remote https://...` or set RUSTREN_REMOTE")
        })?;

    let trimmed = raw_url.trim_end_matches('/').to_string();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        bail!("Invalid remote URL '{trimmed}': must start with http:// or https://");
    }

    let api_key = key_flag
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            std::env::var("RUSTREN_API_KEY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    Ok(RemoteTarget {
        base_url: trimmed,
        api_key,
    })
}

fn is_remote_or_data_uri(s: &str) -> bool {
    let trimmed = s.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:")
}

fn sanitize_asset_filename(path: &Path, idx: usize) -> String {
    let raw = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("asset.bin");
    let mut clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    clean = clean.trim_matches('.').to_string();
    if clean.is_empty() {
        clean = "asset.bin".to_string();
    }
    if clean.len() > 80 {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()));
        clean.truncate(64);
        if let Some(ext) = ext {
            clean.push('.');
            clean.push_str(ext);
        }
    }
    format!("assets/{idx:03}_{clean}")
}

fn is_precompressed_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "glb"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "mp4"
            | "mov"
            | "webm"
            | "mkv"
            | "mp3"
            | "aac"
            | "m4a"
            | "ogg"
            | "opus"
            | "woff2"
            | "otf"
            | "ttf"
            | "zip"
    )
}

struct BundleCollector<'a> {
    scene_dir: Option<&'a Path>,
    canonical_to_zip: HashMap<PathBuf, String>,
    files: Vec<(String, PathBuf)>,
}

impl<'a> BundleCollector<'a> {
    fn new(scene_dir: Option<&'a Path>) -> Self {
        Self {
            scene_dir,
            canonical_to_zip: HashMap::new(),
            files: Vec::new(),
        }
    }

    fn rewrite_ref(
        &mut self,
        val: &mut Value,
        allow_inline_svg: bool,
        allow_inline_json: bool,
    ) -> Result<()> {
        let Some(raw) = val.as_str() else {
            return Ok(());
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() || is_remote_or_data_uri(trimmed) {
            return Ok(());
        }
        if allow_inline_svg && trimmed.starts_with('<') {
            return Ok(());
        }
        if allow_inline_json && trimmed.starts_with('{') {
            return Ok(());
        }

        let resolved = crate::assets::resolve_local_asset(trimmed, self.scene_dir);
        if !resolved.is_file() {
            bail!(
                "Cannot pack local asset '{trimmed}': file not found at {}",
                resolved.display()
            );
        }
        let canonical = fs::canonicalize(&resolved).with_context(|| {
            format!(
                "Failed to resolve canonical path for {}",
                resolved.display()
            )
        })?;
        let zip_rel = if let Some(existing) = self.canonical_to_zip.get(&canonical) {
            existing.clone()
        } else {
            let idx = self.files.len();
            let rel = sanitize_asset_filename(&canonical, idx);
            self.canonical_to_zip.insert(canonical.clone(), rel.clone());
            self.files.push((rel.clone(), canonical));
            rel
        };
        *val = Value::String(zip_rel);
        Ok(())
    }

    fn walk_layer(&mut self, layer: &mut Value) -> Result<()> {
        let Some(obj) = layer.as_object_mut() else {
            return Ok(());
        };

        if let Some(matte) = obj.get_mut("matte_layer") {
            self.walk_layer(matte)?;
        }
        if let Some(uv_warp) = obj.get_mut("uv_warp").and_then(Value::as_object_mut)
            && let Some(mask) = uv_warp.get_mut("mask_src")
        {
            self.rewrite_ref(mask, false, false)?;
        }
        if let Some(relight) = obj.get_mut("relight").and_then(Value::as_object_mut) {
            if let Some(normal) = relight.get_mut("normal_src") {
                self.rewrite_ref(normal, false, false)?;
            }
            if let Some(emission) = relight.get_mut("emission_src") {
                self.rewrite_ref(emission, false, false)?;
            }
        }

        let layer_type = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        match layer_type.as_str() {
            "image" | "video" | "scene3d" | "caption" | "vector2d" | "web" => {
                if let Some(src) = obj.get_mut("src") {
                    self.rewrite_ref(src, false, false)?;
                }
            }
            "svg" => {
                if let Some(src) = obj.get_mut("src") {
                    self.rewrite_ref(src, true, false)?;
                }
            }
            "lottie" => {
                if let Some(src) = obj.get_mut("src") {
                    self.rewrite_ref(src, false, true)?;
                }
            }
            "container" => {
                if let Some(children) = obj.get_mut("children").and_then(Value::as_array_mut) {
                    for child in children {
                        self.walk_layer(child)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Pack a `.json` scene (expanding any `include` blocks) and all referenced local
/// assets into a self-contained ZIP bundle (`scene.json` + `assets/...`).
pub fn pack_scene_bundle(scene_path: &Path) -> Result<BundlePackResult> {
    let content = fs::read_to_string(scene_path)
        .with_context(|| format!("Failed to read scene file {}", scene_path.display()))?;
    let mut root =
        crate::compilers::json::expand_scene_json(&content, scene_path.parent(), scene_path)?;

    let mut collector = BundleCollector::new(scene_path.parent());
    if let Some(fonts) = root.get_mut("fonts").and_then(Value::as_array_mut) {
        for font in fonts {
            collector.rewrite_ref(font, false, false)?;
        }
    }
    if let Some(audio) = root.get_mut("audio").and_then(Value::as_array_mut) {
        for track in audio {
            if let Some(src) = track.as_object_mut().and_then(|m| m.get_mut("src")) {
                collector.rewrite_ref(src, false, false)?;
            }
        }
    }
    if let Some(layers) = root.get_mut("layers").and_then(Value::as_array_mut) {
        for layer in layers {
            collector.walk_layer(layer)?;
        }
    }

    let scene_bytes =
        serde_json::to_vec(&root).context("Failed to serialize bundled scene JSON")?;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let deflated =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);

    writer
        .start_file("scene.json", deflated)
        .context("Failed to add scene.json to bundle")?;
    writer.write_all(&scene_bytes)?;

    for (zip_rel, disk_path) in &collector.files {
        let opts = if is_precompressed_extension(disk_path) {
            stored
        } else {
            deflated
        };
        writer
            .start_file(zip_rel, opts)
            .with_context(|| format!("Failed to add {zip_rel} to bundle"))?;
        let mut f = fs::File::open(disk_path)
            .with_context(|| format!("Failed to open asset {}", disk_path.display()))?;
        std::io::copy(&mut f, &mut writer)
            .with_context(|| format!("Failed to pack asset {}", disk_path.display()))?;
    }

    let cursor = writer.finish().context("Failed to finalize bundle ZIP")?;
    let zip_bytes = cursor.into_inner();
    if zip_bytes.len() > MAX_BUNDLE_ZIP_BYTES {
        bail!(
            "Scene bundle is {:.1} MiB, exceeding the {} MiB remote upload limit",
            zip_bytes.len() as f64 / (1024.0 * 1024.0),
            MAX_BUNDLE_ZIP_BYTES / (1024 * 1024)
        );
    }

    Ok(BundlePackResult {
        zip_bytes,
        asset_count: collector.files.len(),
    })
}

/// Extract a scene bundle ZIP into `dest_dir` with strict traversal, symlink,
/// whitelist (`scene.json` and `assets/...`), and zip-bomb checks.
#[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
pub fn extract_scene_bundle(zip_bytes: &[u8], dest_dir: &Path) -> Result<PathBuf> {
    if zip_bytes.len() > MAX_BUNDLE_ZIP_BYTES {
        bail!(
            "Bundle ZIP size ({} bytes) exceeds maximum ({MAX_BUNDLE_ZIP_BYTES} bytes)",
            zip_bytes.len()
        );
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .context("Request body is not a valid ZIP archive")?;
    if archive.len() > MAX_BUNDLE_ENTRIES {
        bail!(
            "Bundle contains {} entries, exceeding maximum ({MAX_BUNDLE_ENTRIES})",
            archive.len()
        );
    }

    fs::create_dir_all(dest_dir)
        .with_context(|| format!("Failed to create bundle dir {}", dest_dir.display()))?;

    let mut total_written: u64 = 0;
    let mut found_scene = false;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .with_context(|| format!("Failed to read ZIP entry #{i}"))?;
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            bail!("Symlinks are forbidden inside scene bundles");
        }
        let Some(rel_path) = entry.enclosed_name().map(Path::to_path_buf) else {
            bail!("Unsafe path inside scene bundle: '{}'", entry.name());
        };
        if entry.is_dir() {
            continue;
        }
        let allowed = rel_path == Path::new("scene.json")
            || rel_path
                .components()
                .next()
                .is_some_and(|c| matches!(c, Component::Normal(s) if s == "assets"));
        if !allowed {
            bail!(
                "Unexpected file '{}' in scene bundle (only scene.json and assets/* are allowed)",
                rel_path.display()
            );
        }
        if rel_path == Path::new("scene.json") {
            found_scene = true;
        }

        let out_path = dest_dir.join(&rel_path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = fs::File::create(&out_path)
            .with_context(|| format!("Failed to create {}", out_path.display()))?;

        let remaining = MAX_BUNDLE_UNCOMPRESSED_BYTES.saturating_sub(total_written);
        let mut limited = entry.take(remaining.saturating_add(1));
        let written = std::io::copy(&mut limited, &mut out_file)?;
        total_written = total_written.saturating_add(written);
        if total_written > MAX_BUNDLE_UNCOMPRESSED_BYTES {
            bail!(
                "Extracted bundle exceeds {} MiB uncompressed limit",
                MAX_BUNDLE_UNCOMPRESSED_BYTES / (1024 * 1024)
            );
        }
    }

    if !found_scene {
        bail!("Scene bundle is missing root 'scene.json'");
    }
    Ok(dest_dir.join("scene.json"))
}

/// Ensure every local asset path referenced by `scene` stays strictly inside
/// `bundle_dir/assets/` and exists on disk (preventing CWD fallback reads on the server).
#[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
pub fn validate_bundle_scene_paths(scene: &Scene, bundle_dir: &Path) -> Result<()> {
    let canonical_root = fs::canonicalize(bundle_dir).with_context(|| {
        format!(
            "Failed to canonicalize bundle root {}",
            bundle_dir.display()
        )
    })?;

    for font in &scene.fonts {
        validate_single_bundle_ref(font, &canonical_root, false, false)?;
    }
    for audio in &scene.audio {
        validate_single_bundle_ref(&audio.src, &canonical_root, false, false)?;
    }
    validate_bundle_layers(&scene.layers, &canonical_root)
}

#[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
fn validate_bundle_layers(layers: &[Layer], canonical_root: &Path) -> Result<()> {
    for layer in layers {
        if let Some(ref matte) = layer.matte_layer {
            validate_bundle_layers(std::slice::from_ref(matte.as_ref()), canonical_root)?;
        }
        for extra in [
            layer.uv_warp.as_ref().and_then(|u| u.mask_src.as_deref()),
            layer.relight.as_ref().and_then(|r| r.normal_src.as_deref()),
            layer
                .relight
                .as_ref()
                .and_then(|r| r.emission_src.as_deref()),
        ]
        .into_iter()
        .flatten()
        {
            validate_single_bundle_ref(extra, canonical_root, false, false)?;
        }
        match &layer.kind {
            LayerKind::Image { src, .. }
            | LayerKind::Video { src, .. }
            | LayerKind::Scene3d { src, .. } => {
                if !src.trim().is_empty() {
                    validate_single_bundle_ref(src, canonical_root, false, false)?;
                }
            }
            LayerKind::Caption { src: Some(src), .. } => {
                if !src.trim().is_empty() {
                    validate_single_bundle_ref(src, canonical_root, false, false)?;
                }
            }
            LayerKind::Svg { src, .. } => {
                validate_single_bundle_ref(src, canonical_root, true, false)?;
            }
            LayerKind::Lottie { src, .. } => {
                validate_single_bundle_ref(src, canonical_root, false, true)?;
            }
            LayerKind::Vector2d { src, .. } | LayerKind::Web { src, .. } => {
                if !src.trim().is_empty() {
                    validate_single_bundle_ref(src, canonical_root, false, false)?;
                }
            }
            LayerKind::Container { children, .. } => {
                validate_bundle_layers(children, canonical_root)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
fn validate_single_bundle_ref(
    raw: &str,
    canonical_root: &Path,
    allow_inline_svg: bool,
    allow_inline_json: bool,
) -> Result<()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_remote_or_data_uri(trimmed) {
        return Ok(());
    }
    if allow_inline_svg && trimmed.starts_with('<') {
        return Ok(());
    }
    if allow_inline_json && trimmed.starts_with('{') {
        return Ok(());
    }

    let p = Path::new(trimmed);
    if p.is_absolute() {
        bail!("Bundle scene must not use absolute local path: '{trimmed}'");
    }
    let mut comps = p.components();
    let Some(first) = comps.next() else {
        bail!("Empty local asset path in bundle scene");
    };
    if !matches!(first, Component::Normal(s) if s == "assets") {
        bail!("Bundle local asset path must stay inside assets/: '{trimmed}'");
    }
    for comp in comps {
        if !matches!(comp, Component::Normal(_)) {
            bail!("Unsafe path component in bundle asset reference: '{trimmed}'");
        }
    }

    let candidate = canonical_root.join(p);
    if !candidate.is_file() {
        bail!("Bundled asset missing from archive: '{trimmed}'");
    }
    let canonical = fs::canonicalize(&candidate)
        .with_context(|| format!("Failed to resolve bundled asset '{trimmed}'"))?;
    if !canonical.starts_with(canonical_root) {
        bail!("Bundled asset escapes sandbox directory: '{trimmed}'");
    }
    Ok(())
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b',') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn attach_auth(req: ureq::Request, target: &RemoteTarget) -> ureq::Request {
    if let Some(ref key) = target.api_key {
        req.set("Authorization", &format!("Bearer {key}"))
    } else {
        req
    }
}

fn format_ureq_error(err: ureq::Error, action: &str) -> anyhow::Error {
    match err {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v.get("error")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_else(|| body.trim().chars().take(300).collect());
            if detail.is_empty() {
                anyhow!("{action} failed with HTTP {code}")
            } else {
                anyhow!("{action} failed (HTTP {code}): {detail}")
            }
        }
        ureq::Error::Transport(t) => anyhow!("{action} network error: {t}"),
    }
}

fn is_transient_ureq_error(err: &ureq::Error) -> bool {
    match err {
        ureq::Error::Transport(_) => true,
        ureq::Error::Status(code, _) => matches!(code, 502..=504),
    }
}

/// Probe `GET /health` on a remote `rustren serve` worker.
pub fn remote_health(target: &RemoteTarget) -> Result<RemoteHealth> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout(Duration::from_secs(10))
        .build();
    let url = format!("{}/health", target.base_url);
    let mut last_err = None;
    for attempt in 0..2 {
        match attach_auth(agent.get(&url), target).call() {
            Ok(resp) => {
                let health: RemoteHealth = serde_json::from_reader(resp.into_reader())
                    .context("Invalid JSON returned by remote /health")?;
                return Ok(health);
            }
            Err(e) if attempt == 0 && is_transient_ureq_error(&e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => return Err(format_ureq_error(e, "Remote health probe")),
        }
    }
    Err(format_ureq_error(
        last_err.expect("transient health error"),
        "Remote health probe",
    ))
}

#[derive(Deserialize)]
struct SubmitBundleResp {
    job_id: String,
    #[serde(default)]
    warnings: Vec<String>,
}

#[derive(Deserialize)]
struct JobStatusResp {
    status: String,
    #[serde(default)]
    render_secs: Option<f32>,
    #[serde(default)]
    error: Option<String>,
}

/// Upload a packed scene bundle to `POST /jobs/bundle`, poll until completion,
/// and stream the resulting MP4 into `output_path`.
pub fn remote_render(
    target: &RemoteTarget,
    bundle_zip: &[u8],
    opts: &RemoteRenderOptions,
    output_path: &Path,
    quiet_stdout: bool,
) -> Result<RemoteRenderResult> {
    let mut query: Vec<String> = Vec::new();
    if let Some(crf) = opts.crf {
        query.push(format!("crf={crf}"));
    }
    if let Some(ref preset) = opts.preset {
        query.push(format!("preset={}", percent_encode_query(preset)));
    }
    if opts.draft {
        query.push("draft=true".to_string());
    }
    if opts.final_quality {
        query.push("final_quality=true".to_string());
    }
    if let Some(ref comp) = opts.composition {
        query.push(format!("composition={}", percent_encode_query(comp)));
    }
    let url = if query.is_empty() {
        format!("{}/jobs/bundle", target.base_url)
    } else {
        format!("{}/jobs/bundle?{}", target.base_url, query.join("&"))
    };

    let upload_agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(Duration::from_secs(180))
        .build();
    let submit_resp = attach_auth(upload_agent.post(&url), target)
        .set("Content-Type", "application/zip")
        .send_bytes(bundle_zip)
        .map_err(|e| format_ureq_error(e, "Remote job upload"))?;
    let submitted: SubmitBundleResp = serde_json::from_reader(submit_resp.into_reader())
        .context("Invalid JSON returned by POST /jobs/bundle")?;
    let job_id = submitted.job_id;

    let poll_timeout_secs: u64 = std::env::var("RUSTREN_REMOTE_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&v| v >= 10)
        .unwrap_or(1800);
    let poll_agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build();
    let status_url = format!("{}/jobs/{}", target.base_url, job_id);
    let poll_start = Instant::now();
    let mut last_status = String::new();
    let mut last_log = Instant::now();
    let mut transient_poll_errors = 0u32;
    let render_secs;

    loop {
        if poll_start.elapsed().as_secs() > poll_timeout_secs {
            bail!("Timed out waiting for remote job {job_id} after {poll_timeout_secs}s");
        }
        let resp = match attach_auth(poll_agent.get(&status_url), target).call() {
            Ok(r) => {
                transient_poll_errors = 0;
                r
            }
            Err(e) if is_transient_ureq_error(&e) && transient_poll_errors < 3 => {
                transient_poll_errors += 1;
                std::thread::sleep(Duration::from_millis(800));
                continue;
            }
            Err(e) => return Err(format_ureq_error(e, "Remote job status poll")),
        };
        let st: JobStatusResp = serde_json::from_reader(resp.into_reader())
            .context("Invalid JSON returned by GET /jobs/:id")?;

        if st.status != last_status || last_log.elapsed() >= Duration::from_secs(5) {
            let msg = format!(
                "rustren: remote job {} -> {} ({:.1}s elapsed)",
                &job_id[..job_id.len().min(8)],
                st.status,
                poll_start.elapsed().as_secs_f32()
            );
            if quiet_stdout {
                eprintln!("{msg}");
            } else {
                println!("{msg}");
            }
            last_status = st.status.clone();
            last_log = Instant::now();
        }

        match st.status.as_str() {
            "completed" => {
                render_secs = st.render_secs;
                break;
            }
            "failed" => {
                bail!(
                    "Remote render failed: {}",
                    st.error.unwrap_or_else(|| "unknown error".to_string())
                );
            }
            _ => std::thread::sleep(Duration::from_millis(800)),
        }
    }

    let dl_agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build();
    let video_url = format!("{}/jobs/{}/video", target.base_url, job_id);
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = output_path.with_extension(format!("part.{}", std::process::id()));
    let mut bytes_written = 0u64;
    for attempt in 0..2 {
        let resp = match attach_auth(dl_agent.get(&video_url), target).call() {
            Ok(r) => r,
            Err(e) if attempt == 0 && is_transient_ureq_error(&e) => {
                std::thread::sleep(Duration::from_millis(600));
                continue;
            }
            Err(e) => return Err(format_ureq_error(e, "Remote video download")),
        };
        let mut out = fs::File::create(&tmp_path)
            .with_context(|| format!("Failed to create {}", tmp_path.display()))?;
        match std::io::copy(&mut resp.into_reader(), &mut out) {
            Ok(n) => {
                out.flush()?;
                bytes_written = n;
                break;
            }
            Err(e) if attempt == 0 => {
                let _ = fs::remove_file(&tmp_path);
                let _ = e;
                std::thread::sleep(Duration::from_millis(600));
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(e).with_context(|| {
                    format!("Failed to download remote MP4 to {}", output_path.display())
                });
            }
        }
    }
    fs::rename(&tmp_path, output_path).with_context(|| {
        format!(
            "Failed to finalize downloaded MP4 at {}",
            output_path.display()
        )
    })?;

    Ok(RemoteRenderResult {
        job_id,
        render_secs,
        bytes_written,
        warnings: submitted.warnings,
    })
}

/// Upload a packed scene bundle to `POST /snapshot/bundle` and write returned PNG(s)
/// to `output`, matching local `rustren snapshot` output path conventions.
pub fn remote_snapshot(
    target: &RemoteTarget,
    bundle_zip: &[u8],
    times: &[f32],
    sheet: bool,
    cols: Option<u32>,
    draft: bool,
    composition: Option<&str>,
    output: &Path,
) -> Result<RemoteSnapshotResult> {
    let t_str = times
        .iter()
        .map(|v| format!("{v}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut query = vec![
        format!("t={}", percent_encode_query(&t_str)),
        format!("sheet={}", if sheet { "true" } else { "false" }),
    ];
    if let Some(c) = cols {
        query.push(format!("cols={c}"));
    }
    if draft {
        query.push("draft=true".to_string());
    }
    if let Some(comp) = composition {
        query.push(format!("composition={}", percent_encode_query(comp)));
    }
    let url = format!("{}/snapshot/bundle?{}", target.base_url, query.join("&"));

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build();
    let mut content_type = String::new();
    let mut bytes = Vec::new();
    for attempt in 0..2 {
        let resp = match attach_auth(agent.post(&url), target)
            .set("Content-Type", "application/zip")
            .send_bytes(bundle_zip)
        {
            Ok(r) => r,
            Err(e) if attempt == 0 && is_transient_ureq_error(&e) => {
                std::thread::sleep(Duration::from_millis(600));
                continue;
            }
            Err(e) => return Err(format_ureq_error(e, "Remote snapshot")),
        };
        content_type = resp.content_type().to_ascii_lowercase();
        bytes.clear();
        match resp
            .into_reader()
            .take((MAX_BUNDLE_ZIP_BYTES as u64).saturating_add(1))
            .read_to_end(&mut bytes)
        {
            Ok(_) => break,
            Err(e) if attempt == 0 => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(600));
            }
            Err(e) => return Err(e).context("Failed to read remote snapshot response"),
        }
    }
    if bytes.len() > MAX_BUNDLE_ZIP_BYTES {
        bail!("Remote snapshot response exceeded size limit");
    }

    if content_type.contains("application/zip") {
        let mut archive = zip::ZipArchive::new(Cursor::new(&bytes))
            .context("Invalid ZIP returned by remote /snapshot/bundle")?;
        let is_dir = output.is_dir() || output.extension().is_none();
        let mut output_paths = Vec::new();
        if is_dir {
            fs::create_dir_all(output)?;
        } else if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let stem = output
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("snapshot");
        let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("png");
        let parent = output.parent().unwrap_or_else(|| Path::new("."));

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let Some(enclosed) = entry.enclosed_name().map(Path::to_path_buf) else {
                bail!("Unsafe path in remote snapshot ZIP: '{}'", entry.name());
            };
            let fname = enclosed
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("frame.png");
            let dest = if is_dir {
                output.join(fname)
            } else if let Some(rest) = fname.strip_prefix("frame_") {
                parent.join(format!("{stem}_{rest}"))
            } else {
                parent.join(format!("{stem}_{i:02}.{ext}"))
            };
            let mut out = fs::File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
            output_paths.push(dest);
        }
        Ok(RemoteSnapshotResult {
            output_paths,
            bytes_received: bytes.len(),
        })
    } else {
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(output, &bytes)
            .with_context(|| format!("Failed to write snapshot PNG {}", output.display()))?;
        Ok(RemoteSnapshotResult {
            output_paths: vec![output.to_path_buf()],
            bytes_received: bytes.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rustren_remote_{tag}_{}_{}",
            std::process::id(),
            stamp
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_pack_extract_and_validate_roundtrip_with_dedup() {
        let src_dir = temp_test_dir("pack");
        let assets_dir = src_dir.join("assets");
        fs::create_dir_all(&assets_dir).unwrap();
        fs::write(assets_dir.join("font.otf"), b"FAKE_FONT").unwrap();
        fs::write(assets_dir.join("model.glb"), b"glTF_BYTES").unwrap();
        fs::write(assets_dir.join("bgm.mp3"), b"MP3_BYTES").unwrap();

        let scene_json = serde_json::json!({
            "canvas": { "width": 320, "height": 180, "fps": 24, "duration_secs": 1.0 },
            "fonts": ["assets/font.otf"],
            "audio": [{ "src": "assets/bgm.mp3" }],
            "layers": [
                {
                    "type": "scene3d",
                    "src": "assets/model.glb",
                    "x": 0, "y": 0, "width": 320, "height": 180
                },
                {
                    "type": "scene3d",
                    "src": "./assets/model.glb",
                    "x": 0, "y": 0, "width": 320, "height": 180
                },
                {
                    "type": "svg",
                    "src": "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>",
                    "x": 0, "y": 0, "width": 10, "height": 10
                }
            ]
        });
        let scene_path = src_dir.join("scene.json");
        fs::write(
            &scene_path,
            serde_json::to_string_pretty(&scene_json).unwrap(),
        )
        .unwrap();

        let packed = pack_scene_bundle(&scene_path).unwrap();
        // font.otf + bgm.mp3 + deduplicated model.glb = 3 unique assets
        assert_eq!(packed.asset_count, 3);

        let dst_dir = temp_test_dir("extract");
        let extracted_scene_path = extract_scene_bundle(&packed.zip_bytes, &dst_dir).unwrap();
        let extracted_str = fs::read_to_string(&extracted_scene_path).unwrap();
        let scene = crate::compilers::json::parse_json_scene_with_base(
            &extracted_str,
            Some(&dst_dir),
            &extracted_scene_path,
        )
        .unwrap();

        assert!(scene.fonts[0].starts_with("assets/"));
        assert!(scene.audio[0].src.starts_with("assets/"));
        validate_bundle_scene_paths(&scene, &dst_dir).unwrap();

        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn test_extract_rejects_traversal_and_unexpected_files() {
        // 1. Path traversal entry
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::FileOptions::default();
        w.start_file("../escape.txt", opts).unwrap();
        w.write_all(b"evil").unwrap();
        let bad_zip = w.finish().unwrap().into_inner();
        let dst = temp_test_dir("traversal");
        assert!(extract_scene_bundle(&bad_zip, &dst).is_err());

        // 2. Unexpected root file
        let mut w2 = zip::ZipWriter::new(Cursor::new(Vec::new()));
        w2.start_file("scene.json", opts).unwrap();
        w2.write_all(b"{}").unwrap();
        w2.start_file("evil.sh", opts).unwrap();
        w2.write_all(b"#!/bin/sh").unwrap();
        let bad_zip2 = w2.finish().unwrap().into_inner();
        assert!(extract_scene_bundle(&bad_zip2, &dst).is_err());

        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn test_validate_bundle_scene_paths_blocks_escape() {
        let dst = temp_test_dir("validate_escape");
        fs::create_dir_all(dst.join("assets")).unwrap();
        let bad_scene: Scene = serde_json::from_str(
            r#"{"canvas":{"width":320,"height":180,"fps":24,"duration_secs":1.0},"fonts":["../etc/passwd"],"layers":[]}"#,
        )
        .unwrap();
        assert!(validate_bundle_scene_paths(&bad_scene, &dst).is_err());

        let missing_scene: Scene = serde_json::from_str(
            r#"{"canvas":{"width":320,"height":180,"fps":24,"duration_secs":1.0},"fonts":["assets/missing.otf"],"layers":[]}"#,
        )
        .unwrap();
        assert!(validate_bundle_scene_paths(&missing_scene, &dst).is_err());

        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn test_resolve_remote_target_validation() {
        let t =
            resolve_remote_target(Some("https://demo.trycloudflare.com/"), Some("sec")).unwrap();
        assert_eq!(t.base_url, "https://demo.trycloudflare.com");
        assert_eq!(t.api_key.as_deref(), Some("sec"));
        assert!(resolve_remote_target(Some("ftp://bad.host"), None).is_err());
        assert!(resolve_remote_target(Some("   "), None).is_err());
        assert!(resolve_remote_target(Some("example.com"), None).is_err());
    }

    #[test]
    fn test_extract_rejects_corrupt_zip_and_missing_scene_json() {
        let dst = temp_test_dir("corrupt_zip");
        assert!(extract_scene_bundle(b"not a zip archive", &dst).is_err());

        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::FileOptions::default();
        w.start_file("assets/only.txt", opts).unwrap();
        w.write_all(b"hello").unwrap();
        let no_scene = w.finish().unwrap().into_inner();
        assert!(extract_scene_bundle(&no_scene, &dst).is_err());

        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn test_percent_encode_query_preserves_unreserved_and_commas() {
        assert_eq!(
            percent_encode_query("0.0,1.5 hello/world~v1"),
            "0.0,1.5%20hello%2Fworld~v1"
        );
    }

    #[test]
    fn test_ureq_error_retry_and_formatting() {
        for code in [502u16, 503, 504] {
            let err = ureq::Error::Status(code, ureq::Response::new(code, "Err", "").unwrap());
            assert!(is_transient_ureq_error(&err), "expected {code} transient");
        }
        for code in [400u16, 401, 403, 404, 500] {
            let err = ureq::Error::Status(code, ureq::Response::new(code, "Err", "").unwrap());
            assert!(
                !is_transient_ureq_error(&err),
                "expected {code} non-transient"
            );
        }

        let json_err = ureq::Error::Status(
            401,
            ureq::Response::new(401, "Unauthorized", r#"{"error":"bad token"}"#).unwrap(),
        );
        let msg = format_ureq_error(json_err, "render").to_string();
        assert!(msg.contains("HTTP 401") && msg.contains("bad token"), "{msg}");

        let long_body = "x".repeat(400);
        let plain_err = ureq::Error::Status(
            502,
            ureq::Response::new(502, "Bad Gateway", &long_body).unwrap(),
        );
        let plain_msg = format_ureq_error(plain_err, "snapshot").to_string();
        assert!(plain_msg.contains("HTTP 502"), "{plain_msg}");
        assert!(plain_msg.len() < 360, "expected truncated body: {}", plain_msg.len());

        let empty_err =
            ureq::Error::Status(503, ureq::Response::new(503, "Unavailable", "").unwrap());
        assert_eq!(
            format_ureq_error(empty_err, "health").to_string(),
            "health failed with HTTP 503"
        );
    }
}
