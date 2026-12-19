//! Optional GPU 3D backend slot (Cargo feature `gpu`, default OFF).
//!
//! The vendored `jolteon-ir` is currently pinned to the CPU-compatible IR and
//! `jolteon-gpu` is not wired in this workspace. This module keeps the
//! feature-gated integration point clean and explicit: enabling `gpu` does not
//! pull Vulkan/Metal/wgpu dependencies until a compatible upstream backend is
//! vendored, and selecting `--3d-backend gpu` returns a structured error instead
//! of silently falling back.

pub fn unavailable_message() -> &'static str {
    "GPU 3D backend feature is compiled, but jolteon-gpu is not wired for the vendored \
     jolteon-ir version yet; use `--3d-backend cpu`"
}

#[allow(dead_code)]
pub fn backend_available() -> bool {
    false
}
