//! Optional external `cef-rs-renderer` sidecar bridge.
//!
//! Rustren never links `libcef.so` or a `cef` crate. Web layers call the
//! external `cef-rs-renderer render-frame` subcommand (HTML/CSS/Three.js PNG
//! frame) and composite the PNG into the normal rustren timeline. Projects
//! without `web` layers incur zero runtime cost.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

pub const SIDECAR_BIN_NAME: &str = "cef-rs-renderer";
pub const SIDECAR_ENV: &str = "RUSTREN_CEF_BIN";
pub const CEF_DIR_ENV: &str = "RUSTREN_CEF_DIR";
pub const CEF_PATH_ENV: &str = "CEF_PATH";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct CefFrame {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA8 pixels in top-left row-major order.
    pub rgba8: Vec<u8>,
}

#[derive(Debug)]
pub enum CefSidecarError {
    MissingBinary {
        detail: String,
    },
    InvalidInput {
        detail: String,
    },
    RenderFailed {
        binary: PathBuf,
        code: Option<i32>,
        detail: String,
    },
    InvalidOutput {
        binary: PathBuf,
        detail: String,
    },
}

pub fn install_hint() -> &'static str {
    "Web layers require the external `cef-rs-renderer` sidecar from \
     https://github.com/sharriffajar/cef-rs (rustren is zero-browser and never links libcef). \
     Install cef-rs and set `RUSTREN_CEF_BIN=/path/to/cef-rs-renderer` or add \
     `cef-rs-renderer` to PATH; set `RUSTREN_CEF_DIR` or `CEF_PATH` to pass `--cef-dir`."
}

impl fmt::Display for CefSidecarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingBinary { detail } => write!(f, "{detail}. {}", install_hint()),
            Self::InvalidInput { detail } => write!(f, "invalid web layer input: {detail}"),
            Self::RenderFailed {
                binary,
                code,
                detail,
            } => {
                write!(f, "cef-rs-renderer failed at {}", binary.display())?;
                if let Some(code) = code {
                    write!(f, " (exit code {code})")?;
                }
                if !detail.is_empty() {
                    write!(f, ": {detail}")?;
                }
                Ok(())
            }
            Self::InvalidOutput { binary, detail } => write!(
                f,
                "cef-rs-renderer at {} returned invalid frame: {detail}",
                binary.display()
            ),
        }
    }
}

impl std::error::Error for CefSidecarError {}

fn candidate_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["cef-rs-renderer.exe", "cef-rs-renderer"]
    } else {
        &["cef-rs-renderer"]
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn resolve_sidecar_with(
    env_override: Option<&str>,
    path_env: Option<&OsStr>,
) -> Result<PathBuf, CefSidecarError> {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let explicit = PathBuf::from(trimmed);
            if is_executable_file(&explicit) {
                return Ok(explicit);
            }
            return Err(CefSidecarError::MissingBinary {
                detail: format!(
                    "{SIDECAR_ENV} points to a missing or non-executable path: {}",
                    explicit.display()
                ),
            });
        }
    }
    if let Some(path_value) = path_env {
        for dir in std::env::split_paths(path_value) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            for name in candidate_names() {
                let candidate = dir.join(name);
                if is_executable_file(&candidate) {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(CefSidecarError::MissingBinary {
        detail: format!("`{SIDECAR_BIN_NAME}` was not found in {SIDECAR_ENV} or PATH"),
    })
}

pub fn find_sidecar() -> Result<PathBuf, CefSidecarError> {
    let env_override = std::env::var(SIDECAR_ENV).ok();
    let path_env = std::env::var_os("PATH");
    resolve_sidecar_with(env_override.as_deref(), path_env.as_deref())
}

fn find_cef_dir() -> Option<PathBuf> {
    for key in [CEF_DIR_ENV, CEF_PATH_ENV] {
        if let Ok(raw) = std::env::var(key) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed));
            }
        }
    }
    None
}

fn file_url(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let normalized = abs.to_string_lossy().replace('\\', "/");
    let mut encoded = Vec::with_capacity(normalized.len());
    for &b in normalized.as_bytes() {
        let allowed =
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/' | b':');
        if allowed {
            encoded.push(b);
        } else {
            encoded.extend_from_slice(format!("%{b:02X}").as_bytes());
        }
    }
    let encoded = String::from_utf8(encoded).unwrap_or_default();
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

/// Round dimensions up to the minimum even size accepted by cef-rs-renderer
/// (yuv420p requires even width and height). Zero/invalid sizes are rejected by
/// callers before this helper.
pub(crate) fn even_sidecar_dimensions(width: u32, height: u32) -> (u32, u32) {
    fn even_side(n: u32) -> u32 {
        let n = n.max(2);
        if n.is_multiple_of(2) {
            n
        } else {
            n.saturating_add(1)
        }
    }
    (even_side(width), even_side(height))
}

/// Crop a sidecar frame rounded up to even dimensions back to the logical
/// layer dimensions (drops the last column/row).
fn crop_rgba_to_logical(rgba8: Vec<u8>, src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    if src_w == dst_w && src_h == dst_h {
        return rgba8;
    }
    let src_stride = src_w as usize * 4;
    let dst_stride = dst_w as usize * 4;
    let mut out = vec![0u8; dst_stride * dst_h as usize];
    for y in 0..dst_h as usize {
        let src_start = y * src_stride;
        let dst_start = y * dst_stride;
        out[dst_start..dst_start + dst_stride]
            .copy_from_slice(&rgba8[src_start..src_start + dst_stride]);
    }
    out
}

fn build_render_frame_args(
    input: &Path,
    frame_index: i64,
    width: u32,
    height: u32,
    fps: u32,
    output: &Path,
    allow_root: Option<&Path>,
    cef_dir: Option<&Path>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "render-frame".into(),
        "--url".into(),
        file_url(input).into(),
        "--frame".into(),
        frame_index.to_string().into(),
        "--width".into(),
        width.to_string().into(),
        "--height".into(),
        height.to_string().into(),
        "--fps".into(),
        fps.to_string().into(),
    ];
    if let Some(root) = allow_root {
        args.push("--allow-file-root".into());
        args.push(root.as_os_str().to_os_string());
    }
    args.push("--output".into());
    args.push(output.as_os_str().to_os_string());
    if let Some(dir) = cef_dir {
        args.push("--cef-dir".into());
        args.push(dir.as_os_str().to_os_string());
    }
    args.push("--overwrite".into());
    args.push("--json".into());
    args
}

fn error_message_from_json(value: &serde_json::Value) -> Option<String> {
    if let Some(error) = value.get("error") {
        match error {
            serde_json::Value::String(text) => return Some(text.clone()),
            serde_json::Value::Object(obj) => {
                if let Some(message) = obj.get("message").and_then(|v| v.as_str()) {
                    return Some(message.to_string());
                }
                if let Some(message) = obj.get("error").and_then(|v| v.as_str()) {
                    return Some(message.to_string());
                }
                return Some(error.to_string());
            }
            _ => return Some(error.to_string()),
        }
    }
    value
        .get("message")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn extract_sidecar_error(stdout: &str, stderr: &str) -> String {
    for stream in [stdout, stderr] {
        let trimmed = stream.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Some(message) = error_message_from_json(&value)
        {
            return message.chars().take(512).collect();
        }
        for line in trimmed.lines().rev() {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim())
                && let Some(message) = error_message_from_json(&value)
            {
                return message.chars().take(512).collect();
            }
        }
    }
    let combined = format!("{}{}", stderr.trim(), stdout.trim());
    combined.trim().chars().take(512).collect()
}

fn render_frame_with_resolver<F>(
    resolve_binary: F,
    cef_dir: Option<&Path>,
    input: &Path,
    frame_index: i64,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<CefFrame, CefSidecarError>
where
    F: FnOnce() -> Result<PathBuf, CefSidecarError>,
{
    if width == 0 || height == 0 {
        return Err(CefSidecarError::InvalidInput {
            detail: format!("web layer dimensions must be non-zero, got {width}x{height}"),
        });
    }
    if fps == 0 {
        return Err(CefSidecarError::InvalidInput {
            detail: "web layer fps must be non-zero".to_string(),
        });
    }
    if frame_index < 0 {
        return Err(CefSidecarError::InvalidInput {
            detail: format!("web layer frame index must be >= 0, got {frame_index}"),
        });
    }
    if !input.is_file() {
        return Err(CefSidecarError::InvalidInput {
            detail: format!("web layer HTML file not found: {}", input.display()),
        });
    }
    let binary = resolve_binary()?;
    let output_path = std::env::temp_dir().join(format!(
        "rustren-cef-{}-{}.png",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_file(&output_path);

    let result = (|| -> Result<CefFrame, CefSidecarError> {
        let allow_root = input.parent();
        let (sidecar_w, sidecar_h) = even_sidecar_dimensions(width, height);
        let args = build_render_frame_args(
            input,
            frame_index,
            sidecar_w,
            sidecar_h,
            fps,
            &output_path,
            allow_root,
            cef_dir,
        );
        let output = Command::new(&binary)
            .args(&args)
            .output()
            .map_err(|error| CefSidecarError::RenderFailed {
                binary: binary.clone(),
                code: None,
                detail: error.to_string(),
            })?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            return Err(CefSidecarError::RenderFailed {
                binary: binary.clone(),
                code: output.status.code(),
                detail: extract_sidecar_error(&stdout, &stderr),
            });
        }
        let stdout_trimmed = stdout.trim();
        if stdout_trimmed.is_empty() {
            return Err(CefSidecarError::InvalidOutput {
                binary: binary.clone(),
                detail: "successful --json run produced empty stdout".to_string(),
            });
        }
        let payload =
            serde_json::from_str::<serde_json::Value>(stdout_trimmed).map_err(|error| {
                CefSidecarError::InvalidOutput {
                    binary: binary.clone(),
                    detail: format!("stdout is not valid --json output: {error}"),
                }
            })?;
        if payload.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Err(CefSidecarError::InvalidOutput {
                binary: binary.clone(),
                detail: format!(
                    "sidecar reported ok != true: {}",
                    stdout_trimmed.chars().take(256).collect::<String>()
                ),
            });
        }
        let bytes = fs::read(&output_path).map_err(|error| CefSidecarError::InvalidOutput {
            binary: binary.clone(),
            detail: format!("missing PNG output {}: {error}", output_path.display()),
        })?;
        let img = image::load_from_memory(&bytes)
            .map_err(|error| CefSidecarError::InvalidOutput {
                binary: binary.clone(),
                detail: format!("cannot decode PNG output: {error}"),
            })?
            .to_rgba8();
        if img.width() != sidecar_w || img.height() != sidecar_h {
            return Err(CefSidecarError::InvalidOutput {
                binary: binary.clone(),
                detail: format!(
                    "frame is {}x{}, expected {}x{} (logical {}x{} rounded up to even for yuv420p)",
                    img.width(),
                    img.height(),
                    sidecar_w,
                    sidecar_h,
                    width,
                    height
                ),
            });
        }
        let rgba8 = crop_rgba_to_logical(img.into_raw(), sidecar_w, sidecar_h, width, height);
        Ok(CefFrame {
            width,
            height,
            rgba8,
        })
    })();

    let _ = fs::remove_file(&output_path);
    result
}

pub fn render_frame(
    input: &Path,
    frame_index: i64,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<CefFrame, CefSidecarError> {
    let cef_dir = find_cef_dir();
    render_frame_with_resolver(
        find_sidecar,
        cef_dir.as_deref(),
        input,
        frame_index,
        width,
        height,
        fps,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::LayerKind;

    fn make_executable(path: &Path) {
        fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).unwrap();
        }
    }

    #[test]
    fn missing_sidecar_error_is_structured_with_install_hint() {
        let err =
            resolve_sidecar_with(Some("/definitely/missing/cef-rs-renderer"), None).unwrap_err();
        assert!(matches!(err, CefSidecarError::MissingBinary { .. }));
        let message = err.to_string();
        assert!(message.contains("cef-rs-renderer"));
        assert!(message.contains("RUSTREN_CEF_BIN"));
        assert!(message.contains("PATH"));
        assert!(message.contains("RUSTREN_CEF_DIR"));
        assert!(message.contains("Install cef-rs"));
    }

    #[test]
    fn missing_sidecar_in_empty_path_reports_missing_binary() {
        let err = resolve_sidecar_with(None, Some(OsStr::new(""))).unwrap_err();
        assert!(matches!(err, CefSidecarError::MissingBinary { .. }));
        assert!(err.to_string().contains("was not found"));
    }

    #[test]
    fn finds_sidecar_in_path() {
        let dir = std::env::temp_dir().join(format!("rustren-cef-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join(candidate_names()[0]);
        make_executable(&bin);
        let found = resolve_sidecar_with(None, Some(dir.as_os_str())).unwrap();
        assert_eq!(found, bin);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_frame_args_follow_cef_rs_contract() {
        let input = Path::new("/tmp/rustren-web-test/card scene.html");
        let args = build_render_frame_args(
            input,
            15,
            640,
            360,
            30,
            Path::new("/tmp/frame.png"),
            Some(Path::new("/tmp/rustren-web-test")),
            Some(Path::new("/opt/cef")),
        );
        let text: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(text[0], "render-frame");
        assert!(
            text.windows(2)
                .any(|w| w == ["--url", "file:///tmp/rustren-web-test/card%20scene.html"])
        );
        assert!(text.windows(2).any(|w| w == ["--frame", "15"]));
        assert!(text.windows(2).any(|w| w == ["--width", "640"]));
        assert!(text.windows(2).any(|w| w == ["--height", "360"]));
        assert!(text.windows(2).any(|w| w == ["--fps", "30"]));
        assert!(text.windows(2).any(|w| w == ["--output", "/tmp/frame.png"]));
        assert!(
            text.windows(2)
                .any(|w| w == ["--allow-file-root", "/tmp/rustren-web-test"])
        );
        assert!(text.windows(2).any(|w| w == ["--cef-dir", "/opt/cef"]));
        assert!(text.iter().any(|a| a == "--overwrite"));
        assert!(text.iter().any(|a| a == "--json"));
        assert!(!text.iter().any(|a| a == "--transparent"));
    }

    #[test]
    fn odd_web_dimensions_round_up_for_sidecar_and_crop_to_logical() {
        assert_eq!(even_sidecar_dimensions(1120, 475), (1120, 476));
        assert_eq!(even_sidecar_dimensions(475, 1), (476, 2));

        let args = build_render_frame_args(
            Path::new("/tmp/card.html"),
            0,
            1120,
            476,
            30,
            Path::new("/tmp/frame.png"),
            Some(Path::new("/tmp")),
            None,
        );
        let text: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(text.windows(2).any(|w| w == ["--width", "1120"]));
        assert!(text.windows(2).any(|w| w == ["--height", "476"]));

        let src_w = 4u32;
        let src_h = 3u32;
        let mut src = vec![0u8; (src_w * src_h * 4) as usize];
        for y in 0..src_h {
            for x in 0..src_w {
                let i = ((y * src_w + x) * 4) as usize;
                src[i] = x as u8;
                src[i + 1] = y as u8;
                src[i + 2] = 7;
                src[i + 3] = 255;
            }
        }
        let cropped = crop_rgba_to_logical(src, src_w, src_h, 3, 2);
        assert_eq!(cropped.len(), 3 * 2 * 4);
        assert_eq!(&cropped[0..4], &[0, 0, 7, 255]);
        let last = ((3 + 2) * 4) as usize;
        assert_eq!(&cropped[last..last + 4], &[2, 1, 7, 255]);
    }

    #[test]
    fn web_layer_odd_dimensions_emit_validate_warning() {
        let odd_scene: crate::schema::Scene = serde_json::from_value(serde_json::json!({
            "schema_version": "1.2",
            "canvas": { "width": 1120, "height": 475, "fps": 30, "duration_secs": 1.0 },
            "layers": [{ "type": "web", "width": 1120, "height": 475, "src": "card.html" }]
        }))
        .unwrap();
        let warnings = crate::lint::collect_lint_warnings_structured(&odd_scene);
        let warning = warnings
            .iter()
            .find(|w| w.code == "WEB_ODD_DIMENSIONS")
            .expect("odd web layer must emit WEB_ODD_DIMENSIONS");
        assert!(warning.message.contains("1120x475"));
        assert!(warning.message.contains("1120x476"));
        assert!(
            warning
                .fix
                .as_deref()
                .unwrap_or_default()
                .contains("even pixel")
        );

        let even_scene: crate::schema::Scene = serde_json::from_value(serde_json::json!({
            "schema_version": "1.2",
            "canvas": { "width": 1120, "height": 476, "fps": 30, "duration_secs": 1.0 },
            "layers": [{ "type": "web", "width": 1120, "height": 476, "src": "card.html" }]
        }))
        .unwrap();
        let even_warnings = crate::lint::collect_lint_warnings_structured(&even_scene);
        assert!(!even_warnings.iter().any(|w| w.code == "WEB_ODD_DIMENSIONS"));
    }

    #[test]
    fn sidecar_error_json_is_extracted() {
        let detail = extract_sidecar_error(
            r#"{"ok":false,"error":{"code":"PAGE_LOAD_FAILED","message":"file root denied"}}"#,
            "",
        );
        assert_eq!(detail, "file root denied");
    }

    #[test]
    fn missing_html_input_is_rejected_before_spawn() {
        let input =
            std::env::temp_dir().join(format!("rustren-missing-web-{}.html", std::process::id()));
        let err =
            render_frame_with_resolver(find_sidecar, None, &input, 0, 64, 64, 30).unwrap_err();
        assert!(matches!(err, CefSidecarError::InvalidInput { .. }));
    }

    #[test]
    fn web_layer_with_existing_html_and_missing_binary_returns_install_hint() {
        let input = std::env::temp_dir().join(format!(
            "rustren-web-missing-bin-{}.html",
            std::process::id()
        ));
        fs::write(&input, "<html><body>hi</body></html>").unwrap();
        let err = render_frame_with_resolver(
            || resolve_sidecar_with(Some("/definitely/missing/cef-rs-renderer"), None),
            None,
            &input,
            0,
            64,
            64,
            30,
        )
        .unwrap_err();
        let message = err.to_string();
        assert!(matches!(err, CefSidecarError::MissingBinary { .. }));
        assert!(message.contains("RUSTREN_CEF_BIN"));
        assert!(message.contains("Install cef-rs"));
        let _ = fs::remove_file(&input);
    }

    #[test]
    fn web_layer_schema_validates_and_collects_html_asset() {
        let dir =
            std::env::temp_dir().join(format!("rustren-web-schema-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("card.html"), "<html><body>card</body></html>").unwrap();
        for layer_type in ["web", "cef"] {
            let scene_json = serde_json::json!({
                "schema_version": "1.2",
                "canvas": { "width": 320, "height": 180, "fps": 30, "duration_secs": 1.0 },
                "layers": [{
                    "type": layer_type,
                    "name": "card",
                    "width": 320,
                    "height": 180,
                    "src": "card.html"
                }]
            })
            .to_string();
            crate::lint::validate_no_unknown_fields(&scene_json).unwrap();
            let scene: crate::schema::Scene = serde_json::from_str(&scene_json).unwrap();
            crate::capabilities::validate_scene_capabilities(&scene).unwrap();
            assert!(matches!(scene.layers[0].kind, LayerKind::Web { .. }));
            let cache = dir.join(".rustren_cache");
            let assets =
                crate::assets::AssetStore::load_for_scene_with_base(&scene, &cache, Some(&dir))
                    .unwrap();
            assert_eq!(
                assets.web_paths.get("card.html"),
                Some(&dir.join("card.html"))
            );
            assert_eq!(assets.scene_fps, 30);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
