use std::sync::{LazyLock, Mutex};

#[derive(Default, Clone, Copy)]
struct Totals {
    frames: u32,
    bvh_or_load_ms: f64,
    ibl_setup_ms: f64,
    render_pixels_ms: f64,
    alpha_composite_ms: f64,
    encode_ms: f64,
}

static TOTALS: LazyLock<Mutex<Totals>> = LazyLock::new(|| Mutex::new(Totals::default()));

pub fn enabled() -> bool {
    std::env::var_os("RUSTREN_SCENE3D_PROFILE").is_some()
}

pub fn record_frame(
    bvh_or_load_ms: f64,
    ibl_setup_ms: f64,
    render_pixels_ms: f64,
    alpha_composite_ms: f64,
) {
    if !enabled() {
        return;
    }
    let mut t = TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    t.frames += 1;
    t.bvh_or_load_ms += bvh_or_load_ms;
    t.ibl_setup_ms += ibl_setup_ms;
    t.render_pixels_ms += render_pixels_ms;
    t.alpha_composite_ms += alpha_composite_ms;
}

pub fn record_encode(ms: f64) {
    if !enabled() {
        return;
    }
    let mut t = TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    t.encode_ms += ms;
}

pub fn report(label: &str) {
    if !enabled() {
        return;
    }
    let mut t = TOTALS.lock().unwrap_or_else(|e| e.into_inner());
    if t.frames == 0 && t.encode_ms == 0.0 {
        return;
    }
    let frames = t.frames.max(1) as f64;
    let parallel = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(0);
    let release = !cfg!(debug_assertions);
    eprintln!(
        "[scene3d-profile] {label} frames={} release={} parallel={} avg_ms: bvh_or_load={:.2} ibl_setup={:.2} render_pixels={:.2} alpha_composite={:.2} encode={:.2}",
        t.frames,
        release,
        parallel,
        t.bvh_or_load_ms / frames,
        t.ibl_setup_ms / frames,
        t.render_pixels_ms / frames,
        t.alpha_composite_ms / frames,
        t.encode_ms / frames,
    );
    *t = Totals::default();
}
