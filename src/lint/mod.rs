mod determinism;
mod rules;
mod unknown_fields;

#[cfg(test)]
mod tests;

pub use determinism::{
    check_local_assets, collect_determinism_warnings, collect_determinism_warnings_structured,
};
pub use rules::{collect_lint_warnings, collect_lint_warnings_structured};
pub use unknown_fields::validate_no_unknown_fields;
pub(crate) use unknown_fields::{COMMON_LAYER_FIELDS, LAYER_KIND_FIELDS};

/// A machine-readable lint warning: a stable `code`, the path to the offending
/// node (JSON-Pointer-ish), a human message, and an optional suggested fix.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Render as the human-facing string used by the plain-text CLI output.
    pub fn to_text(&self) -> String {
        self.message.clone()
    }
}
