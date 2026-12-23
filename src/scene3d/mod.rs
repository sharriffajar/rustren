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
