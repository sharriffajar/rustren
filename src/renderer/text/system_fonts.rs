//! Android/Termux system-font directory fallback.
//!
//! `cosmic_text::FontSystem::new()` normally discovers fonts via fontconfig on
//! desktop Linux. Native Android/Termux has no fontconfig cache and keeps fonts
//! in `/system/fonts`, so we explicitly scan that directory when running on
//! Android or a Termux environment.

use cosmic_text::FontSystem;
use std::path::{Path, PathBuf};

pub(crate) const ANDROID_SYSTEM_FONTS_DIR: &str = "/system/fonts";

fn is_termux_prefix(prefix: &str) -> bool {
    prefix.to_ascii_lowercase().contains("com.termux")
}

fn env_indicates_android_or_termux() -> bool {
    if cfg!(target_os = "android") {
        return true;
    }
    if std::env::var_os("TERMUX_VERSION").is_some() || std::env::var_os("ANDROID_ROOT").is_some() {
        return true;
    }
    std::env::var("PREFIX")
        .ok()
        .is_some_and(|prefix| is_termux_prefix(&prefix))
}

fn collect_font_files_in(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_font_files_in(&path, depth + 1, out);
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let is_font = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"))
            .unwrap_or(false);
        if is_font {
            out.push(path);
        }
    }
}

pub(super) fn collect_font_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_font_files_in(dir, 0, &mut out);
    out.sort();
    out
}

/// Load `/system/fonts` as a fallback on Android/Termux. Returns the number of
/// font files successfully loaded (0 on other platforms or missing directory).
pub(crate) fn load_android_system_font_fallback(font_system: &mut FontSystem) -> usize {
    if !env_indicates_android_or_termux() {
        return 0;
    }
    let dir = Path::new(ANDROID_SYSTEM_FONTS_DIR);
    if !dir.is_dir() {
        return 0;
    }
    let mut loaded = 0usize;
    for path in collect_font_files(dir) {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        font_system.db_mut().load_font_data(bytes);
        loaded += 1;
    }
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn termux_prefix_detection() {
        assert!(is_termux_prefix("/data/data/com.termux/files/usr"));
        assert!(is_termux_prefix("/data/data/com.TERMUX/files"));
        assert!(!is_termux_prefix("/usr/local"));
    }

    #[test]
    fn collects_font_files_sorted_and_filters_extensions() {
        let dir =
            std::env::temp_dir().join(format!("rustren-system-fonts-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        for name in ["b.ttf", "a.OTF", "readme.txt", "nested/d.ttc"] {
            std::fs::write(dir.join(name), b"fake").unwrap();
        }
        let files = collect_font_files(&dir);
        let names: Vec<String> = files
            .iter()
            .map(|p| {
                p.strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(names, vec!["a.OTF", "b.ttf", "nested/d.ttc"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
