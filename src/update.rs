//! Self-updater, SHA-256 release verification, companion runtime sync, and
//! non-blocking AI-aware update detection.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static REFRESH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/sharriffajar/rustren/releases/latest";
const RELEASES_TAG_BASE_URL: &str =
    "https://api.github.com/repos/sharriffajar/rustren/releases/tags";
const RUNTIME_ASSET_NAME: &str = "rustren-runtime.tar.gz";
const CHECKSUMS_ASSET_NAME: &str = "SHA256SUMS.txt";
const CACHE_TTL_SECS: u64 = 86_400; // 24 hours
const MAX_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024; // 128 MiB safety cap

#[derive(Debug, Serialize, Deserialize)]
struct UpdateCache {
    checked_at: u64,
    latest_version: String,
    #[serde(default)]
    release_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

/// Lightweight update hint surfaced to AI agents (MCP / `capabilities`) when a
/// newer release is cached locally. Never triggers unsolicited binary mutation.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateNotice {
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub upgrade_command: &'static str,
    pub message: String,
}

impl UpdateNotice {
    pub fn new(current: &str, latest: &str, release_url: String) -> Self {
        let upgrade_command = "rustren update";
        Self {
            current_version: current.to_string(),
            latest_version: latest.to_string(),
            release_url,
            upgrade_command,
            message: format!(
                "A newer version of rustren (v{latest}) is available (installed: v{current}). Briefly inform the user they can upgrade by running `{upgrade_command}` (do not run it without asking)."
            ),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct UpdateReport {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub updated: bool,
    pub checksum_verified: bool,
    pub runtime_updated: bool,
    pub skills_updated: usize,
    pub release_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_dir: Option<String>,
    pub upgrade_command: &'static str,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local)
            .join("rustren")
            .join("update_check.json");
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("rustren").join("update_check.json");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".cache")
            .join("rustren")
            .join("update_check.json");
    }
    std::env::temp_dir().join("rustren_update_check.json")
}

fn read_cache() -> Option<UpdateCache> {
    let raw = fs::read_to_string(cache_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_cache(cache: &UpdateCache) {
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cache) {
        let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
        if fs::write(&tmp, &json).is_ok() {
            if fs::rename(&tmp, &path).is_err() {
                let _ = fs::remove_file(&tmp);
                let _ = fs::write(&path, &json);
            }
        } else {
            let _ = fs::write(&path, &json);
        }
    }
}

fn is_android_linker_path(path: &Path) -> bool {
    if path.starts_with("/apex") {
        return true;
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().starts_with("linker"))
}

fn canonicalize_best(path: PathBuf) -> PathBuf {
    fs::canonicalize(&path).unwrap_or(path)
}

fn resolve_argv0_executable(argv0: Option<&OsStr>, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let argv0 = argv0?;
    let argv0_text = argv0.to_string_lossy();
    if argv0_text.is_empty() {
        return None;
    }
    let path = Path::new(argv0);
    let has_separator = argv0_text.contains(std::path::MAIN_SEPARATOR)
        || (cfg!(windows) && (argv0_text.contains('/') || argv0_text.contains('\\')));
    if path.is_absolute() || has_separator {
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().ok()?.join(path)
        };
        return candidate.is_file().then(|| canonicalize_best(candidate));
    }
    let path_env = path_env?;
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(argv0);
        if candidate.is_file() {
            return Some(canonicalize_best(candidate));
        }
    }
    None
}

/// Resolve the executable being updated. On Android, invoking a binary via the
/// dynamic linker can make `current_exe()` return `/apex/.../linker64` (or
/// `/system/bin/linker64`); detect that and fall back to `argv[0]`.
pub(crate) fn resolve_self_exe_inner(
    current_exe: Option<&Path>,
    argv0: Option<&OsStr>,
    path_env: Option<&OsStr>,
) -> Result<PathBuf> {
    if let Some(exe) = current_exe
        && !is_android_linker_path(exe)
    {
        return Ok(canonicalize_best(exe.to_path_buf()));
    }
    if let Some(resolved) = resolve_argv0_executable(argv0, path_env) {
        return Ok(resolved);
    }
    let current_desc = current_exe
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "<unavailable>".to_string());
    let argv_desc = argv0
        .map(|a| a.to_string_lossy().into_owned())
        .unwrap_or_else(|| "<unavailable>".to_string());
    Err(anyhow!(
        "Cannot locate the rustren executable: current_exe={current_desc}, argv[0]={argv_desc}. Invoke rustren via a valid path or ensure it is on PATH."
    ))
}

pub(crate) fn resolve_self_exe() -> Result<PathBuf> {
    let current = std::env::current_exe().ok();
    let argv0 = std::env::args_os().next();
    let path_env = std::env::var_os("PATH");
    resolve_self_exe_inner(current.as_deref(), argv0.as_deref(), path_env.as_deref())
}

/// Verify the resolved install location is writable before downloading assets.
pub(crate) fn ensure_target_writable(target_exe: &Path) -> Result<()> {
    if let Ok(meta) = fs::metadata(target_exe)
        && meta.permissions().readonly()
    {
        bail!(
            "Cannot update rustren: target executable is read-only: {}. Move rustren to a writable location (e.g. $HOME/.local/bin) or rerun with sudo.",
            target_exe.display()
        );
    }
    let parent = target_exe.parent().ok_or_else(|| {
        anyhow!(
            "Cannot update rustren: resolved target has no parent directory: {}",
            target_exe.display()
        )
    })?;
    fs::create_dir_all(parent).map_err(|error| {
        anyhow!(
            "Cannot update rustren: install directory {} is not writable ({}). Resolved target: {}. Move rustren to a writable path (e.g. $HOME/.local/bin) or rerun with sudo.",
            parent.display(),
            error,
            target_exe.display()
        )
    })?;
    let probe = parent.join(format!(
        ".rustren-write-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => Err(anyhow!(
            "Cannot update rustren: install directory {} is not writable ({}). Resolved target: {}. Move rustren to a writable path (e.g. $HOME/.local/bin) or rerun with sudo.",
            parent.display(),
            error,
            target_exe.display()
        )),
    }
}

fn old_binary_path(target_exe: &Path) -> PathBuf {
    let mut old = target_exe.as_os_str().to_os_string();
    old.push(".old");
    PathBuf::from(old)
}

#[cfg(any(windows, test))]
fn is_transient_windows_file_error(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

fn remove_file_with_retry(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        retry_windows_file_op(|| fs::remove_file(path), 8)
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

#[cfg(any(windows, test))]
fn retry_windows_file_op<T>(
    mut op: impl FnMut() -> std::io::Result<T>,
    attempts: usize,
) -> std::io::Result<T> {
    let attempts = attempts.max(1);
    for attempt in 0..attempts {
        match op() {
            Ok(value) => return Ok(value),
            Err(error) if attempt + 1 < attempts && is_transient_windows_file_error(&error) => {
                std::thread::sleep(Duration::from_millis(50 * (attempt as u64 + 1)));
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("retry helper always returns on the final attempt")
}

#[cfg(windows)]
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    retry_windows_file_op(|| fs::rename(from, to), 8)
}

/// Remove `rustren.exe.old` (and any fallback `.old-*` backups) left by a previous update.
fn cleanup_stale_old_binaries_for(target_exe: &Path) {
    let old_path = old_binary_path(target_exe);
    if old_path.exists() {
        let _ = remove_file_with_retry(&old_path);
    }
    let (Some(parent), Some(name)) = (
        target_exe.parent(),
        target_exe.file_name().and_then(|n| n.to_str()),
    ) else {
        return;
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let fallback_prefix = format!("{name}.old-");
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|entry_name| entry_name.starts_with(&fallback_prefix))
        {
            let _ = remove_file_with_retry(&entry.path());
        }
    }
}

/// Remove any leftover `rustren.exe.old` created by a previous Windows self-update.
pub fn cleanup_old_self_binary() {
    if let Ok(exe) = resolve_self_exe() {
        cleanup_stale_old_binaries_for(&exe);
    }
}

/// Parse `v0.6.2` or `0.6.2-beta.1` into `(major, minor, patch)`.
pub(crate) fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

/// Returns true if `latest` is strictly newer than `current`.
pub(crate) fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Map the current OS & CPU architecture to its prebuilt GitHub Release asset name.
pub(crate) fn current_platform_asset() -> Option<(&'static str, &'static str)> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some(("rustren-linux-x86_64.tar.gz", "rustren"))
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Some(("rustren-linux-aarch64.tar.gz", "rustren"))
    }
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    {
        Some(("rustren-android-aarch64.tar.gz", "rustren"))
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some(("rustren-macos-aarch64.tar.gz", "rustren"))
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some(("rustren-windows-x86_64.zip", "rustren.exe"))
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "android", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64"),
    )))]
    {
        None
    }
}

fn fetch_release(api_url: &str, timeout_secs: u64) -> Result<GithubRelease> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs))
        .build();
    let resp = agent
        .get(api_url)
        .set("User-Agent", &format!("rustren/{CURRENT_VERSION}"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .with_context(|| format!("Failed to query release metadata from {api_url}"))?;
    let body = resp
        .into_string()
        .context("Failed to read GitHub Releases API response")?;
    serde_json::from_str(&body).context("Failed to parse GitHub Releases API response")
}

fn release_version_and_url(rel: &GithubRelease) -> (String, String) {
    let version = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    let url = if rel.html_url.is_empty() {
        format!(
            "https://github.com/sharriffajar/rustren/releases/tag/{}",
            rel.tag_name
        )
    } else {
        rel.html_url.clone()
    };
    (version, url)
}

fn download_bytes(url: &str, timeout_secs: u64) -> Result<Vec<u8>> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", &format!("rustren/{CURRENT_VERSION}"))
        .call()
        .with_context(|| format!("Failed to download {url}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_DOWNLOAD_BYTES + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed while reading download stream from {url}"))?;
    if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
        bail!("Download from {url} exceeded safety cap ({MAX_DOWNLOAD_BYTES} bytes)");
    }
    Ok(bytes)
}

/// Compute lowercase hex SHA-256 digest of a byte slice.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Verify downloaded asset bytes against a `SHA256SUMS.txt` manifest.
pub(crate) fn verify_sha256_manifest(
    bytes: &[u8],
    asset_name: &str,
    sums_text: &str,
) -> Result<()> {
    let expected = sums_text
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let mut parts = trimmed.split_whitespace();
            let hash = parts.next()?;
            let file = parts
                .next()?
                .trim_start_matches('*')
                .trim_start_matches("./");
            let base = Path::new(file)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(file);
            (base == asset_name || file == asset_name).then(|| hash.to_ascii_lowercase())
        })
        .next()
        .ok_or_else(|| anyhow!("Asset `{asset_name}` missing from {CHECKSUMS_ASSET_NAME}"))?;

    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("Malformed SHA-256 hash in {CHECKSUMS_ASSET_NAME} for `{asset_name}`");
    }
    let actual = sha256_hex(bytes);
    if actual != expected {
        bail!(
            "SHA-256 verification failed for `{asset_name}`: expected {expected}, got {actual} (aborting update without modifying existing files)"
        );
    }
    Ok(())
}

fn has_zip_magic(archive_path: &Path) -> Result<bool> {
    let mut file = fs::File::open(archive_path)
        .with_context(|| format!("Failed to open archive {}", archive_path.display()))?;
    let mut magic = [0u8; 4];
    let read = file
        .read(&mut magic)
        .with_context(|| format!("Failed to read archive header {}", archive_path.display()))?;
    Ok(read == magic.len()
        && matches!(
            &magic,
            b"PK\x03\x04" | b"PK\x05\x06" | b"PK\x07\x08"
        ))
}

fn looks_like_windows_absolute_or_escape(name: &str) -> bool {
    if name.contains('\0')
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.split(['/', '\\']).any(|part| part == "..")
    {
        return true;
    }
    name.split(['/', '\\'])
        .next()
        .is_some_and(|first| first.as_bytes().get(1) == Some(&b':'))
}

fn extract_zip_in_process(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = fs::File::open(archive_path)
        .with_context(|| format!("Failed to open zip archive {}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("Failed to read zip archive {}", archive_path.display()))?;
    fs::create_dir_all(dest_dir)?;
    let dest_root = fs::canonicalize(dest_dir)
        .with_context(|| format!("Failed to resolve extraction directory {}", dest_dir.display()))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .with_context(|| format!("Failed to read zip entry #{index} in {}", archive_path.display()))?;
        let Some(enclosed) = entry.enclosed_name().map(Path::to_path_buf) else {
            bail!(
                "Refusing unsafe zip entry '{}' (zip-slip path traversal)",
                entry.name()
            );
        };
        if looks_like_windows_absolute_or_escape(entry.name()) {
            bail!(
                "Refusing unsafe zip entry '{}' (zip-slip path traversal)",
                entry.name()
            );
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            bail!("Refusing symlink zip entry '{}'", entry.name());
        }
        if enclosed.as_os_str().is_empty() {
            continue;
        }
        let out_path = dest_dir.join(&enclosed);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .with_context(|| format!("Failed to create directory {}", out_path.display()))?;
            continue;
        }
        if !entry.is_file() {
            bail!("Unsupported zip entry '{}' (not a regular file or directory)", entry.name());
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory {}", parent.display()))?;
            let parent_canon = fs::canonicalize(parent).with_context(|| {
                format!("Failed to resolve extraction directory {}", parent.display())
            })?;
            if !parent_canon.starts_with(&dest_root) {
                bail!(
                    "Refusing unsafe zip entry '{}' outside extraction directory",
                    entry.name()
                );
            }
        }
        let mut out = fs::File::create(&out_path)
            .with_context(|| format!("Failed to create {}", out_path.display()))?;
        std::io::copy(&mut entry, &mut out)
            .with_context(|| format!("Failed to extract zip entry '{}'", entry.name()))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode & 0o777));
        }
    }
    Ok(())
}

fn extract_archive(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    fs::create_dir_all(dest_dir)?;
    let has_zip_ext = archive_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    // A downloaded asset can be staged under a temp filename without `.zip`;
    // detect ZIP archives by magic bytes as well as extension so extraction is
    // fully in-process and never depends on PowerShell/unzip child processes.
    if has_zip_ext || has_zip_magic(archive_path)? {
        return extract_zip_in_process(archive_path, dest_dir);
    }

    let status = Command::new("tar")
        .args(["-xzf"])
        .arg(archive_path)
        .arg("-C")
        .arg(dest_dir)
        .status()
        .context("Failed to execute `tar -xzf`")?;
    if !status.success() {
        bail!(
            "Failed to extract archive {} (exit {status})",
            archive_path.display()
        );
    }
    Ok(())
}

/// Atomically swap `target_exe` with `new_binary_path` by staging on the same filesystem.
pub(crate) fn replace_binary_atomically(new_binary_path: &Path, target_exe: &Path) -> Result<()> {
    let parent = target_exe.parent().ok_or_else(|| {
        anyhow!(
            "Target executable has no parent directory: {}",
            target_exe.display()
        )
    })?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Cannot access install directory {}", parent.display()))?;

    let file_name = target_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("rustren");
    let staged = parent.join(format!(".{file_name}.update-tmp-{}", std::process::id()));
    if let Err(e) = fs::copy(new_binary_path, &staged) {
        let _ = fs::remove_file(&staged);
        return Err(e).with_context(|| {
            format!(
                "Cannot write to {} (check permissions or rerun with sudo)",
                parent.display()
            )
        });
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&staged, fs::Permissions::from_mode(0o755));
        if let Err(e) = fs::rename(&staged, target_exe) {
            let _ = fs::remove_file(&staged);
            return Err(e).with_context(|| {
                format!(
                    "Failed to replace {} (check permissions or rerun with sudo)",
                    target_exe.display()
                )
            });
        }
    }

    #[cfg(windows)]
    {
        let old_path = old_binary_path(target_exe);
        let _ = remove_file_with_retry(&old_path);
        // If a stale/locked `.old` still blocks the canonical backup name, use
        // a unique fallback backup; it is removed on the next startup.
        let backup_path = if old_path.exists() {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            parent.join(format!("{file_name}.old-{}-{nanos}", std::process::id()))
        } else {
            old_path.clone()
        };
        let had_existing = target_exe.exists();
        if had_existing && let Err(e) = rename_with_retry(target_exe, &backup_path) {
            let _ = remove_file_with_retry(&staged);
            return Err(e).with_context(|| {
                format!(
                    "Failed to move running binary {} aside (Windows sharing/access error; close other rustren processes or retry)",
                    target_exe.display()
                )
            });
        }
        if let Err(e) = rename_with_retry(&staged, target_exe) {
            if had_existing {
                let _ = rename_with_retry(&backup_path, target_exe);
            }
            let _ = remove_file_with_retry(&staged);
            return Err(e).with_context(|| {
                format!(
                    "Failed to install new binary to {} (Windows sharing/access error; the previous binary was restored)",
                    target_exe.display()
                )
            });
        }
        // The backup `.old` remains locked while this process runs and is
        // deleted by `cleanup_old_self_binary()` at the start of the next run.
    }

    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &dst_path)?;
        }
    }
    Ok(())
}

/// Sync installed Claude Code / agent skills from an extracted runtime directory when
/// skills are not disabled (`RUSTREN_NO_SKILLS != 1`).
fn sync_agent_skills_from_runtime(share_dir: &Path) -> usize {
    if std::env::var("RUSTREN_NO_SKILLS")
        .ok()
        .is_some_and(|v| v.trim() == "1")
    {
        return 0;
    }
    let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) else {
        return 0;
    };
    let claude_root = PathBuf::from(&home).join(".claude").join("skills");
    if !claude_root.exists() {
        return 0;
    }
    let rustren_skill_dir = claude_root.join("rustren");
    let _ = fs::create_dir_all(&rustren_skill_dir);
    for doc in ["SKILL.md", "REFERENCE.md", "HTML.md"] {
        let src = share_dir.join(doc);
        if src.is_file() {
            let _ = fs::copy(&src, rustren_skill_dir.join(doc));
        }
    }
    let manifest_path = share_dir.join("skills").join("manifest.json");
    let Ok(raw) = fs::read_to_string(&manifest_path) else {
        return 0;
    };
    let _ = fs::copy(&manifest_path, rustren_skill_dir.join("manifest.json"));
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return 0;
    };
    let mut updated = 0usize;
    if let Some(genres) = val.get("genre_skills").and_then(|v| v.as_array()) {
        for g in genres {
            let Some(name) = g.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let src = share_dir.join("skills").join(name).join("SKILL.md");
            if src.is_file() {
                let sub = rustren_skill_dir.join("skills").join(name);
                let top = claude_root.join(name);
                let _ = fs::create_dir_all(&sub);
                let _ = fs::create_dir_all(&top);
                if fs::copy(&src, sub.join("SKILL.md")).is_ok() {
                    let _ = fs::copy(&src, top.join("SKILL.md"));
                    updated += 1;
                }
            }
        }
    }
    updated
}

fn update_check_disabled() -> bool {
    if std::env::var_os("CI").is_some() {
        return true;
    }
    if let Ok(val) = std::env::var("RUSTREN_NO_UPDATE_CHECK") {
        let v = val.trim().to_ascii_lowercase();
        if !v.is_empty() && v != "0" && v != "false" {
            return true;
        }
    }
    false
}

/// Non-blocking update hint usable by AI agents (MCP / `capabilities`) even without a TTY.
/// Reads the 24h local cache instantaneously and triggers a 2s background refresh if stale.
pub fn cached_update_notice() -> Option<UpdateNotice> {
    if update_check_disabled() {
        return None;
    }
    let now = now_unix_secs();
    let cached = read_cache();
    let needs_refresh = cached
        .as_ref()
        .map(|c| now.saturating_sub(c.checked_at) >= CACHE_TTL_SECS)
        .unwrap_or(true);

    if needs_refresh
        && REFRESH_IN_FLIGHT
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        std::thread::spawn(move || {
            let rel = fetch_release(RELEASES_LATEST_URL, 2);
            if let Ok(rel) = rel {
                let (latest_version, release_url) = release_version_and_url(&rel);
                write_cache(&UpdateCache {
                    checked_at: now,
                    latest_version,
                    release_url,
                });
            }
            REFRESH_IN_FLIGHT.store(false, Ordering::Release);
        });
    }

    cached.and_then(|c| {
        is_newer(&c.latest_version, CURRENT_VERSION)
            .then(|| UpdateNotice::new(CURRENT_VERSION, &c.latest_version, c.release_url))
    })
}

/// Non-blocking passive update check for interactive CLI sessions.
pub fn maybe_print_update_notice() {
    if !std::io::stderr().is_terminal() {
        return;
    }
    if let Some(notice) = cached_update_notice() {
        eprintln!(
            "rustren: update available v{} -> v{} (run: {})",
            notice.current_version, notice.latest_version, notice.upgrade_command
        );
    }
}

/// Query update status (from 24h cache or live GitHub Releases API) for MCP `check_update`.
pub fn check_update_status(live: bool) -> Result<UpdateReport> {
    let (latest_version, release_url) = if live {
        let rel = fetch_release(RELEASES_LATEST_URL, 5)?;
        let (v, u) = release_version_and_url(&rel);
        write_cache(&UpdateCache {
            checked_at: now_unix_secs(),
            latest_version: v.clone(),
            release_url: u.clone(),
        });
        (v, u)
    } else if let Some(c) = read_cache() {
        (c.latest_version, c.release_url)
    } else {
        let rel = fetch_release(RELEASES_LATEST_URL, 5)?;
        let (v, u) = release_version_and_url(&rel);
        write_cache(&UpdateCache {
            checked_at: now_unix_secs(),
            latest_version: v.clone(),
            release_url: u.clone(),
        });
        (v, u)
    };

    Ok(UpdateReport {
        current_version: CURRENT_VERSION.to_string(),
        update_available: is_newer(&latest_version, CURRENT_VERSION),
        latest_version,
        updated: false,
        checksum_verified: false,
        runtime_updated: false,
        skills_updated: 0,
        release_url,
        binary_path: resolve_self_exe().ok().map(|p| p.display().to_string()),
        share_dir: crate::assets::rustren_share_dir().map(|p| p.display().to_string()),
        upgrade_command: "rustren update",
    })
}

fn perform_update_with_paths(
    api_url: &str,
    asset_name: &str,
    bin_name: &str,
    target_exe: &Path,
    share_dir: Option<&Path>,
    check_only: bool,
    force: bool,
    update_cache: bool,
) -> Result<UpdateReport> {
    let rel = fetch_release(api_url, 15)?;
    let (latest_version, release_url) = release_version_and_url(&rel);
    if update_cache {
        write_cache(&UpdateCache {
            checked_at: now_unix_secs(),
            latest_version: latest_version.clone(),
            release_url: release_url.clone(),
        });
    }
    let update_available = is_newer(&latest_version, CURRENT_VERSION);

    if check_only || (!update_available && !force) {
        return Ok(UpdateReport {
            current_version: CURRENT_VERSION.to_string(),
            latest_version,
            update_available,
            updated: false,
            checksum_verified: false,
            runtime_updated: false,
            skills_updated: 0,
            release_url,
            binary_path: Some(target_exe.display().to_string()),
            share_dir: share_dir.map(|p| p.display().to_string()),
            upgrade_command: "rustren update",
        });
    }

    ensure_target_writable(target_exe)?;

    let bin_asset = rel
        .assets
        .iter()
        .find(|a| a.name == asset_name)
        .ok_or_else(|| {
            anyhow!(
                "Prebuilt asset `{asset_name}` not found in release {}. Visit {release_url} or install via `cargo install rustren`.",
                rel.tag_name
            )
        })?;

    // Download optional SHA256SUMS.txt first (mandatory verification when published on the release!)
    let sums_text: Option<String> = match rel.assets.iter().find(|a| a.name == CHECKSUMS_ASSET_NAME)
    {
        Some(sums_asset) => {
            let bytes = download_bytes(&sums_asset.browser_download_url, 20)?;
            Some(String::from_utf8(bytes).context("SHA256SUMS.txt is not valid UTF-8")?)
        }
        None => None,
    };

    let bin_archive_bytes = download_bytes(&bin_asset.browser_download_url, 120)?;
    let checksum_verified = if let Some(ref sums) = sums_text {
        verify_sha256_manifest(&bin_archive_bytes, asset_name, sums)?;
        true
    } else {
        false
    };

    let tmp_dir = std::env::temp_dir().join(format!(
        "rustren_self_update_{}_{}",
        std::process::id(),
        now_unix_secs()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)?;

    let result = (|| -> Result<(bool, usize)> {
        let archive_path = tmp_dir.join(asset_name);
        fs::write(&archive_path, &bin_archive_bytes)?;
        let extract_dir = tmp_dir.join("bin");
        extract_archive(&archive_path, &extract_dir)?;

        let new_bin = extract_dir.join(bin_name);
        if !new_bin.is_file() {
            bail!("Extracted archive `{asset_name}` did not contain expected binary `{bin_name}`");
        }
        replace_binary_atomically(&new_bin, target_exe)?;

        // Also update companion runtime/skills bundle
        let mut runtime_updated = false;
        let mut skills_updated = 0usize;
        if let (Some(dest_share), Some(rt_asset)) = (
            share_dir,
            rel.assets.iter().find(|a| a.name == RUNTIME_ASSET_NAME),
        ) {
            let rt_bytes = download_bytes(&rt_asset.browser_download_url, 120)?;
            if let Some(ref sums) = sums_text {
                verify_sha256_manifest(&rt_bytes, RUNTIME_ASSET_NAME, sums)?;
            }
            let rt_archive = tmp_dir.join(RUNTIME_ASSET_NAME);
            fs::write(&rt_archive, &rt_bytes)?;
            let rt_extract = tmp_dir.join("runtime");
            extract_archive(&rt_archive, &rt_extract)?;
            copy_dir_recursive(&rt_extract, dest_share)?;
            runtime_updated = true;
            skills_updated = sync_agent_skills_from_runtime(dest_share);
        }

        Ok((runtime_updated, skills_updated))
    })();

    let _ = fs::remove_dir_all(&tmp_dir);
    let (runtime_updated, skills_updated) = result?;

    Ok(UpdateReport {
        current_version: CURRENT_VERSION.to_string(),
        latest_version,
        update_available,
        updated: true,
        checksum_verified,
        runtime_updated,
        skills_updated,
        release_url,
        binary_path: Some(target_exe.display().to_string()),
        share_dir: share_dir.map(|p| p.display().to_string()),
        upgrade_command: "rustren update",
    })
}

/// Explicit `rustren update` command: downloads and atomically installs the latest prebuilt
/// release (or checks only when `--check` is passed).
pub fn run_update_command(
    check_only: bool,
    version: Option<&str>,
    force: bool,
    json: bool,
) -> Result<()> {
    let api_url = if let Some(tag) = version {
        let normalized = if tag.starts_with('v') || tag.starts_with('V') {
            tag.to_string()
        } else {
            format!("v{tag}")
        };
        format!("{RELEASES_TAG_BASE_URL}/{normalized}")
    } else if let Ok(custom) = std::env::var("RUSTREN_RELEASE_API_URL")
        && !custom.trim().is_empty()
    {
        custom
    } else {
        RELEASES_LATEST_URL.to_string()
    };

    let (asset_name, bin_name) = match current_platform_asset() {
        Some(pair) => pair,
        None if check_only => ("unsupported", "rustren"),
        None => bail!(
            "No prebuilt self-update binary is published for this OS/architecture. Upgrade with: cargo install rustren"
        ),
    };
    let target_exe = resolve_self_exe().context("Cannot locate current rustren executable")?;
    let share_dir = crate::assets::rustren_share_dir();

    let effective_force = force || version.is_some();
    let report = perform_update_with_paths(
        &api_url,
        asset_name,
        bin_name,
        &target_exe,
        share_dir.as_deref(),
        check_only,
        effective_force,
        version.is_none(),
    )?;

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.updated {
        println!(
            "Updated rustren: v{} -> v{} ({})",
            report.current_version,
            report.latest_version,
            report.binary_path.as_deref().unwrap_or("rustren")
        );
        if report.checksum_verified {
            println!("  checksum: SHA-256 verified");
        }
        if report.runtime_updated {
            println!(
                "  runtime : synced to {}",
                report.share_dir.as_deref().unwrap_or("share dir")
            );
        }
        if report.skills_updated > 0 {
            println!(
                "  skills  : refreshed {} genre skill(s)",
                report.skills_updated
            );
        }
    } else if report.update_available {
        println!(
            "Update available: v{} -> v{}\nRelease: {}\nRun `rustren update` to install the prebuilt binary automatically (no Cargo required).",
            report.current_version, report.latest_version, report.release_url
        );
    } else {
        println!(
            "rustren v{} is up to date (latest: v{}).",
            report.current_version, report.latest_version
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn resolve_self_exe_detects_android_linker_and_falls_back_to_argv0() {
        let dir =
            std::env::temp_dir().join(format!("rustren_self_exe_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("rustren");
        fs::write(&bin, b"binary").unwrap();
        let expected = fs::canonicalize(&bin).unwrap();

        let apex = resolve_self_exe_inner(
            Some(Path::new("/apex/com.android.runtime/bin/linker64")),
            Some(OsStr::new("rustren")),
            Some(dir.as_os_str()),
        )
        .unwrap();
        assert_eq!(apex, expected);

        let system_linker = resolve_self_exe_inner(
            Some(Path::new("/system/bin/linker64")),
            Some(bin.as_os_str()),
            Some(OsStr::new("")),
        )
        .unwrap();
        assert_eq!(system_linker, expected);

        let named_linker = dir.join("linker64");
        fs::write(&named_linker, b"linker").unwrap();
        let from_name = resolve_self_exe_inner(
            Some(&named_linker),
            Some(bin.as_os_str()),
            Some(OsStr::new("")),
        )
        .unwrap();
        assert_eq!(from_name, expected);

        let normal = resolve_self_exe_inner(
            Some(&bin),
            Some(OsStr::new("some-other-argv0")),
            Some(OsStr::new("")),
        )
        .unwrap();
        assert_eq!(normal, expected);

        let err = resolve_self_exe_inner(
            Some(Path::new("/apex/com.android.runtime/bin/linker64")),
            Some(OsStr::new("definitely-not-on-path-rustren")),
            Some(dir.as_os_str()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("linker64"));
        assert!(
            err.to_string()
                .contains("Cannot locate the rustren executable")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_target_writable_checks_install_directory_and_names_target() {
        let dir = std::env::temp_dir().join(format!(
            "rustren_update_writable_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("rustren");
        ensure_target_writable(&target).unwrap();

        let blocker = dir.join("not-a-directory");
        fs::write(&blocker, b"file").unwrap();
        let blocked_target = blocker.join("rustren");
        let err = ensure_target_writable(&blocked_target).unwrap_err();
        let message = err.to_string();
        assert!(message.contains("not writable"));
        assert!(message.contains(&blocked_target.display().to_string()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_semver_variants() {
        assert_eq!(parse_semver("0.6.1"), Some((0, 6, 1)));
        assert_eq!(parse_semver("v0.6.2"), Some((0, 6, 2)));
        assert_eq!(parse_semver("V1.2.3-rc.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("0.7"), Some((0, 7, 0)));
        assert_eq!(parse_semver("invalid"), None);
    }

    #[test]
    fn compares_versions_correctly() {
        assert!(is_newer("v0.6.2", "0.6.1"));
        assert!(is_newer("0.7.0", "0.6.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.6.1", "0.6.1"));
        assert!(!is_newer("v0.6.0", "0.6.1"));
        assert!(!is_newer("not-a-version", "0.6.1"));
    }

    #[test]
    fn sha256_manifest_accepts_valid_and_rejects_tampered() {
        let payload = b"rustren-binary-payload-v9.9.9";
        let good_hash = sha256_hex(payload);
        let sums = format!(
            "{good_hash}  rustren-linux-x86_64.tar.gz\n\
             0000000000000000000000000000000000000000000000000000000000000000  other.tar.gz\n"
        );
        verify_sha256_manifest(payload, "rustren-linux-x86_64.tar.gz", &sums).unwrap();
        assert!(
            verify_sha256_manifest(b"TAMPERED", "rustren-linux-x86_64.tar.gz", &sums).is_err(),
            "tampered payload must fail SHA-256 verification"
        );
        assert!(
            verify_sha256_manifest(payload, "missing.tar.gz", &sums).is_err(),
            "missing entry must fail SHA-256 verification"
        );
    }

    #[cfg(unix)]
    #[test]
    fn self_update_verifies_sha256_swaps_binary_and_syncs_runtime_and_rolls_back_on_tamper() {
        let dir =
            std::env::temp_dir().join(format!("rustren_self_upd_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Build a real .tar.gz containing a fake new binary + a real runtime .tar.gz
        let src_bin_dir = dir.join("src_bin");
        fs::create_dir_all(&src_bin_dir).unwrap();
        let new_bin_bytes = b"#!/bin/sh\necho rustren-v9.9.9\n";
        fs::write(src_bin_dir.join("rustren"), new_bin_bytes).unwrap();
        let bin_tar = dir.join("rustren-linux-x86_64.tar.gz");
        assert!(
            Command::new("tar")
                .args(["-czf"])
                .arg(&bin_tar)
                .args(["-C"])
                .arg(&src_bin_dir)
                .arg("rustren")
                .status()
                .unwrap()
                .success()
        );
        let bin_tar_bytes = fs::read(&bin_tar).unwrap();

        let src_rt_dir = dir.join("src_rt");
        fs::create_dir_all(src_rt_dir.join("scripts")).unwrap();
        fs::create_dir_all(src_rt_dir.join("docs")).unwrap();
        fs::write(src_rt_dir.join("scripts/runtime.txt"), b"// mock runtime").unwrap();
        fs::write(src_rt_dir.join("docs/guide.txt"), b"// mock doc").unwrap();
        let rt_tar = dir.join("rustren-runtime.tar.gz");
        assert!(
            Command::new("tar")
                .args(["-czf"])
                .arg(&rt_tar)
                .args(["-C"])
                .arg(&src_rt_dir)
                .args(["scripts", "docs"])
                .status()
                .unwrap()
                .success()
        );
        let rt_tar_bytes = fs::read(&rt_tar).unwrap();

        // 1. Tampered SHA256SUMS MUST reject update and leave existing target binary untouched!
        let target_exe = dir.join("installed").join("rustren");
        fs::create_dir_all(target_exe.parent().unwrap()).unwrap();
        let orig_bytes = b"ORIGINAL_BINARY_v0.7.0";
        fs::write(&target_exe, orig_bytes).unwrap();
        let share_dir = dir.join("share");

        let bad_sums = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff  rustren-linux-x86_64.tar.gz\n".to_string();

        // Clean server with dynamically resolved base URL inside request handler
        let run_case = |sums_body: String| -> Result<UpdateReport> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let base = format!("http://{addr}");
            let rel_json = serde_json::json!({
                "tag_name": "v9.9.9",
                "html_url": format!("{base}/v9.9.9"),
                "assets": [
                    { "name": "rustren-linux-x86_64.tar.gz", "browser_download_url": format!("{base}/bin.tar.gz") },
                    { "name": "rustren-runtime.tar.gz", "browser_download_url": format!("{base}/rt.tar.gz") },
                    { "name": "SHA256SUMS.txt", "browser_download_url": format!("{base}/SHA256SUMS.txt") }
                ]
            })
            .to_string()
            .into_bytes();
            let routes = HashMap::from([
                ("/release".to_string(), rel_json),
                ("/bin.tar.gz".to_string(), bin_tar_bytes.clone()),
                ("/rt.tar.gz".to_string(), rt_tar_bytes.clone()),
                ("/SHA256SUMS.txt".to_string(), sums_body.into_bytes()),
            ]);
            std::thread::spawn(move || {
                for _ in 0..8 {
                    let Ok((mut stream, _)) = listener.accept() else {
                        break;
                    };
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if let Some(body) = routes.get(path) {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(body);
                    }
                }
            });
            perform_update_with_paths(
                &format!("{base}/release"),
                "rustren-linux-x86_64.tar.gz",
                "rustren",
                &target_exe,
                Some(&share_dir),
                false,
                false,
                false,
            )
        };

        // Case A: Bad checksum MUST error and preserve original binary byte-for-byte!
        assert!(run_case(bad_sums).is_err());
        assert_eq!(fs::read(&target_exe).unwrap(), orig_bytes);
        assert!(!share_dir.exists());

        // Case B: Valid SHA256SUMS MUST replace binary atomically + extract companion runtime!
        let good_sums = format!(
            "{}  rustren-linux-x86_64.tar.gz\n{}  rustren-runtime.tar.gz\n",
            sha256_hex(&bin_tar_bytes),
            sha256_hex(&rt_tar_bytes)
        );
        let report = run_case(good_sums).unwrap();
        assert!(report.updated && report.checksum_verified && report.runtime_updated);
        assert_eq!(report.latest_version, "9.9.9");
        assert_eq!(fs::read(&target_exe).unwrap(), new_bin_bytes);
        assert!(share_dir.join("scripts/runtime.txt").is_file());
        assert!(share_dir.join("docs/guide.txt").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            writer
                .start_file(
                    *name,
                    zip::write::FileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated),
                )
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    fn unique_update_test_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rustren_update_{label}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn extracts_zip_in_process_even_with_temp_filename_without_zip_extension() {
        let dir = unique_update_test_dir("zip_no_ext");
        let archive = dir.join("download.tmp");
        write_test_zip(
            &archive,
            &[
                ("rustren.exe", b"NEW_RUSTREN_BINARY"),
                ("nested/data.txt", b"nested payload"),
                ("assets/fonts/font.bin", b"font bytes"),
            ],
        );
        let dest = dir.join("extract");
        extract_archive(&archive, &dest).unwrap();
        assert_eq!(fs::read(dest.join("rustren.exe")).unwrap(), b"NEW_RUSTREN_BINARY");
        assert_eq!(
            fs::read(dest.join("nested/data.txt")).unwrap(),
            b"nested payload"
        );
        assert_eq!(
            fs::read(dest.join("assets/fonts/font.bin")).unwrap(),
            b"font bytes"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_extraction_rejects_path_traversal_and_absolute_entries() {
        let dir = unique_update_test_dir("zip_slip");
        let bad_names = [
            "../escape.txt",
            "nested/../../escape2.txt",
            "..\\escape_win.txt",
            "/absolute.txt",
            "C:\\Windows\\evil.exe",
            "C:/evil.exe",
            "\\\\server\\share\\evil.exe",
        ];
        for (idx, bad_name) in bad_names.iter().enumerate() {
            let archive = dir.join(format!("evil_{idx}.zip"));
            write_test_zip(&archive, &[(bad_name, b"owned")]);
            let dest = dir.join(format!("extract_{idx}"));
            let err = extract_archive(&archive, &dest).unwrap_err();
            let message = format!("{err:#}");
            assert!(
                message.contains("zip-slip") || message.contains("unsafe zip entry"),
                "unexpected zip-slip error for {bad_name}: {message}"
            );
        }
        assert!(!dir.join("escape.txt").exists());
        assert!(!dir.join("escape2.txt").exists());
        assert!(!dir.join("escape_win.txt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_stale_old_binaries_removes_old_and_fallback_backups() {
        let dir = unique_update_test_dir("cleanup_old");
        let target = dir.join("rustren.exe");
        fs::write(&target, b"installed").unwrap();
        let old = dir.join("rustren.exe.old");
        let fallback = dir.join("rustren.exe.old-123-456");
        let unrelated = dir.join("unrelated.old");
        fs::write(&old, b"old").unwrap();
        fs::write(&fallback, b"fallback").unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        cleanup_stale_old_binaries_for(&target);
        assert!(!old.exists());
        assert!(!fallback.exists());
        assert!(target.exists());
        assert!(unrelated.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn classifies_windows_sharing_violation_errors_for_retry() {
        assert!(is_transient_windows_file_error(&std::io::Error::from_raw_os_error(5)));
        assert!(is_transient_windows_file_error(&std::io::Error::from_raw_os_error(32)));
        assert!(is_transient_windows_file_error(&std::io::Error::from_raw_os_error(33)));
        assert!(!is_transient_windows_file_error(&std::io::Error::from_raw_os_error(2)));

        let mut calls = 0usize;
        let value = retry_windows_file_op(
            || {
                calls += 1;
                if calls < 3 {
                    Err(std::io::Error::from_raw_os_error(32))
                } else {
                    Ok(42)
                }
            },
            5,
        )
        .unwrap();
        assert_eq!(value, 42);
        assert_eq!(calls, 3);

        let mut non_transient_calls = 0usize;
        let err = retry_windows_file_op(
            || {
                non_transient_calls += 1;
                Err::<(), _>(std::io::Error::from_raw_os_error(2))
            },
            5,
        )
        .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(2));
        assert_eq!(non_transient_calls, 1);
    }
}
