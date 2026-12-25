use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::assets::AssetStore;
use crate::cli::render::premul_to_rgba_image;
use crate::cli::{
    ErrorFormat, check_json_unknown_fields, compile_and_validate, fail, gate_error_message,
    is_json_input, require_input,
};
use crate::fix::AppliedFix;
use crate::lint::LintWarning;
use crate::renderer::LayoutDiagnostic;
use crate::scene3d::validate::Scene3dAudit;
use crate::{compilers, fix, lint, qa, renderer};

/// Structured layout diagnostic paired with the timestamp that produced it.
#[derive(Debug, Clone, Serialize)]
pub struct GateLayoutIssue {
    pub t: f32,
    #[serde(flatten)]
    pub diag: LayoutDiagnostic,
}

/// Shared scene3d strict-oracle validation for `validate` and `gate`: runs the
/// audit and appends `scene3d_strict` warnings when a layer fails.
pub(crate) fn collect_scene3d_audits(
    scene: &crate::schema::Scene,
    base_dir: Option<&Path>,
    warnings: &mut Vec<LintWarning>,
) -> Vec<Scene3dAudit> {
    let audits = crate::scene3d::validate::validate_scene3d_layers(scene, base_dir);
    for audit in &audits {
        if !audit.strict_pass {
            warnings.push(LintWarning::new(
                "scene3d_strict",
                audit.path.clone(),
                format!(
                    "3D scene '{}' strict oracle failed: {}",
                    audit.src,
                    if audit.failures.is_empty() {
                        "unspecified".to_string()
                    } else {
                        audit.failures.join("; ")
                    }
                ),
                Some("check framing/camera exposure or disable strict for draft renders".into()),
            ));
        }
    }
    audits
}

struct GateProbeResult {
    t: f32,
    issues: Vec<GateLayoutIssue>,
    render: Result<bool, String>,
    snapshot_path: Option<String>,
    snapshot_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct GateStage {
    #[serde(rename = "stage")]
    name: &'static str,
    status: &'static str,
    detail: String,
}

impl GateStage {
    fn new(name: &'static str, status: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status,
            detail: detail.into(),
        }
    }
}

fn summarize_items(items: &[String], label: &str) -> String {
    let mut preview: Vec<String> = items.iter().take(3).cloned().collect();
    if items.len() > 3 {
        preview.push(format!("(+{} more)", items.len() - 3));
    }
    format!("{} {label}: {}", items.len(), preview.join("; "))
}

fn frame_luma_std(rgba: &[u8]) -> f64 {
    let pixels = rgba.as_chunks::<4>().0;
    let n = pixels.len();
    if n == 0 {
        return 0.0;
    }
    // Integer fixed-point Rec.709 luma scaled by 10_000 (max luma = 2_550_000;
    // luma^2 fits in u64 up to ~2.8M pixels per chunk without overflow; accumulate in u128 for total safety).
    let mut sum: u64 = 0;
    let mut sum_sq: u128 = 0;
    for px in pixels {
        let luma = 2126u64 * px[0] as u64 + 7152u64 * px[1] as u64 + 722u64 * px[2] as u64;
        sum += luma;
        sum_sq += (luma * luma) as u128;
    }
    let nf = n as f64;
    let mean = (sum as f64) / (nf * 10_000.0);
    let mean_sq = (sum_sq as f64) / (nf * 100_000_000.0);
    (mean_sq - mean * mean).max(0.0).sqrt()
}

pub(crate) fn cmd_validate(
    input: PathBuf,
    strict_determinism: bool,
    composition: Option<String>,
    error_format: ErrorFormat,
    ignore_unknown: bool,
    check_assets: bool,
    do_fix: bool,
    in_place: bool,
) -> Result<()> {
    require_input(&input, &error_format);

    if do_fix {
        if let Err(e) = compilers::detect(&input) {
            fail(&error_format, "unsupported_format", &format!("{e:#}"), 2);
        }
        let raw = fs::read_to_string(&input)
            .with_context(|| format!("Failed to read input: {}", input.display()))?;
        let Some((fixed, applied)) = fix::fix_json_str(&raw) else {
            fail(
                &error_format,
                "invalid_scene",
                "cannot --fix: input is not valid JSON",
                2,
            );
        };
        if in_place {
            fs::write(&input, &fixed)
                .with_context(|| format!("Failed to write fixed scene: {}", input.display()))?;
        } else {
            print!("{fixed}");
            if !fixed.ends_with('\n') {
                println!();
            }
        }
        match error_format {
            ErrorFormat::Json => {
                let payload = serde_json::json!({ "fixed": applied.len(), "fixes": applied });
                eprintln!("{}", serde_json::to_string_pretty(&payload)?);
            }
            ErrorFormat::Text => {
                for f in &applied {
                    eprintln!("fix: {} {} {} -> {}", f.path, f.field, f.before, f.after);
                }
            }
        }
        if in_place {
            eprintln!(
                "rustren: rewrote {} ({} fix(es))",
                input.display(),
                applied.len()
            );
        }
        return Ok(());
    }

    if !ignore_unknown {
        check_json_unknown_fields(&input, &error_format);
    }
    let (scene, format) = compile_and_validate(&input, composition.as_deref(), &error_format);
    let mut warnings =
        lint::collect_scene_warnings(&scene, strict_determinism, check_assets, input.parent());
    let scene3d_audits = collect_scene3d_audits(&scene, input.parent(), &mut warnings);

    match error_format {
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "valid": true,
                "format": format,
                "schema_version": scene.schema_version,
                "canvas": {
                    "width": scene.canvas.width,
                    "height": scene.canvas.height,
                    "fps": scene.canvas.fps,
                    "duration_secs": scene.canvas.duration_secs,
                },
                "root_layers": scene.layers.len(),
                "warning_count": warnings.len(),
                "warnings": warnings,
                "scene3d": scene3d_audits,
            });
            println!("{}", serde_json::to_string(&payload)?);
        }
        ErrorFormat::Text => {
            for w in &warnings {
                eprintln!("warning: {}", w.to_text());
            }
            for audit in &scene3d_audits {
                println!(
                    "rustren: scene3d {} strict={} clip={}px vis_nan={} exposure_p50={:.2} black={:.1}% blown={:.1}%",
                    audit.path,
                    if audit.strict_pass { "PASS" } else { "FAIL" },
                    audit.clip_border_px,
                    audit.nan_count,
                    audit.y_p50,
                    audit.black_pct,
                    audit.blown_pct
                );
            }
            println!(
                "rustren: valid {} (schema v{}, {}x{} @ {}fps, {:.2}s, {} root layers, {} warning(s))",
                format.to_uppercase(),
                scene.schema_version,
                scene.canvas.width,
                scene.canvas.height,
                scene.canvas.fps,
                scene.canvas.duration_secs,
                scene.layers.len(),
                warnings.len()
            );
        }
    }
    Ok(())
}

pub(crate) fn cmd_gate(
    input: PathBuf,
    allow_warnings: bool,
    strict_determinism: bool,
    frames: u32,
    video: Option<PathBuf>,
    cache_dir: PathBuf,
    composition: Option<String>,
    error_format: ErrorFormat,
    timestamps: Option<Vec<f32>>,
    save_snapshots: Option<PathBuf>,
    do_fix: bool,
    draft: bool,
    max_video_cache_mb: Option<u64>,
    remote: Option<String>,
    remote_key: Option<String>,
) -> Result<()> {
    if do_fix && !is_json_input(&input) {
        fail(
            &error_format,
            "unsupported_format",
            &format!("--fix supports only JSON scene files: {}", input.display()),
            2,
        );
    }
    require_input(&input, &error_format);
    let mut fixes: Vec<AppliedFix> = Vec::new();
    if do_fix {
        let raw = match fs::read_to_string(&input) {
            Ok(raw) => raw,
            Err(e) => fail(
                &error_format,
                "input_error",
                &format!("Failed to read input: {}: {e}", input.display()),
                1,
            ),
        };
        let Some((fixed, applied)) = fix::fix_json_str(&raw) else {
            fail(
                &error_format,
                "invalid_scene",
                "cannot --fix: input is not valid JSON",
                2,
            );
        };
        if !applied.is_empty()
            && let Err(e) = fs::write(&input, &fixed)
        {
            fail(
                &error_format,
                "input_error",
                &format!("Failed to write fixed scene: {}: {e}", input.display()),
                1,
            );
        }
        if let Err(e) = lint::validate_no_unknown_fields(&fixed) {
            fail(
                &error_format,
                "invalid_scene",
                &gate_error_message(&input, &e),
                2,
            );
        }
        fixes = applied;
    } else {
        check_json_unknown_fields(&input, &error_format);
    }

    let started = Instant::now();
    let (mut scene, _format) = compile_and_validate(&input, composition.as_deref(), &error_format);
    // Lint against the authored full-resolution scene so --draft downscaling
    // does not shrink font sizes into false-positive warnings.
    let mut warnings =
        lint::collect_scene_warnings(&scene, strict_determinism, true, input.parent());
    if draft {
        scene.apply_draft_preview(480, 12);
    }

    let mut explicit_times = timestamps;
    if let Some(times) = &explicit_times {
        for &ts in times {
            if !ts.is_finite() || ts < 0.0 || ts > scene.canvas.duration_secs {
                fail(
                    &error_format,
                    "invalid_scene",
                    &format!(
                        "invalid --t timestamp {ts}: must be finite and within 0..={:.3} (canvas.duration_secs)",
                        scene.canvas.duration_secs
                    ),
                    2,
                );
            }
        }
    }
    let explicit_times: Option<Vec<f32>> = explicit_times.take().and_then(|mut times| {
        if times.is_empty() {
            None
        } else {
            times.sort_by(|a, b| a.total_cmp(b));
            Some(times)
        }
    });
    let probe_times: Vec<f32> = if let Some(times) = explicit_times {
        times
    } else {
        let n = frames.max(1) as usize;
        let fps = scene.canvas.fps.max(1) as f32;
        let duration = scene.canvas.duration_secs.max(1.0 / fps);
        let last_t = (duration - 1.0 / fps).max(0.0);
        (0..n)
            .map(|i| (duration * (i as f32 + 0.5) / n as f32).min(last_t))
            .collect()
    };
    let remote_worker: Option<(crate::remote::RemoteTarget, crate::remote::BundlePackResult)> =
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
            Some((target, bundle))
        } else {
            None
        };

    let mut stages = vec![GateStage::new(
        "schema",
        "PASS",
        format!(
            "{}x{} @ {}fps, {:.2}s, {} layers",
            scene.canvas.width,
            scene.canvas.height,
            scene.canvas.fps,
            scene.canvas.duration_secs,
            scene.layers.len()
        ),
    )];

    let scene3d_audits = collect_scene3d_audits(&scene, input.parent(), &mut warnings);
    let warning_texts: Vec<String> = warnings.iter().map(|w| w.to_text()).collect();
    stages.push(if warning_texts.is_empty() {
        GateStage::new("lint", "PASS", "0 warnings")
    } else {
        GateStage::new(
            "lint",
            if allow_warnings { "WARN" } else { "FAIL" },
            summarize_items(&warning_texts, "warning(s)"),
        )
    });

    let max_video_cache_bytes =
        max_video_cache_mb.map(|mb| (mb as usize).saturating_mul(1024 * 1024));

    // Overlap optional video QA (FFmpeg subprocesses) with asset loading + parallel frame probes.
    let (probe_stages, video_stage, layout_issues, snapshots) = std::thread::scope(|s| {
        let video_handle = video.as_deref().map(|video_path| {
            s.spawn(move || match qa::run_qa_silent(video_path) {
                Ok(r) => GateStage::new(
                    "video",
                    match r.verdict {
                        "FAIL" => "FAIL",
                        "WARN" => "WARN",
                        _ => "PASS",
                    },
                    format!(
                        "{} ({}x{}, {:.2}s{})",
                        r.verdict,
                        r.width,
                        r.height,
                        r.duration_sec,
                        if r.has_audio { ", audio" } else { "" }
                    ),
                ),
                Err(e) => GateStage::new("video", "FAIL", format!("{e:#}")),
            })
        });

        let mut local_stages = Vec::new();
        let mut all_layout_issues: Vec<GateLayoutIssue> = Vec::new();
        let mut all_snapshots: Vec<String> = Vec::new();
        match AssetStore::load_for_scene_with_budget(
            &scene,
            Path::new(&cache_dir),
            input.parent(),
            max_video_cache_bytes,
        ) {
            Ok(assets) => {
                let n = probe_times.len();
                if let Some((target, bundle)) = remote_worker.as_ref() {
                    let layout_results: Vec<(f32, Vec<GateLayoutIssue>)> = probe_times
                        .par_iter()
                        .map(|&t| {
                            let issues = renderer::diagnose_layout_at_time(&scene, &assets, t)
                                .map(|list| {
                                    list.into_iter()
                                        .map(|diag| GateLayoutIssue { t, diag })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            (t, issues)
                        })
                        .collect();
                    let mut layout_issues: Vec<GateLayoutIssue> = Vec::new();
                    for (_, issues) in layout_results {
                        layout_issues.extend(issues);
                    }
                    let single_snapshot = save_snapshots.as_ref().is_some_and(|base| {
                        n == 1
                            && base
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    });
                    let mut temp_root: Option<PathBuf> = None;
                    let output_path = match save_snapshots.as_ref() {
                        Some(base) if single_snapshot => base.clone(),
                        Some(base) => {
                            let _ = fs::create_dir_all(base);
                            if n == 1 {
                                base.join(format!("frame_00_{:.2}s.png", probe_times[0]))
                            } else {
                                base.clone()
                            }
                        }
                        None => {
                            let stamp = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_nanos())
                                .unwrap_or(0);
                            let dir = std::env::temp_dir().join(format!(
                                "rustren_gate_remote_{}_{}",
                                std::process::id(),
                                stamp
                            ));
                            let out = if n == 1 {
                                dir.join("frame_00.png")
                            } else {
                                dir.clone()
                            };
                            temp_root = Some(dir);
                            out
                        }
                    };
                    let times = probe_times
                        .iter()
                        .map(|t| format!("{t:.2}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    match crate::remote::remote_snapshot(
                        target,
                        &bundle.zip_bytes,
                        &probe_times,
                        false,
                        None,
                        draft,
                        composition.as_deref(),
                        &output_path,
                    ) {
                        Ok(res) => {
                            let mut paths = res.output_paths;
                            let mut blank = Vec::new();
                            for (idx, path) in paths.iter().enumerate() {
                                if let Ok(img) = image::open(path) {
                                    let rgba = img.to_rgba8();
                                    if frame_luma_std(rgba.as_raw()) < 1.0 {
                                        blank.push(probe_times.get(idx).copied().unwrap_or(0.0));
                                    }
                                }
                            }
                            paths.sort();
                            let frames_status = if !blank.is_empty() && blank.len() == n {
                                "FAIL"
                            } else if !blank.is_empty() {
                                "WARN"
                            } else {
                                "PASS"
                            };
                            local_stages.push(GateStage::new(
                                "frames",
                                frames_status,
                                format!(
                                    "{n}/{n} rendered remotely (t={times}), {} blank",
                                    blank.len()
                                ),
                            ));
                            let layout_texts: Vec<String> = layout_issues
                                .iter()
                                .map(|issue| format!("t={:.2}s: {}", issue.t, issue.diag.message))
                                .collect();
                            local_stages.push(if layout_texts.is_empty() {
                                GateStage::new("layout", "PASS", "0 overlap/clipping issues")
                            } else {
                                GateStage::new(
                                    "layout",
                                    "WARN",
                                    summarize_items(&layout_texts, "overlap/clipping issue(s)"),
                                )
                            });
                            all_layout_issues = layout_issues;
                            if save_snapshots.is_some() {
                                let mut snapshots: Vec<String> = paths
                                    .into_iter()
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .collect();
                                snapshots.sort();
                                all_snapshots = snapshots;
                            }
                        }
                        Err(e) => {
                            local_stages.push(GateStage::new(
                                "frames",
                                "FAIL",
                                format!("remote snapshot failed: {e:#}"),
                            ));
                            let layout_texts: Vec<String> = layout_issues
                                .iter()
                                .map(|issue| format!("t={:.2}s: {}", issue.t, issue.diag.message))
                                .collect();
                            local_stages.push(if layout_texts.is_empty() {
                                GateStage::new("layout", "PASS", "0 overlap/clipping issues")
                            } else {
                                GateStage::new(
                                    "layout",
                                    "WARN",
                                    summarize_items(&layout_texts, "overlap/clipping issue(s)"),
                                )
                            });
                            all_layout_issues = layout_issues;
                        }
                    }
                    if let Some(dir) = temp_root {
                        let _ = fs::remove_dir_all(dir);
                    }
                } else {
                    let mut snapshot_setup_error: Option<String> = None;
                    let snapshot_targets: Option<Vec<PathBuf>> =
                        save_snapshots.as_ref().map(|base| {
                            let single_file = n == 1
                                && base
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .is_some_and(|e| e.eq_ignore_ascii_case("png"));
                            if single_file {
                                if let Some(parent) = base.parent()
                                    && !parent.as_os_str().is_empty()
                                    && let Err(e) = fs::create_dir_all(parent)
                                {
                                    snapshot_setup_error =
                                        Some(format!("create {}: {e}", parent.display()));
                                }
                                vec![base.clone()]
                            } else {
                                if let Err(e) = fs::create_dir_all(base) {
                                    snapshot_setup_error =
                                        Some(format!("create {}: {e}", base.display()));
                                }
                                probe_times
                                    .iter()
                                    .enumerate()
                                    .map(|(idx, t)| {
                                        base.join(format!("frame_{idx:02}_{t:.2}s.png"))
                                    })
                                    .collect()
                            }
                        });

                    let results: Vec<GateProbeResult> = probe_times
                        .par_iter()
                        .enumerate()
                        .map(|(idx, &t)| {
                            let issues = renderer::diagnose_layout_at_time(&scene, &assets, t)
                                .map(|list| {
                                    list.into_iter()
                                        .map(|diag| GateLayoutIssue { t, diag })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            let mut snapshot_path = None;
                            let mut snapshot_error = None;
                            let render_res =
                                match renderer::render_frame_at_time(&scene, &assets, t) {
                                    Ok(rgba) => {
                                        let is_blank = frame_luma_std(&rgba) < 1.0;
                                        if let Some(targets) = &snapshot_targets
                                            && snapshot_setup_error.is_none()
                                        {
                                            let target = &targets[idx];
                                            let saved = premul_to_rgba_image(
                                                scene.canvas.width,
                                                scene.canvas.height,
                                                rgba,
                                            )
                                            .and_then(|img| {
                                                img.save(target).with_context(|| {
                                                    format!("write {}", target.display())
                                                })
                                            });
                                            match saved {
                                                Ok(()) => {
                                                    snapshot_path =
                                                        Some(target.to_string_lossy().into_owned())
                                                }
                                                Err(e) => {
                                                    snapshot_error = Some(format!(
                                                        "t={t:.2}s snapshot {}: {e:#}",
                                                        target.display()
                                                    ))
                                                }
                                            }
                                        }
                                        Ok(is_blank)
                                    }
                                    Err(e) => Err(format!("t={t:.2}s: {e:#}")),
                                };
                            GateProbeResult {
                                t,
                                issues,
                                render: render_res,
                                snapshot_path,
                                snapshot_error,
                            }
                        })
                        .collect();

                    let (mut blank, mut layout_issues) = (Vec::new(), Vec::new());
                    let mut saved_pairs: Vec<(f32, String)> = Vec::new();
                    let (mut rendered, mut error) = (0usize, None);
                    let mut snapshot_errors: Vec<String> = Vec::new();
                    if let Some(e) = snapshot_setup_error {
                        snapshot_errors.push(e);
                    }
                    for result in results {
                        layout_issues.extend(result.issues);
                        match result.render {
                            Ok(is_blank) => {
                                rendered += 1;
                                if is_blank {
                                    blank.push(result.t);
                                }
                                if let Some(path) = result.snapshot_path {
                                    saved_pairs.push((result.t, path));
                                }
                                if let Some(e) = result.snapshot_error {
                                    snapshot_errors.push(e);
                                }
                            }
                            Err(e) => {
                                if error.is_none() {
                                    error = Some(e);
                                }
                            }
                        }
                    }
                    saved_pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let snapshots: Vec<String> =
                        saved_pairs.into_iter().map(|(_, path)| path).collect();
                    let frames_status = if error.is_some()
                        || !snapshot_errors.is_empty()
                        || (rendered > 0 && blank.len() == rendered)
                    {
                        "FAIL"
                    } else if !blank.is_empty() {
                        "WARN"
                    } else {
                        "PASS"
                    };
                    let times = probe_times
                        .iter()
                        .map(|t| format!("{t:.2}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    local_stages.push(GateStage::new(
                        "frames",
                        frames_status,
                        match error {
                            Some(e) => format!("render failed: {e}"),
                            None => {
                                let mut detail = format!(
                                    "{rendered}/{n} rendered (t={times}), {} blank",
                                    blank.len()
                                );
                                if !snapshot_errors.is_empty() {
                                    detail.push_str(&format!(
                                        "; snapshot save failed: {}",
                                        snapshot_errors.join("; ")
                                    ));
                                }
                                detail
                            }
                        },
                    ));
                    let layout_texts: Vec<String> = layout_issues
                        .iter()
                        .map(|issue| format!("t={:.2}s: {}", issue.t, issue.diag.message))
                        .collect();
                    local_stages.push(if layout_texts.is_empty() {
                        GateStage::new("layout", "PASS", "0 overlap/clipping issues")
                    } else {
                        GateStage::new(
                            "layout",
                            "WARN",
                            summarize_items(&layout_texts, "overlap/clipping issue(s)"),
                        )
                    });
                    all_layout_issues = layout_issues;
                    all_snapshots = snapshots;
                }
            }
            Err(e) => local_stages.push(GateStage::new("assets", "FAIL", format!("{e:#}"))),
        }

        let v_stage = video_handle.map(|h| {
            h.join()
                .unwrap_or_else(|_| GateStage::new("video", "FAIL", "video QA worker panicked"))
        });
        (local_stages, v_stage, all_layout_issues, all_snapshots)
    });

    stages.extend(probe_stages);
    if let Some(vs) = video_stage {
        stages.push(vs);
    }

    let verdict = if stages.iter().any(|s| s.status == "FAIL") {
        "FAIL"
    } else if stages.iter().any(|s| s.status == "WARN") {
        "WARN"
    } else {
        "PASS"
    };
    let elapsed = started.elapsed().as_secs_f32();
    match error_format {
        ErrorFormat::Text => {
            println!("rustren gate: {verdict} in {elapsed:.2}s");
            for s in &stages {
                println!("  {:<5} {:<8} {}", s.status, s.name, s.detail);
            }
        }
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "ok": verdict != "FAIL",
                "verdict": verdict,
                "elapsed_secs": elapsed,
                "stages": stages,
                "fixes": fixes,
                "warnings": warnings,
                "scene3d": scene3d_audits,
                "layout_issues": layout_issues,
                "snapshots": snapshots,
            });
            println!("{}", serde_json::to_string(&payload).unwrap());
        }
    }
    if verdict == "FAIL" {
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_items_truncates_after_three() {
        let short = vec!["a".to_string(), "b".to_string()];
        assert_eq!(summarize_items(&short, "issue(s)"), "2 issue(s): a; b");

        let long = vec![
            "a".to_string(),
            "b".to_string(),
            "c".to_string(),
            "d".to_string(),
            "e".to_string(),
        ];
        assert_eq!(
            summarize_items(&long, "issue(s)"),
            "5 issue(s): a; b; c; (+2 more)"
        );
    }

    #[test]
    fn frame_luma_std_distinguishes_flat_and_contrast_frames() {
        assert_eq!(frame_luma_std(&[]), 0.0);

        let flat: Vec<u8> = [40u8, 80, 120, 255].repeat(16);
        assert!(frame_luma_std(&flat) < 1e-6);

        let mut contrast = Vec::with_capacity(16 * 4);
        for i in 0..16 {
            let v = if i % 2 == 0 { 0u8 } else { 255u8 };
            contrast.extend_from_slice(&[v, v, v, 255]);
        }
        assert!(frame_luma_std(&contrast) > 100.0);
    }

    #[test]
    fn collect_scene3d_audits_skips_scenes_without_3d_layers() {
        let scene: crate::schema::Scene = serde_json::from_str(
            r##"{"schema_version":"1.2","canvas":{"width":320,"height":180,"fps":24,"duration_secs":1.0},"layers":[{"type":"rect","x":0,"y":0,"width":40,"height":40,"color":"#FFFFFF"}]}"##,
        )
        .unwrap();
        let mut warnings = Vec::new();
        let audits = collect_scene3d_audits(&scene, None, &mut warnings);
        assert!(audits.is_empty());
        assert!(warnings.is_empty());
    }
}
