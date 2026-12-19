//! Scene3D render backend selection (`auto` / `cpu` / `gpu`).
//!
//! The default build is strictly pure-CPU (`jolteon-cpu`) with no Vulkan,
//! Metal, or wgpu dependency. `auto` resolves to CPU unless a future optional
//! `gpu` feature wires a compatible `jolteon-gpu` backend.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scene3dBackend {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedScene3dBackend {
    Cpu,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    Gpu,
}

impl Scene3dBackend {
    #[allow(dead_code)]
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "cpu" => Ok(Self::Cpu),
            "gpu" => Ok(Self::Gpu),
            other => Err(format!(
                "invalid 3D backend '{other}' (expected auto, cpu, or gpu)"
            )),
        }
    }

    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }

    pub fn resolve(self) -> Result<ResolvedScene3dBackend, String> {
        match self {
            Self::Auto | Self::Cpu => Ok(ResolvedScene3dBackend::Cpu),
            Self::Gpu => {
                #[cfg(feature = "gpu")]
                {
                    Ok(ResolvedScene3dBackend::Gpu)
                }
                #[cfg(not(feature = "gpu"))]
                {
                    Err(gpu_unavailable_message())
                }
            }
        }
    }
}

pub fn gpu_unavailable_message() -> String {
    #[cfg(feature = "gpu")]
    {
        crate::scene3d::gpu::unavailable_message().to_string()
    }
    #[cfg(not(feature = "gpu"))]
    {
        "GPU 3D backend is not enabled in this build (default build is pure-CPU); \
         rebuild with `cargo build --features gpu` or use `--3d-backend cpu`"
            .to_string()
    }
}

static ACTIVE_BACKEND: AtomicU8 = AtomicU8::new(0);

pub fn set_active_backend(backend: Scene3dBackend) {
    let encoded = match backend {
        Scene3dBackend::Auto => 0,
        Scene3dBackend::Cpu => 1,
        Scene3dBackend::Gpu => 2,
    };
    ACTIVE_BACKEND.store(encoded, Ordering::Relaxed);
}

pub fn active_backend() -> Scene3dBackend {
    match ACTIVE_BACKEND.load(Ordering::Relaxed) {
        1 => Scene3dBackend::Cpu,
        2 => Scene3dBackend::Gpu,
        _ => Scene3dBackend::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_backend_names() {
        assert_eq!(Scene3dBackend::parse("auto"), Ok(Scene3dBackend::Auto));
        assert_eq!(Scene3dBackend::parse("CPU"), Ok(Scene3dBackend::Cpu));
        assert_eq!(Scene3dBackend::parse(" gpu "), Ok(Scene3dBackend::Gpu));
        assert!(Scene3dBackend::parse("vulkan").is_err());
    }

    #[test]
    fn default_auto_resolves_to_cpu_without_driver_or_gpu_feature() {
        assert_eq!(
            Scene3dBackend::Auto.resolve(),
            Ok(ResolvedScene3dBackend::Cpu)
        );
        assert_eq!(
            Scene3dBackend::Cpu.resolve(),
            Ok(ResolvedScene3dBackend::Cpu)
        );
        assert_eq!(active_backend(), Scene3dBackend::Auto);
    }

    #[test]
    fn gpu_backend_is_structured_error_in_default_build() {
        #[cfg(not(feature = "gpu"))]
        {
            let err = Scene3dBackend::Gpu.resolve().unwrap_err();
            assert!(err.contains("GPU 3D backend is not enabled"));
            assert!(err.contains("--3d-backend cpu"));
        }
        #[cfg(feature = "gpu")]
        {
            assert_eq!(
                Scene3dBackend::Gpu.resolve(),
                Ok(ResolvedScene3dBackend::Gpu)
            );
            let err = gpu_unavailable_message();
            assert!(err.contains("jolteon-gpu"));
        }
    }
}
