//! Content-addressed RGBA cache for `vector2d` layers.
//!
//! Keyed by `(script_source, quantized_vars, width, height, transparent, strict)`; static layers
//! are evaluated/rasterized once and reused across frames.

#[cfg(test)]
use super::bridge::Vector2dFrame;
use super::bridge::{Vector2dOptions, render_pixmap};
#[cfg(test)]
use super::raster::pixmap_to_straight_rgba8;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tiny_skia::Pixmap;

const MAX_VECTOR2D_CACHE_ENTRIES: usize = 64;

static CACHE: LazyLock<Mutex<HashMap<[u8; 32], Arc<Pixmap>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
#[cfg(test)]
pub(crate) static VECTOR2D_CACHE_TEST_LOCK: Mutex<()> = Mutex::new(());
static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);

fn script_mentions_ident(script: &str, ident: &str) -> bool {
    let bytes = script.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if &script[start..i] == ident {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn quantize_var(v: f64) -> i64 {
    if v.is_finite() {
        (v * 10_000.0).round() as i64
    } else {
        v.to_bits() as i64
    }
}

/// Stable content key for a vector2d raster. `t`/`progress` are only included when the script
/// references them, so static layers keep hitting the same cache entry on every frame.
pub fn cache_key(script: &str, opts: &Vector2dOptions) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update((script.len() as u64).to_le_bytes());
    h.update(script.as_bytes());
    h.update(opts.width.to_le_bytes());
    h.update(opts.height.to_le_bytes());
    h.update([u8::from(opts.transparent), u8::from(opts.strict)]);
    let uses_t = script_mentions_ident(script, "t");
    let uses_progress = script_mentions_ident(script, "progress");
    h.update((opts.vars.len() as u32).to_le_bytes());
    for (k, v) in &opts.vars {
        if (k == "t" && !uses_t) || (k == "progress" && !uses_progress) {
            continue;
        }
        h.update((k.len() as u32).to_le_bytes());
        h.update(k.as_bytes());
        h.update(quantize_var(*v).to_le_bytes());
    }
    h.finalize().into()
}

pub fn render_cached_pixmap(script: &str, opts: &Vector2dOptions) -> Result<Arc<Pixmap>, String> {
    let key = cache_key(script, opts);
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(&key) {
            CACHE_HITS.fetch_add(1, Ordering::Relaxed);
            return Ok(hit.clone());
        }
    }
    CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    let frame = Arc::new(render_pixmap(script, opts)?);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= MAX_VECTOR2D_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key, frame.clone());
    Ok(frame)
}

#[cfg(test)]
pub fn render_cached(script: &str, opts: &Vector2dOptions) -> Result<Arc<Vector2dFrame>, String> {
    let pm = render_cached_pixmap(script, opts)?;
    Ok(Arc::new(Vector2dFrame {
        width: pm.width(),
        height: pm.height(),
        rgba8: pixmap_to_straight_rgba8(&pm),
    }))
}

pub fn clear_cache() {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
pub fn cache_stats() -> (u64, u64) {
    (
        CACHE_HITS.load(Ordering::Relaxed),
        CACHE_MISSES.load(Ordering::Relaxed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_script_cache_hits_for_identical_content() {
        let _guard = VECTOR2D_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        clear_cache();
        let script = r##"artboard(w=64, h=64, bg="#000000"); dot = circle(12, at=(32, 32)) | fill("#22ccff");"##;
        let mut o = Vector2dOptions {
            width: 64,
            height: 64,
            transparent: true,
            strict: false,
            vars: Default::default(),
        };
        o.vars.insert("t".into(), 0.0);
        o.vars.insert("progress".into(), 0.0);
        let (_, misses_before_first) = cache_stats();
        let first = render_cached(script, &o).unwrap();
        let (hits0, misses0) = cache_stats();
        assert_eq!(misses0, misses_before_first + 1);
        let second = render_cached(script, &o).unwrap();
        let (hits1, misses1) = cache_stats();
        assert_eq!(hits1, hits0 + 1);
        assert_eq!(misses1, misses0);
        assert_eq!(first.rgba8, second.rgba8);

        // Quantization: tiny float drift (< 1e-4) should still hit.
        o.vars.insert("t".into(), 0.000001);
        let _ = render_cached(script, &o).unwrap();
        assert_eq!(cache_stats().0, hits1 + 1);

        // A script that references t must miss when t changes.
        clear_cache();
        let (_, misses_before_anim) = cache_stats();
        let animated = r##"artboard(w=64, h=64, bg="#000000"); dot = circle(12, at=(32 + t * 5, 32)) | fill("#22ccff");"##;
        let mut oa = o.clone();
        oa.vars.insert("t".into(), 0.0);
        let _ = render_cached(animated, &oa).unwrap();
        oa.vars.insert("t".into(), 1.0);
        let _ = render_cached(animated, &oa).unwrap();
        assert_eq!(cache_stats().1, misses_before_anim + 2);
        clear_cache();
    }
}
