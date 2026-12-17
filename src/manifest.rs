use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use crate::schema::{AudioMasteringSpec, AudioTrack, Layer, LayerKind, Scene};
use crate::{capabilities, compilers, encoder, lint};

const VALID_XFADE_TRANSITIONS: &[&str] = &[
    "cut",
    "fade",
    "fadeblack",
    "fadewhite",
    "dissolve",
    "wipeleft",
    "wiperight",
    "wipeup",
    "wipedown",
    "slideleft",
    "slideright",
    "slideup",
    "slidedown",
    "smoothleft",
    "smoothright",
    "circleopen",
    "circleclose",
    "radial",
    "pixelize",
];

fn default_manifest_version() -> String {
    "1.0".to_string()
}

fn default_transition_kind() -> String {
    "fade".to_string()
}

fn default_transition_duration() -> f32 {
    0.5
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[allow(dead_code)]
    #[serde(default = "default_manifest_version")]
    pub manifest_version: String,
    #[serde(default)]
    pub segments: Vec<ManifestSegment>,
    #[serde(default)]
    pub audio: Vec<AudioTrack>,
    #[serde(default)]
    pub audio_mastering: Option<AudioMasteringSpec>,
    #[serde(default)]
    pub composition: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestSegment {
    #[serde(default)]
    pub id: Option<String>,
    pub src: String,
    #[serde(default)]
    pub composition: Option<String>,
    #[serde(default)]
    pub transition: Option<SegmentTransition>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentTransition {
    #[serde(default = "default_transition_kind")]
    pub kind: String,
    #[serde(default = "default_transition_duration")]
    pub duration_secs: f32,
}

#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub cache_dir: PathBuf,
    pub crf: u8,
    pub preset: String,
    pub draft: bool,
    pub no_cache: bool,
    pub composition: Option<String>,
    pub max_video_cache_bytes: Option<usize>,
    pub quiet_stdout: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SegmentBuildResult {
    pub index: usize,
    pub id: String,
    pub src: String,
    pub cache_key: String,
    pub cached: bool,
    pub duration_secs: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub has_audio: bool,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct BuildReport {
    pub ok: bool,
    pub output: PathBuf,
    pub segments_total: usize,
    pub segments_cached: usize,
    pub segments_rendered: usize,
    pub total_duration_secs: f32,
    pub elapsed_secs: f32,
    pub segments: Vec<SegmentBuildResult>,
}

fn collect_local_refs_from_layer(layer: &Layer, out: &mut BTreeSet<String>) {
    match &layer.kind {
        LayerKind::Image { src, .. }
        | LayerKind::Video { src, .. }
        | LayerKind::Three { src, .. }
        | LayerKind::Scene3d { src, .. }
        | LayerKind::Lottie { src, .. } => {
            if !src.is_empty() && !src.starts_with("http://") && !src.starts_with("https://") {
                out.insert(src.clone());
            }
        }
        LayerKind::Svg { src, .. } => {
            let trimmed = src.trim();
            if !trimmed.is_empty()
                && !trimmed.starts_with('<')
                && !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
            {
                out.insert(src.clone());
            }
        }
        LayerKind::Waveform {
            audio_src: Some(src),
            ..
        }
        | LayerKind::Caption { src: Some(src), .. } => {
            if !src.is_empty() && !src.starts_with("http://") && !src.starts_with("https://") {
                out.insert(src.clone());
            }
        }
        LayerKind::Container { children, .. } => {
            for child in children {
                collect_local_refs_from_layer(child, out);
            }
        }
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { src, texture, .. } => {
            if let Some(s) = src
                && !s.is_empty()
                && !s.starts_with("http://")
                && !s.starts_with("https://")
            {
                out.insert(s.clone());
            }
            if let Some(t) = texture
                && !t.is_empty()
                && !t.starts_with("http://")
                && !t.starts_with("https://")
            {
                out.insert(t.clone());
            }
        }
        _ => {}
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
        if !extra.is_empty() && !extra.starts_with("http://") && !extra.starts_with("https://") {
            out.insert(extra.to_string());
        }
    }
    if let Some(matte) = &layer.matte_layer {
        collect_local_refs_from_layer(matte, out);
    }
}

fn resolve_local_path(src: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(src);
    if p.is_absolute() {
        return p.exists().then(|| p.to_path_buf());
    }
    if let Some(base) = base_dir {
        let joined = base.join(p);
        if joined.exists() {
            return Some(joined);
        }
    }
    p.exists().then(|| p.to_path_buf())
}

/// Compute a deterministic content-addressed SHA-256 cache key for a compiled segment
/// covering rustren version, encoding params, canonical scene JSON, and referenced local assets.
pub fn compute_segment_cache_key(
    scene: &Scene,
    scene_raw_bytes: Option<&[u8]>,
    base_dir: Option<&Path>,
    composition: Option<&str>,
    crf: u8,
    preset: &str,
    draft: bool,
) -> Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(b"rustren-segment-v2:");
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    hasher.update(
        format!(
            "|comp={}|crf={crf}|preset={preset}|draft={draft}|w={}|h={}|fps={}|dur={:.4}|",
            composition.unwrap_or(""),
            scene.canvas.width,
            scene.canvas.height,
            scene.canvas.fps,
            scene.canvas.duration_secs
        )
        .as_bytes(),
    );

    if let Some(raw) = scene_raw_bytes {
        hasher.update((raw.len() as u64).to_le_bytes());
        hasher.update(raw);
    } else {
        let layers_repr = format!("{:?}|{:?}|{:?}", scene.canvas, scene.audio, scene.layers);
        hasher.update((layers_repr.len() as u64).to_le_bytes());
        hasher.update(layers_repr.as_bytes());
    }

    let mut refs = BTreeSet::new();
    for f in &scene.fonts {
        if !f.starts_with("http://") && !f.starts_with("https://") {
            refs.insert(f.clone());
        }
    }
    for a in &scene.audio {
        if !a.src.starts_with("http://") && !a.src.starts_with("https://") {
            refs.insert(a.src.clone());
        }
    }
    for layer in &scene.layers {
        collect_local_refs_from_layer(layer, &mut refs);
    }

    for r in refs {
        hasher.update(b"|asset:");
        hasher.update(r.as_bytes());
        hasher.update(b"=");
        if let Some(path) = resolve_local_path(&r, base_dir) {
            let mut file = fs::File::open(&path).with_context(|| {
                format!("Failed to open local asset for hashing: {}", path.display())
            })?;
            let mut asset_hasher = Sha256::new();
            std::io::copy(&mut file, &mut asset_hasher)
                .with_context(|| format!("Failed to hash local asset: {}", path.display()))?;
            hasher.update(asset_hasher.finalize());
        } else {
            hasher.update(b"missing");
        }
    }

    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn scene_has_audio(scene: &Scene) -> bool {
    if !scene.audio.is_empty() {
        return true;
    }
    fn layer_has_audio(l: &Layer) -> bool {
        match &l.kind {
            LayerKind::Video { muted, volume, .. } => !*muted && *volume > 0.0,
            LayerKind::Container { children, .. } => children.iter().any(layer_has_audio),
            _ => false,
        }
    }
    scene.layers.iter().any(layer_has_audio)
}

fn escape_concat_path(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    abs.to_string_lossy().replace('\'', "'\\''")
}

fn probe_has_audio_stream(mp4: &Path) -> bool {
    Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(mp4)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
        .unwrap_or(false)
}

/// A temporary artifact removed on drop, so early returns cannot leak partial
/// files and concurrent builds in one process cannot share a name.
struct TempPath(PathBuf);

impl TempPath {
    fn new(work_dir: &Path, stem: &str, ext: &str) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Self(work_dir.join(format!("{stem}_{}_{id}.{ext}", std::process::id())))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn concat_stream_copy(
    segments: &[SegmentBuildResult],
    output: &Path,
    work_dir: &Path,
) -> Result<()> {
    let list_path = TempPath::new(work_dir, "concat", "txt");
    let mut content = String::new();
    for seg in segments {
        content.push_str(&format!("file '{}'\n", escape_concat_path(&seg.path)));
    }
    fs::write(list_path.path(), content).with_context(|| {
        format!(
            "Failed to write concat list: {}",
            list_path.path().display()
        )
    })?;

    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
        ])
        .arg(list_path.path())
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(output)
        .status()
        .context("Failed to spawn ffmpeg concat")?;
    if !status.success() {
        return Err(anyhow!(
            "ffmpeg concat stream-copy failed with status {status}"
        ));
    }
    Ok(())
}

/// Build the per-track filter chain for a manifest-level audio track.
fn global_audio_chain(track: &AudioTrack, input_idx: usize) -> (String, String) {
    let mut chain = Vec::new();
    let trim_start = track.trim_start_sec.unwrap_or(0.0);
    if trim_start > 0.0 || track.trim_end_sec.is_some() {
        let mut trim = format!("atrim=start={:.4}", trim_start.max(0.0));
        if let Some(te) = track.trim_end_sec {
            trim.push_str(&format!(":end={:.4}", te.max(trim_start)));
        }
        chain.push(trim);
        chain.push("asetpts=PTS-STARTPTS".to_string());
    }
    if (track.volume - 1.0).abs() > 1e-4 {
        chain.push(format!("volume={:.4}", track.volume.max(0.0)));
    }
    if track.fade_in_secs > 0.0 {
        chain.push(format!("afade=t=in:st=0:d={:.4}", track.fade_in_secs));
    }
    if track.start_sec > 0.0 {
        let ms = (track.start_sec * 1000.0).round() as u64;
        chain.push(format!("adelay={ms}|{ms}"));
    }
    chain.push("aformat=sample_fmts=fltp:sample_rates=44100:channel_layouts=stereo".to_string());
    (chain.join(","), format!("gaud{input_idx}copy"))
}

/// Concatenate cut-only segments with a stream copy, then mux a manifest-level
/// audio bed over them. Avoids a second full video encode (and its generation
/// loss) when the only work left is audio.
fn concat_copy_with_audio(
    segments: &[SegmentBuildResult],
    global_audio: &[AudioTrack],
    audio_mastering: Option<&AudioMasteringSpec>,
    manifest_base: Option<&Path>,
    output: &Path,
    work_dir: &Path,
) -> Result<f32> {
    let total_duration: f32 = segments.iter().map(|r| r.duration_secs).sum();
    let video_tmp = TempPath::new(work_dir, "assembly_video", "mp4");
    let audio_tmp = TempPath::new(work_dir, "assembly_audio", "m4a");

    // A single segment can be muxed directly; concatenating it first would only
    // remux the same file into a temporary copy.
    let video_input = if segments.len() == 1 {
        segments[0].path.clone()
    } else {
        concat_stream_copy(segments, video_tmp.path(), work_dir)?;
        video_tmp.path().to_path_buf()
    };

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);
    for track in global_audio {
        let resolved = resolve_local_path(&track.src, manifest_base)
            .unwrap_or_else(|| PathBuf::from(&track.src));
        if !resolved.exists() {
            return Err(anyhow!(
                "Manifest global audio file not found: {} (src: {:?})",
                resolved.display(),
                track.src
            ));
        }
        cmd.arg("-i").arg(&resolved);
    }

    let mut filters = Vec::new();
    let mut mix_labels = Vec::new();
    for (idx, track) in global_audio.iter().enumerate() {
        let (chain, label) = global_audio_chain(track, idx);
        filters.push(format!("[{idx}:a]{chain}[{label}]"));
        mix_labels.push(format!("[{label}]"));
    }
    let mut final_a = if mix_labels.len() == 1 {
        let single = mix_labels[0].trim_matches(&['[', ']'][..]).to_string();
        filters.push(format!(
            "[{single}]atrim=duration={:.4},asetpts=PTS-STARTPTS[aout]",
            total_duration.max(0.01)
        ));
        "aout".to_string()
    } else {
        let mix_count = mix_labels.len();
        filters.push(format!(
            "{}amix=inputs={mix_count}:duration=longest:normalize=0,atrim=duration={:.4}[aout]",
            mix_labels.join(""),
            total_duration.max(0.01)
        ));
        "aout".to_string()
    };
    if let Some(m) = audio_mastering {
        filters.push(format!(
            "[{final_a}]loudnorm=I={:.1}:TP={:.1}:LRA={:.1}[aout_master]",
            m.loudnorm_lufs.clamp(-70.0, -5.0),
            m.true_peak_db.clamp(-9.0, 0.0),
            m.lra.clamp(1.0, 20.0)
        ));
        final_a = "aout_master".to_string();
    }

    cmd.args(["-filter_complex", &filters.join(";")]);
    cmd.args(["-map", &format!("[{final_a}]")]);
    cmd.args(["-c:a", "aac", "-b:a", "192k"]);
    cmd.arg(audio_tmp.path());

    let status = cmd
        .status()
        .context("Failed to spawn ffmpeg for global audio mix")?;
    if !status.success() {
        return Err(anyhow!(
            "ffmpeg global audio mix failed with status {status}"
        ));
    }

    let mut mux = Command::new("ffmpeg");
    mux.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(&video_input)
        .arg("-i")
        .arg(audio_tmp.path())
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "copy",
            "-c:a",
            "copy",
            "-movflags",
            "+faststart",
        ])
        .arg(output);
    let status = mux
        .status()
        .context("Failed to spawn ffmpeg for audio mux")?;
    if !status.success() {
        return Err(anyhow!("ffmpeg audio mux failed with status {status}"));
    }
    Ok(total_duration)
}

fn concat_with_transitions_or_audio(
    segments: &[SegmentBuildResult],
    manifest_segments: &[ManifestSegment],
    global_audio: &[AudioTrack],
    audio_mastering: Option<&AudioMasteringSpec>,
    manifest_base: Option<&Path>,
    output: &Path,
    crf: u8,
    preset: &str,
) -> Result<f32> {
    if !encoder::VALID_X264_PRESETS.contains(&preset) {
        return Err(anyhow!(
            "Invalid x264 preset '{preset}': expected one of {:?}",
            encoder::VALID_X264_PRESETS
        ));
    }
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"]);

    for seg in segments {
        cmd.arg("-i").arg(&seg.path);
    }

    let mut global_audio_inputs = Vec::new();
    for track in global_audio {
        let resolved = resolve_local_path(&track.src, manifest_base)
            .unwrap_or_else(|| PathBuf::from(&track.src));
        if !resolved.exists() {
            return Err(anyhow!(
                "Manifest global audio file not found: {} (src: {:?})",
                resolved.display(),
                track.src
            ));
        }
        cmd.arg("-i").arg(&resolved);
        global_audio_inputs.push(track);
    }

    let n = segments.len();
    let target_w = segments[0].width;
    let target_h = segments[0].height;
    let target_fps = segments[0].fps;
    let mut filters = Vec::new();

    // Normalize video streams to uniform resolution, fps, sar, and timebase
    for i in 0..n {
        filters.push(format!(
            "[{i}:v]scale={target_w}:{target_h}:force_original_aspect_ratio=decrease,pad={target_w}:{target_h}:(ow-iw)/2:(oh-ih)/2,fps={target_fps},format=yuv420p,setsar=1[vnorm{i}]"
        ));
    }

    // Chain xfade (or hard cut via xfade duration=0 / concat)
    let mut cur_v = "vnorm0".to_string();
    let mut cur_dur = segments[0].duration_secs;
    let mut any_seg_audio = false;
    let seg_has_audio: Vec<bool> = segments
        .iter()
        .map(|s| {
            let a = s.has_audio || probe_has_audio_stream(&s.path);
            if a {
                any_seg_audio = true;
            }
            a
        })
        .collect();

    if any_seg_audio {
        for (i, has_a) in seg_has_audio.iter().enumerate() {
            if *has_a {
                filters.push(format!(
                    "[{i}:a]aformat=sample_fmts=fltp:sample_rates=44100:channel_layouts=stereo[anorm{i}]"
                ));
            } else {
                filters.push(format!(
                    "anullsrc=r=44100:cl=stereo,atrim=duration={:.4}[anorm{i}]",
                    segments[i].duration_secs.max(0.01)
                ));
            }
        }
    }

    let mut cur_a = if any_seg_audio {
        Some("anorm0".to_string())
    } else {
        None
    };

    for i in 1..n {
        let tr = manifest_segments[i].transition.as_ref();
        let (kind, dur) = match tr {
            Some(t) => {
                if !VALID_XFADE_TRANSITIONS.contains(&t.kind.as_str()) {
                    return Err(anyhow!(
                        "Unsupported manifest transition kind '{}' on segment {}; expected one of {:?}",
                        t.kind,
                        i,
                        VALID_XFADE_TRANSITIONS
                    ));
                }
                if t.kind != "cut" && t.duration_secs > 0.0 {
                    let max_d = (cur_dur.min(segments[i].duration_secs) - 0.05).max(0.0);
                    (t.kind.as_str(), t.duration_secs.min(max_d))
                } else {
                    ("fade", 0.0)
                }
            }
            None => ("fade", 0.0),
        };
        let next_v = format!("vxf{i}");
        if dur > 0.0 {
            let offset = (cur_dur - dur).max(0.0);
            filters.push(format!(
                "[{cur_v}][vnorm{i}]xfade=transition={kind}:duration={dur:.4}:offset={offset:.4}[{next_v}]"
            ));
            if let Some(ca) = &cur_a {
                let next_a = format!("axf{i}");
                filters.push(format!(
                    "[{ca}][anorm{i}]acrossfade=d={dur:.4}:c1=tri:c2=tri[{next_a}]"
                ));
                cur_a = Some(next_a);
            }
            cur_dur = offset + segments[i].duration_secs;
        } else {
            filters.push(format!("[{cur_v}][vnorm{i}]concat=n=2:v=1:a=0[{next_v}]"));
            if let Some(ca) = &cur_a {
                let next_a = format!("axf{i}");
                filters.push(format!("[{ca}][anorm{i}]concat=n=2:v=0:a=1[{next_a}]"));
                cur_a = Some(next_a);
            }
            cur_dur += segments[i].duration_secs;
        }
        cur_v = next_v;
    }

    // Mix optional global audio tracks over the concatenated timeline
    let mut final_a = cur_a.clone();
    if !global_audio_inputs.is_empty() {
        let mut mix_labels = Vec::new();
        if let Some(ca) = cur_a {
            mix_labels.push(format!("[{ca}]"));
        }
        for (idx, track) in global_audio_inputs.iter().enumerate() {
            let input_idx = n + idx;
            let (chain, label) = global_audio_chain(track, input_idx);
            filters.push(format!("[{input_idx}:a]{chain}[{label}]"));
            mix_labels.push(format!("[{label}]"));
        }
        if mix_labels.len() == 1 {
            let single = mix_labels[0].trim_matches(&['[', ']'][..]);
            filters.push(format!(
                "[{single}]atrim=duration={:.4},asetpts=PTS-STARTPTS[aout_pre]",
                cur_dur.max(0.01)
            ));
            final_a = Some("aout_pre".to_string());
        } else {
            let mix_count = mix_labels.len();
            filters.push(format!(
                "{}amix=inputs={mix_count}:duration=longest:normalize=0,atrim=duration={:.4}[aout_pre]",
                mix_labels.join(""),
                cur_dur.max(0.01)
            ));
            final_a = Some("aout_pre".to_string());
        }
    }

    if let (Some(fa), Some(m)) = (&final_a, audio_mastering) {
        filters.push(format!(
            "[{fa}]loudnorm=I={:.1}:TP={:.1}:LRA={:.1}[aout_master]",
            m.loudnorm_lufs.clamp(-70.0, -5.0),
            m.true_peak_db.clamp(-9.0, 0.0),
            m.lra.clamp(1.0, 20.0)
        ));
        final_a = Some("aout_master".to_string());
    }

    cmd.args(["-filter_complex", &filters.join(";")]);
    cmd.args(["-map", &format!("[{cur_v}]")]);
    if let Some(fa) = &final_a {
        cmd.args(["-map", &format!("[{fa}]")]);
        cmd.args(["-c:a", "aac", "-b:a", "192k"]);
    }
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        preset,
        "-crf",
        &crf.to_string(),
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
    ]);
    cmd.arg(output);

    let status = cmd
        .status()
        .context("Failed to spawn ffmpeg for manifest assembly")?;
    if !status.success() {
        return Err(anyhow!(
            "ffmpeg manifest assembly failed with status {status}"
        ));
    }
    Ok(cur_dur)
}

/// Render all segments in a manifest JSON (with content-addressed segment caching)
/// and assemble them into a single MP4 output.
pub fn build_manifest(
    manifest_path: &Path,
    output: &Path,
    opts: &BuildOptions,
) -> Result<BuildReport> {
    let start_time = Instant::now();
    let raw = fs::read_to_string(manifest_path)
        .with_context(|| format!("Failed to read manifest: {}", manifest_path.display()))?;
    let manifest: Manifest = serde_json::from_str(&raw)
        .with_context(|| format!("Invalid manifest JSON: {}", manifest_path.display()))?;

    if manifest.segments.is_empty() {
        return Err(anyhow!("Manifest has no segments"));
    }

    let manifest_dir = manifest_path.parent();
    let seg_cache_dir = opts.cache_dir.join("segments");
    fs::create_dir_all(&seg_cache_dir).with_context(|| {
        format!(
            "Failed to create segment cache directory: {}",
            seg_cache_dir.display()
        )
    })?;

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut results = Vec::with_capacity(manifest.segments.len());
    let mut cached_count = 0usize;
    let mut rendered_count = 0usize;

    for (idx, seg) in manifest.segments.iter().enumerate() {
        let seg_id = seg
            .id
            .clone()
            .unwrap_or_else(|| format!("segment_{:02}", idx + 1));
        let seg_path = if Path::new(&seg.src).is_absolute() {
            PathBuf::from(&seg.src)
        } else if let Some(base) = manifest_dir {
            base.join(&seg.src)
        } else {
            PathBuf::from(&seg.src)
        };
        if !seg_path.exists() {
            return Err(anyhow!(
                "Segment '{seg_id}' scene file not found: {}",
                seg_path.display()
            ));
        }

        if seg_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            && let Ok(seg_raw) = fs::read_to_string(&seg_path)
        {
            lint::validate_no_unknown_fields(&seg_raw).with_context(|| {
                format!(
                    "Segment '{seg_id}' ({}) has unknown fields",
                    seg_path.display()
                )
            })?;
        }

        let seg_raw_bytes = fs::read(&seg_path).ok();
        let compiler = compilers::detect(&seg_path)?;
        let mut compiled = compiler.compile(&seg_path)?;
        let scene = compiled.as_static_mut();

        let comp = seg
            .composition
            .as_deref()
            .or(opts.composition.as_deref())
            .or(manifest.composition.as_deref());
        if let Some(comp_name) = comp {
            scene.apply_profile(comp_name)?;
        }
        if opts.draft {
            scene.apply_draft_preview(480, 12);
        }
        capabilities::validate_scene_capabilities(scene)?;
        if let Some(warning) = lint::check_local_assets(scene, seg_path.parent()).first() {
            return Err(anyhow!("Segment '{seg_id}': {}", warning.message));
        }

        let cache_key = compute_segment_cache_key(
            scene,
            seg_raw_bytes.as_deref(),
            seg_path.parent(),
            comp,
            opts.crf,
            &opts.preset,
            opts.draft,
        )?;
        let cached_mp4 = seg_cache_dir.join(format!("{}.mp4", &cache_key[..16]));

        let is_hit = !opts.no_cache
            && cached_mp4.exists()
            && fs::metadata(&cached_mp4)
                .map(|m| m.len() > 0)
                .unwrap_or(false);

        if is_hit {
            cached_count += 1;
            if opts.quiet_stdout {
                eprintln!(
                    "rustren build: [{}/{len}] {seg_id} [HIT] ({})",
                    idx + 1,
                    &cache_key[..8],
                    len = manifest.segments.len()
                );
            } else {
                println!(
                    "rustren build: [{}/{len}] {seg_id} [HIT] ({})",
                    idx + 1,
                    &cache_key[..8],
                    len = manifest.segments.len()
                );
            }
        } else {
            rendered_count += 1;
            if opts.quiet_stdout {
                eprintln!(
                    "rustren build: [{}/{len}] {seg_id} [RENDER] ({})",
                    idx + 1,
                    &cache_key[..8],
                    len = manifest.segments.len()
                );
            } else {
                println!(
                    "rustren build: [{}/{len}] {seg_id} [RENDER] ({})",
                    idx + 1,
                    &cache_key[..8],
                    len = manifest.segments.len()
                );
            }
            let tmp_mp4 =
                TempPath::new(&seg_cache_dir, &format!("{}.tmp", &cache_key[..16]), "mp4");
            crate::render_scene_to_file_with_budget(
                scene,
                tmp_mp4.path(),
                &opts.cache_dir,
                seg_path.parent(),
                opts.crf,
                &opts.preset,
                false,
                opts.max_video_cache_bytes,
            )?;
            fs::rename(tmp_mp4.path(), &cached_mp4).with_context(|| {
                format!(
                    "Failed to commit cached segment {} -> {}",
                    tmp_mp4.path().display(),
                    cached_mp4.display()
                )
            })?;
        }

        results.push(SegmentBuildResult {
            index: idx,
            id: seg_id,
            src: seg.src.clone(),
            cache_key,
            cached: is_hit,
            duration_secs: scene.canvas.duration_secs,
            width: scene.canvas.width,
            height: scene.canvas.height,
            fps: scene.canvas.fps,
            has_audio: scene_has_audio(scene),
            path: cached_mp4,
        });
    }

    let has_transitions = manifest.segments.iter().skip(1).any(|s| {
        s.transition
            .as_ref()
            .is_some_and(|t| t.kind != "cut" && t.duration_secs > 0.0)
    });
    let uniform_video = results.iter().all(|r| {
        r.width == results[0].width && r.height == results[0].height && r.fps == results[0].fps
    });
    let uniform_audio = results.iter().all(|r| r.has_audio == results[0].has_audio);

    let total_duration_secs =
        if results.len() == 1 && manifest.audio.is_empty() && manifest.audio_mastering.is_none() {
            fs::copy(&results[0].path, output).with_context(|| {
                format!(
                    "Failed to copy single segment {} -> {}",
                    results[0].path.display(),
                    output.display()
                )
            })?;
            results[0].duration_secs
        } else if uniform_video
            && uniform_audio
            && !has_transitions
            && manifest.audio.is_empty()
            && manifest.audio_mastering.is_none()
        {
            concat_stream_copy(&results, output, &seg_cache_dir)?;
            results.iter().map(|r| r.duration_secs).sum()
        } else if uniform_video
            && uniform_audio
            && !has_transitions
            && !results[0].has_audio
            && !manifest.audio.is_empty()
        {
            concat_copy_with_audio(
                &results,
                &manifest.audio,
                manifest.audio_mastering.as_ref(),
                manifest_dir,
                output,
                &seg_cache_dir,
            )?
        } else {
            concat_with_transitions_or_audio(
                &results,
                &manifest.segments,
                &manifest.audio,
                manifest.audio_mastering.as_ref(),
                manifest_dir,
                output,
                opts.crf,
                &opts.preset,
            )?
        };

    Ok(BuildReport {
        ok: true,
        output: output.to_path_buf(),
        segments_total: results.len(),
        segments_cached: cached_count,
        segments_rendered: rendered_count,
        total_duration_secs,
        elapsed_secs: start_time.elapsed().as_secs_f32(),
        segments: results,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rustren_manifest_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn temp_paths_are_unique_and_removed_on_drop() {
        let dir = temp_dir("temp_path");
        let a = TempPath::new(&dir, "assembly_video", "mp4");
        let b = TempPath::new(&dir, "assembly_video", "mp4");
        assert_ne!(a.path(), b.path());
        fs::write(a.path(), b"partial").unwrap();
        let leaked = a.path().to_path_buf();
        drop(a);
        assert!(!leaked.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    fn write_minimal_scene(path: &Path, bg: &str, dur: f32) {
        let json = serde_json::json!({
            "schema_version": "1.2",
            "canvas": {
                "width": 160,
                "height": 90,
                "fps": 10,
                "duration_secs": dur,
                "background": bg
            },
            "layers": [
                {
                    "type": "rect",
                    "x": 10,
                    "y": 10,
                    "width": 40,
                    "height": 40,
                    "color": "#FFFFFF"
                }
            ]
        });
        fs::write(path, serde_json::to_string_pretty(&json).unwrap()).unwrap();
    }

    #[test]
    fn test_segment_cache_key_invalidates_on_scene_change() {
        let dir = temp_dir("hash");
        let s1_path = dir.join("s1.json");
        write_minimal_scene(&s1_path, "#112233", 0.5);
        let scene1: Scene = serde_json::from_str(&fs::read_to_string(&s1_path).unwrap()).unwrap();
        let k1 = compute_segment_cache_key(&scene1, None, Some(&dir), None, 18, "medium", false)
            .unwrap();
        let k1_again =
            compute_segment_cache_key(&scene1, None, Some(&dir), None, 18, "medium", false)
                .unwrap();
        assert_eq!(k1, k1_again);

        let k_draft =
            compute_segment_cache_key(&scene1, None, Some(&dir), None, 28, "ultrafast", true)
                .unwrap();
        assert_ne!(k1, k_draft);

        write_minimal_scene(&s1_path, "#334455", 0.5);
        let scene2: Scene = serde_json::from_str(&fs::read_to_string(&s1_path).unwrap()).unwrap();
        let k2 = compute_segment_cache_key(&scene2, None, Some(&dir), None, 18, "medium", false)
            .unwrap();
        assert_ne!(k1, k2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_manifest_build_caches_and_rebuilds_only_changed_segment() {
        let dir = temp_dir("cache_reuse");
        let s1 = dir.join("seg1.json");
        let s2 = dir.join("seg2.json");
        write_minimal_scene(&s1, "#0F172A", 0.4);
        write_minimal_scene(&s2, "#1E293B", 0.4);

        let manifest_path = dir.join("manifest.json");
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&serde_json::json!({
                "manifest_version": "1.0",
                "segments": [
                    { "id": "intro", "src": "seg1.json" },
                    { "id": "outro", "src": "seg2.json" }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let out_mp4 = dir.join("out.mp4");
        let opts = BuildOptions {
            cache_dir: dir.join(".cache"),
            crf: 28,
            preset: "ultrafast".to_string(),
            draft: false,
            no_cache: false,
            composition: None,
            max_video_cache_bytes: None,
            quiet_stdout: true,
        };

        // Run 1: both segments rendered
        let r1 = build_manifest(&manifest_path, &out_mp4, &opts).unwrap();
        assert_eq!(r1.segments_total, 2);
        assert_eq!(r1.segments_rendered, 2);
        assert_eq!(r1.segments_cached, 0);
        assert!(out_mp4.exists() && fs::metadata(&out_mp4).unwrap().len() > 0);

        // Run 2: both segments hit cache
        let r2 = build_manifest(&manifest_path, &out_mp4, &opts).unwrap();
        assert_eq!(r2.segments_rendered, 0);
        assert_eq!(r2.segments_cached, 2);

        // Modify seg2 only -> only seg2 re-renders
        write_minimal_scene(&s2, "#7C3AED", 0.4);
        let r3 = build_manifest(&manifest_path, &out_mp4, &opts).unwrap();
        assert_eq!(r3.segments_rendered, 1);
        assert_eq!(r3.segments_cached, 1);
        assert!(r3.segments[0].cached);
        assert!(!r3.segments[1].cached);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_manifest_build_with_xfade_transition() {
        let dir = temp_dir("xfade");
        let s1 = dir.join("seg1.json");
        let s2 = dir.join("seg2.json");
        write_minimal_scene(&s1, "#0F172A", 0.6);
        write_minimal_scene(&s2, "#7C3AED", 0.6);

        let manifest_path = dir.join("manifest.json");
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&serde_json::json!({
                "manifest_version": "1.0",
                "segments": [
                    { "id": "a", "src": "seg1.json" },
                    { "id": "b", "src": "seg2.json", "transition": { "kind": "fade", "duration_secs": 0.2 } }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let out_mp4 = dir.join("xfade.mp4");
        let opts = BuildOptions {
            cache_dir: dir.join(".cache"),
            crf: 28,
            preset: "ultrafast".to_string(),
            draft: false,
            no_cache: false,
            composition: None,
            max_video_cache_bytes: None,
            quiet_stdout: true,
        };
        let r = build_manifest(&manifest_path, &out_mp4, &opts).unwrap();
        assert!(r.ok);
        assert!(out_mp4.exists() && fs::metadata(&out_mp4).unwrap().len() > 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
