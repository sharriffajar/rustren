use serde_json::{Map, Value};

const CANVAS_FIELDS: &[&str] = &["width", "height", "fps", "duration_secs", "background"];

/// Reject unknown JSON fields that `serde` would otherwise silently ignore,
/// keeping `rustren validate` aligned with `schema.json`'s `additionalProperties: false`.
pub fn validate_no_unknown_fields(raw: &str) -> anyhow::Result<()> {
    let val: Value = serde_json::from_str(raw)?;
    let Some(root) = val.as_object() else {
        return Ok(());
    };
    check_allowed_keys(
        root,
        "root",
        &[
            "schema_version",
            "min_renderer_version",
            "canvas",
            "world",
            "profiles",
            "fonts",
            "audio",
            "audio_mastering",
            "layers",
        ],
    )?;
    check_sub_obj(
        root,
        "audio_mastering",
        "audio_mastering",
        &["loudnorm_lufs", "true_peak_db", "lra"],
    )?;
    check_sub_obj(
        root,
        "world",
        "world",
        &[
            "x",
            "y",
            "z",
            "roll",
            "focus_z",
            "dof_strength",
            "motion_blur",
            "preset",
            "animations",
        ],
    )?;
    if let Some(profiles) = root.get("profiles").and_then(|v| v.as_object()) {
        for (name, prof) in profiles {
            if let Some(po) = prof.as_object() {
                check_allowed_keys(po, &format!("profiles.{name}"), CANVAS_FIELDS)?;
            }
        }
    }
    check_sub_obj(root, "canvas", "canvas", CANVAS_FIELDS)?;
    check_sub_array(
        root,
        "audio",
        "audio",
        &[
            "id",
            "src",
            "start_sec",
            "volume",
            "trim_start_sec",
            "trim_end_sec",
            "playback_rate",
            "fade_in_secs",
            "fade_out_secs",
            "duck_by",
            "duck_db",
            "duck_attack_ms",
            "duck_release_ms",
            "animations",
        ],
    )?;
    if let Some(layers) = root.get("layers").and_then(|v| v.as_array()) {
        check_layers_unknown_fields(layers, "layers")?;
    }
    Ok(())
}

fn check_allowed_keys(
    obj: &Map<String, Value>,
    path: &str,
    allowed: &[&str],
) -> anyhow::Result<()> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            anyhow::bail!("Unknown field '{path}.{key}' (not defined in schema)");
        }
    }
    Ok(())
}

fn check_sub_obj(
    parent: &Map<String, Value>,
    key: &str,
    path: &str,
    allowed: &[&str],
) -> anyhow::Result<()> {
    if let Some(obj) = parent.get(key).and_then(|v| v.as_object()) {
        check_allowed_keys(obj, path, allowed)?;
    }
    Ok(())
}

fn check_sub_array(
    parent: &Map<String, Value>,
    key: &str,
    path: &str,
    allowed: &[&str],
) -> anyhow::Result<()> {
    if let Some(items) = parent.get(key).and_then(|v| v.as_array()) {
        for (i, item) in items.iter().enumerate() {
            if let Some(obj) = item.as_object() {
                check_allowed_keys(obj, &format!("{path}[{i}]"), allowed)?;
            }
        }
    }
    Ok(())
}

/// Fields accepted on every layer regardless of `type`.
pub(crate) const COMMON_LAYER_FIELDS: &[&str] = &[
    "name",
    "parent",
    "type",
    "start_sec",
    "end_sec",
    "duration_secs",
    "overlap_secs",
    "position",
    "flex_grow",
    "margin",
    "margin_top",
    "margin_right",
    "margin_bottom",
    "margin_left",
    "blend_mode",
    "blur",
    "motion_blur",
    "shadow",
    "anchor",
    "scale_x",
    "scale_y",
    "pivot_x",
    "pivot_y",
    "skew_x",
    "skew_y",
    "rotate_x",
    "rotate_y",
    "perspective",
    "backface_visible",
    "z_index",
    "z",
    "grain",
    "grain_mode",
    "vignette",
    "halftone",
    "wave_warp",
    "track_matte",
    "matte_layer",
    "space",
    "depth_slot",
    "depth_z",
    "uv_warp",
    "relight",
    "echo",
    "animations",
];

/// Type-specific layer fields. Keep in sync with `schema.json` `$defs`
/// (`test_schema_field_parity_matches_lint` enforces this).
pub(crate) const LAYER_KIND_FIELDS: &[(&str, &[&str])] = &[
    (
        "rect",
        &[
            "x",
            "y",
            "width",
            "height",
            "radius",
            "color",
            "gradient",
            "border_color",
            "border_width",
            "path_progress",
            "stroke_dashoffset",
            "opacity",
            "scale",
            "rotation",
        ],
    ),
    (
        "text",
        &[
            "x",
            "y",
            "content",
            "dynamic",
            "spans",
            "font_size",
            "line_height",
            "letter_spacing",
            "font_family",
            "font_weight",
            "text_align",
            "direction",
            "color",
            "gradient",
            "outline",
            "opacity",
            "max_width",
            "scale",
            "text_animator",
        ],
    ),
    (
        "image",
        &[
            "x", "y", "width", "height", "src", "fit", "opacity", "rotation", "scale",
        ],
    ),
    (
        "svg",
        &[
            "x",
            "y",
            "width",
            "height",
            "src",
            "path_progress",
            "stroke_dashoffset",
            "stroke_dasharray",
            "opacity",
            "rotation",
            "scale",
        ],
    ),
    (
        "video",
        &[
            "x",
            "y",
            "width",
            "height",
            "src",
            "fit",
            "trim_start_sec",
            "trim_end_sec",
            "playback_rate",
            "loop_video",
            "loop",
            "focal_x",
            "focal_y",
            "luma_key",
            "volume",
            "muted",
            "opacity",
            "rotation",
            "scale",
        ],
    ),
    (
        "lottie",
        &[
            "x",
            "y",
            "width",
            "height",
            "src",
            "loop_animation",
            "speed",
            "progress",
            "color_overrides",
            "opacity",
            "rotation",
            "scale",
        ],
    ),
    (
        "caption",
        &[
            "x",
            "y",
            "src",
            "cues",
            "preset",
            "font_size",
            "line_height",
            "font_family",
            "font_weight",
            "text_align",
            "color",
            "highlight_color",
            "background",
            "padding",
            "radius",
            "outline",
            "max_width",
            "opacity",
            "scale",
        ],
    ),
    (
        "scene3d",
        &[
            "x",
            "y",
            "width",
            "height",
            "src",
            "opacity",
            "scale",
            "transparent",
            "engine",
            "spp",
            "taa_frames",
            "csm_cascades",
            "rt_render_scale",
            "tonemap",
            "exposure_ev",
            "env",
            "camera_az",
            "camera_el",
            "camera_fill",
            "camera_fov",
            "camera_dist",
            "camera_target",
            "frame_scene",
            "strict",
            "studio_cyclorama",
            "studio_preset",
            "cyclorama_color",
            "cyclorama_roughness",
            "cyclorama_metallic",
            "key_intensity",
            "rim_intensity",
            "key_color",
            "rim_color",
            "node_transforms",
            "node_visible",
            "visible",
            "node_emissive",
            "emissive",
        ],
    ),
    (
        "vector2d",
        &[
            "x",
            "y",
            "width",
            "height",
            "src",
            "script",
            "transparent",
            "strict",
            "vars",
            "opacity",
            "scale",
        ],
    ),
    (
        "web",
        &["x", "y", "width", "height", "src", "opacity", "scale"],
    ),
    ("include", &["src", "vars", "variables"]),
    (
        "container",
        &[
            "x",
            "y",
            "width",
            "height",
            "layout",
            "background",
            "gradient",
            "border_color",
            "border_width",
            "radius",
            "opacity",
            "scale",
            "rotation",
            "clip",
            "clip_feather",
            "cascade_opacity",
            "timeline",
            "stagger_secs",
            "children",
        ],
    ),
];

fn check_layers_unknown_fields(layers: &[Value], prefix: &str) -> anyhow::Result<()> {
    for (i, item) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        let Some(obj) = item.as_object() else {
            continue;
        };
        let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let lookup_kind = if kind == "cef" { "web" } else { kind };
        let Some((_, extra)) = LAYER_KIND_FIELDS.iter().find(|(k, _)| *k == lookup_kind) else {
            continue;
        };
        for key in obj.keys() {
            if !COMMON_LAYER_FIELDS.contains(&key.as_str()) && !extra.contains(&key.as_str()) {
                anyhow::bail!(
                    "Unknown field '{path}.{key}' on type '{kind}' (not defined in schema)"
                );
            }
        }
        check_sub_obj(
            obj,
            "shadow",
            &format!("{path}.shadow"),
            &["color", "offset_x", "offset_y", "blur"],
        )?;
        if let Some(grad) = obj.get("gradient").and_then(|v| v.as_object()) {
            let gp = format!("{path}.gradient");
            check_allowed_keys(
                grad,
                &gp,
                &[
                    "type", "from", "to", "stops", "angle", "cx", "cy", "r", "fx", "fy",
                ],
            )?;
            check_sub_array(grad, "stops", &format!("{gp}.stops"), &["offset", "color"])?;
        }
        check_sub_obj(
            obj,
            "outline",
            &format!("{path}.outline"),
            &["color", "width"],
        )?;
        check_sub_obj(
            obj,
            "layout",
            &format!("{path}.layout"),
            &[
                "direction",
                "flex_wrap",
                "justify_content",
                "align_items",
                "gap",
                "row_gap",
                "column_gap",
                "padding",
                "padding_top",
                "padding_right",
                "padding_bottom",
                "padding_left",
            ],
        )?;
        check_sub_array(
            obj,
            "spans",
            &format!("{path}.spans"),
            &["text", "color", "font_weight", "font_family", "font_size"],
        )?;
        if let Some(anims) = obj.get("animations").and_then(|v| v.as_array()) {
            for (ai, an) in anims.iter().enumerate() {
                if let Some(ao) = an.as_object() {
                    let ap = format!("{path}.animations[{ai}]");
                    check_allowed_keys(
                        ao,
                        &ap,
                        &[
                            "property",
                            "expr",
                            "from",
                            "to",
                            "start_sec",
                            "end_sec",
                            "keyframes",
                            "easing",
                            "bezier",
                            "spring",
                            "repeat",
                            "yoyo",
                        ],
                    )?;
                    check_sub_array(
                        ao,
                        "keyframes",
                        &format!("{ap}.keyframes"),
                        &["time", "value", "easing", "bezier"],
                    )?;
                    check_sub_obj(
                        ao,
                        "spring",
                        &format!("{ap}.spring"),
                        &["stiffness", "damping", "mass"],
                    )?;
                }
            }
        }
        if let Some(children) = obj.get("children").and_then(|v| v.as_array()) {
            check_layers_unknown_fields(children, &format!("{path}.children"))?;
        }
    }
    Ok(())
}
