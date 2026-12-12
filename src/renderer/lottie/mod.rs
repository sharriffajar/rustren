mod assets;
mod eval;
mod pixmap;
mod render;
mod shapes;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::Value;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use eval::clear_compiled_prop_caches;
use pixmap::{acquire_zeroed_pixmap, find_alpha_bounds, release_zeroed_pixmap};
use render::render_layer_list;

static LOTTIE_CACHE_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub(super) static ALLOW_LOTTIE_FS_READS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

pub(crate) fn bump_lottie_cache_epoch() {
    LOTTIE_CACHE_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(feature = "server")]
pub fn set_allow_lottie_fs_reads(allow: bool) {
    ALLOW_LOTTIE_FS_READS.store(allow, std::sync::atomic::Ordering::Relaxed);
}

thread_local! {
    static LOTTIE_THREAD_EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Scoped per-render color overrides (`sid` / `nm` / lowercase `#rrggbb` -> RGBA `[0..1]`).
    static LOTTIE_COLOR_OVERRIDES: RefCell<Option<HashMap<String, [f32; 4]>>> = const { RefCell::new(None) };
}

fn sync_thread_lottie_epoch() {
    let global = LOTTIE_CACHE_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
    LOTTIE_THREAD_EPOCH.with(|cell| {
        if cell.get() != global {
            clear_compiled_prop_caches();
            cell.set(global);
        }
    });
}

fn parse_override_hex(hex: &str) -> Option<[f32; 4]> {
    let s = hex.trim().trim_start_matches('#');
    if !s.is_ascii() {
        return None;
    }
    match s.len() {
        3 => {
            let r = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
            Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
        }
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            let a = u8::from_str_radix(&s[6..8], 16).ok()?;
            Some([
                r as f32 / 255.0,
                g as f32 / 255.0,
                b as f32 / 255.0,
                a as f32 / 255.0,
            ])
        }
        _ => None,
    }
}

pub(super) fn resolve_color_override(item: &Value, base: [f32; 4]) -> [f32; 4] {
    LOTTIE_COLOR_OVERRIDES.with(|cell| {
        let borrow = cell.borrow();
        let Some(map) = borrow.as_ref() else {
            return base;
        };
        if let Some(sid) = item
            .get("c")
            .and_then(|c| c.get("sid"))
            .and_then(|v| v.as_str())
            .or_else(|| item.get("sid").and_then(|v| v.as_str()))
            && let Some(ov) = map.get(sid)
        {
            return [ov[0], ov[1], ov[2], ov[3] * base[3]];
        }
        if let Some(nm) = item.get("nm").and_then(|v| v.as_str())
            && let Some(ov) = map.get(nm)
        {
            return [ov[0], ov[1], ov[2], ov[3] * base[3]];
        }
        let hex_key = format!(
            "#{:02x}{:02x}{:02x}",
            (base[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (base[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (base[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        );
        if let Some(ov) = map.get(&hex_key) {
            return [ov[0], ov[1], ov[2], ov[3] * base[3]];
        }
        base
    })
}

/// Pure-Rust CPU Lottie (Bodymovin JSON) vector renderer on `tiny_skia`.
/// Supports:
/// - Composition `w`, `h`, `fr`, `ip`, `op`
/// - Shape layers (`ty: 4`), Image layers (`ty: 2`, embedded base64 or local path), Solid layers (`ty: 1`), Null layers (`ty: 3`), Precomp layers (`ty: 0`)
/// - Layer parenting (`ind` / `parent`), `ip`/`op` visibility, `ks` transform (`a`, `p`, `s`, `r`, `o`)
/// - Track mattes (`tt: 1..4` Alpha / AlphaInv / Luma / LumaInv, explicit `tp` or legacy previous-layer matte, `td` matte source suppression)
/// - Static & keyframed properties with cubic-bezier easing, hold frames, and smooth bezier shape morphing
/// - Shapes: `gr` (group + `tr`), `rc` (rect), `el` (ellipse), `sr` (star/polygon), `sh` (bezier path + morph), `fl` (solid fill), `st` (solid stroke), `gf` (linear/radial gradient fill + alpha stops), `gs` (gradient stroke), `tm` (trim paths)
#[allow(dead_code)]
pub fn render_lottie_json(
    pixmap: &mut Pixmap,
    json_bytes: &[u8],
    time_sec: f32,
    loop_animation: bool,
    speed: f32,
    rx: f32,
    ry: f32,
    w: f32,
    h: f32,
    rot_deg: f32,
    opacity: f32,
) -> bool {
    let Ok(doc) = serde_json::from_slice::<Value>(json_bytes) else {
        return false;
    };
    let ok = render_lottie_doc(
        pixmap,
        &doc,
        time_sec,
        loop_animation,
        speed,
        rx,
        ry,
        w,
        h,
        rot_deg,
        opacity,
    );
    clear_compiled_prop_caches();
    ok
}

pub fn render_lottie_doc(
    pixmap: &mut Pixmap,
    doc: &Value,
    time_sec: f32,
    loop_animation: bool,
    speed: f32,
    rx: f32,
    ry: f32,
    w: f32,
    h: f32,
    rot_deg: f32,
    opacity: f32,
) -> bool {
    let dst_tf = Transform::from_translate(rx, ry).post_concat(Transform::from_rotate_at(
        rot_deg,
        rx + w * 0.5,
        ry + h * 0.5,
    ));
    render_lottie_doc_ex(
        pixmap,
        doc,
        time_sec,
        loop_animation,
        speed,
        None,
        None,
        w,
        h,
        dst_tf,
        opacity,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_lottie_doc_ex(
    pixmap: &mut Pixmap,
    doc: &Value,
    time_sec: f32,
    loop_animation: bool,
    speed: f32,
    progress_override: Option<f32>,
    color_overrides: Option<&HashMap<String, String>>,
    w: f32,
    h: f32,
    dst_tf: Transform,
    opacity: f32,
) -> bool {
    sync_thread_lottie_epoch();
    let comp_w = doc.get("w").and_then(|v| v.as_f64()).unwrap_or(512.0) as f32;
    let comp_h = doc.get("h").and_then(|v| v.as_f64()).unwrap_or(512.0) as f32;
    let fr = doc.get("fr").and_then(|v| v.as_f64()).unwrap_or(30.0) as f32;
    let ip = doc.get("ip").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let op = doc.get("op").and_then(|v| v.as_f64()).unwrap_or(60.0) as f32;

    if comp_w <= 0.0 || comp_h <= 0.0 || op <= ip {
        return false;
    }

    let dur_frames = (op - ip).max(1.0);
    let frame = if let Some(p) = progress_override {
        ip + p.clamp(0.0, 1.0) * (dur_frames - 0.001).max(0.0)
    } else {
        let raw_frame = time_sec.max(0.0) * speed.max(0.0) * fr;
        if loop_animation {
            ip + (raw_frame % dur_frames)
        } else {
            (ip + raw_frame).min(op - 0.001)
        }
    };

    let off_w = (w.ceil() as u32).max(1);
    let off_h = (h.ceil() as u32).max(1);
    let Some(mut off) = acquire_zeroed_pixmap(off_w, off_h) else {
        return false;
    };
    let sx = w / comp_w;
    let sy = h / comp_h;
    let local_tf = Transform::from_scale(sx, sy);

    let parsed_overrides = color_overrides.and_then(|m| {
        if m.is_empty() {
            return None;
        }
        let mut out = HashMap::with_capacity(m.len());
        for (k, v) in m {
            if let Some(rgba) = parse_override_hex(v) {
                let trimmed = k.trim();
                let norm_k = if let Some(hex_body) = trimmed.strip_prefix('#') {
                    let lower = hex_body.to_ascii_lowercase();
                    if lower.len() == 3 && lower.chars().all(|c| c.is_ascii_hexdigit()) {
                        let b = lower.as_bytes();
                        format!(
                            "#{}{}{}{}{}{}",
                            b[0] as char,
                            b[0] as char,
                            b[1] as char,
                            b[1] as char,
                            b[2] as char,
                            b[2] as char
                        )
                    } else {
                        format!("#{lower}")
                    }
                } else {
                    k.clone()
                };
                out.insert(norm_k, rgba);
            }
        }
        if out.is_empty() { None } else { Some(out) }
    });
    let prev_overrides = LOTTIE_COLOR_OVERRIDES
        .with(|cell| std::mem::replace(&mut *cell.borrow_mut(), parsed_overrides));

    let assets = doc.get("assets").and_then(|v| v.as_array());
    let result = if let Some(layers) = doc.get("layers").and_then(|v| v.as_array()) {
        render_layer_list(&mut off, layers, assets, frame, local_tf, 1.0);
        let dirty = find_alpha_bounds(&off);
        if dirty.is_some() {
            let paint = PixmapPaint {
                opacity: opacity.clamp(0.0, 1.0),
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            pixmap.draw_pixmap(0, 0, off.as_ref(), &paint, dst_tf, None);
        }
        release_zeroed_pixmap(off, dirty);
        true
    } else {
        release_zeroed_pixmap(off, None);
        false
    };

    LOTTIE_COLOR_OVERRIDES.with(|cell| *cell.borrow_mut() = prev_overrides);
    result
}
