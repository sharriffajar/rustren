use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;
use tiny_skia::{ColorU8, Pixmap};

use super::ALLOW_LOTTIE_FS_READS;

static LOTTIE_IMAGE_CACHE: OnceLock<Mutex<HashMap<u64, Option<Arc<Pixmap>>>>> = OnceLock::new();

pub(super) fn decode_lottie_image_asset(asset: &Value) -> Option<Arc<Pixmap>> {
    let p = asset.get("p").and_then(|v| v.as_str())?;
    if p.is_empty() {
        return None;
    }
    let u = asset.get("u").and_then(|v| v.as_str()).unwrap_or("");

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    u.hash(&mut hasher);
    p.hash(&mut hasher);
    let key = hasher.finish();

    let cache = LOTTIE_IMAGE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&key)
    {
        return cached.clone();
    }

    let decoded = decode_image_bytes(u, p).and_then(|bytes| {
        let rgba = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let (w, h) = rgba.dimensions();
        let mut pm = Pixmap::new(w, h)?;
        let dst = pm.pixels_mut();
        for (i, px) in rgba.pixels().enumerate() {
            dst[i] = ColorU8::from_rgba(px[0], px[1], px[2], px[3]).premultiply();
        }
        Some(Arc::new(pm))
    });

    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 64 {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
}

fn decode_image_bytes(u: &str, p: &str) -> Option<Vec<u8>> {
    if p.starts_with("data:") {
        let (_, payload) = p.split_once(',')?;
        decode_base64(payload)
    } else if ALLOW_LOTTIE_FS_READS.load(std::sync::atomic::Ordering::Relaxed) {
        let full = if u.is_empty() {
            p.to_string()
        } else {
            format!("{}{}", u, p)
        };
        std::fs::read(full).ok()
    } else {
        None
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}
