use crate::animation::eval_property;
use crate::schema::{AnimProperty, BlendModeSpec, DynamicTextSpec, Layer, LayerKind, PositionSpec};

use super::super::layout::{LayoutBox, resolve_xy};

fn layer_base_scale(kind: &LayerKind) -> f32 {
    match kind {
        LayerKind::Rect { scale, .. }
        | LayerKind::Circle { scale, .. }
        | LayerKind::Text { scale, .. }
        | LayerKind::Image { scale, .. }
        | LayerKind::Video { scale, .. }
        | LayerKind::Three { scale, .. }
        | LayerKind::Waveform { scale, .. }
        | LayerKind::Lottie { scale, .. }
        | LayerKind::Particles { scale, .. }
        | LayerKind::Caption { scale, .. }
        | LayerKind::Path { scale, .. }
        | LayerKind::Svg { scale, .. }
        | LayerKind::Container { scale, .. } => *scale,
        LayerKind::Scene3d { scale, .. } => *scale,
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { scale, .. } => *scale,
    }
}

pub(in crate::renderer) fn set_layer_base_scale(kind: &mut LayerKind, val: f32) {
    match kind {
        LayerKind::Rect { scale, .. }
        | LayerKind::Circle { scale, .. }
        | LayerKind::Text { scale, .. }
        | LayerKind::Image { scale, .. }
        | LayerKind::Video { scale, .. }
        | LayerKind::Three { scale, .. }
        | LayerKind::Waveform { scale, .. }
        | LayerKind::Lottie { scale, .. }
        | LayerKind::Particles { scale, .. }
        | LayerKind::Caption { scale, .. }
        | LayerKind::Path { scale, .. }
        | LayerKind::Svg { scale, .. }
        | LayerKind::Container { scale, .. } => *scale = val,
        LayerKind::Scene3d { scale, .. } => *scale = val,
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { scale, .. } => *scale = val,
    }
}

pub(in crate::renderer) fn layer_pose_offset_and_scale(
    layer: &Layer,
    layout_override: Option<LayoutBox>,
    time_sec: f32,
) -> (f32, f32, f32) {
    let (base_x, base_y) = match &layer.kind {
        LayerKind::Circle { cx, cy, .. } => (*cx, *cy),
        LayerKind::Rect { x, y, .. }
        | LayerKind::Text { x, y, .. }
        | LayerKind::Image { x, y, .. }
        | LayerKind::Svg { x, y, .. }
        | LayerKind::Video { x, y, .. }
        | LayerKind::Three { x, y, .. }
        | LayerKind::Waveform { x, y, .. }
        | LayerKind::Lottie { x, y, .. }
        | LayerKind::Particles { x, y, .. }
        | LayerKind::Caption { x, y, .. }
        | LayerKind::Path { x, y, .. }
        | LayerKind::Container { x, y, .. } => (*x, *y),
        LayerKind::Scene3d { x, y, .. } => (*x, *y),
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { x, y, .. } => (*x, *y),
    };
    let (cur_x, cur_y) = resolve_xy(layer, layout_override, base_x, base_y, time_sec);
    let (ref_x, ref_y) = if layer.position == PositionSpec::Absolute {
        (
            layout_override.map(|b| b.parent_x).unwrap_or(0.0) + base_x,
            layout_override.map(|b| b.parent_y).unwrap_or(0.0) + base_y,
        )
    } else if let Some(b) = layout_override {
        (b.x, b.y)
    } else {
        (base_x, base_y)
    };
    let eff_scale = eval_property(
        &layer.animations,
        AnimProperty::Scale,
        time_sec,
        layer_base_scale(&layer.kind),
    );
    (cur_x - ref_x, cur_y - ref_y, eff_scale)
}

pub(in crate::renderer) fn layer_base_opacity(kind: &LayerKind) -> f32 {
    match kind {
        LayerKind::Rect { opacity, .. }
        | LayerKind::Circle { opacity, .. }
        | LayerKind::Text { opacity, .. }
        | LayerKind::Image { opacity, .. }
        | LayerKind::Svg { opacity, .. }
        | LayerKind::Video { opacity, .. }
        | LayerKind::Three { opacity, .. }
        | LayerKind::Waveform { opacity, .. }
        | LayerKind::Lottie { opacity, .. }
        | LayerKind::Particles { opacity, .. }
        | LayerKind::Caption { opacity, .. }
        | LayerKind::Path { opacity, .. }
        | LayerKind::Container { opacity, .. } => *opacity,
        LayerKind::Scene3d { opacity, .. } => *opacity,
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { opacity, .. } => *opacity,
    }
}

pub(in crate::renderer) fn set_layer_opacity(kind: &mut LayerKind, val: f32) {
    match kind {
        LayerKind::Rect { opacity, .. }
        | LayerKind::Circle { opacity, .. }
        | LayerKind::Text { opacity, .. }
        | LayerKind::Image { opacity, .. }
        | LayerKind::Svg { opacity, .. }
        | LayerKind::Video { opacity, .. }
        | LayerKind::Three { opacity, .. }
        | LayerKind::Waveform { opacity, .. }
        | LayerKind::Lottie { opacity, .. }
        | LayerKind::Particles { opacity, .. }
        | LayerKind::Caption { opacity, .. }
        | LayerKind::Path { opacity, .. }
        | LayerKind::Container { opacity, .. } => *opacity = val,
        LayerKind::Scene3d { opacity, .. } => *opacity = val,
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d { opacity, .. } => *opacity = val,
    }
}

pub(in crate::renderer) fn is_extrinsic_pose_prop(prop: AnimProperty) -> bool {
    matches!(
        prop,
        AnimProperty::Opacity
            | AnimProperty::X
            | AnimProperty::Y
            | AnimProperty::Scale
            | AnimProperty::RotateX
            | AnimProperty::RotateY
            | AnimProperty::RotateZ
            | AnimProperty::Perspective
            | AnimProperty::ZIndex
    )
}

fn layer_kind_fx_static(kind: &LayerKind, time_sec: f32) -> bool {
    match kind {
        LayerKind::Video { .. }
        | LayerKind::Three { .. }
        | LayerKind::Waveform { .. }
        | LayerKind::Lottie { .. }
        | LayerKind::Particles { .. }
        | LayerKind::Caption { .. } => false,
        LayerKind::Path {
            morph_keyframes, ..
        } => morph_keyframes.is_empty(),
        LayerKind::Text {
            dynamic,
            text_animator,
            ..
        } => {
            if text_animator.is_some() {
                false
            } else {
                match dynamic {
                    None => true,
                    Some(DynamicTextSpec::Typewriter {
                        end_sec: Some(e), ..
                    })
                    | Some(DynamicTextSpec::Counter {
                        end_sec: Some(e), ..
                    }) => time_sec >= *e,
                    _ => false,
                }
            }
        }
        LayerKind::Svg {
            path_progress,
            stroke_dashoffset,
            stroke_dasharray,
            ..
        } => *path_progress >= 1.0 && stroke_dashoffset.is_none() && stroke_dasharray.is_none(),
        LayerKind::Container {
            children,
            timeline,
            stagger_secs,
            ..
        } => {
            if *timeline != crate::schema::TimelineMode::Global || *stagger_secs > 0.0 {
                return false;
            }
            children.iter().all(|c| {
                c.start_sec <= time_sec
                    && c.end_sec.is_none()
                    && c.duration_secs.is_none()
                    && is_layer_fx_geometry_static(c, time_sec)
            })
        }
        _ => true,
    }
}

fn is_layer_fx_geometry_static(layer: &Layer, time_sec: f32) -> bool {
    if layer.grain > 0.0
        || layer.uv_warp.is_some()
        || layer.relight.is_some()
        || layer.wave_warp.is_some()
        || layer.echo.is_some()
        || layer.track_matte != crate::schema::TrackMatteMode::None
    {
        return false;
    }
    if !layer.animations.iter().all(|a| {
        a.expr.is_none() && a.repeat.is_none() && a.keyframes.is_empty() && time_sec >= a.end_sec
    }) {
        return false;
    }
    layer_kind_fx_static(&layer.kind, time_sec)
}

pub(in crate::renderer) fn finished_cursor_blink_signature(layer: &Layer, time_sec: f32) -> u64 {
    match &layer.kind {
        LayerKind::Text {
            dynamic:
                Some(DynamicTextSpec::Typewriter {
                    end_sec: Some(e),
                    cursor: Some(cur),
                    ..
                }),
            ..
        } if time_sec >= *e => {
            let blink_on = ((time_sec * 2.0) as u32).is_multiple_of(2);
            let mut h = if blink_on {
                0x9E37_79B9_7F4A_7C15u64
            } else {
                0xC2B2_AE3D_27D4_EB4Fu64
            };
            for &b in cur.as_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h
        }
        LayerKind::Container { children, .. } => {
            let mut acc = 0u64;
            for (idx, child) in children.iter().enumerate() {
                let ch = finished_cursor_blink_signature(child, time_sec);
                if ch != 0 {
                    acc ^= ch.rotate_left((idx as u32 % 31) + 1);
                }
            }
            acc
        }
        _ => 0,
    }
}

pub(in crate::renderer) fn can_use_blur_cache(
    layer: &Layer,
    _layout_override: Option<LayoutBox>,
    _eff_op: f32,
    time_sec: f32,
) -> bool {
    if layer.wave_warp.is_some() || layer.parent.is_some() {
        return false;
    }
    let has_fx = layer.blur > 0.0
        || layer.shadow.is_some()
        || layer.vignette > 0.0
        || layer.halftone > 0.0
        || layer.rotate_x != 0.0
        || layer.rotate_y != 0.0
        || layer
            .animations
            .iter()
            .any(|a| matches!(a.property, AnimProperty::RotateX | AnimProperty::RotateY));
    if !has_fx || layer.grain > 0.0 {
        return false;
    }
    if layer.blend_mode != BlendModeSpec::Normal && layer.shadow.is_some() {
        return false;
    }
    if !layer.animations.iter().all(|a| {
        is_extrinsic_pose_prop(a.property)
            || (a.expr.is_none()
                && a.repeat.is_none()
                && a.keyframes.is_empty()
                && time_sec >= a.end_sec)
    }) {
        return false;
    }
    layer_kind_fx_static(&layer.kind, time_sec)
}
