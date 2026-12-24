// Design-level clippy lints intentionally allowed (renderer entry points take many
// parameters, scene/schema types are large by design, and `chunks_exact` on RGBA
// buffers is clearer than `as_chunks` for the minimum supported toolchain).
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::result_large_err,
    clippy::large_enum_variant,
    clippy::needless_range_loop,
    clippy::chunks_exact_to_as_chunks
)]

mod actions;
mod animation;
mod assets;
mod capabilities;
mod captions;
mod cef;
mod cli;
mod compilers;
#[cfg(test)]
mod conformance_tests;
mod encoder;
mod examples_cmd;
mod fix;
mod ir;
mod lint;
mod manifest;
mod mcp;
#[cfg(test)]
mod property_tests;
mod qa;
mod remote;
mod renderer;
mod scene3d;
mod schema;
mod security;
#[cfg(feature = "server")]
mod server;
mod source_map;
mod structdiff;
#[cfg(feature = "server")]
mod studio;
mod update;
mod vector2d;

#[allow(unused_imports)]
pub(crate) use cli::inspect::run_diff;
#[allow(unused_imports)]
pub(crate) use cli::render::{
    premul_to_rgba_image, render_snapshots, render_snapshots_to_png_bytes,
};
#[allow(unused_imports)]
pub use cli::render::{
    render_scene_to_file, render_scene_to_file_with_base, render_scene_to_file_with_budget,
};
pub use lint::collect_lint_warnings;

use anyhow::Result;
use clap::Parser;

use cli::{Cli, Commands};

fn main() -> Result<()> {
    update::cleanup_old_self_binary();
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let (rayon_threads, _) = encoder::compute_vcpu_partition(cpus);
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(rayon_threads)
            .build_global();
    }
    let cli = Cli::parse();
    scene3d::set_active_backend(cli.backend_3d.into());

    if !matches!(
        cli.command,
        Commands::Mcp { .. } | Commands::Update { .. } | Commands::Doctor { .. }
    ) {
        update::maybe_print_update_notice();
    }

    match cli.command {
        Commands::Capabilities => {
            let reg = capabilities::CapabilityRegistry::current();
            println!("{}", serde_json::to_string_pretty(&reg)?);
        }
        Commands::Examples {
            name,
            tag,
            error_format,
        } => {
            cli::inspect::run_examples(name.as_deref(), tag.as_deref(), &error_format)?;
        }
        Commands::Validate {
            input,
            strict_determinism,
            composition,
            error_format,
            ignore_unknown,
            check_assets,
            fix,
            in_place,
        } => {
            cli::gate::cmd_validate(
                input,
                strict_determinism,
                composition,
                error_format,
                ignore_unknown,
                check_assets,
                fix,
                in_place,
            )?;
        }
        Commands::Render {
            input,
            output,
            cache_dir,
            crf,
            preset,
            draft,
            final_quality,
            profile,
            composition,
            max_video_cache_mb,
            remote,
            remote_key,
            error_format,
        } => {
            cli::render::cmd_render(
                input,
                output,
                cache_dir,
                crf,
                preset,
                draft,
                final_quality,
                profile,
                composition,
                max_video_cache_mb,
                remote,
                remote_key,
                error_format,
            )?;
        }
        Commands::Build {
            input,
            output,
            cache_dir,
            crf,
            preset,
            draft,
            final_quality,
            no_cache,
            composition,
            max_video_cache_mb,
            error_format,
        } => {
            cli::render::cmd_build(
                input,
                output,
                cache_dir,
                crf,
                preset,
                draft,
                final_quality,
                no_cache,
                composition,
                max_video_cache_mb,
                error_format,
            )?;
        }
        Commands::Snapshot {
            input,
            t,
            output,
            sheet,
            cols,
            draft,
            cache_dir,
            composition,
            max_video_cache_mb,
            remote,
            remote_key,
            error_format,
        } => {
            cli::render::cmd_snapshot(
                input,
                t,
                output,
                sheet,
                cols,
                draft,
                cache_dir,
                composition,
                max_video_cache_mb,
                remote,
                remote_key,
                error_format,
            )?;
        }
        Commands::Layout {
            input,
            t,
            samples,
            cache_dir,
            composition,
            diagnose,
            issues_only,
            error_format,
        } => {
            cli::inspect::cmd_layout(
                input,
                t,
                samples.map(|n| n as usize),
                cache_dir,
                composition,
                diagnose,
                issues_only,
                error_format,
            )?;
        }
        Commands::InspectGlb { input, json } => {
            cli::inspect::cmd_inspect_glb(input, json)?;
        }
        #[cfg(feature = "server")]
        Commands::Serve {
            host,
            port,
            workers,
            output_dir,
            cache_dir,
            ttl_secs,
            rate_limit,
            api_key,
            allow_local_paths,
            max_duration_secs,
            max_width,
            max_height,
            max_pixels,
            max_fps,
        } => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(server::run_server(server::ServeConfig {
                host,
                port,
                workers,
                output_dir,
                cache_dir,
                ttl_secs,
                rate_limit_per_min: rate_limit,
                api_key: api_key.or_else(|| std::env::var("RUSTREN_API_KEY").ok()),
                limits: security::ServiceLimits {
                    allow_local_paths,
                    max_width,
                    max_height,
                    max_pixels,
                    max_fps,
                    max_duration_secs,
                },
            }))?;
        }
        Commands::Watch {
            input,
            t,
            output,
            cache_dir,
            composition,
        } => {
            cli::render::run_watch(&input, t, &output, &cache_dir, composition.as_deref())?;
        }
        Commands::Qa { video, json } => {
            let report = qa::run_qa(&video, json)?;
            if report.verdict == "FAIL" {
                std::process::exit(1);
            }
        }
        Commands::Gate {
            input,
            allow_warnings,
            strict_determinism,
            frames,
            video,
            cache_dir,
            composition,
            t,
            save_snapshots,
            fix,
            draft,
            max_video_cache_mb,
            remote,
            remote_key,
            error_format,
        } => {
            cli::gate::cmd_gate(
                input,
                allow_warnings,
                strict_determinism,
                frames,
                video,
                cache_dir,
                composition,
                error_format,
                t,
                save_snapshots,
                fix,
                draft,
                max_video_cache_mb,
                remote,
                remote_key,
            )?;
        }
        Commands::Diff {
            baseline,
            current,
            t,
            threshold,
            structural,
            out,
            cache_dir,
            max_video_cache_mb,
            error_format,
        } => {
            cli::inspect::cmd_diff(
                baseline,
                current,
                t,
                threshold,
                structural,
                out,
                cache_dir,
                max_video_cache_mb,
                error_format,
            )?;
        }
        #[cfg(feature = "server")]
        Commands::Studio {
            input,
            host,
            port,
            cache_dir,
        } => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(studio::run_studio(
                input.as_deref(),
                &host,
                port,
                &cache_dir,
            ))?;
        }
        #[cfg(feature = "server")]
        Commands::Preview {
            input,
            host,
            port,
            cache_dir,
        } => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(studio::run_studio(Some(&input), &host, port, &cache_dir))?;
        }
        Commands::Mcp { input } => {
            mcp::run_mcp_server(&input)?;
        }
        Commands::Beats { input, sensitivity } => {
            let beats = encoder::detect_audio_beats(&input, sensitivity)?;
            println!("{}", serde_json::to_string_pretty(&beats)?);
        }
        Commands::Update {
            check,
            version,
            force,
            json,
        } => {
            update::run_update_command(check, version.as_deref(), force, json)?;
        }
        Commands::Doctor { json } => {
            cli::setup::cmd_doctor(json)?;
        }
        Commands::Init {
            dir,
            template,
            force,
        } => {
            cli::setup::cmd_init(dir, template, force)?;
        }
    }

    Ok(())
}
