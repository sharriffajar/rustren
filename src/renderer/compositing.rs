use anyhow::{Result, anyhow};
use cosmic_text::{FontSystem, SwashCache};
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use super::cache::{
    self, BLUR_CACHE_HITS, BLUR_CACHE_MISSES, GLOBAL_BLUR_CACHE, GLOBAL_SHADOW_CACHE,
    GLOBAL_WARP_CACHE, MAX_BLUR_CACHE_ENTRIES, MAX_SHADOW_CACHE_ENTRIES, MAX_WARP_CACHE_ENTRIES,
    THREAD_SIG_BUF, cache_disabled, return_fx_scratch_pixmap, take_fx_scratch_pixmap,
};
use super::fx::{
    apply_surface_effects_cropped, apply_wave_warp, build_shadow_pixmap_cropped,
    can_use_blur_cache, combine_shadow_and_foreground, crop_pixmap_padded, fast_blur_rgba,
    find_alpha_bounds, finished_cursor_blink_signature, hash_silhouette_alpha,
    is_extrinsic_pose_prop, layer_base_opacity, layer_pose_offset_and_scale, map_blend_mode,
    set_layer_base_scale, set_layer_opacity, warp_perspective_3d_cropped,
};
use super::layout::{LayoutBox, effective_end_sec};
use super::temporal::hash_bytes_fnv1a;
use super::{is_mesh3d_layer, render_layer_inner};
use crate::animation::eval_property;
use crate::assets::AssetStore;
use crate::schema::{AnimProperty, BlendModeSpec, Layer, LayerKind};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_layer_scoped(
    layer: &Layer,
    scene_duration: f32,
    time_sec: f32,
    assets: &AssetStore,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    pixmap: &mut Pixmap,
    layout_override: Option<LayoutBox>,
    parent_opacity: f32,
    skip_window_check: bool,
    parent_transform: Transform,
) -> Result<()> {
    if !skip_window_check {
        let end_sec = effective_end_sec(layer, scene_duration);
        if time_sec < layer.start_sec || time_sec > end_sec {
            return Ok(());
        }
    }

    let rot_x = eval_property(
        &layer.animations,
        AnimProperty::RotateX,
        time_sec,
        layer.rotate_x,
    );
    let rot_y = eval_property(
        &layer.animations,
        AnimProperty::RotateY,
        time_sec,
        layer.rotate_y,
    );
    let persp = eval_property(
        &layer.animations,
        AnimProperty::Perspective,
        time_sec,
        layer.perspective,
    );
    let has_3d = (rot_x.abs() > 1e-4 || rot_y.abs() > 1e-4) && !is_mesh3d_layer(layer);
    if has_3d && !layer.backface_visible {
        let n_z = rot_x.to_radians().cos() * rot_y.to_radians().cos();
        if n_z <= 1e-5 {
            return Ok(());
        }
    }

    let has_surface_fx = layer.grain > 0.0 || layer.vignette > 0.0 || layer.halftone > 0.0;
    let needs_fx = layer.shadow.is_some()
        || layer.blur > 0.0
        || layer.blend_mode != BlendModeSpec::Normal
        || layer.wave_warp.is_some()
        || has_surface_fx
        || has_3d;
    if !needs_fx {
        let is_vector_transform_native = matches!(
            layer.kind,
            LayerKind::Rect { .. }
                | LayerKind::Circle { .. }
                | LayerKind::Container { .. }
                | LayerKind::Lottie { .. }
        );
        if !parent_transform.is_identity() && !is_vector_transform_native {
            let mut leaf_pm = cache::ScratchPixmap::new(pixmap.width(), pixmap.height())
                .ok_or_else(|| anyhow!("Failed to allocate transformed leaf pixmap"))?;
            render_layer_inner(
                layer,
                scene_duration,
                time_sec,
                assets,
                font_system,
                swash_cache,
                &mut leaf_pm,
                layout_override,
                parent_opacity,
                Transform::identity(),
            )?;
            let paint = PixmapPaint {
                opacity: 1.0,
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            pixmap.draw_pixmap(0, 0, leaf_pm.as_ref(), &paint, parent_transform, None);
            return Ok(());
        }
        return render_layer_inner(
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
        );
    }

    if parent_opacity <= 0.0 {
        return Ok(());
    }

    let eff_op = eval_property(
        &layer.animations,
        AnimProperty::Opacity,
        time_sec,
        layer_base_opacity(&layer.kind),
    ) * parent_opacity;
    if eff_op <= 0.0 {
        return Ok(());
    }

    let blend = map_blend_mode(layer.blend_mode);
    let (pw, ph) = (pixmap.width(), pixmap.height());

    if parent_transform.is_identity()
        && can_use_blur_cache(layer, layout_override, eff_op, time_sec)
    {
        let (dx, dy, eff_scale) = layer_pose_offset_and_scale(layer, layout_override, time_sec);
        let sig_hash = THREAD_SIG_BUF.with(|cell| {
            let mut buf = cell.borrow_mut();
            buf.clear();
            let blink_sig = finished_cursor_blink_signature(layer, time_sec);
            let _ = write!(
                &mut *buf,
                "{:?}|{:?}|{:?}|{:x}|{:x}|{:x}|{:x}|{:x}|{:x}|{:x}|{:?}|{:x}|{:x}|{}|{:x}|",
                layer.kind,
                layer.position,
                layer.anchor,
                layer.scale_x.to_bits(),
                layer.scale_y.to_bits(),
                layer.pivot_x.to_bits(),
                layer.pivot_y.to_bits(),
                layer.skew_x.to_bits(),
                layer.skew_y.to_bits(),
                layer.blur.to_bits(),
                layer.shadow,
                layer.vignette.to_bits(),
                layer.halftone.to_bits(),
                layer.animations.len(),
                blink_sig,
            );
            if let Some(b) = layout_override {
                // Bit-exact: the cached pixmap is reused verbatim, so a layout box that
                // differs below 0.001 px must not alias onto the same entry.
                let _ = write!(
                    &mut *buf,
                    "{:x},{:x},{:x},{:x},{:x},{:x}",
                    b.x.to_bits(),
                    b.y.to_bits(),
                    b.w.to_bits(),
                    b.h.to_bits(),
                    b.parent_x.to_bits(),
                    b.parent_y.to_bits()
                );
            }
            hash_bytes_fnv1a(buf.as_bytes())
        });
        let key = (sig_hash, pw, ph);

        let cached = {
            if cache_disabled("blur") {
                None
            } else {
                let guard = GLOBAL_BLUR_CACHE.read().unwrap_or_else(|e| e.into_inner());
                guard.get(&key).cloned()
            }
        };

        let entry = if let Some(hit) = cached {
            BLUR_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
            hit
        } else {
            BLUR_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
            let mut un_faded = layer.clone();
            un_faded
                .animations
                .retain(|a| !is_extrinsic_pose_prop(a.property));
            set_layer_opacity(&mut un_faded.kind, 1.0);
            set_layer_base_scale(&mut un_faded.kind, 1.0);

            let mut layer_pixmap = take_fx_scratch_pixmap(pw, ph)?;
            render_layer_inner(
                &un_faded,
                scene_duration,
                time_sec,
                assets,
                font_system,
                swash_cache,
                &mut layer_pixmap,
                layout_override,
                1.0,
                Transform::identity(),
            )?;
            let bounds = find_alpha_bounds(&layer_pixmap);
            let built = if let Some((x0, y0, x1, y1)) = bounds {
                let base_px = (x0 + x1) as f32 * 0.5;
                let base_py = (y0 + y1) as f32 * 0.5;
                let sh_entry = if let Some(sh) = &layer.shadow {
                    let (sh_pm, sx, sy) = build_shadow_pixmap_cropped(
                        &layer_pixmap,
                        x0,
                        y0,
                        x1,
                        y1,
                        &sh.color,
                        sh.blur,
                    )?;
                    Some((sh_pm, sx as f32 + sh.offset_x, sy as f32 + sh.offset_y))
                } else {
                    None
                };

                let (mut fg_pm, fx, fy) = if layer.blur > 0.0 {
                    let pad = (layer.blur * 1.6).ceil() as u32 + 2;
                    let (mut blur_pm, bx, by) =
                        crop_pixmap_padded(&layer_pixmap, x0, y0, x1, y1, pad)?;
                    let (bw, bh) = (blur_pm.width(), blur_pm.height());
                    fast_blur_rgba(blur_pm.data_mut(), bw, bh, layer.blur);
                    (blur_pm, bx, by)
                } else {
                    crop_pixmap_padded(&layer_pixmap, x0, y0, x1, y1, 0)?
                };

                if layer.vignette > 0.0 || layer.halftone > 0.0 {
                    apply_surface_effects_cropped(
                        &mut fg_pm,
                        fx,
                        fy,
                        0.0,
                        layer.grain_mode,
                        layer.vignette,
                        layer.halftone,
                        0.0,
                    );
                }

                let sh_ref = sh_entry.as_ref().map(|(pm, sx, sy)| (pm, *sx, *sy));
                let (comb_pm, c_bx, c_by) = combine_shadow_and_foreground(sh_ref, fg_pm, fx, fy)?;
                Some((Arc::new(comb_pm), c_bx, c_by, base_px, base_py))
            } else {
                None
            };
            return_fx_scratch_pixmap(layer_pixmap, bounds);
            if !cache_disabled("blur") {
                let mut guard = GLOBAL_BLUR_CACHE.write().unwrap_or_else(|e| e.into_inner());
                if guard.len() >= MAX_BLUR_CACHE_ENTRIES {
                    guard.clear();
                }
                guard.insert(key, built.clone());
            }
            built
        };

        if let Some((cached_pm, bx, by, base_px, base_py)) = entry {
            let paint = PixmapPaint {
                opacity: eff_op.clamp(0.0, 1.0),
                blend_mode: blend,
                quality: FilterQuality::Bilinear,
            };
            let nearest_paint = PixmapPaint {
                opacity: eff_op.clamp(0.0, 1.0),
                blend_mode: blend,
                quality: FilterQuality::Nearest,
            };
            if has_3d {
                // Bit-exact pose key: rounded quantisation aliased subtly different
                // rotations onto one cached warp, so a cache hit could emit different
                // pixels than the uncached path. Identical pose floats still hit, which
                // is the case this cache exists for (static 3D layers).
                let wkey = (
                    sig_hash,
                    rot_x.to_bits(),
                    rot_y.to_bits(),
                    persp.to_bits(),
                    eff_scale.to_bits(),
                );
                let warped_cached = {
                    if cache_disabled("warp") {
                        None
                    } else {
                        let guard = GLOBAL_WARP_CACHE.read().unwrap_or_else(|e| e.into_inner());
                        guard.get(&wkey).cloned()
                    }
                };
                let warped_entry = if let Some(hit) = warped_cached {
                    hit
                } else {
                    let built = warp_perspective_3d_cropped(
                        cached_pm.as_ref(),
                        bx,
                        by,
                        base_px,
                        base_py,
                        eff_scale,
                        rot_x,
                        rot_y,
                        persp,
                        layer.backface_visible,
                        pw,
                        ph,
                    )?
                    .map(|(pm, wx, wy)| (Arc::new(pm), wx, wy));
                    if !cache_disabled("warp") {
                        let mut guard =
                            GLOBAL_WARP_CACHE.write().unwrap_or_else(|e| e.into_inner());
                        if guard.len() >= MAX_WARP_CACHE_ENTRIES {
                            guard.clear();
                        }
                        guard.insert(wkey, built.clone());
                    }
                    built
                };
                if let Some((w_pm, wx, wy)) = warped_entry {
                    pixmap.draw_pixmap(
                        wx + dx.round() as i32,
                        wy + dy.round() as i32,
                        w_pm.as_ref().as_ref(),
                        &nearest_paint,
                        Transform::identity(),
                        None,
                    );
                }
            } else if (eff_scale - 1.0).abs() > 1e-4 {
                let xform = Transform::from_translate(bx as f32 - base_px, by as f32 - base_py)
                    .post_scale(eff_scale, eff_scale)
                    .post_translate(base_px + dx, base_py + dy);
                pixmap.draw_pixmap(0, 0, cached_pm.as_ref().as_ref(), &paint, xform, None);
            } else {
                pixmap.draw_pixmap(
                    bx + dx.round() as i32,
                    by + dy.round() as i32,
                    cached_pm.as_ref().as_ref(),
                    &nearest_paint,
                    Transform::identity(),
                    None,
                );
            }
        }
        return Ok(());
    }

    let mut layer_pixmap = take_fx_scratch_pixmap(pw, ph)?;
    render_layer_inner(
        layer,
        scene_duration,
        time_sec,
        assets,
        font_system,
        swash_cache,
        &mut layer_pixmap,
        layout_override,
        parent_opacity,
        Transform::identity(),
    )?;

    let bounds = find_alpha_bounds(&layer_pixmap);
    let Some((x0, y0, x1, y1)) = bounds else {
        return_fx_scratch_pixmap(layer_pixmap, None);
        return Ok(());
    };
    let pivot_x = (x0 + x1) as f32 * 0.5;
    let pivot_y = (y0 + y1) as f32 * 0.5;

    let sh_entry: Option<(Arc<Pixmap>, f32, f32)> = if let Some(sh) = &layer.shadow {
        let bw_u = x1 - x0;
        let bh_u = y1 - y0;
        let silhouette_key = if eff_op >= 0.99 && layer.skew_x == 0.0 && layer.skew_y == 0.0 {
            match &layer.kind {
                LayerKind::Container {
                    width: Some(cw),
                    height: Some(ch),
                    background,
                    gradient,
                    radius,
                    rotation,
                    ..
                } if (background.is_some() || gradient.is_some())
                    && *rotation == 0.0
                    && ((bw_u as f32) - *cw).abs() <= 6.0
                    && ((bh_u as f32) - *ch).abs() <= 6.0 =>
                {
                    let eff_rad =
                        eval_property(&layer.animations, AnimProperty::Radius, time_sec, *radius)
                            .max(0.0);
                    Some((
                        bw_u,
                        bh_u,
                        eff_rad.to_bits(),
                        hash_bytes_fnv1a(sh.color.as_bytes()),
                        sh.blur.to_bits(),
                        hash_silhouette_alpha(&layer_pixmap, x0, y0, x1, y1),
                    ))
                }
                LayerKind::Rect {
                    radius, rotation, ..
                } if *rotation == 0.0 => {
                    let eff_rad =
                        eval_property(&layer.animations, AnimProperty::Radius, time_sec, *radius)
                            .max(0.0);
                    Some((
                        bw_u,
                        bh_u,
                        eff_rad.to_bits(),
                        hash_bytes_fnv1a(sh.color.as_bytes()),
                        sh.blur.to_bits(),
                        hash_silhouette_alpha(&layer_pixmap, x0, y0, x1, y1),
                    ))
                }
                _ => None,
            }
        } else {
            None
        };

        let cached_sh = if cache_disabled("shadow") {
            None
        } else {
            silhouette_key.and_then(|k| {
                GLOBAL_SHADOW_CACHE
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&k)
                    .cloned()
            })
        };
        let pad = if sh.blur > 0.0 {
            (sh.blur * 1.6).ceil() as i32 + 2
        } else {
            0
        };
        if let Some(sh_arc) = cached_sh {
            Some((
                sh_arc,
                (x0 as i32 - pad) as f32 + sh.offset_x,
                (y0 as i32 - pad) as f32 + sh.offset_y,
            ))
        } else {
            let (sh_pm, sx, sy) =
                build_shadow_pixmap_cropped(&layer_pixmap, x0, y0, x1, y1, &sh.color, sh.blur)?;
            let sh_arc = Arc::new(sh_pm);
            if let Some(k) = silhouette_key
                && !cache_disabled("shadow")
            {
                let mut guard = GLOBAL_SHADOW_CACHE
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if guard.len() >= MAX_SHADOW_CACHE_ENTRIES {
                    guard.clear();
                }
                guard.insert(k, sh_arc.clone());
            }
            Some((sh_arc, sx as f32 + sh.offset_x, sy as f32 + sh.offset_y))
        }
    } else {
        None
    };

    let wave_pad = layer
        .wave_warp
        .as_ref()
        .map(|w| w.amplitude.abs().ceil() as u32 + 1)
        .unwrap_or(0);
    let (mut fg_pm, fg_x, fg_y) = if layer.blur > 0.0 {
        let pad = (layer.blur * 1.6).ceil() as u32 + 2 + wave_pad;
        let (mut blur_pm, bx, by) = crop_pixmap_padded(&layer_pixmap, x0, y0, x1, y1, pad)?;
        let (bw, bh) = (blur_pm.width(), blur_pm.height());
        fast_blur_rgba(blur_pm.data_mut(), bw, bh, layer.blur);
        (blur_pm, bx, by)
    } else {
        crop_pixmap_padded(&layer_pixmap, x0, y0, x1, y1, wave_pad)?
    };
    return_fx_scratch_pixmap(layer_pixmap, bounds);

    if has_surface_fx {
        apply_surface_effects_cropped(
            &mut fg_pm,
            fg_x,
            fg_y,
            layer.grain,
            layer.grain_mode,
            layer.vignette,
            layer.halftone,
            time_sec,
        );
    }

    if let Some(spec) = layer.wave_warp.as_ref() {
        apply_wave_warp(&mut fg_pm, fg_x, fg_y, spec, time_sec);
    }

    let paint = PixmapPaint {
        opacity: 1.0,
        blend_mode: blend,
        quality: FilterQuality::Nearest,
    };
    if has_3d {
        let sh_ref = sh_entry
            .as_ref()
            .map(|(pm, sx, sy)| (pm.as_ref(), *sx, *sy));
        let (comb_pm, c_bx, c_by) = combine_shadow_and_foreground(sh_ref, fg_pm, fg_x, fg_y)?;
        if let Some((w_fg, wx, wy)) = warp_perspective_3d_cropped(
            &comb_pm,
            c_bx,
            c_by,
            pivot_x,
            pivot_y,
            1.0,
            rot_x,
            rot_y,
            persp,
            layer.backface_visible,
            pw,
            ph,
        )? {
            let xform =
                Transform::from_translate(wx as f32, wy as f32).post_concat(parent_transform);
            pixmap.draw_pixmap(0, 0, w_fg.as_ref(), &paint, xform, None);
        }
    } else {
        if let Some((sh_arc, sx, sy)) = sh_entry {
            let sh_xform =
                Transform::from_translate(sx.round(), sy.round()).post_concat(parent_transform);
            pixmap.draw_pixmap(0, 0, sh_arc.as_ref().as_ref(), &paint, sh_xform, None);
        }
        let fg_xform =
            Transform::from_translate(fg_x as f32, fg_y as f32).post_concat(parent_transform);
        pixmap.draw_pixmap(0, 0, fg_pm.as_ref(), &paint, fg_xform, None);
    }
    Ok(())
}
