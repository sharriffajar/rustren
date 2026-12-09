pub mod args;
pub mod gate;
pub mod inspect;
pub mod render;

pub(crate) use args::{Cli, Commands};

use anyhow::Result;
use std::fs;
use std::path::Path;

use crate::lint;

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ErrorFormat {
    #[default]
    Text,
    Json,
}

pub(crate) fn emit_validate_error(format: &ErrorFormat, message: &str) -> Result<()> {
    emit_error(format, "invalid_scene", message)
}

pub(crate) fn emit_error(format: &ErrorFormat, code: &str, message: &str) -> Result<()> {
    match format {
        ErrorFormat::Json => {
            // Shared envelope for every command: `ok` for render/snapshot/diff
            // style consumers, `valid` for the validate contract.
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

/// Report a command failure and terminate with the requested exit code.
/// Errors that describe the scene use exit 2 (same as `validate`); I/O and
/// render-runtime failures use exit 1 so agents can tell them apart.
pub(crate) fn fail(error_format: &ErrorFormat, code: &str, message: &str, exit: i32) -> ! {
    let _ = emit_error(error_format, code, message);
    std::process::exit(exit);
}

pub(crate) fn is_json_input(input: &Path) -> bool {
    input
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
}

/// Fail early, in the requested format, when the input file does not exist.
/// I/O problems are exit 1 (runtime failure), not exit 2 (invalid scene).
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

/// JSON-only unknown-field gate, shared by `validate`, `render`, `snapshot`,
/// `layout` and `diff`. Unknown fields are a hard error so a misspelled field
/// cannot be silently ignored by a render that already passed compilation.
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
            &format!("Failed to read input: {}: {}", input.display(), e),
            1,
        ),
    };
    if let Err(e) = lint::validate_no_unknown_fields(&raw) {
        let message = gate_error_message(input, &e);
        fail(error_format, "invalid_scene", &message, 2);
    }
}

/// Turn a gate failure into a single-line message. JSON syntax errors get a
/// usable line/column; serde reports column 0 at EOF, so clamp it to 1.
pub(crate) fn gate_error_message(input: &Path, e: &anyhow::Error) -> String {
    match e.downcast_ref::<serde_json::Error>() {
        Some(syntax) => {
            // serde's Display repeats the position; keep the message once.
            let detail = syntax
                .to_string()
                .split(" at line ")
                .next()
                .unwrap_or("")
                .to_string();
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
