use anyhow::Result;
use scraper::ElementRef;
use std::collections::HashMap;
use std::path::Path;

use super::animations::parse_animations;
use super::attrs::{get_attr_f32, get_attr_str, parse_dash_array};
use super::layers::parse_common_layer_meta;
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

fn escape_attr_val(val: &str) -> String {
    val.replace('&', "&amp;").replace('"', "&quot;")
}

fn build_svg_open_tag(elem: &ElementRef) -> String {
    let mut out = String::from("<svg");
    let mut has_xmlns = false;
    for (k, v) in elem.value().attrs() {
        if matches!(
            k,
            "x" | "y" | "opacity" | "path-progress" | "stroke-dashoffset" | "rotation"
        ) {
            continue;
        }
        if k == "xmlns" {
            has_xmlns = true;
        }
        let cname = svg_attr_canonical_name(k);
        out.push(' ');
        out.push_str(cname);
        out.push_str("=\"");
        out.push_str(&escape_attr_val(v));
        out.push('"');
    }
    if !has_xmlns {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    out.push('>');
    out
}

fn serialize_svg_element_without_animate(elem: &ElementRef, strip_anim_props: bool) -> String {
    let tag = elem.value().name();
    let mut out = format!("<{tag}");
    for (k, v) in elem.value().attrs() {
        if strip_anim_props && matches!(k, "opacity" | "path-progress" | "stroke-dashoffset" | "id")
        {
            continue;
        }
        let cname = svg_attr_canonical_name(k);
        out.push(' ');
        out.push_str(cname);
        out.push_str("=\"");
        out.push_str(&escape_attr_val(v));
        out.push('"');
    }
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
    for child in el.children() {
        let Some(c_el) = ElementRef::wrap(child) else {
            continue;
        };
        if matches!(c_el.value().name(), "animate" | "animation") {
            continue;
        }
        let has_anim = c_el.children().any(|grand| {
            ElementRef::wrap(grand)
                .is_some_and(|g| matches!(g.value().name(), "animate" | "animation"))
        });
        if has_anim {
            animated_children.push(c_el);
        } else {
            static_html.push_str(&c_el.html());
        }
    }
    if animated_children.is_empty() {
        return Ok(None);
    }

    let meta = parse_common_layer_meta(el, base_dir, depth, vars, is_inside_container)?;
    let x = get_attr_f32(el, "x").unwrap_or(0.0);
    let y = get_attr_f32(el, "y").unwrap_or(0.0);
    let width = get_attr_f32(el, "width");
    let height = get_attr_f32(el, "height");
    let base_prog = get_attr_f32(el, "path-progress").unwrap_or(1.0);
    let base_offset = get_attr_f32(el, "stroke-dashoffset");
    let base_dash = parse_dash_array(get_attr_str(el, "stroke-dasharray").as_deref());
    let base_opacity = get_attr_f32(el, "opacity").unwrap_or(1.0);
    let rotation = get_attr_f32(el, "rotation").unwrap_or(0.0);
    let svg_open = build_svg_open_tag(el);

    let mut out = Vec::new();
    let wrap_in_container = is_inside_container && meta.position == PositionSpec::Relative;
    let layer_x = if wrap_in_container { 0.0 } else { x };
    let layer_y = if wrap_in_container { 0.0 } else { y };

    if !static_html.trim().is_empty() {
        let base_anims = parse_animations(el)?;
        let mut base_meta = meta.clone();
        if wrap_in_container {
            base_meta.position = PositionSpec::Absolute;
        }
        out.push(base_meta.into_layer(
            LayerKind::Svg {
                x: layer_x,
                y: layer_y,
                width,
                height,
                src: format!("{svg_open}{static_html}</svg>"),
                path_progress: base_prog,
                stroke_dashoffset: base_offset,
                stroke_dasharray: base_dash.clone(),
                opacity: base_opacity,
                rotation,
                scale: 1.0,
            },
            base_anims,
        ));
    }

    for anim_child in animated_children {
        let child_anims = parse_animations(&anim_child)?;
        let child_markup = serialize_svg_element_without_animate(&anim_child, true);
        let child_op = get_attr_f32(&anim_child, "opacity").unwrap_or(base_opacity);
        let child_prog = get_attr_f32(&anim_child, "path-progress").unwrap_or(base_prog);
        let child_offset = get_attr_f32(&anim_child, "stroke-dashoffset").or(base_offset);
        let child_dash = parse_dash_array(get_attr_str(&anim_child, "stroke-dasharray").as_deref())
            .or_else(|| base_dash.clone());
        let mut child_meta = meta.clone();
        if let Some(cid) =
            get_attr_str(&anim_child, "name").or_else(|| get_attr_str(&anim_child, "id"))
        {
            child_meta.name = Some(cid);
        }
        if wrap_in_container {
            child_meta.position = PositionSpec::Absolute;
        }
        out.push(child_meta.into_layer(
            LayerKind::Svg {
                x: layer_x,
                y: layer_y,
                width,
                height,
                src: format!("{svg_open}{child_markup}</svg>"),
                path_progress: child_prog,
                stroke_dashoffset: child_offset,
                stroke_dasharray: child_dash,
                opacity: child_op,
                rotation,
                scale: 1.0,
            },
            child_anims,
        ));
    }

    if wrap_in_container && out.len() > 1 {
        let mut wrapper_meta = meta;
        wrapper_meta.margin = None;
        let wrapper = wrapper_meta.into_layer(
            LayerKind::Container {
                x,
                y,
                width,
                height,
                layout: LayoutSpec::default(),
                background: None,
                gradient: None,
                border_color: None,
                border_width: 0.0,
                radius: 0.0,
                opacity: 1.0,
                rotation: 0.0,
                scale: 1.0,
                clip: false,
                clip_feather: 0.0,
                cascade_opacity: false,
                timeline: TimelineMode::Global,
                stagger_secs: 0.0,
                children: out,
            },
            Vec::new(),
        );
        return Ok(Some(vec![wrapper]));
    }

    Ok(Some(out))
}

