use anyhow::{Result, anyhow};
use tiny_skia::Pixmap;

use super::cache::with_thread_font_system;
use super::layout::{effective_end_sec, resolve_child_timelines};
use super::text;
use super::{parse_hex_color, render_layer};
use crate::animation::{eval_color_property, eval_property};
use crate::assets::AssetStore;
use crate::schema::{AnimProperty, Layer, LayerKind, Scene, TrackMatteMode};

pub(super) fn hash_bytes_fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub(super) fn is_layer_fully_static(layer: &Layer, scene_duration: f32) -> bool {
    if layer.start_sec > 0.0
        || layer.grain > 0.0
        || layer.z_index != 0.0
        || !layer.animations.is_empty()
        || layer.uv_warp.is_some()
        || layer.relight.is_some()
        || layer.echo.is_some()
        || layer.track_matte != TrackMatteMode::None
        || layer
            .wave_warp
            .as_ref()
            .is_some_and(|w| w.speed.abs() > 1e-6)
        || layer.parent.is_some()
    {
        return false;
    }
    let end = effective_end_sec(layer, scene_duration);
    if end < scene_duration - 1e-4 {
        return false;
    }
    match &layer.kind {
        LayerKind::Video { .. }
        | LayerKind::Three { .. }
        | LayerKind::Waveform { .. }
        | LayerKind::Lottie { .. }
        | LayerKind::Particles { .. }
        | LayerKind::Caption { .. } => false,
        LayerKind::Path {
            morph_keyframes, ..
        } if !morph_keyframes.is_empty() => false,
        LayerKind::Text {
            text_animator: Some(_),
            ..
        }
        | LayerKind::Text {
            dynamic: Some(_), ..
        } => false,
        LayerKind::Container {
            children,
            timeline,
            stagger_secs,
            ..
        } => {
            *stagger_secs <= 0.0
                && *timeline != crate::schema::TimelineMode::Series
                && children
                    .iter()
                    .all(|c| is_layer_fully_static(c, scene_duration))
        }
        _ => true,
    }
}

/// Pre-renders canvas background and any leading 100%-static background layers into a reusable base `Pixmap`.
/// Always returns `Some(base_pixmap)` pre-filled with canvas background (and static prefix if safe).
pub fn build_static_prefix_pixmap(
    scene: &Scene,
    assets: &AssetStore,
) -> Result<(usize, Option<Pixmap>)> {
    if scene.world.is_some() {
        return Ok((0, None));
    }
    let prefix_len = scene
        .layers
        .iter()
        .take_while(|l| is_layer_fully_static(l, scene.canvas.duration_secs))
        .count();
    let dur = scene.canvas.duration_secs.max(0.0);
    let has_negative_z = if prefix_len > 0 {
        scene.layers[prefix_len..].iter().any(|l| {
            if l.z_index < 0.0 {
                return true;
            }
            if l.animations
                .iter()
                .any(|a| a.property == AnimProperty::ZIndex)
            {
                for s in 0..=16 {
                    let ts = (s as f32 / 16.0) * dur;
                    if eval_property(&l.animations, AnimProperty::ZIndex, ts, l.z_index) < 0.0 {
                        return true;
                    }
                }
            }
            false
        })
    } else {
        false
    };
    let effective_prefix = if has_negative_z { 0 } else { prefix_len };

    let width = scene.canvas.width;
    let height = scene.canvas.height;
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| anyhow!("Failed to allocate static base pixmap {}x{}", width, height))?;
    let bg = parse_hex_color(&scene.canvas.background, 1.0)?;
    pixmap.fill(bg);

    if effective_prefix > 0 {
        with_thread_font_system(assets, |font_system, swash_cache| {
            for layer in &scene.layers[..effective_prefix] {
                render_layer(
                    layer,
                    scene.canvas.duration_secs,
                    0.0,
                    assets,
                    font_system,
                    swash_cache,
                    &mut pixmap,
                    None,
                    1.0,
                )?;
            }
            Ok(())
        })?;
    }

    Ok((effective_prefix, Some(pixmap)))
}

#[inline]
fn fnv1a_feed(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

fn hash_active_layer_state(layer: &Layer, time_sec: f32, parent_dur: f32, h: &mut u64) -> bool {
    if layer.grain > 0.0
        || layer.echo.is_some()
        || layer.uv_warp.is_some()
        || layer.relight.is_some()
        || layer.motion_blur > 0.01
        || layer.track_matte != TrackMatteMode::None
        || layer
            .wave_warp
            .as_ref()
            .is_some_and(|w| w.speed.abs() > 1e-6)
    {
        return false;
    }

    if layer.parent.is_some() {
        return false;
    }

    for a in &layer.animations {
        // Expressions like `val * t` depend on the layer's true static base value (not 0.0); bail safely.
        if a.expr.is_some() {
            return false;
        }
        fnv1a_feed(h, &[a.property as u8]);
        if matches!(a.property, AnimProperty::Color | AnimProperty::BorderColor) {
            if let Some(col) = eval_color_property(&layer.animations, a.property, time_sec, None) {
                fnv1a_feed(h, col.as_bytes());
            }
        } else {
            let val = eval_property(&layer.animations, a.property, time_sec, 0.0);
            fnv1a_feed(h, &((val * 100.0).round() as i32).to_le_bytes());
        }
        fnv1a_feed(h, &[0xfe]);
    }

    match &layer.kind {
        LayerKind::Video { .. }
        | LayerKind::Three { .. }
        | LayerKind::Waveform { .. }
        | LayerKind::Lottie { .. }
        | LayerKind::Caption { .. } => {
            return false;
        }
        LayerKind::Path {
            morph_keyframes, ..
        } if !morph_keyframes.is_empty() => {
            return false;
        }
        LayerKind::Particles { count, .. } if *count > 0 => {
            return false;
        }
        LayerKind::Text {
            text_animator: Some(_),
            ..
        } => {
            return false;
        }
        LayerKind::Text {
            content, dynamic, ..
        } if dynamic.is_some() => {
            let resolved =
                text::resolve_dynamic_text(layer, content, dynamic.as_ref(), time_sec, parent_dur);
            fnv1a_feed(h, resolved.as_bytes());
            fnv1a_feed(h, &[0xfd]);
        }
        LayerKind::Container {
            children,
            timeline,
            stagger_secs,
            ..
        } => {
            let container_end = effective_end_sec(layer, parent_dur);
            let child_timelines = resolve_child_timelines(
                *timeline,
                layer.start_sec,
                container_end,
                time_sec,
                parent_dur,
                *stagger_secs,
                children,
            );
            for (cidx, (child, c_time)) in children.iter().zip(child_timelines).enumerate() {
                let Some((ct, cdur, skip_win)) = c_time else {
                    continue;
                };
                if !skip_win {
                    let c_end = effective_end_sec(child, cdur);
                    if ct < child.start_sec || ct > c_end {
                        continue;
                    }
                }
                fnv1a_feed(h, &(cidx as u32).to_le_bytes());
                if !hash_active_layer_state(child, ct, cdur, h) {
                    return false;
                }
            }
        }
        _ => {}
    }

    true
}

pub fn compute_frame_temporal_signature(
    scene: &Scene,
    time_sec: f32,
    static_prefix_len: usize,
) -> Option<u64> {
    if scene.world.is_some() {
        return None;
    }
    let mut h: u64 = 0xcbf29ce484222325;
    // Include scene identity address + canvas dimensions so different scenes never alias.
    fnv1a_feed(
        &mut h,
        &(scene as *const Scene as usize as u64).to_le_bytes(),
    );
    fnv1a_feed(&mut h, &scene.canvas.width.to_le_bytes());
    fnv1a_feed(&mut h, &scene.canvas.height.to_le_bytes());
    fnv1a_feed(&mut h, &(scene.layers.len() as u64).to_le_bytes());
    fnv1a_feed(&mut h, &(static_prefix_len as u64).to_le_bytes());
    fnv1a_feed(&mut h, scene.canvas.background.as_bytes());
    fnv1a_feed(&mut h, &[0xff]);

    let dur = scene.canvas.duration_secs;
    for (idx, layer) in scene.layers[static_prefix_len..].iter().enumerate() {
        let end_sec = effective_end_sec(layer, dur);
        if time_sec < layer.start_sec || time_sec > end_sec {
            continue;
        }
        if layer.uv_warp.is_some() || layer.relight.is_some() || layer.motion_blur > 0.01 {
            return None;
        }
        fnv1a_feed(&mut h, &(idx as u32).to_le_bytes());
        if !hash_active_layer_state(layer, time_sec, dur, &mut h) {
            return None;
        }
    }
    Some(h)
}

