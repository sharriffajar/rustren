use anyhow::{Context, Result, anyhow};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use crate::schema::{AudioMasteringSpec, AudioTrack, FitSpec};

/// One disjoint rectangular overlay region packed vertically inside the
/// direct-overlay raw stream sent to FFmpeg.
#[derive(Debug, Clone)]
pub struct DirectOverlayRegion {
    pub dst_x: u32,
    pub dst_y: u32,
    pub width: u32,
    pub height: u32,
    pub strip_y: u32,
}

/// Base video source for FFmpeg direct-overlay fast-path.
#[derive(Debug, Clone)]
pub struct DirectOverlayBase {
    pub video_path: PathBuf,
    pub src_width: u32,
    pub src_height: u32,
    pub fit: FitSpec,
    pub focal_x: f32,
    pub focal_y: f32,
    /// Finite clone-pad duration (seconds) if the source video is slightly
    /// shorter than the target scene duration.
    pub tail_pad_secs: f64,
}

/// Full specification for spawning FFmpeg in direct-overlay mode (base video
/// decoded & scaled directly inside FFmpeg, transparent 2D overlays composited
/// via FFmpeg's multi-threaded `overlay` filter).
#[derive(Debug, Clone)]
pub struct DirectOverlaySpec {
    pub base: DirectOverlayBase,
    pub strip_width: u32,
    pub strip_height: u32,
    pub regions: Vec<DirectOverlayRegion>,
    pub total_frames: u32,
    pub static_overlay_png: Option<PathBuf>,
}

pub struct FfmpegPipe {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stderr_thread: Option<std::thread::JoinHandle<String>>,
    cleanup_paths: Vec<PathBuf>,
}

impl Drop for FfmpegPipe {
    fn drop(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(h) = self.stderr_thread.take() {
            let _ = h.join();
        }
        for p in self.cleanup_paths.drain(..) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Partition host vCPUs between Rayon frame rendering and FFmpeg x264 encoding
/// so both stages run in parallel without thread-oversubscription thrashing:
/// - 4 vCPU -> (3 rayon, 1 ffmpeg)
/// - 8 vCPU -> (6 rayon, 2 ffmpeg)
pub fn compute_vcpu_partition(total_cpus: usize) -> (usize, usize) {
    match total_cpus {
        0..=2 => (1, 1),
        3 => (2, 1),
        4 => (3, 1),
        5..=8 => (total_cpus - 2, 2),
        n => {
            let ffmpeg = (n / 4).clamp(2, 4);
            (n - ffmpeg, ffmpeg)
        }
    }
}

/// Tiny black source for active hardware encoder probes. 256x256 avoids
/// NVENC minimum-dimension failures on some NVIDIA GPUs.
const HW_PROBE_COLOR_SOURCE: &str = "color=c=black:s=256x256:d=0.04";

fn build_hw_probe_command(encoder: &str) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        HW_PROBE_COLOR_SOURCE,
        "-frames:v",
        "1",
    ]);
    // Probe with the exact codec/preset/quality flags used during real encoding so
    // partial or outdated drivers that reject `-preset p4` / `-cq` / `-global_quality`
    // fall back cleanly to `libx264` during probing rather than failing mid-render.
    attach_video_encoder_args(&mut cmd, encoder, 23, "medium", false);
    cmd.args(["-f", "null", "-"]);
    cmd
}

fn build_vaapi_probe_command(device: &str) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-vaapi_device",
        device,
        "-f",
        "lavfi",
        "-i",
        HW_PROBE_COLOR_SOURCE,
        "-vf",
        "format=nv12,hwupload",
        "-frames:v",
        "1",
    ]);
    attach_video_encoder_args(&mut cmd, "h264_vaapi", 23, "medium", false);
    cmd.args(["-f", "null", "-"]);
    cmd
}

/// Probe whether an FFmpeg hardware video encoder actually works on this host
/// by encoding a single tiny black frame to null with real production flags.
fn probe_hw_encoder(encoder: &str) -> bool {
    build_hw_probe_command(encoder)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Probe whether a Linux VAAPI H.264 encoder works on `/dev/dri/renderD128`
/// with real production flags.
fn probe_hw_encoder_vaapi() -> bool {
    let device = "/dev/dri/renderD128";
    if !Path::new(device).exists() {
        return false;
    }
    build_vaapi_probe_command(device)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Platform-aware auto-probe priority. Windows prefers NVENC, then AMD AMF,
/// then Intel QSV before falling back to libx264.
const HW_ENCODER_CANDIDATES_WINDOWS: &[&str] = &["h264_nvenc", "h264_amf", "h264_qsv"];
const HW_ENCODER_CANDIDATES_MACOS: &[&str] =
    &["h264_videotoolbox", "h264_nvenc", "h264_amf", "h264_qsv"];
const HW_ENCODER_CANDIDATES_GENERIC: &[&str] =
    &["h264_nvenc", "h264_videotoolbox", "h264_amf", "h264_qsv"];

fn hw_encoder_candidates_for_os(os: &str) -> &'static [&'static str] {
    match os {
        "windows" => HW_ENCODER_CANDIDATES_WINDOWS,
        "macos" => HW_ENCODER_CANDIDATES_MACOS,
        _ => HW_ENCODER_CANDIDATES_GENERIC,
    }
}

fn hw_encoder_candidates() -> &'static [&'static str] {
    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "generic"
    };
    hw_encoder_candidates_for_os(os)
}

fn parse_hw_encoder_override(mode: &str) -> Option<&'static str> {
    let mode_trim = mode.trim();
    if mode_trim.is_empty() || mode_trim.eq_ignore_ascii_case("auto") {
        return None;
    }
    if mode_trim == "0"
        || mode_trim.eq_ignore_ascii_case("off")
        || mode_trim.eq_ignore_ascii_case("cpu")
        || mode_trim.eq_ignore_ascii_case("libx264")
    {
        return Some("libx264");
    }
    const EXPLICIT: &[&str] = &[
        "h264_nvenc",
        "h264_amf",
        "h264_videotoolbox",
        "h264_qsv",
        "h264_vaapi",
    ];
    EXPLICIT
        .iter()
        .copied()
        .find(|encoder| mode_trim.eq_ignore_ascii_case(encoder))
}

fn detect_video_encoder_with(
    mode: &str,
    encoder_list: &str,
    mut probe: impl FnMut(&str) -> bool,
    mut probe_vaapi: impl FnMut() -> bool,
) -> &'static str {
    if let Some(encoder) = parse_hw_encoder_override(mode) {
        return encoder;
    }
    for candidate in hw_encoder_candidates() {
        if encoder_list.contains(candidate) && probe(candidate) {
            return candidate;
        }
    }
    if encoder_list.contains("h264_vaapi") && probe_vaapi() {
        return "h264_vaapi";
    }
    "libx264"
}

/// Detect a working H.264 hardware encoder by default (`auto`), falling back
/// cleanly to `libx264` when no GPU encoder is usable.
/// Set `RUSTREN_HW_ENCODER=off` (or `0`/`cpu`) to force `libx264`, or an explicit
/// encoder name (`h264_nvenc`, `h264_amf`, `h264_videotoolbox`, `h264_qsv`,
/// `h264_vaapi`).
pub(crate) fn detect_video_encoder() -> &'static str {
    static CACHED: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    CACHED.get_or_init(|| {
        let mode = std::env::var("RUSTREN_HW_ENCODER").unwrap_or_default();
        let encoder_list = Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default();
        detect_video_encoder_with(
            &mode,
            &encoder_list,
            probe_hw_encoder,
            probe_hw_encoder_vaapi,
        )
    })
}

fn amf_quality_for_preset(preset: &str) -> &'static str {
    match preset {
        "ultrafast" | "superfast" | "veryfast" | "faster" => "speed",
        "slow" | "slower" | "veryslow" | "placebo" => "quality",
        _ => "balanced",
    }
}

pub(crate) const VALID_X264_PRESETS: &[&str] = &[
    "ultrafast",
    "superfast",
    "veryfast",
    "faster",
    "fast",
    "medium",
    "slow",
    "slower",
    "veryslow",
    "placebo",
];

fn validate_encode_params(crf: u8, preset: &str) -> Result<()> {
    if crf > 51 {
        return Err(anyhow!("Invalid CRF {}: must be between 0 and 51", crf));
    }
    if !VALID_X264_PRESETS.contains(&preset) {
        return Err(anyhow!(
            "Invalid x264 preset '{}': expected one of {:?}",
            preset,
            VALID_X264_PRESETS
        ));
    }
    Ok(())
}

fn attach_audio_inputs(cmd: &mut Command, audio_tracks: &[(AudioTrack, PathBuf)]) -> Result<()> {
    for (track, path) in audio_tracks {
        // Fail before spawning ffmpeg: a missing audio file otherwise
        // surfaces as a broken pipe several frames later, which points
        // agents at the encoder instead of the asset.
        if !path.exists() {
            return Err(anyhow!(
                "audio file not found: {} (src: {:?}); create the file or fix audio[].src",
                path.display(),
                track.src
            ));
        }
        if let Some(ss) = track.trim_start_sec {
            cmd.args(["-ss", &format!("{:.3}", ss)]);
        }
        if let Some(to) = track.trim_end_sec {
            cmd.args(["-to", &format!("{:.3}", to)]);
        }
        cmd.arg("-i").arg(path);
    }
    Ok(())
}

fn attach_video_encoder_args(
    cmd: &mut Command,
    vcodec: &str,
    crf: u8,
    preset: &str,
    include_sws_flags: bool,
) {
    let crf_arg = crf.to_string();
    if include_sws_flags {
        cmd.args(["-sws_flags", "fast_bilinear"]);
    }
    cmd.args(["-c:v", vcodec]);
    if vcodec != "h264_vaapi" {
        cmd.args(["-pix_fmt", "yuv420p"]);
    }
    let ffmpeg_threads_arg = std::env::var("RUSTREN_FFMPEG_THREADS")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "0".to_string());
    match vcodec {
        "h264_nvenc" => {
            cmd.args(["-preset", "p4", "-cq", &crf_arg]);
        }
        "h264_amf" => {
            cmd.args([
                "-quality",
                amf_quality_for_preset(preset),
                "-rc",
                "cqp",
                "-qp_i",
                &crf_arg,
                "-qp_p",
                &crf_arg,
            ]);
        }
        "h264_qsv" => {
            cmd.args(["-preset", "faster", "-global_quality", &crf_arg]);
        }
        "h264_videotoolbox" => {
            cmd.args(["-q:v", "65"]);
        }
        "h264_vaapi" => {
            cmd.args(["-qp", &crf_arg]);
        }
        _ => {
            cmd.args([
                "-threads",
                &ffmpeg_threads_arg,
                "-preset",
                preset,
                "-crf",
                &crf_arg,
            ]);
        }
    }
}

fn spawn_ffmpeg_pipe(
    cmd: &mut Command,
    output: &Path,
    needs_pipe: bool,
    cleanup_paths: Vec<PathBuf>,
    context_msg: &'static str,
) -> Result<FfmpegPipe> {
    cmd.args(["-movflags", "+faststart"])
        .arg(output)
        .stdin(if needs_pipe {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context(context_msg)?;
    let stdin = if needs_pipe {
        Some(
            child
                .stdin
                .take()
                .ok_or_else(|| anyhow!("Failed to open ffmpeg stdin"))?,
        )
    } else {
        None
    };
    // Continuously drain stderr on a helper thread (capped to last 64 KiB) so FFmpeg
    // can never deadlock on a full OS stderr pipe during long renders.
    let stderr_thread = child.stderr.take().map(spawn_stderr_drain);

    Ok(FfmpegPipe {
        child: Some(child),
        stdin,
        stderr_thread,
        cleanup_paths,
    })
}

/// Hardware H.264 encoders (NVENC/QSV/VAAPI/AMF/VideoToolbox) require even
/// dimensions and a minimum frame size (~64px) for `yuv420p`/`nv12` surfaces.
/// Fall back cleanly to `libx264` on odd or tiny streams so renders never fail.
fn resolve_video_encoder_for_stream(
    detected: &'static str,
    width: u32,
    height: u32,
) -> &'static str {
    if detected != "libx264"
        && (!width.is_multiple_of(2) || !height.is_multiple_of(2) || width < 64 || height < 64)
    {
        return "libx264";
    }
    detected
}

impl FfmpegPipe {
    pub fn spawn(
        width: u32,
        height: u32,
        fps: u32,
        audio_tracks: &[(AudioTrack, PathBuf)],
        audio_mastering: Option<&AudioMasteringSpec>,
        output: &Path,
        crf: u8,
        preset: &str,
    ) -> Result<Self> {
        validate_encode_params(crf, preset)?;
        let size_arg = format!("{}x{}", width, height);
        let fps_arg = fps.to_string();
        let input_pix_fmt = if width.is_multiple_of(2) && height.is_multiple_of(2) {
            "yuv420p"
        } else {
            "rgba"
        };
        let vcodec = resolve_video_encoder_for_stream(detect_video_encoder(), width, height);

        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-y", "-hide_banner", "-loglevel", "warning"]);
        if vcodec == "h264_vaapi" {
            cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
        }
        cmd.args([
            "-f",
            "rawvideo",
            "-pix_fmt",
            input_pix_fmt,
            "-s",
            &size_arg,
            "-r",
            &fps_arg,
            "-i",
            "pipe:0",
        ]);

        attach_audio_inputs(&mut cmd, audio_tracks)?;

        if let Some(filter_complex) = build_audio_filter_complex(audio_tracks, audio_mastering) {
            if vcodec == "h264_vaapi" {
                // Keep video upload inside `-filter_complex` rather than mixing `-vf` + `-filter_complex`.
                let combined = format!("[0:v]format=nv12,hwupload[vvaapi];{filter_complex}");
                cmd.args([
                    "-filter_complex",
                    &combined,
                    "-map",
                    "[vvaapi]",
                    "-map",
                    "[aout]",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                ]);
            } else {
                cmd.args([
                    "-filter_complex",
                    &filter_complex,
                    "-map",
                    "0:v",
                    "-map",
                    "[aout]",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                ]);
            }
        } else if vcodec == "h264_vaapi" {
            cmd.args(["-vf", "format=nv12,hwupload"]);
        }

        attach_video_encoder_args(&mut cmd, vcodec, crf, preset, true);
        spawn_ffmpeg_pipe(
            &mut cmd,
            output,
            true,
            Vec::new(),
            "Failed to spawn ffmpeg. Is ffmpeg installed and in PATH?",
        )
    }

    /// Spawn FFmpeg in Direct-Overlay mode: base video is read and scaled
    /// directly by FFmpeg (`-i <base_video>`) while Rust supplies only the
    /// transparent 2D overlay strip (either via stdin pipe, a single static
    /// PNG, or no overlay input at all).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_direct_overlay(
        width: u32,
        height: u32,
        fps: u32,
        spec: &DirectOverlaySpec,
        audio_tracks: &[(AudioTrack, PathBuf)],
        audio_mastering: Option<&AudioMasteringSpec>,
        output: &Path,
        crf: u8,
        preset: &str,
    ) -> Result<Self> {
        validate_encode_params(crf, preset)?;
        let vcodec = resolve_video_encoder_for_stream(detect_video_encoder(), width, height);

        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-y", "-hide_banner", "-loglevel", "warning"]);
        if vcodec == "h264_vaapi" {
            cmd.args(["-vaapi_device", "/dev/dri/renderD128"]);
        }
        cmd.arg("-i").arg(&spec.base.video_path);

        let has_static_png = spec.static_overlay_png.is_some();
        let needs_pipe = !spec.regions.is_empty() && !has_static_png;
        let has_overlay_input = has_static_png || needs_pipe;

        if let Some(ref png_path) = spec.static_overlay_png {
            cmd.arg("-i").arg(png_path);
        } else if needs_pipe {
            let strip_size = format!("{}x{}", spec.strip_width, spec.strip_height);
            let fps_arg = fps.to_string();
            cmd.args([
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
                &strip_size,
                "-r",
                &fps_arg,
                "-i",
                "pipe:0",
            ]);
        }

        attach_audio_inputs(&mut cmd, audio_tracks)?;

        let mut fg_parts: Vec<String> = Vec::new();
        let mut bg_filters: Vec<String> = Vec::new();
        if spec.base.src_width != width || spec.base.src_height != height {
            let src_ar = spec.base.src_width as f64 / spec.base.src_height.max(1) as f64;
            let dst_ar = width as f64 / height.max(1) as f64;
            if spec.base.fit == FitSpec::Fill || (src_ar - dst_ar).abs() < 1e-3 {
                bg_filters.push(format!("scale={width}:{height}:flags=bilinear"));
            } else {
                // FitSpec::Cover with differing aspect ratios.
                bg_filters.push(format!(
                    "scale={width}:{height}:force_original_aspect_ratio=increase:flags=bilinear"
                ));
                bg_filters.push(format!(
                    "crop={width}:{height}:(iw-{width})*{:.6}:(ih-{height})*{:.6}",
                    spec.base.focal_x.clamp(0.0, 1.0),
                    spec.base.focal_y.clamp(0.0, 1.0)
                ));
            }
        }
        bg_filters.push(format!("fps={fps}:round=near"));
        bg_filters.push("format=yuv420p".to_string());
        if spec.base.tail_pad_secs > 1e-3 {
            bg_filters.push(format!(
                "tpad=stop_duration={:.3}:stop_mode=clone",
                spec.base.tail_pad_secs
            ));
        }
        fg_parts.push(format!("[0:v]{}[bg]", bg_filters.join(",")));

        let overlay_eof = if has_static_png { "repeat" } else { "endall" };
        let mut final_v_label = if spec.regions.is_empty() {
            "[bg]".to_string()
        } else if spec.regions.len() == 1
            && spec.regions[0].strip_y == 0
            && spec.regions[0].width == spec.strip_width
            && spec.regions[0].height == spec.strip_height
        {
            let r = &spec.regions[0];
            fg_parts.push(format!(
                "[bg][1:v]overlay=x={}:y={}:eval=init:format=yuv420:eof_action={overlay_eof}[vout]",
                r.dst_x, r.dst_y
            ));
            "[vout]".to_string()
        } else {
            let n = spec.regions.len();
            if n > 1 {
                let split_outs: String = (0..n).map(|i| format!("[ovs{i}]")).collect();
                fg_parts.push(format!("[1:v]split={n}{split_outs}"));
            }
            for (i, r) in spec.regions.iter().enumerate() {
                let src_lbl = if n == 1 {
                    "[1:v]".to_string()
                } else {
                    format!("[ovs{i}]")
                };
                fg_parts.push(format!(
                    "{src_lbl}crop={}:{}:0:{}[ov{i}]",
                    r.width, r.height, r.strip_y
                ));
            }
            let mut cur = "[bg]".to_string();
            for (i, r) in spec.regions.iter().enumerate() {
                let next = if i + 1 == n {
                    "[vout]".to_string()
                } else {
                    format!("[ovt{i}]")
                };
                fg_parts.push(format!(
                    "{cur}[ov{i}]overlay=x={}:y={}:eval=init:format=yuv420:eof_action={overlay_eof}{next}",
                    r.dst_x, r.dst_y
                ));
                cur = next;
            }
            "[vout]".to_string()
        };

        if vcodec == "h264_vaapi" {
            fg_parts.push(format!("{final_v_label}format=nv12,hwupload[vvaapi]"));
            final_v_label = "[vvaapi]".to_string();
        }

        let audio_offset = if has_overlay_input { 2 } else { 1 };
        let audio_fc =
            build_audio_filter_complex_with_offset(audio_tracks, audio_mastering, audio_offset);
        if let Some(ref afc) = audio_fc {
            fg_parts.push(afc.clone());
        }

        let filter_complex = fg_parts.join(";");
        cmd.args(["-filter_complex", &filter_complex, "-map", &final_v_label]);
        if audio_fc.is_some() {
            cmd.args(["-map", "[aout]", "-c:a", "aac", "-b:a", "192k"]);
        } else {
            cmd.arg("-an");
        }

        let frames_arg = spec.total_frames.to_string();
        cmd.args(["-frames:v", &frames_arg]);
        attach_video_encoder_args(&mut cmd, vcodec, crf, preset, false);

        let mut cleanup_paths = Vec::new();
        if let Some(ref png_path) = spec.static_overlay_png {
            cleanup_paths.push(png_path.clone());
        }
        spawn_ffmpeg_pipe(
            &mut cmd,
            output,
            needs_pipe,
            cleanup_paths,
            "Failed to spawn ffmpeg (direct-overlay fast-path)",
        )
    }

    pub fn write_frame(&mut self, rgba: &[u8]) -> Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| anyhow!("ffmpeg stdin already closed"))?;
        stdin
            .write_all(rgba)
            .context("Failed to write RGBA frame to ffmpeg stdin")?;
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.stdin.take();
        let mut child = self
            .child
            .take()
            .ok_or_else(|| anyhow!("ffmpeg child already consumed"))?;
        let status = child.wait().context("Failed to wait for ffmpeg process")?;
        let stderr = self
            .stderr_thread
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        for p in self.cleanup_paths.drain(..) {
            let _ = std::fs::remove_file(p);
        }

        if !status.success() {
            return Err(anyhow!("ffmpeg exited with error:\n{}", stderr));
        }
        Ok(())
    }
}

fn spawn_stderr_drain(mut err_pipe: std::process::ChildStderr) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        use std::io::Read;
        let mut ring = Vec::with_capacity(8192);
        let mut buf = [0u8; 4096];
        while let Ok(n) = err_pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            ring.extend_from_slice(&buf[..n]);
            if ring.len() > 65536 {
                let excess = ring.len() - 65536;
                ring.drain(..excess);
            }
        }
        String::from_utf8_lossy(&ring).into_owned()
    })
}

/// Build the FFmpeg `-filter_complex` string for all audio tracks, including optional
/// sidechain ducking (`duck_by`) and final loudness normalization (`audio_mastering`).
pub fn build_audio_filter_complex(
    audio_tracks: &[(AudioTrack, PathBuf)],
    mastering: Option<&AudioMasteringSpec>,
) -> Option<String> {
    build_audio_filter_complex_with_offset(audio_tracks, mastering, 1)
}

fn build_audio_filter_complex_with_offset(
    audio_tracks: &[(AudioTrack, PathBuf)],
    mastering: Option<&AudioMasteringSpec>,
    input_offset: usize,
) -> Option<String> {
    if audio_tracks.is_empty() {
        return None;
    }

    let mut id_to_idx = std::collections::HashMap::new();
    for (i, (track, _)) in audio_tracks.iter().enumerate() {
        if let Some(id) = &track.id {
            id_to_idx.insert(id.as_str(), i);
        }
    }

    // Count how many tracks duck against each source track so we can `asplit` the source cleanly.
    // Use BTreeMap for deterministic filtergraph ordering, and skip chained/cyclic ducking
    // (a track that is already ducked cannot also act as a sidechain source on its raw pad).
    let mut ducked_set = std::collections::BTreeSet::new();
    let mut duck_targets: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (i, (track, _)) in audio_tracks.iter().enumerate() {
        if let Some(src_id) = &track.duck_by
            && let Some(&src_idx) = id_to_idx.get(src_id.as_str())
            && src_idx != i
            && !ducked_set.contains(&src_idx)
            && !duck_targets.contains_key(&i)
        {
            ducked_set.insert(i);
            duck_targets.entry(src_idx).or_default().push(i);
        }
    }

    let mut filters = Vec::new();
    for (i, (track, _)) in audio_tracks.iter().enumerate() {
        let input_idx = i + input_offset;
        let delay_ms = (track.start_sec.max(0.0) * 1000.0).round() as u64;
        let label = format!("[a{i}]");
        let mut tempo_filters = Vec::new();
        let mut rate = track.playback_rate.max(0.1);
        if (rate - 1.0).abs() > 1e-3 {
            while rate > 2.0 {
                tempo_filters.push("atempo=2.0".to_string());
                rate /= 2.0;
            }
            while rate < 0.5 {
                tempo_filters.push("atempo=0.5".to_string());
                rate *= 2.0;
            }
            tempo_filters.push(format!("atempo={:.4}", rate));
        }
        let tempo_prefix = if tempo_filters.is_empty() {
            String::new()
        } else {
            format!("{},", tempo_filters.join(","))
        };
        let mut extra_filters = Vec::new();
        if track.fade_in_secs > 0.0 {
            extra_filters.push(format!(
                "afade=t=in:st={:.3}:d={:.3}",
                track.start_sec.max(0.0),
                track.fade_in_secs
            ));
        }
        if track.fade_out_secs > 0.0 {
            let end_t = track
                .trim_end_sec
                .unwrap_or(track.start_sec + track.fade_out_secs);
            let fade_start = (end_t - track.fade_out_secs).max(0.0);
            extra_filters.push(format!(
                "afade=t=out:st={:.3}:d={:.3}",
                fade_start, track.fade_out_secs
            ));
        }
        let vol_anims: Vec<_> = track
            .animations
            .iter()
            .filter(|a| a.property == crate::schema::AnimProperty::Volume)
            .collect();
        if vol_anims.is_empty() {
            extra_filters.push(format!("volume={:.3}", track.volume));
        } else {
            let mut expr = format!("{:.3}", track.volume);
            for anim in vol_anims.iter().rev() {
                let s = anim.start_sec;
                let e = anim.end_sec.max(s + 0.001);
                let from = match anim.from {
                    crate::schema::AnimValue::Number(v) => v,
                    _ => track.volume,
                };
                let to = match anim.to {
                    crate::schema::AnimValue::Number(v) => v,
                    _ => track.volume,
                };
                expr = format!(
                    "if(between(t\\,{s:.3}\\,{e:.3})\\,{from:.3}+({to:.3}-{from:.3})*(t-{s:.3})/({e:.3}-{s:.3})\\,{expr})"
                );
            }
            extra_filters.push(format!("volume='{}':eval=frame", expr));
        }

        filters.push(format!(
            "[{input_idx}:a]{tempo_prefix}adelay={delay_ms}:all=1,{},aformat=sample_fmts=fltp:sample_rates=44100:channel_layouts=stereo{label}",
            extra_filters.join(",")
        ));
    }

    // Track final mix label per track (default `[a{i}]`)
    let mut final_labels: Vec<String> =
        (0..audio_tracks.len()).map(|i| format!("[a{i}]")).collect();

    // Emit `asplit` for sidechain source tracks and `sidechaincompress` for ducked tracks
    for (&src_idx, targets) in &duck_targets {
        let split_n = targets.len() + 1;
        let mut split_outs = vec![format!("[asrc{src_idx}_mix]")];
        for &t_idx in targets {
            split_outs.push(format!("[asrc{src_idx}_sc{t_idx}]"));
        }
        filters.push(format!(
            "[a{src_idx}]asplit={split_n}{}",
            split_outs.join("")
        ));
        final_labels[src_idx] = format!("[asrc{src_idx}_mix]");

        for &t_idx in targets {
            let track = &audio_tracks[t_idx].0;
            let att_db = (-track.duck_db).clamp(1.0, 24.0);
            let ratio = 10.0f32.powf(att_db / 10.0).clamp(2.0, 20.0);
            let attack = track.duck_attack_ms.clamp(1.0, 2000.0);
            let release = track.duck_release_ms.clamp(10.0, 9000.0);
            let ducked_label = format!("[aduck{t_idx}]");
            filters.push(format!(
                "[a{t_idx}][asrc{src_idx}_sc{t_idx}]sidechaincompress=threshold=0.02:ratio={ratio:.2}:attack={attack:.1}:release={release:.1}{ducked_label}"
            ));
            final_labels[t_idx] = ducked_label;
        }
    }

    let loudnorm_suffix = mastering.map(|m| {
        format!(
            ",loudnorm=I={:.1}:TP={:.1}:LRA={:.1}",
            m.loudnorm_lufs.clamp(-70.0, -5.0),
            m.true_peak_db.clamp(-9.0, 0.0),
            m.lra.clamp(1.0, 20.0)
        )
    });

    if audio_tracks.len() == 1 {
        if let Some(ln) = loudnorm_suffix {
            let first = filters[0].replace("[a0]", "[apre]");
            filters[0] = first;
            filters.push(format!("[apre]anull{ln}[aout]"));
            Some(filters.join(";"))
        } else {
            Some(filters[0].replace("[a0]", "[aout]"))
        }
    } else {
        let ln = loudnorm_suffix.unwrap_or_default();
        filters.push(format!(
            "{}amix=inputs={}:duration=longest:normalize=0{ln}[aout]",
            final_labels.join(""),
            audio_tracks.len()
        ));
        Some(filters.join(";"))
    }
}

/// Detect audio beat timestamps (in seconds) from an audio/video file using FFmpeg mono PCM + energy peak detection.
#[allow(dead_code)]
pub fn detect_audio_beats(audio_path: &Path, sensitivity: f32) -> Result<Vec<f32>> {
    let sample_rate = 22050usize;
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            &audio_path.to_string_lossy(),
            "-ac",
            "1",
            "-ar",
            &sample_rate.to_string(),
            "-f",
            "f32le",
            "-",
        ])
        .output()
        .context("Failed to run ffmpeg for audio beat detection")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffmpeg beat detection failed: {}", stderr);
    }

    let mut samples = Vec::with_capacity(output.stdout.len() / 4);
    for chunk in output.stdout.as_chunks::<4>().0 {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }

    Ok(detect_beats_from_pcm(&samples, sample_rate, sensitivity))
}

/// Pure-Rust RMS energy peak detector over mono f32 PCM samples.
pub fn detect_beats_from_pcm(samples: &[f32], sample_rate: usize, sensitivity: f32) -> Vec<f32> {
    if samples.is_empty() || sample_rate == 0 {
        return Vec::new();
    }
    let window_size = (sample_rate / 20).max(1); // 50ms windows
    let energies: Vec<f32> = samples
        .chunks(window_size)
        .map(|w| {
            let sum_sq: f32 = w.iter().map(|&s| s * s).sum();
            (sum_sq / w.len() as f32).sqrt()
        })
        .collect();

    if energies.is_empty() {
        return Vec::new();
    }

    let sens = sensitivity.max(1.05);
    let mut beats = Vec::new();
    let cooldown_windows = 4; // 200ms minimum between beats
    let mut last_beat_idx: Option<usize> = None;

    for i in 0..energies.len() {
        let start = i.saturating_sub(10);
        let end = (i + 11).min(energies.len());
        let local_avg: f32 = energies[start..end].iter().sum::<f32>() / (end - start) as f32;

        if energies[i] > local_avg * sens && energies[i] > 0.02 {
            let ok_cooldown = match last_beat_idx {
                Some(prev) => i - prev >= cooldown_windows,
                None => true,
            };
            if ok_cooldown {
                beats.push((i * window_size) as f32 / sample_rate as f32);
                last_beat_idx = Some(i);
            }
        }
    }
    beats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_beats_from_pcm_finds_peaks() {
        let sr = 22050usize;
        let mut samples = vec![0.01f32; sr * 2]; // 2 seconds of quiet background
        // Inject strong beat bursts at t=0.5s and t=1.2s
        for idx in (sr / 2)..(sr / 2 + 1000) {
            samples[idx] = 0.9;
        }
        for idx in (sr * 12 / 10)..(sr * 12 / 10 + 1000) {
            samples[idx] = 0.9;
        }
        let beats = detect_beats_from_pcm(&samples, sr, 1.5);
        assert_eq!(beats.len(), 2);
        assert!((beats[0] - 0.5).abs() < 0.06);
        assert!((beats[1] - 1.2).abs() < 0.06);
    }

    #[test]
    fn test_hw_probe_source_uses_256x256_dimensions() {
        assert_eq!(HW_PROBE_COLOR_SOURCE, "color=c=black:s=256x256:d=0.04");
    }

    #[test]
    fn test_parse_hw_encoder_override_accepts_h264_amf() {
        assert_eq!(parse_hw_encoder_override("h264_amf"), Some("h264_amf"));
        assert_eq!(parse_hw_encoder_override("  H264_AMF  "), Some("h264_amf"));
        assert_eq!(parse_hw_encoder_override("h264_nvenc"), Some("h264_nvenc"));
        assert_eq!(parse_hw_encoder_override("auto"), None);
        assert_eq!(parse_hw_encoder_override(""), None);
        assert_eq!(parse_hw_encoder_override("off"), Some("libx264"));
        assert_eq!(parse_hw_encoder_override("cpu"), Some("libx264"));
        assert_eq!(parse_hw_encoder_override("unknown_encoder"), None);
    }

    #[test]
    fn test_hw_encoder_candidate_priority_includes_amf() {
        assert_eq!(
            hw_encoder_candidates_for_os("windows"),
            &["h264_nvenc", "h264_amf", "h264_qsv"]
        );
        assert_eq!(
            hw_encoder_candidates_for_os("macos")[0],
            "h264_videotoolbox"
        );
        assert!(hw_encoder_candidates_for_os("linux").contains(&"h264_amf"));
    }

    #[test]
    fn test_detect_video_encoder_honors_amf_override_and_probe_fallback() {
        assert_eq!(
            detect_video_encoder_with("h264_amf", "", |_| false, || false),
            "h264_amf"
        );
        assert_eq!(
            detect_video_encoder_with(
                "auto",
                "h264_nvenc h264_amf h264_qsv",
                |encoder| encoder == "h264_amf",
                || false
            ),
            "h264_amf"
        );
        assert_eq!(
            detect_video_encoder_with("auto", "h264_nvenc h264_amf h264_qsv", |_| false, || false),
            "libx264"
        );
    }

    #[test]
    fn test_h264_amf_ffmpeg_args_map_preset_and_crf_to_amf_options() {
        let mut fast = Command::new("ffmpeg");
        attach_video_encoder_args(&mut fast, "h264_amf", 21, "fast", false);
        let args: Vec<String> = fast
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|w| w == ["-c:v", "h264_amf"]));
        assert!(args.windows(2).any(|w| w == ["-pix_fmt", "yuv420p"]));
        assert!(args.windows(2).any(|w| w == ["-quality", "balanced"]));
        assert!(args.windows(2).any(|w| w == ["-rc", "cqp"]));
        assert!(args.windows(2).any(|w| w == ["-qp_i", "21"]));
        assert!(args.windows(2).any(|w| w == ["-qp_p", "21"]));

        let mut slow = Command::new("ffmpeg");
        attach_video_encoder_args(&mut slow, "h264_amf", 18, "ultrafast", false);
        let slow_args: Vec<String> = slow
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(slow_args.windows(2).any(|w| w == ["-quality", "speed"]));
        assert!(slow_args.windows(2).any(|w| w == ["-qp_i", "18"]));
        assert!(slow_args.windows(2).any(|w| w == ["-qp_p", "18"]));

        assert_eq!(amf_quality_for_preset("medium"), "balanced");
        assert_eq!(amf_quality_for_preset("veryslow"), "quality");
    }

    #[test]
    fn test_hw_probe_commands_use_real_codec_flags_and_stream_fallback_guards_odd_dims() {
        for (encoder, expected_pair) in [
            ("h264_nvenc", ["-preset", "p4"]),
            ("h264_qsv", ["-global_quality", "23"]),
            ("h264_amf", ["-rc", "cqp"]),
            ("h264_videotoolbox", ["-q:v", "65"]),
        ] {
            let cmd = build_hw_probe_command(encoder);
            let args: Vec<String> = cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert!(args.windows(2).any(|w| w == ["-c:v", encoder]));
            assert!(
                args.windows(2).any(|w| w == expected_pair),
                "{encoder} probe must include real encode flags {expected_pair:?}, got {args:?}"
            );
        }

        let vaapi = build_vaapi_probe_command("/dev/dri/renderD128");
        let vargs: Vec<String> = vaapi
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(vargs.windows(2).any(|w| w == ["-c:v", "h264_vaapi"]));
        assert!(vargs.windows(2).any(|w| w == ["-qp", "23"]));
        assert!(vargs.windows(2).any(|w| w == ["-vf", "format=nv12,hwupload"]));

        // Partial driver cascade: all HW probes fail -> clean libx264 fallback; only VAAPI passes -> h264_vaapi.
        let all_listed = "h264_nvenc h264_amf h264_qsv h264_videotoolbox h264_vaapi";
        assert_eq!(
            detect_video_encoder_with("auto", all_listed, |_| false, || true),
            "h264_vaapi"
        );
        assert_eq!(
            detect_video_encoder_with("auto", all_listed, |_| false, || false),
            "libx264"
        );

        // Odd or tiny streams always fall back to libx264; even >=64px streams keep HW encoder.
        assert_eq!(
            resolve_video_encoder_for_stream("h264_nvenc", 1920, 1080),
            "h264_nvenc"
        );
        assert_eq!(
            resolve_video_encoder_for_stream("h264_nvenc", 321, 180),
            "libx264"
        );
        assert_eq!(
            resolve_video_encoder_for_stream("h264_vaapi", 32, 32),
            "libx264"
        );
    }

    #[test]
    fn test_audio_filter_complex_loudnorm_and_sidechain_ducking() {
        let vo = AudioTrack {
            id: Some("vo".to_string()),
            src: "vo.wav".to_string(),
            start_sec: 0.0,
            volume: 1.0,
            trim_start_sec: None,
            trim_end_sec: Some(5.0),
            playback_rate: 1.0,
            fade_in_secs: 0.0,
            fade_out_secs: 0.0,
            duck_by: None,
            duck_db: -10.0,
            duck_attack_ms: 25.0,
            duck_release_ms: 250.0,
            animations: Vec::new(),
        };
        let bgm = AudioTrack {
            id: Some("bgm".to_string()),
            src: "bgm.mp3".to_string(),
            start_sec: 0.0,
            volume: 0.6,
            trim_start_sec: None,
            trim_end_sec: Some(5.0),
            playback_rate: 1.0,
            fade_in_secs: 0.0,
            fade_out_secs: 0.0,
            duck_by: Some("vo".to_string()),
            duck_db: -12.0,
            duck_attack_ms: 20.0,
            duck_release_ms: 300.0,
            animations: Vec::new(),
        };
        let mastering = AudioMasteringSpec {
            loudnorm_lufs: -14.0,
            true_peak_db: -1.5,
            lra: 11.0,
        };
        let tracks = vec![
            (vo, PathBuf::from("vo.wav")),
            (bgm, PathBuf::from("bgm.mp3")),
        ];
        let fc = build_audio_filter_complex(&tracks, Some(&mastering)).unwrap();
        assert!(fc.contains("asplit=2"), "expected asplit in: {fc}");
        assert!(
            fc.contains("sidechaincompress=threshold=0.02:ratio=15.85:attack=20.0:release=300.0"),
            "expected sidechaincompress in: {fc}"
        );
        assert!(
            fc.contains("loudnorm=I=-14.0:TP=-1.5:LRA=11.0"),
            "expected loudnorm in: {fc}"
        );
    }
}
