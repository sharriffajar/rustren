mod determinism;
mod rules;
mod unknown_fields;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub use determinism::collect_determinism_warnings;
pub use determinism::{check_local_assets, collect_determinism_warnings_structured};
pub use rules::{collect_lint_warnings, collect_lint_warnings_structured};
pub use unknown_fields::validate_no_unknown_fields;
#[cfg(test)]
pub(crate) use unknown_fields::{COMMON_LAYER_FIELDS, LAYER_KIND_FIELDS};

use crate::schema::Scene;
use std::path::Path;

/// A machine-readable lint warning: a stable `code`, the path to the offending
/// node (JSON-Pointer-ish), a human message, and an optional suggested fix.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LintWarning {
    pub code: &'static str,
    /// Path of the representative (first) offending node.
    pub path: String,
    pub message: String,
    pub fix: Option<String>,
    /// Every offending path when the warning summarizes more than one node.
    /// Empty for single-node warnings, where `path` is already enough.
    pub affected_paths: Vec<String>,
}

impl LintWarning {
    pub(crate) fn new(
        code: &'static str,
        path: impl Into<String>,
        message: impl Into<String>,
        fix: Option<String>,
    ) -> Self {
        Self {
            code,
            path: path.into(),
            message: message.into(),
            fix,
            affected_paths: Vec::new(),
        }
    }

    /// Render as the human-facing string used by the plain-text CLI output.
    pub fn to_text(&self) -> String {
        self.message.clone()
    }
}

/// Unified validation result shared across CLI `validate`, CLI `gate`, and MCP `validate_scene`.
pub struct SceneValidationReport {
    pub scene: Scene,
    pub format: &'static str,
    pub warnings: Vec<LintWarning>,
}

/// Compile, check unknown fields (JSON), validate schema capabilities, and collect all
/// lint/determinism/local-asset/HTML-source warnings from a single shared pipeline.
pub fn validate_scene_file(
    input: &Path,
    composition: Option<&str>,
    strict_determinism: bool,
    check_assets: bool,
    ignore_unknown: bool,
) -> anyhow::Result<SceneValidationReport> {
    let is_json = input
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if is_json && !ignore_unknown {
        let raw = std::fs::read_to_string(input)?;
        validate_no_unknown_fields(&raw)?;
    }
    let compiler = crate::compilers::detect(input)?;
    let mut compiled = compiler.compile(input)?;
    let scene = compiled.as_static_mut();
    if let Some(name) = composition {
        scene.apply_profile(name)?;
    }
    crate::capabilities::validate_scene_capabilities(scene)?;
    let format = compiler.format_name();
    let html_raw = (format == "html")
        .then(|| std::fs::read_to_string(input))
        .transpose()?;
    let warnings = collect_scene_warnings(
        scene,
        strict_determinism,
        check_assets,
        input.parent(),
        html_raw.as_deref(),
    );
    Ok(SceneValidationReport {
        scene: scene.clone(),
        format,
        warnings,
    })
}

/// Collect all lint, determinism, local-asset, and (for HTML) source warnings.
pub fn collect_scene_warnings(
    scene: &Scene,
    strict_determinism: bool,
    check_assets: bool,
    base_dir: Option<&Path>,
    html_source: Option<&str>,
) -> Vec<LintWarning> {
    let mut out = collect_lint_warnings_structured(scene);
    if strict_determinism {
        out.extend(collect_determinism_warnings_structured(scene));
    }
    if check_assets {
        out.extend(check_local_assets(scene, base_dir));
    }
    if let Some(raw) = html_source {
        out.extend(
            crate::source_map::lint_html_source(raw)
                .into_iter()
                .map(|i| LintWarning::new(i.code, i.path, i.message, i.fix)),
        );
    }
    out
}
