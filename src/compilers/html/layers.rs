use anyhow::{Context, Result};
use scraper::ElementRef;
use std::collections::HashMap;
use std::path::Path;

use super::animations::parse_animations;
use super::attrs::{
    attr_bool, attr_f32, attr_flag, attr_str, get_attr_f32, get_attr_str, parse_align, parse_anchor,
    parse_dash_array, parse_easing_attr, parse_fit, parse_font_weight, parse_gradient_from_str,
    parse_inline_text_spans, parse_px_f32, parse_shadow_shorthand, resolve_border_style,
    resolve_box_sides, resolve_color_and_gradient,
};
use super::svg_split::try_parse_animated_svg_layers;
use super::{MAX_INCLUDE_DEPTH, parse_html_scene_internal};
use crate::schema::*;

const IGNORED_CHILD_TAGS: &[&str] = &[
    "profile", "profiles", "font", "fonts", "audio", "audio-tracks", "script", "style", "animate",
    "animation",
];

pub(super) fn parse_children_layers(
    parent: &ElementRef,
    base_dir: Option<&Path>,
    depth: usize,
    parent_vars: &HashMap<String, String>,
    is_inside_container: bool,
) -> Result<Vec<Layer>> {
    let mut layers = Vec::new();
    for el in parent.children().filter_map(ElementRef::wrap) {
        let tag = el.value().name();
        if IGNORED_CHILD_TAGS.contains(&tag) {
            continue;
        }
        if tag == "include" {
            let src = get_attr_str(&el, "src")
                .ok_or_else(|| anyhow::anyhow!("HTML: <include> is missing a `src` attribute"))?;
            if depth >= MAX_INCLUDE_DEPTH {
                anyhow::bail!("Max include depth ({MAX_INCLUDE_DEPTH}) exceeded while including '{src}'");
            }
            let base = base_dir.ok_or_else(|| {
                anyhow::anyhow!("HTML: <include src=\"{src}\"> is not allowed without a base directory")
            })?;
            let rel = Path::new(&src);
            if rel.is_absolute()
                || rel.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir
                            | std::path::Component::RootDir
                            | std::path::Component::Prefix(_)
                    )
                })
            {
                anyhow::bail!("HTML: <include src=\"{src}\"> must be a relative path within the scene directory");
            }
            let inc_path = base.join(rel);
            let inc_content = std::fs::read_to_string(&inc_path)
                .with_context(|| format!("Failed to read <include src=\"{src}\"> ({inc_path:?})"))?;

            let mut child_vars = parent_vars.clone();
            for (k, v) in el.value().attrs() {
                if k != "src" {
                    child_vars.insert(k.to_string(), v.to_string());
                }
            }

            let inc_scene = parse_html_scene_internal(&inc_content, inc_path.parent(), depth + 1, &child_vars)
                .with_context(|| format!("in <include src=\"{src}\">"))?;
            let inc_pos = get_attr_str(&el, "position");
            let inc_has_xy = attr_flag(&el, &["x", "y"]);
            for mut layer in inc_scene.layers {
                if is_inside_container {
                    match inc_pos.as_deref() {
                        Some("absolute") => layer.position = PositionSpec::Absolute,
                        Some("relative") => layer.position = PositionSpec::Relative,
                        _ if inc_has_xy => layer.position = PositionSpec::Absolute,
                        _ => {}
                    }
                }
                layers.push(layer);
            }
            continue;
        }
        if tag == "svg"
            && let Some(svg_layers) =
                try_parse_animated_svg_layers(&el, base_dir, depth, parent_vars, is_inside_container)?
        {
            layers.extend(svg_layers);
            continue;
        }
        if let Some(layer) = parse_layer_element(&el, base_dir, depth, parent_vars, is_inside_container)? {
            layers.push(layer);
        }
    }
    Ok(layers)
}

/// Parse common layer metadata onto a template `Layer` (caller replaces `kind` and `animations`).
pub(super) fn parse_common_layer(
    elem: &ElementRef,
    base_dir: Option<&Path>,
    depth: usize,
    vars: &HashMap<String, String>,
    is_inside_container: bool,
) -> Result<Layer> {
    let (margin_top, margin_right, margin_bottom, margin_left) = resolve_box_sides(elem, "margin");
    let mut layer = Layer::with_kind(LayerKind::Rect {
        x: 0.0, y: 0.0, width: 0.0, height: 0.0, radius: 0.0, color: String::new(),
        gradient: None, border_color: None, border_width: 0.0, path_progress: 1.0,
        stroke_dashoffset: None, opacity: 1.0, scale: 1.0, rotation: 0.0,
    });
    layer.name = attr_str(elem, &["name", "id"]);
    layer.start_sec = attr_f32(elem, &["start", "start-sec"]).unwrap_or(0.0);
    layer.end_sec = attr_f32(elem, &["end", "end-sec"]);
    layer.duration_secs = attr_f32(elem, &["duration", "duration-secs"]);
    layer.overlap_secs = attr_f32(elem, &["overlap", "overlap-secs"]).unwrap_or(0.0);
    layer.position = match get_attr_str(elem, "position").as_deref() {
        Some("relative") => PositionSpec::Relative,
        Some("absolute") => PositionSpec::Absolute,
        _ if is_inside_container => PositionSpec::Relative,
        _ => PositionSpec::Absolute,
    };
    layer.flex_grow = get_attr_f32(elem, "flex-grow");
    layer.margin = get_attr_f32(elem, "margin");
    layer.margin_top = margin_top;
    layer.margin_right = margin_right;
    layer.margin_bottom = margin_bottom;
    layer.margin_left = margin_left;
    layer.blend_mode = match get_attr_str(elem, "blend-mode").map(|s| s.replace('-', "_")).as_deref() {
        Some("multiply") => BlendModeSpec::Multiply,
        Some("screen") => BlendModeSpec::Screen,
        Some("overlay") => BlendModeSpec::Overlay,
        Some("darken") => BlendModeSpec::Darken,
        Some("lighten") => BlendModeSpec::Lighten,
        Some("color_dodge") => BlendModeSpec::ColorDodge,
        Some("color_burn") => BlendModeSpec::ColorBurn,
        Some("hard_light") => BlendModeSpec::HardLight,
        Some("soft_light") => BlendModeSpec::SoftLight,
        Some("difference") => BlendModeSpec::Difference,
        Some("exclusion") => BlendModeSpec::Exclusion,
        _ => BlendModeSpec::Normal,
    };
    layer.blur = get_attr_f32(elem, "blur").unwrap_or(0.0);
    layer.motion_blur = attr_f32(elem, &["motion-blur", "motion_blur"]).unwrap_or(0.0).max(0.0);
    layer.shadow = if let Some(color) = get_attr_str(elem, "shadow-color") {
        Some(ShadowSpec {
            color,
            blur: get_attr_f32(elem, "shadow-blur").unwrap_or(4.0),
            offset_x: get_attr_f32(elem, "shadow-x").unwrap_or(0.0),
            offset_y: get_attr_f32(elem, "shadow-y").unwrap_or(0.0),
        })
    } else {
        attr_str(elem, &["shadow", "box-shadow"]).and_then(|s| parse_shadow_shorthand(&s))
    };
    layer.anchor = parse_anchor(get_attr_str(elem, "anchor").as_deref());
    layer.scale_x = attr_f32(elem, &["scale-x", "scale_x"]).unwrap_or(1.0);
    layer.scale_y = attr_f32(elem, &["scale-y", "scale_y"]).unwrap_or(1.0);
    layer.pivot_x = attr_f32(elem, &["pivot-x", "pivot_x"]).unwrap_or(0.5);
    layer.pivot_y = attr_f32(elem, &["pivot-y", "pivot_y"]).unwrap_or(0.5);
    layer.skew_x = attr_f32(elem, &["skew-x", "skew_x"]).unwrap_or(0.0);
    layer.skew_y = attr_f32(elem, &["skew-y", "skew_y"]).unwrap_or(0.0);
    layer.rotate_x = attr_f32(elem, &["rotate-x", "rotate_x"]).unwrap_or(0.0);
    layer.rotate_y = attr_f32(elem, &["rotate-y", "rotate_y"]).unwrap_or(0.0);
    layer.perspective = get_attr_f32(elem, "perspective").unwrap_or(0.0);
    layer.backface_visible = !matches!(
        attr_str(elem, &["backface-visible", "backface_visible"]).as_deref(),
        Some("false" | "0" | "hidden")
    );
    layer.z_index = attr_f32(elem, &["z-index", "z_index", "z"]).unwrap_or(0.0);
    layer.grain = get_attr_f32(elem, "grain").unwrap_or(0.0);
    layer.grain_mode = match attr_str(elem, &["grain-mode", "grain_mode"])
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("fine") => GrainMode::Fine,
        _ => GrainMode::Film,
    };
    layer.vignette = get_attr_f32(elem, "vignette").unwrap_or(0.0);
    layer.halftone = get_attr_f32(elem, "halftone").unwrap_or(0.0);
    layer.wave_warp = parse_wave_warp(elem);
    layer.echo = attr_f32(elem, &["echo-count", "echo_count"]).map(|cnt| EchoSpec {
        count: cnt.max(0.0) as u32,
        step_sec: attr_f32(elem, &["echo-step", "echo_step"]).unwrap_or(0.03),
        decay: attr_f32(elem, &["echo-decay", "echo_decay"]).unwrap_or(0.65),
        tint_colors: attr_str(elem, &["echo-colors", "echo_colors"])
            .map(|s| s.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect())
            .unwrap_or_default(),
    });
    layer.track_matte = match attr_str(elem, &["track-matte", "track_matte"])
        .map(|s| s.replace('-', "_"))
        .as_deref()
    {
        Some("alpha") => TrackMatteMode::Alpha,
        Some("alpha_inverted") => TrackMatteMode::AlphaInverted,
        Some("luma") => TrackMatteMode::Luma,
        Some("luma_inverted") => TrackMatteMode::LumaInverted,
        _ => TrackMatteMode::None,
    };
    if let Some(m_el) = elem.children().filter_map(ElementRef::wrap).find(|c| c.value().name() == "matte")
        && let Some(first) = parse_children_layers(&m_el, base_dir, depth, vars, false)?.into_iter().next()
    {
        layer.matte_layer = Some(Box::new(first));
    }
    Ok(layer)
}

fn parse_wave_warp(elem: &ElementRef) -> Option<WaveWarpSpec> {
    let amplitude = get_attr_f32(elem, "wave-warp-amplitude")?;
    let wavelength = get_attr_f32(elem, "wave-warp-wavelength").unwrap_or(80.0);
    if wavelength <= 0.0 {
        return None;
    }
    let axis = match get_attr_str(elem, "wave-warp-axis").map(|s| s.replace('-', "_")).as_deref() {
        Some("y") => WaveAxisSpec::Y,
        Some("stretch_x") => WaveAxisSpec::StretchX,
        Some("stretch_y") => WaveAxisSpec::StretchY,
        _ => WaveAxisSpec::X,
    };
    Some(WaveWarpSpec {
        amplitude,
        wavelength,
        speed: get_attr_f32(elem, "wave-warp-speed").unwrap_or(0.0),
        phase: get_attr_f32(elem, "wave-warp-phase").unwrap_or(0.0),
        axis,
    })
}

fn parse_text_animator(elem: &ElementRef) -> Option<TextAnimatorSpec> {
    let mode = match get_attr_str(elem, "text-animator").as_deref()? {
        "word" => TextAnimatorModeSpec::Word,
        _ => TextAnimatorModeSpec::Char,
    };
    Some(TextAnimatorSpec {
        mode,
        start_sec: get_attr_f32(elem, "text-animator-start").unwrap_or(0.0),
        stagger_secs: get_attr_f32(elem, "text-animator-stagger").unwrap_or(0.05),
        duration_secs: get_attr_f32(elem, "text-animator-duration").unwrap_or(0.4),
        y_offset: get_attr_f32(elem, "text-animator-y-offset").unwrap_or(0.0),
        x_offset: get_attr_f32(elem, "text-animator-x-offset").unwrap_or(0.0),
        opacity_from: get_attr_f32(elem, "text-animator-opacity-from").unwrap_or(1.0),
        scale_from: get_attr_f32(elem, "text-animator-scale-from").unwrap_or(1.0),
        easing: parse_easing_attr(get_attr_str(elem, "text-animator-easing").as_deref()),
    })
}

fn attr_src_or_inline_svg(elem: &ElementRef) -> String {
    let src = get_attr_str(elem, "src").unwrap_or_default();
    if !src.is_empty() {
        return src;
    }
    let html = elem.html();
    if html.contains("xmlns=") {
        html
    } else {
        html.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1)
    }
}

fn apply_series_transitions(elem: &ElementRef, width: Option<f32>, height: Option<f32>, children: &mut [Layer]) {
    let Some(trans) = get_attr_str(elem, "transition") else { return };
    let trans_name = trans.trim().to_ascii_lowercase();
    let dur = attr_f32(elem, &["transition-duration", "transition_duration"]).unwrap_or(0.6).max(0.01);
    let (ref_w, ref_h) = (width.unwrap_or(1920.0), height.unwrap_or(1080.0));

    for child in children.iter_mut().skip(1) {
        if child.overlap_secs <= 0.0 {
            child.overlap_secs = dur;
        }
        match trans_name.as_str() {
            "fade" | "crossfade" => {
                if let LayerKind::Container { cascade_opacity, .. } = &mut child.kind {
                    *cascade_opacity = true;
                }
                child.animations.push(Animation::simple(AnimProperty::Opacity, 0.0, 1.0, 0.0, dur, Easing::EaseOut));
            }
            "pan-up" | "slide-up" => child.animations.push(Animation::simple(AnimProperty::Y, ref_h, 0.0, 0.0, dur, Easing::EaseInOut)),
            "pan-down" | "slide-down" => child.animations.push(Animation::simple(AnimProperty::Y, -ref_h, 0.0, 0.0, dur, Easing::EaseInOut)),
            "pan-left" | "slide-left" => child.animations.push(Animation::simple(AnimProperty::X, ref_w, 0.0, 0.0, dur, Easing::EaseInOut)),
            "pan-right" | "slide-right" => child.animations.push(Animation::simple(AnimProperty::X, -ref_w, 0.0, 0.0, dur, Easing::EaseInOut)),
            "iris" | "iris-wipe" | "circle-wipe" => {
                let max_r = (ref_w * 0.5).hypot(ref_h * 0.5) + 4.0;
                let mut matte = Layer::with_kind(LayerKind::Circle {
                    cx: ref_w * 0.5, cy: ref_h * 0.5, r: max_r,
                    color: "#FFFFFF".to_string(), gradient: None, border_color: None,
                    border_width: 0.0, path_progress: 1.0, stroke_dashoffset: None,
                    opacity: 1.0, scale: 1.0,
                });
                matte.position = PositionSpec::Absolute;
                matte.perspective = 1000.0;
                matte.animations.push(Animation::simple(AnimProperty::R, 0.0, max_r, 0.0, dur, Easing::EaseInOut));
                child.track_matte = TrackMatteMode::Alpha;
                child.matte_layer = Some(Box::new(matte));
            }
            _ => {}
        }
    }
}

fn parse_layer_element(
    elem: &ElementRef,
    base_dir: Option<&Path>,
    depth: usize,
    vars: &HashMap<String, String>,
    is_inside_container: bool,
) -> Result<Option<Layer>> {
    let tag = elem.value().name();
    let mut layer = parse_common_layer(elem, base_dir, depth, vars, is_inside_container)?;
    let animations = parse_animations(elem)?;
    let x = get_attr_f32(elem, "x").unwrap_or(0.0);
    let y = get_attr_f32(elem, "y").unwrap_or(0.0);
    let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
    let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);
    let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);

    let kind = match tag {
        "rect" | "div" if tag == "rect" || get_attr_str(elem, "type").as_deref() == Some("rect") => {
            let (raw_color, gradient) = resolve_color_and_gradient(elem, &["color", "background", "fill"]);
            let (border_color, border_width) = resolve_border_style(elem, false);
            let color = raw_color.unwrap_or_else(|| {
                if gradient.is_some() { "#000000" }
                else if border_color.is_some() || border_width > 0.0 { "#00000000" }
                else { "#FFFFFF" }
                .to_string()
            });
            LayerKind::Rect {
                x, y,
                width: attr_f32(elem, &["width", "w"]).unwrap_or(100.0),
                height: attr_f32(elem, &["height", "h"]).unwrap_or(100.0),
                radius: attr_f32(elem, &["radius", "border-radius"]).unwrap_or(0.0),
                color, gradient, border_color, border_width,
                path_progress: get_attr_f32(elem, "path-progress").unwrap_or(1.0),
                stroke_dashoffset: get_attr_f32(elem, "stroke-dashoffset"),
                opacity, scale, rotation,
            }
        }
        "circle" => {
            let (raw_color, gradient) = resolve_color_and_gradient(elem, &["color", "fill", "background"]);
            let (border_color, border_width) = resolve_border_style(elem, true);
            let color = raw_color.unwrap_or_else(|| {
                if gradient.is_none() && (border_color.is_some() || border_width > 0.0) { "#00000000" }
                else { "#FFFFFF" }
                .to_string()
            });
            LayerKind::Circle {
                cx: attr_f32(elem, &["cx", "x"]).unwrap_or(0.0),
                cy: attr_f32(elem, &["cy", "y"]).unwrap_or(0.0),
                r: attr_f32(elem, &["r", "radius"]).unwrap_or(50.0),
                color, gradient, border_color, border_width,
                path_progress: get_attr_f32(elem, "path-progress").unwrap_or(1.0),
                stroke_dashoffset: get_attr_f32(elem, "stroke-dashoffset"),
                opacity, scale,
            }
        }
        "text" | "p" | "span" | "h1" | "h2" | "h3" => {
            let (content, spans) = parse_inline_text_spans(elem);
            let outline = (get_attr_str(elem, "outline-color").is_some()
                || get_attr_f32(elem, "outline-width").is_some())
            .then(|| TextOutlineSpec {
                color: get_attr_str(elem, "outline-color").unwrap_or_else(|| "#000000".to_string()),
                width: get_attr_f32(elem, "outline-width").unwrap_or(2.0),
            });
            let dynamic = match get_attr_str(elem, "dynamic").as_deref() {
                Some("typewriter") => Some(DynamicTextSpec::Typewriter {
                    text: content.clone(),
                    start_sec: get_attr_f32(elem, "dynamic-start"),
                    end_sec: get_attr_f32(elem, "dynamic-end"),
                    cursor: get_attr_str(elem, "cursor"),
                }),
                Some("counter") => Some(DynamicTextSpec::Counter {
                    from: get_attr_f32(elem, "from").unwrap_or(0.0),
                    to: get_attr_f32(elem, "to").unwrap_or(100.0),
                    decimals: get_attr_f32(elem, "decimals").unwrap_or(0.0) as usize,
                    prefix: get_attr_str(elem, "prefix").unwrap_or_default(),
                    suffix: get_attr_str(elem, "suffix").unwrap_or_default(),
                    start_sec: get_attr_f32(elem, "dynamic-start"),
                    end_sec: get_attr_f32(elem, "dynamic-end"),
                    easing: parse_easing_attr(get_attr_str(elem, "easing").as_deref()),
                }),
                Some("timecode") => Some(DynamicTextSpec::Timecode {
                    format: get_attr_str(elem, "format").unwrap_or_else(|| "mm:ss".to_string()),
                    offset_sec: get_attr_f32(elem, "offset").unwrap_or(0.0),
                }),
                _ => None,
            };
            LayerKind::Text {
                x, y, content, dynamic, spans,
                font_size: attr_f32(elem, &["font-size", "size"]).unwrap_or(48.0),
                line_height: get_attr_f32(elem, "line-height"),
                letter_spacing: get_attr_f32(elem, "letter-spacing").unwrap_or(0.0),
                font_family: attr_str(elem, &["font-family", "font"]),
                font_weight: parse_font_weight(get_attr_str(elem, "font-weight").as_deref()),
                text_align: match attr_str(elem, &["text-align", "align"]).as_deref() {
                    Some("center") => TextAlignSpec::Center,
                    Some("right") => TextAlignSpec::Right,
                    Some("start") => TextAlignSpec::Start,
                    Some("end") => TextAlignSpec::End,
                    _ => TextAlignSpec::Left,
                },
                direction: match get_attr_str(elem, "direction").as_deref() {
                    Some("ltr") => TextDirectionSpec::Ltr,
                    Some("rtl") => TextDirectionSpec::Rtl,
                    _ => TextDirectionSpec::Auto,
                },
                color: attr_str(elem, &["color", "fill"]).unwrap_or_else(|| "#FFFFFF".to_string()),
                gradient: get_attr_str(elem, "gradient").and_then(|g| parse_gradient_from_str(&g)),
                outline,
                opacity,
                max_width: attr_f32(elem, &["max-width", "width"]),
                scale,
                text_animator: parse_text_animator(elem),
            }
        }
        "image" | "img" => LayerKind::Image {
            x, y,
            width: get_attr_f32(elem, "width"),
            height: get_attr_f32(elem, "height"),
            src: attr_src_or_inline_svg(elem),
            fit: parse_fit(get_attr_str(elem, "fit").as_deref()),
            opacity, rotation, scale,
        },
        "svg" => LayerKind::Svg {
            x, y,
            width: get_attr_f32(elem, "width"),
            height: get_attr_f32(elem, "height"),
            src: attr_src_or_inline_svg(elem),
            path_progress: get_attr_f32(elem, "path-progress").unwrap_or(1.0),
            stroke_dashoffset: get_attr_f32(elem, "stroke-dashoffset"),
            stroke_dasharray: parse_dash_array(get_attr_str(elem, "stroke-dasharray").as_deref()),
            opacity, rotation, scale,
        },
        "video" => LayerKind::Video {
            x, y,
            width: get_attr_f32(elem, "width"),
            height: get_attr_f32(elem, "height"),
            src: get_attr_str(elem, "src").unwrap_or_default(),
            fit: parse_fit(get_attr_str(elem, "fit").as_deref()),
            trim_start_sec: get_attr_f32(elem, "trim-start").unwrap_or(0.0),
            trim_end_sec: get_attr_f32(elem, "trim-end"),
            playback_rate: get_attr_f32(elem, "playback-rate").unwrap_or(1.0),
            loop_video: attr_bool(elem, &["loop", "loop-video"]),
            focal_x: attr_f32(elem, &["focal-x", "focal_x"]).unwrap_or(0.5),
            focal_y: attr_f32(elem, &["focal-y", "focal_y"]).unwrap_or(0.5),
            luma_key: attr_f32(elem, &["luma-key", "luma_key"]),
            volume: get_attr_f32(elem, "volume").unwrap_or(1.0),
            muted: attr_bool(elem, &["muted"]),
            opacity, rotation, scale,
        },
        "three" => LayerKind::Three {
            x, y,
            width: get_attr_f32(elem, "width"),
            height: get_attr_f32(elem, "height"),
            src: get_attr_str(elem, "src").unwrap_or_default(),
            alpha: attr_bool(elem, &["alpha"]),
            workers: get_attr_f32(elem, "workers").map(|v| v.round().max(1.0) as u32),
            fit: parse_fit(get_attr_str(elem, "fit").as_deref()),
            focal_x: attr_f32(elem, &["focal-x", "focal_x"]).unwrap_or(0.5),
            focal_y: attr_f32(elem, &["focal-y", "focal_y"]).unwrap_or(0.5),
            opacity, rotation, scale,
        },
        "waveform" => LayerKind::Waveform {
            x, y,
            width: get_attr_f32(elem, "width").unwrap_or(200.0),
            height: get_attr_f32(elem, "height").unwrap_or(60.0),
            bars: get_attr_f32(elem, "bars").unwrap_or(24.0) as usize,
            bar_gap: get_attr_f32(elem, "bar-gap").unwrap_or(4.0),
            color: get_attr_str(elem, "color").unwrap_or_else(|| "#FFFFFF".to_string()),
            seed: get_attr_f32(elem, "seed").unwrap_or(42.0) as u64,
            speed: get_attr_f32(elem, "speed").unwrap_or(1.0),
            audio_src: attr_str(elem, &["audio-src", "src"]),
            audio_offset_sec: get_attr_f32(elem, "audio-offset-sec").unwrap_or(0.0),
            sensitivity: get_attr_f32(elem, "sensitivity").unwrap_or(1.0),
            opacity, rotation, scale,
        },
        "lottie" => LayerKind::Lottie {
            x, y,
            width: get_attr_f32(elem, "width"),
            height: get_attr_f32(elem, "height"),
            src: attr_src_or_inline_svg(elem),
            loop_animation: attr_bool(elem, &["loop", "loop-animation", "loop_animation"]),
            speed: get_attr_f32(elem, "speed").unwrap_or(1.0),
            progress: get_attr_f32(elem, "progress"),
            color_overrides: attr_str(elem, &["color-overrides", "color_overrides"])
                .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok()),
            opacity, rotation, scale,
        },
        "particles" => LayerKind::Particles {
            x, y,
            width: attr_f32(elem, &["width", "w"]).unwrap_or(400.0),
            height: attr_f32(elem, &["height", "h"]).unwrap_or(400.0),
            count: get_attr_f32(elem, "count").unwrap_or(40.0).max(0.0) as usize,
            seed: get_attr_f32(elem, "seed").unwrap_or(42.0).max(0.0) as u64,
            speed: get_attr_f32(elem, "speed").unwrap_or(1.0),
            gravity: get_attr_f32(elem, "gravity").unwrap_or(120.0),
            spread: get_attr_f32(elem, "spread").unwrap_or(360.0),
            angle: get_attr_f32(elem, "angle").unwrap_or(-90.0),
            size: get_attr_f32(elem, "size").unwrap_or(8.0),
            color: get_attr_str(elem, "color").unwrap_or_else(|| "#FFFFFF".to_string()),
            colors: get_attr_str(elem, "colors")
                .map(|s| s.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty()).map(str::to_string).collect())
                .unwrap_or_default(),
            shape: match get_attr_str(elem, "shape").as_deref() {
                Some("rect") => ParticleShapeSpec::Rect,
                Some("confetti") => ParticleShapeSpec::Confetti,
                _ => ParticleShapeSpec::Circle,
            },
            opacity, rotation, scale,
        },
        "container" | "div" | "section" => {
            let (width, height) = (get_attr_f32(elem, "width"), get_attr_f32(elem, "height"));
            let (background, gradient) = resolve_color_and_gradient(elem, &["background", "bg", "color", "fill"]);
            let (border_color, border_width) = resolve_border_style(elem, false);
            let timeline = match get_attr_str(elem, "timeline").as_deref() {
                Some("local" | "parallel") => TimelineMode::Local,
                Some("series") => TimelineMode::Series,
                _ => TimelineMode::Global,
            };
            let gap_vals: Vec<f32> = get_attr_str(elem, "gap")
                .map(|g| g.split_whitespace().filter_map(parse_px_f32).collect())
                .unwrap_or_default();
            let (padding_top, padding_right, padding_bottom, padding_left) = resolve_box_sides(elem, "padding");
            let layout = LayoutSpec {
                direction: match attr_str(elem, &["layout", "flex-direction", "direction"]).as_deref() {
                    Some("row") => FlexDirectionSpec::Row,
                    _ => FlexDirectionSpec::Column,
                },
                flex_wrap: get_attr_str(elem, "flex-wrap").as_deref() == Some("wrap")
                    || get_attr_str(elem, "wrap").is_some_and(|w| matches!(w.as_str(), "true" | "wrap" | "1")),
                justify_content: parse_align(attr_str(elem, &["justify-content", "justify"]).as_deref()),
                align_items: parse_align(attr_str(elem, &["align-items", "align"]).as_deref()),
                gap: gap_vals.first().copied().unwrap_or(0.0),
                row_gap: get_attr_f32(elem, "row-gap").or_else(|| (gap_vals.len() >= 2).then(|| gap_vals[0])),
                column_gap: get_attr_f32(elem, "column-gap").or_else(|| (gap_vals.len() >= 2).then(|| gap_vals[1])),
                padding: get_attr_f32(elem, "padding").unwrap_or(0.0),
                padding_top, padding_right, padding_bottom, padding_left,
            };

            let mut children = parse_children_layers(elem, base_dir, depth, vars, true)?;
            if timeline == TimelineMode::Series {
                apply_series_transitions(elem, width, height, &mut children);
            }

            LayerKind::Container {
                x, y, width, height, layout, background, gradient, border_color, border_width,
                radius: attr_f32(elem, &["radius", "border-radius"]).unwrap_or(0.0),
                opacity, rotation, scale,
                clip: attr_bool(elem, &["clip"])
                    || get_attr_str(elem, "overflow").as_deref() == Some("hidden"),
                clip_feather: get_attr_f32(elem, "clip-feather").unwrap_or(0.0),
                cascade_opacity: attr_bool(elem, &["cascade-opacity", "cascade_opacity"]),
                timeline,
                stagger_secs: attr_f32(elem, &["stagger", "stagger-secs"]).unwrap_or(0.0),
                children,
            }
        }
        "scene3d" => LayerKind::Scene3d {
            x, y,
            width: get_attr_f32(elem, "width").unwrap_or(640.0),
            height: get_attr_f32(elem, "height").unwrap_or(360.0),
            src: get_attr_str(elem, "src").unwrap_or_default(),
            opacity, scale,
            transparent: !matches!(get_attr_str(elem, "transparent").as_deref(), Some("false")),
            engine: get_attr_str(elem, "engine").unwrap_or_else(|| "fast".to_string()),
            spp: get_attr_f32(elem, "spp").map(|v| v.max(1.0) as u32).unwrap_or(16),
            taa_frames: get_attr_f32(elem, "taa-frames").map(|v| v.max(1.0) as u32).unwrap_or(1),
            tonemap: get_attr_str(elem, "tonemap").unwrap_or_else(|| "agx_punchy".to_string()),
            exposure_ev: get_attr_f32(elem, "exposure-ev").unwrap_or(0.0),
            env: get_attr_str(elem, "env").unwrap_or_else(|| "studio_3point".to_string()),
            camera_az: get_attr_f32(elem, "camera-az").unwrap_or(32.0),
            camera_el: get_attr_f32(elem, "camera-el").unwrap_or(22.0),
            camera_fill: get_attr_f32(elem, "camera-fill").unwrap_or(0.72),
            frame_scene: !matches!(get_attr_str(elem, "frame-scene").as_deref(), Some("false")),
            strict: !matches!(get_attr_str(elem, "strict").as_deref(), Some("false")),
        },
        #[cfg(feature = "exp-3d")]
        "mesh3d" => LayerKind::Mesh3d {
            x, y,
            width: get_attr_f32(elem, "width").unwrap_or(200.0),
            height: get_attr_f32(elem, "height").unwrap_or(200.0),
            primitive: match get_attr_str(elem, "primitive").as_deref() {
                Some("sphere") => Mesh3dPrimitive::Sphere,
                Some("pyramid") => Mesh3dPrimitive::Pyramid,
                Some("torus") => Mesh3dPrimitive::Torus,
                _ => Mesh3dPrimitive::Cube,
            },
            src: get_attr_str(elem, "src"),
            texture: get_attr_str(elem, "texture"),
            opacity, scale,
            rotate_x: get_attr_f32(elem, "rotate-x").unwrap_or(0.0),
            rotate_y: get_attr_f32(elem, "rotate-y").unwrap_or(0.0),
            rotate_z: get_attr_f32(elem, "rotate-z").unwrap_or(0.0),
            fov: get_attr_f32(elem, "fov").unwrap_or(45.0),
            color: get_attr_str(elem, "color").unwrap_or_else(|| "#38BDF8".to_string()),
            light_dir: attr_str(elem, &["light-dir", "light_dir"]).and_then(|s| {
                let p: Vec<f32> = s.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|t| t.parse().ok()).collect();
                (p.len() == 3).then(|| [p[0], p[1], p[2]])
            }),
            wireframe: get_attr_str(elem, "wireframe").is_some_and(|s| s.trim().eq_ignore_ascii_case("true")),
            cel_blend: attr_f32(elem, &["cel-blend", "cel_blend"]).unwrap_or(0.0),
            ink_outline: attr_bool(elem, &["ink-outline", "ink_outline"]),
            ink_threshold: get_attr_f32(elem, "ink-threshold").unwrap_or(0.018),
            ink_color: get_attr_str(elem, "ink-color").unwrap_or_else(|| "#080A14".to_string()),
            bloom: attr_bool(elem, &["bloom"]),
            bloom_threshold: get_attr_f32(elem, "bloom-threshold").unwrap_or(0.72),
            bloom_strength: get_attr_f32(elem, "bloom-strength").unwrap_or(0.55),
        },
        _ => return Ok(None),
    };

    layer.kind = kind;
    layer.animations = animations;
    Ok(Some(layer))
}
