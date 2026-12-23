//! Zero-clone onboarding & environment diagnostics (`rustren doctor`, `rustren init`).

use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InitTemplate {
    /// Declarative JSON motion card (zero dependencies beyond ffmpeg)
    #[default]
    #[value(name = "2d")]
    TwoD,
}

#[derive(Debug, Serialize)]
struct DoctorCheck {
    name: &'static str,
    status: &'static str, // "ok" | "warn" | "fail"
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
}

fn probe_command_version(bin: &str, arg: &str) -> Option<String> {
    let out = Command::new(bin).arg(arg).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|_| "")
        });
    Some(first.unwrap_or("found").to_string())
}

pub(crate) fn cmd_doctor(json: bool) -> Result<()> {
    let mut checks: Vec<DoctorCheck> = Vec::new();

    let exe_detail = std::env::current_exe()
        .map(|p| format!("v{} ({})", env!("CARGO_PKG_VERSION"), p.display()))
        .unwrap_or_else(|_| format!("v{}", env!("CARGO_PKG_VERSION")));
    checks.push(DoctorCheck {
        name: "rustren",
        status: "ok",
        detail: exe_detail,
        fix: None,
    });

    // Core required dependency: ffmpeg + ffprobe
    let has_ffmpeg = match probe_command_version("ffmpeg", "-version") {
        Some(v) => {
            checks.push(DoctorCheck {
                name: "ffmpeg",
                status: "ok",
                detail: v,
                fix: None,
            });
            true
        }
        None => {
            checks.push(DoctorCheck {
                name: "ffmpeg",
                status: "fail",
                detail: "not found in PATH (required for MP4/WebM encoding)".into(),
                fix: Some(
                    "Install ffmpeg (apt install ffmpeg / brew install ffmpeg / winget install Gyan.FFmpeg)"
                        .into(),
                ),
            });
            false
        }
    };

    if has_ffmpeg {
        let enc = crate::encoder::detect_video_encoder();
        let detail = if enc == "libx264" {
            "libx264 (CPU software encoder; hardware encoder unavailable or disabled)".into()
        } else {
            format!("{enc} (hardware H.264 encoder ready)")
        };
        checks.push(DoctorCheck {
            name: "video_encoder",
            status: "ok",
            detail,
            fix: None,
        });
    }

    // 3D GPU acceleration tier diagnostic (CPU-first baseline: fallback is always ok)
    #[cfg_attr(not(feature = "gpu"), allow(unused_mut))]
    let mut local_gpu_ready = false;
    #[cfg(feature = "gpu")]
    {
        let requested = crate::scene3d::active_backend();
        if requested == crate::scene3d::Scene3dBackend::Cpu {
            checks.push(DoctorCheck {
                name: "gpu_3d",
                status: "ok",
                detail: "tier3_cpu (jolteon-cpu; forced via --3d-backend cpu)".into(),
                fix: None,
            });
        } else {
            match crate::scene3d::gpu::probe_gpu() {
                Ok(()) => {
                    local_gpu_ready = true;
                    let dev = crate::scene3d::gpu::device_name()
                        .unwrap_or_else(|| "unknown adapter".into());
                    let detail = match crate::scene3d::gpu::gpu_tier() {
                        Some(jolteon_gpu::GpuTier::Tier2ComputeBvh) => {
                            format!("tier2_compute_bvh ready: {dev} (jolteon-gpu compute SW-BVH)")
                        }
                        _ => format!("tier1_rt ready: {dev} (jolteon-gpu)"),
                    };
                    checks.push(DoctorCheck {
                        name: "gpu_3d",
                        status: "ok",
                        detail,
                        fix: None,
                    });
                }
                Err(reason) => {
                    let is_explicit_gpu = requested == crate::scene3d::Scene3dBackend::Gpu;
                    checks.push(DoctorCheck {
                        name: "gpu_3d",
                        status: if is_explicit_gpu { "warn" } else { "ok" },
                        detail: format!("tier3_cpu fallback (jolteon-cpu): {reason}"),
                        fix: if is_explicit_gpu {
                            Some(
                                "Install a Vulkan 1.1+ / Metal RT driver, or use `--3d-backend auto` / `--3d-backend cpu`"
                                    .into(),
                            )
                        } else {
                            None
                        },
                    });
                }
            }
        }
    }
    #[cfg(not(feature = "gpu"))]
    {
        checks.push(DoctorCheck {
            name: "gpu_3d",
            status: "ok",
            detail:
                "tier3_cpu (pure-CPU build, jolteon-cpu; build with `--features gpu` for hardware 3D)"
                    .into(),
            fix: None,
        });
    }

    // Remote GPU offload worker probe (optional Colab / remote `rustren serve`)
    if let Ok(raw_remote) = std::env::var("RUSTREN_REMOTE")
        && !raw_remote.trim().is_empty()
    {
        match crate::remote::resolve_remote_target(Some(&raw_remote), None)
            .and_then(|t| crate::remote::remote_health(&t).map(|h| (t, h)))
        {
            Ok((target, health)) => {
                let status = if health.status == "ok" { "ok" } else { "warn" };
                checks.push(DoctorCheck {
                    name: "remote_gpu",
                    status,
                    detail: format!(
                        "{} ({}; gpu_3d={}, video_encoder={}, workers={}, active_jobs={})",
                        target.base_url,
                        health.status,
                        health.gpu_3d.as_deref().unwrap_or("unknown"),
                        health.video_encoder.as_deref().unwrap_or("unknown"),
                        health.workers.unwrap_or(1),
                        health.active_jobs.unwrap_or(0),
                    ),
                    fix: None,
                });
            }
            Err(err) => {
                checks.push(DoctorCheck {
                    name: "remote_gpu",
                    status: "warn",
                    detail: format!("{} unreachable: {err}", raw_remote.trim()),
                    fix: Some(
                        "Ensure the remote `rustren serve` worker (e.g. colab/rustren_gpu_worker.ipynb) is running and RUSTREN_REMOTE/RUSTREN_API_KEY match"
                            .into(),
                    ),
                });
            }
        }
    } else if !local_gpu_ready {
        checks.push(DoctorCheck {
            name: "remote_gpu",
            status: "ok",
            detail: "not configured (local CPU mode; for heavy 3D/1080p renders, agents can offload via `--remote` + colab/rustren_gpu_worker.ipynb)".into(),
            fix: None,
        });
    }

    match probe_command_version("ffprobe", "-version") {
        Some(v) => checks.push(DoctorCheck {
            name: "ffprobe",
            status: "ok",
            detail: v,
            fix: None,
        }),
        None => checks.push(DoctorCheck {
            name: "ffprobe",
            status: "warn",
            detail: "not found in PATH (needed for video layers & `rustren qa`)".into(),
            fix: Some("Install ffmpeg package (includes ffprobe)".into()),
        }),
    }

    // Agent skills check
    let skills_root = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|h| {
            PathBuf::from(h)
                .join(".claude")
                .join("skills")
                .join("rustren")
        });
    let skill_installed = skills_root
        .as_ref()
        .is_some_and(|p| p.join("SKILL.md").is_file());
    checks.push(if skill_installed {
        DoctorCheck {
            name: "agent_skills",
            status: "ok",
            detail: format!("installed at {}", skills_root.unwrap().display()),
            fix: None,
        }
    } else {
        DoctorCheck {
            name: "agent_skills",
            status: "warn",
            detail: "not installed in ~/.claude/skills/rustren".into(),
            fix: Some("Run `npx skills add sharriffajar/rustren` or `rustren update`".into()),
        }
    });

    // Cached update status (non-blocking)
    if let Some(notice) = crate::update::cached_update_notice() {
        checks.push(DoctorCheck {
            name: "update",
            status: "warn",
            detail: format!(
                "update available: v{} -> v{} ({})",
                notice.current_version, notice.latest_version, notice.release_url
            ),
            fix: Some("Run `rustren update`".into()),
        });
    } else {
        checks.push(DoctorCheck {
            name: "update",
            status: "ok",
            detail: format!(
                "v{} (run `rustren update --check` to query latest release)",
                env!("CARGO_PKG_VERSION")
            ),
            fix: None,
        });
    }

    let ok = checks.iter().all(|c| c.status != "fail");

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": ok,
                "version": env!("CARGO_PKG_VERSION"),
                "checks": checks,
            }))?
        );
    } else {
        println!("rustren doctor (v{}):", env!("CARGO_PKG_VERSION"));
        for c in &checks {
            let badge = match c.status {
                "ok" => "OK  ",
                "warn" => "WARN",
                _ => "FAIL",
            };
            println!("  [{badge}] {:14} {}", c.name, c.detail);
            if let Some(ref fix) = c.fix {
                println!("         -> {fix}");
            }
        }
    }

    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

const STARTER_2D_JSON: &str = r##"{
  "schema_version": "1.1",
  "canvas": {
    "width": 1280,
    "height": 720,
    "fps": 30,
    "duration_secs": 3.0,
    "background": "#0B1020"
  },
  "layers": [
    {
      "name": "card",
      "type": "rect",
      "x": 140,
      "y": 110,
      "width": 1000,
      "height": 500,
      "radius": 24,
      "color": "#131C31",
      "border_color": "#24324E",
      "border_width": 2
    },
    {
      "name": "accent",
      "type": "rect",
      "x": 212,
      "y": 312,
      "width": 96,
      "height": 96,
      "radius": 48,
      "color": "#F97316",
      "animations": [
        { "property": "scale", "from": 0.4, "to": 1.0, "start_sec": 0.0, "end_sec": 0.6, "easing": "ease_out_back" }
      ]
    },
    {
      "name": "title",
      "type": "text",
      "x": 340,
      "y": 285,
      "content": "HELLO RUSTREN",
      "font_size": 68,
      "font_weight": "bold",
      "color": "#F8FAFC",
      "animations": [
        { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.1, "end_sec": 0.7, "easing": "ease_out" }
      ]
    },
    {
      "name": "subtitle",
      "type": "text",
      "x": 340,
      "y": 385,
      "content": "Zero-clone declarative video engine",
      "font_size": 32,
      "color": "#94A3B8"
    }
  ]
}
"##;

fn write_scaffold_file(path: &Path, content: &str, force: bool) -> Result<()> {
    if path.exists() && !force {
        bail!(
            "Refusing to overwrite existing file {} (pass --force to overwrite)",
            path.display()
        );
    }
    fs::write(path, content).with_context(|| format!("Failed to write {}", path.display()))
}

pub(crate) fn cmd_init(dir: PathBuf, template: InitTemplate, force: bool) -> Result<()> {
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create project directory {}", dir.display()))?;

    let entry = match template {
        InitTemplate::TwoD => {
            let p = dir.join("scene.json");
            write_scaffold_file(&p, STARTER_2D_JSON, force)?;
            p
        }
    };

    println!("Initialized rustren project in {}", dir.display());
    println!("Next steps:");
    println!("  rustren validate {}", entry.display());
    println!(
        "  rustren render {} -o {}/out.mp4",
        entry.display(),
        dir.display()
    );
    println!(
        "  rustren mcp {}   # connect Claude Code / OpenCode / Antigravity",
        entry.display()
    );
    Ok(())
}
