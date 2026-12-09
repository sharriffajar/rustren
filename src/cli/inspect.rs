use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};

use crate::assets::AssetStore;
use crate::cli::render::premul_to_rgba_image;
use crate::cli::{ErrorFormat, check_json_unknown_fields, emit_error, fail, require_input};
use crate::{capabilities, compilers, examples_cmd, renderer, structdiff};

/// Print either the example listing or a single example's source.
pub(crate) fn run_examples(
    name: Option<&str>,
    tag: Option<&str>,
    format: &ErrorFormat,
) -> Result<()> {
    if let Some(name) = name {
        let Some(example) = examples_cmd::find(name) else {
            let message = format!(
                "unknown example '{}'; run `rustren examples` to list {} examples",
                name,
                examples_cmd::EXAMPLES.len()
            );
            emit_error(format, "unknown_example", &message)?;
            std::process::exit(2);
        };
        match format {
            // Source goes to stdout unchanged so it can be piped straight to a file.
            ErrorFormat::Text => print!("{}", example.source),
            ErrorFormat::Json => {
                let payload = serde_json::json!({
                    "name": example.name,
                    "description": example.description,
                    "format": example.format,
                    "tags": example.tags,
                    "source": example.source,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            }
        }
        return Ok(());
    }

    let listed = examples_cmd::by_tag(tag);

    // Unknown tags are a typo, not an empty result; fail so agents notice.
    if tag.is_some() && listed.is_empty() {
        let message = format!(
            "no example has tag '{}'; available tags: {}",
            tag.unwrap_or_default(),
            examples_cmd::all_tags().join(", ")
        );
        emit_error(format, "unknown_example_tag", &message)?;
        std::process::exit(2);
    }

    match format {
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "count": listed.len(),
                "tags": examples_cmd::all_tags(),
                "examples": listed.iter().map(|e| serde_json::json!({
                    "name": e.name,
                    "description": e.description,
                    "format": e.format,
                    "tags": e.tags,
                })).collect::<Vec<_>>(),
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        ErrorFormat::Text => {
            for example in &listed {
                println!(
                    "{} ({}) - {}",
                    example.name, example.format, example.description
                );
            }
            println!(
                "\n{} example(s). Print one with `rustren examples <name>`; tags: {}",
                listed.len(),
                examples_cmd::all_tags().join(", ")
            );
        }
    }
    Ok(())
}

pub(crate) fn cmd_layout(
    input: PathBuf,
    t: f32,
    cache_dir: PathBuf,
    composition: Option<String>,
    diagnose: bool,
    error_format: ErrorFormat,
) -> Result<()> {
    require_input(&input, &error_format);
    check_json_unknown_fields(&input, &error_format);
    let compiler = match compilers::detect(&input) {
        Ok(c) => c,
        Err(e) => fail(&error_format, "unsupported_format", &format!("{e:#}"), 2),
    };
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
    let base_dir = input.parent();
    let assets = match AssetStore::load_for_scene_with_base(scene, Path::new(&cache_dir), base_dir)
    {
        Ok(a) => a,
        Err(e) => fail(&error_format, "missing_asset", &format!("{e:#}"), 1),
    };
    let layout = match renderer::inspect_layout_at_time(scene, &assets, t) {
        Ok(l) => l,
        Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
    };
    if diagnose {
        let diagnostics = match renderer::diagnose_layout_at_time(scene, &assets, t) {
            Ok(d) => d,
            Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
        };
        eprintln!(
            "rustren: layout diagnostics: {} issue(s) found",
            diagnostics.len()
        );
        let out = serde_json::json!({
            "layout": layout,
            "diagnostics": diagnostics,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        println!("{}", serde_json::to_string_pretty(&layout).unwrap());
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct DiffReport {
    pub(crate) mae: f64,
    pub(crate) rmse: f64,
    pub(crate) changed_pct: f64,
}

#[allow(dead_code)]
pub(crate) fn run_diff(
    baseline: &Path,
    current: &Path,
    t: f32,
    threshold: f32,
    out: Option<&Path>,
    cache_dir: &Path,
) -> Result<DiffReport> {
    run_diff_with_budget(baseline, current, t, threshold, out, cache_dir, None)
}

pub(crate) fn run_diff_with_budget(
    baseline: &Path,
    current: &Path,
    t: f32,
    _threshold: f32,
    out: Option<&Path>,
    cache_dir: &Path,
    max_video_cache_bytes: Option<usize>,
) -> Result<DiffReport> {
    let base_compiler = compilers::detect(baseline)?;
    let base_compiled = base_compiler.compile(baseline)?;
    let scene_base = base_compiled.as_static();
    capabilities::validate_scene_capabilities(scene_base)?;
    let assets_base = AssetStore::load_for_scene_with_budget(
        scene_base,
        cache_dir,
        baseline.parent(),
        max_video_cache_bytes,
    )?;
    let rgba_base = renderer::render_frame_at_time(scene_base, &assets_base, t)?;

    let curr_compiler = compilers::detect(current)?;
    let curr_compiled = curr_compiler.compile(current)?;
    let scene_curr = curr_compiled.as_static();
    capabilities::validate_scene_capabilities(scene_curr)?;
    let assets_curr = AssetStore::load_for_scene_with_budget(
        scene_curr,
        cache_dir,
        current.parent(),
        max_video_cache_bytes,
    )?;
    let rgba_curr = renderer::render_frame_at_time(scene_curr, &assets_curr, t)?;

    if scene_base.canvas.width != scene_curr.canvas.width
        || scene_base.canvas.height != scene_curr.canvas.height
    {
        anyhow::bail!(
            "Canvas dimension mismatch: baseline {}x{} vs current {}x{}",
            scene_base.canvas.width,
            scene_base.canvas.height,
            scene_curr.canvas.width,
            scene_curr.canvas.height
        );
    }

    let img_base =
        premul_to_rgba_image(scene_base.canvas.width, scene_base.canvas.height, rgba_base)?;
    let img_curr =
        premul_to_rgba_image(scene_curr.canvas.width, scene_curr.canvas.height, rgba_curr)?;

    let total_channels = (img_base.width() as u64) * (img_base.height() as u64) * 4;
    let mut abs_sum: u64 = 0;
    let mut sq_sum: u128 = 0;
    let mut diff_pixels: u64 = 0;

    let mut diff_img = image::RgbaImage::new(img_base.width(), img_base.height());
    for (x, y, p_out) in diff_img.enumerate_pixels_mut() {
        let a = img_base.get_pixel(x, y);
        let b = img_curr.get_pixel(x, y);
        let mut px_diff: u32 = 0;
        for c in 0..4 {
            let d = (a[c] as i32 - b[c] as i32).unsigned_abs();
            abs_sum += d as u64;
            sq_sum += (d as u128) * (d as u128);
            px_diff = px_diff.max(d);
        }
        if px_diff > 0 {
            diff_pixels += 1;
            let boost = (px_diff.saturating_mul(4)).min(255) as u8;
            *p_out = image::Rgba([255, 255 - boost, 255 - boost, 255]);
        } else {
            // Dimmed grayscale background for unchanged pixels
            let luma = ((b[0] as u16 + b[1] as u16 + b[2] as u16) / 6) as u8;
            *p_out = image::Rgba([luma, luma, luma, 255]);
        }
    }

    let mae = (abs_sum as f64) / (total_channels as f64 * 255.0);
    let rmse = ((sq_sum as f64) / (total_channels as f64)).sqrt() / 255.0;
    let changed_pct =
        (diff_pixels as f64) * 100.0 / ((img_base.width() as f64) * (img_base.height() as f64));

    if let Some(out_path) = out {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        diff_img.save(out_path)?;
    }

    Ok(DiffReport {
        mae,
        rmse,
        changed_pct,
    })
}

pub(crate) fn cmd_diff(
    baseline: PathBuf,
    current: PathBuf,
    t: f32,
    threshold: f32,
    structural: bool,
    out: Option<PathBuf>,
    cache_dir: PathBuf,
    max_video_cache_mb: Option<u64>,
    error_format: ErrorFormat,
) -> Result<()> {
    require_input(&baseline, &error_format);
    require_input(&current, &error_format);
    if structural {
        let a = match structdiff::load(&baseline) {
            Ok(v) => v,
            Err(e) => fail(&error_format, "invalid_scene", &format!("{e:#}"), 2),
        };
        let b = match structdiff::load(&current) {
            Ok(v) => v,
            Err(e) => fail(&error_format, "invalid_scene", &format!("{e:#}"), 2),
        };
        let report = structdiff::compare(&a, &b);
        let differing = !report.is_empty();
        match error_format {
            ErrorFormat::Text => {
                println!(
                    "Structural diff: {} changed, {} added, {} removed ({} total)",
                    report.changed.len(),
                    report.added.len(),
                    report.removed.len(),
                    report.total()
                );
                const MAX_LINES: usize = 40;
                let mut shown = 0usize;
                for path in &report.changed {
                    if shown == MAX_LINES {
                        break;
                    }
                    println!("  ~ {path}");
                    shown += 1;
                }
                for path in &report.added {
                    if shown == MAX_LINES {
                        break;
                    }
                    println!("  + {path}");
                    shown += 1;
                }
                for path in &report.removed {
                    if shown == MAX_LINES {
                        break;
                    }
                    println!("  - {path}");
                    shown += 1;
                }
                if report.total() > shown {
                    println!(
                        "  ... and {} more (rerun with --error-format json)",
                        report.total() - shown
                    );
                }
                if differing {
                    std::process::exit(1);
                }
            }
            ErrorFormat::Json => {
                let payload = serde_json::json!({
                    "ok": !differing,
                    "changed": report.changed,
                    "added": report.added,
                    "removed": report.removed,
                    "total": report.total(),
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
                if differing {
                    std::process::exit(1);
                }
            }
        }
    } else {
        check_json_unknown_fields(&baseline, &error_format);
        check_json_unknown_fields(&current, &error_format);
        let video_cache_bytes =
            max_video_cache_mb.map(|mb| (mb as usize).saturating_mul(1024 * 1024));
        match run_diff_with_budget(
            &baseline,
            &current,
            t,
            threshold,
            out.as_deref(),
            &cache_dir,
            video_cache_bytes,
        ) {
            Ok(report) => {
                let regressed = report.mae as f32 > threshold;
                match error_format {
                    ErrorFormat::Text => {
                        println!(
                            "Diff at t={:.2}s: MAE={:.6} RMSE={:.6} changed_pixels={:.2}% (threshold={:.6})",
                            t, report.mae, report.rmse, report.changed_pct, threshold
                        );
                        if regressed {
                            fail(
                                &error_format,
                                "visual_regression",
                                &format!(
                                    "Visual regression detected: MAE {:.6} > threshold {:.6}",
                                    report.mae, threshold
                                ),
                                1,
                            );
                        }
                    }
                    ErrorFormat::Json => {
                        // One JSON document: `ok: false` already carries the verdict,
                        // so a regression does not need a second error payload.
                        // Round f32s so 0.01 does not leak as 0.009999999776482582.
                        let round = |v: f32| ((v as f64) * 1e6).round() / 1e6;
                        let payload = serde_json::json!({
                            "ok": !regressed,
                            "t": round(t),
                            "mae": report.mae,
                            "rmse": report.rmse,
                            "changed_pixels_pct": report.changed_pct,
                            "threshold": round(threshold),
                            "out": out,
                        });
                        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
                        if regressed {
                            std::process::exit(1);
                        }
                    }
                }
            }
            Err(e) => fail(&error_format, "diff_failed", &format!("{e:#}"), 1),
        }
    }
    Ok(())
}
