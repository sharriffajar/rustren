//! Compiler trait + dispatcher (single strict JSON scene format).

use anyhow::Result;
use serde_json::Value;
use std::path::Path;

use crate::ir::CompiledScene;
use std::collections::HashMap;

pub mod json;

/// Substitutes `{{key}}` and `{{key|default}}` placeholders in a template string.
pub fn substitute_variables(template: &str, vars: &HashMap<String, String>) -> String {
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        result.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            result.push_str("{{");
            rest = after_open;
            continue;
        };
        let expr = after_open[..end].trim();
        if let Some((key, default_val)) = expr.split_once('|') {
            let val = vars
                .get(key.trim())
                .map(String::as_str)
                .unwrap_or(default_val.trim());
            result.push_str(val);
        } else if let Some(val) = vars.get(expr) {
            result.push_str(val);
        } else {
            result.push_str("{{");
            result.push_str(&after_open[..end]);
            result.push_str("}}");
        }
        rest = &after_open[end + 2..];
    }
    result.push_str(rest);
    result
}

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
        other => Err(anyhow::anyhow!(
            "Unsupported format: .{other}
Supported: .json"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_returns_json_compiler() {
        assert_eq!(
            detect(Path::new("examples/showreel.json"))
                .unwrap()
                .format_name(),
            "json"
        );
    }

    #[test]
    fn test_detect_rejects_unknown_extension() {
        assert!(detect(Path::new("scene.unknown")).is_err());
    }

    #[test]
    fn test_detect_rejects_no_extension() {
        assert!(detect(Path::new("scene")).is_err());
    }
}
