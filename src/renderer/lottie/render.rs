use std::collections::HashMap;

use serde_json::Value;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint,
    PremultipliedColorU8, Rect, Transform,
};

use super::assets::decode_lottie_image_asset;
use super::eval::{eval_scalar, eval_vec2, parse_hex_rgb};
use super::pixmap::{
    acquire_zeroed_pixmap, blit_subrect, blur_pixmap_subrect, find_alpha_bounds,
    release_zeroed_pixmap,
};
use super::shapes::render_shape_group;

fn map_lottie_blend_mode(bm: i64) -> BlendMode {
    match bm {
        1 => BlendMode::Multiply,
        2 => BlendMode::Screen,
        3 => BlendMode::Overlay,
        4 => BlendMode::Darken,
        5 => BlendMode::Lighten,
        6 => BlendMode::ColorDodge,
        7 => BlendMode::ColorBurn,
        8 => BlendMode::HardLight,
        9 => BlendMode::SoftLight,
        10 => BlendMode::Difference,
        11 => BlendMode::Exclusion,
        12 => BlendMode::Hue,
        13 => BlendMode::Saturation,
        14 => BlendMode::Color,
        15 => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}

fn extract_gaussian_blur_radius(layer: &Value, frame: f32) -> f32 {
    let Some(effects) = layer.get("ef").and_then(|v| v.as_array()) else {
        return 0.0;
    };
    let mut total = 0.0f32;
    for ef in effects {
        let ty = ef.get("ty").and_then(|v| v.as_i64()).unwrap_or(-1);
        let en = ef.get("en").and_then(|v| v.as_i64()).unwrap_or(1);
        if ty == 29
            && en != 0
            && let Some(params) = ef.get("ef").and_then(|v| v.as_array())
            && let Some(blur_val) = params.first().and_then(|p| p.get("v"))
        {
            let b = eval_scalar(blur_val, frame, 0.0);
            if b > 0.0 {
                total += b * 0.35;
            }
        }
    }
    total
}

pub(super) fn render_layer_list(
    pixmap: &mut Pixmap,
    layers: &[Value],
    assets: Option<&Vec<Value>>,
    frame: f32,
    parent_tf: Transform,
    parent_opacity: f32,
) {
    // Cache matte source pixmaps + their dirty bounds per layer index in this composition
    let mut matte_cache: HashMap<usize, (Pixmap, Option<(u32, u32, u32, u32)>)> = HashMap::new();

    // Lottie layers are ordered top-to-bottom, so render in reverse (bottom-to-top).
    for idx in (0..layers.len()).rev() {
        let layer = &layers[idx];
        // Skip matte source layers in normal pass; they are rendered on demand as mattes.
        if layer.get("td").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
            continue;
        }
        if layer.get("hd").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let ip = layer.get("ip").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let op = layer.get("op").and_then(|v| v.as_f64()).unwrap_or(1e9) as f32;
        if frame < ip || frame >= op {
            continue;
        }

        let tt = layer.get("tt").and_then(|v| v.as_i64()).unwrap_or(0);
        let bm_raw = layer.get("bm").and_then(|v| v.as_i64()).unwrap_or(0);
        let blend_mode = map_lottie_blend_mode(bm_raw);
        let blur_radius = extract_gaussian_blur_radius(layer, frame);
        let needs_offscreen = (1..=4).contains(&tt) || bm_raw != 0 || blur_radius > 0.1;

        if !needs_offscreen {
            render_single_layer(
                pixmap,
                layer,
                layers,
                assets,
                frame,
                parent_tf,
                parent_opacity,
            );
            continue;
        }

        let pw = pixmap.width();
        let ph = pixmap.height();
        let Some(mut layer_pm) = acquire_zeroed_pixmap(pw, ph) else {
            continue;
        };
        render_single_layer(
            &mut layer_pm,
            layer,
            layers,
            assets,
            frame,
            parent_tf,
            parent_opacity,
        );

        let Some(mut dirty) = find_alpha_bounds(&layer_pm) else {
            // Layer produced zero visible pixels — return immediately without blur/matte/blit
            release_zeroed_pixmap(layer_pm, None);
            continue;
        };

        if blur_radius > 0.1 {
            let scale_est = ((parent_tf.sx * parent_tf.sx + parent_tf.ky * parent_tf.ky).sqrt()
                + (parent_tf.kx * parent_tf.kx + parent_tf.sy * parent_tf.sy).sqrt())
                * 0.5;
            let eff_radius = (blur_radius * scale_est.max(0.1)).min(64.0);
            if eff_radius > 0.2 {
                dirty = blur_pixmap_subrect(&mut layer_pm, dirty, eff_radius);
            }
        }

        let mut skip_blit = false;
        if (1..=4).contains(&tt) {
            let matte_idx = if let Some(tp) = layer.get("tp").and_then(|v| v.as_i64()) {
                layers
                    .iter()
                    .position(|l| l.get("ind").and_then(|v| v.as_i64()) == Some(tp))
            } else if idx > 0 {
                Some(idx - 1)
            } else {
                None
            };

            if let Some(m_idx) = matte_idx {
                let (matte_pm, matte_bounds) = matte_cache.entry(m_idx).or_insert_with(|| {
                    let mut m_pm =
                        acquire_zeroed_pixmap(pw, ph).unwrap_or_else(|| Pixmap::new(1, 1).unwrap());
                    let m_layer = &layers[m_idx];
                    let m_ip = m_layer.get("ip").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    let m_op = m_layer.get("op").and_then(|v| v.as_f64()).unwrap_or(1e9) as f32;
                    if frame >= m_ip && frame < m_op {
                        render_single_layer(
                            &mut m_pm, m_layer, layers, assets, frame, parent_tf, 1.0,
                        );
                    }
                    let mb = find_alpha_bounds(&m_pm);
                    (m_pm, mb)
                });

                if matte_pm.width() == pw && matte_pm.height() == ph {
                    if matches!(tt, 1 | 3) {
                        // Positive alpha/luma matte: if matte is empty or disjoint, layer is completely clipped out
                        match *matte_bounds {
                            None => skip_blit = true,
                            Some(mb) => {
                                let ix0 = dirty.0.max(mb.0);
                                let iy0 = dirty.1.max(mb.1);
                                let ix1 = dirty.2.min(mb.2);
                                let iy1 = dirty.3.min(mb.3);
                                if ix0 > ix1 || iy0 > iy1 {
                                    skip_blit = true;
                                } else {
                                    apply_track_matte_rect(
                                        &mut layer_pm,
                                        matte_pm,
                                        tt,
                                        (ix0, iy0, ix1, iy1),
                                    );
                                    // Blit only the intersected region (outside intersection is clipped)
                                    blit_subrect(
                                        pixmap,
                                        &layer_pm,
                                        (ix0, iy0, ix1, iy1),
                                        blend_mode,
                                    );
                                    release_zeroed_pixmap(layer_pm, Some(dirty));
                                    continue;
                                }
                            }
                        }
                    } else {
                        // Inverted matte (tt == 2 | 4): only need to mask overlapping region
                        if let Some(mb) = *matte_bounds {
                            let ix0 = dirty.0.max(mb.0);
                            let iy0 = dirty.1.max(mb.1);
                            let ix1 = dirty.2.min(mb.2);
                            let iy1 = dirty.3.min(mb.3);
                            if ix0 <= ix1 && iy0 <= iy1 {
                                apply_track_matte_rect(
                                    &mut layer_pm,
                                    matte_pm,
                                    tt,
                                    (ix0, iy0, ix1, iy1),
                                );
                            }
                        }
                    }
                }
            }
        }

        if !skip_blit {
            blit_subrect(pixmap, &layer_pm, dirty, blend_mode);
        }
        release_zeroed_pixmap(layer_pm, Some(dirty));
    }

    // Return cached matte pixmaps to thread-local scratch pool
    for (_, (m_pm, m_dirty)) in matte_cache {
        release_zeroed_pixmap(m_pm, m_dirty);
    }
}

fn apply_track_matte_rect(
    target: &mut Pixmap,
    matte: &Pixmap,
    tt: i64,
    rect: (u32, u32, u32, u32),
) {
    let w = target.width() as usize;
    let dst = target.pixels_mut();
    let msrc = matte.pixels();
    let (x0, y0, x1, y1) = (
        rect.0 as usize,
        rect.1 as usize,
        rect.2 as usize,
        rect.3 as usize,
    );

    for y in y0..=y1 {
        let row = y * w;
        for x in x0..=x1 {
            let idx = row + x;
            let d = dst[idx];
            if d.alpha() == 0 {
                continue;
            }
            let m = msrc[idx];
            let factor_u16: u16 = match tt {
                1 => m.alpha() as u16,
                2 => 255 - m.alpha() as u16,
                3 => {
                    ((54u32 * m.red() as u32 + 183u32 * m.green() as u32 + 18u32 * m.blue() as u32)
                        >> 8) as u16
                }
                4 => {
                    255 - (((54u32 * m.red() as u32
                        + 183u32 * m.green() as u32
                        + 18u32 * m.blue() as u32)
                        >> 8) as u16)
                }
                _ => 255,
            };
            if factor_u16 == 0 {
                dst[idx] = PremultipliedColorU8::TRANSPARENT;
            } else if factor_u16 < 255 {
                let r = ((d.red() as u16 * factor_u16 + 127) / 255) as u8;
                let g = ((d.green() as u16 * factor_u16 + 127) / 255) as u8;
                let b = ((d.blue() as u16 * factor_u16 + 127) / 255) as u8;
                let a = ((d.alpha() as u16 * factor_u16 + 127) / 255) as u8;
                dst[idx] = PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a)
                    .unwrap_or(PremultipliedColorU8::TRANSPARENT);
            }
        }
    }
}

fn render_single_layer(
    pixmap: &mut Pixmap,
    layer: &Value,
    all_layers: &[Value],
    assets: Option<&Vec<Value>>,
    frame: f32,
    parent_tf: Transform,
    parent_opacity: f32,
) {
    let (layer_tf, layer_op) = resolve_layer_transform(layer, all_layers, frame, parent_tf);
    let final_op = (parent_opacity * layer_op).clamp(0.0, 1.0);
    if final_op <= 0.001 {
        return;
    }

    let ty = layer.get("ty").and_then(|v| v.as_i64()).unwrap_or(-1);
    match ty {
        1 => {
            // Solid layer
            let sw = layer.get("sw").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let sh = layer.get("sh").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            if sw > 0.0 && sh > 0.0 {
                let hex = layer
                    .get("sc")
                    .and_then(|v| v.as_str())
                    .unwrap_or("#ffffff");
                if let Some((r, g, b)) = parse_hex_rgb(hex)
                    && let Some(rect) = Rect::from_xywh(0.0, 0.0, sw, sh)
                {
                    let mut pb = PathBuilder::new();
                    pb.push_rect(rect);
                    if let Some(path) = pb.finish() {
                        let mut paint = Paint::default();
                        paint
                            .set_color(Color::from_rgba(r, g, b, final_op).unwrap_or(Color::WHITE));
                        paint.anti_alias = true;
                        pixmap.fill_path(&path, &paint, FillRule::Winding, layer_tf, None);
                    }
                }
            }
        }
        4 => {
            // Shape layer
            if let Some(shapes) = layer.get("shapes").and_then(|v| v.as_array()) {
                render_shape_group(pixmap, shapes, frame, layer_tf, final_op, None);
            }
        }
        2 => {
            // Image layer (embedded data:image/...;base64,... or local file path)
            if let (Some(ref_id), Some(asset_list)) =
                (layer.get("refId").and_then(|v| v.as_str()), assets)
                && let Some(asset) = asset_list
                    .iter()
                    .find(|a| a.get("id").and_then(|v| v.as_str()) == Some(ref_id))
                && let Some(img_pm) = decode_lottie_image_asset(asset)
            {
                let target_w = asset
                    .get("w")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(img_pm.width() as f32);
                let target_h = asset
                    .get("h")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(img_pm.height() as f32);
                let sx = if img_pm.width() > 0 {
                    target_w / img_pm.width() as f32
                } else {
                    1.0
                };
                let sy = if img_pm.height() > 0 {
                    target_h / img_pm.height() as f32
                } else {
                    1.0
                };
                let draw_tf = Transform::from_scale(sx, sy).post_concat(layer_tf);
                let paint = PixmapPaint {
                    opacity: final_op,
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                };
                pixmap.draw_pixmap(0, 0, (*img_pm).as_ref(), &paint, draw_tf, None);
            }
        }
        0 => {
            // Precomp layer
            if let (Some(ref_id), Some(asset_list)) =
                (layer.get("refId").and_then(|v| v.as_str()), assets)
            {
                let st = layer.get("st").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                let sr = layer.get("sr").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                let sub_frame = (frame - st) / sr.max(0.001);
                if let Some(comp) = asset_list
                    .iter()
                    .find(|a| a.get("id").and_then(|v| v.as_str()) == Some(ref_id))
                    && let Some(sub_layers) = comp.get("layers").and_then(|v| v.as_array())
                {
                    render_layer_list(pixmap, sub_layers, assets, sub_frame, layer_tf, final_op);
                }
            }
        }
        _ => {}
    }
}

fn resolve_layer_transform(
    layer: &Value,
    all_layers: &[Value],
    frame: f32,
    root_tf: Transform,
) -> (Transform, f32) {
    let mut chain = vec![layer];
    let mut cur = layer;
    for _ in 0..16 {
        let Some(parent_ind) = cur.get("parent").and_then(|v| v.as_i64()) else {
            break;
        };
        if let Some(p) = all_layers
            .iter()
            .find(|l| l.get("ind").and_then(|v| v.as_i64()) == Some(parent_ind))
        {
            chain.push(p);
            cur = p;
        } else {
            break;
        }
    }

    let mut tf = root_tf;
    for node in chain.iter().rev() {
        if let Some(ks) = node.get("ks") {
            let (local_tf, _) = eval_ks(ks, frame);
            tf = local_tf.post_concat(tf);
        }
    }
    let own_op = layer
        .get("ks")
        .map(|ks| eval_ks(ks, frame).1)
        .unwrap_or(1.0);
    (tf, own_op)
}

pub(super) fn eval_ks(ks: &Value, frame: f32) -> (Transform, f32) {
    let a = ks
        .get("a")
        .map(|v| eval_vec2(v, frame, [0.0, 0.0]))
        .unwrap_or([0.0, 0.0]);
    let p = ks
        .get("p")
        .map(|v| eval_vec2(v, frame, [0.0, 0.0]))
        .unwrap_or([0.0, 0.0]);
    let s = ks
        .get("s")
        .map(|v| eval_vec2(v, frame, [100.0, 100.0]))
        .unwrap_or([100.0, 100.0]);
    let r = ks
        .get("r")
        .map(|v| eval_scalar(v, frame, 0.0))
        .unwrap_or(0.0);
    let o = ks
        .get("o")
        .map(|v| eval_scalar(v, frame, 100.0))
        .unwrap_or(100.0)
        / 100.0;

    let tf = Transform::from_translate(-a[0], -a[1])
        .post_concat(Transform::from_scale(s[0] / 100.0, s[1] / 100.0))
        .post_concat(Transform::from_rotate(r))
        .post_concat(Transform::from_translate(p[0], p[1]));
    (tf, o.clamp(0.0, 1.0))
}

