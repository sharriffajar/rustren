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

/// Probe whether an FFmpeg hardware video encoder actually works on this host
/// by encoding a single tiny black frame to null.
fn probe_hw_encoder(encoder: &str) -> bool {
    Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x64:d=0.04",
            "-frames:v",
            "1",
            "-c:v",
            encoder,
            "-f",
            "null",
            "-",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Detect a working H.264 hardware encoder by default (`auto`), falling back
/// cleanly to `libx264` when no GPU encoder is usable.
/// Set `RUSTREN_HW_ENCODER=off` (or `0`/`cpu`) to force `libx264`, or an explicit
/// encoder name (`h264_nvenc`, `h264_videotoolbox`, `h264_qsv`).
fn detect_video_encoder() -> &'static str {
    static CACHED: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    CACHED.get_or_init(|| {
        let mode = std::env::var("RUSTREN_HW_ENCODER").unwrap_or_default();
        let mode_trim = mode.trim();
        if mode_trim == "0"
            || mode_trim.eq_ignore_ascii_case("off")
            || mode_trim.eq_ignore_ascii_case("cpu")
            || mode_trim.eq_ignore_ascii_case("libx264")
        {
            return "libx264";
        }
        if mode_trim.eq_ignore_ascii_case("h264_nvenc") {
            return "h264_nvenc";
        }
        if mode_trim.eq_ignore_ascii_case("h264_videotoolbox") {
            return "h264_videotoolbox";
        }
        if mode_trim.eq_ignore_ascii_case("h264_qsv") {
            return "h264_qsv";
        }
        if let Ok(out) = Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for candidate in ["h264_nvenc", "h264_videotoolbox", "h264_qsv"] {
                if text.contains(candidate) && probe_hw_encoder(candidate) {
                    return candidate;
                }
            }
        }
        "libx264"
    })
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
        let size_arg = format!("{}x{}", width, height);
        let fps_arg = fps.to_string();
        let input_pix_fmt = if width.is_multiple_of(2) && height.is_multiple_of(2) {
            "yuv420p"
        } else {
            "rgba"
        };

        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "warning",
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

        if let Some(filter_complex) = build_audio_filter_complex(audio_tracks, audio_mastering) {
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

        let crf_arg = crf.to_string();
        let vcodec = detect_video_encoder();
        cmd.args([
            "-sws_flags",
            "fast_bilinear",
            "-c:v",
            vcodec,
            "-pix_fmt",
            "yuv420p",
        ]);
        let ffmpeg_threads_arg = std::env::var("RUSTREN_FFMPEG_THREADS")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "0".to_string());
        match vcodec {
            "h264_nvenc" => {
                cmd.args(["-preset", "p4", "-cq", &crf_arg]);
            }
            "h264_qsv" => {
                cmd.args(["-preset", "faster", "-global_quality", &crf_arg]);
            }
            "h264_videotoolbox" => {
                cmd.args(["-q:v", "65"]);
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
        cmd.args(["-movflags", "+faststart"])
            .arg(output)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .context("Failed to spawn ffmpeg. Is ffmpeg installed and in PATH?")?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("Failed to open ffmpeg stdin"))?;

        // Continuously drain stderr on a helper thread (capped to last 64 KiB) so FFmpeg
        // can never deadlock on a full OS stderr pipe during long renders.
        let stderr_thread = child.stderr.take().map(spawn_stderr_drain);

        Ok(Self {
            child: Some(child),
            stdin: Some(stdin),
            stderr_thread,
            cleanup_paths: Vec::new(),
        })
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

        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-y", "-hide_banner", "-loglevel", "warning", "-i"])
            .arg(&spec.base.video_path);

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

        for (track, path) in audio_tracks {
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
        let final_v_label = if spec.regions.is_empty() {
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
        let crf_arg = crf.to_string();
        let vcodec = detect_video_encoder();
        cmd.args([
            "-frames:v",
            &frames_arg,
            "-c:v",
            vcodec,
            "-pix_fmt",
            "yuv420p",
        ]);
        let ffmpeg_threads_arg = std::env::var("RUSTREN_FFMPEG_THREADS")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "0".to_string());
        match vcodec {
            "h264_nvenc" => {
                cmd.args(["-preset", "p4", "-cq", &crf_arg]);
            }
            "h264_qsv" => {
                cmd.args(["-preset", "faster", "-global_quality", &crf_arg]);
            }
            "h264_videotoolbox" => {
                cmd.args(["-q:v", "65"]);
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
        cmd.args(["-movflags", "+faststart"])
            .arg(output)
            .stdin(if needs_pipe {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .context("Failed to spawn ffmpeg (direct-overlay fast-path)")?;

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
        let stderr_thread = child.stderr.take().map(spawn_stderr_drain);
        let mut cleanup_paths = Vec::new();
        if let Some(ref png_path) = spec.static_overlay_png {
            cleanup_paths.push(png_path.clone());
        }

        Ok(Self {
            child: Some(child),
            stdin,
            stderr_thread,
            cleanup_paths,
        })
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

/// Decode an audio/video file to mono f32 PCM samples at `sample_rate` Hz via FFmpeg.
/// Bounded by `max_duration_secs` (hard-capped at 600s) to prevent unbounded RAM allocation.
pub fn decode_audio_pcm_mono(
    audio_path: &Path,
    sample_rate: u32,
    max_duration_secs: Option<f32>,
) -> Result<Vec<f32>> {
    let cap_secs = max_duration_secs.unwrap_or(600.0).clamp(0.1, 600.0);
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            &audio_path.to_string_lossy(),
            "-t",
            &format!("{cap_secs:.3}"),
            "-ac",
            "1",
            "-ar",
            &sample_rate.to_string(),
            "-f",
            "f32le",
            "-",
        ])
        .output()
        .context("Failed to run ffmpeg for audio PCM decode")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffmpeg audio PCM decode failed: {}", stderr);
    }

    let mut samples = Vec::with_capacity(output.stdout.len() / 4);
    for chunk in output.stdout.as_chunks::<4>().0 {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(samples)
}

/// Sample `num_bars` normalized RMS amplitudes (`0.05..=1.0`) around `time_sec` from mono PCM.
pub fn sample_waveform_bars(
    samples: &[f32],
    sample_rate: u32,
    time_sec: f32,
    num_bars: usize,
    sensitivity: f32,
) -> Vec<f32> {
    let n = num_bars.max(1);
    if samples.is_empty() || sample_rate == 0 {
        return vec![0.08; n];
    }
    let window_secs = 0.16f32;
    let half_samples = ((window_secs * 0.5) * sample_rate as f32) as isize;
    let center = (time_sec.max(0.0) * sample_rate as f32) as isize;
    let total_window = (half_samples * 2).max(n as isize);
    let step = (total_window as f32 / n as f32).max(1.0);
    let gain = sensitivity.max(0.05) * 3.2;

    (0..n)
        .map(|i| {
            let start = center - half_samples + (i as f32 * step) as isize;
            let end = (start + step.ceil() as isize).max(start + 1);
            let mut sum_sq = 0.0f32;
            let mut count = 0usize;
            for idx in start..end {
                if idx >= 0 && (idx as usize) < samples.len() {
                    let v = samples[idx as usize];
                    sum_sq += v * v;
                    count += 1;
                }
            }
            if count == 0 {
                0.05
            } else {
                let rms = (sum_sq / count as f32).sqrt();
                (0.06 + (rms * gain).powf(0.75) * 0.94).clamp(0.06, 1.0)
            }
        })
        .collect()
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

    #[test]
    fn test_sample_waveform_bars_distinguishes_silence_and_signal() {
        let sr = 8000u32;
        let mut pcm = vec![0.0f32; (sr * 2) as usize];
        // Loud 440 Hz tone from t=1.0s..2.0s
        for i in (sr as usize)..((sr * 2) as usize) {
            pcm[i] = 0.7 * (2.0 * std::f32::consts::PI * 440.0 * (i as f32 / sr as f32)).sin();
        }
        let quiet = sample_waveform_bars(&pcm, sr, 0.25, 16, 1.0);
        let loud = sample_waveform_bars(&pcm, sr, 1.5, 16, 1.0);
        let avg_quiet: f32 = quiet.iter().sum::<f32>() / quiet.len() as f32;
        let avg_loud: f32 = loud.iter().sum::<f32>() / loud.len() as f32;
        assert!(
            avg_quiet < 0.1,
            "expected quiet bars < 0.1, got {avg_quiet}"
        );
        assert!(avg_loud > 0.7, "expected loud bars > 0.7, got {avg_loud}");
    }
}
