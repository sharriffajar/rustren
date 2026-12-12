//! Compiler trait + dispatcher (JSON and HTML scene compilers).

use anyhow::Result;
use serde_json::Value;
use std::path::Path;

use crate::ir::CompiledScene;

pub mod html;
pub mod json;

pub trait Compiler: Send + Sync {
    fn compile(&self, path: &Path) -> Result<CompiledScene>;
    fn format_name(&self) -> &'static str;
}

/// Convert a JSON scalar/value to a template-substitution string.
pub(crate) fn json_scalar_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Detect the compiler for a scene path by file extension.
pub fn detect(path: &Path) -> Result<Box<dyn Compiler>> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("File has no extension: {:?}", path))?;

    match ext.to_lowercase().as_str() {
        "json" => Ok(Box::new(json::JsonCompiler)),
        "html" | "htm" => Ok(Box::new(html::HtmlCompiler)),
        other => Err(anyhow::anyhow!(
            "Unsupported format: .{other}\nSupported: .json (Sprint 5), .html (Sprint 6), .tsx (Sprint 7)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::CompiledScene;

    #[test]
    fn test_json_compiler_parses_showreel() {
        let path = std::path::Path::new("examples/showreel.json");
        let compiled = json::JsonCompiler.compile(path).unwrap();
        assert!(matches!(compiled, CompiledScene::Static(_)));
        let scene = compiled.as_static();
        assert_eq!(scene.canvas.width, 1280);
        assert_eq!(scene.canvas.height, 720);
    }

    #[test]
    fn test_detect_returns_json_compiler() {
        assert_eq!(detect(Path::new("examples/showreel.json")).unwrap().format_name(), "json");
    }

    #[test]
    fn test_detect_returns_html_compiler() {
        assert_eq!(detect(Path::new("examples/showreel.html")).unwrap().format_name(), "html");
    }

    #[test]
    fn test_detect_rejects_unknown_extension() {
        assert!(detect(Path::new("scene.unknown")).is_err());
    }

    #[test]
    fn test_detect_rejects_no_extension() {
        assert!(detect(Path::new("scene")).is_err());
    }

    #[test]
    fn test_compiled_scene_helpers() {
        let path = Path::new("examples/showreel.json");
        let compiled = detect(path).unwrap().compile(path).unwrap();
        assert_eq!(compiled.frame_count(30), 1800);
        assert_eq!(compiled.as_static().canvas.fps, 30);
    }
}
