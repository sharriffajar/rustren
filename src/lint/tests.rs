use super::*;
use crate::schema::Scene;

fn parse_scene(json: &str) -> Scene {
    serde_json::from_str(json).expect("valid test scene json")
}

#[test]
fn test_circle_xy_animation_warning_and_clean() {
    let bad = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "circle",
            "cx": 200, "cy": 200, "r": 40, "color": "#FFFFFF",
            "animations": [{ "property": "x", "from": 0, "to": 300, "start_sec": 0, "end_sec": 2 }]
        }]
    }"##,
    );
    let ws = collect_lint_warnings_structured(&bad);
    let w = ws
        .iter()
        .find(|w| w.code == "CIRCLE_XY_ANIMATION")
        .expect("expected CIRCLE_XY_ANIMATION");
    assert!(w.message.contains("additive offset"));
    assert!(w.fix.as_deref().unwrap_or("").contains("cx"));

    let clean = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "circle",
            "cx": 200, "cy": 200, "r": 40, "color": "#FFFFFF",
            "animations": [{ "property": "cx", "from": 200, "to": 500, "start_sec": 0, "end_sec": 2 }]
        }]
    }"##,
    );
    let ws_clean = collect_lint_warnings_structured(&clean);
    assert!(!ws_clean.iter().any(|w| w.code == "CIRCLE_XY_ANIMATION"));
}

#[test]
fn test_position_keyframe_at_origin_warning_and_clean() {
    // Offset settle on a layer placed elsewhere -> warn with the absolute pair.
    let bad = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "position": "absolute", "x": 96, "y": 78,
            "content": "BERKAS", "font_size": 26, "color": "#FFFFFF",
            "animations": [{ "property": "y", "from": 6, "to": 0, "start_sec": 0, "end_sec": 0.11 }]
        }]
    }"##,
    );
    let ws = collect_lint_warnings_structured(&bad);
    let w = ws
        .iter()
        .find(|w| w.code == "POSITION_KEYFRAME_AT_ORIGIN")
        .expect("expected POSITION_KEYFRAME_AT_ORIGIN");
    assert!(w.message.contains("absolute coordinates"));
    assert!(w.message.contains("84 -> 78"));
    assert!(w.fix.as_deref().unwrap_or("").contains("base+d"));

    // Absolute settle around the static position -> clean.
    let clean = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "position": "absolute", "x": 96, "y": 78,
            "content": "BERKAS", "font_size": 26, "color": "#FFFFFF",
            "animations": [{ "property": "y", "keyframes": [
                { "time": 0.0, "value": 84 }, { "time": 0.11, "value": 78 }
            ] }]
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean)
            .iter()
            .any(|w| w.code == "POSITION_KEYFRAME_AT_ORIGIN")
    );

    // Circle `x`/`y` are additive offsets -> not this rule's business.
    let circle_offset = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "circle", "cx": 200, "cy": 200, "r": 40, "color": "#FFFFFF",
            "animations": [{ "property": "x", "from": 0, "to": 20, "start_sec": 0, "end_sec": 0.2 }]
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&circle_offset)
            .iter()
            .any(|w| w.code == "POSITION_KEYFRAME_AT_ORIGIN")
    );

    // Circle `cx`/`cy` are absolute -> same trap, same warning.
    let circle_center = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "circle", "cx": 200, "cy": 200, "r": 40, "color": "#FFFFFF",
            "animations": [{ "property": "cy", "from": 6, "to": 0, "start_sec": 0, "end_sec": 0.2 }]
        }]
    }"##,
    );
    assert!(
        collect_lint_warnings_structured(&circle_center)
            .iter()
            .any(|w| w.code == "POSITION_KEYFRAME_AT_ORIGIN")
    );
}

#[test]
fn test_position_keyframe_at_origin_skips_flex_children() {
    // A relative child of a container is positioned by flex, so its static
    // x/y is ignored and the origin-keyframe rule must not fire.
    let scene = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "container", "x": 0, "y": 0, "width": 800, "height": 400,
            "children": [{
                "type": "rect", "x": 120, "y": 40, "width": 100, "height": 100, "color": "#FFFFFF",
                "animations": [{ "property": "y", "from": 6, "to": 0, "start_sec": 0, "end_sec": 0.2 }]
            }]
        }]
    }"##,
    );
    let ws = collect_lint_warnings_structured(&scene);
    assert!(!ws.iter().any(|w| w.code == "POSITION_KEYFRAME_AT_ORIGIN"));
    assert!(ws.iter().any(|w| w.code == "FLEX_CHILD_XY_IGNORED"));
}

#[test]
fn test_flex_child_xy_ignored_warning_and_clean() {
    // Relative rect child with static x/y -> warn
    let bad_rect = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "container", "x": 0, "y": 0, "width": 800, "height": 400,
            "children": [{
                "type": "rect", "x": 120, "y": 40, "width": 100, "height": 100, "color": "#FFFFFF"
            }]
        }]
    }"##,
    );
    let ws = collect_lint_warnings_structured(&bad_rect);
    assert!(
        ws.iter()
            .any(|w| w.code == "FLEX_CHILD_XY_IGNORED" && w.fix.is_some())
    );

    // Relative circle child with static cx/cy -> warn
    let bad_circle = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "container", "x": 0, "y": 0, "width": 800, "height": 400,
            "children": [{
                "type": "circle", "cx": 150, "cy": 80, "r": 30, "color": "#FFFFFF"
            }]
        }]
    }"##,
    );
    assert!(
        collect_lint_warnings_structured(&bad_circle)
            .iter()
            .any(|w| w.code == "FLEX_CHILD_XY_IGNORED")
    );

    // Absolute child with static x/y -> clean
    let clean_abs = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "container", "x": 0, "y": 0, "width": 800, "height": 400,
            "children": [{
                "type": "rect", "position": "absolute", "x": 120, "y": 40, "width": 100, "height": 100, "color": "#FFFFFF"
            }]
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean_abs)
            .iter()
            .any(|w| w.code == "FLEX_CHILD_XY_IGNORED")
    );

    // Relative child with x=0, y=0 and AnimProperty::X (e.g., transition="pan-left") -> clean
    let clean_anim = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "container", "x": 0, "y": 0, "width": 800, "height": 400,
            "children": [{
                "type": "rect", "x": 0, "y": 0, "width": 100, "height": 100, "color": "#FFFFFF",
                "animations": [{ "property": "x", "from": -40, "to": 0, "start_sec": 0, "end_sec": 0.5 }]
            }]
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean_anim)
            .iter()
            .any(|w| w.code == "FLEX_CHILD_XY_IGNORED")
    );
}

#[test]
fn test_audio_missing_trim_end_warning_and_clean() {
    let bad = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 10.0 },
        "audio": [{ "src": "voiceover.mp3" }],
        "layers": []
    }"##,
    );
    let ws = collect_lint_warnings_structured(&bad);
    let w = ws
        .iter()
        .find(|w| w.code == "AUDIO_MISSING_TRIM_END")
        .expect("expected AUDIO_MISSING_TRIM_END");
    assert_eq!(w.path, "audio[0]");
    assert!(w.fix.is_some());

    let clean = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 10.0 },
        "audio": [{ "src": "voiceover.mp3", "trim_end_sec": 10.0 }],
        "layers": []
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean)
            .iter()
            .any(|w| w.code == "AUDIO_MISSING_TRIM_END")
    );
}

#[test]
fn test_text_anchor_vs_align_warning_and_clean() {
    let bad = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "content": "Subtitle line", "x": 640, "y": 600,
            "font_size": 36, "color": "#FFFFFF", "max_width": 900, "anchor": "bottom_center"
        }]
    }"##,
    );
    let ws = collect_lint_warnings_structured(&bad);
    assert!(
        ws.iter()
            .any(|w| w.code == "TEXT_ANCHOR_VS_ALIGN" && w.fix.is_some())
    );

    let clean_aligned = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "content": "Subtitle line", "x": 640, "y": 600,
            "font_size": 36, "color": "#FFFFFF", "max_width": 900,
            "anchor": "center", "text_align": "center"
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean_aligned)
            .iter()
            .any(|w| w.code == "TEXT_ANCHOR_VS_ALIGN")
    );

    let clean_no_max_width = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "content": "Short title", "x": 640, "y": 360,
            "font_size": 36, "color": "#FFFFFF", "anchor": "center"
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean_no_max_width)
            .iter()
            .any(|w| w.code == "TEXT_ANCHOR_VS_ALIGN")
    );
}

#[test]
fn test_text_align_needs_max_width_warning_and_clean() {
    // Root text with text_align="center" and default top_left anchor, no max_width -> warn
    let bad_center = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "content": "Headline", "x": 640, "y": 200,
            "font_size": 48, "color": "#FFFFFF", "text_align": "center"
        }]
    }"##,
    );
    assert!(
        collect_lint_warnings_structured(&bad_center)
            .iter()
            .any(|w| w.code == "TEXT_ALIGN_NEEDS_MAX_WIDTH" && w.fix.is_some())
    );

    // Root text with text_align="right" and default top_left anchor, no max_width -> warn
    let bad_right = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "content": "Caption", "x": 1200, "y": 200,
            "font_size": 36, "color": "#FFFFFF", "text_align": "right"
        }]
    }"##,
    );
    assert!(
        collect_lint_warnings_structured(&bad_right)
            .iter()
            .any(|w| w.code == "TEXT_ALIGN_NEEDS_MAX_WIDTH")
    );

    // Root text with text_align="center" AND matching anchor="center" -> clean
    let clean_anchor = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "content": "Headline", "x": 640, "y": 200,
            "font_size": 48, "color": "#FFFFFF", "anchor": "center", "text_align": "center"
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean_anchor)
            .iter()
            .any(|w| w.code == "TEXT_ALIGN_NEEDS_MAX_WIDTH")
    );

    // Root text with text_align="center" AND max_width -> clean
    let clean_box = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "text", "content": "Headline", "x": 190, "y": 200,
            "font_size": 48, "color": "#FFFFFF", "max_width": 900, "text_align": "center"
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean_box)
            .iter()
            .any(|w| w.code == "TEXT_ALIGN_NEEDS_MAX_WIDTH")
    );
}

#[test]
fn test_svg_missing_viewbox_warning_and_clean() {
    // Inline SVG with width/height and no viewBox -> warn
    let bad = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "svg", "x": 0, "y": 0, "width": 400, "height": 400,
            "src": "  <?xml version=\"1.0\"?>\n<svg width=\"100\" height=\"100\"><rect width=\"100\" height=\"100\"/></svg>"
        }]
    }"##,
    );
    assert!(
        collect_lint_warnings_structured(&bad)
            .iter()
            .any(|w| w.code == "SVG_MISSING_VIEWBOX" && w.fix.is_some())
    );

    // Lowercase viewbox= on opening tag -> still warn (case-sensitive)
    let bad_case = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "svg", "x": 0, "y": 0, "width": 400,
            "src": "<svg viewbox=\"0 0 100 100\"><rect width=\"100\" height=\"100\"/></svg>"
        }]
    }"##,
    );
    assert!(
        collect_lint_warnings_structured(&bad_case)
            .iter()
            .any(|w| w.code == "SVG_MISSING_VIEWBOX")
    );

    // viewBox only on a child element, not opening <svg> tag -> still warn
    let bad_child_vb = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "svg", "x": 0, "y": 0, "width": 400, "height": 400,
            "src": "<svg><symbol viewBox=\"0 0 10 10\"/></svg>"
        }]
    }"##,
    );
    assert!(
        collect_lint_warnings_structured(&bad_child_vb)
            .iter()
            .any(|w| w.code == "SVG_MISSING_VIEWBOX")
    );

    // Proper camelCase viewBox on opening <svg> tag -> clean
    let clean = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "svg", "x": 0, "y": 0, "width": 400, "height": 400,
            "src": "<svg viewBox=\"0 0 100 100\"><rect width=\"100\" height=\"100\"/></svg>"
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean)
            .iter()
            .any(|w| w.code == "SVG_MISSING_VIEWBOX")
    );

    // File path SVG (not inline) -> clean
    let clean_file = parse_scene(
        r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0 },
        "layers": [{
            "type": "svg", "x": 0, "y": 0, "width": 400, "height": 400,
            "src": "assets/logo.svg"
        }]
    }"##,
    );
    assert!(
        !collect_lint_warnings_structured(&clean_file)
            .iter()
            .any(|w| w.code == "SVG_MISSING_VIEWBOX")
    );
}

#[test]
fn test_radial_gradient_cx_cy_r_fx_fy_passes_unknown_field_validation() {
    let raw = r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 2.0 },
        "layers": [{
            "type": "rect", "x": 0, "y": 0, "width": 1280, "height": 720, "color": "#130904",
            "gradient": {
                "type": "radial", "cx": 0.45, "cy": 0.52, "r": 0.68, "fx": 0.48, "fy": 0.50,
                "stops": [
                    { "offset": 0.0, "color": "#CF9B59" },
                    { "offset": 1.0, "color": "#130904" }
                ]
            }
        }]
    }"##;
    validate_no_unknown_fields(raw).expect("radial gradient cx/cy/r/fx/fy must be accepted");
}
