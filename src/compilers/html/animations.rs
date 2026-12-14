use anyhow::Result;
use scraper::ElementRef;

use super::attrs::{attr_bool, attr_f32, attr_str, get_attr_f32, get_attr_str, parse_easing_attr};
use crate::schema::*;

pub(super) fn parse_animations(elem: &ElementRef) -> Result<Vec<Animation>> {
    elem.children()
        .filter_map(ElementRef::wrap)
        .filter(|a| matches!(a.value().name(), "animate" | "animation") && get_attr_str(a, "target").is_none())
        .map(|a| parse_animation_elem(&a))
        .collect()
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
    let prop_str = attr_str(a_elem, &["property", "prop"]).unwrap_or_else(|| "opacity".to_string());
    let property = match prop_str.replace('-', "_").as_str() {
        "x" => AnimProperty::X,
        "y" | "translate_y" => AnimProperty::Y,
        "width" | "w" => AnimProperty::Width,
        "height" | "h" => AnimProperty::Height,
        "scale" => AnimProperty::Scale,
        "scale_x" => AnimProperty::ScaleX,
        "scale_y" => AnimProperty::ScaleY,
        "focal_x" => AnimProperty::FocalX,
        "focal_y" => AnimProperty::FocalY,
        "rotation" => AnimProperty::Rotation,
        "skew_x" => AnimProperty::SkewX,
        "skew_y" => AnimProperty::SkewY,
        "rotate_x" => AnimProperty::RotateX,
        "rotate_y" => AnimProperty::RotateY,
        "rotate_z" => AnimProperty::RotateZ,
        "perspective" => AnimProperty::Perspective,
        "z" | "z_index" => AnimProperty::ZIndex,
        "cx" => AnimProperty::Cx,
        "cy" => AnimProperty::Cy,
        "r" => AnimProperty::R,
        "radius" => AnimProperty::Radius,
        "color" | "background" => AnimProperty::Color,
        "border_color" => AnimProperty::BorderColor,
        "path_progress" => AnimProperty::PathProgress,
        "progress" => AnimProperty::Progress,
        "stroke_dashoffset" => AnimProperty::StrokeDashoffset,
        "volume" => AnimProperty::Volume,
        _ => AnimProperty::Opacity,
    };

    let delay = get_attr_f32(a_elem, "delay").unwrap_or(0.0);
    let start_sec = attr_f32(a_elem, &["start", "start-sec"]).unwrap_or(delay);
    let duration = attr_f32(a_elem, &["duration", "duration-sec", "dur"]);
    let end_sec = attr_f32(a_elem, &["end", "end-sec"])
        .unwrap_or_else(|| duration.map(|d| start_sec + d).unwrap_or(1.0));

    let repeat = match get_attr_str(a_elem, "repeat").as_deref() {
        Some("infinite") => Some(RepeatSpec::Mode(RepeatMode::Infinite)),
        Some(n) => n.parse::<u32>().ok().map(RepeatSpec::Count),
        None => None,
    };

    Ok(Animation {
        property,
        expr: get_attr_str(a_elem, "expr"),
        from: parse_anim_value(get_attr_str(a_elem, "from").as_deref()),
        to: parse_anim_value(get_attr_str(a_elem, "to").as_deref()),
        start_sec,
        end_sec,
        keyframes: Vec::new(),
        easing: parse_easing_attr(get_attr_str(a_elem, "easing").as_deref()),
        bezier: None,
        spring: None,
        repeat,
        yoyo: attr_bool(a_elem, &["yoyo"]),
    })
}

fn parse_anim_value(val: Option<&str>) -> AnimValue {
    match val {
        Some(s) => s.parse::<f32>().map(AnimValue::Number).unwrap_or_else(|_| AnimValue::Color(s.to_string())),
        None => AnimValue::Number(0.0),
    }
}
