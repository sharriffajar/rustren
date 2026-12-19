pub mod args;
pub mod gate;
pub mod inspect;
pub mod render;
pub mod setup;

pub(crate) use args::{Cli, Commands};

use anyhow::Result;
use std::fs;
use std::path::Path;

use crate::{capabilities, compilers, lint, schema::Scene};

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ErrorFormat {
    #[default]
    Text,
    Json,
}

pub(crate) fn emit_error(format: &ErrorFormat, code: &str, message: &str) -> Result<()> {
    match format {
        ErrorFormat::Json => {
            let payload = serde_json::json!({
                "ok": false,
                "valid": false,
                "error": { "code": code, "message": message },
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        ErrorFormat::Text => eprintln!("error: {message}"),
    }
    Ok(())
}

/// Report a command failure and terminate with `exit` (2 = invalid scene, 1 = runtime/IO).
pub(crate) fn fail(error_format: &ErrorFormat, code: &str, message: &str, exit: i32) -> ! {
    let _ = emit_error(error_format, code, message);
    std::process::exit(exit);
}

pub(crate) fn is_json_input(input: &Path) -> bool {
    input
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

pub(crate) fn require_input(input: &Path, error_format: &ErrorFormat) {
    if !input.exists() {
        fail(
            error_format,
            "input_error",
            &format!("input file not found: {}", input.display()),
            1,
        );
    }
}

/// JSON-only unknown-field gate, shared by `validate`, `render`, `snapshot`, `layout`, `diff`, `gate`.
pub(crate) fn check_json_unknown_fields(input: &Path, error_format: &ErrorFormat) {
    if !is_json_input(input) {
        return;
    }
    require_input(input, error_format);
    let raw = match fs::read_to_string(input) {
        Ok(raw) => raw,
        Err(e) => fail(
            error_format,
            "input_error",
            &format!("Failed to read input: {}: {e}", input.display()),
            1,
        ),
    };
    if let Err(e) = lint::validate_no_unknown_fields(&raw) {
        fail(
            error_format,
            "invalid_scene",
            &gate_error_message(input, &e),
            2,
        );
    }
}

/// Detect compiler, compile scene, apply optional composition profile, and validate capabilities.
pub(crate) fn compile_and_validate(
    input: &Path,
    composition: Option<&str>,
    error_format: &ErrorFormat,
) -> (Scene, &'static str) {
    let compiler = match compilers::detect(input) {
        Ok(c) => c,
        Err(e) => fail(error_format, "unsupported_format", &format!("{e:#}"), 2),
    };
    let mut compiled = match compiler.compile(input) {
        Ok(c) => c,
        Err(e) => fail(error_format, "invalid_scene", &format!("{e:#}"), 2),
    };
    let scene = compiled.as_static_mut();
    if let Some(name) = composition
        && let Err(e) = scene.apply_profile(name)
    {
        fail(error_format, "invalid_scene", &format!("{e:#}"), 2);
    }
    if let Err(e) = capabilities::validate_scene_capabilities(scene) {
        fail(error_format, "invalid_scene", &format!("{e:#}"), 2);
    }
    (scene.clone(), compiler.format_name())
}

/// Turn a gate failure into a single-line message with deduplicated line/column for JSON syntax errors.
pub(crate) fn gate_error_message(input: &Path, e: &anyhow::Error) -> String {
    match e.downcast_ref::<serde_json::Error>() {
        Some(syntax) => {
            let detail = syntax.to_string();
            let detail = detail.split(" at line ").next().unwrap_or("");
            format!(
                "JSON syntax error in {:?} (line {}, column {}): {}",
                input,
                syntax.line(),
                syntax.column().max(1),
                detail
            )
        }
        None => e.to_string(),
    }
}
