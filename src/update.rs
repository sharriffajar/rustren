use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str = "https://api.github.com/repos/sharriffajar/rustren/releases/latest";
const CACHE_TTL_SECS: u64 = 86_400; // 24 hours

#[derive(Debug, Serialize, Deserialize)]
struct UpdateCache {
    checked_at: u64,
    latest_version: String,
    #[serde(default)]
    release_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
}

#[derive(Debug, Serialize)]
struct UpdateReport {
    current_version: String,
    latest_version: String,
    update_available: bool,
    release_url: String,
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
        return PathBuf::from(local).join("rustren").join("update_check.json");
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("rustren").join("update_check.json");
        }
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
        let _ = fs::write(path, json);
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

fn fetch_latest_release(timeout_secs: u64) -> Result<(String, String)> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs))
        .build();
    let resp = agent
        .get(RELEASES_API_URL)
        .set("User-Agent", &format!("rustren/{CURRENT_VERSION}"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .context("Failed to query GitHub Releases API")?;
    let body = resp
        .into_string()
        .context("Failed to read GitHub Releases API response")?;
    let rel: GithubRelease =
        serde_json::from_str(&body).context("Failed to parse GitHub Releases API response")?;
    let version = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    let url = if rel.html_url.is_empty() {
        format!(
            "https://github.com/sharriffajar/rustren/releases/tag/{}",
            rel.tag_name
        )
    } else {
        rel.html_url
    };
    Ok((version, url))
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

/// Non-blocking passive update check. Prints a 1-line notice to stderr when
/// a newer release is cached; refreshes the cache in a background thread when
/// stale (>24h) so CLI startup latency is unaffected.
pub fn maybe_print_update_notice() {
    if update_check_disabled() || !std::io::stderr().is_terminal() {
        return;
    }
    let now = now_unix_secs();
    if let Some(cache) = read_cache() {
        if is_newer(&cache.latest_version, CURRENT_VERSION) {
            eprintln!(
                "rustren: update available v{CURRENT_VERSION} -> v{} (run: rustren update)",
                cache.latest_version
            );
        }
        if now.saturating_sub(cache.checked_at) < CACHE_TTL_SECS {
            return;
        }
    }
    // Refresh cache asynchronously with a short timeout; never block exit.
    std::thread::spawn(move || {
        if let Ok((latest_version, release_url)) = fetch_latest_release(2) {
            write_cache(&UpdateCache {
                checked_at: now,
                latest_version,
                release_url,
            });
        }
    });
}

/// Explicit `rustren update` command: checks GitHub Releases immediately,
/// refreshes the local cache, and prints upgrade instructions (or JSON).
pub fn run_update_command(json: bool) -> Result<()> {
    let (latest_version, release_url) = fetch_latest_release(5)?;
    write_cache(&UpdateCache {
        checked_at: now_unix_secs(),
        latest_version: latest_version.clone(),
        release_url: release_url.clone(),
    });
    let update_available = is_newer(&latest_version, CURRENT_VERSION);

    if json {
        let report = UpdateReport {
            current_version: CURRENT_VERSION.to_string(),
            latest_version,
            update_available,
            release_url,
        };
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if update_available {
        println!(
            "Update available: v{CURRENT_VERSION} -> v{latest_version}\n\
             Release: {release_url}\n\
             Upgrade: cargo install --git https://github.com/sharriffajar/rustren --force"
        );
    } else {
        println!("rustren v{CURRENT_VERSION} is up to date (latest: v{latest_version}).");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
