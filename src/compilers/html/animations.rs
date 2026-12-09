use anyhow::Result;
use scraper::ElementRef;

use super::attrs::{get_attr_f32, get_attr_str, parse_easing_attr};
use crate::schema::*;

pub(super) fn parse_animations(elem: &ElementRef) -> Result<Vec<Animation>> {
    let mut animations = Vec::new();
    for child in elem.children() {
        let Some(a_elem) = ElementRef::wrap(child) else {
            continue;
        };
        if !matches!(a_elem.value().name(), "animate" | "animation") {
            continue;
        }
        if get_attr_str(&a_elem, "target").is_some() {
            continue;
        }
        animations.push(parse_animation_elem(&a_elem)?);
    }
    Ok(animations)
}

pub(super) fn attach_layer_animation(layers: &mut [Layer], target: &str, anim: &Animation) {
    for layer in layers {
        if layer.name.as_deref() == Some(target) {
            layer.animations.push(anim.clone());
        }
        if let LayerKind::Container { children, .. } = &mut layer.kind {
            attach_layer_animation(children, target, anim);
        }
    }
}

pub(super) fn parse_animation_elem(a_elem: &ElementRef) -> Result<Animation> {
    let prop_str = get_attr_str(a_elem, "property")
        .or_else(|| get_attr_str(a_elem, "prop"))
        .unwrap_or_else(|| "opacity".to_string());

    let property = match prop_str.as_str() {
        "x" => AnimProperty::X,
        "y" | "translate_y" | "translate-y" => AnimProperty::Y,
        "width" | "w" => AnimProperty::Width,
        "height" | "h" => AnimProperty::Height,
        "opacity" => AnimProperty::Opacity,
        "scale" => AnimProperty::Scale,
        "scale_x" | "scale-x" => AnimProperty::ScaleX,
        "scale_y" | "scale-y" => AnimProperty::ScaleY,
        "focal_x" | "focal-x" => AnimProperty::FocalX,
        "focal_y" | "focal-y" => AnimProperty::FocalY,
        "rotation" => AnimProperty::Rotation,
        "skew_x" | "skew-x" => AnimProperty::SkewX,
        "skew_y" | "skew-y" => AnimProperty::SkewY,
        "rotate_x" | "rotate-x" => AnimProperty::RotateX,
        "rotate_y" | "rotate-y" => AnimProperty::RotateY,
        "rotate_z" | "rotate-z" => AnimProperty::RotateZ,
        "perspective" => AnimProperty::Perspective,
        "z" | "z_index" | "z-index" => AnimProperty::ZIndex,
        "cx" => AnimProperty::Cx,
        "cy" => AnimProperty::Cy,
        "r" | "radius" => AnimProperty::Radius,
        "color" | "background" => AnimProperty::Color,
        "border_color" | "border-color" => AnimProperty::BorderColor,
        "path_progress" | "path-progress" => AnimProperty::PathProgress,
        "progress" => AnimProperty::Progress,
        "stroke_dashoffset" | "stroke-dashoffset" => AnimProperty::StrokeDashoffset,
        "volume" => AnimProperty::Volume,
        _ => AnimProperty::Opacity,
    };

    let expr = get_attr_str(a_elem, "expr");
    let from = parse_anim_value(get_attr_str(a_elem, "from").as_deref());
    let to = parse_anim_value(get_attr_str(a_elem, "to").as_deref());

    let delay = get_attr_f32(a_elem, "delay").unwrap_or(0.0);
    let start_sec = get_attr_f32(a_elem, "start")
        .or_else(|| get_attr_f32(a_elem, "start-sec"))
        .unwrap_or(delay);
    let duration = get_attr_f32(a_elem, "duration")
        .or_else(|| get_attr_f32(a_elem, "duration-sec"))
        .or_else(|| get_attr_f32(a_elem, "dur"));
    let end_sec = get_attr_f32(a_elem, "end")
        .or_else(|| get_attr_f32(a_elem, "end-sec"))
        .unwrap_or({
            if let Some(d) = duration {
                start_sec + d
            } else {
                1.0
            }
        });

    let easing = parse_easing_attr(get_attr_str(a_elem, "easing").as_deref());

    let yoyo = get_attr_str(a_elem, "yoyo").is_some();
    let repeat = match get_attr_str(a_elem, "repeat").as_deref() {
        Some("infinite") => Some(RepeatSpec::Mode(RepeatMode::Infinite)),
        Some(n) => n.parse::<u32>().ok().map(RepeatSpec::Count),
        None => None,
    };

    Ok(Animation {
        property,
        expr,
        from,
        to,
        start_sec,
        end_sec,
        keyframes: Vec::new(),
        easing,
        bezier: None,
        spring: None,
        repeat,
        yoyo,
    })
}

fn parse_anim_value(val: Option<&str>) -> AnimValue {
    match val {
        Some(s) => {
            if let Ok(num) = s.parse::<f32>() {
                AnimValue::Number(num)
            } else {
                AnimValue::Color(s.to_string())
            }
        }
        None => AnimValue::Number(0.0),
    }
}

