use anyhow::Result;
use scraper::ElementRef;
use std::collections::HashMap;
use std::path::Path;

use super::animations::parse_animations;
use super::attrs::{attr_str, get_attr_f32, get_attr_str, parse_dash_array};
use super::layers::parse_common_layer;
use crate::schema::*;

fn svg_attr_canonical_name(name: &str) -> &str {
    match name {
        "viewbox" => "viewBox",
        "preserveaspectratio" => "preserveAspectRatio",
        "gradientunits" => "gradientUnits",
        "gradienttransform" => "gradientTransform",
        "spreadmethod" => "spreadMethod",
        "patternunits" => "patternUnits",
        "clippathunits" => "clipPathUnits",
        _ => name,
    }
}

fn push_svg_attrs(out: &mut String, elem: &ElementRef, skip: &[&str]) -> bool {
    let mut has_xmlns = false;
    for (k, v) in elem.value().attrs() {
        if skip.contains(&k) {
            continue;
        }
        if k == "xmlns" {
            has_xmlns = true;
        }
        out.push(' ');
        out.push_str(svg_attr_canonical_name(k));
        out.push_str("=\"");
        out.push_str(&v.replace('&', "&amp;").replace('"', "&quot;"));
        out.push('"');
    }
    has_xmlns
}

fn build_svg_open_tag(elem: &ElementRef) -> String {
    let mut out = String::from("<svg");
    let has_xmlns = push_svg_attrs(
        &mut out,
        elem,
        &["x", "y", "opacity", "path-progress", "stroke-dashoffset", "rotation"],
    );
    if !has_xmlns {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    out.push('>');
    out
}

fn serialize_svg_element_without_animate(elem: &ElementRef, strip_anim_props: bool) -> String {
    let tag = elem.value().name();
    let mut out = format!("<{tag}");
    let skip: &[&str] = if strip_anim_props {
        &["opacity", "path-progress", "stroke-dashoffset", "id"]
    } else {
        &[]
    };
    push_svg_attrs(&mut out, elem, skip);
    out.push('>');
    for child in elem.children() {
        match child.value() {
            scraper::Node::Text(t) => out.push_str(t.text.as_ref()),
            scraper::Node::Element(_) => {
                if let Some(c_el) = ElementRef::wrap(child)
                    && !matches!(c_el.value().name(), "animate" | "animation")
                {
                    out.push_str(&serialize_svg_element_without_animate(&c_el, false));
                }
            }
            _ => {}
        }
    }
    out.push_str(&format!("</{tag}>"));
    out
}

pub(super) fn try_parse_animated_svg_layers(
    el: &ElementRef,
    base_dir: Option<&Path>,
    depth: usize,
    vars: &HashMap<String, String>,
    is_inside_container: bool,
) -> Result<Option<Vec<Layer>>> {
    if get_attr_str(el, "src").is_some() {
        return Ok(None);
    }
    let mut static_html = String::new();
    let mut animated_children = Vec::new();
    for c_el in el.children().filter_map(ElementRef::wrap) {
        if matches!(c_el.value().name(), "animate" | "animation") {
            continue;
        }
        let has_anim = c_el
            .children()
            .filter_map(ElementRef::wrap)
            .any(|g| matches!(g.value().name(), "animate" | "animation"));
        if has_anim {
            animated_children.push(c_el);
        } else {
            static_html.push_str(&c_el.html());
        }
    }
    if animated_children.is_empty() {
        return Ok(None);
    }

    let base_layer = parse_common_layer(el, base_dir, depth, vars, is_inside_container)?;
    let (x, y) = (get_attr_f32(el, "x").unwrap_or(0.0), get_attr_f32(el, "y").unwrap_or(0.0));
    let (width, height) = (get_attr_f32(el, "width"), get_attr_f32(el, "height"));
    let base_prog = get_attr_f32(el, "path-progress").unwrap_or(1.0);
    let base_offset = get_attr_f32(el, "stroke-dashoffset");
    let base_dash = parse_dash_array(get_attr_str(el, "stroke-dasharray").as_deref());
    let base_opacity = get_attr_f32(el, "opacity").unwrap_or(1.0);
    let rotation = get_attr_f32(el, "rotation").unwrap_or(0.0);
    let scale = get_attr_f32(el, "scale").unwrap_or(1.0);
    let svg_open = build_svg_open_tag(el);

    let wrap_in_container = is_inside_container && base_layer.position == PositionSpec::Relative;
    let (layer_x, layer_y) = if wrap_in_container { (0.0, 0.0) } else { (x, y) };

    let make_svg_layer = |mut layer: Layer, src: String, path_progress: f32, stroke_dashoffset: Option<f32>, stroke_dasharray: Option<Vec<f32>>, opacity: f32, animations: Vec<Animation>| {
        if wrap_in_container {
            layer.position = PositionSpec::Absolute;
        }
        layer.kind = LayerKind::Svg {
            x: layer_x, y: layer_y, width, height, src, path_progress,
            stroke_dashoffset, stroke_dasharray, opacity, rotation, scale,
        };
        layer.animations = animations;
        layer
    };

    let mut out = Vec::new();
    if !static_html.trim().is_empty() {
        out.push(make_svg_layer(
            base_layer.clone(),
            format!("{svg_open}{static_html}</svg>"),
            base_prog,
            base_offset,
            base_dash.clone(),
            base_opacity,
            parse_animations(el)?,
        ));
    }

    for anim_child in animated_children {
        let mut child_layer = base_layer.clone();
        if let Some(cid) = attr_str(&anim_child, &["name", "id"]) {
            child_layer.name = Some(cid);
        }
        out.push(make_svg_layer(
            child_layer,
            format!("{svg_open}{}</svg>", serialize_svg_element_without_animate(&anim_child, true)),
            get_attr_f32(&anim_child, "path-progress").unwrap_or(base_prog),
            get_attr_f32(&anim_child, "stroke-dashoffset").or(base_offset),
            parse_dash_array(get_attr_str(&anim_child, "stroke-dasharray").as_deref())
                .or_else(|| base_dash.clone()),
            get_attr_f32(&anim_child, "opacity").unwrap_or(base_opacity),
            parse_animations(&anim_child)?,
        ));
    }

    if wrap_in_container && out.len() > 1 {
        let mut wrapper = base_layer;
        wrapper.margin = None;
        wrapper.kind = LayerKind::Container {
            x, y, width, height,
            layout: LayoutSpec::default(),
            background: None, gradient: None, border_color: None, border_width: 0.0,
            radius: 0.0, opacity: 1.0, rotation: 0.0, scale: 1.0,
            clip: false, clip_feather: 0.0, cascade_opacity: false,
            timeline: TimelineMode::Global, stagger_secs: 0.0,
            children: out,
        };
        return Ok(Some(vec![wrapper]));
    }
    Ok(Some(out))
}
