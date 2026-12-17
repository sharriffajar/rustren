use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::assets::AssetStore;
use crate::cli::{
    ErrorFormat, check_json_unknown_fields, compile_and_validate, fail, require_input,
};
use crate::{compilers, fix, lint, qa, renderer};

#[derive(Debug, Clone, Serialize)]
struct GateStage {
    #[serde(rename = "stage")]
    name: &'static str,
    status: &'static str,
    detail: String,
}

impl GateStage {
    fn new(name: &'static str, status: &'static str, detail: impl Into<String>) -> Self {
        Self { name, status, detail: detail.into() }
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
        let compiler = match compilers::detect(&input) {
            Ok(c) => c,
            Err(e) => fail(&error_format, "unsupported_format", &format!("{e:#}"), 2),
        };
        let raw = fs::read_to_string(&input)
            .with_context(|| format!("Failed to read input: {}", input.display()))?;
        let (fixed, applied) = if compiler.format_name() == "html" {
            fix::fix_html_str(&raw)
        } else {
            let Some(res) = fix::fix_json_str(&raw) else {
                fail(&error_format, "invalid_scene", "cannot --fix: input is not valid JSON", 2);
            };
            res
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
            eprintln!("rustren: rewrote {} ({} fix(es))", input.display(), applied.len());
        }
        return Ok(());
    }

    if !ignore_unknown {
        check_json_unknown_fields(&input, &error_format);
    }
    let (scene, format) = compile_and_validate(&input, composition.as_deref(), &error_format);
    let html_raw = (format == "html")
        .then(|| {
            fs::read_to_string(&input)
                .with_context(|| format!("Failed to read input: {}", input.display()))
        })
        .transpose()?;
    let mut warnings = lint::collect_scene_warnings(
        &scene,
        strict_determinism,
        check_assets,
        input.parent(),
        html_raw.as_deref(),
    );
    let scene3d_audits = crate::scene3d::validate::validate_scene3d_layers(&scene, input.parent());
    for audit in &scene3d_audits {
        if !audit.strict_pass {
            warnings.push(lint::LintWarning::new(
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
            println!("{}", serde_json::to_string_pretty(&payload)?);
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
) -> Result<()> {
    require_input(&input, &error_format);
    check_json_unknown_fields(&input, &error_format);
    let started = Instant::now();
    let (scene, format) = compile_and_validate(&input, composition.as_deref(), &error_format);
    let html_raw = (format == "html")
        .then(|| {
            fs::read_to_string(&input)
                .with_context(|| format!("Failed to read input: {}", input.display()))
        })
        .transpose()?;

    let mut stages = vec![GateStage::new(
        "schema",
        "PASS",
        format!(
            "{}x{} @ {}fps, {:.2}s, {} layers",
            scene.canvas.width, scene.canvas.height, scene.canvas.fps, scene.canvas.duration_secs, scene.layers.len()
        ),
    )];

    let warnings: Vec<String> = lint::collect_scene_warnings(
        &scene,
        strict_determinism,
        true,
        input.parent(),
        html_raw.as_deref(),
    )
    .into_iter()
    .map(|w| w.to_text())
    .collect();
    stages.push(if warnings.is_empty() {
        GateStage::new("lint", "PASS", "0 warnings")
    } else {
        GateStage::new(
            "lint",
            if allow_warnings { "WARN" } else { "FAIL" },
            summarize_items(&warnings, "warning(s)"),
        )
    });

    // Overlap optional video QA (FFmpeg subprocesses) with asset loading + parallel frame probes.
    let (probe_stages, video_stage) = std::thread::scope(|s| {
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
        match AssetStore::load_for_scene_with_budget(
            &scene,
            Path::new(&cache_dir),
            input.parent(),
            None,
        ) {
            Ok(assets) => {
                let n = frames.max(1) as usize;
                let fps = scene.canvas.fps.max(1) as f32;
                let duration = scene.canvas.duration_secs.max(1.0 / fps);
                let last_t = (duration - 1.0 / fps).max(0.0);
                let probe_times: Vec<f32> = (0..n)
                    .map(|i| (duration * (i as f32 + 0.5) / n as f32).min(last_t))
                    .collect();

                let results: Vec<(f32, Vec<String>, Result<bool, String>)> = probe_times
                    .par_iter()
                    .map(|&t| {
                        let diags = renderer::diagnose_layout_at_time(&scene, &assets, t)
                            .map(|list| {
                                list.into_iter()
                                    .map(|d| format!("t={t:.2}s: {}", d.message))
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        let render_res = match renderer::render_frame_at_time(&scene, &assets, t) {
                            Ok(rgba) => Ok(frame_luma_std(&rgba) < 1.0),
                            Err(e) => Err(format!("t={t:.2}s: {e:#}")),
                        };
                        (t, diags, render_res)
                    })
                    .collect();

                let (mut blank, mut layout_issues) = (Vec::new(), Vec::new());
                let (mut rendered, mut error) = (0usize, None);
                for (t, diags, render_res) in results {
                    layout_issues.extend(diags);
                    match render_res {
                        Ok(is_blank) => {
                            rendered += 1;
                            if is_blank {
                                blank.push(t);
                            }
                        }
                        Err(e) => {
                            error = Some(e);
                            break;
                        }
                    }
                }
                let status = if error.is_some() || (rendered > 0 && blank.len() == rendered) {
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
                    status,
                    match error {
                        Some(e) => format!("render failed: {e}"),
                        None => format!("{rendered}/{n} rendered (t={times}), {} blank", blank.len()),
                    },
                ));
                local_stages.push(if layout_issues.is_empty() {
                    GateStage::new("layout", "PASS", "0 overlap/clipping issues")
                } else {
                    GateStage::new(
                        "layout",
                        "WARN",
                        summarize_items(&layout_issues, "overlap/clipping issue(s)"),
                    )
                });
            }
            Err(e) => local_stages.push(GateStage::new("assets", "FAIL", format!("{e:#}"))),
        }

        let v_stage = video_handle.map(|h| {
            h.join()
                .unwrap_or_else(|_| GateStage::new("video", "FAIL", "video QA worker panicked"))
        });
        (local_stages, v_stage)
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
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        }
    }
    if verdict == "FAIL" {
        std::process::exit(1);
    }
    Ok(())
}
