//! Cross-thread render caches, frame buffer pools, and cache hit/miss telemetry.

use anyhow::{Result, anyhow};
use cosmic_text::{FontSystem, SwashCache};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, RwLock};
use tiny_skia::Pixmap;

use crate::assets::AssetStore;

use super::fx::clear_pixmap_rect;
use super::text;

pub(super) const MAX_BLUR_CACHE_ENTRIES: usize = 256;
pub(super) const MAX_WARP_CACHE_ENTRIES: usize = 512;
pub(super) const MAX_SHADOW_CACHE_ENTRIES: usize = 256;
pub(super) const MAX_SVG_RASTER_CACHE_ENTRIES: usize = 512;
pub(super) const MAX_FRAME_DEDUP_CACHE_ENTRIES: usize = 16;

/// Cache kill-switches for bisecting hit-vs-miss divergence.
///
/// `RUSTREN_DISABLE_CACHES=1` (or `all`) turns every cross-frame pixmap cache into a
/// pure pass-through; `RUSTREN_DISABLE_CACHES=blur,warp,shadow,text,svg` disables only
/// the named ones. With a cache disabled every frame takes the fresh path, so if two
/// thread counts then render identically, that cache's hit path is not pixel-exact.
pub(super) fn cache_disabled(name: &str) -> bool {
    use std::sync::OnceLock;
    static SPEC: OnceLock<(bool, Vec<String>)> = OnceLock::new();
    let (all, names) = SPEC.get_or_init(|| {
        let raw = std::env::var("RUSTREN_DISABLE_CACHES").unwrap_or_default();
        if raw.is_empty() || raw == "0" {
            return (false, Vec::new());
        }
        if raw == "1" || raw.eq_ignore_ascii_case("all") {
            return (true, Vec::new());
        }
        (
            false,
            raw.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
        )
    });
    *all || names.iter().any(|n| n == name)
}

pub(super) static SVG_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
pub(super) static SVG_CACHE_MISSES: AtomicU64 = AtomicU64::new(0);
pub(super) static BLUR_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
pub(super) static BLUR_CACHE_MISSES: AtomicU64 = AtomicU64::new(0);
pub(super) static FRAME_DEDUP_HITS: AtomicU64 = AtomicU64::new(0);
pub(super) static FRAME_DEDUP_MISSES: AtomicU64 = AtomicU64::new(0);

pub(super) type PreWarpEntry = Option<(Arc<Pixmap>, i32, i32, f32, f32)>;

pub(super) static GLOBAL_BLUR_CACHE: LazyLock<RwLock<HashMap<(u64, u32, u32), PreWarpEntry>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub(super) static GLOBAL_WARP_CACHE: LazyLock<
    RwLock<HashMap<(u64, u32, u32, u32, u32), Option<(Arc<Pixmap>, i32, i32)>>>,
> = LazyLock::new(|| RwLock::new(HashMap::new()));

pub(super) static GLOBAL_SHADOW_CACHE: LazyLock<
    RwLock<HashMap<(u32, u32, u32, u64, u32, u64), Arc<Pixmap>>>,
> = LazyLock::new(|| RwLock::new(HashMap::new()));

pub(super) static GLOBAL_FRAME_DEDUP_CACHE: LazyLock<RwLock<HashMap<u64, Arc<Vec<u8>>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

static GLOBAL_FRAME_POOL: LazyLock<std::sync::Mutex<Vec<Vec<u8>>>> =
    LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

const MAX_THREAD_RGBA_POOL_ENTRIES: usize = 32;
const MAX_POOLED_RGBA_BYTES: usize = 32 * 1024 * 1024;

thread_local! {
    static THREAD_FONT_SYS: RefCell<Option<(u64, FontSystem, SwashCache)>> = const { RefCell::new(None) };
    pub(super) static THREAD_SVG_CACHE: RefCell<HashMap<(u64, usize), resvg::usvg::Tree>> = RefCell::new(HashMap::new());
    static THREAD_FX_SCRATCH: RefCell<Option<Pixmap>> = const { RefCell::new(None) };
    static THREAD_RGBA_POOL: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
    pub(super) static THREAD_SIG_BUF: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(super) fn take_scratch_rgba(needed: usize, zeroed: bool) -> Vec<u8> {
    let reused = THREAD_RGBA_POOL.with(|cell| {
        let mut pool = cell.borrow_mut();
        pool.iter()
            .position(|b| b.capacity() >= needed)
            .map(|pos| pool.swap_remove(pos))
    });
    match reused {
        Some(mut buf) => {
            buf.resize(needed, 0);
            if zeroed {
                buf.fill(0);
            }
            buf
        }
        None => vec![0u8; needed],
    }
}

pub(super) fn recycle_scratch_rgba(buf: Vec<u8>) {
    if buf.capacity() == 0 || buf.capacity() > MAX_POOLED_RGBA_BYTES {
        return;
    }
    THREAD_RGBA_POOL.with(|cell| {
        let mut pool = cell.borrow_mut();
        if pool.len() < MAX_THREAD_RGBA_POOL_ENTRIES {
            pool.push(buf);
        }
    });
}

/// RAII scratch `Pixmap` backed by the thread-local RGBA pool (lock-free).
pub(super) struct ScratchPixmap {
    pm: Option<Pixmap>,
}

impl ScratchPixmap {
    pub(super) fn new(w: u32, h: u32) -> Option<Self> {
        let needed = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
        let size = tiny_skia::IntSize::from_wh(w, h)?;
        let buf = take_scratch_rgba(needed, true);
        let pm = Pixmap::from_vec(buf, size)?;
        Some(Self { pm: Some(pm) })
    }
}

impl std::ops::Deref for ScratchPixmap {
    type Target = Pixmap;
    fn deref(&self) -> &Self::Target {
        self.pm.as_ref().expect("ScratchPixmap already consumed")
    }
}

impl std::ops::DerefMut for ScratchPixmap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.pm.as_mut().expect("ScratchPixmap already consumed")
    }
}

impl Drop for ScratchPixmap {
    fn drop(&mut self) {
        if let Some(pm) = self.pm.take() {
            recycle_scratch_rgba(pm.take());
        }
    }
}

pub fn recycle_frame_buffer(buf: Vec<u8>) {
    let mut pool = GLOBAL_FRAME_POOL.lock().unwrap_or_else(|e| e.into_inner());
    if pool.len() < 48 {
        pool.push(buf);
    }
}

pub(super) fn recycle_rgba_buffer(buf: Vec<u8>) {
    recycle_scratch_rgba(buf);
}

pub(super) fn take_pooled_yuv_buffer(needed: usize) -> Vec<u8> {
    let mut pool = GLOBAL_FRAME_POOL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = pool.iter().position(|b| b.len() == needed) {
        return pool.swap_remove(pos);
    }
    Vec::with_capacity(needed)
}

pub(super) fn take_pooled_pixmap(base: &Pixmap) -> Option<Pixmap> {
    let needed = base.data().len();
    let mut buf = take_scratch_rgba(needed, false);
    buf.copy_from_slice(base.data());
    let size = tiny_skia::IntSize::from_wh(base.width(), base.height())?;
    Pixmap::from_vec(buf, size)
}

pub fn record_frame_dedup_hits(count: u64) {
    if count > 0 {
        FRAME_DEDUP_HITS.fetch_add(count, Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(super) static CACHE_OBSERVATION_LOCK: RwLock<()> = RwLock::new(());

fn clear_render_caches_inner() {
    GLOBAL_BLUR_CACHE
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    GLOBAL_WARP_CACHE
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    GLOBAL_SHADOW_CACHE
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    GLOBAL_FRAME_DEDUP_CACHE
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    THREAD_RGBA_POOL.with(|cell| cell.borrow_mut().clear());
    THREAD_FONT_SYS.with(|cell| {
        *cell.borrow_mut() = None;
    });
    GLOBAL_FRAME_POOL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    text::clear_text_raster_cache();
    text::clear_text_measure_cache();
    super::camera25d::clear_rack_focus_cache();
    super::lottie::bump_lottie_cache_epoch();
}

static ACTIVE_RENDER_SESSIONS: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub static RENDER_CACHE_SESSION_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn clear_render_caches_for_session() {
    #[cfg(test)]
    let _guard = CACHE_OBSERVATION_LOCK
        .read()
        .unwrap_or_else(|e| e.into_inner());
    clear_render_caches_inner();
    super::clear_extra_render_caches();
}

/// RAII session guard for cross-frame render caches.
///
/// Clears caches only when transitioning `0 -> 1` active renders (on entry)
/// and `1 -> 0` active renders (on drop), preventing concurrent HTTP server
/// jobs from wiping another in-flight job's caches mid-render while ensuring
/// caches are always released when the last render finishes or errors out.
pub struct RenderCacheGuard {
    _private: (),
}

pub fn begin_render_cache_session(reset_stats: bool) -> RenderCacheGuard {
    let prev = ACTIVE_RENDER_SESSIONS.fetch_add(1, Ordering::AcqRel);
    if prev == 0 {
        if reset_stats {
            reset_cache_stats();
            super::clear_extra_render_caches();
        } else {
            clear_render_caches_for_session();
        }
    } else if reset_stats {
        SVG_CACHE_HITS.store(0, Ordering::Relaxed);
        SVG_CACHE_MISSES.store(0, Ordering::Relaxed);
        BLUR_CACHE_HITS.store(0, Ordering::Relaxed);
        BLUR_CACHE_MISSES.store(0, Ordering::Relaxed);
        FRAME_DEDUP_HITS.store(0, Ordering::Relaxed);
        FRAME_DEDUP_MISSES.store(0, Ordering::Relaxed);
    }
    RenderCacheGuard { _private: () }
}

impl Drop for RenderCacheGuard {
    fn drop(&mut self) {
        if ACTIVE_RENDER_SESSIONS.fetch_sub(1, Ordering::AcqRel) == 1 {
            clear_render_caches_for_session();
        }
    }
}

#[cfg(test)]
pub fn clear_render_caches() {
    #[cfg(test)]
    let _session_guard = RENDER_CACHE_SESSION_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    #[cfg(test)]
    let _guard = CACHE_OBSERVATION_LOCK
        .read()
        .unwrap_or_else(|e| e.into_inner());
    clear_render_caches_inner();
}

pub fn reset_cache_stats() {
    #[cfg(test)]
    let _guard = CACHE_OBSERVATION_LOCK
        .read()
        .unwrap_or_else(|e| e.into_inner());
    SVG_CACHE_HITS.store(0, Ordering::Relaxed);
    SVG_CACHE_MISSES.store(0, Ordering::Relaxed);
    BLUR_CACHE_HITS.store(0, Ordering::Relaxed);
    BLUR_CACHE_MISSES.store(0, Ordering::Relaxed);
    FRAME_DEDUP_HITS.store(0, Ordering::Relaxed);
    FRAME_DEDUP_MISSES.store(0, Ordering::Relaxed);
    text::reset_text_cache_stats();
    clear_render_caches_inner();
}

pub fn get_cache_stats() -> (u64, u64, u64, u64) {
    (
        SVG_CACHE_HITS.load(Ordering::Relaxed),
        SVG_CACHE_MISSES.load(Ordering::Relaxed),
        BLUR_CACHE_HITS.load(Ordering::Relaxed),
        BLUR_CACHE_MISSES.load(Ordering::Relaxed),
    )
}

pub fn get_text_cache_stats() -> (u64, u64) {
    text::get_text_cache_stats()
}

pub fn get_frame_dedup_stats() -> (u64, u64) {
    (
        FRAME_DEDUP_HITS.load(Ordering::Relaxed),
        FRAME_DEDUP_MISSES.load(Ordering::Relaxed),
    )
}

pub(super) fn take_fx_scratch_pixmap(pw: u32, ph: u32) -> Result<Pixmap> {
    if let Some(pm) = THREAD_FX_SCRATCH.with(|c| c.borrow_mut().take())
        && pm.width() == pw
        && pm.height() == ph
    {
        return Ok(pm);
    }
    Pixmap::new(pw, ph).ok_or_else(|| anyhow!("Failed to allocate layer fx pixmap {}x{}", pw, ph))
}

pub(super) fn return_fx_scratch_pixmap(mut pm: Pixmap, dirty: Option<(u32, u32, u32, u32)>) {
    if let Some((x0, y0, x1, y1)) = dirty {
        clear_pixmap_rect(&mut pm, x0, y0, x1, y1);
    }
    THREAD_FX_SCRATCH.with(|c| {
        let mut borrow = c.borrow_mut();
        if borrow.is_none() {
            *borrow = Some(pm);
        }
    });
}

fn compute_fonts_fingerprint(fonts: &[Vec<u8>]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    feed(&(fonts.len() as u64).to_le_bytes());
    for font in fonts {
        feed(&(font.len() as u64).to_le_bytes());
        // Sample head, middle, and tail slices so huge TTF/OTF files fingerprint in O(1) while distinguishing any distinct font
        let n = font.len();
        feed(&font[..n.min(256)]);
        if n > 512 {
            let mid = n / 2;
            feed(&font[mid - 128..mid + 128]);
        }
        if n > 256 {
            feed(&font[n - 256..]);
        }
    }
    h
}

pub(super) fn with_thread_font_system<T, F>(assets: &AssetStore, f: F) -> Result<T>
where
    F: FnOnce(&mut FontSystem, &mut SwashCache) -> Result<T>,
{
    let font_sig = compute_fonts_fingerprint(&assets.fonts);
    // Take ownership out of the thread-local RefCell BEFORE running `f` so nested
    // Rayon work-stealing on the same thread can never panic with `RefCell already borrowed`.
    let existing = THREAD_FONT_SYS.with(|cell| cell.borrow_mut().take());
    let entry = match existing {
        Some((sig, fs, sc)) if sig == font_sig => (sig, fs, sc),
        _ => {
            let mut fs = FontSystem::new();
            text::load_android_system_font_fallback(&mut fs);
            const BUNDLED_ALLO_FONTS: &[&[u8]] = &[
                include_bytes!("../../assets/fonts/allo/Allo-Thin.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-ThinOblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-ExtraLight.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-ExtraLightOblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-Light.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-LightOblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-Regular.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-Oblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-Medium.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-MediumOblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-SemiBold.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-SemiBoldOblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-Bold.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-BoldOblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-ExtraBold.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-ExtraBoldOblique.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-Black.otf"),
                include_bytes!("../../assets/fonts/allo/Allo-BlackOblique.otf"),
            ];
            for font_bytes in BUNDLED_ALLO_FONTS {
                fs.db_mut().load_font_data(font_bytes.to_vec());
            }
            for font_bytes in &assets.fonts {
                fs.db_mut().load_font_data(font_bytes.clone());
            }
            (font_sig, fs, SwashCache::new())
        }
    };

    struct RestoreFontSys(Option<(u64, FontSystem, SwashCache)>);
    impl Drop for RestoreFontSys {
        fn drop(&mut self) {
            if let Some(val) = self.0.take() {
                let _ = THREAD_FONT_SYS.try_with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        *b = Some(val);
                    }
                });
            }
        }
    }

    let mut guard = RestoreFontSys(Some(entry));
    let (_, font_system, swash_cache) = guard.0.as_mut().unwrap();
    f(font_system, swash_cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_cache_guard_preserves_active_concurrent_sessions() {
        let _session_guard = RENDER_CACHE_SESSION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let g1 = begin_render_cache_session(false);
        const KEY: u64 = 0xDEAD_BEEF_CAFE_BABE;
        GLOBAL_FRAME_DEDUP_CACHE
            .write()
            .unwrap()
            .insert(KEY, Arc::new(vec![1, 2, 3, 4]));
        {
            // Second overlapping session must NOT wipe g1's active cache on enter or exit.
            let _g2 = begin_render_cache_session(false);
            assert!(GLOBAL_FRAME_DEDUP_CACHE.read().unwrap().contains_key(&KEY));
        }
        assert!(
            GLOBAL_FRAME_DEDUP_CACHE.read().unwrap().contains_key(&KEY),
            "dropping one concurrent session must not wipe another active session's cache"
        );
        drop(g1);
        assert!(
            !GLOBAL_FRAME_DEDUP_CACHE.read().unwrap().contains_key(&KEY),
            "dropping the last active session must clear global caches"
        );
    }
}
