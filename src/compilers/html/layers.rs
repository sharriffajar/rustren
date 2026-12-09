use anyhow::{Context, Result};
use scraper::ElementRef;
use std::collections::HashMap;
use std::path::Path;

use super::animations::parse_animations;
use super::attrs::{
    get_attr_f32, get_attr_str, parse_align, parse_anchor, parse_dash_array, parse_easing_attr,
    parse_fit, parse_font_weight, parse_gradient_from_str, parse_inline_text_spans, parse_px_f32,
    parse_shadow_shorthand, resolve_border_style, resolve_box_sides,
};
use super::svg_split::try_parse_animated_svg_layers;
use super::{parse_html_scene_internal, MAX_INCLUDE_DEPTH};
use crate::schema::*;

pub(super) fn parse_children_layers(
    parent: &ElementRef,
    base_dir: Option<&Path>,
    depth: usize,
    parent_vars: &HashMap<String, String>,
    is_inside_container: bool,
) -> Result<Vec<Layer>> {
    let mut layers = Vec::new();
    for child in parent.children() {
        if let Some(el) = ElementRef::wrap(child) {
            let tag = el.value().name();
            if tag == "profile"
                || tag == "profiles"
                || tag == "font"
                || tag == "fonts"
                || tag == "audio"
                || tag == "audio-tracks"
                || tag == "script"
                || tag == "style"
                || tag == "animate"
                || tag == "animation"
            {
                continue;
            }
            if tag == "include" {
                let src = get_attr_str(&el, "src").ok_or_else(|| {
                    anyhow::anyhow!("HTML: <include> is missing a `src` attribute")
                })?;
                if depth >= MAX_INCLUDE_DEPTH {
                    anyhow::bail!(
                        "Max include depth ({}) exceeded while including '{}'",
                        MAX_INCLUDE_DEPTH,
                        src
                    );
                }
                let inc_path = match base_dir {
                    Some(dir) => dir.join(&src),
                    None => Path::new(&src).to_path_buf(),
                };
                let inc_content = std::fs::read_to_string(&inc_path).with_context(|| {
                    format!("Failed to read <include src=\"{}\"> ({:?})", src, inc_path)
                })?;

                let mut child_vars = parent_vars.clone();
                for (k, v) in el.value().attrs() {
                    if k != "src" {
                        child_vars.insert(k.to_string(), v.to_string());
                    }
                }

                let inc_scene = parse_html_scene_internal(
                    &inc_content,
                    inc_path.parent(),
                    depth + 1,
                    &child_vars,
                )
                .with_context(|| format!("in <include src=\"{}\">", src))?;
                let inc_pos = get_attr_str(&el, "position");
                let inc_has_xy =
                    get_attr_str(&el, "x").is_some() || get_attr_str(&el, "y").is_some();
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
                && let Some(svg_layers) = try_parse_animated_svg_layers(
                    &el,
                    base_dir,
                    depth,
                    parent_vars,
                    is_inside_container,
                )?
            {
                layers.extend(svg_layers);
                continue;
            }
            if let Some(layer) =
                parse_layer_element(&el, base_dir, depth, parent_vars, is_inside_container)?
            {
                layers.push(layer);
            }
        }
    }
    Ok(layers)
}

#[derive(Clone)]
pub(super) struct CommonLayerMeta {
    pub(super) name: Option<String>,
    start_sec: f32,
    end_sec: Option<f32>,
    duration_secs: Option<f32>,
    overlap_secs: f32,
    pub(super) position: PositionSpec,
    flex_grow: Option<f32>,
    pub(super) margin: Option<f32>,
    margin_top: Option<f32>,
    margin_right: Option<f32>,
    margin_bottom: Option<f32>,
    margin_left: Option<f32>,
    blend_mode: BlendModeSpec,
    blur: f32,
    motion_blur: f32,
    shadow: Option<ShadowSpec>,
    anchor: AnchorSpec,
    scale_x: f32,
    scale_y: f32,
    pivot_x: f32,
    pivot_y: f32,
    skew_x: f32,
    skew_y: f32,
    rotate_x: f32,
    rotate_y: f32,
    perspective: f32,
    backface_visible: bool,
    z_index: f32,
    grain: f32,
    grain_mode: crate::schema::GrainMode,
    vignette: f32,
    halftone: f32,
    wave_warp: Option<WaveWarpSpec>,
    track_matte: TrackMatteMode,
    matte_layer: Option<Box<Layer>>,
    echo: Option<EchoSpec>,
}

impl CommonLayerMeta {
    pub(super) fn into_layer(self, kind: LayerKind, animations: Vec<Animation>) -> Layer {
        Layer {
            name: self.name,
            parent: None,
            space: crate::schema::LayerSpace::Screen,
            depth_slot: None,
            depth_z: None,
            uv_warp: None,
            relight: None,
            start_sec: self.start_sec,
            end_sec: self.end_sec,
            duration_secs: self.duration_secs,
            overlap_secs: self.overlap_secs,
            position: self.position,
            flex_grow: self.flex_grow,
            margin: self.margin,
            margin_top: self.margin_top,
            margin_right: self.margin_right,
            margin_bottom: self.margin_bottom,
            margin_left: self.margin_left,
            blend_mode: self.blend_mode,
            blur: self.blur,
            motion_blur: self.motion_blur,
            shadow: self.shadow,
            anchor: self.anchor,
            scale_x: self.scale_x,
            scale_y: self.scale_y,
            pivot_x: self.pivot_x,
            pivot_y: self.pivot_y,
            skew_x: self.skew_x,
            skew_y: self.skew_y,
            rotate_x: self.rotate_x,
            rotate_y: self.rotate_y,
            perspective: self.perspective,
            backface_visible: self.backface_visible,
            z_index: self.z_index,
            grain: self.grain,
            grain_mode: self.grain_mode,
            vignette: self.vignette,
            halftone: self.halftone,
            wave_warp: self.wave_warp,
            track_matte: self.track_matte,
            matte_layer: self.matte_layer,
            echo: self.echo,
            kind,
            animations,
        }
    }
}

pub(super) fn parse_common_layer_meta(
    elem: &ElementRef,
    base_dir: Option<&Path>,
    depth: usize,
    vars: &HashMap<String, String>,
    is_inside_container: bool,
) -> Result<CommonLayerMeta> {
    let name = get_attr_str(elem, "name").or_else(|| get_attr_str(elem, "id"));
    let start_sec = get_attr_f32(elem, "start")
        .or_else(|| get_attr_f32(elem, "start-sec"))
        .unwrap_or(0.0);
    let end_sec = get_attr_f32(elem, "end").or_else(|| get_attr_f32(elem, "end-sec"));
    let duration_secs =
        get_attr_f32(elem, "duration").or_else(|| get_attr_f32(elem, "duration-secs"));
    let overlap_secs = get_attr_f32(elem, "overlap")
        .or_else(|| get_attr_f32(elem, "overlap-secs"))
        .unwrap_or(0.0);

    let position = match get_attr_str(elem, "position").as_deref() {
        Some("relative") => PositionSpec::Relative,
        Some("absolute") => PositionSpec::Absolute,
        _ => {
            if is_inside_container {
                PositionSpec::Relative
            } else {
                PositionSpec::Absolute
            }
        }
    };
    let flex_grow = get_attr_f32(elem, "flex-grow");
    let margin = get_attr_f32(elem, "margin");
    let (margin_top, margin_right, margin_bottom, margin_left) = resolve_box_sides(elem, "margin");

    let blend_mode = match get_attr_str(elem, "blend-mode").as_deref() {
        Some("multiply") => BlendModeSpec::Multiply,
        Some("screen") => BlendModeSpec::Screen,
        Some("overlay") => BlendModeSpec::Overlay,
        Some("darken") => BlendModeSpec::Darken,
        Some("lighten") => BlendModeSpec::Lighten,
        Some("color_dodge") | Some("color-dodge") => BlendModeSpec::ColorDodge,
        Some("color_burn") | Some("color-burn") => BlendModeSpec::ColorBurn,
        Some("hard_light") | Some("hard-light") => BlendModeSpec::HardLight,
        Some("soft_light") | Some("soft-light") => BlendModeSpec::SoftLight,
        Some("difference") => BlendModeSpec::Difference,
        Some("exclusion") => BlendModeSpec::Exclusion,
        _ => BlendModeSpec::Normal,
    };

    let blur = get_attr_f32(elem, "blur").unwrap_or(0.0);

    let shadow = if let Some(s_color) = get_attr_str(elem, "shadow-color") {
        Some(ShadowSpec {
            color: s_color,
            blur: get_attr_f32(elem, "shadow-blur").unwrap_or(4.0),
            offset_x: get_attr_f32(elem, "shadow-x").unwrap_or(0.0),
            offset_y: get_attr_f32(elem, "shadow-y").unwrap_or(0.0),
        })
    } else {
        get_attr_str(elem, "shadow")
            .or_else(|| get_attr_str(elem, "box-shadow"))
            .and_then(|s| parse_shadow_shorthand(&s))
    };

    let anchor = parse_anchor(get_attr_str(elem, "anchor").as_deref());
    let scale_x = get_attr_f32(elem, "scale-x")
        .or_else(|| get_attr_f32(elem, "scale_x"))
        .unwrap_or(1.0);
    let scale_y = get_attr_f32(elem, "scale-y")
        .or_else(|| get_attr_f32(elem, "scale_y"))
        .unwrap_or(1.0);
    let pivot_x = get_attr_f32(elem, "pivot-x")
        .or_else(|| get_attr_f32(elem, "pivot_x"))
        .unwrap_or(0.5);
    let pivot_y = get_attr_f32(elem, "pivot-y")
        .or_else(|| get_attr_f32(elem, "pivot_y"))
        .unwrap_or(0.5);
    let skew_x = get_attr_f32(elem, "skew-x")
        .or_else(|| get_attr_f32(elem, "skew_x"))
        .unwrap_or(0.0);
    let echo = get_attr_f32(elem, "echo-count")
        .or_else(|| get_attr_f32(elem, "echo_count"))
        .map(|cnt| EchoSpec {
            count: cnt.max(0.0) as u32,
            step_sec: get_attr_f32(elem, "echo-step")
                .or_else(|| get_attr_f32(elem, "echo_step"))
                .unwrap_or(0.03),
            decay: get_attr_f32(elem, "echo-decay")
                .or_else(|| get_attr_f32(elem, "echo_decay"))
                .unwrap_or(0.65),
            tint_colors: get_attr_str(elem, "echo-colors")
                .or_else(|| get_attr_str(elem, "echo_colors"))
                .map(|s| {
                    s.split(',')
                        .map(|c| c.trim().to_string())
                        .filter(|c| !c.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
        });
    let track_matte = match get_attr_str(elem, "track-matte")
        .or_else(|| get_attr_str(elem, "track_matte"))
        .as_deref()
    {
        Some("alpha") => TrackMatteMode::Alpha,
        Some("alpha_inverted") | Some("alpha-inverted") => TrackMatteMode::AlphaInverted,
        Some("luma") => TrackMatteMode::Luma,
        Some("luma_inverted") | Some("luma-inverted") => TrackMatteMode::LumaInverted,
        _ => TrackMatteMode::None,
    };
    let mut matte_layer = None;
    for c in elem.children() {
        if let Some(c_el) = ElementRef::wrap(c)
            && c_el.value().name() == "matte"
        {
            let matte_children = parse_children_layers(&c_el, base_dir, depth, vars, false)?;
            if let Some(first) = matte_children.into_iter().next() {
                matte_layer = Some(Box::new(first));
            }
            break;
        }
    }
    let skew_y = get_attr_f32(elem, "skew-y")
        .or_else(|| get_attr_f32(elem, "skew_y"))
        .unwrap_or(0.0);
    let rotate_x = get_attr_f32(elem, "rotate-x")
        .or_else(|| get_attr_f32(elem, "rotate_x"))
        .unwrap_or(0.0);
    let rotate_y = get_attr_f32(elem, "rotate-y")
        .or_else(|| get_attr_f32(elem, "rotate_y"))
        .unwrap_or(0.0);
    let perspective = get_attr_f32(elem, "perspective").unwrap_or(0.0);
    let backface_visible = !matches!(
        get_attr_str(elem, "backface-visible")
            .or_else(|| get_attr_str(elem, "backface_visible"))
            .as_deref(),
        Some("false" | "0" | "hidden")
    );
    let z_index = get_attr_f32(elem, "z-index")
        .or_else(|| get_attr_f32(elem, "z_index"))
        .or_else(|| get_attr_f32(elem, "z"))
        .unwrap_or(0.0);
    let grain = get_attr_f32(elem, "grain").unwrap_or(0.0);
    let grain_mode = match get_attr_str(elem, "grain-mode")
        .or_else(|| get_attr_str(elem, "grain_mode"))
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("fine") => crate::schema::GrainMode::Fine,
        _ => crate::schema::GrainMode::Film,
    };
    let vignette = get_attr_f32(elem, "vignette").unwrap_or(0.0);
    let halftone = get_attr_f32(elem, "halftone").unwrap_or(0.0);
    let motion_blur = get_attr_f32(elem, "motion-blur")
        .or_else(|| get_attr_f32(elem, "motion_blur"))
        .unwrap_or(0.0)
        .max(0.0);

    Ok(CommonLayerMeta {
        name,
        start_sec,
        end_sec,
        duration_secs,
        overlap_secs,
        position,
        flex_grow,
        margin,
        margin_top,
        margin_right,
        margin_bottom,
        margin_left,
        blend_mode,
        blur,
        motion_blur,
        shadow,
        anchor,
        scale_x,
        scale_y,
        pivot_x,
        pivot_y,
        skew_x,
        skew_y,
        rotate_x,
        rotate_y,
        perspective,
        backface_visible,
        z_index,
        grain,
        grain_mode,
        vignette,
        halftone,
        wave_warp: parse_wave_warp(elem),
        track_matte,
        matte_layer,
        echo,
    })
}

fn parse_wave_warp(elem: &ElementRef) -> Option<WaveWarpSpec> {
    let amplitude = get_attr_f32(elem, "wave-warp-amplitude")?;
    let wavelength = get_attr_f32(elem, "wave-warp-wavelength").unwrap_or(80.0);
    if wavelength <= 0.0 {
        return None;
    }
    let axis = match get_attr_str(elem, "wave-warp-axis").as_deref() {
        Some("y") => WaveAxisSpec::Y,
        Some("stretch_x") | Some("stretch-x") => WaveAxisSpec::StretchX,
        Some("stretch_y") | Some("stretch-y") => WaveAxisSpec::StretchY,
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
    let mode = match get_attr_str(elem, "text-animator").as_deref() {
        Some("word") => TextAnimatorModeSpec::Word,
        Some(_) => TextAnimatorModeSpec::Char,
        None => return None,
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


fn parse_layer_element(
    elem: &ElementRef,
    base_dir: Option<&Path>,
    depth: usize,
    vars: &HashMap<String, String>,
    is_inside_container: bool,
) -> Result<Option<Layer>> {
    let tag = elem.value().name();
    let meta = parse_common_layer_meta(elem, base_dir, depth, vars, is_inside_container)?;

    let animations = parse_animations(elem)?;

    let kind = match tag {
        "rect" | "div"
            if get_attr_str(elem, "type").as_deref() == Some("rect") || tag == "rect" =>
        {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width")
                .or_else(|| get_attr_f32(elem, "w"))
                .unwrap_or(100.0);
            let height = get_attr_f32(elem, "height")
                .or_else(|| get_attr_f32(elem, "h"))
                .unwrap_or(100.0);
            let radius = get_attr_f32(elem, "radius")
                .or_else(|| get_attr_f32(elem, "border-radius"))
                .unwrap_or(0.0);
            let raw_color = get_attr_str(elem, "color")
                .or_else(|| get_attr_str(elem, "background"))
                .or_else(|| get_attr_str(elem, "fill"));
            let mut gradient =
                get_attr_str(elem, "gradient").and_then(|g| parse_gradient_from_str(&g));
            let (border_color, border_width) = resolve_border_style(elem, false);
            let color = match raw_color {
                Some(c)
                    if c.trim().starts_with("linear-gradient(")
                        || c.trim().starts_with("radial-gradient(") =>
                {
                    gradient = parse_gradient_from_str(&c);
                    "#000000".to_string()
                }
                Some(c) => c,
                None if border_color.is_some() || border_width > 0.0 => "#00000000".to_string(),
                None => "#FFFFFF".to_string(),
            };
            let path_progress = get_attr_f32(elem, "path-progress").unwrap_or(1.0);
            let stroke_dashoffset = get_attr_f32(elem, "stroke-dashoffset");
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);

            LayerKind::Rect {
                x,
                y,
                width,
                height,
                radius,
                color,
                gradient,
                border_color,
                border_width,
                path_progress,
                stroke_dashoffset,
                opacity,
                scale,
                rotation,
            }
        }
        "circle" => {
            let cx = get_attr_f32(elem, "cx")
                .or_else(|| get_attr_f32(elem, "x"))
                .unwrap_or(0.0);
            let cy = get_attr_f32(elem, "cy")
                .or_else(|| get_attr_f32(elem, "y"))
                .unwrap_or(0.0);
            let r = get_attr_f32(elem, "r")
                .or_else(|| get_attr_f32(elem, "radius"))
                .unwrap_or(50.0);
            let raw_color = get_attr_str(elem, "color")
                .or_else(|| get_attr_str(elem, "fill"))
                .or_else(|| get_attr_str(elem, "background"));
            let mut gradient =
                get_attr_str(elem, "gradient").and_then(|g| parse_gradient_from_str(&g));
            let (border_color, border_width) = resolve_border_style(elem, true);
            let color = match raw_color {
                Some(c)
                    if c.trim().starts_with("linear-gradient(")
                        || c.trim().starts_with("radial-gradient(") =>
                {
                    gradient = parse_gradient_from_str(&c);
                    "#FFFFFF".to_string()
                }
                Some(c) => c,
                None if border_color.is_some() || border_width > 0.0 => "#00000000".to_string(),
                None => "#FFFFFF".to_string(),
            };
            let path_progress = get_attr_f32(elem, "path-progress").unwrap_or(1.0);
            let stroke_dashoffset = get_attr_f32(elem, "stroke-dashoffset");
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Circle {
                cx,
                cy,
                r,
                color,
                gradient,
                border_color,
                border_width,
                path_progress,
                stroke_dashoffset,
                opacity,
                scale,
            }
        }
        "text" | "p" | "span" | "h1" | "h2" | "h3" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let (content, spans) = parse_inline_text_spans(elem);
            let font_size = get_attr_f32(elem, "font-size")
                .or_else(|| get_attr_f32(elem, "size"))
                .unwrap_or(48.0);
            let line_height = get_attr_f32(elem, "line-height");
            let letter_spacing = get_attr_f32(elem, "letter-spacing").unwrap_or(0.0);
            let font_family =
                get_attr_str(elem, "font-family").or_else(|| get_attr_str(elem, "font"));
            let font_weight = parse_font_weight(get_attr_str(elem, "font-weight").as_deref());
            let text_align = match get_attr_str(elem, "text-align")
                .or_else(|| get_attr_str(elem, "align"))
                .as_deref()
            {
                Some("center") => TextAlignSpec::Center,
                Some("right") => TextAlignSpec::Right,
                Some("start") => TextAlignSpec::Start,
                Some("end") => TextAlignSpec::End,
                _ => TextAlignSpec::Left,
            };
            let direction = match get_attr_str(elem, "direction").as_deref() {
                Some("ltr") => TextDirectionSpec::Ltr,
                Some("rtl") => TextDirectionSpec::Rtl,
                _ => TextDirectionSpec::Auto,
            };
            let color = get_attr_str(elem, "color")
                .or_else(|| get_attr_str(elem, "fill"))
                .unwrap_or_else(|| "#FFFFFF".to_string());
            let gradient = get_attr_str(elem, "gradient").and_then(|g| parse_gradient_from_str(&g));
            let outline = if get_attr_str(elem, "outline-color").is_some()
                || get_attr_f32(elem, "outline-width").is_some()
            {
                Some(TextOutlineSpec {
                    color: get_attr_str(elem, "outline-color")
                        .unwrap_or_else(|| "#000000".to_string()),
                    width: get_attr_f32(elem, "outline-width").unwrap_or(2.0),
                })
            } else {
                None
            };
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
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let max_width = get_attr_f32(elem, "max-width").or_else(|| get_attr_f32(elem, "width"));
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Text {
                x,
                y,
                content,
                dynamic,
                spans,
                font_size,
                line_height,
                letter_spacing,
                font_family,
                font_weight,
                text_align,
                direction,
                color,
                gradient,
                outline,
                opacity,
                max_width,
                scale,
                text_animator: parse_text_animator(elem),
            }
        }
        "image" | "img" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width");
            let height = get_attr_f32(elem, "height");
            let mut src = get_attr_str(elem, "src").unwrap_or_default();
            if src.is_empty() {
                let mut html = elem.html();
                if !html.contains("xmlns=") {
                    html = html.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1);
                }
                src = html;
            }
            let fit = parse_fit(get_attr_str(elem, "fit").as_deref());
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Image {
                x,
                y,
                width,
                height,
                src,
                fit,
                opacity,
                rotation,
                scale,
            }
        }
        "svg" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width");
            let height = get_attr_f32(elem, "height");
            let mut src = get_attr_str(elem, "src").unwrap_or_default();
            if src.is_empty() {
                let mut html = elem.html();
                if !html.contains("xmlns=") {
                    html = html.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1);
                }
                src = html;
            }
            let path_progress = get_attr_f32(elem, "path-progress").unwrap_or(1.0);
            let stroke_dashoffset = get_attr_f32(elem, "stroke-dashoffset");
            let stroke_dasharray =
                parse_dash_array(get_attr_str(elem, "stroke-dasharray").as_deref());
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Svg {
                x,
                y,
                width,
                height,
                src,
                path_progress,
                stroke_dashoffset,
                stroke_dasharray,
                opacity,
                rotation,
                scale,
            }
        }
        "video" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width");
            let height = get_attr_f32(elem, "height");
            let src = get_attr_str(elem, "src").unwrap_or_default();
            let fit = parse_fit(get_attr_str(elem, "fit").as_deref());
            let trim_start_sec = get_attr_f32(elem, "trim-start").unwrap_or(0.0);
            let trim_end_sec = get_attr_f32(elem, "trim-end");
            let playback_rate = get_attr_f32(elem, "playback-rate").unwrap_or(1.0);
            let loop_video = get_attr_str(elem, "loop")
                .or_else(|| get_attr_str(elem, "loop-video"))
                .is_some();
            let focal_x = get_attr_f32(elem, "focal-x")
                .or_else(|| get_attr_f32(elem, "focal_x"))
                .unwrap_or(0.5);
            let focal_y = get_attr_f32(elem, "focal-y")
                .or_else(|| get_attr_f32(elem, "focal_y"))
                .unwrap_or(0.5);
            let luma_key =
                get_attr_f32(elem, "luma-key").or_else(|| get_attr_f32(elem, "luma_key"));
            let volume = get_attr_f32(elem, "volume").unwrap_or(1.0);
            let muted = get_attr_str(elem, "muted").is_some();
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Video {
                x,
                y,
                width,
                height,
                src,
                fit,
                trim_start_sec,
                trim_end_sec,
                playback_rate,
                loop_video,
                focal_x,
                focal_y,
                luma_key,
                volume,
                muted,
                opacity,
                rotation,
                scale,
            }
        }
        "waveform" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width").unwrap_or(200.0);
            let height = get_attr_f32(elem, "height").unwrap_or(60.0);
            let bars = get_attr_f32(elem, "bars").unwrap_or(24.0) as usize;
            let bar_gap = get_attr_f32(elem, "bar-gap").unwrap_or(4.0);
            let color = get_attr_str(elem, "color").unwrap_or_else(|| "#FFFFFF".to_string());
            let seed = get_attr_f32(elem, "seed").unwrap_or(42.0) as u64;
            let speed = get_attr_f32(elem, "speed").unwrap_or(1.0);
            let audio_src = get_attr_str(elem, "audio-src").or_else(|| get_attr_str(elem, "src"));
            let audio_offset_sec = get_attr_f32(elem, "audio-offset-sec").unwrap_or(0.0);
            let sensitivity = get_attr_f32(elem, "sensitivity").unwrap_or(1.0);
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Waveform {
                x,
                y,
                width,
                height,
                bars,
                bar_gap,
                color,
                seed,
                speed,
                audio_src,
                audio_offset_sec,
                sensitivity,
                opacity,
                rotation,
                scale,
            }
        }
        "lottie" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width");
            let height = get_attr_f32(elem, "height");
            let mut src = get_attr_str(elem, "src").unwrap_or_default();
            if src.is_empty() {
                let mut html = elem.html();
                if !html.contains("xmlns=") {
                    html = html.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1);
                }
                src = html;
            }
            let loop_animation = get_attr_str(elem, "loop").is_some();
            let speed = get_attr_f32(elem, "speed").unwrap_or(1.0);
            let progress = get_attr_f32(elem, "progress");
            let color_overrides = get_attr_str(elem, "color-overrides")
                .or_else(|| get_attr_str(elem, "color_overrides"))
                .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok());
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Lottie {
                x,
                y,
                width,
                height,
                src,
                loop_animation,
                speed,
                progress,
                color_overrides,
                opacity,
                rotation,
                scale,
            }
        }
        "particles" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width")
                .or_else(|| get_attr_f32(elem, "w"))
                .unwrap_or(400.0);
            let height = get_attr_f32(elem, "height")
                .or_else(|| get_attr_f32(elem, "h"))
                .unwrap_or(400.0);
            let count = get_attr_f32(elem, "count").unwrap_or(40.0).max(0.0) as usize;
            let seed = get_attr_f32(elem, "seed").unwrap_or(42.0).max(0.0) as u64;
            let speed = get_attr_f32(elem, "speed").unwrap_or(1.0);
            let gravity = get_attr_f32(elem, "gravity").unwrap_or(120.0);
            let spread = get_attr_f32(elem, "spread").unwrap_or(360.0);
            let angle = get_attr_f32(elem, "angle").unwrap_or(-90.0);
            let size = get_attr_f32(elem, "size").unwrap_or(8.0);
            let color = get_attr_str(elem, "color").unwrap_or_else(|| "#FFFFFF".to_string());
            let colors: Vec<String> = get_attr_str(elem, "colors")
                .map(|s| {
                    s.split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|p| !p.is_empty())
                        .map(|p| p.to_string())
                        .collect()
                })
                .unwrap_or_default();
            let shape = match get_attr_str(elem, "shape").as_deref() {
                Some("rect") => ParticleShapeSpec::Rect,
                Some("confetti") => ParticleShapeSpec::Confetti,
                _ => ParticleShapeSpec::Circle,
            };
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);

            LayerKind::Particles {
                x,
                y,
                width,
                height,
                count,
                seed,
                speed,
                gravity,
                spread,
                angle,
                size,
                color,
                colors,
                shape,
                opacity,
                rotation,
                scale,
            }
        }
        "container" | "div" | "section" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width");
            let height = get_attr_f32(elem, "height");
            let raw_bg = get_attr_str(elem, "background")
                .or_else(|| get_attr_str(elem, "bg"))
                .or_else(|| get_attr_str(elem, "color"))
                .or_else(|| get_attr_str(elem, "fill"));
            let mut gradient =
                get_attr_str(elem, "gradient").and_then(|g| parse_gradient_from_str(&g));
            let background = match raw_bg {
                Some(bg)
                    if bg.trim().starts_with("linear-gradient(")
                        || bg.trim().starts_with("radial-gradient(") =>
                {
                    gradient = parse_gradient_from_str(&bg);
                    None
                }
                other => other,
            };
            let (border_color, border_width) = resolve_border_style(elem, false);
            let radius = get_attr_f32(elem, "radius")
                .or_else(|| get_attr_f32(elem, "border-radius"))
                .unwrap_or(0.0);
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let rotation = get_attr_f32(elem, "rotation").unwrap_or(0.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);
            let clip = get_attr_str(elem, "clip").is_some()
                || get_attr_str(elem, "overflow").as_deref() == Some("hidden");
            let cascade_opacity = get_attr_str(elem, "cascade-opacity").is_some()
                || get_attr_str(elem, "cascade_opacity").is_some();
            let stagger_secs = get_attr_f32(elem, "stagger")
                .or_else(|| get_attr_f32(elem, "stagger-secs"))
                .unwrap_or(0.0);

            let timeline = match get_attr_str(elem, "timeline").as_deref() {
                Some("local") | Some("parallel") => TimelineMode::Local,
                Some("series") => TimelineMode::Series,
                _ => TimelineMode::Global,
            };

            let layout_dir = match get_attr_str(elem, "layout")
                .or_else(|| get_attr_str(elem, "flex-direction"))
                .or_else(|| get_attr_str(elem, "direction"))
                .as_deref()
            {
                Some("column") => FlexDirectionSpec::Column,
                Some("row") => FlexDirectionSpec::Row,
                _ => FlexDirectionSpec::Column,
            };
            let flex_wrap = get_attr_str(elem, "flex-wrap").as_deref() == Some("wrap")
                || get_attr_str(elem, "wrap")
                    .is_some_and(|w| w == "true" || w == "wrap" || w == "1");

            let justify = parse_align(
                get_attr_str(elem, "justify-content")
                    .or_else(|| get_attr_str(elem, "justify"))
                    .as_deref(),
            );
            let align = parse_align(
                get_attr_str(elem, "align-items")
                    .or_else(|| get_attr_str(elem, "align"))
                    .as_deref(),
            );
            let gap_vals: Vec<f32> = get_attr_str(elem, "gap")
                .map(|g| g.split_whitespace().filter_map(parse_px_f32).collect())
                .unwrap_or_default();
            let gap = gap_vals.first().copied().unwrap_or(0.0);
            let row_gap = get_attr_f32(elem, "row-gap").or_else(|| {
                if gap_vals.len() >= 2 {
                    Some(gap_vals[0])
                } else {
                    None
                }
            });
            let column_gap = get_attr_f32(elem, "column-gap").or_else(|| {
                if gap_vals.len() >= 2 {
                    Some(gap_vals[1])
                } else {
                    None
                }
            });
            let padding = get_attr_f32(elem, "padding").unwrap_or(0.0);
            let (padding_top, padding_right, padding_bottom, padding_left) =
                resolve_box_sides(elem, "padding");

            let layout = LayoutSpec {
                direction: layout_dir,
                flex_wrap,
                justify_content: justify,
                align_items: align,
                gap,
                row_gap,
                column_gap,
                padding,
                padding_top,
                padding_right,
                padding_bottom,
                padding_left,
            };

            // Parse children (supports <include> inside containers too)
            let mut children = parse_children_layers(elem, base_dir, depth, vars, true)?;

            // Declarative inter-scene transition sugar for timeline="series" containers.
            // Lowers directly to overlap_secs + standard animations / track_matte with zero renderer changes.
            if timeline == TimelineMode::Series
                && let Some(trans) = get_attr_str(elem, "transition")
            {
                let trans_name = trans.trim().to_ascii_lowercase();
                let dur = get_attr_f32(elem, "transition-duration")
                    .or_else(|| get_attr_f32(elem, "transition_duration"))
                    .unwrap_or(0.6)
                    .max(0.01);
                let ref_w = width.unwrap_or(1920.0);
                let ref_h = height.unwrap_or(1080.0);
                let make_anim =
                    |property: AnimProperty, from: f32, to: f32, easing: Easing| -> Animation {
                        Animation {
                            property,
                            from: AnimValue::Number(from),
                            to: AnimValue::Number(to),
                            start_sec: 0.0,
                            end_sec: dur,
                            easing,
                            bezier: None,
                            spring: None,
                            keyframes: Vec::new(),
                            repeat: None,
                            yoyo: false,
                            expr: None,
                        }
                    };
                for child in children.iter_mut().skip(1) {
                    if child.overlap_secs <= 0.0 {
                        child.overlap_secs = dur;
                    }
                    match trans_name.as_str() {
                        "fade" | "crossfade" => {
                            if let LayerKind::Container {
                                cascade_opacity, ..
                            } = &mut child.kind
                            {
                                *cascade_opacity = true;
                            }
                            child.animations.push(make_anim(
                                AnimProperty::Opacity,
                                0.0,
                                1.0,
                                Easing::EaseOut,
                            ));
                        }
                        "pan-up" | "slide-up" => {
                            child.animations.push(make_anim(
                                AnimProperty::Y,
                                ref_h,
                                0.0,
                                Easing::EaseInOut,
                            ));
                        }
                        "pan-down" | "slide-down" => {
                            child.animations.push(make_anim(
                                AnimProperty::Y,
                                -ref_h,
                                0.0,
                                Easing::EaseInOut,
                            ));
                        }
                        "pan-left" | "slide-left" => {
                            child.animations.push(make_anim(
                                AnimProperty::X,
                                ref_w,
                                0.0,
                                Easing::EaseInOut,
                            ));
                        }
                        "pan-right" | "slide-right" => {
                            child.animations.push(make_anim(
                                AnimProperty::X,
                                -ref_w,
                                0.0,
                                Easing::EaseInOut,
                            ));
                        }
                        "iris" | "iris-wipe" | "circle-wipe" => {
                            let max_r = (ref_w * 0.5).hypot(ref_h * 0.5) + 4.0;
                            let matte_circle = Layer {
                                name: None,
                                parent: None,
                                start_sec: 0.0,
                                end_sec: None,
                                duration_secs: None,
                                overlap_secs: 0.0,
                                z_index: 0.0,
                                position: PositionSpec::Absolute,
                                margin: None,
                                margin_top: None,
                                margin_right: None,
                                margin_bottom: None,
                                margin_left: None,
                                flex_grow: None,
                                anchor: AnchorSpec::TopLeft,
                                pivot_x: 0.5,
                                pivot_y: 0.5,
                                scale_x: 1.0,
                                scale_y: 1.0,
                                skew_x: 0.0,
                                skew_y: 0.0,
                                rotate_x: 0.0,
                                rotate_y: 0.0,
                                perspective: 1000.0,
                                backface_visible: true,
                                blend_mode: BlendModeSpec::Normal,
                                blur: 0.0,
                                motion_blur: 0.0,
                                shadow: None,
                                wave_warp: None,
                                echo: None,
                                grain: 0.0,
                                grain_mode: crate::schema::GrainMode::Film,
                                vignette: 0.0,
                                halftone: 0.0,
                                track_matte: TrackMatteMode::None,
                                matte_layer: None,
                                space: crate::schema::LayerSpace::Screen,
                                depth_slot: None,
                                depth_z: None,
                                uv_warp: None,
                                relight: None,
                                kind: LayerKind::Circle {
                                    cx: ref_w * 0.5,
                                    cy: ref_h * 0.5,
                                    r: max_r,
                                    color: "#FFFFFF".to_string(),
                                    gradient: None,
                                    border_color: None,
                                    border_width: 0.0,
                                    path_progress: 1.0,
                                    stroke_dashoffset: None,
                                    opacity: 1.0,
                                    scale: 1.0,
                                },
                                animations: vec![make_anim(
                                    AnimProperty::R,
                                    0.0,
                                    max_r,
                                    Easing::EaseInOut,
                                )],
                            };
                            child.track_matte = TrackMatteMode::Alpha;
                            child.matte_layer = Some(Box::new(matte_circle));
                        }
                        _ => {}
                    }
                }
            }

            LayerKind::Container {
                x,
                y,
                width,
                height,
                layout,
                background,
                gradient,
                border_color,
                border_width,
                radius,
                opacity,
                rotation,
                scale,
                clip,
                clip_feather: get_attr_f32(elem, "clip-feather").unwrap_or(0.0),
                cascade_opacity,
                timeline,
                stagger_secs,
                children,
            }
        }
        #[cfg(feature = "exp-3d")]
        "mesh3d" => {
            let x = get_attr_f32(elem, "x").unwrap_or(0.0);
            let y = get_attr_f32(elem, "y").unwrap_or(0.0);
            let width = get_attr_f32(elem, "width").unwrap_or(200.0);
            let height = get_attr_f32(elem, "height").unwrap_or(200.0);
            let primitive = match get_attr_str(elem, "primitive").as_deref() {
                Some("sphere") => crate::schema::Mesh3dPrimitive::Sphere,
                Some("pyramid") => crate::schema::Mesh3dPrimitive::Pyramid,
                Some("torus") => crate::schema::Mesh3dPrimitive::Torus,
                _ => crate::schema::Mesh3dPrimitive::Cube,
            };
            let src = get_attr_str(elem, "src");
            let texture = get_attr_str(elem, "texture");
            let opacity = get_attr_f32(elem, "opacity").unwrap_or(1.0);
            let scale = get_attr_f32(elem, "scale").unwrap_or(1.0);
            let rotate_x = get_attr_f32(elem, "rotate-x").unwrap_or(0.0);
            let rotate_y = get_attr_f32(elem, "rotate-y").unwrap_or(0.0);
            let rotate_z = get_attr_f32(elem, "rotate-z").unwrap_or(0.0);
            let fov = get_attr_f32(elem, "fov").unwrap_or(45.0);
            let color = get_attr_str(elem, "color").unwrap_or_else(|| "#38BDF8".to_string());
            let light_dir = get_attr_str(elem, "light-dir")
                .or_else(|| get_attr_str(elem, "light_dir"))
                .and_then(|s| {
                    let parts: Vec<f32> = s
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|p| !p.is_empty())
                        .filter_map(|p| p.parse::<f32>().ok())
                        .collect();
                    if parts.len() == 3 {
                        Some([parts[0], parts[1], parts[2]])
                    } else {
                        None
                    }
                });
            let wireframe = get_attr_str(elem, "wireframe")
                .map(|s| s.trim().to_lowercase() == "true")
                .unwrap_or(false);

            LayerKind::Mesh3d {
                x,
                y,
                width,
                height,
                primitive,
                src,
                texture,
                opacity,
                scale,
                rotate_x,
                rotate_y,
                rotate_z,
                fov,
                color,
                light_dir,
                wireframe,
            }
        }
        _ => return Ok(None),
    };

    Ok(Some(meta.into_layer(kind, animations)))
}

