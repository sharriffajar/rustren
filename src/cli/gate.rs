use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::assets::AssetStore;
use crate::cli::{
    ErrorFormat, check_json_unknown_fields, emit_validate_error, fail, require_input,
};
use crate::{capabilities, compilers, fix, lint, qa, renderer, source_map};

#[derive(Debug, Clone)]
struct GateStage {
    name: &'static str,
    status: &'static str, // "PASS" | "WARN" | "FAIL"
    detail: String,
}

/// Standard deviation of per-pixel luma (0..255). Used by `gate` to catch a
/// frame that rasterized to a single flat colour, i.e. nothing visible.
fn frame_luma_std(rgba: &[u8]) -> f64 {
    let n = rgba.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    for px in rgba.chunks_exact(4) {
        let luma = 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
        sum += luma;
        sum_sq += luma * luma;
    }
    let n = n as f64;
    let mean = sum / n;
    (sum_sq / n - mean * mean).max(0.0).sqrt()
}

pub(crate) fn cmd_validate(
    input: PathBuf,
    strict_determinism: bool,
    composition: Option<String>,
    error_format: ErrorFormat,
    ignore_unknown: bool,
    check_assets: bool,
    fix: bool,
    in_place: bool,
) -> Result<()> {
    let base_dir = input.parent();
    require_input(&input, &error_format);
    let compiler = match compilers::detect(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "unsupported_format", &format!("{e:#}"), 2),
    };

    // --fix: rewrite (or print) safe corrections before validating the rest.
    if fix {
        let raw = fs::read_to_string(&input)
            .with_context(|| format!("Failed to read input: {}", input.display()))?;
        let (fixed, applied) = if compiler.format_name() == "html" {
            fix::fix_html_str(&raw)
        } else {
            let Some((fixed, applied)) = fix::fix_json_str(&raw) else {
                emit_validate_error(&error_format, "cannot --fix: input is not valid JSON")?;
                std::process::exit(2);
            };
            (fixed, applied)
        };
        if in_place {
            fs::write(&input, &fixed)
                .with_context(|| format!("Failed to write fixed scene: {}", input.display()))?;
        } else {
            // Files that were already clean are echoed byte-for-byte; only
            // add a trailing newline when the output has none (pretty JSON).
            print!("{fixed}");
            if !fixed.ends_with('\n') {
                println!();
            }
        }
        match error_format {
            ErrorFormat::Json => {
                let payload = serde_json::json!({
                    "fixed": applied.len(),
                    "fixes": applied.iter().map(|f| serde_json::json!({
                        "path": f.path,
                        "field": f.field,
                        "before": f.before,
                        "after": f.after,
                    })).collect::<Vec<_>>(),
                });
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

    // Unknown-field validation needs the raw source. HTML scenes are
    // checked structurally by the compiler, so only JSON is pre-scanned.
    if !ignore_unknown {
        check_json_unknown_fields(&input, &error_format);
    }

    let mut compiled = match compiler.compile(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "invalid_scene", &format!("{e:#}"), 2),
    };
    let scene = compiled.as_static_mut();
    if let Some(comp_name) = composition
        && let Err(e) = scene.apply_profile(&comp_name)
    {
        fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
    }
    if let Err(e) = capabilities::validate_scene_capabilities(scene) {
        fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
    }

    let mut structured = lint::collect_lint_warnings_structured(scene);
    if strict_determinism {
        structured.extend(lint::collect_determinism_warnings_structured(scene));
    }
    if check_assets {
        structured.extend(lint::check_local_assets(scene, base_dir));
    }
    if compiler.format_name() == "html" {
        let raw = fs::read_to_string(&input)
            .with_context(|| format!("Failed to read input: {}", input.display()))?;
        for issue in source_map::lint_html_source(&raw) {
            structured.push(lint::LintWarning {
                code: issue.code,
                path: issue.path,
                message: issue.message,
                fix: issue.fix,
                affected_paths: Vec::new(),
            });
        }
    }

    match error_format {
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "valid": true,
                "format": compiler.format_name(),
                "schema_version": scene.schema_version,
                "canvas": {
                    "width": scene.canvas.width,
                    "height": scene.canvas.height,
                    "fps": scene.canvas.fps,
                    "duration_secs": scene.canvas.duration_secs,
                },
                "root_layers": scene.layers.len(),
                "warning_count": structured.len(),
                "warnings": structured.iter().map(|w| serde_json::json!({
                    "code": w.code,
                    "path": w.path,
                    "message": w.message,
                    "fix": w.fix,
                    "affected_paths": w.affected_paths,
                })).collect::<Vec<_>>(),
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        ErrorFormat::Text => {
            for w in &structured {
                eprintln!("warning: {}", w.to_text());
            }
            println!(
                "rustren: valid {} (schema v{}, {}x{} @ {}fps, {:.2}s, {} root layers, {} warning(s))",
                compiler.format_name().to_uppercase(),
                scene.schema_version,
                scene.canvas.width,
                scene.canvas.height,
                scene.canvas.fps,
                scene.canvas.duration_secs,
                scene.layers.len(),
                structured.len()
            );
        }
    }
    Ok(())
}

pub(crate) fn cmd_gate(
    input: PathBuf,
    allow_warnings: bool,
    frames: u32,
    video: Option<PathBuf>,
    cache_dir: PathBuf,
    composition: Option<String>,
    error_format: ErrorFormat,
) -> Result<()> {
    require_input(&input, &error_format);
    check_json_unknown_fields(&input, &error_format);
    let started = Instant::now();
    let mut stages: Vec<GateStage> = Vec::new();

    let compiler = match compilers::detect(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "unsupported_format", &format!("{e:#}"), 2),
    };
    let mut compiled = match compiler.compile(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "invalid_scene", &format!("{e:#}"), 2),
    };
    if let Some(name) = composition.as_deref() {
        let scene = compiled.as_static_mut();
        if let Err(e) = scene.apply_profile(name) {
            fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
        }
    }
    let scene = compiled.as_static();
    if let Err(e) = capabilities::validate_scene_capabilities(scene) {
        fail(&error_format, "invalid_scene", &format!("{e:#}"), 2);
    }
    stages.push(GateStage {
        name: "schema",
        status: "PASS",
        detail: format!(
            "{}x{} @ {}fps, {:.2}s, {} layers",
            scene.canvas.width,
            scene.canvas.height,
            scene.canvas.fps,
            scene.canvas.duration_secs,
            scene.layers.len()
        ),
    });

    // Lint warnings gate by default; `--allow-warnings` keeps them advisory.
    let warnings = lint::collect_lint_warnings_structured(scene);
    if warnings.is_empty() {
        stages.push(GateStage {
            name: "lint",
            status: "PASS",
            detail: "0 warnings".to_string(),
        });
    } else {
        let mut preview: Vec<String> = warnings.iter().take(3).map(|w| w.to_text()).collect();
        if warnings.len() > 3 {
            preview.push(format!("(+{} more)", warnings.len() - 3));
        }
        stages.push(GateStage {
            name: "lint",
            status: if allow_warnings { "WARN" } else { "FAIL" },
            detail: format!("{} warning(s): {}", warnings.len(), preview.join("; ")),
        });
    }

    // Frame probe: a scene that rasterizes blank everywhere cannot pass.
    match AssetStore::load_for_scene_with_budget(scene, Path::new(&cache_dir), input.parent(), None)
    {
        Ok(assets) => {
            let n = frames.max(1) as usize;
            let fps = scene.canvas.fps.max(1) as f32;
            let duration = scene.canvas.duration_secs.max(1.0 / fps);
            let last_t = (duration - 1.0 / fps).max(0.0);
            let mut probe_times: Vec<f32> = Vec::new();
            let mut blank: Vec<f32> = Vec::new();
            let mut layout_issues: Vec<String> = Vec::new();
            let mut rendered = 0usize;
            let mut error: Option<String> = None;
            for i in 0..n {
                let t = (duration * (i as f32 + 0.5) / n as f32).min(last_t);
                probe_times.push(t);
                if let Ok(diags) = renderer::diagnose_layout_at_time(scene, &assets, t) {
                    for diag in diags {
                        layout_issues.push(format!("t={t:.2}s: {}", diag.message));
                    }
                }
                match renderer::render_frame_at_time(scene, &assets, t) {
                    Ok(rgba) => {
                        rendered += 1;
                        if frame_luma_std(&rgba) < 1.0 {
                            blank.push(t);
                        }
                    }
                    Err(e) => {
                        error = Some(format!("t={t:.2}s: {e:#}"));
                        break;
                    }
                }
            }
            let all_blank = rendered > 0 && blank.len() == rendered;
            let status = if error.is_some() || all_blank {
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
            stages.push(GateStage {
                name: "frames",
                status,
                detail: match error {
                    Some(e) => format!("render failed: {e}"),
                    None => format!(
                        "{rendered}/{n} rendered (t={times}), {} blank",
                        blank.len()
                    ),
                },
            });
            if layout_issues.is_empty() {
                stages.push(GateStage {
                    name: "layout",
                    status: "PASS",
                    detail: "0 overlap/clipping issues".to_string(),
                });
            } else {
                let mut preview: Vec<String> = layout_issues.iter().take(3).cloned().collect();
                if layout_issues.len() > 3 {
                    preview.push(format!("(+{} more)", layout_issues.len() - 3));
                }
                stages.push(GateStage {
                    name: "layout",
                    status: "WARN",
                    detail: format!(
                        "{} overlap/clipping issue(s): {}",
                        layout_issues.len(),
                        preview.join("; ")
                    ),
                });
            }
        }
        Err(e) => stages.push(GateStage {
            name: "assets",
            status: "FAIL",
            detail: format!("{e:#}"),
        }),
    }

    if let Some(video_path) = video.as_deref() {
        match qa::run_qa(video_path, false) {
            Ok(report) => {
                let status = match report.verdict {
                    "FAIL" => "FAIL",
                    "WARN" => "WARN",
                    _ => "PASS",
                };
                stages.push(GateStage {
                    name: "video",
                    status,
                    detail: format!(
                        "{} ({}x{}, {:.2}s{})",
                        report.verdict,
                        report.width,
                        report.height,
                        report.duration_sec,
                        if report.has_audio { ", audio" } else { "" }
                    ),
                });
            }
            Err(e) => stages.push(GateStage {
                name: "video",
                status: "FAIL",
                detail: format!("{e:#}"),
            }),
        }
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
            for stage in &stages {
                println!("  {:<5} {:<8} {}", stage.status, stage.name, stage.detail);
            }
        }
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "ok": verdict != "FAIL",
                "verdict": verdict,
                "elapsed_secs": elapsed,
                "stages": stages.iter().map(|s| serde_json::json!({
                    "stage": s.name,
                    "status": s.status,
                    "detail": s.detail,
                })).collect::<Vec<_>>(),
            });
            println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        }
    }
    if verdict == "FAIL" {
        std::process::exit(1);
    }
    Ok(())
}
