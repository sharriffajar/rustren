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
    /// Declarative HTML motion scene
    Html,
    /// Hybrid Three.js 3D stage (`stage.html`) + `scene.json` overlay
    Three,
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

fn detect_chromium() -> Option<String> {
    for bin in [
        "chromium-browser",
        "chromium",
        "google-chrome",
        "google-chrome-stable",
        "chrome",
    ] {
        if let Some(v) = probe_command_version(bin, "--version") {
            return Some(format!("{bin} ({v})"));
        }
    }
    None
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
    match probe_command_version("ffmpeg", "-version") {
        Some(v) => checks.push(DoctorCheck {
            name: "ffmpeg",
            status: "ok",
            detail: v,
            fix: None,
        }),
        None => checks.push(DoctorCheck {
            name: "ffmpeg",
            status: "fail",
            detail: "not found in PATH (required for MP4/WebM encoding)".into(),
            fix: Some("Install ffmpeg (apt install ffmpeg / brew install ffmpeg / winget install Gyan.FFmpeg)".into()),
        }),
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

    // Companion 3D runtime (optional — only needed for `<three>` / `snapshot_three`)
    let dummy_html = Path::new("stage.html");
    let preview_script = crate::assets::locate_preview_three_script(dummy_html, None);
    let share_dir = crate::assets::rustren_share_dir();
    match preview_script {
        Some(p) => checks.push(DoctorCheck {
            name: "three_runtime",
            status: "ok",
            detail: format!("found ({})", p.display()),
            fix: None,
        }),
        None => checks.push(DoctorCheck {
            name: "three_runtime",
            status: "warn",
            detail: format!(
                "scripts/preview_three.mjs not found (optional; needed only for `<three>` 3D scenes; expected in {})",
                share_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "~/.local/share/rustren".into())
            ),
            fix: Some("Run `rustren update` to install the companion 3D runtime".into()),
        }),
    }

    match probe_command_version("node", "--version") {
        Some(v) => checks.push(DoctorCheck {
            name: "node",
            status: "ok",
            detail: format!("{v} (optional; enables `<three>` 3D stages)"),
            fix: None,
        }),
        None => checks.push(DoctorCheck {
            name: "node",
            status: "warn",
            detail: "not found (optional; only needed for `<three>` 3D stages)".into(),
            fix: Some("Install Node.js 20+ if you plan to render Three.js `<three>` stages".into()),
        }),
    }

    match detect_chromium() {
        Some(v) => checks.push(DoctorCheck {
            name: "chromium",
            status: "ok",
            detail: format!("{v} (optional; enables `<three>` WebGL stages)"),
            fix: None,
        }),
        None => checks.push(DoctorCheck {
            name: "chromium",
            status: "warn",
            detail: "not found (optional; only needed for `<three>` WebGL stages)".into(),
            fix: Some("Install Chromium/Chrome if you plan to render `<three>` 3D stages".into()),
        }),
    }

    #[cfg(feature = "gpu-3d")]
    match crate::renderer::wgpu3d::probe_adapter() {
        Ok(info) => checks.push(DoctorCheck {
            name: "wgpu_adapter",
            status: "ok",
            detail: format!("{} ({}, {})", info.name, info.backend, info.device_type),
            fix: None,
        }),
        Err(e) => checks.push(DoctorCheck {
            name: "wgpu_adapter",
            status: "warn",
            detail: format!("unavailable ({e}); mesh3d layers will fall back to the CPU rasterizer"),
            fix: Some("Install a Vulkan/Metal/DX12 driver or Mesa Lavapipe for software Vulkan".into()),
        }),
    }

    // Agent skills check
    let skills_root = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|h| PathBuf::from(h).join(".claude").join("skills").join("rustren"));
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
            detail: format!("v{} (run `rustren update --check` to query latest release)", env!("CARGO_PKG_VERSION")),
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
      "type": "circle",
      "cx": 260,
      "cy": 360,
      "r": 48,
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

const STARTER_HTML: &str = r##"<scene width="1280" height="720" fps="30" duration="3.0" background="#0B1020">
  <rect x="140" y="110" width="1000" height="500" radius="24" color="#131C31" border-color="#24324E" border-width="2" />
  <circle cx="260" cy="360" r="48" color="#F97316">
    <animate property="scale" from="0.4" to="1.0" start="0.0" end="0.6" easing="ease_out_back" />
  </circle>
  <text x="340" y="285" font-size="68" font-weight="bold" color="#F8FAFC">HELLO RUSTREN</text>
  <text x="340" y="385" font-size="32" color="#94A3B8">Declarative HTML motion scene</text>
</scene>
"##;

const STARTER_THREE_JSON: &str = r##"{
  "schema_version": "1.2",
  "canvas": {
    "width": 1280,
    "height": 720,
    "fps": 24,
    "duration_secs": 3.0,
    "background": "#080D1A"
  },
  "layers": [
    {
      "name": "bg3d",
      "type": "three",
      "src": "stage.html",
      "x": 0,
      "y": 0,
      "workers": 2
    },
    {
      "name": "headline",
      "type": "text",
      "x": 64,
      "y": 600,
      "content": "RUSTREN HYBRID 3D",
      "font_size": 44,
      "font_weight": "bold",
      "color": "#F8FAFC"
    }
  ]
}
"##;

const STARTER_THREE_STAGE: &str = r##"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <script type="importmap">
  {
    "imports": {
      "three": "/node_modules/three/build/three.module.js",
      "three/addons/": "/node_modules/three/examples/jsm/"
    }
  }
  </script>
  <style>html,body{margin:0;overflow:hidden;background:#080D1A}canvas{display:block;width:100vw;height:100vh}</style>
</head>
<body>
<script type="module">
  import * as THREE from 'three';
  import { createFastFxaaRenderer } from '/three-kit/blocks/fxaa_renderer.mjs';

  const W = window.innerWidth || 1280;
  const H = window.innerHeight || 720;
  const renderer = new THREE.WebGLRenderer({ antialias: false, alpha: false, powerPreference: 'high-performance' });
  renderer.setSize(W, H, false);
  renderer.setPixelRatio(1);
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  document.body.appendChild(renderer.domElement);

  const scene = new THREE.Scene();
  scene.background = new THREE.Color('#080D1A');
  const camera = new THREE.PerspectiveCamera(42, W / H, 0.1, 100);
  camera.position.set(0, 0.4, 5.2);
  camera.lookAt(0, 0, 0);

  const key = new THREE.DirectionalLight(0xffedd5, 2.2);
  key.position.set(4, 5, 5);
  scene.add(key);
  const rim = new THREE.DirectionalLight(0x22d3ee, 1.8);
  rim.position.set(-4, 2, -4);
  scene.add(rim);
  scene.add(new THREE.AmbientLight(0x334155, 0.7));

  const hero = new THREE.Mesh(
    new THREE.TorusKnotGeometry(1.0, 0.34, 128, 24),
    new THREE.MeshStandardMaterial({ color: 0xf97316, metalness: 0.45, roughness: 0.28 })
  );
  scene.add(hero);

  const fxaa = createFastFxaaRenderer(renderer, { width: W, height: H });
  window.renderFrame = (t) => {
    const sec = Number(t) || 0;
    hero.rotation.y = sec * 1.4;
    hero.rotation.x = sec * 0.6;
    fxaa.render(scene, camera);
  };
  window.renderFrame(0);
  window.__SCENE_READY__ = true;
</script>
</body>
</html>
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
        InitTemplate::Html => {
            let p = dir.join("scene.html");
            write_scaffold_file(&p, STARTER_HTML, force)?;
            p
        }
        InitTemplate::Three => {
            let stage = dir.join("stage.html");
            let scene = dir.join("scene.json");
            write_scaffold_file(&stage, STARTER_THREE_STAGE, force)?;
            write_scaffold_file(&scene, STARTER_THREE_JSON, force)?;
            scene
        }
    };

    println!("Initialized rustren project in {}", dir.display());
    println!("Next steps:");
    println!("  rustren validate {}", entry.display());
    println!("  rustren render {} -o {}/out.mp4", entry.display(), dir.display());
    println!("  rustren mcp {}   # connect Claude Code / OpenCode / Antigravity", entry.display());
    Ok(())
}
