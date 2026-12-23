//! Native Jolteon 3D bridge (pure-CPU by default, optional native GPU backend) for rustren's unified 2D/2.5D/3D pipeline.

pub mod backend;
pub mod bridge;
pub mod cache;
pub mod gltf_anim;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod inspect;
pub mod profile;
pub mod validate;

pub use backend::{Scene3dBackend, active_backend, set_active_backend};
pub use bridge::Scene3dOptions;

pub fn clear_cache() {
    cache::clear_cache();
}

/// Concise single-line description of the active 3D backend & GPU tier, plus
/// whether native hardware GPU 3D acceleration is ready.
#[cfg_attr(not(feature = "server"), allow(dead_code))]
pub fn gpu_3d_summary() -> (String, bool) {
    #[cfg(feature = "gpu")]
    {
        if active_backend() == Scene3dBackend::Cpu {
            return (
                "tier3_cpu (jolteon-cpu; forced via --3d-backend cpu)".to_string(),
                false,
            );
        }
        match gpu::probe_gpu() {
            Ok(()) => {
                let dev = gpu::device_name().unwrap_or_else(|| "unknown adapter".to_string());
                let detail = match gpu::gpu_tier() {
                    Some(jolteon_gpu::GpuTier::Tier2ComputeBvh) => {
                        format!("tier2_compute_bvh ready: {dev} (jolteon-gpu compute SW-BVH)")
                    }
                    _ => format!("tier1_rt ready: {dev} (jolteon-gpu)"),
                };
                (detail, true)
            }
            Err(reason) => (format!("tier3_cpu fallback (jolteon-cpu): {reason}"), false),
        }
    }
    #[cfg(not(feature = "gpu"))]
    {
        ("tier3_cpu (pure-CPU build, jolteon-cpu)".to_string(), false)
    }
}
