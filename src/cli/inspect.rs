use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};

use crate::assets::AssetStore;
use crate::cli::render::premul_to_rgba_image;
use crate::cli::{
    ErrorFormat, check_json_unknown_fields, compile_and_validate, fail, require_input,
};
use crate::{capabilities, compilers, examples_cmd, renderer, structdiff};

/// Print either the example listing or a single example's source.
pub(crate) fn run_examples(
    name: Option<&str>,
    tag: Option<&str>,
    format: &ErrorFormat,
) -> Result<()> {
    if let Some(name) = name {
        let Some(ex) = examples_cmd::find(name) else {
            fail(
                format,
                "unknown_example",
                &format!(
                    "unknown example '{name}'; run `rustren examples` to list {} examples",
                    examples_cmd::EXAMPLES.len()
                ),
                2,
            );
        };
        match format {
            ErrorFormat::Text => print!("{}", ex.source),
            ErrorFormat::Json => {
                let payload = serde_json::json!({
                    "name": ex.name, "description": ex.description, "format": ex.format,
                    "tags": ex.tags, "source": ex.source,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            }
        }
        return Ok(());
    }

    let listed = examples_cmd::by_tag(tag);
    if let Some(t) = tag
        && listed.is_empty()
    {
        fail(
            format,
            "unknown_example_tag",
            &format!(
                "no example has tag '{t}'; available tags: {}",
                examples_cmd::all_tags().join(", ")
            ),
            2,
        );
    }

    match format {
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "count": listed.len(),
                "tags": examples_cmd::all_tags(),
                "examples": listed.iter().map(|e| serde_json::json!({
                    "name": e.name, "description": e.description, "format": e.format, "tags": e.tags,
                })).collect::<Vec<_>>(),
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        ErrorFormat::Text => {
            for ex in &listed {
                println!("{} ({}) - {}", ex.name, ex.format, ex.description);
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

fn resolve_layout_times(duration_secs: f32, t: &[f32], samples: Option<usize>) -> Vec<f32> {
    if let Some(n) = samples {
        let n = n.max(1);
        let dur = duration_secs.max(0.0);
        let start = dur * 0.05;
        let end = dur * 0.95;
        if n == 1 {
            return vec![(start + end) * 0.5];
        }
        return (0..n)
            .map(|i| start + (end - start) * (i as f32 / (n - 1) as f32))
            .collect();
    }
    if t.is_empty() { vec![0.0] } else { t.to_vec() }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn cmd_layout(
    input: PathBuf,
    t: Vec<f32>,
    samples: Option<usize>,
    cache_dir: PathBuf,
    composition: Option<String>,
    diagnose: bool,
    issues_only: bool,
    error_format: ErrorFormat,
) -> Result<()> {
    require_input(&input, &error_format);
    check_json_unknown_fields(&input, &error_format);
    let (scene, _) = compile_and_validate(&input, composition.as_deref(), &error_format);
    let assets = match AssetStore::load_for_layout_with_base(
        &scene,
        Path::new(&cache_dir),
        input.parent(),
    ) {
        Ok(a) => a,
        Err(e) => fail(&error_format, "missing_asset", &format!("{e:#}"), 1),
    };
    let times = resolve_layout_times(scene.canvas.duration_secs, &t, samples);

    if issues_only {
        let mut total_issues = 0usize;
        let mut issues_by_time = Vec::new();
        for &time in &times {
            let diagnostics = match renderer::diagnose_layout_at_time(&scene, &assets, time) {
                Ok(d) => d,
                Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
            };
            total_issues += diagnostics.len();
            if !diagnostics.is_empty() {
                issues_by_time.push(serde_json::json!({
                    "t": time,
                    "diagnostics": diagnostics,
                }));
            }
        }
        let out = serde_json::json!({
            "timestamps_checked": times,
            "total_issues": total_issues,
            "issues_by_time": issues_by_time,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(());
    }

    if times.len() == 1 {
        let time = times[0];
        let layout = match renderer::inspect_layout_at_time(&scene, &assets, time) {
            Ok(l) => l,
            Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
        };
        if diagnose {
            let diagnostics = match renderer::diagnose_layout_at_time(&scene, &assets, time) {
                Ok(d) => d,
                Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
            };
            eprintln!(
                "rustren: layout diagnostics: {} issue(s) found",
                diagnostics.len()
            );
            let out = serde_json::json!({ "layout": layout, "diagnostics": diagnostics });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        } else {
            println!("{}", serde_json::to_string_pretty(&layout).unwrap());
        }
        return Ok(());
    }

    if diagnose {
        let mut total_issues = 0usize;
        let mut results = Vec::with_capacity(times.len());
        for &time in &times {
            let layout = match renderer::inspect_layout_at_time(&scene, &assets, time) {
                Ok(l) => l,
                Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
            };
            let diagnostics = match renderer::diagnose_layout_at_time(&scene, &assets, time) {
                Ok(d) => d,
                Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
            };
            total_issues += diagnostics.len();
            results.push(serde_json::json!({
                "t": time,
                "layout": layout,
                "diagnostics": diagnostics,
            }));
        }
        eprintln!(
            "rustren: layout diagnostics: {} issue(s) found across {} timestamp(s)",
            total_issues,
            times.len()
        );
        let out = serde_json::json!({
            "timestamps_checked": times,
            "results": results,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        let mut layouts = Vec::with_capacity(times.len());
        for &time in &times {
            let layout = match renderer::inspect_layout_at_time(&scene, &assets, time) {
                Ok(l) => l,
                Err(e) => fail(&error_format, "layout_failed", &format!("{e:#}"), 1),
            };
            layouts.push(serde_json::json!({ "t": time, "layout": layout }));
        }
        let out = serde_json::json!({
            "timestamps_checked": times,
            "layouts": layouts,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct DiffReport {
    pub(crate) mae: f64,
    pub(crate) rmse: f64,
    pub(crate) changed_pct: f64,
}

fn render_diff_frame(
    path: &Path,
    t: f32,
    cache_dir: &Path,
    max_video_cache_bytes: Option<usize>,
) -> Result<(u32, u32, Vec<u8>)> {
    let compiled = compilers::detect(path)?.compile(path)?;
    let scene = compiled.as_static();
    capabilities::validate_scene_capabilities(scene)?;
    let assets = AssetStore::load_for_scene_with_budget(
        scene,
        cache_dir,
        path.parent(),
        max_video_cache_bytes,
    )?;
    let rgba = renderer::render_frame_at_time(scene, &assets, t)?;
    Ok((scene.canvas.width, scene.canvas.height, rgba))
}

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
    let (bw, bh, rgba_base) = render_diff_frame(baseline, t, cache_dir, max_video_cache_bytes)?;
    let (cw, ch, rgba_curr) = render_diff_frame(current, t, cache_dir, max_video_cache_bytes)?;
    if bw != cw || bh != ch {
        anyhow::bail!("Canvas dimension mismatch: baseline {bw}x{bh} vs current {cw}x{ch}");
    }

    let img_base = premul_to_rgba_image(bw, bh, rgba_base)?;
    let img_curr = premul_to_rgba_image(cw, ch, rgba_curr)?;

    let total_channels = (bw as u64) * (bh as u64) * 4;
    let (mut abs_sum, mut sq_sum, mut diff_pixels) = (0u64, 0u128, 0u64);
    let mut diff_img = image::RgbaImage::new(bw, bh);
    for (x, y, p_out) in diff_img.enumerate_pixels_mut() {
        let (a, b) = (img_base.get_pixel(x, y), img_curr.get_pixel(x, y));
        let mut px_diff = 0u32;
        for c in 0..4 {
            let d = (a[c] as i32 - b[c] as i32).unsigned_abs();
            abs_sum += d as u64;
            sq_sum += (d as u128) * (d as u128);
            px_diff = px_diff.max(d);
        }
        *p_out = if px_diff > 0 {
            diff_pixels += 1;
            let boost = px_diff.saturating_mul(4).min(255) as u8;
            image::Rgba([255, 255 - boost, 255 - boost, 255])
        } else {
            let luma = ((b[0] as u16 + b[1] as u16 + b[2] as u16) / 6) as u8;
            image::Rgba([luma, luma, luma, 255])
        };
    }

    if let Some(out_path) = out {
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        diff_img.save(out_path)?;
    }

    Ok(DiffReport {
        mae: (abs_sum as f64) / (total_channels as f64 * 255.0),
        rmse: ((sq_sum as f64) / (total_channels as f64)).sqrt() / 255.0,
        changed_pct: (diff_pixels as f64) * 100.0 / ((bw as f64) * (bh as f64)),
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
        let load = |p: &Path| match structdiff::load(p) {
            Ok(v) => v,
            Err(e) => fail(&error_format, "invalid_scene", &format!("{e:#}"), 2),
        };
        let report = structdiff::compare(&load(&baseline), &load(&current));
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
                let mut shown = 0usize;
                for (sigil, paths) in [
                    ('~', &report.changed),
                    ('+', &report.added),
                    ('-', &report.removed),
                ] {
                    for path in paths.iter().take(40 - shown) {
                        println!("  {sigil} {path}");
                        shown += 1;
                    }
                }
                if report.total() > shown {
                    println!(
                        "  ... and {} more (rerun with --error-format json)",
                        report.total() - shown
                    );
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
            }
        }
        if differing {
            std::process::exit(1);
        }
        return Ok(());
    }

    check_json_unknown_fields(&baseline, &error_format);
    check_json_unknown_fields(&current, &error_format);
    let video_cache_bytes = max_video_cache_mb.map(|mb| (mb as usize).saturating_mul(1024 * 1024));
    let report = match run_diff_with_budget(
        &baseline,
        &current,
        t,
        threshold,
        out.as_deref(),
        &cache_dir,
        video_cache_bytes,
    ) {
        Ok(r) => r,
        Err(e) => fail(&error_format, "diff_failed", &format!("{e:#}"), 1),
    };
    let regressed = report.mae as f32 > threshold;
    match error_format {
        ErrorFormat::Text => {
            println!(
                "Diff at t={t:.2}s: MAE={:.6} RMSE={:.6} changed_pixels={:.2}% (threshold={threshold:.6})",
                report.mae, report.rmse, report.changed_pct
            );
            if regressed {
                fail(
                    &error_format,
                    "visual_regression",
                    &format!(
                        "Visual regression detected: MAE {:.6} > threshold {threshold:.6}",
                        report.mae
                    ),
                    1,
                );
            }
        }
        ErrorFormat::Json => {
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
    Ok(())
}

pub(crate) fn cmd_inspect_glb(input: PathBuf, json: bool) -> Result<()> {
    let error_format = if json {
        ErrorFormat::Json
    } else {
        ErrorFormat::Text
    };
    require_input(&input, &error_format);
    let report = match crate::scene3d::inspect::inspect_glb(&input) {
        Ok(rep) => rep,
        Err(e) => fail(&error_format, "inspect_glb_failed", &e, 1),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "rustren inspect-glb: {} ({} nodes, {} objects, {} tris, {} materials)",
        report.file,
        report.total_nodes,
        report.total_objects,
        report.total_triangles,
        report.total_materials
    );
    if let Some(b) = &report.bounds {
        println!(
            "  bounds: size=[{:.3}, {:.3}, {:.3}] center=[{:.3}, {:.3}, {:.3}] min=[{:.3}, {:.3}, {:.3}] max=[{:.3}, {:.3}, {:.3}]",
            b.size[0],
            b.size[1],
            b.size[2],
            b.center[0],
            b.center[1],
            b.center[2],
            b.min[0],
            b.min[1],
            b.min[2],
            b.max[0],
            b.max[1],
            b.max[2]
        );
    }
    if report.has_gltf_animations {
        println!(
            "  gltf_animations: yes (duration={:.3}s)",
            report.animation_duration_sec.unwrap_or(0.0)
        );
    }
    println!("  nodes (for node_transforms / node_visible / node_emissive):");
    for n in &report.nodes {
        let parent = n
            .parent
            .as_deref()
            .map(|p| format!(" parent={p}"))
            .unwrap_or_default();
        let mats = if n.materials.is_empty() {
            String::new()
        } else {
            format!(" mats=[{}]", n.materials.join(","))
        };
        println!(
            "    - {}{} (mesh={}, objs={}, tris={}){}",
            n.name, parent, n.has_mesh, n.object_count, n.triangles, mats
        );
    }
    Ok(())
}
