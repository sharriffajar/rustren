//! Intermediate Representation (IR) untuk rustren.
//!
//! IR adalah single source of truth yang dikonsumsi oleh renderer, validator,
//! snapshot, layout, diff, watch, dan studio. Dihasilkan oleh Compiler trait.
//!
//! Sprint 5: Hanya variant `Static` yang di-support.
//! Sprint 7 (future): Variant `Dynamic` akan menampung TSX AST + per-frame evaluator.

// Re-export penting structs biar path-nya clean: `ir::Scene`, `ir::Layer`, etc.
#[allow(unused_imports)]
pub use crate::schema::{Animation, Canvas, Layer, Scene};

/// Scene yang sudah dikompilasi dari input file (JSON/HTML/TSX).
/// Renderer dan tooling lain hanya mengkonsumsi enum ini.
#[derive(Debug, Clone)]
pub enum CompiledScene {
    /// Scene statis — sudah fully materialized. Cocok untuk JSON & HTML.
    Static(Scene),
}

impl CompiledScene {
    /// Extract static Scene.
    pub fn as_static(&self) -> &Scene {
        let CompiledScene::Static(s) = self;
        s
    }

    /// Extract mutable static Scene.
    pub fn as_static_mut(&mut self) -> &mut Scene {
        let CompiledScene::Static(s) = self;
        s
    }

    /// Total frames for a given fps.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn frame_count(&self, fps: u32) -> u32 {
        let CompiledScene::Static(s) = self;
        (s.canvas.duration_secs * fps as f32).ceil() as u32
    }
}
