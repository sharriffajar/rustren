//! Scene3D render backend selection (`auto` / `cpu` / `gpu`).
//!
//! The default build is strictly pure-CPU (`jolteon-cpu`) with no Vulkan,
//! Metal, or wgpu dependency. When built with `--features gpu`, `auto` probes
//! the native GPU backend first and falls back cleanly to CPU if no compatible
//! adapter/driver is available; explicit `gpu` fails fast with the probe error.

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

    /// Resolve this backend, probing the optional native GPU backend when it
    /// could be selected. CPU-only and non-`gpu` builds never touch a driver.
    pub fn resolve(self) -> Result<ResolvedScene3dBackend, String> {
        let probe = {
            #[cfg(feature = "gpu")]
            {
                if self == Self::Cpu {
                    Ok(())
                } else {
                    crate::scene3d::gpu::probe_gpu()
                }
            }
            #[cfg(not(feature = "gpu"))]
            {
                Ok(())
            }
        };
        select_backend(self, probe)
    }
}

/// Resolve the requested backend using the result of probing the native GPU
/// context. Kept pure so tests can exercise every branch without GPU hardware.
pub fn select_backend(
    requested: Scene3dBackend,
    gpu_probe: Result<(), String>,
) -> Result<ResolvedScene3dBackend, String> {
    match requested {
        Scene3dBackend::Cpu => Ok(ResolvedScene3dBackend::Cpu),
        Scene3dBackend::Auto => {
            if cfg!(feature = "gpu") && gpu_probe.is_ok() {
                Ok(ResolvedScene3dBackend::Gpu)
            } else {
                Ok(ResolvedScene3dBackend::Cpu)
            }
        }
        Scene3dBackend::Gpu => {
            if !cfg!(feature = "gpu") {
                Err(gpu_unavailable_message())
            } else {
                match gpu_probe {
                    Ok(()) => Ok(ResolvedScene3dBackend::Gpu),
                    Err(reason) => Err(format!(
                        "GPU 3D backend (jolteon-gpu) requested but no compatible GPU adapter/driver is available: {reason}. Use `--3d-backend cpu` or install a compatible Vulkan/Metal driver."
                    )),
                }
            }
        }
    }
}

pub fn gpu_unavailable_message() -> String {
    if cfg!(feature = "gpu") {
        "GPU 3D backend (jolteon-gpu) requested but no compatible GPU adapter/driver is available; use `--3d-backend cpu`".to_string()
    } else {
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
    fn cpu_selection_is_always_cpu() {
        assert_eq!(
            select_backend(Scene3dBackend::Cpu, Ok(())),
            Ok(ResolvedScene3dBackend::Cpu)
        );
        assert_eq!(
            select_backend(Scene3dBackend::Cpu, Err("no adapter".into())),
            Ok(ResolvedScene3dBackend::Cpu)
        );
        assert_eq!(
            Scene3dBackend::Cpu.resolve(),
            Ok(ResolvedScene3dBackend::Cpu)
        );
        assert_eq!(active_backend(), Scene3dBackend::Auto);
    }

    #[test]
    fn auto_and_explicit_gpu_respect_feature_and_probe() {
        #[cfg(not(feature = "gpu"))]
        {
            assert_eq!(
                Scene3dBackend::Auto.resolve(),
                Ok(ResolvedScene3dBackend::Cpu)
            );
            let err = Scene3dBackend::Gpu.resolve().unwrap_err();
            assert!(err.contains("GPU 3D backend is not enabled"));
            assert!(err.contains("--3d-backend cpu"));
            assert_eq!(
                select_backend(Scene3dBackend::Auto, Ok(())),
                Ok(ResolvedScene3dBackend::Cpu)
            );
            let err = select_backend(Scene3dBackend::Gpu, Ok(())).unwrap_err();
            assert!(err.contains("GPU 3D backend is not enabled"));
            assert!(err.contains("--3d-backend cpu"));
        }
        #[cfg(feature = "gpu")]
        {
            assert!(matches!(
                Scene3dBackend::Auto.resolve(),
                Ok(ResolvedScene3dBackend::Cpu | ResolvedScene3dBackend::Gpu)
            ));
            assert_eq!(
                select_backend(Scene3dBackend::Auto, Ok(())),
                Ok(ResolvedScene3dBackend::Gpu)
            );
            assert_eq!(
                select_backend(Scene3dBackend::Auto, Err("no adapter".into())),
                Ok(ResolvedScene3dBackend::Cpu)
            );
            assert_eq!(
                select_backend(Scene3dBackend::Gpu, Ok(())),
                Ok(ResolvedScene3dBackend::Gpu)
            );
            let err = select_backend(Scene3dBackend::Gpu, Err("no adapter".into())).unwrap_err();
            assert!(err.contains("no compatible GPU adapter"));
            assert!(err.contains("no adapter"));
            assert!(err.contains("--3d-backend cpu"));
        }
    }
}
