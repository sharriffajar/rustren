//! HTML -> CompiledScene compiler.
//!
//! Mengonversi file HTML deklaratif menjadi `CompiledScene::Static(Scene)`.
//! Mendukung tag:
//! - `<scene>`: atribut `width`, `height`, `fps`, `duration`, `background`, `schema-version`
//! - `<profiles>`: tag anak `<profile name="...">`
//! - `<fonts>`: tag anak `<font src="...">`
//! - `<audio-tracks>`: tag anak `<audio src="..." start="0" volume="1" ...>`
//! - `<rect>`: layer rect (x, y, width, height, radius, color, border-color, border-width, opacity, scale, rotation)
//! - `<circle>`: layer circle (cx, cy, r, color, border-color, border-width, opacity, scale)
//! - `<text>`: layer text (x, y, content atau text body, font-size, line-height, letter-spacing, font-family, font-weight, text-align, direction, color, opacity, scale)
//! - `<image>`: layer image (x, y, width, height, src, fit, opacity, rotation, scale)
//! - `<svg>`: layer svg (x, y, width, height, src, path-progress, stroke-dashoffset, opacity, rotation)
//! - `<video>`: layer video (x, y, width, height, src, fit, trim-start, trim-end, playback-rate, loop, focal-x, focal-y, luma-key, volume, muted, opacity, scale)
//! - `<waveform>`: layer waveform (x, y, width, height, bars, bar-gap, color, seed, speed, opacity, scale)
//! - `<lottie>`: layer lottie (x, y, width, height, src, loop, speed, opacity, scale)
//! - `<container>`: layer container (x, y, width, height, layout direction, justify-content, align-items, gap, padding, background, timeline, children)
//! - `<animate>` / `<animation>`: child tags di dalam layer untuk menganimasikan properti

use anyhow::{Context, Result};
use scraper::{ElementRef, Html, Selector};
use std::collections::HashMap;
use std::path::Path;

use super::Compiler;
use crate::ir::CompiledScene;
use crate::schema::*;


mod animations;
mod attrs;
mod layers;
mod svg_split;
#[cfg(test)]
mod tests;

use animations::{attach_layer_animation, parse_animation_elem, parse_animations};
use attrs::{get_attr_f32, get_attr_str};
use layers::parse_children_layers;

pub struct HtmlCompiler;

const MAX_INCLUDE_DEPTH: usize = 8;

fn expand_self_closing_tags(input: &str) -> String {
    let bytes = input.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n + 128);
    let mut i = 0;

    while i < n {
        if bytes[i] == b'<' && i + 1 < n && bytes[i + 1] != b'/' && bytes[i + 1] != b'!' {
            let tag_start = i + 1;
            let mut j = tag_start;
            while j < n
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'_')
            {
                j += 1;
            }
            if j > tag_start {
                let tag_name = &input[tag_start..j];
                let is_custom_tag = matches!(
                    tag_name,
                    "rect"
                        | "circle"
                        | "text"
                        | "image"
                        | "svg"
                        | "mesh3d"
                        | "waveform"
                        | "lottie"
                        | "video"
                        | "particles"
                        | "container"
                        | "div"
                        | "section"
                        | "p"
                        | "span"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "img"
                        | "animate"
                        | "animation"
                        | "include"
                        | "matte"
                        | "profile"
                        | "font"
                        | "audio"
                        | "path"
                        | "line"
                        | "polygon"
                        | "polyline"
                        | "ellipse"
                        | "g"
                );

                if is_custom_tag {
                    let mut in_quote: Option<u8> = None;
                    let mut k = j;
                    while k < n {
                        let b = bytes[k];
                        if let Some(q) = in_quote {
                            if b == q {
                                in_quote = None;
                            }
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
        if let Some(end) = after_open.find("}}") {
            let expr = after_open[..end].trim();
            if let Some((key, default_val)) = expr.split_once('|') {
                let key = key.trim();
                let val = vars
                    .get(key)
                    .map(|s| s.as_str())
                    .unwrap_or(default_val.trim());
                result.push_str(val);
            } else if let Some(val) = vars.get(expr) {
                result.push_str(val);
            } else {
                // Keep unresolved placeholder as-is
                result.push_str("{{");
                result.push_str(&after_open[..end]);
                result.push_str("}}");
            }
            rest = &after_open[end + 2..];
        } else {
            result.push_str("{{");
            rest = after_open;
        }
    }
    result.push_str(rest);
    result
}

impl Compiler for HtmlCompiler {
    fn compile(&self, path: &Path) -> Result<CompiledScene> {
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read HTML file: {:?}", path))?;

        let scene = parse_html_scene_with_base(&content, path.parent())?;
        Ok(CompiledScene::Static(scene))
    }

    fn format_name(&self) -> &'static str {
        "html"
    }
}

/// Parse an HTML scene that has no on-disk base directory. Used by tests and
/// the example snippets; CLI/compiler paths always know their base dir and call
/// [`parse_html_scene_with_base`] instead.
#[allow(dead_code)]
pub fn parse_html_scene(html_content: &str) -> Result<Scene> {
    parse_html_scene_with_base(html_content, None)
}

pub fn parse_html_scene_with_base(html_content: &str, base_dir: Option<&Path>) -> Result<Scene> {
    // `data-composition-variables` declares defaults for `{{name}}` placeholders.
    // Studio applies user overrides before parsing; the plain CLI compiles with
    // the declared defaults so the same file validates and renders everywhere.
    let with_defaults = apply_composition_defaults(html_content);
    let content = with_defaults.as_deref().unwrap_or(html_content);
    parse_html_scene_internal(content, base_dir, 0, &HashMap::new())
}

/// Substitute `data-composition-variables` defaults into the source. Returns
/// `None` when the document declares no variables, so the input is untouched.
fn apply_composition_defaults(html_content: &str) -> Option<String> {
    let document = Html::parse_document(html_content);
    let sel = Selector::parse("html[data-composition-variables]").ok()?;
    let attr = document
        .select(&sel)
        .next()
        .and_then(|el| el.value().attr("data-composition-variables"))?;
    let vars_json: Vec<serde_json::Value> = serde_json::from_str(attr).ok()?;
    let mut vars = HashMap::new();
    for dv in &vars_json {
        let Some(id) = dv.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(default) = dv.get("default") else {
            continue;
        };
        let value = match default {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            other => other.to_string(),
        };
        vars.insert(id.to_string(), value);
    }
    if vars.is_empty() {
        return None;
    }
    Some(substitute_variables(html_content, &vars))
}

fn parse_html_scene_internal(
    html_content: &str,
    base_dir: Option<&Path>,
    depth: usize,
    vars: &HashMap<String, String>,
) -> Result<Scene> {
    // Fail on malformed `<include>` tags before building the DOM, so the error
    // can point at the offending tag in the original source.
    if let Some(loc) = first_include_without_src(html_content) {
        anyhow::bail!(
            "HTML: {loc}: <include> is missing a `src` attribute (write <include src=\"file.html\"/>)"
        );
    }
    let resolved_content = if vars.is_empty() {
        html_content.to_string()
    } else {
        substitute_variables(html_content, vars)
    };
    let expanded_content = expand_self_closing_tags(&resolved_content);
    let document = Html::parse_document(&expanded_content);

    // Cari tag <scene> utama, jika tidak ada, coba cari di <component>, <body> atau root
    let scene_sel = Selector::parse("scene").unwrap();
    let comp_sel = Selector::parse("component").unwrap();
    let body_sel = Selector::parse("body").unwrap();

    let root_elem = document
        .select(&scene_sel)
        .next()
        .or_else(|| document.select(&comp_sel).next())
        .or_else(|| document.select(&body_sel).next())
        .ok_or_else(|| {
            let hint = missing_root_hint(&resolved_content);
            anyhow::anyhow!(
                "HTML: missing <scene>, <component>, or <body> root tag{}",
                hint
            )
        })?;

    // Reject any orphan <path> element that lacks an <svg> ancestor
    let path_sel = Selector::parse("path").unwrap();
    for path_elem in root_elem.select(&path_sel) {
        let has_svg_ancestor = path_elem
            .ancestors()
            .filter_map(ElementRef::wrap)
            .any(|anc| anc.value().name().eq_ignore_ascii_case("svg"));
        if !has_svg_ancestor {
            let parent_name = path_elem
                .parent()
                .and_then(ElementRef::wrap)
                .map(|p| p.value().name().to_string())
                .unwrap_or_else(|| "root".to_string());
            return Err(anyhow::anyhow!(
                "HTML: orphan <path> element inside <{parent_name}> is not allowed — <path> must be inside an <svg viewBox=\"...\"> element"
            ));
        }
    }

    // 1. Canvas
    let width = get_attr_f32(&root_elem, "width").unwrap_or(1280.0) as u32;
    let height = get_attr_f32(&root_elem, "height").unwrap_or(720.0) as u32;
    let fps = get_attr_f32(&root_elem, "fps").unwrap_or(30.0) as u32;
    let duration_secs = get_attr_f32(&root_elem, "duration")
        .or_else(|| get_attr_f32(&root_elem, "duration-secs"))
        .or_else(|| get_attr_f32(&root_elem, "duration_secs"))
        .unwrap_or(5.0);
    let background = get_attr_str(&root_elem, "background")
        .or_else(|| get_attr_str(&root_elem, "bg"))
        .unwrap_or_else(|| "#000000".to_string());

    let canvas = Canvas {
        width,
        height,
        fps,
        duration_secs,
        background,
    };

    let schema_version = get_attr_str(&root_elem, "schema-version")
        .or_else(|| get_attr_str(&root_elem, "version"))
        .unwrap_or_else(|| "1.1".to_string());

    // 2. Profiles
    let mut profiles = HashMap::new();
    let profile_sel = Selector::parse("profiles > profile, profile").unwrap();
    for prof_elem in root_elem.select(&profile_sel) {
        if let Some(name) =
            get_attr_str(&prof_elem, "name").or_else(|| get_attr_str(&prof_elem, "id"))
        {
            let p_width = get_attr_f32(&prof_elem, "width").map(|v| v as u32);
            let p_height = get_attr_f32(&prof_elem, "height").map(|v| v as u32);
            let p_fps = get_attr_f32(&prof_elem, "fps").map(|v| v as u32);
            let p_dur = get_attr_f32(&prof_elem, "duration")
                .or_else(|| get_attr_f32(&prof_elem, "duration-secs"));
            let p_bg = get_attr_str(&prof_elem, "background");
            profiles.insert(
                name,
                CompositionProfile {
                    width: p_width,
                    height: p_height,
                    fps: p_fps,
                    duration_secs: p_dur,
                    background: p_bg,
                },
            );
        }
    }

    // 3. Fonts
    let mut fonts = Vec::new();
    let font_sel = Selector::parse("fonts > font, font").unwrap();
    for font_elem in root_elem.select(&font_sel) {
        if let Some(src) = get_attr_str(&font_elem, "src") {
            fonts.push(src);
        }
    }

    // 4. Audio
    let mut audio = Vec::new();
    let audio_sel = Selector::parse("audio-tracks > audio, audio").unwrap();
    for a_elem in root_elem.select(&audio_sel) {
        if let Some(src) = get_attr_str(&a_elem, "src") {
            let start_sec = get_attr_f32(&a_elem, "start")
                .or_else(|| get_attr_f32(&a_elem, "start-sec"))
                .unwrap_or(0.0);
            let volume = get_attr_f32(&a_elem, "volume").unwrap_or(1.0);
            let trim_start_sec = get_attr_f32(&a_elem, "trim-start")
                .or_else(|| get_attr_f32(&a_elem, "trim-start-sec"));
            let trim_end_sec =
                get_attr_f32(&a_elem, "trim-end").or_else(|| get_attr_f32(&a_elem, "trim-end-sec"));
            let playback_rate = get_attr_f32(&a_elem, "playback-rate")
                .or_else(|| get_attr_f32(&a_elem, "speed"))
                .unwrap_or(1.0);
            let fade_in_secs = get_attr_f32(&a_elem, "fade-in")
                .or_else(|| get_attr_f32(&a_elem, "fade-in-secs"))
                .unwrap_or(0.0);
            let fade_out_secs = get_attr_f32(&a_elem, "fade-out")
                .or_else(|| get_attr_f32(&a_elem, "fade-out-secs"))
                .unwrap_or(0.0);

            let id = get_attr_str(&a_elem, "id");
            let duck_by = get_attr_str(&a_elem, "duck-by");
            let duck_db = get_attr_f32(&a_elem, "duck-db").unwrap_or(-10.0);
            let duck_attack_ms = get_attr_f32(&a_elem, "duck-attack-ms").unwrap_or(25.0);
            let duck_release_ms = get_attr_f32(&a_elem, "duck-release-ms").unwrap_or(250.0);
            let animations = parse_animations(&a_elem)?;

            audio.push(AudioTrack {
                id,
                src,
                start_sec,
                volume,
                trim_start_sec,
                trim_end_sec,
                playback_rate,
                fade_in_secs,
                fade_out_secs,
                duck_by,
                duck_db,
                duck_attack_ms,
                duck_release_ms,
                animations,
            });
        }
    }

    // 5. Layers (with <include> support) & scene-level targeted <animate target="id">
    let mut layers = parse_children_layers(&root_elem, base_dir, depth, vars, false)?;
    for child in root_elem.children() {
        let Some(a_elem) = ElementRef::wrap(child) else {
            continue;
        };
        if !matches!(a_elem.value().name(), "animate" | "animation") {
            continue;
        }
        if let Some(target) = get_attr_str(&a_elem, "target") {
            let anim = parse_animation_elem(&a_elem)?;
            attach_layer_animation(&mut layers, &target, &anim);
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

/// Build a short diagnostic suffix when no root tag is found: point at the
/// first meaningful tag (a likely layer) or at the first non-blank line.
fn missing_root_hint(src: &str) -> String {
    let tags = crate::source_map::scan_tags(src);
    let map = crate::source_map::SourceMap::new(src);

    if let Some(first_tag) = tags.iter().find(|t| !t.closing && !t.name.is_empty()) {
        return format!(
            " (first tag <{}> at {})",
            first_tag.name,
            map.loc(first_tag.start)
        );
    }

    match src.find(|c: char| !c.is_whitespace()) {
        Some(offset) => format!(" (content starts at {})", map.loc(offset)),
        None => " (the file is empty)".to_string(),
    }
}

/// Find the `line L, column C` of the first `<include>` tag that has no `src`.
///
/// This is checked on the raw source because `scraper` has already normalised
/// the tag by the time the layer walker sees it, losing the position.
fn first_include_without_src(src: &str) -> Option<String> {
    let tags = crate::source_map::scan_tags(src);
    let map = crate::source_map::SourceMap::new(src);
    tags.iter()
        .find(|t| !t.closing && t.name == "include" && t.attr("src").is_none())
        .map(|t| map.loc(t.start))
}

