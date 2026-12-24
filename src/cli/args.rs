use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

use crate::cli::ErrorFormat;
use crate::scene3d::Scene3dBackend;

#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Backend3dArg {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

impl From<Backend3dArg> for Scene3dBackend {
    fn from(value: Backend3dArg) -> Self {
        match value {
            Backend3dArg::Auto => Scene3dBackend::Auto,
            Backend3dArg::Cpu => Scene3dBackend::Cpu,
            Backend3dArg::Gpu => Scene3dBackend::Gpu,
        }
    }
}

#[derive(Parser)]
#[command(
    name = "rustren",
    version,
    about = "Browserless 2D Video Render Engine in Rust"
)]
pub(crate) struct Cli {
    /// 3D render backend selection (default: auto -> native GPU when built with `--features gpu` and a compatible adapter exists, otherwise pure-CPU jolteon-cpu)
    #[arg(long = "3d-backend", value_enum, global = true, default_value_t = Backend3dArg::Auto)]
    pub(crate) backend_3d: Backend3dArg,
    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Render a declarative JSON scene into an MP4 video
    Render {
        /// Path to the scene JSON file
        input: PathBuf,
        /// Output MP4 file path
        #[arg(short, long, default_value = "output.mp4")]
        output: PathBuf,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Constant Rate Factor for libx264 (0-51, lower is higher quality; defaults to 22, 28 with --draft, or 18 with --final)
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=51))]
        crf: Option<u8>,
        /// libx264 encoding preset (ultrafast..veryslow; defaults to "fast", "ultrafast" with --draft, or "medium" with --final)
        #[arg(long)]
        preset: Option<String>,
        /// Fast 480p / <=12fps preview mode with grain disabled (defaults to crf=28, preset=ultrafast unless explicitly overridden)
        #[arg(long, default_value_t = false, conflicts_with = "final_quality")]
        draft: bool,
        /// Mastering quality preset (defaults to crf=18, preset=medium; use only after animation is approved)
        #[arg(
            long = "final",
            alias = "master",
            default_value_t = false,
            conflicts_with = "draft"
        )]
        final_quality: bool,
        /// Print per-layer timing and cache hit/miss stats after render
        #[arg(long, default_value_t = false)]
        profile: bool,
        /// Name of composition profile to apply (e.g. "portrait", "square", "4k")
        #[arg(long)]
        composition: Option<String>,
        /// Maximum per-video decoded frame cache budget in MiB (default: 512 desktop, 128 Android)
        #[arg(long, value_parser = clap::value_parser!(u64).range(16..))]
        max_video_cache_mb: Option<u64>,
        /// Offload render to a remote `rustren serve` GPU worker (defaults to RUSTREN_REMOTE env var when omitted)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        remote: Option<String>,
        /// API key for the remote worker (defaults to RUSTREN_API_KEY env var)
        #[arg(long)]
        remote_key: Option<String>,
        /// Emit a machine-readable JSON summary (progress moves to stderr)
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
    },
    /// Build a multi-segment composition from a manifest JSON with content-addressed segment caching
    Build {
        /// Path to the manifest JSON file
        input: PathBuf,
        /// Output MP4 file path
        #[arg(short, long, default_value = "output.mp4")]
        output: PathBuf,
        /// Directory for caching downloaded assets and rendered segments
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Constant Rate Factor for libx264 (0-51, lower is higher quality; defaults to 22, 28 with --draft, or 18 with --final)
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=51))]
        crf: Option<u8>,
        /// libx264 encoding preset (ultrafast..veryslow; defaults to "fast", "ultrafast" with --draft, or "medium" with --final)
        #[arg(long)]
        preset: Option<String>,
        /// Fast 480p / <=12fps preview mode with grain disabled for every segment
        #[arg(long, default_value_t = false, conflicts_with = "final_quality")]
        draft: bool,
        /// Mastering quality preset (defaults to crf=18, preset=medium; use only after animation is approved)
        #[arg(
            long = "final",
            alias = "master",
            default_value_t = false,
            conflicts_with = "draft"
        )]
        final_quality: bool,
        /// Ignore cached segments and re-render all segments from scratch
        #[arg(long, default_value_t = false)]
        no_cache: bool,
        /// Override composition profile for all segments
        #[arg(long)]
        composition: Option<String>,
        /// Maximum per-video decoded frame cache budget in MiB
        #[arg(long, value_parser = clap::value_parser!(u64).range(16..))]
        max_video_cache_mb: Option<u64>,
        /// Emit a machine-readable JSON summary (progress moves to stderr)
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
    },
    /// Validate and lint a scene JSON file without rendering
    Validate {
        /// Path to the scene JSON file
        input: PathBuf,
        /// Strict validation: determinism checks plus scene3d strict render oracle telemetry
        #[arg(long, alias = "strict", default_value_t = false)]
        strict_determinism: bool,
        /// Name of composition profile to apply (e.g. "portrait", "square", "4k")
        #[arg(long)]
        composition: Option<String>,
        /// Emit machine-readable JSON instead of plain text
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
        /// Do not fail on unknown fields/JSON-schema errors (warn only)
        #[arg(long, default_value_t = false)]
        ignore_unknown: bool,
        /// Also verify that local asset paths referenced by the scene exist (pass --check-assets=false to disable)
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
        check_assets: bool,
        /// Print a fixed version of the scene to stdout instead of validating it
        #[arg(long, default_value_t = false)]
        fix: bool,
        /// With --fix, rewrite the input file in place instead of printing to stdout
        #[arg(short = 'i', long, default_value_t = false, requires = "fix")]
        in_place: bool,
    },
    /// Render one or more timestamp frames to PNG (or a contact sheet)
    Snapshot {
        /// Path to the scene JSON file
        input: PathBuf,
        /// Comma-separated timestamps in seconds (e.g. "1.5" or "1.5,5.6,14.5")
        #[arg(short, long, value_delimiter = ',', required = true)]
        t: Vec<f32>,
        /// Output PNG file path (or directory/prefix when multiple -t without --sheet)
        #[arg(short, long, default_value = "snapshot.png")]
        output: PathBuf,
        /// Combine multiple timestamps into a single contact sheet PNG
        #[arg(long, default_value_t = false)]
        sheet: bool,
        /// Number of columns for contact sheet (default: auto up to 4)
        #[arg(long)]
        cols: Option<u32>,
        /// Apply the same draft downgrade as `render --draft` (480p max, <=12fps, scene3d draft quality)
        #[arg(long, default_value_t = false)]
        draft: bool,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Name of composition profile to apply (e.g. "portrait", "square", "4k")
        #[arg(long)]
        composition: Option<String>,
        /// Maximum per-video decoded frame cache budget in MiB (default: 512 desktop, 128 Android)
        #[arg(long, value_parser = clap::value_parser!(u64).range(16..))]
        max_video_cache_mb: Option<u64>,
        /// Offload snapshot rendering to a remote `rustren serve` GPU worker (defaults to RUSTREN_REMOTE env var when omitted)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        remote: Option<String>,
        /// API key for the remote worker (defaults to RUSTREN_API_KEY env var)
        #[arg(long)]
        remote_key: Option<String>,
        /// Emit a machine-readable JSON summary (progress moves to stderr)
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
    },
    /// Inspect computed bounding boxes and measured text sizes at one or more timestamps
    Layout {
        /// Path to the scene JSON file
        input: PathBuf,
        /// Comma-separated timestamps in seconds (e.g. "0.5" or "0.5,3.0,6.0")
        #[arg(short, long, value_delimiter = ',', default_values_t = [0.0])]
        t: Vec<f32>,
        /// Evenly sample N timestamps across canvas.duration_secs (overrides -t)
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=30))]
        samples: Option<u32>,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Name of composition profile to apply (e.g. "portrait", "square", "4k")
        #[arg(long)]
        composition: Option<String>,
        /// Run automated layout troubleshooting diagnostics (overlaps, clipping, overflow)
        #[arg(long, default_value_t = false)]
        diagnose: bool,
        /// With --diagnose, omit the full layout tree and emit only diagnostic issues
        #[arg(long, default_value_t = false, requires = "diagnose")]
        issues_only: bool,
        /// Emit a machine-readable JSON error payload instead of plain text
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
    },
    /// Inspect a `.glb`/`.gltf` 3D asset: list node names (for `node_transforms`/`node_visible`/`node_emissive`), materials, triangles, and bounds
    InspectGlb {
        /// Path to the `.glb`/`.gltf` 3D model file
        input: PathBuf,
        /// Emit machine-readable JSON
        #[arg(long, default_value_t = false)]
        json: bool,
    },
    /// Print supported renderer and schema capabilities as JSON
    Capabilities,
    /// List built-in copy-ready scene examples, or print one to stdout
    Examples {
        /// Example name (omit to list every example)
        name: Option<String>,
        /// Only list examples carrying this tag
        #[arg(long)]
        tag: Option<String>,
        /// Emit a machine-readable JSON listing instead of plain text
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
    },
    /// Start the HTTP render service and job queue (Phase 3 VPS API)
    #[cfg(feature = "server")]
    Serve {
        /// Bind address
        #[arg(long, default_value = "0.0.0.0")]
        host: String,
        /// Listen port
        #[arg(short, long, default_value_t = 8080)]
        port: u16,
        /// Maximum concurrent render workers
        #[arg(short, long, default_value_t = 2)]
        workers: usize,
        /// Directory to store rendered MP4 outputs
        #[arg(long, default_value = ".rustren_jobs")]
        output_dir: PathBuf,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Output file TTL in seconds before auto-cleanup
        #[arg(long, default_value_t = 3600)]
        ttl_secs: u64,
        /// Max job submissions per IP per minute
        #[arg(long, default_value_t = 30)]
        rate_limit: usize,
        /// Optional API key (or set RUSTREN_API_KEY env var)
        #[arg(long)]
        api_key: Option<String>,
        /// Allow local filesystem paths in asset src (unsafe for public VPS)
        #[arg(long, default_value_t = false)]
        allow_local_paths: bool,
        /// Maximum allowed video duration in seconds (0 = unlimited for private/Colab workers)
        #[arg(long, default_value_t = 60.0)]
        max_duration_secs: f32,
        /// Maximum allowed canvas width in px
        #[arg(long, default_value_t = 1920)]
        max_width: u32,
        /// Maximum allowed canvas height in px
        #[arg(long, default_value_t = 1920)]
        max_height: u32,
        /// Maximum allowed pixel count (width * height, default 1080*1920)
        #[arg(long, default_value_t = 1080 * 1920)]
        max_pixels: u64,
        /// Maximum allowed FPS
        #[arg(long, default_value_t = 60)]
        max_fps: u32,
    },
    /// Watch a scene JSON file and re-render the active frame to PNG on every save
    Watch {
        /// Input scene JSON file
        input: PathBuf,
        /// Timestamp in seconds to render on each save
        #[arg(short, long, default_value_t = 0.0)]
        t: f32,
        /// Output preview PNG path
        #[arg(short, long, default_value = "preview.png")]
        output: PathBuf,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Name of composition profile to apply (e.g. "portrait", "square", "4k")
        #[arg(long)]
        composition: Option<String>,
    },
    /// Compare two scene JSON files visually at timestamp t (visual regression test)
    Diff {
        /// Baseline scene JSON file
        baseline: PathBuf,
        /// Current scene JSON file
        current: PathBuf,
        /// Timestamp in seconds to compare
        #[arg(short, long, default_value_t = 0.0)]
        t: f32,
        /// Maximum allowed normalized pixel MAE (0.0 - 1.0)
        #[arg(long, default_value_t = 0.01)]
        threshold: f32,
        /// Compare scene graphs node-by-node instead of rasterizing at -t (no render)
        #[arg(long, default_value_t = false)]
        structural: bool,
        /// Optional output path for highlighted diff PNG
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Maximum per-video decoded frame cache budget in MiB (default: 512 desktop, 128 Android)
        #[arg(long, value_parser = clap::value_parser!(u64).range(16..))]
        max_video_cache_mb: Option<u64>,
        /// Emit a machine-readable JSON summary (progress moves to stderr)
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
    },
    /// Audit a rendered MP4 video for visual & audio defects (black frames, frozen frames, EBU R128 loudness)
    Qa {
        /// Path to the rendered MP4/WebM video file
        video: PathBuf,
        /// Emit machine-readable JSON report
        #[arg(long)]
        json: bool,
    },
    /// One-command gate: validate, lint, capability check and frame probes, plus optional video QA
    Gate {
        /// Scene JSON file to check
        input: PathBuf,
        /// Downgrade lint warnings from FAIL to WARN
        #[arg(long, default_value_t = false)]
        allow_warnings: bool,
        /// Include strict cross-platform determinism warnings (system fonts, remote assets, etc.)
        #[arg(long, default_value_t = false)]
        strict_determinism: bool,
        /// Number of frames to render as a blank-output probe
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..))]
        frames: u32,
        /// Also audit this already-rendered MP4/WebM with `qa`
        #[arg(long)]
        video: Option<PathBuf>,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
        /// Name of composition profile to apply (e.g. "portrait", "square", "4k")
        #[arg(long)]
        composition: Option<String>,
        /// Explicit probe timestamps in seconds (overrides --frames and auto-spread)
        #[arg(short, long, value_delimiter = ',', allow_hyphen_values = true)]
        t: Option<Vec<f32>>,
        /// Save rendered gate frame buffers as PNG(s) without reloading assets or re-rendering
        #[arg(long)]
        save_snapshots: Option<PathBuf>,
        /// Apply safe auto-fixes in-place before validation (JSON scenes only)
        #[arg(long, default_value_t = false)]
        fix: bool,
        /// Apply the same draft downgrade as `render --draft` (480p max, <=12fps, scene3d draft quality)
        #[arg(long, default_value_t = false)]
        draft: bool,
        /// Maximum per-video decoded frame cache budget in MiB (default: 512 desktop, 128 Android)
        #[arg(long, value_parser = clap::value_parser!(u64).range(16..))]
        max_video_cache_mb: Option<u64>,
        /// Offload gate frame/snapshot probes to a remote `rustren serve` GPU worker (defaults to RUSTREN_REMOTE env var when omitted)
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        remote: Option<String>,
        /// API key for the remote worker (defaults to RUSTREN_API_KEY env var)
        #[arg(long)]
        remote_key: Option<String>,
        /// Emit a machine-readable JSON report
        #[arg(long, value_enum, default_value_t = ErrorFormat::Text)]
        error_format: ErrorFormat,
    },
    /// Launch browser-based live studio UI with interactive timeline, scrubber and preview
    #[cfg(feature = "server")]
    Studio {
        /// Optional path to scene JSON file to open in studio
        input: Option<PathBuf>,
        /// Listen host
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// Listen port
        #[arg(short, long, default_value_t = 8080)]
        port: u16,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
    },
    /// Alias for Studio: preview a scene file in browser with live scrubber
    #[cfg(feature = "server")]
    Preview {
        /// Path to scene JSON file to preview
        input: PathBuf,
        /// Listen host
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// Listen port
        #[arg(short, long, default_value_t = 3000)]
        port: u16,
        /// Directory for caching downloaded assets
        #[arg(long, default_value = ".rustren_cache")]
        cache_dir: PathBuf,
    },
    /// Start MCP (Model Context Protocol) stdio JSON-RPC server for AI agents
    Mcp {
        /// Path to the scene JSON file to inspect/edit
        input: PathBuf,
    },
    /// Detect audio beat timestamps (in seconds) from an audio or video file
    Beats {
        /// Path to the audio/video file
        input: PathBuf,
        /// Peak sensitivity multiplier (default: 1.5, higher = fewer beats)
        #[arg(long, default_value_t = 1.5)]
        sensitivity: f32,
    },
    /// Self-update rustren to the latest prebuilt GitHub Release (no Cargo required)
    Update {
        /// Check for updates without downloading or installing
        #[arg(long)]
        check: bool,
        /// Install a specific release tag (e.g. "v0.7.0")
        #[arg(long)]
        version: Option<String>,
        /// Reinstall even if already on the latest version
        #[arg(long)]
        force: bool,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
    /// Diagnose environment dependencies (ffmpeg, ffprobe, skills, updates)
    Doctor {
        /// Emit machine-readable JSON report
        #[arg(long)]
        json: bool,
    },
    /// Scaffold a ready-to-render rustren project without cloning the repository
    Init {
        /// Target directory to create (defaults to current directory)
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Starter template (`2d`)
        #[arg(long, value_enum, default_value_t = super::setup::InitTemplate::TwoD)]
        template: super::setup::InitTemplate,
        /// Overwrite existing files in the target directory
        #[arg(long)]
        force: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_global_3d_backend_flag() {
        let default_cli = Cli::try_parse_from(["rustren", "validate", "scene.json"]).unwrap();
        assert_eq!(default_cli.backend_3d, Backend3dArg::Auto);

        let cpu = Cli::try_parse_from(["rustren", "render", "scene.json", "--3d-backend", "cpu"])
            .unwrap();
        assert_eq!(cpu.backend_3d, Backend3dArg::Cpu);
        assert_eq!(Scene3dBackend::from(cpu.backend_3d), Scene3dBackend::Cpu);

        let gpu = Cli::try_parse_from([
            "rustren",
            "--3d-backend=gpu",
            "snapshot",
            "scene.json",
            "-t",
            "0.5",
        ])
        .unwrap();
        assert_eq!(gpu.backend_3d, Backend3dArg::Gpu);
        assert_eq!(Scene3dBackend::from(gpu.backend_3d), Scene3dBackend::Gpu);
    }

    #[test]
    fn parses_gate_unified_options() {
        let cli = Cli::try_parse_from([
            "rustren",
            "gate",
            "scene.json",
            "--t",
            "0.25,0.75",
            "--save-snapshots",
            "preview-out",
            "--fix",
            "--max-video-cache-mb",
            "64",
        ])
        .unwrap();
        match cli.command {
            Commands::Gate {
                t,
                save_snapshots,
                fix,
                max_video_cache_mb,
                ..
            } => {
                assert_eq!(t, Some(vec![0.25, 0.75]));
                assert_eq!(save_snapshots, Some(PathBuf::from("preview-out")));
                assert!(fix);
                assert_eq!(max_video_cache_mb, Some(64));
            }
            _ => panic!("expected gate command"),
        }

        let negative_space =
            Cli::try_parse_from(["rustren", "gate", "scene.json", "--t", "-1"]).unwrap();
        match negative_space.command {
            Commands::Gate { t, .. } => assert_eq!(t, Some(vec![-1.0])),
            _ => panic!("expected gate command"),
        }

        let negative_equals =
            Cli::try_parse_from(["rustren", "gate", "scene.json", "--t=-1"]).unwrap();
        match negative_equals.command {
            Commands::Gate { t, .. } => assert_eq!(t, Some(vec![-1.0])),
            _ => panic!("expected gate command"),
        }

        assert!(
            Cli::try_parse_from([
                "rustren",
                "gate",
                "scene.json",
                "--max-video-cache-mb",
                "15",
            ])
            .is_err()
        );
    }

    #[test]
    fn parses_inspect_glb_options() {
        let cli = Cli::try_parse_from(["rustren", "inspect-glb", "model.glb", "--json"]).unwrap();
        match cli.command {
            Commands::InspectGlb { input, json } => {
                assert_eq!(input, PathBuf::from("model.glb"));
                assert!(json);
            }
            _ => panic!("expected inspect-glb command"),
        }
    }

    #[test]
    fn parses_remote_flags_on_render_and_snapshot() {
        let bare = Cli::try_parse_from([
            "rustren",
            "render",
            "scene.json",
            "--remote",
            "-o",
            "out.mp4",
        ])
        .unwrap();
        match bare.command {
            Commands::Render {
                remote, remote_key, ..
            } => {
                assert_eq!(remote.as_deref(), Some(""));
                assert!(remote_key.is_none());
            }
            _ => panic!("expected render command"),
        }

        let with_url = Cli::try_parse_from([
            "rustren",
            "render",
            "scene.json",
            "-o",
            "out.mp4",
            "--remote",
            "https://demo.trycloudflare.com",
            "--remote-key",
            "secret123",
        ])
        .unwrap();
        match with_url.command {
            Commands::Render {
                remote, remote_key, ..
            } => {
                assert_eq!(remote.as_deref(), Some("https://demo.trycloudflare.com"));
                assert_eq!(remote_key.as_deref(), Some("secret123"));
            }
            _ => panic!("expected render command"),
        }

        let snap = Cli::try_parse_from([
            "rustren",
            "snapshot",
            "scene.json",
            "-t",
            "1.0,2.0",
            "--remote=https://demo.trycloudflare.com",
        ])
        .unwrap();
        match snap.command {
            Commands::Snapshot { remote, .. } => {
                assert_eq!(remote.as_deref(), Some("https://demo.trycloudflare.com"));
            }
            _ => panic!("expected snapshot command"),
        }
    }

    #[test]
    fn parses_remote_flags_on_gate() {
        let bare = Cli::try_parse_from(["rustren", "gate", "scene.json", "--remote"]).unwrap();
        match bare.command {
            Commands::Gate {
                remote, remote_key, ..
            } => {
                assert_eq!(remote.as_deref(), Some(""));
                assert!(remote_key.is_none());
            }
            _ => panic!("expected gate command"),
        }

        let with_url = Cli::try_parse_from([
            "rustren",
            "gate",
            "scene.json",
            "--remote=https://demo.trycloudflare.com",
            "--remote-key",
            "secret123",
        ])
        .unwrap();
        match with_url.command {
            Commands::Gate {
                remote, remote_key, ..
            } => {
                assert_eq!(remote.as_deref(), Some("https://demo.trycloudflare.com"));
                assert_eq!(remote_key.as_deref(), Some("secret123"));
            }
            _ => panic!("expected gate command"),
        }
    }
}
