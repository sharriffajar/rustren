use crate::assets::AssetStore;
use crate::capabilities::{CapabilityRegistry, validate_scene_capabilities};
use crate::renderer::render_frame;
use crate::schema::Scene;

fn render_json_frame(json: &str, frame_idx: u32) -> Vec<u8> {
    let scene: Scene = serde_json::from_str(json).expect("valid scene json");
    validate_scene_capabilities(&scene).expect("compatible schema_version");
    let assets = AssetStore::load_for_scene(&scene, std::path::Path::new(".rustren_cache"))
        .expect("load_for_scene ok");
    render_frame(&scene, &assets, frame_idx).expect("render_frame ok")
}

fn pixel_at(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [buf[idx], buf[idx + 1], buf[idx + 2], buf[idx + 3]]
}

/// Guards against `schema.json` drifting from the renderer's accepted fields.
/// If this fails, update the corresponding `$defs` entry in `schema.json`
/// (or `lint::LAYER_KIND_FIELDS` / `lint::COMMON_LAYER_FIELDS`).
#[test]
fn test_schema_field_parity_matches_lint() {
    let schema: serde_json::Value = serde_json::from_str(include_str!("../schema.json"))
        .expect("schema.json must be valid JSON");
    let defs = schema["$defs"]
        .as_object()
        .expect("$defs must be an object");

    let def_for_kind = |kind: &str| -> &'static str {
        match kind {
            "container" => "ContainerLayer",
            "rect" => "RectLayer",
            "circle" => "CircleLayer",
            "text" => "TextLayer",
            "svg" => "SvgLayer",
            "image" => "ImageLayer",
            "video" => "VideoLayer",
            "waveform" => "WaveformLayer",
            "lottie" => "LottieLayer",
            "particles" => "ParticlesLayer",
            "caption" => "CaptionLayer",
            "path" => "PathLayer",
            "mesh3d" => "Mesh3dLayer",
            "include" => "IncludeLayer",
            other => panic!("no schema $def mapping for layer kind '{other}'"),
        }
    };

    for (kind, extra) in crate::lint::LAYER_KIND_FIELDS {
        let def_name = def_for_kind(kind);
        let def = defs
            .get(def_name)
            .unwrap_or_else(|| panic!("schema.json missing $defs/{def_name}"));
        assert_eq!(
            def["properties"]["type"]["const"], *kind,
            "$defs/{def_name} must constrain type = \"{kind}\""
        );
        let props = def["properties"].as_object().expect("properties object");

        let expected: std::collections::BTreeSet<&str> = if *kind == "include" {
            // `include` is expanded into other layers before deserialization, so
            // only its own keys are meaningful; `type` + `animations` are the
            // structural keys, common layer fields are tolerated by the validator.
            extra
                .iter()
                .copied()
                .chain(["type", "animations"])
                .collect()
        } else {
            crate::lint::COMMON_LAYER_FIELDS
                .iter()
                .chain(extra.iter())
                .copied()
                .collect()
        };
        let actual: std::collections::BTreeSet<&str> = props.keys().map(|k| k.as_str()).collect();

        let missing_from_schema: Vec<_> = expected.difference(&actual).collect();
        let extra_in_schema: Vec<_> = actual.difference(&expected).collect();
        assert!(
            missing_from_schema.is_empty() && extra_in_schema.is_empty(),
            "$defs/{def_name} ({kind}) drifted from lint fields.\n  missing in schema.json: {missing_from_schema:?}\n  only in schema.json: {extra_in_schema:?}"
        );
    }

    // Animation property list must cover the schema enum and vice versa.
    let schema_props: std::collections::BTreeSet<&str> =
        defs["Animation"]["properties"]["property"]["enum"]
            .as_array()
            .expect("animation property enum")
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
    let mut lint_props: std::collections::BTreeSet<&str> =
        crate::schema::ANIM_PROPERTY_NAMES.iter().copied().collect();
    lint_props.extend(["background", "z"]);
    assert_eq!(
        schema_props, lint_props,
        "schema.json Animation.property enum drifted from AnimProperty"
    );
}

/// Guards against `SKILL.md` drifting from the code. If this fails, update the
/// `metadata:` block in SKILL.md (and its changelog) after reviewing the skill content.
#[test]
fn test_skill_md_versions_match_code() {
    let skill = include_str!("../SKILL.md");
    let front = skill
        .strip_prefix("---\n")
        .or_else(|| skill.strip_prefix("---\r\n"))
        .and_then(|rest| rest.split("\n---").next())
        .expect("SKILL.md must start with a --- frontmatter block");

    let field = |key: &str| -> String {
        front
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix(&format!("{key}:")))
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_else(|| panic!("SKILL.md frontmatter missing `{key}`"))
    };

    assert_eq!(
        field("rustren_version"),
        env!("CARGO_PKG_VERSION"),
        "SKILL.md metadata.rustren_version is stale vs Cargo.toml version"
    );
    assert_eq!(
        field("schema_version"),
        crate::capabilities::SCHEMA_VERSION,
        "SKILL.md metadata.schema_version is stale vs capabilities::SCHEMA_VERSION"
    );
    assert_eq!(
        field("renderer_version"),
        crate::capabilities::RENDERER_VERSION,
        "SKILL.md metadata.renderer_version is stale vs capabilities::RENDERER_VERSION"
    );

    let skill_version = field("skill_version");
    assert!(
        skill.contains(&format!("**{skill_version}**")),
        "SKILL.md changelog has no entry for skill_version {skill_version}"
    );
}

#[test]
fn test_schema_md_versions_match_code() {
    let doc = include_str!("../SCHEMA.md");
    let first_line = doc.lines().next().unwrap_or("");
    let expected_header = format!("(v{})", crate::capabilities::SCHEMA_VERSION);
    assert!(
        first_line.contains(&expected_header),
        "SCHEMA.md header `{first_line}` is stale vs capabilities::SCHEMA_VERSION (`{expected_header}`)"
    );
    assert!(
        doc.contains(&format!(
            "`schema_version: \"{}\"`",
            crate::capabilities::SCHEMA_VERSION
        )),
        "SCHEMA.md capabilities note is stale vs capabilities::SCHEMA_VERSION"
    );
    assert!(
        doc.contains(&format!(
            "`renderer_version: \"{}\"`",
            crate::capabilities::RENDERER_VERSION
        )),
        "SCHEMA.md capabilities note is stale vs capabilities::RENDERER_VERSION"
    );
}

#[test]
fn test_schema_and_capabilities_alignment() {
    let schema_raw = include_str!("../schema.json");
    let schema_val: serde_json::Value =
        serde_json::from_str(schema_raw).expect("schema.json must be valid JSON");
    assert_eq!(schema_val["title"], "RustrenScene");

    let reg = CapabilityRegistry::current();
    assert_eq!(reg.renderer_version, "1.2");
    assert_eq!(reg.schema_version, "1.2");
    assert!(reg.capabilities.elements.container);
    assert!(reg.capabilities.elements.rect);
    assert!(reg.capabilities.elements.circle);
    assert!(reg.capabilities.elements.text);
    assert!(reg.capabilities.elements.svg);
    assert!(reg.capabilities.elements.image);
    assert!(reg.capabilities.elements.video);
    assert!(reg.capabilities.media.video);
    assert!(reg.capabilities.animation.color_interpolation);
    assert!(reg.capabilities.animation.path_animation);
    assert!(reg.capabilities.animation.stroke_animation);
    assert!(reg.capabilities.animation.cubic_bezier);
    assert!(reg.capabilities.styles.clip);
    assert!(reg.capabilities.animation.custom_spring);
    assert!(reg.capabilities.animation.repeat);
    assert!(reg.capabilities.animation.yoyo);
    assert!(reg.capabilities.effects.blur);
    assert!(reg.capabilities.effects.box_shadow);
    assert!(reg.capabilities.effects.blend_mode);
    assert!(reg.capabilities.typography.rich_text);
    assert!(reg.capabilities.typography.letter_spacing);
    assert!(reg.capabilities.timeline.local_timeline);
    assert!(reg.capabilities.timeline.series_sequencing);
    assert!(reg.capabilities.timeline.transition_overlap);
    assert!(reg.capabilities.elements.particles);
    assert!(reg.capabilities.animation.properties.contains(&"z_index"));
    assert!(reg.capabilities.animation.properties.contains(&"rotate_x"));
    assert!(reg.capabilities.animation.properties.contains(&"volume"));
}

#[test]
fn test_version_compatibility_gate() {
    let v10 = r#"{"schema_version":"1.0","canvas":{"width":64,"height":64,"fps":30,"duration_secs":1.0},"layers":[]}"#;
    let v11 = r#"{"schema_version":"1.1","canvas":{"width":64,"height":64,"fps":30,"duration_secs":1.0},"layers":[]}"#;
    let v20 = r#"{"schema_version":"2.0","canvas":{"width":64,"height":64,"fps":30,"duration_secs":1.0},"layers":[]}"#;

    let s10: Scene = serde_json::from_str(v10).unwrap();
    let s11: Scene = serde_json::from_str(v11).unwrap();
    let s20: Scene = serde_json::from_str(v20).unwrap();

    assert!(validate_scene_capabilities(&s10).is_ok());
    assert!(validate_scene_capabilities(&s11).is_ok());
    assert!(validate_scene_capabilities(&s20).is_err());
}

#[test]
fn test_conformance_container_auto_size_renders_pixels() {
    let json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "container",
                "position": "absolute",
                "x": 10,
                "y": 10,
                "background": "#00FF00",
                "layout": { "direction": "row", "padding": 5 },
                "children": [
                    { "type": "rect", "width": 20, "height": 20, "color": "#FF0000" }
                ]
            }
        ]
    }"##;
    let buf = render_json_frame(json, 0);
    // Padding area should be green, inner rect should be red
    assert_eq!(pixel_at(&buf, 100, 12, 12), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&buf, 100, 20, 20), [255, 0, 0, 255]);
}

#[test]
fn test_conformance_container_clip_prevents_overflow() {
    let json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 120, "height": 60, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "container",
                "position": "absolute",
                "x": 20,
                "y": 20,
                "width": 40,
                "height": 20,
                "clip": true,
                "children": [
                    { "type": "rect", "position": "absolute", "x": 0, "y": 0, "width": 90, "height": 20, "color": "#FF0000" }
                ]
            }
        ]
    }"##;
    let buf = render_json_frame(json, 0);
    // Inside clip [20..60) is red; outside clip at x=70 is black background
    assert_eq!(pixel_at(&buf, 120, 30, 30), [255, 0, 0, 255]);
    assert_eq!(pixel_at(&buf, 120, 70, 30), [0, 0, 0, 255]);
}

#[test]
fn test_conformance_cascade_opacity() {
    let make_scene = |cascade: bool| {
        format!(
            r##"{{
                "schema_version": "1.1",
                "canvas": {{ "width": 60, "height": 60, "fps": 30, "duration_secs": 1.0, "background": "#000000" }},
                "layers": [
                    {{
                        "type": "container",
                        "position": "absolute",
                        "x": 0, "y": 0, "width": 60, "height": 60,
                        "opacity": 0.5,
                        "cascade_opacity": {cascade},
                        "children": [
                            {{ "type": "rect", "position": "absolute", "x": 10, "y": 10, "width": 20, "height": 20, "color": "#FFFFFF" }}
                        ]
                    }}
                ]
            }}"##
        )
    };
    let buf_no = render_json_frame(&make_scene(false), 0);
    let buf_yes = render_json_frame(&make_scene(true), 0);
    assert_eq!(pixel_at(&buf_no, 60, 15, 15)[0], 255);
    assert!(pixel_at(&buf_yes, 60, 15, 15)[0] < 140);
}

#[test]
fn test_conformance_determinism_complex_scene() {
    let json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 160, "height": 160, "fps": 30, "duration_secs": 2.0, "background": "#050811" },
        "layers": [
            {
                "type": "container",
                "position": "absolute",
                "x": 20, "y": 20, "width": 120, "height": 120,
                "background": "#0F172A",
                "radius": 16,
                "clip": true,
                "cascade_opacity": true,
                "rotation": 15.0,
                "scale": 0.9,
                "layout": { "direction": "column", "gap": 8, "padding": 12 },
                "animations": [
                    { "property": "scale", "from": 0.8, "to": 1.1, "start_sec": 0.0, "end_sec": 0.5, "easing": "spring", "spring": { "stiffness": 150, "damping": 12, "mass": 1.0 } }
                ],
                "children": [
                    { "type": "circle", "r": 10, "color": "#22D3EE", "animations": [
                        { "property": "scale", "from": 0.7, "to": 1.3, "start_sec": 0.0, "end_sec": 0.5, "easing": "ease_in_out", "repeat": "infinite", "yoyo": true }
                    ]},
                    { "type": "text", "content": "OK", "font_size": 28, "color": "#F8FAFC", "max_width": 96 }
                ]
            }
        ]
    }"##;
    let frame_a = render_json_frame(json, 15);
    let frame_b = render_json_frame(json, 15);
    assert_eq!(
        frame_a, frame_b,
        "render_frame must be byte-for-byte deterministic"
    );
}

#[test]
fn test_conformance_blur_and_shadow() {
    let json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "rect",
                "position": "absolute",
                "x": 20, "y": 20, "width": 30, "height": 30,
                "color": "#FFFFFF",
                "blur": 6.0,
                "shadow": { "color": "#FF0000FF", "offset_x": 15, "offset_y": 15, "blur": 4.0 }
            }
        ]
    }"##;
    let buf = render_json_frame(json, 0);
    // Shadow offset (x=55, y=55) should have red channel > 0
    let sh_px = pixel_at(&buf, 100, 55, 55);
    assert!(sh_px[0] > 0, "expected shadow red pixel, got {sh_px:?}");
    // Blurred edge just outside rect (x=18, y=35) should be > 0 due to blur
    let blur_px = pixel_at(&buf, 100, 18, 35);
    assert!(
        blur_px[0] > 0,
        "expected blurred edge pixel, got {blur_px:?}"
    );
}

#[test]
fn test_conformance_blend_mode_difference() {
    let json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 60, "height": 60, "fps": 30, "duration_secs": 1.0, "background": "#FFFFFF" },
        "layers": [
            {
                "type": "rect",
                "position": "absolute",
                "x": 10, "y": 10, "width": 40, "height": 40,
                "color": "#FFFFFF",
                "blend_mode": "difference"
            }
        ]
    }"##;
    let buf = render_json_frame(json, 0);
    // White difference White == Black
    assert_eq!(pixel_at(&buf, 60, 20, 20), [0, 0, 0, 255]);
}

#[test]
fn test_conformance_rich_text_and_letter_spacing() {
    let json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 300, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "text",
                "position": "absolute",
                "x": 10, "y": 20,
                "font_size": 36,
                "letter_spacing": 6.0,
                "max_width": 280,
                "spans": [
                    { "text": "HI ", "color": "#FF0000", "font_weight": "bold" },
                    { "text": "WORLD", "color": "#00FF00" }
                ]
            }
        ]
    }"##;
    let buf = render_json_frame(json, 0);
    let has_red = buf
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[0] > 180 && p[1] < 50);
    let has_green = buf
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[1] > 180 && p[0] < 50);
    assert!(
        has_red && has_green,
        "expected both red and green rich text spans"
    );
}

#[test]
fn test_conformance_timeline_local_and_series() {
    let json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 80, "height": 80, "fps": 10, "duration_secs": 3.0, "background": "#000000" },
        "layers": [
            {
                "type": "container",
                "position": "absolute",
                "x": 0, "y": 0, "width": 80, "height": 80,
                "start_sec": 0.5,
                "duration_secs": 2.5,
                "timeline": "series",
                "children": [
                    {
                        "type": "rect",
                        "position": "absolute",
                        "x": 10, "y": 10, "width": 20, "height": 20,
                        "color": "#FF0000",
                        "duration_secs": 1.0
                    },
                    {
                        "type": "rect",
                        "position": "absolute",
                        "x": 40, "y": 10, "width": 20, "height": 20,
                        "color": "#00FF00",
                        "duration_secs": 1.0,
                        "overlap_secs": 0.2
                    }
                ]
            }
        ]
    }"##;
    // Frame 0 (t=0.0s): before container start_sec=0.5 -> both black
    let f0 = render_json_frame(json, 0);
    assert_eq!(pixel_at(&f0, 80, 15, 15), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&f0, 80, 45, 15), [0, 0, 0, 255]);

    // Frame 8 (t=0.8s, local_t=0.3s): only first child (red) is active
    let f8 = render_json_frame(json, 8);
    assert_eq!(pixel_at(&f8, 80, 15, 15), [255, 0, 0, 255]);
    assert_eq!(pixel_at(&f8, 80, 45, 15), [0, 0, 0, 255]);

    // Frame 14 (t=1.4s, local_t=0.9s): overlap window [0.8..1.0], both red and green active!
    let f14 = render_json_frame(json, 14);
    assert_eq!(pixel_at(&f14, 80, 15, 15), [255, 0, 0, 255]);
    assert_eq!(pixel_at(&f14, 80, 45, 15), [0, 255, 0, 255]);

    // Frame 18 (t=1.8s, local_t=1.3s): only second child (green) is active
    let f18 = render_json_frame(json, 18);
    assert_eq!(pixel_at(&f18, 80, 15, 15), [0, 0, 0, 255]);
    assert_eq!(pixel_at(&f18, 80, 45, 15), [0, 255, 0, 255]);
}

#[test]
fn test_conformance_video_layer_decode_and_trim() {
    let tmp_video = std::env::temp_dir().join("rustren_conformance_test_video.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=32x32:d=0.5:r=10",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=32x32:d=0.5:r=10",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            tmp_video.to_str().unwrap(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("ffmpeg must be available for video conformance test");
    assert!(status.success(), "ffmpeg failed to generate test video");

    let video_path = tmp_video.to_string_lossy().replace('\\', "/");
    let json_untreated = format!(
        r#"{{
        "canvas": {{ "width": 32, "height": 32, "fps": 10, "duration_secs": 1.0 }},
        "layers": [
            {{ "type": "video", "src": "{video_path}", "x": 0, "y": 0, "width": 32, "height": 32 }}
        ]
    }}"#
    );
    let json_trimmed = format!(
        r#"{{
        "canvas": {{ "width": 32, "height": 32, "fps": 10, "duration_secs": 1.0 }},
        "layers": [
            {{ "type": "video", "src": "{video_path}", "x": 0, "y": 0, "width": 32, "height": 32, "trim_start_sec": 0.6, "playback_rate": 1.0, "muted": true }}
        ]
    }}"#
    );

    // Frame 0 without trim -> red-dominant
    let f0_raw = render_json_frame(&json_untreated, 0);
    let p_raw = pixel_at(&f0_raw, 32, 16, 16);
    assert!(
        p_raw[0] > 200 && p_raw[2] < 50,
        "expected red pixel, got {:?}",
        p_raw
    );

    // Frame 0 with trim_start_sec=0.6 -> blue-dominant
    let f0_trim_a = render_json_frame(&json_trimmed, 0);
    let f0_trim_b = render_json_frame(&json_trimmed, 0);
    assert_eq!(
        f0_trim_a, f0_trim_b,
        "video frame rendering must be deterministic"
    );
    let p_trim = pixel_at(&f0_trim_a, 32, 16, 16);
    assert!(
        p_trim[2] > 200 && p_trim[0] < 50,
        "expected blue pixel after trim, got {:?}",
        p_trim
    );

    let _ = std::fs::remove_file(&tmp_video);
}

#[test]
fn test_conformance_color_interpolation_and_cubic_bezier() {
    let json = r##"{
        "canvas": { "width": 20, "height": 20, "fps": 10, "duration_secs": 1.0 },
        "layers": [
            {
                "type": "rect",
                "x": 0, "y": 0, "width": 20, "height": 20,
                "color": "#ff0000",
                "animations": [
                    {
                        "property": "color",
                        "from": "#ff0000",
                        "to": "#0000ff",
                        "start_sec": 0.0,
                        "end_sec": 1.0,
                        "easing": "cubic_bezier",
                        "bezier": [0.0, 0.0, 1.0, 1.0]
                    }
                ]
            }
        ]
    }"##;

    let f0 = render_json_frame(json, 0);
    assert_eq!(pixel_at(&f0, 20, 10, 10), [255, 0, 0, 255]);

    let f5_a = render_json_frame(json, 5);
    let f5_b = render_json_frame(json, 5);
    assert_eq!(f5_a, f5_b, "color interpolation must be deterministic");
    let p5 = pixel_at(&f5_a, 20, 10, 10);
    assert!(
        (p5[0] as i32 - 128).abs() <= 2 && p5[1] == 0 && (p5[2] as i32 - 128).abs() <= 2,
        "expected purple midpoint ~[128,0,128,255], got {:?}",
        p5
    );

    let f10 = render_json_frame(json, 10);
    assert_eq!(pixel_at(&f10, 20, 10, 10), [0, 0, 255, 255]);
}

#[test]
fn test_conformance_svg_path_and_rect_stroke_animation() {
    let tmp_svg = std::env::temp_dir().join("rustren_conformance_path.svg");
    std::fs::write(
        &tmp_svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="20">
            <path d="M 0 10 L 100 10" stroke="#00ff00" stroke-width="6" fill="none"/>
        </svg>"##,
    )
    .unwrap();
    let svg_path = tmp_svg.to_string_lossy().replace('\\', "/");

    let json_svg = format!(
        r##"{{
        "canvas": {{ "width": 100, "height": 20, "fps": 10, "duration_secs": 1.0 }},
        "layers": [
            {{
                "type": "svg",
                "src": "{svg_path}",
                "x": 0, "y": 0, "width": 100, "height": 20,
                "path_progress": 0.0,
                "animations": [
                    {{ "property": "path_progress", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0, "easing": "linear" }}
                ]
            }}
        ]
    }}"##
    );

    let f5 = render_json_frame(&json_svg, 5);
    assert_eq!(pixel_at(&f5, 100, 25, 10), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&f5, 100, 75, 10), [0, 0, 0, 255]);

    let f10 = render_json_frame(&json_svg, 10);
    assert_eq!(pixel_at(&f10, 100, 25, 10), [0, 255, 0, 255]);
    assert_eq!(pixel_at(&f10, 100, 75, 10), [0, 255, 0, 255]);

    let _ = std::fs::remove_file(&tmp_svg);

    // Rect border stroke animation (path_progress = 0.25 draws top edge, not bottom edge)
    let json_rect = r##"{
        "canvas": { "width": 40, "height": 40, "fps": 10, "duration_secs": 1.0 },
        "layers": [
            {
                "type": "rect",
                "x": 5, "y": 5, "width": 30, "height": 30,
                "color": "#00000000",
                "border_color": "#ff0000",
                "border_width": 4.0,
                "path_progress": 0.25
            }
        ]
    }"##;
    let fr = render_json_frame(json_rect, 0);
    assert_eq!(pixel_at(&fr, 40, 20, 5), [255, 0, 0, 255]);
    assert_eq!(pixel_at(&fr, 40, 20, 35), [0, 0, 0, 255]);
}

#[test]
fn test_conformance_circle_absolute_cx_inside_container_and_svg_gradient_progress() {
    // 1. Circle absolute inside container at x=50, y=50 with cx animated 10 -> 30
    let json_circle = r##"{
        "canvas": { "width": 100, "height": 100, "fps": 10, "duration_secs": 1.0 },
        "layers": [
            {
                "type": "container",
                "x": 50, "y": 50, "width": 50, "height": 50,
                "children": [
                    {
                        "type": "circle",
                        "position": "absolute",
                        "cx": 10, "cy": 25, "r": 5,
                        "color": "#ff0000",
                        "animations": [
                            { "property": "cx", "from": 10.0, "to": 30.0, "start_sec": 0.0, "end_sec": 1.0, "easing": "linear" }
                        ]
                    }
                ]
            }
        ]
    }"##;
    let f10 = render_json_frame(json_circle, 10);
    // At t=1.0s, circle center should be at (50+30=80, 50+25=75), NOT (30, 75)
    assert_eq!(pixel_at(&f10, 100, 80, 75), [255, 0, 0, 255]);
    assert_eq!(pixel_at(&f10, 100, 30, 75), [0, 0, 0, 255]);

    // 2. SVG with linearGradient fill + path_progress=0.5 still renders gradient fill
    let tmp_svg = std::env::temp_dir().join("rustren_conformance_grad_svg.svg");
    std::fs::write(
        &tmp_svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40">
            <defs>
                <linearGradient id="g" x1="0" y1="0" x2="1" y2="0">
                    <stop offset="0%" stop-color="#00ff00"/>
                    <stop offset="100%" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <path d="M 0 0 L 40 0 L 40 40 L 0 40 Z" fill="url(#g)" stroke="#ffffff" stroke-width="2"/>
        </svg>"##,
    )
    .unwrap();
    let svg_path = tmp_svg.to_string_lossy().replace('\\', "/");
    let json_svg = format!(
        r##"{{
        "canvas": {{ "width": 40, "height": 40, "fps": 10, "duration_secs": 1.0 }},
        "layers": [
            {{ "type": "svg", "src": "{svg_path}", "x": 0, "y": 0, "width": 40, "height": 40, "path_progress": 0.5 }}
        ]
    }}"##
    );
    let f_svg = render_json_frame(&json_svg, 0);
    let p_mid = pixel_at(&f_svg, 40, 20, 20);
    assert!(
        p_mid[1] > 100 && p_mid[2] > 100,
        "expected green-blue gradient fill, got {:?}",
        p_mid
    );
    let _ = std::fs::remove_file(&tmp_svg);
}

#[test]
fn test_schema_md_examples_parse_and_validate() {
    let schema_json: serde_json::Value = serde_json::from_str(include_str!("../schema.json"))
        .expect("schema.json must be valid JSON");
    assert!(
        schema_json.get("properties").is_some(),
        "schema.json missing properties"
    );

    let md = include_str!("../SCHEMA.md").replace("\r\n", "\n");
    let mut rest = md.as_str();
    let mut checked = 0usize;
    while let Some(start) = rest.find("```json\n") {
        let after = &rest[start + "```json\n".len()..];
        let Some(end) = after.find("```") else {
            break;
        };
        let block = after[..end].trim();
        rest = &after[end + 3..];
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(block)
            && val.get("canvas").is_some()
            && val.get("layers").is_some()
        {
            crate::lint::validate_no_unknown_fields(block).unwrap_or_else(|e| {
                panic!("SCHEMA.md example #{checked} has unknown field: {e}\n{block}")
            });
            let scene: crate::schema::Scene = serde_json::from_value(val).unwrap_or_else(|e| {
                panic!("SCHEMA.md example #{checked} failed to parse: {e}\n{block}")
            });
            crate::capabilities::validate_scene_capabilities(&scene).unwrap_or_else(|e| {
                panic!("SCHEMA.md example #{checked} failed capability validation: {e}")
            });
            checked += 1;
        }
    }
    assert!(
        checked >= 1,
        "Expected at least 1 complete scene JSON example in SCHEMA.md"
    );
}

#[test]
fn test_smart_lint_grouping_contrast_and_bounds() {
    // Landscape scene: 16px should NOT warn, but 10px x5 should group into 1 summary line,
    // plus low-contrast text on blue rect and off-canvas rect should warn.
    let json = r##"{
        "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0, "background": "#2D4AF2" },
        "layers": [
            { "type": "rect", "x": 2000, "y": 100, "width": 100, "height": 100, "color": "#FFFFFF" },
            { "type": "text", "x": 100, "y": 100, "font_size": 16, "color": "#FFFFFF", "content": "HUD OK" },
            { "type": "text", "x": 100, "y": 140, "font_size": 16, "color": "#3344EE", "content": "Low contrast" },
            { "type": "text", "x": 100, "y": 200, "font_size": 10, "color": "#FFFFFF", "content": "tiny1" },
            { "type": "text", "x": 100, "y": 220, "font_size": 10, "color": "#FFFFFF", "content": "tiny2" },
            { "type": "text", "x": 100, "y": 240, "font_size": 10, "color": "#FFFFFF", "content": "tiny3" },
            { "type": "text", "x": 100, "y": 260, "font_size": 10, "color": "#FFFFFF", "content": "tiny4" }
        ]
    }"##;
    let scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    let warnings = crate::lint::collect_lint_warnings(&scene);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("4 layers have font_size < 14px")),
        "expected grouped font_size warning, got {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("low contrast")),
        "expected low contrast warning, got {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("outside canvas bounds")),
        "expected out of canvas warning, got {warnings:?}"
    );
    assert!(
        !warnings.iter().any(|w| w.contains("layers[1]")),
        "16px HUD in landscape should not warn: {warnings:?}"
    );

    // Grouped warnings must expose every offending path, not just the first.
    let structured = crate::lint::collect_lint_warnings_structured(&scene);
    let font = structured
        .iter()
        .find(|w| w.code == "font_size")
        .expect("font_size warning");
    assert_eq!(font.affected_paths.len(), 4, "{font:?}");
    assert!(font.affected_paths.iter().all(|p| p.starts_with("layers[")));
    assert_eq!(font.path, font.affected_paths[0]);
    // Single-node warnings keep `path` only, with no duplicate list.
    assert!(
        structured
            .iter()
            .any(|w| w.code == "out_of_canvas" && w.affected_paths.is_empty())
    );
}

#[test]
fn test_layout_inspection_and_snapshot_at_time() {
    let json = r##"{
        "canvas": { "width": 320, "height": 180, "fps": 30, "duration_secs": 2.0, "background": "#101010" },
        "layers": [
            {
                "type": "container",
                "name": "root",
                "x": 0,
                "y": 0,
                "width": 320,
                "height": 180,
                "children": [
                    {
                        "type": "text",
                        "name": "title",
                        "x": 40,
                        "y": 60,
                        "font_size": 32,
                        "color": "#FFFFFF",
                        "content": "rustren",
                        "position": "absolute"
                    }
                ]
            }
        ]
    }"##;
    let scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();
    let layout = crate::renderer::inspect_layout_at_time(&scene, &assets, 0.5).unwrap();
    assert_eq!(layout.len(), 1);
    assert_eq!(layout[0].children.len(), 1);
    let title = &layout[0].children[0];
    assert_eq!(title.x, 40.0);
    assert_eq!(title.y, 60.0);
    let measured = title
        .text_measured
        .as_ref()
        .expect("text_measured must be present");
    assert!(measured.width > 20.0 && measured.height > 20.0);

    let frame = crate::renderer::render_frame_at_time(&scene, &assets, 0.5).unwrap();
    assert_eq!(frame.len(), 320 * 180 * 4);
}

#[test]
fn test_tier2_anchor_skew_stagger_dynamic_and_golden_hash() {
    use sha2::{Digest, Sha256};

    let json = r##"{
        "canvas": { "width": 320, "height": 180, "fps": 30, "duration_secs": 2.0, "background": "#E9E6D3" },
        "layers": [
            {
                "type": "rect",
                "x": 160,
                "y": 90,
                "width": 80,
                "height": 60,
                "radius": 14,
                "color": "#2D4AF2",
                "anchor": "center",
                "skew_x": -12
            },
            {
                "type": "container",
                "x": 20,
                "y": 20,
                "width": 200,
                "height": 40,
                "timeline": "local",
                "stagger_secs": 0.5,
                "children": [
                    { "type": "rect", "x": 0, "y": 0, "width": 16, "height": 16, "color": "#161310", "position": "absolute" },
                    { "type": "rect", "x": 24, "y": 0, "width": 16, "height": 16, "color": "#161310", "position": "absolute" }
                ]
            },
            {
                "type": "text",
                "x": 160,
                "y": 150,
                "font_size": 20,
                "color": "#161310",
                "anchor": "center",
                "dynamic": { "mode": "typewriter", "text": "rustren", "start_sec": 0.0, "end_sec": 1.0 }
            },
            {
                "type": "text",
                "x": 280,
                "y": 20,
                "font_size": 16,
                "color": "#161310",
                "dynamic": { "mode": "timecode", "format": "mm:ss" }
            }
        ]
    }"##;

    let scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();

    // At t=0.25s, stagger child[0] is active (0.25 >= 0.0), child[1] is NOT yet active (0.25 < 0.5)
    let layout_early = crate::renderer::inspect_layout_at_time(&scene, &assets, 0.25).unwrap();
    assert_eq!(
        layout_early[1].children.len(),
        1,
        "stagger should hide child[1] at t=0.25s"
    );

    // At t=0.75s, both stagger children are active, and centered rect covers (160, 90)
    let f1 = crate::renderer::render_frame_at_time(&scene, &assets, 0.75).unwrap();
    let f2 = crate::renderer::render_frame_at_time(&scene, &assets, 0.75).unwrap();
    let h1 = format!("{:x}", Sha256::digest(&f1));
    let h2 = format!("{:x}", Sha256::digest(&f2));
    assert_eq!(
        h1, h2,
        "golden-frame determinism hash must match across renders"
    );

    let center_px = pixel_at(&f1, 320, 160, 90);
    assert!(
        center_px[2] > 200 && center_px[0] < 80,
        "centered blue rect expected at (160,90), got {:?}",
        center_px
    );
}

#[test]
fn test_unknown_field_rejected_by_strict_validation() {
    let bad = r##"{
        "canvas": { "width": 320, "height": 180, "fps": 30, "duration_secs": 1.0 },
        "layers": [
            { "type": "text", "x": 10, "y": 10, "fontSize": 24, "content": "typo" }
        ]
    }"##;
    let err = crate::lint::validate_no_unknown_fields(bad).unwrap_err();
    assert!(
        err.to_string().contains("layers[0].fontSize"),
        "unexpected error: {err}"
    );
}

#[test]
fn test_keyframes_fit_text_fx_radial_gradient_and_strict_determinism() {
    let tmp_img = std::env::temp_dir().join("rustren_conformance_fit_img.png");
    let mut img = image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 255, 0, 255]));
    img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    img.save(&tmp_img).unwrap();
    let img_path = tmp_img.to_string_lossy().replace('\\', "/");

    let json = format!(
        r##"{{
        "canvas": {{ "width": 200, "height": 200, "fps": 10, "duration_secs": 2.0, "background": "#000000" }},
        "layers": [
            {{
                "type": "rect",
                "x": 0,
                "y": 0,
                "width": 200,
                "height": 200,
                "color": "#000000",
                "gradient": {{
                    "type": "radial",
                    "stops": [
                        {{ "offset": 0.0, "color": "#FF0000" }},
                        {{ "offset": 0.5, "color": "#00FF00" }},
                        {{ "offset": 1.0, "color": "#0000FF" }}
                    ]
                }},
                "animations": [
                    {{
                        "property": "opacity",
                        "keyframes": [
                            {{ "time": 0.0, "value": 0.0 }},
                            {{ "time": 0.5, "value": 1.0, "easing": "linear" }},
                            {{ "time": 1.5, "value": 1.0 }},
                            {{ "time": 2.0, "value": 0.0 }}
                        ]
                    }}
                ]
            }},
            {{
                "type": "image",
                "x": 20,
                "y": 20,
                "width": 40,
                "height": 40,
                "src": "{img_path}",
                "fit": "contain"
            }},
            {{
                "type": "text",
                "x": 20,
                "y": 90,
                "font_size": 36,
                "max_width": 160,
                "gradient": {{ "from": "#22D3EE", "to": "#818CF8", "angle": 0 }},
                "outline": {{ "color": "#FFFFFF", "width": 2.0 }},
                "spans": [
                    {{ "text": "Hi ", "font_size": 24, "color": "#FFFFFF" }},
                    {{ "text": "Rust", "font_size": 40, "font_weight": "bold" }}
                ]
            }}
        ]
    }}"##
    );

    crate::lint::validate_no_unknown_fields(&json).unwrap();
    let scene: crate::schema::Scene = serde_json::from_str(&json).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();

    // At t=0.0s, keyframes opacity=0 -> radial rect invisible (black background)
    let f0 = crate::renderer::render_frame_at_time(&scene, &assets, 0.0).unwrap();
    assert_eq!(pixel_at(&f0, 200, 100, 100), [0, 0, 0, 255]);

    // At t=1.0s, keyframes opacity=1 -> radial center (100,100) is red, image contain keeps green at (40,40)
    let f1 = crate::renderer::render_frame_at_time(&scene, &assets, 1.0).unwrap();
    let p_rad = pixel_at(&f1, 200, 100, 100);
    assert!(
        p_rad[0] > 180 && p_rad[2] < 80,
        "expected radial red center, got {:?}",
        p_rad
    );
    let p_img = pixel_at(&f1, 200, 40, 40);
    assert!(
        p_img[1] > 200 && p_img[0] < 50,
        "expected green contained image pixel, got {:?}",
        p_img
    );

    // Strict determinism check flags empty fonts[]
    let det_warnings = crate::lint::collect_determinism_warnings(&scene);
    assert!(
        det_warnings.iter().any(|w| w.contains("fonts[] is empty")),
        "got {det_warnings:?}"
    );

    let _ = std::fs::remove_file(&tmp_img);
}

#[test]
fn diff_command_identical_and_modified() {
    let dir = std::env::temp_dir();
    let base_path = dir.join("rustren_diff_base.json");
    let same_path = dir.join("rustren_diff_same.json");
    let mod_path = dir.join("rustren_diff_mod.json");
    let out_png = dir.join("rustren_diff_out.png");
    let cache_dir = dir.join("rustren_diff_cache");

    let base_json = r##"{
        "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 1.0, "bg_color": "#000000" },
        "layers": [
            { "type": "rect", "x": 8, "y": 8, "width": 48, "height": 48, "color": "#FF0000" }
        ]
    }"##;
    let mod_json = r##"{
        "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 1.0, "bg_color": "#000000" },
        "layers": [
            { "type": "rect", "x": 8, "y": 8, "width": 48, "height": 48, "color": "#00FF00" }
        ]
    }"##;

    std::fs::write(&base_path, base_json).unwrap();
    std::fs::write(&same_path, base_json).unwrap();
    std::fs::write(&mod_path, mod_json).unwrap();

    // Identical scenes pass with threshold 0.0
    let same = crate::run_diff(&base_path, &same_path, 0.5, 0.0, None, &cache_dir).unwrap();
    assert_eq!(same.mae, 0.0);

    // Modified scene exceeds threshold 0.01 and writes a diff PNG. The caller
    // owns the verdict now, so run_diff returns the computed report.
    let report =
        crate::run_diff(&base_path, &mod_path, 0.5, 0.01, Some(&out_png), &cache_dir).unwrap();
    assert!(
        report.mae as f32 > 0.01,
        "expected a visual regression, got {report:?}"
    );
    assert!(out_png.exists(), "expected diff PNG to be written");

    let _ = std::fs::remove_file(&base_path);
    let _ = std::fs::remove_file(&same_path);
    let _ = std::fs::remove_file(&mod_path);
    let _ = std::fs::remove_file(&out_png);
}

#[test]
fn sprint6_waveform_parallel_timeline_and_audio_fade() {
    let audio_json = r##"{
        "canvas": { "width": 120, "height": 80, "fps": 30, "duration_secs": 2.0 },
        "audio": [
            {
                "src": "https://example.com/bgm.mp3",
                "volume": 0.8,
                "fade_in_secs": 0.5,
                "fade_out_secs": 0.5,
                "animations": [
                    { "property": "volume", "from": 0.8, "to": 0.2, "start_sec": 0.5, "end_sec": 1.0 }
                ]
            }
        ],
        "layers": []
    }"##;
    crate::lint::validate_no_unknown_fields(audio_json).unwrap();
    let _: crate::schema::Scene = serde_json::from_str(audio_json).unwrap();

    let json = r##"{
        "canvas": { "width": 120, "height": 80, "fps": 30, "duration_secs": 2.0 },
        "layers": [
            {
                "type": "container",
                "x": 0,
                "y": 0,
                "width": 120,
                "height": 80,
                "timeline": "parallel",
                "children": [
                    {
                        "type": "waveform",
                        "x": 10,
                        "y": 10,
                        "width": 100,
                        "height": 60,
                        "bars": 12,
                        "bar_gap": 2,
                        "color": "#00FF88",
                        "seed": 7,
                        "speed": 1.5
                    }
                ]
            }
        ]
    }"##;

    crate::lint::validate_no_unknown_fields(json).unwrap();
    let scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();
    let f0 = crate::renderer::render_frame_at_time(&scene, &assets, 0.2).unwrap();
    let f1 = crate::renderer::render_frame_at_time(&scene, &assets, 1.0).unwrap();
    assert_ne!(f0, f1, "waveform bars should animate over time");
    assert!(
        f0.iter().any(|&b| b > 0),
        "waveform should render non-black pixels"
    );
}

#[test]
fn test_p2_expression_rtl_and_composition_profile() {
    let json = r##"{
        "canvas": { "width": 200, "height": 100, "fps": 30, "duration_secs": 2.0 },
        "profiles": {
            "portrait": { "width": 1080, "height": 1920 },
            "square": { "width": 600, "height": 600 }
        },
        "layers": [
            {
                "type": "rect",
                "x": 0,
                "y": 0,
                "width": 50,
                "height": 50,
                "color": "#FF0000",
                "animations": [
                    {
                        "property": "x",
                        "expr": "clamp(lerp(val, 100, t), 10, 80)"
                    }
                ]
            },
            {
                "type": "text",
                "x": 10,
                "y": 60,
                "content": "مرحبا بالعالم",
                "direction": "rtl",
                "text_align": "start",
                "font_size": 20,
                "color": "#FFFFFF"
            },
            {
                "type": "text",
                "x": 10,
                "y": 30,
                "content": "Hello World",
                "direction": "ltr",
                "text_align": "end",
                "font_size": 20,
                "color": "#FFFFFF"
            },
            {
                "type": "lottie",
                "x": 20,
                "y": 20,
                "width": 60,
                "height": 60,
                "src": "assets/anim.json",
                "opacity": 0.8
            }
        ]
    }"##;

    crate::lint::validate_no_unknown_fields(json).unwrap();
    let mut scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    assert_eq!(scene.canvas.width, 200);

    // Test composition profile application
    scene.apply_profile("portrait").unwrap();
    assert_eq!(scene.canvas.width, 1080);
    assert_eq!(scene.canvas.height, 1920);

    // Test math expression evaluation
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();
    let f0 = crate::renderer::render_frame_at_time(&scene, &assets, 0.0).unwrap();
    let f1 = crate::renderer::render_frame_at_time(&scene, &assets, 1.0).unwrap();
    assert_ne!(
        f0, f1,
        "expression animation should change frames over time"
    );

    // Also verify helper functions directly
    let v_lerp = crate::animation::eval_math_expression("lerp(0, 100, 0.5)", 0.0, 0.0).unwrap();
    assert!((v_lerp - 50.0).abs() < 1e-4);

    let v_clamp = crate::animation::eval_math_expression("clamp(150, 0, 100)", 0.0, 0.0).unwrap();
    assert!((v_clamp - 100.0).abs() < 1e-4);

    let v_smooth =
        crate::animation::eval_math_expression("smoothstep(0, 1, 0.5)", 0.0, 0.0).unwrap();
    assert!((v_smooth - 0.5).abs() < 1e-4);

    let v_abs = crate::animation::eval_math_expression("abs(-42.5)", 0.0, 0.0).unwrap();
    assert!((v_abs - 42.5).abs() < 1e-4);

    let v_minmax = crate::animation::eval_math_expression("max(min(10, 20), 5)", 0.0, 0.0).unwrap();
    assert!((v_minmax - 10.0).abs() < 1e-4);
}

#[test]
fn test_studio_cuboid_carousel_defaults_and_render() {
    let mut content = std::fs::read_to_string("examples/cuboid_carousel.html").unwrap();
    let doc = scraper::Html::parse_document(&content);
    let sel = scraper::Selector::parse("html[data-composition-variables]").unwrap();
    let vars_attr = doc
        .select(&sel)
        .next()
        .unwrap()
        .value()
        .attr("data-composition-variables")
        .unwrap();
    let detected_vars: Vec<serde_json::Value> = serde_json::from_str(vars_attr).unwrap();
    for dv in &detected_vars {
        let id = dv.get("id").and_then(|v| v.as_str()).unwrap();
        let def = dv.get("default").unwrap();
        let val_str = match def {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            other => other.to_string(),
        };
        content = content.replace(&format!("{{{{{}}}}}", id), &val_str);
    }
    assert!(
        !content.contains("{{"),
        "Unresolved template placeholders remain"
    );
    let scene = crate::compilers::html::parse_html_scene(&content).unwrap();
    crate::capabilities::validate_scene_capabilities(&scene).unwrap();
    let assets =
        AssetStore::load_for_scene(&scene, std::path::Path::new(".rustren_cache")).unwrap();
    let rgba = crate::renderer::render_frame_at_time(&scene, &assets, 0.5).unwrap();
    assert_eq!(
        rgba.len(),
        (scene.canvas.width * scene.canvas.height * 4) as usize
    );
    assert!(!include_str!("studio.html").contains("bg_color"));
}

#[test]
fn test_all_examples_compile_and_validate() {
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext != "html" && ext != "json" {
            continue;
        }
        let mut content = std::fs::read_to_string(&path).unwrap();
        if ext == "html" {
            if content.contains("components/")
                && !std::path::Path::new("examples/components").exists()
            {
                continue;
            }
            let doc = scraper::Html::parse_document(&content);
            let sel = scraper::Selector::parse("html[data-composition-variables]").unwrap();
            if let Some(el) = doc.select(&sel).next()
                && let Some(vars_attr) = el.value().attr("data-composition-variables")
            {
                let detected_vars: Vec<serde_json::Value> =
                    serde_json::from_str(vars_attr).unwrap();
                for dv in &detected_vars {
                    if let (Some(id), Some(def)) =
                        (dv.get("id").and_then(|v| v.as_str()), dv.get("default"))
                    {
                        let val_str = match def {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Number(n) => n.to_string(),
                            serde_json::Value::Bool(b) => b.to_string(),
                            other => other.to_string(),
                        };
                        content = content.replace(&format!("{{{{{}}}}}", id), &val_str);
                    }
                }
            }
            let scene = crate::compilers::html::parse_html_scene_with_base(&content, path.parent())
                .unwrap_or_else(|e| panic!("Failed to parse {:?}: {}", path, e));
            crate::capabilities::validate_scene_capabilities(&scene)
                .unwrap_or_else(|e| panic!("Capabilities failed for {:?}: {}", path, e));
        } else {
            let val: serde_json::Value = match serde_json::from_str(&content) {
                Ok(val) => val,
                Err(e) => {
                    // Include fragments are templates: unquoted `{{var}}` placeholders
                    // only become valid JSON after substitution, so they are not
                    // standalone scenes.
                    if content.contains("{{") {
                        continue;
                    }
                    panic!("Invalid JSON in {:?}: {}", path, e);
                }
            };
            if val.get("canvas").is_none() {
                continue; // component or non-scene JSON
            }
            let scene = crate::compilers::json::parse_json_scene_with_base(
                &content,
                path.parent(),
                &path,
            )
            .unwrap_or_else(|e| panic!("Failed to parse {:?}: {}", path, e));
            crate::capabilities::validate_scene_capabilities(&scene)
                .unwrap_or_else(|e| panic!("Capabilities failed for {:?}: {}", path, e));
        }
    }
}

#[test]
fn test_v1_1_frozen_golden_regression_and_phase0_primitives() {
    // 1. Verify vCPU partitioning matches 4-vCPU (3/1) and 8-vCPU (6/2) contract
    assert_eq!(crate::encoder::compute_vcpu_partition(4), (3, 1));
    assert_eq!(crate::encoder::compute_vcpu_partition(8), (6, 2));

    // 2. Verify shot-windowed 2-shot image eviction drops expired shots and retains active/future shots
    let shot_json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 160, "height": 90, "fps": 24, "duration_secs": 30.0 },
        "layers": [
            { "type": "image", "src": "shot1.png", "x": 0, "y": 0, "width": 160, "height": 90, "start_sec": 0.0, "end_sec": 10.0 },
            { "type": "image", "src": "shot2.png", "x": 0, "y": 0, "width": 160, "height": 90, "start_sec": 10.0, "end_sec": 20.0 },
            { "type": "image", "src": "shot3.png", "x": 0, "y": 0, "width": 160, "height": 90, "start_sec": 20.0, "end_sec": 30.0 }
        ]
    }"##;
    let shot_scene: crate::schema::Scene = serde_json::from_str(shot_json).unwrap();
    let mut store = crate::assets::AssetStore {
        fonts: Vec::new(),
        images: std::collections::HashMap::from([
            ("shot1.png".to_string(), image::RgbaImage::new(2, 2)),
            ("shot2.png".to_string(), image::RgbaImage::new(2, 2)),
            ("shot3.png".to_string(), image::RgbaImage::new(2, 2)),
        ]),
        svgs: std::collections::HashMap::new(),
        lotties: std::collections::HashMap::new(),
        videos: std::collections::HashMap::new(),
        audio_paths: Vec::new(),
        audio_envelopes: std::collections::HashMap::new(),
        captions: std::collections::HashMap::new(),
        #[cfg(feature = "exp-3d")]
        mesh3d: std::collections::HashMap::new(),
    };
    let evicted = store.evict_images_before(&shot_scene, 11.0);
    assert_eq!(
        evicted, 1,
        "shot1.png (end=10.0) should be evicted at t=11.0"
    );
    assert!(!store.images.contains_key("shot1.png"));
    assert!(store.images.contains_key("shot2.png"));
    assert!(store.images.contains_key("shot3.png"));

    // 3. Frozen v1.1 golden regression: deterministic render across repeated calls
    let v11_json = r##"{
        "schema_version": "1.1",
        "canvas": { "width": 160, "height": 90, "fps": 24, "duration_secs": 2.0, "background": "#0f172a" },
        "layers": [
            {
                "type": "container",
                "x": 10, "y": 10, "width": 140, "height": 70,
                "layout": { "direction": "column" },
                "background": "#1e293b", "radius": 8,
                "children": [
                    { "type": "rect", "width": 80, "height": 20, "color": "#38bdf8", "radius": 4 }
                ]
            }
        ]
    }"##;
    crate::lint::validate_no_unknown_fields(v11_json).unwrap();
    let v11_scene: crate::schema::Scene = serde_json::from_str(v11_json).unwrap();
    assert_eq!(v11_scene.schema_version, "1.1");
    let assets =
        crate::assets::AssetStore::load_for_scene(&v11_scene, &std::env::temp_dir()).unwrap();
    let f_a = crate::renderer::render_frame_at_time(&v11_scene, &assets, 0.5).unwrap();
    let f_b = crate::renderer::render_frame_at_time(&v11_scene, &assets, 0.5).unwrap();
    assert_eq!(
        f_a, f_b,
        "frozen v1.1 scene must remain bit-for-bit deterministic"
    );
    assert!(f_a.iter().any(|&b| b > 0));
}

#[test]
fn test_v1_2_world_camera_rack_focus_and_preflight_qa() {
    let json = r##"{
        "schema_version": "1.2",
        "canvas": { "width": 160, "height": 90, "fps": 24, "duration_secs": 4.0, "background": "#020617" },
        "world": { "preset": "truck_right", "focus_z": 0.25, "dof_strength": 1.2 },
        "layers": [
            {
                "type": "rect", "space": "world", "depth_slot": "backdrop",
                "x": 0, "y": 0, "width": 160, "height": 90, "color": "#1e293b"
            },
            {
                "type": "rect", "space": "world", "depth_slot": "subject",
                "x": 60, "y": 25, "width": 40, "height": 40, "color": "#38bdf8"
            },
            {
                "type": "rect", "space": "screen",
                "x": 10, "y": 10, "width": 20, "height": 10, "color": "#f43f5e"
            }
        ]
    }"##;
    crate::lint::validate_no_unknown_fields(json).unwrap();
    let scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    crate::capabilities::validate_scene_capabilities(&scene).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();
    let f0 = crate::renderer::render_frame_at_time(&scene, &assets, 0.0).unwrap();
    let f1 = crate::renderer::render_frame_at_time(&scene, &assets, 3.0).unwrap();
    assert_ne!(
        f0, f1,
        "world camera truck_right must move world-space planes over time"
    );

    // Pre-flight QA must flag EDGE_REVEAL on non-overscaled 160x90 backdrop during truck_right
    let warnings = crate::lint::collect_lint_warnings_structured(&scene);
    assert!(
        warnings.iter().any(|w| w.code == "EDGE_REVEAL"),
        "expected EDGE_REVEAL warning, got: {warnings:#?}"
    );
}

#[test]
fn test_v1_2_living_raster_uv_warp_and_2d_relight() {
    let json = r##"{
        "schema_version": "1.2",
        "canvas": { "width": 120, "height": 80, "fps": 24, "duration_secs": 2.0, "background": "#000000" },
        "layers": [
            {
                "type": "rect",
                "x": 20, "y": 10, "width": 80, "height": 60, "color": "#cbd5e1",
                "uv_warp": { "amplitude_x": 8.0, "amplitude_y": 2.0, "freq": 1.0, "wavelength": 40.0 },
                "relight": {
                    "ambient": 0.2,
                    "lights": [
                        { "x": 0.5, "y": 0.5, "z": 0.3, "color": "#ffaa44", "intensity": 1.4, "radius": 0.6, "flicker_amp": 0.35, "flicker_freq": 3.0 }
                    ]
                }
            }
        ]
    }"##;
    crate::lint::validate_no_unknown_fields(json).unwrap();
    let scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();
    let f0 = crate::renderer::render_frame_at_time(&scene, &assets, 0.0).unwrap();
    let f1 = crate::renderer::render_frame_at_time(&scene, &assets, 0.4).unwrap();
    assert_ne!(
        f0, f1,
        "uv_warp + flickering 2D relight must animate pixels across frames"
    );
    assert!(f0.iter().any(|&b| b > 0));
}

fn render_scene_json_at(json: &str, t: f32) -> Vec<u8> {
    crate::lint::validate_no_unknown_fields(json).unwrap();
    let scene: crate::schema::Scene = serde_json::from_str(json).unwrap();
    crate::capabilities::validate_scene_capabilities(&scene).unwrap();
    let assets = crate::assets::AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();
    crate::renderer::render_frame_at_time(&scene, &assets, t).unwrap()
}

#[test]
fn test_v1_2_layer_motion_blur_is_velocity_driven() {
    let scene_with = |mb: f32| {
        format!(
            r##"{{
            "schema_version": "1.2",
            "canvas": {{ "width": 160, "height": 90, "fps": 24, "duration_secs": 3.0, "background": "#f3f0e6" }},
            "layers": [
                {{
                    "type": "rect", "x": 0, "y": 30, "width": 30, "height": 30, "color": "#e35b54",
                    "motion_blur": {mb},
                    "animations": [
                        {{ "property": "x", "from": 0, "to": 100, "start_sec": 0.0, "end_sec": 1.0, "easing": "linear" }}
                    ]
                }}
            ]
        }}"##
        )
    };
    let sharp_moving = render_scene_json_at(&scene_with(0.0), 0.5);
    let blur_moving = render_scene_json_at(&scene_with(2.0), 0.5);
    assert_ne!(
        sharp_moving, blur_moving,
        "motion_blur must smear a layer that is moving"
    );

    // At rest (animation finished) velocity is zero, so blur must collapse to the sharp frame.
    let sharp_rest = render_scene_json_at(&scene_with(0.0), 2.0);
    let blur_rest = render_scene_json_at(&scene_with(2.0), 2.0);
    assert_eq!(
        sharp_rest, blur_rest,
        "motion_blur must be a no-op when the layer is not moving"
    );
}

#[test]
fn test_v1_2_world_whip_presets_and_camera_motion_blur() {
    for preset in ["whip_left", "whip_right"] {
        let scene_with = |mb: f32| {
            format!(
                r##"{{
                "schema_version": "1.2",
                "canvas": {{ "width": 160, "height": 90, "fps": 24, "duration_secs": 2.0, "background": "#020617" }},
                "world": {{ "preset": "{preset}", "motion_blur": {mb} }},
                "layers": [
                    {{ "type": "rect", "space": "world", "depth_slot": "subject",
                       "x": 60, "y": 25, "width": 40, "height": 40, "color": "#38bdf8" }}
                ]
            }}"##
            )
        };
        let times = [0.2f32, 0.4, 0.6, 0.8, 1.0, 1.2, 1.4, 1.6, 1.8];
        let sharp: Vec<Vec<u8>> = times
            .iter()
            .map(|&t| render_scene_json_at(&scene_with(0.0), t))
            .collect();
        let blurred: Vec<Vec<u8>> = times
            .iter()
            .map(|&t| render_scene_json_at(&scene_with(1.5), t))
            .collect();
        assert!(
            sharp.windows(2).any(|w| w[0] != w[1]),
            "{preset} must move the world camera over time"
        );
        assert!(
            sharp.iter().zip(&blurred).any(|(a, b)| a != b),
            "{preset} with world.motion_blur must differ from the sharp render during the whip"
        );
    }
}

#[test]
fn test_draft_preview_renders_unclipped_with_static_base_blur_vignette_matte_and_text() {
    let mut scene: Scene = serde_json::from_str(r##"{
        "schema_version": "1.2",
        "canvas": { "width": 1920, "height": 1080, "fps": 30, "duration_secs": 2.0, "background": "#130904" },
        "layers": [
            {
                "type": "rect", "x": 0, "y": 0, "width": 1920, "height": 1080, "color": "#130904",
                "gradient": {
                    "type": "radial", "cx": 0.5, "cy": 0.5, "r": 0.65,
                    "stops": [{ "offset": 0.0, "color": "#CF9B59" }, { "offset": 1.0, "color": "#130904" }]
                }
            },
            {
                "type": "container", "x": 120, "y": 120, "width": 1680, "height": 840,
                "blur": 6.0, "vignette": 0.4,
                "matte_layer": {
                    "type": "rect", "x": 120, "y": 120, "width": 1680, "height": 840, "color": "#FFFFFF"
                },
                "children": [
                    { "type": "rect", "position": "absolute", "x": 1000, "y": 400, "width": 400, "height": 300, "color": "#D8CCB8" },
                    { "type": "text", "position": "absolute", "content": "Draft Preview", "x": 960, "y": 700, "font_size": 48, "color": "#F0ECE4", "anchor": "bottom_center", "text_align": "center", "max_width": 900 }
                ]
            }
        ]
    }"##).unwrap();

    scene.apply_draft_preview(480, 12);
    assert_eq!(
        (scene.canvas.width, scene.canvas.height, scene.canvas.fps),
        (854, 480, 12)
    );

    let assets =
        AssetStore::load_for_scene(&scene, std::path::Path::new(".rustren_cache")).unwrap();
    let (prefix_len, base_pm) =
        crate::renderer::build_static_prefix_pixmap(&scene, &assets).unwrap();
    let (bytes, _) = crate::renderer::render_frame_at_time_with_base_profile(
        &scene,
        &assets,
        0.5,
        prefix_len,
        base_pm.as_ref(),
        false,
    )
    .unwrap();
    assert_eq!(bytes.len(), (854 * 480 * 4) as usize);
    // Confirm the right-side rect (logical x=1000..1400 -> draft x~444..622) rendered non-background pixels (unclipped)
    let sample_idx = ((260 * 854 + 540) * 4) as usize;
    let luma =
        bytes[sample_idx] as u32 + bytes[sample_idx + 1] as u32 + bytes[sample_idx + 2] as u32;
    assert!(
        luma > 80,
        "expected unclipped right-side draft content, got RGB sum {luma}"
    );
}
