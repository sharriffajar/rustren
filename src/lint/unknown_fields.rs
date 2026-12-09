/// Reject unknown JSON fields that `serde` would otherwise silently ignore,
/// keeping `rustren validate` aligned with `schema.json`'s `additionalProperties: false`.
pub fn validate_no_unknown_fields(raw: &str) -> anyhow::Result<()> {
    let val: serde_json::Value = serde_json::from_str(raw)?;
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
    if let Some(mastering) = root.get("audio_mastering").and_then(|v| v.as_object()) {
        check_allowed_keys(
            mastering,
            "audio_mastering",
            &["loudnorm_lufs", "true_peak_db", "lra"],
        )?;
    }
    if let Some(world) = root.get("world").and_then(|v| v.as_object()) {
        check_allowed_keys(
            world,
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
    }
    if let Some(profiles) = root.get("profiles").and_then(|v| v.as_object()) {
        for (name, prof) in profiles {
            if let Some(po) = prof.as_object() {
                check_allowed_keys(
                    po,
                    &format!("profiles.{name}"),
                    &["width", "height", "fps", "duration_secs", "background"],
                )?;
            }
        }
    }
    if let Some(canvas) = root.get("canvas").and_then(|v| v.as_object()) {
        check_allowed_keys(
            canvas,
            "canvas",
            &["width", "height", "fps", "duration_secs", "background"],
        )?;
    }
    if let Some(audio) = root.get("audio").and_then(|v| v.as_array()) {
        for (i, item) in audio.iter().enumerate() {
            if let Some(obj) = item.as_object() {
                check_allowed_keys(
                    obj,
                    &format!("audio[{i}]"),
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
            }
        }
    }
    if let Some(layers) = root.get("layers").and_then(|v| v.as_array()) {
        check_layers_unknown_fields(layers, "layers")?;
    }
    Ok(())
}

fn check_allowed_keys(
    obj: &serde_json::Map<String, serde_json::Value>,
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
/// (`schema_field_parity_matches_lint` enforces this).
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
        "circle",
        &[
            "cx",
            "cy",
            "r",
            "color",
            "gradient",
            "border_color",
            "border_width",
            "path_progress",
            "stroke_dashoffset",
            "opacity",
            "scale",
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
        "waveform",
        &[
            "x",
            "y",
            "width",
            "height",
            "bars",
            "bar_gap",
            "color",
            "seed",
            "speed",
            "audio_src",
            "audio_offset_sec",
            "sensitivity",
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
        "particles",
        &[
            "x", "y", "width", "height", "count", "seed", "speed", "gravity", "spread", "angle",
            "size", "color", "colors", "shape", "opacity", "rotation", "scale",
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
        "path",
        &[
            "x",
            "y",
            "points",
            "morph_keyframes",
            "closed",
            "smooth",
            "color",
            "gradient",
            "border_color",
            "border_width",
            "opacity",
            "rotation",
            "scale",
        ],
    ),
    (
        "mesh3d",
        &[
            "x",
            "y",
            "width",
            "height",
            "primitive",
            "src",
            "texture",
            "opacity",
            "scale",
            "rotation",
            "rotate_x",
            "rotate_y",
            "rotate_z",
            "fov",
            "color",
            "light_dir",
            "wireframe",
        ],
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

fn check_layers_unknown_fields(layers: &[serde_json::Value], prefix: &str) -> anyhow::Result<()> {
    const COMMON: &[&str] = COMMON_LAYER_FIELDS;
    for (i, item) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        let Some(obj) = item.as_object() else {
            continue;
        };
        let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let Some((_, extra)) = LAYER_KIND_FIELDS.iter().find(|(k, _)| *k == kind) else {
            continue;
        };
        for key in obj.keys() {
            if !COMMON.contains(&key.as_str()) && !extra.contains(&key.as_str()) {
                anyhow::bail!(
                    "Unknown field '{path}.{key}' on type '{kind}' (not defined in schema)"
                );
            }
        }
        if let Some(shadow) = obj.get("shadow").and_then(|v| v.as_object()) {
            check_allowed_keys(
                shadow,
                &format!("{path}.shadow"),
                &["color", "offset_x", "offset_y", "blur"],
            )?;
        }
        if let Some(grad) = obj.get("gradient").and_then(|v| v.as_object()) {
            check_allowed_keys(
                grad,
                &format!("{path}.gradient"),
                &[
                    "type", "from", "to", "stops", "angle", "cx", "cy", "r", "fx", "fy",
                ],
            )?;
            if let Some(stops) = grad.get("stops").and_then(|v| v.as_array()) {
                for (si, st) in stops.iter().enumerate() {
                    if let Some(so) = st.as_object() {
                        check_allowed_keys(
                            so,
                            &format!("{path}.gradient.stops[{si}]"),
                            &["offset", "color"],
                        )?;
                    }
                }
            }
        }
        if let Some(outline) = obj.get("outline").and_then(|v| v.as_object()) {
            check_allowed_keys(outline, &format!("{path}.outline"), &["color", "width"])?;
        }
        if let Some(layout) = obj.get("layout").and_then(|v| v.as_object()) {
            check_allowed_keys(
                layout,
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
        }
        if let Some(spans) = obj.get("spans").and_then(|v| v.as_array()) {
            for (si, sp) in spans.iter().enumerate() {
                if let Some(so) = sp.as_object() {
                    check_allowed_keys(
                        so,
                        &format!("{path}.spans[{si}]"),
                        &["text", "color", "font_weight", "font_family", "font_size"],
                    )?;
                }
            }
        }
        if let Some(anims) = obj.get("animations").and_then(|v| v.as_array()) {
            for (ai, an) in anims.iter().enumerate() {
                if let Some(ao) = an.as_object() {
                    check_allowed_keys(
                        ao,
                        &format!("{path}.animations[{ai}]"),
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
                    if let Some(kfs) = ao.get("keyframes").and_then(|v| v.as_array()) {
                        for (ki, kf) in kfs.iter().enumerate() {
                            if let Some(ko) = kf.as_object() {
                                check_allowed_keys(
                                    ko,
                                    &format!("{path}.animations[{ai}].keyframes[{ki}]"),
                                    &["time", "value", "easing", "bezier"],
                                )?;
                            }
                        }
                    }
                    if let Some(sp) = ao.get("spring").and_then(|v| v.as_object()) {
                        check_allowed_keys(
                            sp,
                            &format!("{path}.animations[{ai}].spring"),
                            &["stiffness", "damping", "mass"],
                        )?;
                    }
                }
            }
        }
        if let Some(children) = obj.get("children").and_then(|v| v.as_array()) {
            check_layers_unknown_fields(children, &format!("{path}.children"))?;
        }
    }
    Ok(())
}
