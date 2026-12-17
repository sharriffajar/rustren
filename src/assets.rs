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
    /// Decoded 8kHz mono PCM buffers keyed by `Waveform.audio_src` for real audio-reactive bars.
    pub audio_envelopes: HashMap<String, Vec<f32>>,
    /// Parsed SRT/VTT/JSON cues keyed by `Caption.src`.
    pub captions: HashMap<String, Vec<crate::schema::CaptionCue>>,
    /// Uploaded `.glb`/`.gltf` models keyed by the layer's `src` string, parsed
    /// once at load time instead of per frame.
    #[cfg(feature = "exp-3d")]
    pub mesh3d: HashMap<String, std::sync::Arc<crate::renderer::mesh3d::Mesh>>,
    /// Resolved local paths for `scene3d` (Jolteon) layers keyed by layer `src`.
    pub scene3d_paths: HashMap<String, PathBuf>,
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
    /// Look up a `<three>` pre-rendered video asset, handling both root layers and
    /// `<three>` layers nested inside `local`/`series` containers where `scene_duration`
    /// is narrowed to the container's local duration while the asset was stored against
    /// `canvas.duration_secs`.
    pub fn get_three_video(
        &self,
        src: &str,
        layer: &Layer,
        scene_duration: f32,
        width: Option<f32>,
        height: Option<f32>,
        alpha: bool,
    ) -> Option<&VideoAsset> {
        let key = three_video_store_key(src, layer, scene_duration, width, height, alpha);
        if let Some(v) = self.videos.get(&key) {
            return Some(v);
        }
        let w_tag = width
            .map(|v| format!("{}", ((v.round().max(16.0) as u32 + 1) & !1).max(2)))
            .unwrap_or_else(|| "auto".to_string());
        let h_tag = height
            .map(|v| format!("{}", ((v.round().max(16.0) as u32 + 1) & !1).max(2)))
            .unwrap_or_else(|| "auto".to_string());
        let prefix = format!("three://{src}#w={w_tag}&h={h_tag}&dur=");
        let suffix = format!("&alpha={}", u8::from(alpha));
        self.videos
            .iter()
            .find(|(k, _)| k.starts_with(&prefix) && k.ends_with(&suffix))
            .map(|(_, v)| v)
            .or_else(|| self.videos.get(src))
    }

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
                let c_start = (series_cursor + layer.start_sec + stagger - layer.overlap_secs)
                    .max(0.0);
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
                collect_image_last_use(children, *timeline, eff_start, eff_end, *child_stagger, out);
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
    /// Skips pre-rendering `<three>` stages to full video (verifying the HTML file
    /// exists instead) so layout checks on 3D scenes complete in milliseconds.
    pub fn load_for_layout_with_base(
        scene: &Scene,
        cache_dir: &Path,
        base_dir: Option<&Path>,
    ) -> Result<Self> {
        Self::load_for_scene_impl(scene, cache_dir, base_dir, None, true)
    }

    /// Load every asset referenced by `scene` with an optional per-video frame cache byte budget.
    pub fn load_for_scene_with_budget(
        scene: &Scene,
        cache_dir: &Path,
        base_dir: Option<&Path>,
        max_video_cache_bytes: Option<usize>,
    ) -> Result<Self> {
        Self::load_for_scene_impl(scene, cache_dir, base_dir, max_video_cache_bytes, false)
    }

    fn load_for_scene_impl(
        scene: &Scene,
        cache_dir: &Path,
        base_dir: Option<&Path>,
        max_video_cache_bytes: Option<usize>,
        skip_three_render: bool,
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
        let mut audio_envelopes = HashMap::new();
        let mut captions = HashMap::new();
        collect_layer_assets(
            &scene.layers,
            &scene.canvas,
            cache_dir,
            base_dir,
            video_cache_bytes,
            skip_three_render,
            &mut images,
            &mut svgs,
            &mut lotties,
            &mut videos,
            &mut audio_envelopes,
            &mut captions,
        )?;

        let mut audio_paths = Vec::with_capacity(scene.audio.len());
        for track in &scene.audio {
            let path = resolve_to_path_with_base(&track.src, cache_dir, base_dir)?;
            audio_paths.push(path);
        }

        #[cfg(feature = "exp-3d")]
        let mesh3d = collect_mesh3d_models(&scene.layers, cache_dir, base_dir)?;
        let scene3d_paths = collect_scene3d_paths(&scene.layers, cache_dir, base_dir)?;

        Ok(Self {
            fonts,
            images,
            svgs,
            lotties,
            videos,
            audio_paths,
            audio_envelopes,
            captions,
            #[cfg(feature = "exp-3d")]
            mesh3d,
            scene3d_paths,
        })
    }

    /// Load assets relative to the working directory, for callers that render
    /// an already-compiled scene without knowing its source path.
    #[cfg_attr(not(any(feature = "server", test)), allow(dead_code))]
    pub fn load_for_scene(scene: &Scene, cache_dir: &Path) -> Result<Self> {
        Self::load_for_scene_with_base(scene, cache_dir, None)
    }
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

/// Parse every `Mesh3d.src` model once, resolving relative paths the same way
/// images/videos do. Errors surface at load time, so a missing or corrupt model
/// fails loudly instead of rendering an empty layer.
#[cfg(feature = "exp-3d")]
fn collect_mesh3d_models(
    layers: &[Layer],
    cache_dir: &Path,
    base_dir: Option<&Path>,
) -> Result<HashMap<String, std::sync::Arc<crate::renderer::mesh3d::Mesh>>> {
    let mut out = HashMap::new();
    collect_mesh3d_models_into(layers, cache_dir, base_dir, &mut out)?;
    Ok(out)
}

#[cfg(feature = "exp-3d")]
fn collect_mesh3d_models_into(
    layers: &[Layer],
    cache_dir: &Path,
    base_dir: Option<&Path>,
    out: &mut HashMap<String, std::sync::Arc<crate::renderer::mesh3d::Mesh>>,
) -> Result<()> {
    for layer in layers {
        match &layer.kind {
            LayerKind::Mesh3d { src: Some(src), .. }
                if !src.trim().is_empty() && !out.contains_key(src) =>
            {
                let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                let bytes = fs::read(&path)
                    .with_context(|| format!("Failed to read 3D model: {}", path.display()))?;
                let base = path.parent();
                let mut mesh =
                    crate::renderer::mesh3d::Mesh::from_gltf_bytes_with_base(&bytes, base)
                        .with_context(|| format!("Failed to parse 3D model: {}", path.display()))?;
                mesh.source_path = Some(path);
                out.insert(src.clone(), std::sync::Arc::new(mesh));
            }
            LayerKind::Mesh3d { .. } => {}
            LayerKind::Container { children, .. } => {
                collect_mesh3d_models_into(children, cache_dir, base_dir, out)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn collect_layer_assets(
    layers: &[Layer],
    canvas: &crate::schema::Canvas,
    cache_dir: &Path,
    base_dir: Option<&Path>,
    video_cache_bytes: usize,
    skip_three_render: bool,
    images: &mut HashMap<String, image::RgbaImage>,
    svgs: &mut HashMap<String, Vec<u8>>,
    lotties: &mut HashMap<String, serde_json::Value>,
    videos: &mut HashMap<String, VideoAsset>,
    audio_envelopes: &mut HashMap<String, Vec<f32>>,
    captions: &mut HashMap<String, Vec<crate::schema::CaptionCue>>,
) -> Result<()> {
    for layer in layers {
        if let Some(ref matte) = layer.matte_layer {
            collect_layer_assets(
                std::slice::from_ref(matte.as_ref()),
                canvas,
                cache_dir,
                base_dir,
                video_cache_bytes,
                skip_three_render,
                images,
                svgs,
                lotties,
                videos,
                audio_envelopes,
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
            LayerKind::Three {
                src,
                width,
                height,
                alpha,
                workers,
                ..
            } => {
                if skip_three_render {
                    let trimmed = src.trim();
                    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                        return Err(anyhow!(
                            "Three.js <three> layer requires a local HTML file, got remote URL: {src}"
                        ));
                    }
                    let _ = resolve_to_path_with_base(trimmed, cache_dir, base_dir)?;
                } else {
                    let key = three_video_store_key(
                        src,
                        layer,
                        canvas.duration_secs,
                        *width,
                        *height,
                        *alpha,
                    );
                    if let std::collections::hash_map::Entry::Vacant(entry) = videos.entry(key) {
                        let asset = load_three_asset(
                            src,
                            layer,
                            canvas,
                            *width,
                            *height,
                            *alpha,
                            *workers,
                            cache_dir,
                            base_dir,
                            video_cache_bytes,
                        )?;
                        entry.insert(asset);
                    }
                }
            }
            LayerKind::Waveform {
                audio_src: Some(src),
                audio_offset_sec,
                ..
            } => {
                if !src.is_empty() && !audio_envelopes.contains_key(src) {
                    let path = resolve_to_path_with_base(src, cache_dir, base_dir)?;
                    let max_dur =
                        (canvas.duration_secs + audio_offset_sec.max(0.0) + 1.0).min(600.0);
                    let pcm = crate::encoder::decode_audio_pcm_mono(&path, 8000, Some(max_dur))?;
                    audio_envelopes.insert(src.clone(), pcm);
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
                    canvas,
                    cache_dir,
                    base_dir,
                    video_cache_bytes,
                    skip_three_render,
                    images,
                    svgs,
                    lotties,
                    videos,
                    audio_envelopes,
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

/// Standard user-level companion runtime directory for prebuilt zero-clone installs
/// (`scripts/render_three.mjs`, `scripts/preview_three.mjs`, `three-kit/`, `assets/starter-mocap/`).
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
        return Some(PathBuf::from(home).join(".local").join("share").join("rustren"));
    }
    None
}

/// Maximum number of parent directories to probe when locating repo-root
/// `scripts/`, `three-kit/`, or `node_modules/` from a nested project folder
/// (e.g. `out/my-project/`).
const MAX_ANCESTOR_LEVELS: usize = 8;

/// Yield `start` followed by up to `max_levels - 1` ancestors.
fn ancestor_dirs(start: &Path, max_levels: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dir = Some(start.to_path_buf());
    for _ in 0..max_levels {
        let Some(current) = dir else { break };
        out.push(current.clone());
        dir = current.parent().map(Path::to_path_buf);
    }
    out
}

fn locate_three_script(
    script_name: &str,
    env_var: &str,
    html_path: &Path,
    base_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var(env_var) {
        let p = PathBuf::from(env_p.trim());
        if p.exists() {
            return Some(p);
        }
    }
    let rel_script = format!("scripts/{script_name}");
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(&rel_script));
        for dir in ancestor_dirs(&cwd, MAX_ANCESTOR_LEVELS) {
            candidates.push(dir.join(&rel_script));
        }
    }
    if let Some(dir) = base_dir {
        candidates.push(dir.join(&rel_script));
        for ancestor in ancestor_dirs(dir, MAX_ANCESTOR_LEVELS) {
            candidates.push(ancestor.join(&rel_script));
        }
    }
    if let Some(share) = rustren_share_dir() {
        candidates.push(share.join(&rel_script));
        candidates.push(share.join(script_name));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join(&rel_script));
        candidates.push(dir.join("share").join(&rel_script));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join(&rel_script));
            candidates.push(parent.join("share").join("rustren").join(&rel_script));
            if let Some(gp) = parent.parent() {
                candidates.push(gp.join(&rel_script));
            }
        }
    }
    if let Some(dir) = html_path.parent() {
        candidates.push(dir.join(script_name));
        for ancestor in ancestor_dirs(dir, MAX_ANCESTOR_LEVELS) {
            candidates.push(ancestor.join(&rel_script));
        }
    }
    if let Some(dir) = base_dir {
        candidates.push(dir.join(script_name));
        for ancestor in ancestor_dirs(dir, MAX_ANCESTOR_LEVELS) {
            candidates.push(ancestor.join(&rel_script));
        }
    }
    candidates.into_iter().find(|p| p.exists())
}

fn locate_render_three_script(html_path: &Path, base_dir: Option<&Path>) -> Option<PathBuf> {
    locate_three_script("render_three.mjs", "RUSTREN_THREE_SCRIPT", html_path, base_dir)
}

/// Locate `scripts/preview_three.mjs` for fast Three.js keyframe snapshots (CLI & MCP).
pub fn locate_preview_three_script(html_path: &Path, base_dir: Option<&Path>) -> Option<PathBuf> {
    locate_three_script(
        "preview_three.mjs",
        "RUSTREN_THREE_PREVIEW_SCRIPT",
        html_path,
        base_dir,
    )
}

/// Collect shared `node_modules` roots so Three.js stages work from any folder without duplication.
pub fn collect_three_node_paths(
    html_path: &Path,
    script: &Path,
    base_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut node_paths: Vec<PathBuf> = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if p.exists() && !node_paths.contains(&p) {
            node_paths.push(p);
        }
    };
    if let Some(dir) = html_path.parent() {
        push_unique(dir.join("node_modules"));
        for ancestor in ancestor_dirs(dir, MAX_ANCESTOR_LEVELS) {
            push_unique(ancestor.join("node_modules"));
        }
    }
    if let Some(dir) = base_dir {
        push_unique(dir.join("node_modules"));
        for ancestor in ancestor_dirs(dir, MAX_ANCESTOR_LEVELS) {
            push_unique(ancestor.join("node_modules"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for rel in ["node_modules", "out/three-test/node_modules"] {
            push_unique(cwd.join(rel));
        }
        for ancestor in ancestor_dirs(&cwd, MAX_ANCESTOR_LEVELS) {
            push_unique(ancestor.join("node_modules"));
        }
    }
    if let Some(share) = rustren_share_dir() {
        push_unique(share.join("node_modules"));
    }
    if let Some(script_dir) = script.parent() {
        for ancestor in ancestor_dirs(script_dir, MAX_ANCESTOR_LEVELS) {
            push_unique(ancestor.join("node_modules"));
        }
    }
    if let Some(script_parent) = script.parent().and_then(|p| p.parent()) {
        push_unique(script_parent.join("out/three-test/node_modules"));
    }
    if let Ok(existing) = std::env::var("NODE_PATH") {
        for part in std::env::split_paths(&existing) {
            push_unique(part);
        }
    }
    node_paths
}

/// Composite lookup key for `<three>` entries inside `AssetStore.videos`.
/// Distinguishes multiple `<three>` layers referencing the same `stage.html`
/// with different dimensions, duration, or alpha mode without requiring callers
/// to thread canvas dimensions through offscreen container renders.
pub fn three_video_store_key(
    src: &str,
    layer: &Layer,
    scene_duration: f32,
    width: Option<f32>,
    height: Option<f32>,
    alpha: bool,
) -> String {
    let w_tag = width
        .map(|v| format!("{}", ((v.round().max(16.0) as u32 + 1) & !1).max(2)))
        .unwrap_or_else(|| "auto".to_string());
    let h_tag = height
        .map(|v| format!("{}", ((v.round().max(16.0) as u32 + 1) & !1).max(2)))
        .unwrap_or_else(|| "auto".to_string());
    let dur = layer
        .duration_secs
        .or_else(|| layer.end_sec.map(|e| (e - layer.start_sec).max(0.1)))
        .unwrap_or_else(|| (scene_duration - layer.start_sec).max(0.1));
    format!(
        "three://{src}#w={w_tag}&h={h_tag}&dur={dur:.3}&alpha={}",
        u8::from(alpha)
    )
}

fn is_three_sidecar_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "js" | "mjs"
            | "cjs"
            | "css"
            | "json"
            | "glb"
            | "gltf"
            | "bin"
            | "vrm"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "svg"
            | "hdr"
            | "exr"
            | "ktx2"
            | "glsl"
            | "wgsl"
            | "vert"
            | "frag"
            | "wasm"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
    )
}

fn collect_three_sidecars(
    root: &Path,
    html_canon: Option<&Path>,
    dir: &Path,
    depth: usize,
    out: &mut Vec<(String, PathBuf)>,
) {
    const MAX_DEPTH: usize = 4;
    const MAX_FILES: usize = 512;
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            break;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.')
            || name_str == "node_modules"
            || name_str == "target"
            || name_str.starts_with("_three_seg_")
            || name_str.starts_with("_three_concat_")
        {
            continue;
        }
        let path = entry.path();
        let Ok(sym_meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if sym_meta.file_type().is_symlink() {
            // Never recurse into symlinked directories (e.g. shared node_modules);
            // allow hashing symlinked regular asset files cleanly.
            if !fs::metadata(&path).is_ok_and(|m| m.is_file()) {
                continue;
            }
        } else if sym_meta.is_dir() {
            collect_three_sidecars(root, html_canon, &path, depth + 1, out);
            continue;
        } else if !sym_meta.is_file() {
            continue;
        }

        if let Some(hc) = html_canon
            && fs::canonicalize(&path).ok().as_deref() == Some(hc)
        {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !is_three_sidecar_ext(ext) {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        out.push((rel, path));
    }
}

/// Content-addressed SHA-256 hash for `<three>` cache invalidation.
/// Covers `stage.html`, render parameters, `render_three.mjs` bytes, optional
/// render flags, and all local 3D/ESM/asset sidecars in `stage.html`'s directory
/// (while ignoring sibling `.html` files like `scene.html` and rendered media).
#[allow(clippy::too_many_arguments)]
pub fn compute_three_cache_hash(
    html_path: &Path,
    script_path: Option<&Path>,
    w: u32,
    h: u32,
    fps: u32,
    dur_tag: &str,
    alpha: bool,
    extra_flags: &[(&str, &str)],
) -> Result<String> {
    const MAX_FULL_HASH_BYTES: u64 = 20 * 1024 * 1024;
    let html_bytes = fs::read(html_path)
        .with_context(|| format!("Failed to read Three.js stage HTML: {}", html_path.display()))?;

    let mut hasher = Sha256::new();
    hasher.update(b"rustren-three-v2\0");
    hasher.update(html_bytes.len().to_le_bytes());
    hasher.update(&html_bytes);
    hasher.update(w.to_le_bytes());
    hasher.update(h.to_le_bytes());
    hasher.update(fps.to_le_bytes());
    hasher.update(dur_tag.as_bytes());
    hasher.update([u8::from(alpha)]);

    if let Some(sp) = script_path
        && let Ok(script_bytes) = fs::read(sp)
    {
        hasher.update(b"\0script\0");
        hasher.update(script_bytes.len().to_le_bytes());
        hasher.update(&script_bytes);

        // If stage.html imports shared `three-kit/`, also hash shared toolkit files
        // so upgrades to director.mjs or blocks automatically invalidate cache.
        if html_bytes.windows(10).any(|w| w == b"three-kit/")
            && let Some(kit_dir) = sp.parent().and_then(|p| p.parent()).map(|r| r.join("three-kit"))
            && kit_dir.is_dir()
        {
            let mut kit_files = Vec::new();
            collect_three_sidecars(&kit_dir, None, &kit_dir, 0, &mut kit_files);
            kit_files.sort_by(|a, b| a.0.cmp(&b.0));
            for (rel, path) in kit_files {
                if let Ok(bytes) = fs::read(&path) {
                    hasher.update(b"\0kit\0");
                    hasher.update(rel.as_bytes());
                    hasher.update(b"\0");
                    hasher.update(bytes.len().to_le_bytes());
                    hasher.update(&bytes);
                }
            }
        }
    }

    for (k, v) in extra_flags {
        hasher.update(b"\0flag\0");
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
    }

    if let Some(stage_dir) = html_path.parent() {
        let html_canon = fs::canonicalize(html_path).ok();
        let mut sidecars = Vec::new();
        collect_three_sidecars(stage_dir, html_canon.as_deref(), stage_dir, 0, &mut sidecars);
        sidecars.sort_by(|a, b| a.0.cmp(&b.0));
        for (rel, path) in sidecars {
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            hasher.update(b"\0dep\0");
            hasher.update(rel.as_bytes());
            hasher.update(b"\0");
            hasher.update(meta.len().to_le_bytes());
            if meta.len() <= MAX_FULL_HASH_BYTES {
                if let Ok(bytes) = fs::read(&path) {
                    hasher.update(&bytes);
                }
            } else {
                use std::io::{Read, Seek, SeekFrom};
                if let Ok(mut f) = fs::File::open(&path) {
                    let mut buf = vec![0u8; 65536];
                    if let Ok(n) = f.read(&mut buf) {
                        hasher.update(&buf[..n]);
                    }
                    if f.seek(SeekFrom::End(-65536)).is_ok()
                        && let Ok(n) = f.read(&mut buf)
                    {
                        hasher.update(&buf[..n]);
                    }
                }
                if let Ok(mtime) = meta.modified()
                    && let Ok(d) = mtime.duration_since(std::time::UNIX_EPOCH)
                {
                    hasher.update(d.as_nanos().to_le_bytes());
                }
            }
        }
    }

    let digest = hasher.finalize();
    Ok(digest.iter().take(8).map(|b| format!("{b:02x}")).collect())
}

#[allow(clippy::too_many_arguments)]
fn load_three_asset(
    src: &str,
    layer: &Layer,
    canvas: &crate::schema::Canvas,
    width: Option<f32>,
    height: Option<f32>,
    alpha: bool,
    workers: Option<u32>,
    cache_dir: &Path,
    base_dir: Option<&Path>,
    video_cache_bytes: usize,
) -> Result<VideoAsset> {
    let trimmed = src.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Err(anyhow!(
            "Three.js <three> layer requires a local HTML file, got remote URL: {src}"
        ));
    }
    let html_path = resolve_to_path_with_base(trimmed, cache_dir, base_dir)?;
    let script_opt = locate_render_three_script(&html_path, base_dir);

    let w = ((width.map(|v| v.round().max(16.0) as u32).unwrap_or(canvas.width) + 1) & !1).max(2);
    let h = ((height.map(|v| v.round().max(16.0) as u32).unwrap_or(canvas.height) + 1) & !1).max(2);
    let fps = canvas.fps.max(1);
    let dur = layer
        .duration_secs
        .or_else(|| layer.end_sec.map(|e| (e - layer.start_sec).max(0.1)))
        .unwrap_or_else(|| (canvas.duration_secs - layer.start_sec).max(0.1));
    let dur_tag = format!("{dur:.3}");

    let env_backend = std::env::var("RUSTREN_THREE_BACKEND")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_chrome = std::env::var("RUSTREN_THREE_CHROME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_timeout = std::env::var("RUSTREN_THREE_TIMEOUT_MS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_crf = std::env::var("RUSTREN_THREE_CRF")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_png = std::env::var("RUSTREN_THREE_PNG")
        .ok()
        .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"));
    let env_allow_net = std::env::var("RUSTREN_THREE_ALLOW_NETWORK")
        .ok()
        .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"));

    let mut extra_flags: Vec<(&str, &str)> = Vec::new();
    if let Some(ref b) = env_backend {
        extra_flags.push(("backend", b.as_str()));
    }
    if let Some(ref c) = env_crf {
        extra_flags.push(("crf", c.as_str()));
    }
    if env_png {
        extra_flags.push(("png", "1"));
    }

    let hex = compute_three_cache_hash(
        &html_path,
        script_opt.as_deref(),
        w,
        h,
        fps,
        &dur_tag,
        alpha,
        &extra_flags,
    )?;
    let ext = if alpha { "webm" } else { "mp4" };

    fs::create_dir_all(cache_dir)?;
    let cached_path = cache_dir.join(format!("three_{hex}.{ext}"));
    if !cached_path.exists() || fs::metadata(&cached_path).map(|m| m.len()).unwrap_or(0) == 0 {
        let script = script_opt.ok_or_else(|| {
            anyhow!(
                "Could not locate scripts/render_three.mjs for <three src=\"{src}\">. \
                 Set RUSTREN_THREE_SCRIPT or run from a directory containing scripts/render_three.mjs."
            )
        })?;
        let tmp_path = cache_dir.join(format!(".tmp_three_{}_{}.{ext}", std::process::id(), hex));
        let worker_count = workers.unwrap_or(2).clamp(1, 8);
        let node_paths = collect_three_node_paths(&html_path, &script, base_dir);

        let mut cmd = Command::new("node");
        cmd.arg(&script)
            .arg("--html")
            .arg(&html_path)
            .arg("--out")
            .arg(&tmp_path)
            .args([
                "--width",
                &w.to_string(),
                "--height",
                &h.to_string(),
                "--fps",
                &fps.to_string(),
                "--duration",
                &dur_tag,
                "--workers",
                &worker_count.to_string(),
            ]);
        if alpha {
            cmd.arg("--alpha");
        }
        if env_png {
            cmd.arg("--png");
        }
        if env_allow_net {
            cmd.arg("--allow-network");
        }
        if let Some(ref backend) = env_backend {
            cmd.args(["--backend", backend]);
        }
        if let Some(ref chrome) = env_chrome {
            cmd.args(["--chrome", chrome]);
        }
        if let Some(ref timeout) = env_timeout {
            cmd.args(["--ready-timeout", timeout]);
        }
        if let Some(ref crf) = env_crf {
            cmd.args(["--crf", crf]);
        }
        for nm in &node_paths {
            cmd.arg("--node-modules").arg(nm);
        }
        if !node_paths.is_empty() {
            let joined = std::env::join_paths(&node_paths).unwrap_or_default();
            cmd.env("NODE_PATH", joined);
        }

        let out = cmd
            .output()
            .with_context(|| format!("Failed to invoke node {}", script.display()))?;
        if !out.status.success() {
            let _ = fs::remove_file(&tmp_path);
            let stderr_s = String::from_utf8_lossy(&out.stderr);
            let stdout_s = String::from_utf8_lossy(&out.stdout);
            let stdout_tail = if stdout_s.trim().is_empty() {
                String::new()
            } else {
                let tail: String = stdout_s
                    .lines()
                    .rev()
                    .take(12)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                format!("\n--- stdout tail ---\n{tail}")
            };
            return Err(anyhow!(
                "Three.js stage render failed for {}:\n{}{}",
                html_path.display(),
                stderr_s,
                stdout_tail
            ));
        }
        fs::rename(&tmp_path, &cached_path).with_context(|| {
            format!(
                "Failed to commit cached Three.js render to {}",
                cached_path.display()
            )
        })?;
    }

    load_video_asset(&cached_path, video_cache_bytes)
}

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
                    .or_else(|| st["avg_frame_rate"].as_str().and_then(parse_fps_rational_opt))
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

#[cfg(test)]
mod three_script_lookup_tests {
    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rustren_assets_{tag}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn locate_three_script_walks_up_ancestors_from_nested_project() {
        let root = unique_temp_dir("ancestor");
        let nested = root.join("out").join("my-project");
        fs::create_dir_all(&nested).unwrap();
        let scripts = root.join("scripts");
        fs::create_dir_all(&scripts).unwrap();
        let script_name = format!("ancestor_probe_{}.mjs", std::process::id());
        let script_path = scripts.join(&script_name);
        fs::write(&script_path, "// probe\n").unwrap();
        let html_path = nested.join("stage.html");
        fs::write(&html_path, "<html></html>").unwrap();
        let env_var = format!("RUSTREN_TEST_ANCESTOR_{}", std::process::id());

        let found = locate_three_script(&script_name, &env_var, &html_path, Some(&nested));
        assert_eq!(found, Some(script_path));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_three_node_paths_walks_up_ancestors_from_nested_project() {
        let root = unique_temp_dir("node_paths");
        let nested = root.join("out").join("my-project");
        fs::create_dir_all(&nested).unwrap();
        let shared_modules = root.join("node_modules");
        fs::create_dir_all(&shared_modules).unwrap();
        let html_path = nested.join("stage.html");
        fs::write(&html_path, "<html></html>").unwrap();
        let fake_script = nested.join("scripts").join("preview_three.mjs");
        fs::create_dir_all(fake_script.parent().unwrap()).unwrap();
        fs::write(&fake_script, "// fake\n").unwrap();

        let paths = collect_three_node_paths(&html_path, &fake_script, Some(&nested));
        assert!(
            paths.contains(&shared_modules),
            "expected ancestor node_modules {shared_modules:?} in {paths:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
