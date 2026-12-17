use anyhow::{Context, Result};
use clap::Subcommand;
use std::fs;
use std::path::{Path, PathBuf};

use crate::renderer::wgpu3d::{RustrenWgpuRenderer, SceneSpec, probe_adapter};

#[derive(Subcommand)]
pub(crate) enum Gpu3dCommand {
    /// Detect the active wgpu GPU adapter (Vulkan/DX12/Metal/GL/CPU fallback)
    Info,
    /// Run pre-flight 3D-to-2D layout QA and export callout anchors
    Qa {
        /// Path to the gpu-3d scene JSON file
        scene: PathBuf,
        /// Write QA JSON to this path instead of stdout
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Render a gpu-3d scene JSON into MP4 (or WebM/VP9 alpha) using wgpu
    Render {
        /// Path to the gpu-3d scene JSON file
        scene: PathBuf,
        /// Output video path (`.mp4` or `.webm`)
        #[arg(short, long, default_value = "output.mp4")]
        output: PathBuf,
        /// Run layout QA before rendering
        #[arg(long, default_value_t = false)]
        qa: bool,
        /// Constant Rate Factor for the encoder (0-51; lower is higher quality)
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=51))]
        crf: Option<u8>,
        /// libx264 encoding preset (for MP4 output)
        #[arg(long)]
        preset: Option<String>,
    },
}

pub(crate) fn run(command: Gpu3dCommand) -> Result<()> {
    match command {
        Gpu3dCommand::Info => {
            match probe_adapter() {
                Ok(info) => {
                    println!(
                        "Adapter: {} ({}, {})",
                        info.name, info.backend, info.device_type
                    );
                }
                Err(e) => return Err(anyhow::Error::msg(e)),
            }
            Ok(())
        }
        Gpu3dCommand::Qa { scene, out } => cmd_qa(&scene, out.as_deref()),
        Gpu3dCommand::Render {
            scene,
            output,
            qa,
            crf,
            preset,
        } => cmd_render(&scene, &output, qa, crf, preset),
    }
}

fn load_spec(scene: &Path) -> Result<(SceneSpec, Option<&Path>)> {
    let raw = fs::read_to_string(scene)
        .with_context(|| format!("Failed to read GPU 3D scene: {}", scene.display()))?;
    let spec: SceneSpec = serde_json::from_str(&raw)
        .with_context(|| format!("Invalid GPU 3D scene JSON: {}", scene.display()))?;
    Ok((spec, scene.parent()))
}

fn cmd_qa(scene: &Path, out: Option<&Path>) -> Result<()> {
    let (spec, base_dir) = load_spec(scene)?;
    let renderer =
        RustrenWgpuRenderer::new(spec, base_dir).map_err(anyhow::Error::msg)?;
    let total = renderer.spec.total_frames();
    let samples = vec![0, total / 3, (total * 2) / 3, total.saturating_sub(1)];
    let summary = renderer.run_layout_qa(&samples);
    let json = serde_json::to_string_pretty(&summary)?;
    if let Some(out) = out {
        fs::write(out, &json)
            .with_context(|| format!("Failed to write QA JSON: {}", out.display()))?;
        println!("Wrote Layout QA + 2D callout anchors -> {}", out.display());
    } else {
        println!("{}", json);
    }
    if !summary.passed {
        eprintln!("LAYOUT QA WARNINGS: {:?}", summary.issues);
    }
    Ok(())
}

fn cmd_render(
    scene: &Path,
    output: &Path,
    run_qa: bool,
    crf: Option<u8>,
    preset: Option<String>,
) -> Result<()> {
    let (spec, base_dir) = load_spec(scene)?;
    let mut renderer =
        RustrenWgpuRenderer::new(spec, base_dir).map_err(anyhow::Error::msg)?;
    let width = renderer.spec.width;
    let height = renderer.spec.height;
    let fps = renderer.spec.fps;
    let msaa = renderer.spec.msaa;
    let alpha = renderer.spec.alpha;
    println!(
        "[rustren gpu3d] Adapter: {} ({}, {})",
        renderer.adapter_info.name, renderer.adapter_info.backend, renderer.adapter_info.device_type
    );
    if run_qa {
        let total = renderer.spec.total_frames();
        let qa = renderer.run_layout_qa(&[0, total / 2, total.saturating_sub(1)]);
        if qa.passed {
            println!("[rustren gpu3d] Layout QA PASSED ({} samples)", qa.samples.len());
        } else {
            eprintln!("[rustren gpu3d] Layout QA WARNINGS: {:?}", qa.issues);
        }
    }
    let crf = crf.unwrap_or(22);
    let preset = preset.unwrap_or_else(|| "fast".to_string());
    let (frames, dt) = renderer.render_to_video(output, crf, &preset)?;
    println!(
        "[rustren gpu3d] Rendered {} frames ({}x{} @ {}fps, msaa={}x, alpha={}) in {:.2}s ({:.1} fps) -> {}",
        frames,
        width,
        height,
        fps,
        msaa,
        alpha,
        dt,
        frames as f64 / dt.max(1e-9),
        output.display()
    );
    Ok(())
}
