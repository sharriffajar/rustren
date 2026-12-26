use anyhow::{Context, Result, anyhow};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::schema::{Layer, LayerKind, Scene};

/// Maximum number of decoded frames kept per video. A windowed cache keeps a
/// 1–3 minute clip from being decoded into RAM in full.
const VIDEO_CACHE_MAX_FRAMES: usize = 96;
/// Default byte budget (MiB) for a single video's frame window (lower on Android to avoid LMK OOM).
#[cfg(target_os = "android")]
pub const DEFAULT_VIDEO_CACHE_MAX_MB: usize = 128;
#[cfg(not(target_os = "android"))]
pub const DEFAULT_VIDEO_CACHE_MAX_MB: usize = 512;

/// Minimum allowed video cache budget (MiB).
pub const MIN_VIDEO_CACHE_MAX_MB: usize = 16;

/// Resolve effective video cache byte budget from explicit CLI value, env var, or platform default.
pub fn resolve_video_cache_bytes(override_bytes: Option<usize>) -> usize {
    if let Some(b) = override_bytes {
        return b.max(MIN_VIDEO_CACHE_MAX_MB * 1024 * 1024);
    }
    if let Ok(raw) = std::env::var("RUSTREN_MAX_VIDEO_CACHE_MB")
        && let Ok(mb) = raw.trim().parse::<usize>()
        && mb >= MIN_VIDEO_CACHE_MAX_MB
    {
        return mb.saturating_mul(1024 * 1024);
    }
    DEFAULT_VIDEO_CACHE_MAX_MB * 1024 * 1024
}

#[allow(dead_code)]
enum VideoBackend {
    /// Short clips and unit tests: every frame is already in memory.
    Preloaded(Vec<Arc<Vec<u8>>>),
    /// Real files: decode a window on demand and keep it in `cache`.
    File,
}

#[derive(Default)]
struct FrameCache {
    frames: HashMap<usize, Arc<Vec<u8>>>,
    order: VecDeque<usize>,
    decodes: u64,
}

/// Persistent sequential `ffmpeg` decoder kept across contiguous frame windows
/// so sequential video renders avoid respawning `ffmpeg` and re-decoding H.264 GOPs.
struct VideoStreamDecoder {
    child: Option<Child>,
    reader: Option<BufReader<ChildStdout>>,
    stderr_thread: Option<std::thread::JoinHandle<String>>,
    next_frame: usize,
}

impl Drop for VideoStreamDecoder {
    fn drop(&mut self) {
        self.reader.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
    }
}

pub struct VideoAsset {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_audio: bool,
    pub has_alpha: bool,
    input_decoder: Option<&'static str>,
    pub path: PathBuf,
    pub frame_count: usize,
    /// Number of frames a windowed decode keeps resident.
    pub cache_capacity: usize,
    backend: VideoBackend,
    cache: Mutex<FrameCache>,
    decode_lock: Mutex<()>,
    stream: Mutex<Option<VideoStreamDecoder>>,
}

impl VideoAsset {
    /// Build an in-memory asset (tests and callers that already decoded a clip).
    #[allow(dead_code)]
    pub fn from_frames(
        width: u32,
        height: u32,
        fps: f32,
        has_audio: bool,
        frames: Vec<Vec<u8>>,
        path: PathBuf,
    ) -> Self {
        let frames: Vec<Arc<Vec<u8>>> = frames.into_iter().map(Arc::new).collect();
        let frame_count = frames.len();
        Self {
            width,
            height,
            fps,
            has_audio,
            has_alpha: false,
            input_decoder: None,
            path,
            frame_count,
            cache_capacity: VIDEO_CACHE_MAX_FRAMES.min(frame_count.max(1)),
            backend: VideoBackend::Preloaded(frames),
            cache: Mutex::new(FrameCache::default()),
            decode_lock: Mutex::new(()),
            stream: Mutex::new(None),
        }
    }

    /// Fetch one decoded frame. File-backed assets decode a deterministic
    /// window around `idx` with ffmpeg and retain it in an LRU window.
    pub fn frame(&self, idx: usize) -> Result<Arc<Vec<u8>>> {
        if self.frame_count == 0 {
            return Err(anyhow!("Video has no frames: {}", self.path.display()));
        }
        let idx = idx.min(self.frame_count - 1);
        match &self.backend {
            VideoBackend::Preloaded(frames) => Ok(frames[idx].clone()),
            VideoBackend::File => self.frame_from_file(idx),
        }
    }

    fn frame_from_file(&self, idx: usize) -> Result<Arc<Vec<u8>>> {
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(frame) = cache.frames.get(&idx).cloned() {
                if let Some(pos) = cache.order.iter().position(|&i| i == idx) {
                    cache.order.remove(pos);
                }
                cache.order.push_back(idx);
                return Ok(frame);
            }
        }

        // Serialize window decodes so parallel Rayon threads never spawn
        // duplicate ffmpeg decoders for the same uncached window.
        let _decode_guard = self.decode_lock.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(frame) = cache.frames.get(&idx).cloned() {
                if let Some(pos) = cache.order.iter().position(|&i| i == idx) {
                    cache.order.remove(pos);
                }
                cache.order.push_back(idx);
                return Ok(frame);
            }
        }

        let window = self.cache_capacity.max(1);
        let start = idx - idx % window;
        let count = (self.frame_count - start).min(window);
        let decoded = self.decode_window(start, count)?;
        let decoded_len = decoded.len();

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.decodes += 1;
        for (offset, data) in decoded.into_iter().enumerate() {
            let frame_idx = start + offset;
            if frame_idx >= self.frame_count {
                break;
            }
            if cache.frames.insert(frame_idx, Arc::new(data)).is_some()
                && let Some(pos) = cache.order.iter().position(|&i| i == frame_idx)
            {
                cache.order.remove(pos);
            }
            cache.order.push_back(frame_idx);
        }
        while cache.order.len() > self.cache_capacity {
            if let Some(old) = cache.order.pop_front() {
                cache.frames.remove(&old);
            }
        }
        let clamped_idx = if decoded_len > 0 && idx >= start + decoded_len {
            start + decoded_len - 1
        } else {
            idx
        };
        cache
            .frames
            .get(&clamped_idx)
            .cloned()
            .ok_or_else(|| anyhow!("Failed to decode frame {} of {}", idx, self.path.display()))
    }

    fn spawn_stream_decoder(&self, start: usize) -> Result<VideoStreamDecoder> {
        let fps = if self.fps > 1e-6 { self.fps } else { 30.0 };
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error"]);
        if start > 0 {
            // Seek half a frame before the window start so the first emitted frame
            // is deterministically `start` (input seeking discards earlier frames).
            let seek = ((start as f64 - 0.5).max(0.0)) / fps as f64;
            cmd.args(["-ss", &format!("{seek:.6}")]);
        }
        if let Some(dec) = self.input_decoder {
            // Matroska/WebM VP8/VP9 alpha requires libvpx input decoder before `-i`.
            cmd.args(["-c:v", dec]);
        }
        let mut child = cmd
            .arg("-i")
            .arg(&self.path)
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| {
                format!(
                    "Failed to spawn ffmpeg video decoder at frame {start} from {}",
                    self.path.display()
                )
            })?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("Failed to capture ffmpeg stdout"))?;
        let stderr_thread = child.stderr.take().map(|mut err_pipe| {
            std::thread::spawn(move || {
                let mut err = Vec::new();
                let _ = err_pipe.read_to_end(&mut err);
                String::from_utf8_lossy(&err).into_owned()
            })
        });

        Ok(VideoStreamDecoder {
            child: Some(child),
            reader: Some(BufReader::with_capacity(256 * 1024, stdout)),
            stderr_thread,
            next_frame: start,
        })
    }

    fn decode_window(&self, start: usize, count: usize) -> Result<Vec<Vec<u8>>> {
        let frame_bytes = (self.width as usize) * (self.height as usize) * 4;
        let mut stream_guard = self.stream.lock().unwrap_or_else(|e| e.into_inner());

        // Reuse the running sequential decoder when advancing monotonically within 16 frames.
        let can_reuse = stream_guard
            .as_ref()
            .is_some_and(|dec| start >= dec.next_frame && start - dec.next_frame <= 16);
        if !can_reuse {
            *stream_guard = None;
            *stream_guard = Some(self.spawn_stream_decoder(start)?);
        }

        let mut frames: Vec<Vec<u8>> = Vec::with_capacity(count);
        let mut hit_eof = false;
        let mut read_err: Option<std::io::Error> = None;

        if let Some(dec) = stream_guard.as_mut()
            && let Some(reader) = dec.reader.as_mut()
        {
            let skip = start.saturating_sub(dec.next_frame);
            if skip > 0 {
                let mut discard = vec![0u8; frame_bytes];
                for _ in 0..skip {
                    match reader.read_exact(&mut discard) {
                        Ok(()) => dec.next_frame += 1,
                        Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                            hit_eof = true;
                            break;
                        }
                        Err(e) => {
                            read_err = Some(e);
                            break;
                        }
                    }
                }
            }
            if !hit_eof && read_err.is_none() {
                for _ in 0..count {
                    let mut buf = vec![0u8; frame_bytes];
                    match reader.read_exact(&mut buf) {
                        Ok(()) => {
                            if self.has_alpha {
                                premultiply_rgba(&mut buf);
                            }
                            dec.next_frame += 1;
                            frames.push(buf);
                        }
                        Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                            hit_eof = true;
                            break;
                        }
                        Err(e) => {
                            read_err = Some(e);
                            break;
                        }
                    }
                }
            }
        }

        if hit_eof || read_err.is_some() || frames.is_empty() {
            // Reap the decoder cleanly so we inspect stderr/exit status on failure.
            if let Some(mut dec) = stream_guard.take() {
                dec.reader.take();
                let status = dec.child.take().and_then(|mut c| c.wait().ok());
                let stderr_msg = dec
                    .stderr_thread
                    .take()
                    .and_then(|h| h.join().ok())
                    .unwrap_or_default();
                if let Some(e) = read_err {
                    return Err(e).with_context(|| {
                        format!(
                            "Failed reading raw video frames from {}: {}",
                            self.path.display(),
                            stderr_msg
                        )
                    });
                }
                if frames.is_empty() {
                    if let Some(st) = status
                        && !st.success()
                    {
                        return Err(anyhow!(
                            "ffmpeg video window decode failed on {}: {}",
                            self.path.display(),
                            stderr_msg
                        ));
                    }
                    return Err(anyhow!(
                        "Decoded 0 video frames from {} starting at frame {}",
                        self.path.display(),
                        start
                    ));
                }
            }
        }

        if frames.is_empty() {
            return Err(anyhow!(
                "Decoded 0 video frames from {} starting at frame {}",
                self.path.display(),
                start
            ));
        }
        Ok(frames)
    }

    /// Number of frames currently resident in the window cache.
    #[allow(dead_code)]
    pub fn cached_frame_count(&self) -> usize {
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frames
            .len()
    }

    /// Number of ffmpeg window decodes performed so far (test/metrics hook).
    #[allow(dead_code)]
    pub fn decode_count(&self) -> u64 {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).decodes
    }
}

pub struct AssetStore {
    pub fonts: Vec<Vec<u8>>,
    pub images: HashMap<String, image::RgbaImage>,
    pub svgs: HashMap<String, Vec<u8>>,
    pub lotties: HashMap<String, serde_json::Value>,
    pub videos: HashMap<String, VideoAsset>,
    pub audio_paths: Vec<PathBuf>,
    /// Parsed SRT/VTT/JSON cues keyed by `Caption.src`.
    pub captions: HashMap<String, Vec<crate::schema::CaptionCue>>,
    /// Resolved local paths for `scene3d` (Jolteon) layers keyed by layer `src`.
    pub scene3d_paths: HashMap<String, PathBuf>,
    /// Preloaded Clipen-Pipe source files for `vector2d` layers keyed by layer `src`.
    pub vector2d_scripts: HashMap<String, String>,
    /// Resolved local HTML entry paths for optional `web` sidecar layers keyed by layer `src`.
    pub web_paths: HashMap<String, PathBuf>,
    /// Pre-rendered content-addressed alpha clips (`ffv1` `.mkv`) for `web` layers,
    /// keyed by `(layer src, logical cef width, logical cef height)`.
    pub web_clips: HashMap<(String, u32, u32), VideoAsset>,
    /// Scene canvas FPS used to derive deterministic frame indices for `web` sidecars.
    pub scene_fps: u32,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct WebClipPrepareStats {
    pub hits: usize,
    pub misses: usize,
}

impl Drop for AssetStore {
    fn drop(&mut self) {
        if !self.lotties.is_empty() {
            // Invalidate thread-local pointer-keyed Lottie property caches before
            // freed serde_json::Value heap addresses can be reused (ABA safety).
            crate::renderer::lottie::bump_lottie_cache_epoch();
        }
    }
}

impl AssetStore {
    /// Shot-windowed memory eviction: drops decoded `RgbaImage` assets whose
    /// latest active `end_sec` across the entire scene has already passed
    /// `evict_before_sec`. Keeps long-form (5-20 min) renders bounded to active
    /// + upcoming shots instead of holding 100+ shots in RAM.
    pub fn evict_images_before(&mut self, scene: &Scene, evict_before_sec: f32) -> usize {
        if self.images.is_empty() || evict_before_sec <= 0.0 {
            return 0;
        }
        let mut last_use: HashMap<String, f32> = HashMap::new();
        collect_image_last_use(
            &scene.layers,
            crate::schema::TimelineMode::Global,
            0.0,
            scene.canvas.duration_secs,
            0.0,
            &mut last_use,
        );
        let before = self.images.len();
        self.images.retain(|src, _| {
            last_use
                .get(src)
                .map(|&end_t| end_t >= evict_before_sec)
                .unwrap_or(false)
        });
        before - self.images.len()
    }
}

fn collect_image_last_use(
    layers: &[Layer],
    mode: crate::schema::TimelineMode,
    parent_start: f32,
    parent_end: f32,
    stagger_secs: f32,
    out: &mut HashMap<String, f32>,
) {
    let local_dur = (parent_end - parent_start).max(0.0);
    let mut series_cursor = 0.0f32;
    for (i, layer) in layers.iter().enumerate() {
        let stagger = if stagger_secs > 0.0 {
            (i as f32) * stagger_secs
        } else {
            0.0
        };
        let (eff_start, eff_end) = match mode {
            crate::schema::TimelineMode::Global => {
                // With stagger > 0, child sees ct = t - stagger, so active [start, end] shifts by +stagger
                let c_end = layer
                    .end_sec
                    .or_else(|| layer.duration_secs.map(|d| layer.start_sec + d))
                    .map(|e| e + stagger)
                    .unwrap_or(parent_end);
                (
                    (layer.start_sec + stagger).max(parent_start),
                    c_end.min(parent_end),
                )
            }
            crate::schema::TimelineMode::Local => {
                let s = parent_start + layer.start_sec + stagger;
                let c_local_end = layer
                    .end_sec
                    .or_else(|| layer.duration_secs.map(|d| layer.start_sec + d));
                let e = c_local_end
                    .map(|end| parent_start + end + stagger)
                    .unwrap_or(parent_end)
                    .min(parent_end);
                (s, e)
            }
            crate::schema::TimelineMode::Series => {
                // Mirror renderer/layout.rs::resolve_child_timelines exactly!
                let c_start =
                    (series_cursor + layer.start_sec + stagger - layer.overlap_secs).max(0.0);
                let c_dur = layer
                    .duration_secs
                    .or_else(|| layer.end_sec.map(|e| (e - layer.start_sec).max(0.0)))
                    .unwrap_or((local_dur - c_start).max(0.0));
                let c_end = c_start + c_dur;
                series_cursor = c_end;
                (
                    parent_start + c_start,
                    (parent_start + c_end).min(parent_end),
                )
            }
        };
        let mut record_use = |src: &str| {
            let entry = out.entry(src.to_string()).or_insert(eff_end);
            if eff_end > *entry {
                *entry = eff_end;
            }
        };
        for extra_src in [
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
            record_use(extra_src);
        }
        if let Some(ref matte) = layer.matte_layer {
            collect_image_last_use(
                std::slice::from_ref(matte.as_ref()),
                crate::schema::TimelineMode::Global,
                eff_start,
                eff_end,
                0.0,
                out,
            );
        }
        match &layer.kind {
            LayerKind::Image { src, .. } => {
                let entry = out.entry(src.clone()).or_insert(eff_end);
                if eff_end > *entry {
                    *entry = eff_end;
                }
            }
            LayerKind::Container {
                children,
                timeline,
                stagger_secs: child_stagger,
                ..
            } => {
                collect_image_last_use(
                    children,
                    *timeline,
                    eff_start,
                    eff_end,
                    *child_stagger,
                    out,
                );
            }
            _ => {}
        }
    }
}

/// Convert straight (non-premultiplied) RGBA8 pixels to premultiplied RGBA8 in
/// place.
///
/// Everything the compositor touches is premultiplied: `tiny_skia::Pixmap`
/// documents its data as premultiplied RGBA, and the SIMD image resize runs with
/// `use_alpha(false)` so it filters all four channels linearly (which is only
/// correct for premultiplied data). PNG encoders commonly store a fully
/// transparent pixel as `A=0, RGB=255`; passed through untouched it composites
/// as opaque white and bleeds a halo around logos. Premultiplying maps those
/// pixels to `(0,0,0,0)` — the only valid premultiplied value for `A=0`.
pub fn premultiply_rgba(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a == 255 {
            continue; // fully opaque: premultiplied == straight
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            continue;
        }
        let scale = a as f32 / 255.0;
        px[0] = (px[0] as f32 * scale).round() as u8;
        px[1] = (px[1] as f32 * scale).round() as u8;
        px[2] = (px[2] as f32 * scale).round() as u8;
    }
}

/// Resolve a local asset path exactly the way the loader does, for linters.
///
/// Relative paths are tried against the scene file's directory first and then
/// against the process working directory. The first existing candidate wins; if
/// neither exists, the scene-relative path is returned so the warning names the
/// path the author most likely meant.
pub fn resolve_local_asset(src: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = PathBuf::from(src);
    if p.is_absolute() {
        return p;
    }
    if let Some(dir) = base_dir {
        let candidate = dir.join(&p);
        if candidate.exists() {
            return candidate;
        }
    }
    if p.exists() {
        return p;
    }
    match base_dir {
        Some(dir) => dir.join(p),
        None => p,
    }
}

impl AssetStore {
    /// Load every asset referenced by `scene`. Relative asset paths resolve
    /// against `base_dir` (the scene file's directory) first, then the working
    /// directory, so `validate --check-assets`, `snapshot`, `layout`, `diff`
    /// and `render` all agree.
    pub fn load_for_scene_with_base(
        scene: &Scene,
        cache_dir: &Path,
        base_dir: Option<&Path>,
    ) -> Result<Self> {
        Self::load_for_scene_with_budget(scene, cache_dir, base_dir, None)
    }

    /// Load assets for layout inspection (`layout` / MCP `inspect_layout`).
    pub fn load_for_layout_with_base(
        scene: &Scene,
        cache_dir: &Path,
        base_dir: Option<&Path>,
    ) -> Result<Self> {
        Self::load_for_scene_with_budget(scene, cache_dir, base_dir, None)
    }

    /// Load every asset referenced by `scene` with an optional per-video frame cache byte budget.
    pub fn load_for_scene_with_budget(
        scene: &Scene,
        cache_dir: &Path,
        base_dir: Option<&Path>,
        max_video_cache_bytes: Option<usize>,
    ) -> Result<Self> {
        Self::load_for_scene_impl(scene, cache_dir, base_dir, max_video_cache_bytes)
    }

    fn load_for_scene_impl(
        scene: &Scene,
        cache_dir: &Path,
        base_dir: Option<&Path>,
        max_video_cache_bytes: Option<usize>,
    ) -> Result<Self> {
        let video_cache_bytes = resolve_video_cache_bytes(max_video_cache_bytes);
        fs::create_dir_all(cache_dir).context("Failed to create asset cache directory")?;

        let mut fonts = Vec::with_capacity(scene.fonts.len());
        for font_src in &scene.fonts {
            let path = resolve_to_path_with_base(font_src, cache_dir, base_dir)?;
            let bytes = fs::read(&path)
                .with_context(|| format!("Failed to read font file: {}", path.display()))?;
            fonts.push(bytes);
        }

        let mut images = HashMap::new();
        let mut svgs = HashMap::new();
        let mut lotties = HashMap::new();
        let mut videos = HashMap::new();
        let mut captions = HashMap::new();
        collect_layer_assets(
            &scene.layers,
            cache_dir,
            base_dir,
            video_cache_bytes,
            &mut images,
            &mut svgs,
            &mut lotties,
            &mut videos,
            &mut captions,
        )?;

        let mut audio_paths = Vec::with_capacity(scene.audio.len());
        for track in &scene.audio {
            let path = resolve_to_path_with_base(&track.src, cache_dir, base_dir)?;
            audio_paths.push(path);
        }

        let scene3d_paths = collect_scene3d_paths(&scene.layers, cache_dir, base_dir)?;
        let vector2d_scripts = collect_vector2d_scripts(&scene.layers, cache_dir, base_dir)?;
        let web_paths = collect_web_paths(&scene.layers, cache_dir, base_dir)?;

        Ok(Self {
            fonts,
            images,
            svgs,
            lotties,
            videos,
            audio_paths,
            captions,
            scene3d_paths,
            vector2d_scripts,
            web_paths,
            web_clips: HashMap::new(),
            scene_fps: scene.canvas.fps,
        })
    }

    /// Pre-render any static-viewport `web` layers in `scene` into content-addressed
    /// transparent `ffv1` clips inside `<cache_dir>/web/` (1× CEF startup per unique
    /// HTML+dimensions+fps+duration, and 0s cache hit when only 2D text/audio changes).
    pub fn prepare_web_clips(
        &mut self,
        scene: &Scene,
        cache_dir: &Path,
        max_video_cache_bytes: Option<usize>,
    ) -> Result<WebClipPrepareStats> {
        if self.web_paths.is_empty() {
            return Ok(WebClipPrepareStats::default());
        }
        let fps = scene.canvas.fps.max(1);
        let scene_dur = scene.canvas.duration_secs.max(0.0);
        let mut required: HashMap<(String, u32, u32), u32> = HashMap::new();

        fn collect(
            layers: &[Layer],
            parent_dur: f32,
            fps: u32,
            out: &mut HashMap<(String, u32, u32), u32>,
        ) {
            for layer in layers {
                let eff_end = layer
                    .end_sec
                    .or_else(|| layer.duration_secs.map(|d| layer.start_sec + d))
                    .unwrap_or(parent_dur)
                    .min(parent_dur)
                    .max(0.0);
                match &layer.kind {
                    LayerKind::Web {
                        src,
                        width,
                        height,
                        scale,
                        draft_viewport,
                        ..
                    } if !src.trim().is_empty() => {
                        let scale_animated = layer
                            .animations
                            .iter()
                            .any(|a| a.property == crate::schema::AnimProperty::Scale);
                        let dims = if let Some((dw, dh)) = *draft_viewport {
                            Some((dw.max(1), dh.max(1)))
                        } else if !scale_animated && *width > 0.0 && *height > 0.0 && *scale > 0.0 {
                            Some((
                                (*width * *scale).round().max(1.0) as u32,
                                (*height * *scale).round().max(1.0) as u32,
                            ))
                        } else {
                            None
                        };
                        if let Some((w, h)) = dims {
                            let frames = ((eff_end * fps as f32).ceil() as u32).max(1);
                            out.entry((src.clone(), w, h))
                                .and_modify(|cur| *cur = (*cur).max(frames))
                                .or_insert(frames);
                        }
                    }
                    LayerKind::Container { children, .. } => {
                        let child_dur = (eff_end - layer.start_sec).max(0.0);
                        collect(children, child_dur.max(eff_end), fps, out);
                    }
                    _ => {}
                }
            }
        }

        collect(&scene.layers, scene_dur, fps, &mut required);
        if required.is_empty() {
            return Ok(WebClipPrepareStats::default());
        }

        let video_cache_bytes = resolve_video_cache_bytes(max_video_cache_bytes);
        let mut stats = WebClipPrepareStats::default();
        let mut keys: Vec<_> = required.into_iter().collect();
        keys.sort_by(|a, b| a.0.cmp(&b.0));

        for ((src, cef_w, cef_h), total_frames) in keys {
            let Some(html_path) = self.web_paths.get(&src).cloned() else {
                continue;
            };
            let clip =
                crate::cef::render_clip_cached(&html_path, cache_dir, cef_w, cef_h, fps, total_frames)
                    .map_err(|e| anyhow!("{e}"))?;
            if clip.cache_hit {
                stats.hits += 1;
            } else {
                stats.misses += 1;
            }
            let asset = load_video_asset(&clip.path, video_cache_bytes).with_context(|| {
                format!(
                    "Failed to load cached web clip {} for '{}'",
                    clip.path.display(),
                    src
                )
            })?;
            self.web_clips.insert((src, cef_w, cef_h), asset);
        }
        Ok(stats)
    }

    /// Load assets relative to the working directory, for callers that render
    /// an already-compiled scene without knowing its source path.
    #[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
    pub fn load_for_scene(scene: &Scene, cache_dir: &Path) -> Result<Self> {
        Self::load_for_scene_with_base(scene, cache_dir, None)
    }
}

fn collect_vector2d_scripts(
    layers: &[Layer],
    cache_dir: &Path,
    base_dir: Option<&Path>,
) -> Result<HashMap<String, String>> {
    fn walk(
        layers: &[Layer],
        cache_dir: &Path,
        base_dir: Option<&Path>,
        out: &mut HashMap<String, String>,
    ) -> Result<()> {
        for layer in layers {
            match &layer.kind {
                LayerKind::Vector2d { src, .. } if !src.trim().is_empty() => {
                    if !out.contains_key(src) {
                        let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                        let source = fs::read_to_string(&path).with_context(|| {
                            format!("Failed to read vector2d Clipen script: {}", path.display())
                        })?;
                        out.insert(src.clone(), source);
                    }
                }
                LayerKind::Container { children, .. } => {
                    walk(children, cache_dir, base_dir, out)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = HashMap::new();
    walk(layers, cache_dir, base_dir, &mut out)?;
    Ok(out)
}

fn collect_web_paths(
    layers: &[Layer],
    cache_dir: &Path,
    base_dir: Option<&Path>,
) -> Result<HashMap<String, PathBuf>> {
    fn walk(
        layers: &[Layer],
        cache_dir: &Path,
        base_dir: Option<&Path>,
        out: &mut HashMap<String, PathBuf>,
    ) -> Result<()> {
        for layer in layers {
            match &layer.kind {
                LayerKind::Web { src, .. } if !src.trim().is_empty() => {
                    if !out.contains_key(src) {
                        let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                        out.insert(src.clone(), path);
                    }
                }
                LayerKind::Container { children, .. } => {
                    walk(children, cache_dir, base_dir, out)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = HashMap::new();
    walk(layers, cache_dir, base_dir, &mut out)?;
    Ok(out)
}

fn collect_scene3d_paths(
    layers: &[Layer],
    cache_dir: &Path,
    base_dir: Option<&Path>,
) -> Result<HashMap<String, PathBuf>> {
    fn walk(
        layers: &[Layer],
        cache_dir: &Path,
        base_dir: Option<&Path>,
        out: &mut HashMap<String, PathBuf>,
    ) -> Result<()> {
        for layer in layers {
            match &layer.kind {
                LayerKind::Scene3d { src, .. } if !src.trim().is_empty() => {
                    if !out.contains_key(src) {
                        let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                        out.insert(src.clone(), path);
                    }
                }
                LayerKind::Container { children, .. } => {
                    walk(children, cache_dir, base_dir, out)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = HashMap::new();
    walk(layers, cache_dir, base_dir, &mut out)?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn collect_layer_assets(
    layers: &[Layer],
    cache_dir: &Path,
    base_dir: Option<&Path>,
    video_cache_bytes: usize,
    images: &mut HashMap<String, image::RgbaImage>,
    svgs: &mut HashMap<String, Vec<u8>>,
    lotties: &mut HashMap<String, serde_json::Value>,
    videos: &mut HashMap<String, VideoAsset>,
    captions: &mut HashMap<String, Vec<crate::schema::CaptionCue>>,
) -> Result<()> {
    for layer in layers {
        if let Some(ref matte) = layer.matte_layer {
            collect_layer_assets(
                std::slice::from_ref(matte.as_ref()),
                cache_dir,
                base_dir,
                video_cache_bytes,
                images,
                svgs,
                lotties,
                videos,
                captions,
            )?;
        }
        for extra_src in [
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
            if !images.contains_key(extra_src) {
                let path = resolve_to_path_with_base(extra_src, cache_dir, base_dir)?;
                let img = image::open(&path)
                    .with_context(|| format!("Failed to decode control map: {}", path.display()))?
                    .to_rgba8();
                images.insert(extra_src.to_string(), img);
            }
        }
        match &layer.kind {
            LayerKind::Image { src, .. } => {
                if !images.contains_key(src) {
                    let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                    let mut img = image::open(&path)
                        .with_context(|| format!("Failed to decode image: {}", path.display()))?
                        .to_rgba8();
                    // Premultiply once at load time so resize + compositing see
                    // premultiplied pixels (see `premultiply_rgba`).
                    premultiply_rgba(img.as_flat_samples_mut().as_mut_slice());
                    images.insert(src.clone(), img);
                }
            }
            LayerKind::Svg { src, .. } => {
                if !svgs.contains_key(src) {
                    let bytes = if src.trim_start().starts_with('<') {
                        src.as_bytes().to_vec()
                    } else {
                        let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                        fs::read(&path)
                            .with_context(|| format!("Failed to read SVG: {}", path.display()))?
                    };
                    svgs.insert(src.clone(), bytes);
                }
            }
            LayerKind::Video { src, .. } => {
                if !videos.contains_key(src) {
                    let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                    let asset = load_video_asset(&path, video_cache_bytes)?;
                    videos.insert(src.clone(), asset);
                }
            }
            LayerKind::Caption { src: Some(src), .. } => {
                if !src.is_empty() && !captions.contains_key(src) {
                    let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                    let parsed = crate::captions::parse_caption_file(&path)?;
                    captions.insert(src.clone(), parsed);
                }
            }
            LayerKind::Lottie { src, .. } => {
                if !lotties.contains_key(src) {
                    if src.trim_start().starts_with('{') {
                        if let Ok(doc) = serde_json::from_str::<serde_json::Value>(src) {
                            lotties.insert(src.clone(), doc);
                        }
                    } else if let Ok(path) = resolve_to_path_with_base(src, cache_dir, base_dir)
                        && let Ok(bytes) = fs::read(&path)
                        && let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes)
                    {
                        lotties.insert(src.clone(), doc);
                    }
                }
            }
            LayerKind::Container { children, .. } => {
                collect_layer_assets(
                    children,
                    cache_dir,
                    base_dir,
                    video_cache_bytes,
                    images,
                    svgs,
                    lotties,
                    videos,
                    captions,
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn parse_fps_rational_opt(s: &str) -> Option<f32> {
    let val = if let Some((num, den)) = s.split_once('/') {
        let n: f32 = num.parse().ok()?;
        let d: f32 = den.parse().ok()?;
        if d > 0.0 { n / d } else { return None }
    } else {
        s.parse().ok()?
    };
    if val.is_finite() && val > 0.0 {
        Some(val)
    } else {
        None
    }
}

fn pix_fmt_has_alpha(pix_fmt: &str) -> bool {
    let f = pix_fmt.to_ascii_lowercase();
    f.starts_with("yuva")
        || f.starts_with("rgba")
        || f.starts_with("bgra")
        || f.starts_with("argb")
        || f.starts_with("abgr")
        || f.starts_with("gbrap")
        || f.starts_with("ya")
        || f.starts_with("ayuv")
        || f == "pal8"
}

/// Standard user-level companion runtime directory for prebuilt zero-clone installs.
pub fn rustren_share_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("RUSTREN_SHARE_DIR") {
        let t = custom.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return Some(PathBuf::from(local).join("rustren").join("share"));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg).join("rustren"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(
            PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("rustren"),
        );
    }
    None
}

/// Yield `start` followed by up to `max_levels - 1` ancestors.
fn load_video_asset(path: &Path, video_cache_bytes: usize) -> Result<VideoAsset> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name,codec_type,width,height,pix_fmt,r_frame_rate,avg_frame_rate,nb_frames,duration:stream_tags",
            "-show_entries",
            "format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .with_context(|| format!("Failed to run ffprobe on {}", path.display()))?;
    if !probe.status.success() {
        return Err(anyhow!(
            "ffprobe failed on {}: {}",
            path.display(),
            String::from_utf8_lossy(&probe.stderr)
        ));
    }

    let info: serde_json::Value =
        serde_json::from_slice(&probe.stdout).context("Failed to parse ffprobe JSON output")?;
    let streams = info["streams"]
        .as_array()
        .ok_or_else(|| anyhow!("No streams found in {}", path.display()))?;

    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps = 30.0f32;
    let mut has_audio = false;
    let mut has_alpha = false;
    let mut input_decoder: Option<&'static str> = None;
    let mut has_video = false;
    let mut nb_frames: Option<usize> = None;
    let mut duration: Option<f64> = None;

    for st in streams {
        match st["codec_type"].as_str() {
            Some("video") if !has_video => {
                width = st["width"].as_u64().unwrap_or(0) as u32;
                height = st["height"].as_u64().unwrap_or(0) as u32;
                let codec = st["codec_name"].as_str().unwrap_or("");
                let tag_alpha = st["tags"]["alpha_mode"].as_str() == Some("1")
                    || st["tags"]["ALPHA_MODE"].as_str() == Some("1");
                has_alpha = tag_alpha
                    || st["pix_fmt"]
                        .as_str()
                        .map(pix_fmt_has_alpha)
                        .unwrap_or(false);
                if has_alpha {
                    input_decoder = match codec {
                        "vp9" => Some("libvpx-vp9"),
                        "vp8" => Some("libvpx"),
                        _ => None,
                    };
                }
                fps = st["r_frame_rate"]
                    .as_str()
                    .and_then(parse_fps_rational_opt)
                    .or_else(|| {
                        st["avg_frame_rate"]
                            .as_str()
                            .and_then(parse_fps_rational_opt)
                    })
                    .unwrap_or(30.0);
                nb_frames = st["nb_frames"]
                    .as_str()
                    .and_then(|s| s.parse::<usize>().ok())
                    .or_else(|| st["nb_frames"].as_u64().map(|n| n as usize))
                    .filter(|n| *n > 0);
                duration = st["duration"].as_str().and_then(|s| s.parse::<f64>().ok());
                has_video = true;
            }
            Some("audio") => has_audio = true,
            _ => {}
        }
    }
    if duration.is_none() {
        duration = info["format"]["duration"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok());
    }

    if !has_video || width == 0 || height == 0 {
        return Err(anyhow!("No valid video stream in {}", path.display()));
    }

    let frame_count = nb_frames
        .or_else(|| {
            duration
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(|d| (d * fps as f64).round().max(1.0) as usize)
        })
        .or_else(|| probe_frame_count(path).ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| anyhow!("Could not determine frame count for {}", path.display()))?;

    let frame_bytes = (width as usize) * (height as usize) * 4;
    let byte_capacity = (video_cache_bytes / frame_bytes.max(1)).max(1);
    let cache_capacity = VIDEO_CACHE_MAX_FRAMES
        .min(byte_capacity)
        .min(frame_count.max(1));

    Ok(VideoAsset {
        width,
        height,
        fps,
        has_audio,
        has_alpha,
        input_decoder,
        path: path.to_path_buf(),
        frame_count,
        cache_capacity,
        backend: VideoBackend::File,
        cache: Mutex::new(FrameCache::default()),
        decode_lock: Mutex::new(()),
        stream: Mutex::new(None),
    })
}

/// Last-resort frame count for containers that omit `nb_frames` and duration.
fn probe_frame_count(path: &Path) -> Result<usize> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-count_frames",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .with_context(|| format!("Failed to run ffprobe -count_frames on {}", path.display()))?;
    if !probe.status.success() {
        return Err(anyhow!(
            "ffprobe -count_frames failed on {}: {}",
            path.display(),
            String::from_utf8_lossy(&probe.stderr)
        ));
    }
    let info: serde_json::Value = serde_json::from_slice(&probe.stdout)
        .context("Failed to parse ffprobe -count_frames JSON output")?;
    let count = info["streams"]
        .as_array()
        .and_then(|s| s.first())
        .and_then(|st| st["nb_read_frames"].as_str())
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    if count == 0 {
        Err(anyhow!("No frames counted in {}", path.display()))
    } else {
        Ok(count)
    }
}

/// Resolve a remote URL into the cache, or a local path against the scene
/// file's directory first (see [`resolve_local_asset`]).
pub fn resolve_to_path_with_base(
    src: &str,
    cache_dir: &Path,
    base_dir: Option<&Path>,
) -> Result<PathBuf> {
    if src.starts_with("http://") || src.starts_with("https://") {
        crate::security::validate_remote_url(src)?;
        let mut hasher = Sha256::new();
        hasher.update(src.as_bytes());
        let hash = format!("{:x}", hasher.finalize());

        let ext = src
            .split('?')
            .next()
            .and_then(|s| Path::new(s).extension())
            .and_then(|e| e.to_str())
            .filter(|e| {
                !e.is_empty() && e.len() <= 8 && e.bytes().all(|b| b.is_ascii_alphanumeric())
            })
            .unwrap_or("bin");
        let cached_path = cache_dir.join(format!("{}.{}", hash, ext));

        if cached_path.exists() {
            return Ok(cached_path);
        }

        let agent = crate::security::build_safe_http_agent(
            std::time::Duration::from_secs(10),
            std::time::Duration::from_secs(15),
        );
        let resp = agent
            .get(src)
            .call()
            .with_context(|| format!("Failed to download asset: {}", src))?;
        let mut bytes = Vec::new();
        resp.into_reader()
            .take(50 * 1024 * 1024) // 50 MB limit
            .read_to_end(&mut bytes)
            .with_context(|| format!("Failed to read response body: {}", src))?;

        let tmp_path = cache_dir.join(format!(
            "{}.{}.{}.tmp",
            hash,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::write(&tmp_path, &bytes)
            .with_context(|| format!("Failed to write temp cache file: {}", tmp_path.display()))?;
        fs::rename(&tmp_path, &cached_path)
            .with_context(|| format!("Failed to finalize cache file: {}", cached_path.display()))?;
        Ok(cached_path)
    } else {
        Ok(resolve_local_asset(src, base_dir))
    }
}
