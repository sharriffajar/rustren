//! Optional native GPU 3D backend via the vendored `jolteon-gpu` crate
//! (Vulkan on Linux/Windows, Metal on macOS, stub on other OSes).
//!
//! `GpuContext` is intentionally kept in thread-local storage: the upstream
//! Vulkan/Metal context wraps `Rc`-based handles and is `!Send`. Rustren's
//! renderer runs frames on Rayon worker threads, so each worker lazily creates
//! and reuses its own context. The default build never compiles this module or
//! links `ash`/Vulkan.

use jolteon_cpu::RenderOutput;
use jolteon_gpu::GpuContext;
use jolteon_ir::{RenderConfig, Scene};
use std::cell::RefCell;

enum GpuSlot {
    Ready(GpuContext),
    Failed(String),
}

thread_local! {
    static GPU_SLOT: RefCell<Option<GpuSlot>> = const { RefCell::new(None) };
}

fn with_gpu_context<T>(f: impl FnOnce(&GpuContext) -> Result<T, String>) -> Result<T, String> {
    GPU_SLOT.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let next = match GpuContext::new() {
                Ok(ctx) => GpuSlot::Ready(ctx),
                Err(error) => GpuSlot::Failed(format!("GPU 3D backend unavailable: {error}")),
            };
            *slot = Some(next);
        }
        match slot.as_ref().expect("GPU slot initialized") {
            GpuSlot::Ready(ctx) => f(ctx),
            GpuSlot::Failed(error) => Err(error.clone()),
        }
    })
}

pub(crate) fn probe_gpu() -> Result<(), String> {
    with_gpu_context(|ctx| {
        let _ = ctx.device_name();
        Ok(())
    })
}

pub(crate) fn device_name() -> Option<String> {
    with_gpu_context(|ctx| Ok(ctx.device_name().to_string())).ok()
}

pub(crate) fn render_scene_gpu(scene: &Scene, cfg: &RenderConfig) -> Result<RenderOutput, String> {
    with_gpu_context(|ctx| jolteon_gpu::render_scene_gpu(ctx, scene, cfg))
}

pub(crate) fn render_scene_gpu_rgba8(
    scene: &Scene,
    cfg: &RenderConfig,
) -> Result<Vec<u8>, String> {
    with_gpu_context(|ctx| jolteon_gpu::render_scene_gpu_rgba8(ctx, scene, cfg))
}
