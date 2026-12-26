use super::*;
use crate::schema::Scene;
use std::collections::HashMap;

#[test]
fn test_parse_hex_color() {
    let c = parse_hex_color("#FF0000", 0.5).unwrap();
    assert!((c.red() - 1.0).abs() < 1e-5);
    assert!((c.alpha() - 0.5).abs() < 1e-5);
}

#[test]
fn test_parse_hex_color_expands_shorthand() {
    // schema.json allows `#RGB`, so the renderer must accept it too.
    let short = parse_hex_color("#FFF", 1.0).unwrap();
    assert!((short.red() - 1.0).abs() < 1e-5);
    assert!((short.green() - 1.0).abs() < 1e-5);
    assert!((short.blue() - 1.0).abs() < 1e-5);
    let short_alpha = parse_hex_color("#F00F", 1.0).unwrap();
    assert!((short_alpha.red() - 1.0).abs() < 1e-5);
    assert_eq!(short_alpha.alpha(), 1.0);
    let half = parse_hex_color("#0008", 1.0).unwrap();
    assert!((half.alpha() - 136.0 / 255.0).abs() < 1e-5);
}

#[test]
fn test_parse_hex_color_accepts_named_and_rgba() {
    let white = parse_hex_color("white", 1.0).unwrap();
    assert!((white.red() - 1.0).abs() < 1e-5);
    assert!((white.green() - 1.0).abs() < 1e-5);
    let clear = parse_hex_color("transparent", 0.5).unwrap();
    assert_eq!(clear.alpha(), 0.0);
    let rgba = parse_hex_color("rgba(0, 120, 212, 0.14)", 1.0).unwrap();
    assert!((rgba.blue() - 212.0 / 255.0).abs() < 1e-3);
    assert!((rgba.alpha() - 0.14).abs() < 1e-3);
}

#[test]
fn test_render_frame_with_container_and_absolute() {
    let json = r##"{
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "container",
                "x": 10, "y": 10, "width": 300, "height": 220,
                "gradient": { "from": "#111111", "to": "#222222", "angle": 45 },
                "border_color": "#da5c2c", "border_width": 2,
                "children": [
                    { "type": "rect", "width": 50, "height": 50, "color": "#38BDF8" },
                    { "type": "rect", "position": "absolute", "x": 200, "y": 20, "width": 40, "height": 40, "color": "#22C55E" }
                ]
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets = AssetStore {
        fonts: vec![],
        images: HashMap::new(),
        videos: HashMap::new(),
        svgs: HashMap::new(),
        lotties: HashMap::new(),
        audio_paths: vec![],
        captions: HashMap::new(),
        scene3d_paths: std::collections::HashMap::new(),
        vector2d_scripts: std::collections::HashMap::new(),
        web_paths: std::collections::HashMap::new(),
        web_clips: std::collections::HashMap::new(),
        scene_fps: 30,
    };
    let frame = render_frame(&scene, &assets, 0).unwrap();
    assert_eq!(frame.len(), 320 * 240 * 4);
}

#[test]
fn test_track_matte_alpha_and_inverted() {
    let json = r##"{
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "rect",
                "x": 0, "y": 0, "width": 100, "height": 100,
                "color": "#FF0000",
                "track_matte": "alpha",
                "matte_layer": {
                    "type": "rect",
                    "x": 20, "y": 20, "width": 40, "height": 40,
                    "color": "#FFFFFF"
                }
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets = AssetStore {
        fonts: vec![],
        images: HashMap::new(),
        videos: HashMap::new(),
        svgs: HashMap::new(),
        lotties: HashMap::new(),
        audio_paths: vec![],
        captions: HashMap::new(),
        scene3d_paths: std::collections::HashMap::new(),
        vector2d_scripts: std::collections::HashMap::new(),
        web_paths: std::collections::HashMap::new(),
        web_clips: std::collections::HashMap::new(),
        scene_fps: 30,
    };
    let frame = render_frame(&scene, &assets, 0).unwrap();
    // Pixel at (10, 10) is outside matte -> should be black (0, 0, 0)
    let idx_out = (10 * 100 + 10) * 4;
    assert_eq!(frame[idx_out], 0);
    // Pixel at (30, 30) is inside matte -> should be red (255, 0, 0)
    let idx_in = (30 * 100 + 30) * 4;
    assert_eq!(frame[idx_in], 255);
    assert_eq!(frame[idx_in + 1], 0);
}

#[test]
fn test_track_matte_inside_25d_container() {
    let json = r##"{
        "canvas": { "width": 200, "height": 200, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "container",
                "x": 50, "y": 50, "width": 100, "height": 100,
                "rotate_y": 15,
                "perspective": 800,
                "children": [
                    {
                        "type": "rect",
                        "x": 0, "y": 0, "width": 100, "height": 100,
                        "color": "#00FF00",
                        "track_matte": "alpha",
                        "matte_layer": {
                            "type": "rect",
                            "x": 0, "y": 0, "width": 100, "height": 100,
                            "color": "#FFFFFF"
                        }
                    }
                ]
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets = AssetStore {
        fonts: vec![],
        images: HashMap::new(),
        videos: HashMap::new(),
        svgs: HashMap::new(),
        lotties: HashMap::new(),
        audio_paths: vec![],
        captions: HashMap::new(),
        scene3d_paths: std::collections::HashMap::new(),
        vector2d_scripts: std::collections::HashMap::new(),
        web_paths: std::collections::HashMap::new(),
        web_clips: std::collections::HashMap::new(),
        scene_fps: 30,
    };
    let frame = render_frame(&scene, &assets, 0).unwrap();
    let green_pixels = frame
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[1] > 180 && px[0] < 50 && px[2] < 50)
        .count();
    assert!(
        green_pixels > 1000,
        "track_matte inside 2.5D container must render visible pixels, got {green_pixels}"
    );
}

#[test]
fn test_echo_smear_renders_trail() {
    let json = r##"{
        "canvas": { "width": 200, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "rect",
                "x": 0, "y": 25, "width": 20, "height": 50,
                "color": "#FFFFFF",
                "echo": { "count": 4, "step_sec": 0.1, "decay": 0.5 },
                "animations": [
                    { "property": "x", "from": 0, "to": 150, "start_sec": 0.0, "end_sec": 1.0, "easing": "linear" }
                ]
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets = AssetStore {
        fonts: vec![],
        images: HashMap::new(),
        videos: HashMap::new(),
        svgs: HashMap::new(),
        lotties: HashMap::new(),
        audio_paths: vec![],
        captions: HashMap::new(),
        scene3d_paths: std::collections::HashMap::new(),
        vector2d_scripts: std::collections::HashMap::new(),
        web_paths: std::collections::HashMap::new(),
        web_clips: std::collections::HashMap::new(),
        scene_fps: 30,
    };
    // At frame 15 (t = 0.5s), main rect is at x = 75..95, echo 1 (t=0.4s) is at x = 60..80
    let frame = render_frame(&scene, &assets, 15).unwrap();
    let idx_trail = (50 * 200 + 65) * 4;
    assert!(frame[idx_trail] > 0, "Expected echo trail pixels at x=65");
}

#[test]
fn test_diagnose_layout_detects_sibling_text_overlap_and_clipping() {
    let json = r##"{
        "canvas": { "width": 400, "height": 200, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "text",
                "name": "heading",
                "x": 20, "y": 20, "font_size": 32,
                "color": "#FFFFFF",
                "content": "Overlapping Headline"
            },
            {
                "type": "text",
                "name": "subtitle",
                "x": 20, "y": 28, "font_size": 18,
                "color": "#CCCCCC",
                "content": "Overlapping Subtitle"
            },
            {
                "type": "text",
                "name": "clipped_edge",
                "x": 360, "y": 140, "font_size": 24,
                "color": "#FFAA00",
                "content": "Clipped Edge Label"
            },
            {
                "type": "container",
                "name": "narrow_card",
                "x": 20, "y": 90, "width": 80, "height": 60,
                "children": [
                    {
                        "type": "text",
                        "name": "wrapped_inside",
                        "font_size": 20,
                        "color": "#FFFFFF",
                        "content": "VeryLongTitle WordWrap"
                    }
                ]
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets = AssetStore::load_for_scene(&scene, &std::env::temp_dir()).unwrap();

    let layout = inspect_layout_at_time(&scene, &assets, 0.5).unwrap();
    let card_text = &layout[3].children[0];
    let tm = card_text.text_measured.as_ref().expect("text_measured");
    assert!(
        tm.line_count >= 2,
        "Expected narrow_card text to wrap into >=2 lines, got {}",
        tm.line_count
    );

    let diags = diagnose_layout_at_time(&scene, &assets, 0.5).unwrap();
    assert!(
        diags
            .iter()
            .any(|d| d.kind == LayoutDiagnosticKind::SiblingOverlap),
        "Expected SiblingOverlap diagnostic, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.kind == LayoutDiagnosticKind::CanvasEdgeClipped && d.path == "layers[2]"),
        "Expected CanvasEdgeClipped on layers[2], got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.kind == LayoutDiagnosticKind::UnexpectedTextWrap
                && d.path == "layers[3].children[0]"),
        "Expected UnexpectedTextWrap on layers[3].children[0], got: {diags:?}"
    );
}

#[test]
fn test_transparent_png_does_not_bleed_white_onto_background() {
    // PNG encoders routinely leave fully transparent pixels as RGB=255.
    // tiny-skia pixmaps are premultiplied, so a `A=0, RGB=255` pixel composites
    // as "white on top of everything" and paints a halo around the logo. The
    // loader must premultiply those pixels before they are resized/composited.
    let dir = std::env::temp_dir().join("rustren_premultiplied_png");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("transparent_white.png");

    // 16x16 fully transparent white with an opaque white 8x8 core.
    let mut img = image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 255, 255, 0]));
    for y in 4..12 {
        for x in 4..12 {
            img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
        }
    }
    img.save(&path).unwrap();
    let img_path = path.to_string_lossy().replace('\\', "/");

    let json = format!(
        r##"{{
        "canvas": {{ "width": 16, "height": 16, "fps": 30, "duration_secs": 1.0, "background": "#000000" }},
        "layers": [
            {{ "type": "image", "x": 4, "y": 4, "width": 8, "height": 8, "src": "{img_path}" }}
        ]
    }}"##
    );
    let scene: Scene = serde_json::from_str(&json).unwrap();
    let assets = AssetStore::load_for_scene_with_base(&scene, &dir.join("cache"), None).unwrap();

    let px = |frame: &[u8], x: u32, y: u32| -> [u8; 4] {
        let i = ((y * scene.canvas.width + x) * 4) as usize;
        [frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]
    };

    // The loader must have zeroed the `A=0, RGB=255` source pixels.
    let loaded = assets.images.values().next().expect("image asset loaded");
    assert_eq!(
        loaded.get_pixel(0, 0).0,
        [0, 0, 0, 0],
        "transparent-white pixel was not premultiplied at load"
    );
    assert_eq!(loaded.get_pixel(8, 8).0, [255, 255, 255, 255]);

    let frame = render_frame(&scene, &assets, 0).unwrap();
    // Outside the layer: untouched background.
    assert_eq!(px(&frame, 0, 0), [0, 0, 0, 255], "corner must stay black");
    assert_eq!(px(&frame, 15, 15), [0, 0, 0, 255], "corner must stay black");
    // Inside the layer, but on a fully transparent source pixel (resized from
    // the image's transparent-white border). No white bleed allowed.
    assert_eq!(
        px(&frame, 4, 4),
        [0, 0, 0, 255],
        "transparent source pixel painted white: {:?}",
        px(&frame, 4, 4)
    );
    assert_eq!(
        px(&frame, 11, 11),
        [0, 0, 0, 255],
        "transparent source pixel painted white: {:?}",
        px(&frame, 11, 11)
    );
    // The opaque white core still renders white.
    assert_eq!(
        px(&frame, 8, 8),
        [255, 255, 255, 255],
        "opaque core must stay white: {:?}",
        px(&frame, 8, 8)
    );

    // Same asset at native size (no resize) must behave identically.
    let json_native = format!(
        r##"{{
        "canvas": {{ "width": 16, "height": 16, "fps": 30, "duration_secs": 1.0, "background": "#000000" }},
        "layers": [
            {{ "type": "image", "x": 0, "y": 0, "width": 16, "height": 16, "src": "{img_path}" }}
        ]
    }}"##
    );
    let scene_native: Scene = serde_json::from_str(&json_native).unwrap();
    let frame_native = render_frame(&scene_native, &assets, 0).unwrap();
    assert_eq!(
        px(&frame_native, 0, 0),
        [0, 0, 0, 255],
        "native-size transparent pixel painted white: {:?}",
        px(&frame_native, 0, 0)
    );
    assert_eq!(
        px(&frame_native, 7, 7),
        [255, 255, 255, 255],
        "opaque core must stay white"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

fn test_assets() -> AssetStore {
    AssetStore {
        fonts: vec![],
        images: HashMap::new(),
        videos: HashMap::new(),
        svgs: HashMap::new(),
        lotties: HashMap::new(),
        audio_paths: vec![],
        captions: HashMap::new(),
        scene3d_paths: std::collections::HashMap::new(),
        vector2d_scripts: std::collections::HashMap::new(),
        web_paths: std::collections::HashMap::new(),
        web_clips: std::collections::HashMap::new(),
        scene_fps: 30,
    }
}

fn test_pixel(frame: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * width + x) * 4) as usize;
    [frame[idx], frame[idx + 1], frame[idx + 2], frame[idx + 3]]
}

#[test]
fn test_layer_scale_x_and_scale_y_render_independently() {
    let json = r##"{
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "rect",
                "x": 40, "y": 40, "width": 20, "height": 20,
                "color": "#FF0000",
                "scale_x": 2.0,
                "scale_y": 0.5
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let frame = render_frame(&scene, &test_assets(), 0).unwrap();

    // Scaling happens about the default center (50, 50): 40x10 box (30..70, 45..55).
    assert_eq!(
        test_pixel(&frame, 100, 35, 50),
        [255, 0, 0, 255],
        "horizontal scale must widen the rect"
    );
    assert_eq!(
        test_pixel(&frame, 100, 50, 47),
        [255, 0, 0, 255],
        "vertical scale must keep the squashed rect visible near the center"
    );
    assert_eq!(
        test_pixel(&frame, 100, 35, 44),
        [0, 0, 0, 255],
        "scale_y must not be applied to the horizontal axis"
    );
    assert_eq!(
        test_pixel(&frame, 100, 71, 50),
        [0, 0, 0, 255],
        "scaled bounds must stop at x = 70"
    );
}

#[test]
fn test_layer_custom_pivot_anchors_scaling() {
    let json = r##"{
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "rect",
                "x": 40, "y": 40, "width": 20, "height": 20,
                "color": "#00FF00",
                "scale": 2.0,
                "pivot_x": 0.0,
                "pivot_y": 0.0
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let frame = render_frame(&scene, &test_assets(), 0).unwrap();

    // Pivot (0, 0) keeps the top-left at (40, 40), so the rect covers 40..80.
    assert_eq!(test_pixel(&frame, 100, 75, 75), [0, 255, 0, 255]);
    assert_eq!(
        test_pixel(&frame, 100, 35, 35),
        [0, 0, 0, 255],
        "with a top-left pivot the rect must not grow up or left"
    );
}

#[test]
fn test_center_anchor_and_text_align_without_max_width() {
    let json = r##"{
        "canvas": { "width": 400, "height": 120, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "text",
                "x": 200, "y": 60,
                "content": "MMMM",
                "font_size": 40,
                "anchor": "center",
                "text_align": "center",
                "color": "#FFFFFF"
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let frame = render_frame(&scene, &test_assets(), 0).unwrap();

    let mut min_x = u32::MAX;
    let mut max_x = 0u32;
    for y in 0..120u32 {
        for x in 0..400u32 {
            let px = test_pixel(&frame, 400, x, y);
            if px[0] > 200 && px[1] > 200 && px[2] > 200 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
        }
    }
    assert!(max_x > min_x, "text must render visible glyphs");
    let center = (min_x + max_x) as f32 * 0.5;
    assert!(
        (center - 200.0).abs() <= 4.0,
        "centered text must be centered on x=200 without max_width, got center={center} (bounds {min_x}..{max_x})"
    );
}

#[test]
fn test_multiline_text_line_height_scales_with_newlines() {
    let render_height = |line_height: f32| -> u32 {
        let json = format!(
            r##"{{
            "canvas": {{ "width": 200, "height": 300, "fps": 30, "duration_secs": 1.0, "background": "#000000" }},
            "layers": [
                {{
                    "type": "text",
                    "x": 20, "y": 20,
                    "content": "HH\nHH",
                    "font_size": 10,
                    "line_height": {line_height},
                    "color": "#FFFFFF"
                }}
            ]
        }}"##
        );
        let scene: Scene = serde_json::from_str(&json).unwrap();
        let frame = render_frame(&scene, &test_assets(), 0).unwrap();
        let mut min_y = u32::MAX;
        let mut max_y = 0u32;
        for y in 0..300u32 {
            for x in 0..200u32 {
                let px = test_pixel(&frame, 200, x, y);
                if px[0] > 200 && px[1] > 200 && px[2] > 200 {
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        assert!(max_y > min_y, "multiline text must render glyphs");
        max_y - min_y
    };

    let tight = render_height(20.0);
    let loose = render_height(80.0);
    assert!(
        loose as f32 >= tight as f32 * 1.8,
        "line_height must space explicit \\n lines: tight={tight}px loose={loose}px"
    );
}

fn video_scene(duration: f32, rate: f32, luma_key: Option<f32>) -> Scene {
    let luma = luma_key
        .map(|k| format!(r#", "luma_key": {k}"#))
        .unwrap_or_default();
    let json = format!(
        r##"{{
        "canvas": {{ "width": 16, "height": 16, "fps": 30, "duration_secs": {duration}, "background": "#00FF00" }},
        "layers": [
            {{
                "type": "video",
                "x": 0, "y": 0, "width": 16, "height": 16,
                "src": "test.mp4",
                "fit": "fill",
                "playback_rate": {rate}{luma}
            }}
        ]
    }}"##
    );
    serde_json::from_str(&json).unwrap()
}

fn solid_frame(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for _ in 0..16 * 16 {
        data.extend_from_slice(&[r, g, b, 255]);
    }
    data
}

fn video_assets(frames: Vec<Vec<u8>>) -> AssetStore {
    let mut assets = test_assets();
    assets.videos.insert(
        "test.mp4".to_string(),
        crate::assets::VideoAsset::from_frames(
            16,
            16,
            1.0,
            false,
            frames,
            std::path::PathBuf::from("test.mp4"),
        ),
    );
    assets
}

#[test]
fn test_video_reverse_playback_rate_steps_backwards() {
    let assets = video_assets(vec![
        solid_frame(255, 0, 0),
        solid_frame(0, 255, 0),
        solid_frame(0, 0, 255),
    ]);

    // fps=1, 3 frames => 3s clip. Reverse starts at the last frame.
    let backward = video_scene(4.0, -1.0, None);
    let start = render_frame_at_time(&backward, &assets, 0.0).unwrap();
    assert_eq!(
        test_pixel(&start, 16, 8, 8),
        [0, 0, 255, 255],
        "negative playback_rate must start from the end of the clip"
    );
    let mid = render_frame_at_time(&backward, &assets, 2.0).unwrap();
    assert_eq!(
        test_pixel(&mid, 16, 8, 8),
        [0, 255, 0, 255],
        "reverse playback must step toward earlier frames"
    );

    let forward = video_scene(4.0, 1.0, None);
    let fwd = render_frame_at_time(&forward, &assets, 2.0).unwrap();
    assert_eq!(
        test_pixel(&fwd, 16, 8, 8),
        [0, 0, 255, 255],
        "positive playback_rate must play forward"
    );
}

#[test]
fn test_video_luma_key_makes_black_pixels_transparent() {
    let mut frame = Vec::with_capacity(16 * 16 * 4);
    for _y in 0..16 {
        for x in 0..16 {
            let c = if x < 8 {
                [0, 0, 0, 255]
            } else {
                [255, 255, 255, 255]
            };
            frame.extend_from_slice(&c);
        }
    }
    let assets = video_assets(vec![frame]);

    let keyed = video_scene(1.0, 1.0, Some(0.1));
    let out = render_frame_at_time(&keyed, &assets, 0.0).unwrap();
    assert_eq!(
        test_pixel(&out, 16, 4, 8),
        [0, 255, 0, 255],
        "black video pixels must be luma-keyed to transparent (background shows through)"
    );
    assert_eq!(
        test_pixel(&out, 16, 12, 8),
        [255, 255, 255, 255],
        "bright video pixels must stay opaque"
    );
}

#[test]
fn test_text_animator_staggers_chars_and_words() {
    let render = |animator: &str, time: f32| -> usize {
        let json = format!(
            r##"{{
            "canvas": {{ "width": 360, "height": 120, "fps": 30, "duration_secs": 2.5, "background": "#000000" }},
            "layers": [
                {{
                    "type": "text",
                    "x": 20, "y": 20,
                    "content": "AB CD",
                    "font_size": 48,
                    "color": "#FFFFFF"{animator}
                }}
            ]
        }}"##
        );
        let scene: Scene = serde_json::from_str(&json).unwrap();
        let frame = render_frame_at_time(&scene, &test_assets(), time).unwrap();
        let mut lit = 0usize;
        for y in 0..120u32 {
            for x in 0..360u32 {
                let p = test_pixel(&frame, 360, x, y);
                if p[0] > 180 && p[1] > 180 && p[2] > 180 {
                    lit += 1;
                }
            }
        }
        lit
    };

    let base = render("", 0.4);
    assert!(base > 0, "text must render visible glyphs");

    let word = r#", "text_animator": { "mode": "word", "start_sec": 0.0, "stagger_secs": 0.5, "duration_secs": 0.4, "opacity_from": 0.0, "easing": "linear" }"#;
    let partial = render(word, 0.4);
    assert!(
        partial > 0,
        "first word must be visible once its stagger completes"
    );
    assert!(
        partial < base,
        "with word stagger the second word must still be hidden (partial={partial} full={base})"
    );
    let settled = render(word, 2.0);
    assert_eq!(
        settled, base,
        "after the stagger settles the text must match the unanimated render"
    );

    let ch = r#", "text_animator": { "mode": "char", "start_sec": 0.0, "stagger_secs": 0.1, "duration_secs": 0.1, "opacity_from": 0.0, "easing": "linear" }"#;
    let few = render(ch, 0.15);
    assert!(few > 0, "earliest characters must be visible");
    assert!(
        few < base,
        "char stagger must reveal glyphs progressively (few={few} full={base})"
    );
}

#[test]
fn test_container_clip_feather_softens_mask_edge() {
    let render = |feather: f32| -> Vec<u8> {
        let json = format!(
            r##"{{
            "canvas": {{ "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" }},
            "layers": [
                {{
                    "type": "container",
                    "x": 40, "y": 40, "width": 40, "height": 40,
                    "clip": true,
                    "clip_feather": {feather},
                    "children": [
                        {{ "type": "rect", "x": 0, "y": 0, "width": 40, "height": 40, "color": "#FF0000" }}
                    ]
                }}
            ]
        }}"##
        );
        let scene: Scene = serde_json::from_str(&json).unwrap();
        render_frame(&scene, &test_assets(), 0).unwrap()
    };

    let hard = render(0.0);
    let soft = render(8.0);
    assert_eq!(
        test_pixel(&hard, 100, 60, 60),
        [255, 0, 0, 255],
        "hard clip center must stay opaque"
    );
    assert_eq!(
        test_pixel(&soft, 100, 60, 60),
        [255, 0, 0, 255],
        "feather must not dim the container center"
    );
    let hard_edge = test_pixel(&hard, 100, 40, 60)[0];
    let soft_edge = test_pixel(&soft, 100, 40, 60)[0];
    assert_eq!(hard_edge, 255, "hard clip edge must stay fully opaque");
    assert!(
        soft_edge < 220,
        "feather must ramp the mask at the container edge (hard={hard_edge} soft={soft_edge})"
    );
    assert_eq!(
        test_pixel(&soft, 100, 35, 60),
        [0, 0, 0, 255],
        "feather must not spill outside the container"
    );
}

fn red_right_edge(frame: &[u8], width: u32, y: u32, total_w: u32) -> u32 {
    let mut last = 0u32;
    for x in 0..total_w {
        let p = test_pixel(frame, width, x, y);
        if p[0] > 180 && p[2] < 80 {
            last = x;
        }
    }
    last
}

#[test]
fn test_wave_warp_displaces_pixels_deterministically() {
    let render = |wave: bool| -> Vec<u8> {
        let wave = if wave {
            r#", "wave_warp": { "amplitude": 10.0, "wavelength": 20.0, "speed": 0.0, "phase": 0.0, "axis": "x" }"#
        } else {
            ""
        };
        let json = format!(
            r##"{{
            "canvas": {{ "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#0000FF" }},
            "layers": [
                {{ "type": "rect", "x": 0, "y": 0, "width": 50, "height": 100, "color": "#FF0000"{wave} }}
            ]
        }}"##
        );
        let scene: Scene = serde_json::from_str(&json).unwrap();
        render_frame(&scene, &test_assets(), 0).unwrap()
    };

    let plain = render(false);
    let warped = render(true);
    let plain_again = render(false);
    let warped_again = render(true);
    assert_eq!(plain, plain_again, "plain render must be deterministic");
    assert_eq!(warped, warped_again, "wave warp must be deterministic");

    // axis x drives displacement from sin(y): right at y=5, left at y=15.
    let base_edge = red_right_edge(&plain, 100, 50, 100);
    let right_edge = red_right_edge(&warped, 100, 5, 100);
    let left_edge = red_right_edge(&warped, 100, 15, 100);
    let warped_mid = red_right_edge(&warped, 100, 50, 100);
    assert_eq!(
        base_edge, 49,
        "unwarped half-rect right edge must be at x=49"
    );
    assert!(
        right_edge > base_edge + 4,
        "positive wave phase must stretch the boundary right (base={base_edge} warped={right_edge})"
    );
    assert!(
        left_edge + 4 < warped_mid,
        "negative wave phase must pull the boundary left (warped={left_edge} mid={warped_mid})"
    );
}

#[test]
fn test_video_windowed_decode_is_bounded_and_deterministic() {
    let dir = std::env::temp_dir().join(format!("rustren_windowed_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let video_path = dir.join("windowed.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=32x32:d=7.5:r=10",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=32x32:d=7.5:r=10",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&video_path)
        .status()
        .expect("ffmpeg must be available for the windowed decode test");
    assert!(
        status.success(),
        "ffmpeg failed to generate the windowed test clip"
    );

    let video_src_json = serde_json::to_string(&video_path.display().to_string()).unwrap();
    let json = format!(
        r##"{{
        "canvas": {{ "width": 32, "height": 32, "fps": 10, "duration_secs": 15.0, "background": "#000000" }},
        "layers": [
            {{ "type": "video", "x": 0, "y": 0, "width": 32, "height": 32, "src": {} }}
        ]
    }}"##,
        video_src_json
    );
    let scene: Scene = serde_json::from_str(&json).unwrap();
    let assets = AssetStore::load_for_scene(&scene, &dir).unwrap();
    let asset = assets
        .videos
        .get(&video_path.display().to_string())
        .expect("video asset must be loaded");

    assert_eq!(
        asset.frame_count, 150,
        "clip must report 150 decoded frames"
    );
    assert!(
        asset.cache_capacity <= 96,
        "window must stay bounded (capacity={})",
        asset.cache_capacity
    );
    assert_eq!(
        asset.cached_frame_count(),
        0,
        "loading must not decode the whole clip into RAM"
    );

    let center = |idx: usize| -> [u8; 4] {
        let f = asset.frame(idx).unwrap();
        let off = (16 * 32 + 16) * 4;
        [f[off], f[off + 1], f[off + 2], f[off + 3]]
    };

    let first = center(0);
    assert!(
        first[0] > 200 && first[2] < 60,
        "frame 0 must be red: {first:?}"
    );
    let last = center(149);
    assert!(
        last[2] > 200 && last[0] < 60,
        "frame 149 must be blue: {last:?}"
    );

    for idx in 0..150usize {
        let _ = asset.frame(idx).unwrap();
        assert!(
            asset.cached_frame_count() <= asset.cache_capacity,
            "cache exceeded its window at frame {idx}: {} > {}",
            asset.cached_frame_count(),
            asset.cache_capacity
        );
        assert!(
            asset.cached_frame_count() <= 96,
            "no more than 96 frames may stay resident"
        );
    }
    assert!(
        asset.decode_count() > 1,
        "a 150-frame clip must be decoded in more than one window (got {})",
        asset.decode_count()
    );

    let stored_149 = asset.frame(149).unwrap();
    let _ = center(0);
    let again_149 = asset.frame(149).unwrap();
    assert_eq!(
        stored_149.as_slice(),
        again_149.as_slice(),
        "windowed decoding must return identical bytes after the cache window moved"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_cross_layer_parent_inherits_translation() {
    let json = r##"{
        "schema_version": "1.2",
        "canvas": { "width": 120, "height": 120, "fps": 10, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "name": "anchor_rig",
                "type": "rect",
                "x": 10,
                "y": 10,
                "width": 10,
                "height": 10,
                "color": "#00FF00",
                "animations": [
                    { "property": "x", "from": 10, "to": 60, "start_sec": 0.0, "end_sec": 1.0 }
                ]
            },
            {
                "name": "attached_badge",
                "parent": "anchor_rig",
                "type": "rect",
                "x": 20,
                "y": 20,
                "width": 16,
                "height": 16,
                "color": "#0000FF"
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets = test_assets();
    let f0 = render_frame_at_time(&scene, &assets, 0.0).unwrap();
    let f1 = render_frame_at_time(&scene, &assets, 1.0).unwrap();

    // At t=0: parent at (10,10), child local (20,20) -> world (30..46, 30..46)
    assert_eq!(test_pixel(&f0, 120, 38, 38), [0, 0, 255, 255]);
    // At t=1: parent at (60,10), child local (20,20) -> world (80..96, 30..46)
    assert_eq!(test_pixel(&f1, 120, 88, 38), [0, 0, 255, 255]);
    assert_eq!(test_pixel(&f1, 120, 38, 38), [0, 0, 0, 255]);
}

#[test]
fn test_native_caption_layer_renders_only_during_active_cue() {
    let json = r##"{
        "schema_version": "1.2",
        "canvas": { "width": 320, "height": 180, "fps": 10, "duration_secs": 3.0, "background": "#000000" },
        "layers": [
            {
                "type": "caption",
                "x": 160,
                "y": 120,
                "anchor": "center",
                "preset": "pill",
                "background": "#FF0000",
                "color": "#FFFFFF",
                "font_size": 24,
                "cues": [
                    { "start_sec": 0.5, "end_sec": 1.5, "text": "Hello Caption" }
                ]
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets = test_assets();
    let f_before = render_frame_at_time(&scene, &assets, 0.1).unwrap();
    let f_during = render_frame_at_time(&scene, &assets, 1.0).unwrap();
    let f_after = render_frame_at_time(&scene, &assets, 2.5).unwrap();

    let non_black = |buf: &[u8]| {
        buf.chunks_exact(4)
            .filter(|p| p[0] > 0 || p[1] > 0 || p[2] > 0)
            .count()
    };
    assert_eq!(non_black(&f_before), 0);
    assert!(
        non_black(&f_during) > 100,
        "caption pill/text must render during active cue"
    );
    assert_eq!(non_black(&f_after), 0);
}

#[test]
fn test_diagnose_layout_ignores_full_canvas_backdrop_and_text_contained_in_rect_pill() {
    let dir = std::env::temp_dir().join(format!("rustren_inspect_overlay_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let json = r##"{
        "canvas": { "width": 400, "height": 200, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "rect",
                "name": "full_canvas_backdrop",
                "x": 0, "y": 0, "width": 400, "height": 200, "color": "#111111"
            },
            {
                "type": "rect",
                "name": "pill",
                "x": 40, "y": 40, "width": 160, "height": 60,
                "color": "#1F2937"
            },
            {
                "type": "text",
                "name": "label",
                "x": 50, "y": 50, "font_size": 18,
                "color": "#FFFFFF",
                "content": "Inside pill"
            }
        ]
    }"##;
    let scene: Scene = serde_json::from_str(json).unwrap();
    let assets =
        AssetStore::load_for_layout_with_base(&scene, &dir.join(".rustren_cache"), Some(&dir))
            .unwrap();

    let diags = diagnose_layout_at_time(&scene, &assets, 0.5).unwrap();
    assert!(
        !diags
            .iter()
            .any(|d| d.kind == LayoutDiagnosticKind::SiblingOverlap),
        "Expected no false-positive SiblingOverlap, got: {diags:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scene3d_node_animation_uses_timeline_clock_with_layer_start_sec() {
    let glb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/mesh_cube.glb")
        .display()
        .to_string()
        .replace('\\', "/");
    let scene_json = serde_json::json!({
        "canvas": { "width": 160, "height": 120, "fps": 30, "duration_secs": 2.0, "background": "#112233" },
        "layers": [{
            "type": "scene3d", "x": 0.0, "y": 0.0, "width": 160.0, "height": 120.0,
            "start_sec": 0.5, "src": glb, "engine": "fast", "spp": 1, "strict": false, "transparent": true,
            "node_visible": [{
                "node": "mesh_cube",
                "visible": false,
                "keyframes": [
                    { "time": 0.0, "visible": false },
                    { "time": 1.0, "visible": true }
                ]
            }]
        }]
    });
    let scene: Scene = serde_json::from_value(scene_json).unwrap();
    let cache = std::env::temp_dir().join(format!(
        "rustren_scene3d_clock_cache_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&cache);
    let assets = AssetStore::load_for_scene_with_base(&scene, &cache, None).unwrap();
    clear_extra_render_caches();
    let frame = render_frame_at_time(&scene, &assets, 1.0).unwrap();
    let differing = frame
        .chunks_exact(4)
        .filter(|p| *p != [0x11, 0x22, 0x33, 255])
        .count();
    assert!(
        differing > 100,
        "scene3d node_visible at global t=1.0 must be active even when layer start_sec=0.5, got {differing} pixels"
    );
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn vector2d_text_colors_survive_draft_preview() {
    let _cache_guard = crate::vector2d::cache::VECTOR2D_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let scene_json = serde_json::json!({
        "canvas": { "width": 1280, "height": 720, "fps": 24, "duration_secs": 1.0, "background": "#09111D" },
        "layers": [{
            "type": "vector2d", "name": "draft_text", "x": 100.0, "y": 100.0, "width": 1080.0, "height": 360.0,
            "transparent": true,
            "script": "artboard(w=1080,h=360,bg=\"none\"); pill = rect(1000,280,r=24,at=(40,40)) | fill(\"#F59E0B\") | no_stroke(); label = text(\"SLOT 0: KEY A\", size=64, at=(80, 200)) | fill(\"#FFFFFF\");"
        }]
    });
    let mut scene: Scene = serde_json::from_value(scene_json).unwrap();
    scene.apply_draft_preview(480, 12);
    let cache = std::env::temp_dir().join(format!(
        "rustren_vector2d_draft_cache_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&cache);
    let assets = AssetStore::load_for_scene_with_base(&scene, &cache, None).unwrap();
    clear_extra_render_caches();
    let frame = render_frame_at_time(&scene, &assets, 0.5).unwrap();
    let mut white = 0usize;
    let mut orange = 0usize;
    let mut black = 0usize;
    for p in frame.chunks_exact(4) {
        if p[0] > 230 && p[1] > 230 && p[2] > 230 {
            white += 1;
        }
        if p[0] > 200 && p[1] > 120 && p[1] < 190 && p[2] < 80 {
            orange += 1;
        }
        if p[0] == 0 && p[1] == 0 && p[2] == 0 {
            black += 1;
        }
    }
    assert!(
        white > 50,
        "draft vector2d white text must stay white, got {white} white px"
    );
    assert!(
        orange > 1000,
        "draft vector2d orange pill must stay orange, got {orange} orange px"
    );
    assert_eq!(black, 0, "draft vector2d text must not turn black");
    crate::vector2d::cache::clear_cache();
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn layout_reports_scene3d_subject_screen_bbox_in_canvas_pixels() {
    let glb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/mesh_cube.glb")
        .display()
        .to_string()
        .replace('\\', "/");
    let scene_json = serde_json::json!({
        "schema_version": "1.2",
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0, "background": "#112233" },
        "layers": [{
            "type": "scene3d", "name": "hero", "x": 40.0, "y": 30.0,
            "width": 240.0, "height": 180.0, "src": glb,
            "engine": "fast", "spp": 1, "strict": false, "transparent": true
        }]
    });
    let scene: Scene = serde_json::from_value(scene_json).unwrap();
    let cache = std::env::temp_dir().join(format!(
        "rustren_layout_scene3d_bbox_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let assets = AssetStore::load_for_layout_with_base(&scene, &cache, None).unwrap();
    let layout = inspect_layout_at_time(&scene, &assets, 0.0).unwrap();
    let bbox = layout[0]
        .subject_screen_bbox
        .expect("scene3d layer must expose subject_screen_bbox");
    assert!(bbox.iter().all(|v| v.is_finite()), "bbox={bbox:?}");
    assert!(bbox[0] >= 40.0 - 0.01 && bbox[1] >= 30.0 - 0.01, "{bbox:?}");
    assert!(
        bbox[2] <= 280.0 + 0.01 && bbox[3] <= 210.0 + 0.01,
        "{bbox:?}"
    );
    assert!(
        bbox[2] > bbox[0] + 1.0 && bbox[3] > bbox[1] + 1.0,
        "{bbox:?}"
    );
    let cx = (bbox[0] + bbox[2]) * 0.5;
    let cy = (bbox[1] + bbox[3]) * 0.5;
    assert!((cx - 160.0).abs() < 20.0, "centered subject x={cx}");
    assert!((cy - 120.0).abs() < 20.0, "centered subject y={cy}");
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn layout_diagnose_flags_scene3d_subject_overlapping_ui_only() {
    let glb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/mesh_cube.glb")
        .display()
        .to_string()
        .replace('\\', "/");
    let scene_json = serde_json::json!({
        "schema_version": "1.2",
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0, "background": "#112233" },
        "layers": [
            {
                "type": "scene3d", "name": "hero", "x": 40.0, "y": 30.0,
                "width": 240.0, "height": 180.0, "src": glb,
                "engine": "fast", "spp": 1, "strict": false, "transparent": true
            },
            {
                "type": "text", "name": "headline", "x": 120.0, "y": 100.0,
                "content": "OVERLAP", "font_size": 24, "color": "#FFFFFF", "max_width": 120
            },
            {
                "type": "container", "name": "partial_card", "x": 150.0, "y": 130.0,
                "width": 60.0, "height": 40.0, "children": []
            },
            {
                "type": "container", "name": "full_backdrop", "x": 0.0, "y": 0.0,
                "width": 320.0, "height": 240.0, "children": []
            }
        ]
    });
    let scene: Scene = serde_json::from_value(scene_json).unwrap();
    let cache = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join(format!(
        "rustren_layout_scene3d_overlap_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let assets = AssetStore::load_for_layout_with_base(&scene, &cache, None).unwrap();
    let diags = diagnose_layout_at_time(&scene, &assets, 0.0).unwrap();
    let overlap_paths: Vec<&str> = diags
        .iter()
        .filter(|d| d.kind == LayoutDiagnosticKind::Scene3dSubjectOverlap)
        .map(|d| d.path.as_str())
        .collect();
    assert!(
        overlap_paths.contains(&"layers[1]"),
        "text overlap must be reported: {diags:?}"
    );
    assert!(
        overlap_paths.contains(&"layers[2]"),
        "non-backdrop container overlap must be reported: {diags:?}"
    );
    assert!(
        !overlap_paths.contains(&"layers[3]"),
        "full-canvas backdrop container must be ignored: {diags:?}"
    );
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn layout_reports_vector2d_ink_bbox_in_canvas_pixels() {
    let _cache_guard = crate::vector2d::cache::VECTOR2D_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let scene_json = serde_json::json!({
        "schema_version": "1.2",
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [{
            "type": "vector2d", "name": "art", "x": 100.0, "y": 50.0,
            "width": 200.0, "height": 100.0, "transparent": true,
            "script": "artboard(w=200,h=100,bg=\"none\"); rect(80,40,at=(30,20)) | fill(\"#FF0000\") | no_stroke();"
        }]
    });
    let scene: Scene = serde_json::from_value(scene_json).unwrap();
    let cache = std::env::temp_dir().join(format!(
        "rustren_layout_vector2d_bbox_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let assets = AssetStore::load_for_layout_with_base(&scene, &cache, None).unwrap();
    let layout = inspect_layout_at_time(&scene, &assets, 0.0).unwrap();
    let bbox = layout[0]
        .ink_bbox
        .expect("vector2d layer must expose ink_bbox");
    assert!(bbox.iter().all(|v| v.is_finite()), "bbox={bbox:?}");
    assert!((bbox[0] - 130.0).abs() <= 2.0, "x0={bbox:?}");
    assert!((bbox[1] - 70.0).abs() <= 2.0, "y0={bbox:?}");
    assert!((bbox[2] - 210.0).abs() <= 2.0, "x1={bbox:?}");
    assert!((bbox[3] - 110.0).abs() <= 2.0, "y1={bbox:?}");
    crate::vector2d::cache::clear_cache();
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn outlined_text_respects_layer_opacity() {
    // Stack the two text rows vertically so wide host fallback fonts on CI
    // runners (e.g. DejaVu Sans on Ubuntu) can never overlap horizontally and
    // double-composite `0.4 + 0.4*(1-0.4) = 0.64` (163).
    let scene_json = serde_json::json!({
        "schema_version": "1.2",
        "canvas": { "width": 320, "height": 260, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [
            {
                "type": "text", "name": "outlined", "content": "AA",
                "x": 20.0, "y": 10.0, "font_size": 64.0,
                "color": "#FFFFFF", "opacity": 0.4,
                "outline": { "color": "#000000CC", "width": 4.0 }
            },
            {
                "type": "text", "name": "plain", "content": "AA",
                "x": 20.0, "y": 140.0, "font_size": 64.0,
                "color": "#FFFFFF", "opacity": 0.4
            }
        ]
    });
    let scene: Scene = serde_json::from_value(scene_json).unwrap();
    let cache = std::env::temp_dir().join(format!(
        "rustren_outlined_opacity_cache_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&cache);
    let assets = AssetStore::load_for_scene_with_base(&scene, &cache, None).unwrap();
    clear_extra_render_caches();
    let frame = render_frame_at_time(&scene, &assets, 0.0).unwrap();
    let peak_luma = |y0: usize, y1: usize| -> u8 {
        let mut best = 0u8;
        for y in y0..y1 {
            for x in 10..310 {
                let idx = (y * 320 + x) * 4;
                best = best.max(frame[idx]);
            }
        }
        best
    };
    let outlined_peak = peak_luma(0, 115);
    let plain_peak = peak_luma(130, 255);
    assert!(
        (90..=115).contains(&outlined_peak),
        "outlined text at opacity 0.4 should dim to ~102, got {outlined_peak} (plain={plain_peak})"
    );
    assert!(
        outlined_peak.abs_diff(plain_peak) <= 2,
        "outlined peak {outlined_peak} should match plain peak {plain_peak}"
    );
    let _ = std::fs::remove_dir_all(&cache);
}
