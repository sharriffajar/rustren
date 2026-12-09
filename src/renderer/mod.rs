mod cache;
pub(crate) mod camera25d;
mod compositing;
mod container;
mod fx;
pub mod inspect;
mod layout;
mod living_raster;
mod lottie;
#[cfg(feature = "server")]
pub use lottie::set_allow_lottie_fs_reads;
mod media;
pub mod mesh3d;
mod shapes;
mod svg_draw;
mod temporal;
#[cfg(test)]
mod tests;
mod text;
mod yuv;

pub use cache::{
    clear_render_caches, get_cache_stats, get_frame_dedup_stats, get_text_cache_stats,
    record_frame_dedup_hits, recycle_frame_buffer, reset_cache_stats,
};
#[allow(unused_imports)]
pub use inspect::{
    LayerLayoutInfo, LayoutDiagnostic, LayoutDiagnosticKind, TextMeasureInfo,
    diagnose_layout_at_time, inspect_layout_at_time,
};
pub use temporal::{build_static_prefix_pixmap, compute_frame_temporal_signature};

use anyhow::{Result, anyhow};
use cosmic_text::{FontSystem, SwashCache};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

#[cfg(test)]
use self::cache::GLOBAL_BLUR_CACHE;
use self::cache::{
    FRAME_DEDUP_HITS, FRAME_DEDUP_MISSES, GLOBAL_FRAME_DEDUP_CACHE, MAX_FRAME_DEDUP_CACHE_ENTRIES,
    take_pooled_pixmap, take_pooled_yuv_buffer, with_thread_font_system,
};
use self::compositing::render_layer_scoped;
use self::layout::{LayoutBox, effective_end_sec};
use self::yuv::rgba_to_yuv420p_into;

use crate::animation::eval_property;
use crate::assets::AssetStore;
use crate::schema::{AnimProperty, Layer, LayerKind, Scene, TrackMatteMode};

pub fn parse_hex_color(hex: &str, opacity_override: f32) -> Result<Color> {
    let trimmed = hex.trim();
    // Accept the CSS named colors that LLM-authored scenes tend to produce,
    // so `color="white"` renders instead of failing during the render pass.
    let owned;
    let trimmed = match crate::fix::named_color_to_hex(trimmed) {
        Some(hex) => {
            owned = hex;
            owned
        }
        None => trimmed,
    };
    if let Some(inner) = trimmed
        .strip_prefix("rgba(")
        .or_else(|| trimmed.strip_prefix("rgb("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let r: f32 = parts[0].parse()?;
            let g: f32 = parts[1].parse()?;
            let b: f32 = parts[2].parse()?;
            let a_raw: f32 = if parts.len() == 4 {
                parts[3].parse()?
            } else {
                1.0
            };
            let a_norm = if a_raw > 1.0 { a_raw / 255.0 } else { a_raw };
            let alpha = (a_norm * opacity_override.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            return Color::from_rgba(
                (r / 255.0).clamp(0.0, 1.0),
                (g / 255.0).clamp(0.0, 1.0),
                (b / 255.0).clamp(0.0, 1.0),
                alpha,
            )
            .ok_or_else(|| anyhow!("Invalid RGBA values in '{}'", hex));
        }
        return Err(anyhow!("Invalid rgb/rgba color: {}", hex));
    }

    let hex = trimmed.trim_start_matches('#');
    if !hex.is_ascii() {
        return Err(anyhow!("Invalid non-ASCII hex color: #{}", hex));
    }
    // CSS shorthand hex: expand `#RGB`/`#RGBA` by doubling each nibble so the
    // schema's `{3}` alternative renders instead of failing.
    let expanded;
    let hex = match hex.len() {
        3 | 4 => {
            expanded = hex.chars().flat_map(|c| [c, c]).collect::<String>();
            expanded.as_str()
        }
        _ => hex,
    };
    let (r, g, b, a) = match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16)?;
            let g = u8::from_str_radix(&hex[2..4], 16)?;
            let b = u8::from_str_radix(&hex[4..6], 16)?;
            (r, g, b, 255)
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16)?;
            let g = u8::from_str_radix(&hex[2..4], 16)?;
            let b = u8::from_str_radix(&hex[4..6], 16)?;
            let a = u8::from_str_radix(&hex[6..8], 16)?;
            (r, g, b, a)
        }
        _ => return Err(anyhow!("Invalid hex color: #{}", hex)),
    };
    let alpha = ((a as f32 / 255.0) * opacity_override.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    Color::from_rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, alpha)
        .ok_or_else(|| anyhow!("Invalid RGBA values"))
}

#[cfg(test)]
pub fn render_frame(scene: &Scene, assets: &AssetStore, frame_idx: u32) -> Result<Vec<u8>> {
    render_frame_with_base(scene, assets, frame_idx, 0, None)
}

#[cfg(test)]
pub fn render_frame_with_base(
    scene: &Scene,
    assets: &AssetStore,
    frame_idx: u32,
    static_prefix_len: usize,
    static_base: Option<&Pixmap>,
) -> Result<Vec<u8>> {
    let time_sec = frame_idx as f32 / scene.canvas.fps as f32;
    let (bytes, _) = render_frame_at_time_with_base_profile(
        scene,
        assets,
        time_sec,
        static_prefix_len,
        static_base,
        false,
    )?;
    Ok(bytes)
}

pub fn render_frame_arc_with_base_profiled(
    scene: &Scene,
    assets: &AssetStore,
    frame_idx: u32,
    static_prefix_len: usize,
    static_base: Option<&Pixmap>,
    collect_profile: bool,
) -> Result<(Arc<Vec<u8>>, Vec<u64>)> {
    let time_sec = frame_idx as f32 / scene.canvas.fps as f32;
    let sig = compute_frame_temporal_signature(scene, time_sec, static_prefix_len);
    if let Some(key) = sig
        && let Some(cached) = GLOBAL_FRAME_DEDUP_CACHE
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned()
    {
        FRAME_DEDUP_HITS.fetch_add(1, Ordering::Relaxed);
        return Ok((cached, Vec::new()));
    }
    FRAME_DEDUP_MISSES.fetch_add(1, Ordering::Relaxed);
    let (bytes, layer_ns) = render_frame_at_time_with_base_profile(
        scene,
        assets,
        time_sec,
        static_prefix_len,
        static_base,
        collect_profile,
    )?;
    let out_bytes = if scene.canvas.width.is_multiple_of(2) && scene.canvas.height.is_multiple_of(2)
    {
        let needed = (scene.canvas.width as usize * scene.canvas.height as usize * 3) / 2;
        let mut yuv = take_pooled_yuv_buffer(needed);
        rgba_to_yuv420p_into(&bytes, scene.canvas.width, scene.canvas.height, &mut yuv);
        cache::recycle_rgba_buffer(bytes);
        yuv
    } else {
        bytes
    };
    let arc = Arc::new(out_bytes);
    if let Some(key) = sig {
        let mut drained: Vec<Arc<Vec<u8>>> = Vec::new();
        {
            let mut guard = GLOBAL_FRAME_DEDUP_CACHE
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if guard.len() >= MAX_FRAME_DEDUP_CACHE_ENTRIES {
                drained.extend(guard.drain().map(|(_, v)| v));
            }
            guard.insert(key, arc.clone());
        }
        for old_arc in drained {
            if let Ok(buf) = Arc::try_unwrap(old_arc) {
                recycle_frame_buffer(buf);
            }
        }
    }
    Ok((arc, layer_ns))
}

pub fn render_frame_at_time(scene: &Scene, assets: &AssetStore, time_sec: f32) -> Result<Vec<u8>> {
    let (bytes, _) =
        render_frame_at_time_with_base_profile(scene, assets, time_sec, 0, None, false)?;
    Ok(bytes)
}

pub fn render_frame_at_time_with_base_profile(
    scene: &Scene,
    assets: &AssetStore,
    time_sec: f32,
    static_prefix_len: usize,
    static_base: Option<&Pixmap>,
    collect_profile: bool,
) -> Result<(Vec<u8>, Vec<u64>)> {
    let width = scene.canvas.width;
    let height = scene.canvas.height;

    let mut pixmap = match static_base {
        Some(base) => take_pooled_pixmap(base).unwrap_or_else(|| base.clone()),
        None => {
            let mut p = Pixmap::new(width, height)
                .ok_or_else(|| anyhow!("Failed to allocate pixmap {}x{}", width, height))?;
            let bg = parse_hex_color(&scene.canvas.background, 1.0)?;
            p.fill(bg);
            p
        }
    };

    let mut layer_ns = if collect_profile {
        vec![0u64; scene.layers.len()]
    } else {
        Vec::new()
    };

    with_thread_font_system(assets, |font_system, swash_cache| {
        let slice = &scene.layers[static_prefix_len..];
        let dur = scene.canvas.duration_secs;
        let mut active_indices: Vec<usize> = slice
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let end_sec = effective_end_sec(l, dur);
                if time_sec >= l.start_sec && time_sec <= end_sec {
                    Some(i)
                } else {
                    None
                }
            })
            .collect();

        let needs_z_sort = active_indices.iter().any(|&i| {
            let l = &slice[i];
            l.z_index != 0.0
                || l.animations
                    .iter()
                    .any(|a| a.property == AnimProperty::ZIndex)
        });
        if needs_z_sort {
            let mut ranked: Vec<(usize, f32)> = active_indices
                .into_iter()
                .map(|i| {
                    let l = &slice[i];
                    (
                        i,
                        eval_property(&l.animations, AnimProperty::ZIndex, time_sec, l.z_index),
                    )
                })
                .collect();
            ranked.sort_by(|a, b| a.1.total_cmp(&b.1));
            active_indices = ranked.into_iter().map(|(i, _)| i).collect();
        }

        let world_cam = scene
            .world
            .as_ref()
            .map(|w| w.eval_at(time_sec, scene.canvas.duration_secs));
        let dt_frame = (1.0 / scene.canvas.fps.max(1) as f32).max(1e-4);
        let t_prev = (time_sec - dt_frame).max(0.0);
        let world_cam_prev = scene
            .world
            .as_ref()
            .filter(|_| world_cam.is_some_and(|c| c.motion_blur > 0.01))
            .map(|w| w.eval_at(t_prev, scene.canvas.duration_secs));

        let has_parenting = slice.iter().any(|l| l.parent.is_some());
        let parent_lookup: std::collections::HashMap<&str, &Layer> = if has_parenting {
            scene
                .layers
                .iter()
                .filter_map(|l| l.name.as_deref().map(|n| (n, l)))
                .collect()
        } else {
            std::collections::HashMap::new()
        };

        for idx in active_indices {
            let layer = &slice[idx];
            let inherited_transform = if has_parenting && layer.parent.is_some() {
                resolve_parent_chain_transform(layer, &parent_lookup, time_sec)
            } else {
                Transform::identity()
            };
            let t0 = if collect_profile {
                Some(std::time::Instant::now())
            } else {
                None
            };
            let needs_living_raster =
                layer.uv_warp.is_some() || layer.relight.is_some() || layer.motion_blur > 0.01;
            if (world_cam.is_some() && layer.space == crate::schema::LayerSpace::World)
                || needs_living_raster
            {
                thread_local! {
                    static WORLD_LAYER_SCRATCH: std::cell::RefCell<Option<Pixmap>> =
                        const { std::cell::RefCell::new(None) };
                }
                WORLD_LAYER_SCRATCH.with(|cell| -> Result<()> {
                    let mut slot = cell.borrow_mut();
                    let needs_alloc = slot
                        .as_ref()
                        .is_none_or(|p| p.width() != width || p.height() != height);
                    if needs_alloc {
                        *slot = Some(Pixmap::new(width, height).ok_or_else(|| {
                            anyhow!("Failed to allocate world layer pixmap {}x{}", width, height)
                        })?);
                    }
                    let layer_pm = slot.as_mut().unwrap();
                    layer_pm.data_mut().fill(0);
                    render_layer_with_transform(
                        layer,
                        scene.canvas.duration_secs,
                        time_sec,
                        assets,
                        font_system,
                        swash_cache,
                        layer_pm,
                        None,
                        1.0,
                        inherited_transform,
                    )?;
                    if let Some(ref warp) = layer.uv_warp {
                        let mask = warp.mask_src.as_deref().and_then(|s| assets.images.get(s));
                        living_raster::apply_rigidity_uv_warp(layer_pm, warp, mask, time_sec);
                    }
                    if let Some(ref relight) = layer.relight {
                        let normal = relight
                            .normal_src
                            .as_deref()
                            .and_then(|s| assets.images.get(s));
                        let emission = relight
                            .emission_src
                            .as_deref()
                            .and_then(|s| assets.images.get(s));
                        living_raster::apply_2d_normal_relight(
                            layer_pm, relight, normal, emission, time_sec,
                        );
                    }
                    let mut mb_rx = 0.0f32;
                    let mut mb_ry = 0.0f32;
                    if layer.motion_blur > 0.01 {
                        let x_now =
                            eval_property(&layer.animations, AnimProperty::X, time_sec, 0.0);
                        let y_now =
                            eval_property(&layer.animations, AnimProperty::Y, time_sec, 0.0);
                        let x_prev = eval_property(&layer.animations, AnimProperty::X, t_prev, 0.0);
                        let y_prev = eval_property(&layer.animations, AnimProperty::Y, t_prev, 0.0);
                        mb_rx +=
                            ((x_now - x_prev).abs() * layer.motion_blur * 0.5).clamp(0.0, 96.0);
                        mb_ry +=
                            ((y_now - y_prev).abs() * layer.motion_blur * 0.5).clamp(0.0, 96.0);
                    }
                    if let (Some(cam), Some(prev_cam)) = (world_cam, world_cam_prev)
                        && layer.space == crate::schema::LayerSpace::World
                        && cam.motion_blur > 0.01
                    {
                        mb_rx +=
                            ((cam.x - prev_cam.x).abs() * cam.motion_blur * 0.5).clamp(0.0, 96.0);
                        mb_ry +=
                            ((cam.y - prev_cam.y).abs() * cam.motion_blur * 0.5).clamp(0.0, 96.0);
                    }
                    if mb_rx >= 1.0 || mb_ry >= 1.0 {
                        fx::fast_blur_1d_rgba(
                            layer_pm.data_mut(),
                            width,
                            height,
                            mb_rx.min(96.0),
                            mb_ry.min(96.0),
                        );
                    }
                    if let Some(cam) = world_cam
                        && layer.space == crate::schema::LayerSpace::World
                    {
                        camera25d::composite_world_layer(&mut pixmap, layer, layer_pm, cam)?;
                    } else {
                        let paint = PixmapPaint {
                            opacity: 1.0,
                            quality: FilterQuality::Nearest,
                            ..PixmapPaint::default()
                        };
                        pixmap.draw_pixmap(
                            0,
                            0,
                            layer_pm.as_ref(),
                            &paint,
                            Transform::identity(),
                            None,
                        );
                    }
                    Ok(())
                })?;
            } else {
                render_layer_with_transform(
                    layer,
                    scene.canvas.duration_secs,
                    time_sec,
                    assets,
                    font_system,
                    swash_cache,
                    &mut pixmap,
                    None,
                    1.0,
                    inherited_transform,
                )?;
            }
            if let Some(start) = t0 {
                layer_ns[static_prefix_len + idx] += start.elapsed().as_nanos() as u64;
            }
        }
        Ok(())
    })?;

    Ok((pixmap.take(), layer_ns))
}

fn layer_local_transform_at(layer: &Layer, time_sec: f32) -> Transform {
    let (bx, by, base_rot, base_scale) = match &layer.kind {
        LayerKind::Rect {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Image {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Video {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Waveform {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Lottie {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Particles {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Path {
            x,
            y,
            rotation,
            scale,
            ..
        }
        | LayerKind::Container {
            x,
            y,
            rotation,
            scale,
            ..
        } => (*x, *y, *rotation, *scale),
        LayerKind::Svg {
            x,
            y,
            rotation,
            scale,
            ..
        } => (*x, *y, *rotation, *scale),
        LayerKind::Text { x, y, scale, .. } | LayerKind::Caption { x, y, scale, .. } => {
            (*x, *y, 0.0, *scale)
        }
        LayerKind::Circle { cx, cy, scale, .. } => (*cx, *cy, 0.0, *scale),
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { x, y, scale, .. } => (*x, *y, 0.0, *scale),
    };
    let (tx, ty) = match &layer.kind {
        LayerKind::Circle { cx, cy, .. } => (
            eval_property(&layer.animations, AnimProperty::Cx, time_sec, *cx),
            eval_property(&layer.animations, AnimProperty::Cy, time_sec, *cy),
        ),
        _ => (
            eval_property(&layer.animations, AnimProperty::X, time_sec, bx),
            eval_property(&layer.animations, AnimProperty::Y, time_sec, by),
        ),
    };
    let rot = eval_property(
        &layer.animations,
        AnimProperty::Rotation,
        time_sec,
        base_rot,
    );
    let sc = eval_property(&layer.animations, AnimProperty::Scale, time_sec, base_scale);
    let sx = eval_property(
        &layer.animations,
        AnimProperty::ScaleX,
        time_sec,
        layer.scale_x,
    ) * sc;
    let sy = eval_property(
        &layer.animations,
        AnimProperty::ScaleY,
        time_sec,
        layer.scale_y,
    ) * sc;
    Transform::from_scale(sx, sy)
        .post_rotate(rot)
        .post_translate(tx, ty)
}

fn resolve_parent_chain_transform(
    layer: &Layer,
    lookup: &std::collections::HashMap<&str, &Layer>,
    time_sec: f32,
) -> Transform {
    let mut chain = Vec::new();
    let mut visited = std::collections::HashSet::new();
    if let Some(self_name) = layer.name.as_deref() {
        visited.insert(self_name);
    }
    let mut cur = layer.parent.as_deref();
    let mut depth = 0usize;
    while let Some(pname) = cur
        && depth < 8
    {
        if !visited.insert(pname) {
            break;
        }
        let Some(&p_layer) = lookup.get(pname) else {
            break;
        };
        if p_layer.space != layer.space {
            break;
        }
        chain.push(p_layer);
        cur = p_layer.parent.as_deref();
        depth += 1;
    }
    let mut tf = Transform::identity();
    for p_layer in chain.into_iter().rev() {
        tf = layer_local_transform_at(p_layer, time_sec).post_concat(tf);
    }
    tf
}

#[allow(clippy::too_many_arguments)]
fn render_layer(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
) -> Result<()> {
    render_layer_with_transform(
        layer,
        scene_duration,
        time_sec,
        assets,
        font_system,
        swash_cache,
        pixmap,
        layout_override,
        parent_opacity,
        Transform::identity(),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_layer_with_transform(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    if let Some(ref echo) = layer.echo
        && echo.count > 0
    {
        let mut echo_layer = layer.clone();
        echo_layer.echo = None;
        for i in (1..=echo.count).rev() {
            let echo_t = (time_sec - (i as f32 * echo.step_sec)).max(0.0);
            let echo_opacity = parent_opacity * echo.decay.powi(i as i32);
            if !echo.tint_colors.is_empty() {
                let tint = &echo.tint_colors[(i as usize - 1) % echo.tint_colors.len()];
                match &mut echo_layer.kind {
                    LayerKind::Text { color, .. }
                    | LayerKind::Rect { color, .. }
                    | LayerKind::Circle { color, .. }
                    | LayerKind::Waveform { color, .. } => {
                        *color = tint.clone();
                    }
                    _ => {}
                }
            }
            render_layer_scoped(
                &echo_layer,
                scene_duration,
                echo_t,
                assets,
                font_system,
                swash_cache,
                pixmap,
                layout_override,
                echo_opacity,
                false,
                parent_transform,
            )?;
        }
    }

    if layer.track_matte != TrackMatteMode::None
        && let Some(ref matte) = layer.matte_layer
    {
        let w = pixmap.width();
        let h = pixmap.height();
        let mut layer_pm = cache::ScratchPixmap::new(w, h)
            .ok_or_else(|| anyhow::anyhow!("Failed to allocate matte layer pixmap"))?;
        let mut matte_pm = cache::ScratchPixmap::new(w, h)
            .ok_or_else(|| anyhow::anyhow!("Failed to allocate matte mask pixmap"))?;

        render_layer_scoped(
            layer,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            &mut layer_pm,
            layout_override,
            parent_opacity,
            false,
            Transform::identity(),
        )?;
        render_layer_scoped(
            matte,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            &mut matte_pm,
            layout_override,
            1.0,
            false,
            Transform::identity(),
        )?;

        let layer_data = layer_pm.data_mut();
        let matte_data = matte_pm.data();
        for (lp, mp) in layer_data
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(matte_data.chunks_exact(4))
        {
            let factor = match layer.track_matte {
                TrackMatteMode::Alpha => mp[3] as f32 / 255.0,
                TrackMatteMode::AlphaInverted => 1.0 - (mp[3] as f32 / 255.0),
                TrackMatteMode::Luma => {
                    (0.299 * mp[0] as f32 + 0.587 * mp[1] as f32 + 0.114 * mp[2] as f32) / 255.0
                }
                TrackMatteMode::LumaInverted => {
                    let a = mp[3] as f32 / 255.0;
                    let luma = (0.299 * mp[0] as f32 + 0.587 * mp[1] as f32 + 0.114 * mp[2] as f32)
                        / 255.0;
                    (a - luma).max(0.0)
                }
                TrackMatteMode::None => 1.0,
            };
            lp[0] = (lp[0] as f32 * factor).round().clamp(0.0, 255.0) as u8;
            lp[1] = (lp[1] as f32 * factor).round().clamp(0.0, 255.0) as u8;
            lp[2] = (lp[2] as f32 * factor).round().clamp(0.0, 255.0) as u8;
            lp[3] = (lp[3] as f32 * factor).round().clamp(0.0, 255.0) as u8;
        }

        pixmap.draw_pixmap(
            0,
            0,
            layer_pm.as_ref(),
            &PixmapPaint {
                quality: if parent_transform.is_identity() {
                    FilterQuality::Nearest
                } else {
                    FilterQuality::Bilinear
                },
                ..PixmapPaint::default()
            },
            parent_transform,
            None,
        );
        return Ok(());
    }

    render_layer_scoped(
        layer,
        scene_duration,
        time_sec,
        assets,
        font_system,
        swash_cache,
        pixmap,
        layout_override,
        parent_opacity,
        false,
        parent_transform,
    )
}

#[allow(clippy::too_many_arguments)]
fn is_mesh3d_layer(layer: &Layer) -> bool {
    #[cfg(feature = "exp-3d")]
    {
        matches!(layer.kind, LayerKind::Mesh3d { .. })
    }
    #[cfg(not(feature = "exp-3d"))]
    {
        let _ = layer;
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn render_layer_inner(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    parent_transform: Transform,
) -> Result<()> {
    match &layer.kind {
        LayerKind::Rect { .. } => shapes::render_rect_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Circle { .. } => shapes::render_circle_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Text { .. } => text::render_text_layer(
            layer,
            scene_duration,
            time_sec,
            font_system,
            swash_cache,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Caption { .. } => container::render_caption_layer(
            layer,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Path { .. } => shapes::render_path_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Image { .. } => media::render_image_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Waveform { .. } => shapes::render_waveform_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Lottie { .. } => media::render_lottie_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Video { .. } => media::render_video_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Svg { .. } => media::render_svg_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Particles { .. } => shapes::render_particles_layer(
            layer,
            time_sec,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        LayerKind::Container { .. } => container::render_container_layer(
            layer,
            scene_duration,
            time_sec,
            assets,
            font_system,
            swash_cache,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { .. } => media::render_mesh3d_layer(
            layer,
            time_sec,
            assets,
            pixmap,
            layout_override,
            parent_opacity,
            parent_transform,
        ),
    }
}
