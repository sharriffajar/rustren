use anyhow::{Context, Result};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::assets::AssetStore;
use crate::cli::{ErrorFormat, check_json_unknown_fields, fail, require_input};
use crate::encoder::FfmpegPipe;
use crate::schema::Scene;
use crate::{capabilities, compilers, lint, manifest, renderer, schema};

fn resolve_quality_settings(
    crf: Option<u8>,
    preset: Option<String>,
    draft: bool,
    final_quality: bool,
) -> (u8, String) {
    let crf = crf.unwrap_or(if draft {
        28
    } else if final_quality {
        18
    } else {
        22
    });
    let preset = preset.unwrap_or_else(|| {
        if draft {
            "ultrafast"
        } else if final_quality {
            "medium"
        } else {
            "fast"
        }
        .to_string()
    });
    (crf, preset)
}

pub(crate) fn cmd_render(
    input: PathBuf,
    output: PathBuf,
    cache_dir: PathBuf,
    crf: Option<u8>,
    preset: Option<String>,
    draft: bool,
    final_quality: bool,
    profile: bool,
    composition: Option<String>,
    max_video_cache_mb: Option<u64>,
    remote: Option<String>,
    remote_key: Option<String>,
    error_format: ErrorFormat,
) -> Result<()> {
    require_input(&input, &error_format);
    check_json_unknown_fields(&input, &error_format);
    let start_time = Instant::now();
    let compiler = match compilers::detect(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "unsupported_format", &format!("{e:#}"), 2),
    };
    let mut compiled = match compiler.compile(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "invalid_scene", &format!("{e:#}"), 2),
    };
    let scene = compiled.as_static_mut();
    if let Some(ref comp_name) = composition
        && let Err(e) = scene.apply_profile(comp_name)
    {
        fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
    }
    let (crf, preset) = resolve_quality_settings(crf, preset, draft, final_quality);
    if draft {
        scene.apply_draft_preview(480, 12);
    }
    if let Err(e) = capabilities::validate_scene_capabilities(scene) {
        fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
    }

    // Catch missing local assets before the (expensive) render starts,
    // instead of after ffmpeg has been spawned. Paths resolve exactly
    // the way the asset loader resolves them: relative to the scene
    // file first, then the working directory.
    if let Some(warning) = lint::check_local_assets(scene, input.parent()).first() {
        fail(&error_format, "missing_asset", &warning.message, 1);
    }

    let total_frames = (scene.canvas.duration_secs * scene.canvas.fps as f32).ceil() as u32;

    if let Some(remote_opt) = remote {
        let target = match crate::remote::resolve_remote_target(
            Some(remote_opt.as_str()),
            remote_key.as_deref(),
        ) {
            Ok(t) => t,
            Err(e) => fail(&error_format, "remote_config", &format!("{e:#}"), 2),
        };
        let bundle = match crate::remote::pack_scene_bundle(&input) {
            Ok(b) => b,
            Err(e) => fail(&error_format, "bundle_failed", &format!("{e:#}"), 1),
        };
        let msg = format!(
            "rustren: offloading {}x{} @ {}fps ({} frames, {} local asset(s), {:.2} MiB bundle) -> {}",
            scene.canvas.width,
            scene.canvas.height,
            scene.canvas.fps,
            total_frames,
            bundle.asset_count,
            bundle.zip_bytes.len() as f64 / (1024.0 * 1024.0),
            target.base_url
        );
        match error_format {
            ErrorFormat::Text => println!("{msg}"),
            ErrorFormat::Json => eprintln!("{msg}"),
        }
        let remote_opts = crate::remote::RemoteRenderOptions {
            crf: Some(crf),
            preset: Some(preset),
            draft,
            final_quality,
            composition,
        };
        let res = match crate::remote::remote_render(
            &target,
            &bundle.zip_bytes,
            &remote_opts,
            &output,
            matches!(error_format, ErrorFormat::Json),
        ) {
            Ok(r) => r,
            Err(e) => fail(&error_format, "remote_render_failed", &format!("{e:#}"), 1),
        };
        let elapsed = start_time.elapsed().as_secs_f32();
        match error_format {
            ErrorFormat::Text => println!(
                "rustren: remote render done in {:.2}s (worker {:.2}s, {:.2} MiB) -> {}",
                elapsed,
                res.render_secs.unwrap_or(0.0),
                res.bytes_written as f64 / (1024.0 * 1024.0),
                output.display()
            ),
            ErrorFormat::Json => {
                let payload = serde_json::json!({
                    "ok": true,
                    "remote": target.base_url,
                    "job_id": res.job_id,
                    "output": output,
                    "bundle_bytes": bundle.zip_bytes.len(),
                    "bytes_written": res.bytes_written,
                    "worker_render_secs": res.render_secs,
                    "warnings": res.warnings,
                    "canvas": {
                        "width": scene.canvas.width,
                        "height": scene.canvas.height,
                        "fps": scene.canvas.fps,
                        "duration_secs": scene.canvas.duration_secs,
                    },
                    "frames": total_frames,
                    "elapsed_secs": elapsed,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            }
        }
        return Ok(());
    }
    match error_format {
        ErrorFormat::Text => println!(
            "rustren: rendering {}x{} @ {}fps ({} frames, crf={}, preset={}) -> {}",
            scene.canvas.width,
            scene.canvas.height,
            scene.canvas.fps,
            total_frames,
            crf,
            preset,
            output.display()
        ),
        ErrorFormat::Json => eprintln!(
            "rustren: rendering {}x{} @ {}fps ({} frames) -> {}",
            scene.canvas.width,
            scene.canvas.height,
            scene.canvas.fps,
            total_frames,
            output.display()
        ),
    }

    let video_cache_bytes = max_video_cache_mb.map(|mb| (mb as usize).saturating_mul(1024 * 1024));
    if let Err(e) = render_scene_to_file_with_budget(
        scene,
        &output,
        Path::new(&cache_dir),
        input.parent(),
        crf,
        &preset,
        profile,
        video_cache_bytes,
    ) {
        fail(&error_format, "render_failed", &format!("{e:#}"), 1);
    }

    let elapsed = start_time.elapsed().as_secs_f32();
    match error_format {
        ErrorFormat::Text => {
            println!("rustren: done in {:.2}s -> {}", elapsed, output.display())
        }
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "ok": true,
                "output": output,
                "canvas": {
                    "width": scene.canvas.width,
                    "height": scene.canvas.height,
                    "fps": scene.canvas.fps,
                    "duration_secs": scene.canvas.duration_secs,
                },
                "frames": total_frames,
                "elapsed_secs": elapsed,
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        }
    }
    Ok(())
}

pub(crate) fn cmd_build(
    input: PathBuf,
    output: PathBuf,
    cache_dir: PathBuf,
    crf: Option<u8>,
    preset: Option<String>,
    draft: bool,
    final_quality: bool,
    no_cache: bool,
    composition: Option<String>,
    max_video_cache_mb: Option<u64>,
    error_format: ErrorFormat,
) -> Result<()> {
    require_input(&input, &error_format);
    let (crf, preset) = resolve_quality_settings(crf, preset, draft, final_quality);
    let opts = manifest::BuildOptions {
        cache_dir,
        crf,
        preset,
        draft,
        no_cache,
        composition,
        max_video_cache_bytes: max_video_cache_mb
            .map(|mb| (mb as usize).saturating_mul(1024 * 1024)),
        quiet_stdout: matches!(error_format, ErrorFormat::Json),
    };
    let report = match manifest::build_manifest(&input, &output, &opts) {
        Ok(r) => r,
        Err(e) => fail(&error_format, "build_failed", &format!("{e:#}"), 1),
    };
    match error_format {
        ErrorFormat::Text => println!(
            "rustren build: done in {:.2}s ({} total, {} cached, {} rendered) -> {}",
            report.elapsed_secs,
            report.segments_total,
            report.segments_cached,
            report.segments_rendered,
            report.output.display()
        ),
        ErrorFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
    }
    Ok(())
}

pub(crate) fn cmd_snapshot(
    input: PathBuf,
    t: Vec<f32>,
    output: PathBuf,
    sheet: bool,
    cols: Option<u32>,
    draft: bool,
    cache_dir: PathBuf,
    composition: Option<String>,
    max_video_cache_mb: Option<u64>,
    remote: Option<String>,
    remote_key: Option<String>,
    error_format: ErrorFormat,
) -> Result<()> {
    require_input(&input, &error_format);
    check_json_unknown_fields(&input, &error_format);
    let start_time = Instant::now();
    let compiler = match compilers::detect(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "unsupported_format", &format!("{e:#}"), 2),
    };
    let mut compiled = match compiler.compile(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "invalid_scene", &format!("{e:#}"), 2),
    };
    let scene = compiled.as_static_mut();
    if let Some(ref comp_name) = composition
        && let Err(e) = scene.apply_profile(comp_name)
    {
        fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
    }
    if draft {
        scene.apply_draft_preview(480, 12);
    }
    if let Err(e) = capabilities::validate_scene_capabilities(scene) {
        fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
    }

    if let Some(remote_opt) = remote {
        if let Some(warning) = lint::check_local_assets(scene, input.parent()).first() {
            fail(&error_format, "missing_asset", &warning.message, 1);
        }
        let target = match crate::remote::resolve_remote_target(
            Some(remote_opt.as_str()),
            remote_key.as_deref(),
        ) {
            Ok(t) => t,
            Err(e) => fail(&error_format, "remote_config", &format!("{e:#}"), 2),
        };
        let bundle = match crate::remote::pack_scene_bundle(&input) {
            Ok(b) => b,
            Err(e) => fail(&error_format, "bundle_failed", &format!("{e:#}"), 1),
        };
        let res = match crate::remote::remote_snapshot(
            &target,
            &bundle.zip_bytes,
            &t,
            sheet,
            cols,
            draft,
            composition.as_deref(),
            &output,
        ) {
            Ok(r) => r,
            Err(e) => fail(
                &error_format,
                "remote_snapshot_failed",
                &format!("{e:#}"),
                1,
            ),
        };
        let elapsed = start_time.elapsed().as_secs_f32();
        match error_format {
            ErrorFormat::Text => println!(
                "rustren: remote snapshot(s) rendered in {:.2}s ({} file(s), {:.1} KiB) -> {}",
                elapsed,
                res.output_paths.len(),
                res.bytes_received as f64 / 1024.0,
                output.display()
            ),
            ErrorFormat::Json => {
                let payload = serde_json::json!({
                    "ok": true,
                    "remote": target.base_url,
                    "output": output,
                    "files": res.output_paths,
                    "bundle_bytes": bundle.zip_bytes.len(),
                    "bytes_received": res.bytes_received,
                    "times": t,
                    "count": t.len(),
                    "elapsed_secs": elapsed,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            }
        }
        return Ok(());
    }
    let base_dir = input.parent();
    let video_cache_bytes = max_video_cache_mb.map(|mb| (mb as usize).saturating_mul(1024 * 1024));
    let assets = match AssetStore::load_for_scene_with_budget(
        scene,
        Path::new(&cache_dir),
        base_dir,
        video_cache_bytes,
    ) {
        Ok(a) => a,
        Err(e) => fail(&error_format, "missing_asset", &format!("{e:#}"), 1),
    };
    if let Err(e) = render_snapshots(scene, &assets, &t, &output, sheet, cols) {
        fail(&error_format, "snapshot_failed", &format!("{e:#}"), 1);
    }
    let elapsed = start_time.elapsed().as_secs_f32();
    match error_format {
        ErrorFormat::Text => println!(
            "rustren: snapshot(s) rendered in {:.2}s -> {}",
            elapsed,
            output.display()
        ),
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "ok": true,
                "output": output,
                "times": t,
                "count": t.len(),
                "elapsed_secs": elapsed,
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        }
    }
    Ok(())
}

fn collect_video_audio_tracks(
    layers: &[schema::Layer],
    timeline: schema::TimelineMode,
    time_offset: f32,
    parent_duration: f32,
    assets: &AssetStore,
    out: &mut Vec<(schema::AudioTrack, PathBuf)>,
) {
    let mut series_cursor = 0.0f32;
    for layer in layers {
        let local_start = match timeline {
            schema::TimelineMode::Series => {
                (series_cursor + layer.start_sec - layer.overlap_secs).max(0.0)
            }
            _ => layer.start_sec,
        };
        let layer_dur = layer
            .duration_secs
            .or_else(|| layer.end_sec.map(|e| (e - layer.start_sec).max(0.0)))
            .unwrap_or((parent_duration - local_start).max(0.0));
        if timeline == schema::TimelineMode::Series {
            series_cursor = local_start + layer_dur;
        }
        let global_start = time_offset + local_start;
        match &layer.kind {
            schema::LayerKind::Video {
                src,
                trim_start_sec,
                trim_end_sec,
                playback_rate,
                volume,
                muted,
                ..
            } if !*muted && *volume > 0.0 => {
                if let Some(va) = assets.videos.get(src)
                    && va.has_audio
                {
                    let effective_trim_end = trim_end_sec
                        .or_else(|| Some(trim_start_sec + layer_dur * playback_rate.max(0.1)));
                    out.push((
                        schema::AudioTrack {
                            id: None,
                            src: src.clone(),
                            start_sec: global_start,
                            volume: *volume,
                            trim_start_sec: Some(*trim_start_sec),
                            trim_end_sec: effective_trim_end,
                            playback_rate: *playback_rate,
                            fade_in_secs: 0.0,
                            fade_out_secs: 0.0,
                            duck_by: None,
                            duck_db: -10.0,
                            duck_attack_ms: 25.0,
                            duck_release_ms: 250.0,
                            animations: Vec::new(),
                        },
                        va.path.clone(),
                    ));
                }
            }
            schema::LayerKind::Container {
                timeline: child_tl,
                children,
                ..
            } => {
                let child_offset = match child_tl {
                    schema::TimelineMode::Global => time_offset,
                    schema::TimelineMode::Local | schema::TimelineMode::Series => global_start,
                };
                collect_video_audio_tracks(
                    children,
                    *child_tl,
                    child_offset,
                    layer_dur,
                    assets,
                    out,
                );
            }
            _ => {}
        }
    }
}

pub fn render_scene_to_file(scene: &Scene, output: &Path, cache_dir: &Path) -> Result<()> {
    render_scene_to_file_with_base(scene, output, cache_dir, None, 18, "medium", false)
}

/// Render a scene whose assets resolve against `base_dir` (the scene file's
/// directory) first, then the working directory.
#[allow(clippy::too_many_arguments)]
pub fn render_scene_to_file_with_base(
    scene: &Scene,
    output: &Path,
    cache_dir: &Path,
    base_dir: Option<&Path>,
    crf: u8,
    preset: &str,
    profile: bool,
) -> Result<()> {
    render_scene_to_file_with_budget(
        scene, output, cache_dir, base_dir, crf, preset, profile, None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_scene_to_file_with_budget(
    scene: &Scene,
    output: &Path,
    cache_dir: &Path,
    base_dir: Option<&Path>,
    crf: u8,
    preset: &str,
    profile: bool,
    max_video_cache_bytes: Option<usize>,
) -> Result<()> {
    #[cfg(test)]
    let _session_test_lock = renderer::RENDER_CACHE_SESSION_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _cache_guard = renderer::begin_render_cache_session(profile);
    let mut assets =
        AssetStore::load_for_scene_with_budget(scene, cache_dir, base_dir, max_video_cache_bytes)?;
    let web_clip_stats = assets.prepare_web_clips(scene, cache_dir, max_video_cache_bytes)?;
    if profile && (web_clip_stats.hits > 0 || web_clip_stats.misses > 0) {
        eprintln!(
            "rustren: web clip cache -> {} hit(s), {} rendered",
            web_clip_stats.hits, web_clip_stats.misses
        );
    }
    let mut audio_tracks: Vec<_> = scene
        .audio
        .iter()
        .cloned()
        .zip(assets.audio_paths.iter().cloned())
        .collect();
    collect_video_audio_tracks(
        &scene.layers,
        schema::TimelineMode::Global,
        0.0,
        scene.canvas.duration_secs,
        &assets,
        &mut audio_tracks,
    );

    let total_frames = (scene.canvas.duration_secs * scene.canvas.fps as f32).ceil() as u32;

    // Fast-path: When layer 0 is a full-screen untransformed opaque `<video>`
    // and all overlay layers use `Normal` blend mode, let FFmpeg decode & scale
    // the base video directly while Rust renders only the transparent 2D
    // overlay regions (packed into a minimal strip or static PNG).
    if let Some(mut plan) = renderer::detect_direct_overlay_plan(scene, &assets, total_frames) {
        let strip_w = plan.encoder_spec.strip_width;
        let strip_h = plan.encoder_spec.strip_height;
        let num_regions = plan.regions.len();

        if plan.regions.is_empty() {
            let pipe = FfmpegPipe::spawn_direct_overlay(
                scene.canvas.width,
                scene.canvas.height,
                scene.canvas.fps,
                &plan.encoder_spec,
                &audio_tracks,
                scene.audio_mastering.as_ref(),
                output,
                crf,
                preset,
            )?;
            pipe.finish()?;
            if profile {
                println!("--- rustren profile ---");
                println!("direct_overlay_fastpath: zero-overlay pass-through (0 Rust frames)");
            }
            return Ok(());
        }

        if plan.all_overlays_static {
            let mut region_cache: Vec<Option<(u64, Vec<u8>)>> = vec![None; plan.regions.len()];
            let strip_bytes = renderer::render_direct_overlay_strip(
                &plan,
                scene,
                &assets,
                0.0,
                &mut region_cache,
            )?;
            let img = image::RgbaImage::from_raw(strip_w, strip_h, strip_bytes)
                .ok_or_else(|| anyhow::anyhow!("Failed to build static overlay image"))?;
            fs::create_dir_all(cache_dir)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let tmp_png = cache_dir.join(format!(
                "direct_overlay_{}_{}.png",
                std::process::id(),
                stamp
            ));
            img.save(&tmp_png)?;
            plan.encoder_spec.static_overlay_png = Some(tmp_png.clone());

            let pipe = match FfmpegPipe::spawn_direct_overlay(
                scene.canvas.width,
                scene.canvas.height,
                scene.canvas.fps,
                &plan.encoder_spec,
                &audio_tracks,
                scene.audio_mastering.as_ref(),
                output,
                crf,
                preset,
            ) {
                Ok(p) => p,
                Err(e) => {
                    let _ = fs::remove_file(&tmp_png);
                    return Err(e);
                }
            };
            pipe.finish()?;
            if profile {
                println!("--- rustren profile ---");
                println!(
                    "direct_overlay_fastpath: static PNG overlay (1 Rust frame, {num_regions} region(s), strip={strip_w}x{strip_h})"
                );
            }
            return Ok(());
        }

        let mut pipe = FfmpegPipe::spawn_direct_overlay(
            scene.canvas.width,
            scene.canvas.height,
            scene.canvas.fps,
            &plan.encoder_spec,
            &audio_tracks,
            scene.audio_mastering.as_ref(),
            output,
            crf,
            preset,
        )?;

        let (tx, rx) = std::sync::mpsc::sync_channel::<std::sync::Arc<Vec<u8>>>(64);
        let writer_handle = std::thread::spawn(move || -> Result<()> {
            for frame in rx {
                pipe.write_frame(&frame)?;
                if let Ok(buf) = std::sync::Arc::try_unwrap(frame) {
                    renderer::recycle_frame_buffer(buf);
                }
            }
            pipe.finish()
        });

        let mut overlay_render_ns = 0u64;
        let mut render_err: Option<anyhow::Error> = None;
        let compact_strip = (strip_w as u64) * (strip_h as u64) <= 512 * 512;

        if compact_strip {
            let mut region_cache: Vec<Option<(u64, Vec<u8>)>> = vec![None; plan.regions.len()];
            for idx in 0..total_frames {
                let t = idx as f32 / scene.canvas.fps as f32;
                let t0 = Instant::now();
                let res = renderer::render_direct_overlay_strip(
                    &plan,
                    scene,
                    &assets,
                    t,
                    &mut region_cache,
                );
                overlay_render_ns += t0.elapsed().as_nanos() as u64;
                match res {
                    Ok(buf) => {
                        if tx.send(std::sync::Arc::new(buf)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        render_err = Some(e);
                        break;
                    }
                }
            }
        } else {
            let batch_size = (rayon::current_num_threads() * 4).clamp(12, 32) as u32;
            'overlay_batches: for batch_start in (0..total_frames).step_by(batch_size as usize) {
                let batch_end = (batch_start + batch_size).min(total_frames);
                let t0 = Instant::now();
                let frames_res: Result<Vec<std::sync::Arc<Vec<u8>>>> = (batch_start..batch_end)
                    .into_par_iter()
                    .map(|idx| {
                        let t = idx as f32 / scene.canvas.fps as f32;
                        let mut local_cache: Vec<Option<(u64, Vec<u8>)>> =
                            vec![None; plan.regions.len()];
                        renderer::render_direct_overlay_strip(
                            &plan,
                            scene,
                            &assets,
                            t,
                            &mut local_cache,
                        )
                        .map(std::sync::Arc::new)
                    })
                    .collect();
                overlay_render_ns += t0.elapsed().as_nanos() as u64;
                match frames_res {
                    Ok(frames) => {
                        for frame in frames {
                            if tx.send(frame).is_err() {
                                break 'overlay_batches;
                            }
                        }
                    }
                    Err(e) => {
                        render_err = Some(e);
                        break 'overlay_batches;
                    }
                }
            }
        }
        let overlay_elapsed_ms = overlay_render_ns as f64 / 1_000_000.0;

        drop(tx);
        let writer_res = writer_handle
            .join()
            .map_err(|_| anyhow::anyhow!("FFmpeg direct-overlay writer thread panicked"))?;

        if let Some(e) = render_err {
            return Err(e);
        }
        writer_res?;

        if profile {
            println!("--- rustren profile ---");
            println!(
                "direct_overlay_fastpath: enabled ({num_regions} region(s), strip={strip_w}x{strip_h}, overlay_rust_render={overlay_elapsed_ms:.1}ms)"
            );
        }
        return Ok(());
    }

    let (static_prefix_len, static_base) = renderer::build_static_prefix_pixmap(scene, &assets)?;

    let mut pipe = FfmpegPipe::spawn(
        scene.canvas.width,
        scene.canvas.height,
        scene.canvas.fps,
        &audio_tracks,
        scene.audio_mastering.as_ref(),
        output,
        crf,
        preset,
    )?;

    let mut total_layer_ns = if profile {
        vec![0u64; scene.layers.len()]
    } else {
        Vec::new()
    };

    // Render batches in parallel with Rayon while streaming encoded frames over a bounded channel.
    let batch_size = (rayon::current_num_threads() * 4).clamp(12, 32) as u32;
    let (tx, rx) =
        std::sync::mpsc::sync_channel::<std::sync::Arc<Vec<u8>>>((batch_size as usize) * 2);
    let writer_handle = std::thread::spawn(move || -> Result<()> {
        for frame in rx {
            pipe.write_frame(&frame)?;
            if let Ok(buf) = std::sync::Arc::try_unwrap(frame) {
                renderer::recycle_frame_buffer(buf);
            }
        }
        pipe.finish()
    });

    let scene_content_hash = renderer::compute_scene_content_hash(scene);
    let mut render_err: Option<anyhow::Error> = None;
    let mut last_rendered: Option<(u64, std::sync::Arc<Vec<u8>>)> = None;
    // Start with a compact warmup batch equal to thread count so FFmpeg receives
    // frames and spins up x264 lookahead immediately rather than idling for a full batch.
    let warmup_batch = (rayon::current_num_threads() as u32).clamp(2, batch_size);
    let mut batch_start = 0u32;
    'batches: while batch_start < total_frames {
        let cur_start = batch_start;
        let cur_batch = if cur_start == 0 {
            warmup_batch
        } else {
            batch_size
        };
        if assets.images.len() > 8 {
            let batch_start_sec = cur_start as f32 / scene.canvas.fps as f32;
            assets.evict_images_before(scene, batch_start_sec - 0.5);
        }
        let batch_end = (cur_start + cur_batch).min(total_frames);
        batch_start = batch_end;
        let batch_len = (batch_end - cur_start) as usize;
        let mut batch_sigs: Vec<(u32, Option<u64>)> = Vec::with_capacity(batch_len);
        let mut unique_to_render: Vec<(u32, Option<u64>)> = Vec::with_capacity(batch_len);
        let mut seen_sigs: std::collections::HashSet<u64> =
            std::collections::HashSet::with_capacity(batch_len);

        for idx in cur_start..batch_end {
            let t = idx as f32 / scene.canvas.fps as f32;
            let sig = renderer::compute_frame_temporal_signature_with_hash(
                scene,
                scene_content_hash,
                t,
                static_prefix_len,
            );
            if let Some(s) = sig
                && (last_rendered.as_ref().is_some_and(|(ls, _)| *ls == s) || !seen_sigs.insert(s))
            {
                batch_sigs.push((idx, Some(s)));
                continue;
            }
            batch_sigs.push((idx, sig));
            unique_to_render.push((idx, sig));
        }

        let skipped_in_batch = batch_sigs.len() - unique_to_render.len();
        if skipped_in_batch > 0 {
            renderer::record_frame_dedup_hits(skipped_in_batch as u64);
        }

        let frames_res: Result<Vec<(u32, Option<u64>, std::sync::Arc<Vec<u8>>, Vec<u64>)>> =
            unique_to_render
                .into_par_iter()
                .map(|(idx, sig)| {
                    let t = idx as f32 / scene.canvas.fps as f32;
                    renderer::render_frame_arc_with_sig(
                        scene,
                        &assets,
                        t,
                        sig,
                        static_prefix_len,
                        static_base.as_ref(),
                        profile,
                    )
                    .map(|(arc, lns)| (idx, sig, arc, lns))
                })
                .collect();

        match frames_res {
            Ok(rendered) => {
                let mut by_idx: std::collections::HashMap<u32, std::sync::Arc<Vec<u8>>> =
                    std::collections::HashMap::with_capacity(rendered.len());
                let mut by_sig: std::collections::HashMap<u64, std::sync::Arc<Vec<u8>>> =
                    std::collections::HashMap::with_capacity(rendered.len());
                for (idx, sig, arc, lns) in rendered {
                    if profile {
                        for (i, ns) in lns.into_iter().enumerate() {
                            total_layer_ns[i] += ns;
                        }
                    }
                    if let Some(s) = sig {
                        by_sig.insert(s, arc.clone());
                    }
                    by_idx.insert(idx, arc);
                }
                let prev_last = last_rendered.clone();
                for (idx, sig) in batch_sigs {
                    let frame = if let Some(s) = sig {
                        by_sig.get(&s).cloned().or_else(|| {
                            prev_last
                                .as_ref()
                                .and_then(|(ls, a)| if *ls == s { Some(a.clone()) } else { None })
                        })
                    } else {
                        None
                    }
                    .or_else(|| by_idx.get(&idx).cloned())
                    .expect("rendered frame must exist for batch index");
                    if let Some(s) = sig {
                        last_rendered = Some((s, frame.clone()));
                    }
                    if tx.send(frame).is_err() {
                        break 'batches;
                    }
                }
            }
            Err(e) => {
                render_err = Some(e);
                break 'batches;
            }
        }
    }

    drop(tx);
    let writer_res = writer_handle
        .join()
        .map_err(|_| anyhow::anyhow!("FFmpeg writer thread panicked"))?;

    if let Some(e) = render_err {
        return Err(e);
    }
    writer_res?;

    if profile {
        let (svg_hits, svg_misses, blur_hits, blur_misses) = renderer::get_cache_stats();
        let (text_hits, text_misses) = renderer::get_text_cache_stats();
        let (dedup_hits, dedup_misses) = renderer::get_frame_dedup_stats();
        let pct = |h: u64, m: u64| {
            if h + m > 0 {
                h as f64 * 100.0 / (h + m) as f64
            } else {
                0.0
            }
        };
        println!("--- rustren profile ---");
        println!(
            "static_prefix_skipped: {static_prefix_len}/{} root layers",
            scene.layers.len()
        );
        println!(
            "svg_raster_cache:  hits={svg_hits}, misses={svg_misses} ({:.1}% hit)",
            pct(svg_hits, svg_misses)
        );
        println!(
            "blur_cache:        hits={blur_hits}, misses={blur_misses} ({:.1}% hit)",
            pct(blur_hits, blur_misses)
        );
        println!(
            "text_raster_cache: hits={text_hits}, misses={text_misses} ({:.1}% hit)",
            pct(text_hits, text_misses)
        );
        println!(
            "frame_dedup_cache: hits={dedup_hits}, misses={dedup_misses} ({:.1}% hit)",
            pct(dedup_hits, dedup_misses)
        );
        let mut ranked: Vec<(usize, u64)> = total_layer_ns.into_iter().enumerate().collect();
        ranked.sort_by_key(|b| std::cmp::Reverse(b.1));
        println!("top root layers (cumulative CPU time across {total_frames} frames):");
        for (idx, ns) in ranked.into_iter().filter(|(_, ns)| *ns > 0).take(10) {
            let name = scene.layers[idx].name.as_deref().unwrap_or("(unnamed)");
            println!("  layers[{idx}] ({name}): {:.2}ms", ns as f64 / 1_000_000.0);
        }
    }
    Ok(())
}

pub(crate) fn premul_to_rgba_image(w: u32, h: u32, mut data: Vec<u8>) -> Result<image::RgbaImage> {
    renderer::unpremultiply_rgba_in_place(&mut data);
    image::RgbaImage::from_raw(w, h, data)
        .ok_or_else(|| anyhow::anyhow!("Failed to construct RGBA image {w}x{h}"))
}

fn resize_rgba_fast(src: &image::RgbaImage, dst_w: u32, dst_h: u32) -> image::RgbaImage {
    let (sw, sh) = (src.width(), src.height());
    if sw == dst_w && sh == dst_h {
        return src.clone();
    }
    if let (Ok(src_img), Ok(mut dst_img)) = (
        fast_image_resize::images::ImageRef::new(
            sw,
            sh,
            src.as_raw(),
            fast_image_resize::PixelType::U8x4,
        ),
        Ok::<_, fast_image_resize::ImageBufferError>(fast_image_resize::images::Image::new(
            dst_w,
            dst_h,
            fast_image_resize::PixelType::U8x4,
        )),
    ) {
        let mut resizer = fast_image_resize::Resizer::new();
        let opts = fast_image_resize::ResizeOptions::new().resize_alg(
            fast_image_resize::ResizeAlg::Convolution(fast_image_resize::FilterType::Bilinear),
        );
        if resizer.resize(&src_img, &mut dst_img, Some(&opts)).is_ok()
            && let Some(out) = image::RgbaImage::from_raw(dst_w, dst_h, dst_img.into_vec())
        {
            return out;
        }
    }
    image::imageops::resize(src, dst_w, dst_h, image::imageops::FilterType::Triangle)
}

fn build_contact_sheet(
    frames: Vec<(f32, image::RgbaImage)>,
    w: u32,
    h: u32,
    cols_opt: Option<u32>,
) -> image::RgbaImage {
    let count = frames.len() as u32;
    let cols = cols_opt.unwrap_or_else(|| count.min(4)).max(1);
    let rows = count.div_ceil(cols);
    let max_thumb_w = 640u32;
    let (tw, th) = if w > max_thumb_w {
        let scale = max_thumb_w as f32 / w as f32;
        (max_thumb_w, ((h as f32) * scale).round().max(1.0) as u32)
    } else {
        (w, h)
    };
    let pad = 16u32;
    let sheet_w = cols * tw + (cols + 1) * pad;
    let sheet_h = rows * th + (rows + 1) * pad;
    let thumbs: Vec<image::RgbaImage> = if tw != w || th != h {
        frames
            .into_par_iter()
            .map(|(_, frame_img)| resize_rgba_fast(&frame_img, tw, th))
            .collect()
    } else {
        frames.into_iter().map(|(_, frame_img)| frame_img).collect()
    };
    let mut canvas = image::RgbaImage::from_pixel(sheet_w, sheet_h, image::Rgba([24, 24, 24, 255]));
    for (idx, thumb) in thumbs.into_iter().enumerate() {
        let col = (idx as u32) % cols;
        let row = (idx as u32) / cols;
        let ox = pad + col * (tw + pad);
        let oy = pad + row * (th + pad);
        image::imageops::overlay(&mut canvas, &thumb, ox as i64, oy as i64);
    }
    canvas
}

#[allow(dead_code)]
pub(crate) fn render_snapshots_to_png_bytes(
    scene: &Scene,
    assets: &AssetStore,
    times: &[f32],
    sheet: bool,
    cols_opt: Option<u32>,
) -> Result<Vec<u8>> {
    let w = scene.canvas.width;
    let h = scene.canvas.height;
    let frames: Vec<(f32, image::RgbaImage)> = times
        .par_iter()
        .map(|&ts| {
            let raw = renderer::render_frame_at_time(scene, assets, ts)?;
            Ok((ts, premul_to_rgba_image(w, h, raw)?))
        })
        .collect::<Result<Vec<_>>>()?;

    let img = if !sheet && frames.len() == 1 {
        frames.into_iter().next().unwrap().1
    } else {
        build_contact_sheet(frames, w, h, cols_opt)
    };

    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

pub(crate) fn render_snapshots(
    scene: &Scene,
    assets: &AssetStore,
    times: &[f32],
    output: &Path,
    sheet: bool,
    cols_opt: Option<u32>,
) -> Result<()> {
    let w = scene.canvas.width;
    let h = scene.canvas.height;
    let frames: Vec<(f32, image::RgbaImage)> = times
        .par_iter()
        .map(|&ts| {
            let raw = renderer::render_frame_at_time(scene, assets, ts)?;
            Ok((ts, premul_to_rgba_image(w, h, raw)?))
        })
        .collect::<Result<Vec<_>>>()?;

    if !sheet && frames.len() == 1 {
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let t_enc = std::time::Instant::now();
        frames[0].1.save(output)?;
        crate::scene3d::profile::record_encode(t_enc.elapsed().as_secs_f64() * 1000.0);
        crate::scene3d::profile::report("snapshot");
        return Ok(());
    }

    if !sheet {
        let is_dir = output.is_dir() || output.extension().is_none();
        if is_dir {
            fs::create_dir_all(output)?;
            frames
                .into_par_iter()
                .try_for_each(|(ts, img)| -> Result<()> {
                    let p = output.join(format!("frame_{ts:.2}s.png"));
                    img.save(p)?;
                    Ok(())
                })?;
        } else {
            let stem = output
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("snapshot");
            let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("png");
            let parent = output.parent().unwrap_or_else(|| Path::new("."));
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
            frames
                .into_par_iter()
                .try_for_each(|(ts, img)| -> Result<()> {
                    let p = parent.join(format!("{stem}_{ts:.2}s.{ext}"));
                    img.save(p)?;
                    Ok(())
                })?;
        }
        return Ok(());
    }

    let canvas = build_contact_sheet(frames, w, h, cols_opt);
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    canvas.save(output)?;
    Ok(())
}

fn render_preview_once(
    input: &Path,
    t: f32,
    output: &Path,
    cache_dir: &Path,
    composition: Option<&str>,
) -> Result<()> {
    let start = std::time::Instant::now();
    let compiler = compilers::detect(input)?;
    let mut compiled = compiler.compile(input)?;
    let scene = compiled.as_static_mut();
    if let Some(comp_name) = composition {
        scene.apply_profile(comp_name)?;
    }
    capabilities::validate_scene_capabilities(scene)?;
    let assets = AssetStore::load_for_scene_with_base(scene, cache_dir, input.parent())?;
    let rgba = renderer::render_frame_at_time(scene, &assets, t)?;
    let img = premul_to_rgba_image(scene.canvas.width, scene.canvas.height, rgba)?;
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    img.save(output)?;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "Rendered t={:.2}s -> {} ({}x{}) in {:.1}ms",
        t,
        output.display(),
        scene.canvas.width,
        scene.canvas.height,
        elapsed_ms
    );
    Ok(())
}

pub(crate) fn run_watch(
    input: &Path,
    t: f32,
    output: &Path,
    cache_dir: &Path,
    composition: Option<&str>,
) -> Result<()> {
    use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    let abs_input = fs::canonicalize(input)
        .with_context(|| format!("Failed to resolve path: {}", input.display()))?;
    let watch_dir = abs_input
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    println!(
        "Watching {} (t={:.2}s -> {}). Press Ctrl+C to stop.",
        abs_input.display(),
        t,
        output.display()
    );
    if let Err(e) = render_preview_once(&abs_input, t, output, cache_dir, composition) {
        eprintln!("Initial render error: {:#}", e);
    }

    let (tx, rx) = channel();
    let mut watcher = RecommendedWatcher::new(tx, Config::default())
        .context("Failed to initialize file watcher")?;
    watcher
        .watch(&watch_dir, RecursiveMode::NonRecursive)
        .with_context(|| format!("Failed to watch directory: {}", watch_dir.display()))?;

    let mut last_render = Instant::now() - Duration::from_secs(1);
    for res in rx {
        match res {
            Ok(event) => {
                let touches_target = event.paths.iter().any(|p| p == &abs_input);
                if touches_target && last_render.elapsed() >= Duration::from_millis(80) {
                    last_render = Instant::now();
                    if let Err(e) =
                        render_preview_once(&abs_input, t, output, cache_dir, composition)
                    {
                        eprintln!("Render error: {:#}", e);
                    }
                }
            }
            Err(e) => eprintln!("Watch error: {:?}", e),
        }
    }
    Ok(())
}
