//! HTML -> CompiledScene compiler.

use anyhow::{Context, Result};
use scraper::{ElementRef, Html, Selector};
use std::collections::HashMap;
use std::path::Path;

use super::{Compiler, json_scalar_to_string};
use crate::ir::CompiledScene;
use crate::schema::*;

mod animations;
mod attrs;
mod layers;
mod svg_split;
#[cfg(test)]
mod tests;

use animations::{attach_layer_animation, parse_animation_elem, parse_animations};
use attrs::{attr_f32, attr_str, get_attr_f32, get_attr_str};
use layers::parse_children_layers;

pub struct HtmlCompiler;

const MAX_INCLUDE_DEPTH: usize = 8;

const SELF_CLOSING_TAGS: &[&str] = &[
    "rect", "circle", "text", "image", "svg", "scene3d", "mesh3d", "waveform", "lottie", "video", "three", "particles",
    "container", "div", "section", "p", "span", "h1", "h2", "h3", "img", "animate", "animation",
    "include", "matte", "profile", "font", "audio", "path", "line", "polygon", "polyline",
    "ellipse", "g",
];

fn expand_self_closing_tags(input: &str) -> String {
    let bytes = input.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n + 128);
    let mut i = 0;

    while i < n {
        if bytes[i] == b'<' && i + 1 < n && !matches!(bytes[i + 1], b'/' | b'!') {
            let tag_start = i + 1;
            let mut j = tag_start;
            while j < n && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'-' | b'_')) {
                j += 1;
            }
            let tag_name = &input[tag_start..j];
            if SELF_CLOSING_TAGS.contains(&tag_name) {
                let mut in_quote: Option<u8> = None;
                let mut k = j;
                while k < n {
                    let b = bytes[k];
                    if let Some(q) = in_quote {
                        if b == q { in_quote = None; }
                    } else if b == b'"' || b == b'\'' {
                        in_quote = Some(b);
                    } else if b == b'>' {
                        break;
                    }
                    k += 1;
                }
                if k < n && bytes[k] == b'>' {
                    let mut prev = k.saturating_sub(1);
                    while prev >= j && bytes[prev].is_ascii_whitespace() {
                        prev = prev.saturating_sub(1);
                    }
                    if prev >= j && bytes[prev] == b'/' {
                        out.push('<');
                        out.push_str(&input[tag_start..prev]);
                        out.push_str("></");
                        out.push_str(tag_name);
                        out.push('>');
                        i = k + 1;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Substitutes `{{key}}` and `{{key|default}}` placeholders in a template string.
pub fn substitute_variables(template: &str, vars: &HashMap<String, String>) -> String {
    let mut result = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        result.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            result.push_str("{{");
            rest = after_open;
            continue;
        };
        let expr = after_open[..end].trim();
        if let Some((key, default_val)) = expr.split_once('|') {
            let val = vars.get(key.trim()).map(String::as_str).unwrap_or(default_val.trim());
            result.push_str(val);
        } else if let Some(val) = vars.get(expr) {
            result.push_str(val);
        } else {
            result.push_str("{{");
            result.push_str(&after_open[..end]);
            result.push_str("}}");
        }
        rest = &after_open[end + 2..];
    }
    result.push_str(rest);
    result
}

impl Compiler for HtmlCompiler {
    fn compile(&self, path: &Path) -> Result<CompiledScene> {
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read HTML file: {:?}", path))?;
        Ok(CompiledScene::Static(parse_html_scene_with_base(&content, path.parent())?))
    }

    fn format_name(&self) -> &'static str {
        "html"
    }
}

#[cfg_attr(not(any(test, feature = "server")), allow(dead_code))]
pub fn parse_html_scene(html_content: &str) -> Result<Scene> {
    parse_html_scene_with_base(html_content, None)
}

pub fn parse_html_scene_with_base(html_content: &str, base_dir: Option<&Path>) -> Result<Scene> {
    let with_defaults = apply_composition_defaults(html_content);
    parse_html_scene_internal(with_defaults.as_deref().unwrap_or(html_content), base_dir, 0, &HashMap::new())
}

fn apply_composition_defaults(html_content: &str) -> Option<String> {
    let document = Html::parse_document(html_content);
    let sel = Selector::parse("html[data-composition-variables]").ok()?;
    let attr = document.select(&sel).next()?.value().attr("data-composition-variables")?;
    let vars_json: Vec<serde_json::Value> = serde_json::from_str(attr).ok()?;
    let vars: HashMap<String, String> = vars_json
        .iter()
        .filter_map(|dv| {
            let id = dv.get("id")?.as_str()?;
            let def = dv.get("default")?;
            Some((id.to_string(), json_scalar_to_string(def)))
        })
        .collect();
    (!vars.is_empty()).then(|| substitute_variables(html_content, &vars))
}

fn parse_html_scene_internal(
    html_content: &str,
    base_dir: Option<&Path>,
    depth: usize,
    vars: &HashMap<String, String>,
) -> Result<Scene> {
    if let Some(loc) = first_include_without_src(html_content) {
        anyhow::bail!(
            "HTML: {loc}: <include> is missing a `src` attribute (write <include src=\"file.html\"/>)"
        );
    }
    let resolved = if vars.is_empty() {
        html_content.to_string()
    } else {
        substitute_variables(html_content, vars)
    };
    let document = Html::parse_document(&expand_self_closing_tags(&resolved));

    let root_elem = ["scene", "component", "body"]
        .into_iter()
        .find_map(|sel| document.select(&Selector::parse(sel).unwrap()).next())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "HTML: missing <scene>, <component>, or <body> root tag{}",
                missing_root_hint(&resolved)
            )
        })?;

    for path_elem in root_elem.select(&Selector::parse("path").unwrap()) {
        let has_svg = path_elem
            .ancestors()
            .filter_map(ElementRef::wrap)
            .any(|anc| anc.value().name().eq_ignore_ascii_case("svg"));
        if !has_svg {
            let parent_name = path_elem
                .parent()
                .and_then(ElementRef::wrap)
                .map(|p| p.value().name())
                .unwrap_or("root");
            anyhow::bail!(
                "HTML: orphan <path> element inside <{parent_name}> is not allowed — <path> must be inside an <svg viewBox=\"...\"> element"
            );
        }
    }

    let canvas = Canvas {
        width: get_attr_f32(&root_elem, "width").unwrap_or(1280.0) as u32,
        height: get_attr_f32(&root_elem, "height").unwrap_or(720.0) as u32,
        fps: get_attr_f32(&root_elem, "fps").unwrap_or(30.0) as u32,
        duration_secs: attr_f32(&root_elem, &["duration", "duration-secs", "duration_secs"]).unwrap_or(5.0),
        background: attr_str(&root_elem, &["background", "bg"]).unwrap_or_else(|| "#000000".to_string()),
    };
    let schema_version = attr_str(&root_elem, &["schema-version", "version"])
        .unwrap_or_else(|| "1.1".to_string());

    let mut profiles = HashMap::new();
    for el in root_elem.select(&Selector::parse("profiles > profile, profile").unwrap()) {
        if let Some(name) = attr_str(&el, &["name", "id"]) {
            profiles.insert(
                name,
                CompositionProfile {
                    width: get_attr_f32(&el, "width").map(|v| v as u32),
                    height: get_attr_f32(&el, "height").map(|v| v as u32),
                    fps: get_attr_f32(&el, "fps").map(|v| v as u32),
                    duration_secs: attr_f32(&el, &["duration", "duration-secs"]),
                    background: get_attr_str(&el, "background"),
                },
            );
        }
    }

    let fonts = root_elem
        .select(&Selector::parse("fonts > font, font").unwrap())
        .filter_map(|el| get_attr_str(&el, "src"))
        .collect();

    let mut audio = Vec::new();
    for el in root_elem.select(&Selector::parse("audio-tracks > audio, audio").unwrap()) {
        if let Some(src) = get_attr_str(&el, "src") {
            audio.push(AudioTrack {
                id: get_attr_str(&el, "id"),
                src,
                start_sec: attr_f32(&el, &["start", "start-sec"]).unwrap_or(0.0),
                volume: get_attr_f32(&el, "volume").unwrap_or(1.0),
                trim_start_sec: attr_f32(&el, &["trim-start", "trim-start-sec"]),
                trim_end_sec: attr_f32(&el, &["trim-end", "trim-end-sec"]),
                playback_rate: attr_f32(&el, &["playback-rate", "speed"]).unwrap_or(1.0),
                fade_in_secs: attr_f32(&el, &["fade-in", "fade-in-secs"]).unwrap_or(0.0),
                fade_out_secs: attr_f32(&el, &["fade-out", "fade-out-secs"]).unwrap_or(0.0),
                duck_by: get_attr_str(&el, "duck-by"),
                duck_db: get_attr_f32(&el, "duck-db").unwrap_or(-10.0),
                duck_attack_ms: get_attr_f32(&el, "duck-attack-ms").unwrap_or(25.0),
                duck_release_ms: get_attr_f32(&el, "duck-release-ms").unwrap_or(250.0),
                animations: parse_animations(&el)?,
            });
        }
    }

    let mut layers = parse_children_layers(&root_elem, base_dir, depth, vars, false)?;
    for a_elem in root_elem.children().filter_map(ElementRef::wrap) {
        if matches!(a_elem.value().name(), "animate" | "animation")
            && let Some(target) = get_attr_str(&a_elem, "target")
        {
            attach_layer_animation(&mut layers, &target, &parse_animation_elem(&a_elem)?);
        }
    }

    Ok(Scene {
        schema_version,
        canvas,
        world: None,
        profiles,
        fonts,
        audio,
        audio_mastering: None,
        layers,
    })
}

fn missing_root_hint(src: &str) -> String {
    let tags = crate::source_map::scan_tags(src);
    let map = crate::source_map::SourceMap::new(src);
    if let Some(first) = tags.iter().find(|t| !t.closing && !t.name.is_empty()) {
        return format!(" (first tag <{}> at {})", first.name, map.loc(first.start));
    }
    match src.find(|c: char| !c.is_whitespace()) {
        Some(off) => format!(" (content starts at {})", map.loc(off)),
        None => " (the file is empty)".to_string(),
    }
}

fn first_include_without_src(src: &str) -> Option<String> {
    let tags = crate::source_map::scan_tags(src);
    let map = crate::source_map::SourceMap::new(src);
    tags.iter()
        .find(|t| !t.closing && t.name == "include" && t.attr("src").is_none())
        .map(|t| map.loc(t.start))
}
