//! Deterministic, zero-dependency property-based test suite derived from
//! rustren's git bug-fix history.
//!
//! Every historical bug class fixed across the repository is encoded as a
//! seeded randomized + adversarial edge-case property test (NaN, 0, -0.0,
//! negative, huge values, unicode/RTL/emoji, empty strings, extreme aspect
//! ratios, boundary timestamps).
//!
//! # Historical Commit -> Property Test Catalog
//! - `719abd4` (inline CSS style, line-height multiplier, gate/qa/lint thresholds):
//!   `prop_line_height_multiplier_vs_pixel`, `prop_html_inline_css_style_and_px_stripping`
//! - `0f086ea`, `d03b099`, `1517c87` (HTML self-closing tags, snake_case lint/fix, JSON auto-fix, shorthand hex):
//!   `prop_html_self_closing_and_snake_case_fix_idempotent`, `prop_json_auto_fix_idempotence_and_preservation`
//! - `8d68e47`, `83b282a`, `5166220` (stroke-only circle/rect, radial-gradient on rect, grain-mode, dropped low_contrast):
//!   `prop_html_stroke_only_radial_gradient_and_grain_mode`
//! - `1699f0f`, `0f543e3`, `8f47622` (template `{{var|default}}` & `data-composition-variables`):
//!   `prop_html_template_variable_substitution`
//! - `46d8c0b`, `74517c7`, `2b4afe4` (container transform on text, unclipped parent_transform, cascade_opacity, clip):
//!   `prop_container_transform_cascade_opacity_and_clip`
//! - `0abd250`, `d4c0851`, `9bd5513`, `fa9805e` (circle cx/cy vs x/y, POSITION_KEYFRAME_AT_ORIGIN flex exemption, static_monolithic_svg, unknown fields):
//!   `prop_circle_cx_cy_vs_xy_semantics_and_lint`, `prop_lint_position_origin_flex_exemption_and_monolithic_svg`
//! - `b21e26f`, `10c48c3` (draft preview scaling, pivot preservation, grain strip, scale_x/y, anchor/skew):
//!   `prop_draft_preview_scaling_pivot_and_grain_invariants`, `prop_anchor_pivot_skew_transform_and_text_animator`
//! - `fd5944e`, `4b9c417`, `e3e345e`, `3cd8e2b` (RGBA premultiply halo fix, VideoAsset windowed decode/concurrency, URL ext sanitize, image eviction):
//!   `prop_premultiply_rgba_no_white_halo_and_invariants`, `prop_video_asset_clamping_and_concurrency`,
//!   `prop_url_extension_sanitization_and_local_asset_resolution`
//! - `6de570f`, `4dcdb1f`, `f084807`, `ecfd2ce` (eval_property clamping, spring physics, cubic bezier, yoyo/repeat, math expr, hex colors):
//!   `prop_animation_eval_property_clamping_repeat_yoyo`, `prop_spring_physics_and_cubic_bezier_stability`,
//!   `prop_math_expression_and_hex_color_parsing`
//! - `e070e1e`, `9fa4f13` (SSRF IP blocking, ServiceLimits FX/nesting/layer caps, text_animator matrix):
//!   `prop_ssrf_ip_blocking_comprehensive`, `prop_service_limits_fx_depth_and_count_hardening`
//! - `4f17515`, `958d3f7` (SRT/VTT caption parsing & half-open cue boundaries):
//!   `prop_srt_vtt_caption_parsing_and_half_open_boundaries`
//! - `772491f`, `719abd4` (layout overlap/clip/overflow diagnostics & text line-height overlap tolerance):
//!   `prop_layout_diagnostics_overlap_overflow_and_clipping`
//! - `129e648`, `9bd5513`, `c945fec`, `f95e0a1` (Lottie offscreen clip, split-dim `p.s=true`, 3-digit hex & empty overrides):
//!   `prop_lottie_clip_split_pos_and_color_overrides`
//! - `d4c0851`, `0abd250` (structdiff exact >2^53 integers, 128-depth cap, key-order invariance):
//!   `prop_structdiff_reflexive_symmetric_bigint_and_depth_cap`
//! - `b9f2b4a`, `fae0a7f`, `10c48c3` (static prefix parity, shadow/warp cache keys, grain modes, temporal dedup):
//!   `prop_render_determinism_static_prefix_and_cache_key_isolation`
//! - `a891e00`, `313fd97`, `60ebb2a` (QA ffmpeg parsers, vCPU partitioning, waveform bars & beat detection):
//!   `prop_qa_parsers_and_audio_dsp_invariants`
//! - `782b23a`, `35b8851` (2.5D camera rest identity & bounds, semver total-order invariants):
//!   `prop_camera25d_transform_and_semver_order`
//! - Exposed current-code regressions cataloged with minimal counterexamples:
//!   `prop_exposed_current_bugs_minimal_counterexamples`

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::animation::{
    apply_easing, apply_easing_with_bezier, eval_color_property, eval_cubic_bezier,
    eval_math_expression, eval_property, eval_spring_physics, parse_rgba_u8,
};
use crate::assets::{
    AssetStore, MIN_VIDEO_CACHE_MAX_MB, VideoAsset, premultiply_rgba, resolve_local_asset,
    resolve_to_path_with_base, resolve_video_cache_bytes,
};
use crate::captions::{active_cue_at, parse_srt, parse_vtt};
use crate::compilers::html::{parse_html_scene, parse_html_scene_with_base, substitute_variables};
use crate::encoder::{compute_vcpu_partition, detect_beats_from_pcm, sample_waveform_bars};
use crate::fix::{fix_html_str, fix_json_str, fix_json_value, named_color_to_hex};
use crate::lint::{collect_lint_warnings_structured, validate_no_unknown_fields};
use crate::manifest::compute_segment_cache_key;
use crate::qa::{parse_blackdetect, parse_ebur128_summary, parse_freezedetect};
use crate::renderer::camera25d::{CameraState, compute_plane_camera_transform};
use crate::renderer::inspect::{
    LayoutDiagnosticKind, diagnose_layout_at_time, inspect_layout_at_time,
};
use crate::renderer::{
    build_static_prefix_pixmap, clear_render_caches, compute_frame_temporal_signature,
    parse_hex_color, render_frame, render_frame_at_time, render_frame_with_base,
};
use crate::schema::{
    AnchorSpec, AnimProperty, AnimValue, Animation, CameraPreset, Easing, GradientTypeSpec,
    GrainMode, Keyframe, LayerKind, PositionSpec, RepeatMode, RepeatSpec, Scene, SpringConfig,
    WorldCameraSpec,
};
use crate::security::{ServiceLimits, validate_remote_url, validate_scene_for_service};
use crate::source_map::lint_html_source;
use crate::structdiff::compare as structdiff_compare;
use crate::update::{is_newer, parse_semver};

/// Zero-dependency deterministic SplitMix64 PRNG for reproducible property trials.
struct SeededRng {
    state: u64,
}

impl SeededRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    fn next_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn range_usize(&mut self, lo: usize, hi_excl: usize) -> usize {
        debug_assert!(lo < hi_excl);
        lo + (self.next_u64() as usize % (hi_excl - lo))
    }

    fn range_u32(&mut self, lo: u32, hi_incl: u32) -> u32 {
        debug_assert!(lo <= hi_incl);
        let span = (hi_incl - lo) as u64 + 1;
        lo + (self.next_u64() % span) as u32
    }

    fn range_u8(&mut self, lo: u8, hi_incl: u8) -> u8 {
        self.range_u32(lo as u32, hi_incl as u32) as u8
    }

    fn unit_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32)
    }

    fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit_f32()
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = self.range_usize(0, items.len());
        &items[idx]
    }

    fn hex6(&mut self) -> String {
        format!("#{:06X}", self.next_u32() & 0x00FF_FFFF)
    }

    fn hex3(&mut self) -> String {
        format!("#{:03x}", self.next_u32() & 0x0FFF)
    }

    fn hex8(&mut self) -> String {
        format!("#{:08x}", self.next_u32())
    }

    fn unicode_str(&mut self, max_tokens: usize) -> String {
        const TOKENS: &[&str] = &[
            "a", "Z", "0", " ", "Halo", "世界", "مرحبا", "café", "🔥", "€", "—", "Ω", "Rust",
            "123",
        ];
        let len = self.range_usize(0, max_tokens + 1);
        let mut s = String::new();
        for _ in 0..len {
            s.push_str(self.choose(TOKENS));
        }
        s
    }

    fn garbage_str(&mut self, max_len: usize) -> String {
        const CHARS: &[char] = &[
            'a', '0', '9', '#', ':', ';', ',', '.', '-', '_', '/', '<', '>', '"', '\'', '{', '}',
            '(', ')', ' ', '\n', '\r', '\t', '%', '?', '&', '@', '[', ']', 'é', '€', '中', '🎉',
            'ا', '\u{feff}',
        ];
        let len = self.range_usize(0, max_len + 1);
        let mut s = String::with_capacity(len * 2);
        for _ in 0..len {
            s.push(*self.choose(CHARS));
        }
        s
    }
}

fn empty_assets() -> AssetStore {
    AssetStore {
        fonts: Vec::new(),
        images: HashMap::new(),
        svgs: HashMap::new(),
        lotties: HashMap::new(),
        videos: HashMap::new(),
        audio_paths: Vec::new(),
        audio_envelopes: HashMap::new(),
        captions: HashMap::new(),
        #[cfg(feature = "exp-3d")]
        mesh3d: HashMap::new(),
        scene3d_paths: std::collections::HashMap::new(),
    }
}

fn px_at(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

fn non_bg_bbox(buf: &[u8], w: u32, h: u32, bg: [u8; 4]) -> Option<(u32, u32, u32, u32, usize)> {
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut count = 0usize;
    for y in 0..h {
        for x in 0..w {
            let p = px_at(buf, w, x, y);
            if p != bg {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                count += 1;
            }
        }
    }
    if count == 0 {
        None
    } else {
        Some((min_x, min_y, max_x, max_y, count))
    }
}

fn mk_anim(
    property: AnimProperty,
    from: f32,
    to: f32,
    start_sec: f32,
    end_sec: f32,
    easing: Easing,
) -> Animation {
    Animation {
        property,
        expr: None,
        from: AnimValue::Number(from),
        to: AnimValue::Number(to),
        start_sec,
        end_sec,
        keyframes: Vec::new(),
        easing,
        bezier: None,
        spring: None,
        repeat: None,
        yoyo: false,
    }
}

// ============================================================================
// 1. Commit 719abd4: line_height CSS multiplier (<= 5.0) vs absolute pixel (> 5.0)
// ============================================================================
#[test]
fn prop_line_height_multiplier_vs_pixel() {
    const SEED: u64 = 0x719A_BD40_0001;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();

    let edge_lh: &[Option<f32>] = &[
        None,
        Some(0.0),
        Some(-2.5),
        Some(0.5),
        Some(1.0),
        Some(1.35),
        Some(5.0),
        Some(5.01),
        Some(64.0),
        Some(f32::NAN),
    ];

    for trial in 0..160 {
        let font_size = if trial < 10 {
            [12.0, 20.0, 32.0, 48.0, 72.0, 96.0, 120.0, 16.0, 28.0, 60.0][trial]
        } else {
            rng.range_f32(10.0, 110.0).round()
        };
        let scale = if trial % 7 == 0 {
            1.0
        } else {
            rng.range_f32(0.5, 2.5)
        };
        let lh = if trial < edge_lh.len() {
            edge_lh[trial]
        } else if rng.next_bool() {
            Some(rng.range_f32(0.4, 5.0))
        } else {
            Some(rng.range_f32(5.1, 180.0))
        };
        let num_lines = rng.range_usize(1, 5);
        let content = (0..num_lines)
            .map(|i| format!("Line{i}"))
            .collect::<Vec<_>>()
            .join("\n");

        let mut scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 1000, "height": 1000, "fps": 30, "duration_secs": 1.0 },
            "layers": [{
                "type": "text",
                "x": 20, "y": 20,
                "content": content,
                "font_size": font_size,
                "scale": scale,
                "color": "#FFFFFF"
            }]
        }))
        .unwrap();
        if let LayerKind::Text { line_height, .. } = &mut scene.layers[0].kind {
            *line_height = lh;
        }

        let infos = inspect_layout_at_time(&scene, &assets, 0.0)
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: inspect failed: {e}"));
        let tm = infos[0]
            .text_measured
            .as_ref()
            .expect("text must report text_measured");

        assert!(
            tm.height.is_finite() && tm.height > 0.0,
            "seed={SEED:#x} trial={trial} lh={lh:?} fs={font_size}: invalid measured height {}",
            tm.height
        );
        assert_eq!(
            tm.line_count, num_lines,
            "seed={SEED:#x} trial={trial}: unexpected line count"
        );

        let expected_single = match lh {
            Some(v) if v > 0.0 && v <= 5.0 => font_size * v,
            Some(v) if v > 5.0 => v,
            _ => font_size * 1.25,
        };
        let expected_h = (num_lines as f32 * expected_single * scale).ceil();
        assert!(
            (tm.height - expected_h).abs() <= 1.0,
            "seed={SEED:#x} trial={trial} fs={font_size} lh={lh:?} scale={scale} lines={num_lines}: got {}, expected {}",
            tm.height,
            expected_h
        );

        // Multiplier values in [1.0, 5.0] must NEVER collapse to 1..5px.
        if let Some(v) = lh
            && (1.0..=5.0).contains(&v)
            && font_size >= 16.0
        {
            assert!(
                tm.height >= font_size * scale * 0.99,
                "seed={SEED:#x} trial={trial}: multiplier line_height={v} collapsed height to {}",
                tm.height
            );
        }
    }
}

// ============================================================================
// 2. Commit 719abd4: Inline CSS style="..." parsing, aliases & px/PX stripping
// ============================================================================
#[test]
fn prop_html_inline_css_style_and_px_stripping() {
    const SEED: u64 = 0x719A_BD40_0002;
    let mut rng = SeededRng::new(SEED);

    for trial in 0..250 {
        let left = rng.range_u32(0, 1200) as f32;
        let top = rng.range_u32(0, 900) as f32;
        let width = rng.range_u32(10, 800) as f32;
        let height = rng.range_u32(10, 600) as f32;
        let radius = rng.range_u32(0, 60) as f32;
        let opacity = (rng.range_u32(1, 100) as f32) / 100.0;
        let font_size = rng.range_u32(12, 120) as f32;
        let lh = (rng.range_u32(10, 30) as f32) / 10.0;
        let bg_early = rng.hex6();
        let bg_final = rng.hex6();
        let px_suffix = *rng.choose(&["px", "PX", ""]);
        let explicit_x_override = rng.next_bool();
        let explicit_x = rng.range_u32(0, 500) as f32;
        let dir = if rng.next_bool() { "row" } else { "column" };

        let x_attr = if explicit_x_override {
            format!(r#" x="{explicit_x}""#)
        } else {
            String::new()
        };

        // Include duplicate keys (last wins), semicolons inside parens, uppercase keys, and junk entries.
        let html = format!(
            r#"<scene width="1920" height="1080" fps="30" duration="2">
              <rect{x_attr} style="LEFT: {left}{px_suffix}; top: {top}{px_suffix}; width: {width}{px_suffix}; height: {height}{px_suffix}; border-radius: {radius}{px_suffix}; background-color: {bg_early}; background-color: {bg_final}; opacity: {opacity}; ; bad-decl-no-colon; empty:;" />
              <text style="left: {left}{px_suffix}; top: {top}{px_suffix}; font-size: {font_size}{px_suffix}; line-height: {lh}; color: {bg_final};">Hello {trial}</text>
              <container style="flex-direction: {dir}; width: {width}{px_suffix}; height: {height}{px_suffix}; background: linear-gradient(45deg, #ff0000, #0000ff);"></container>
            </scene>"#
        );

        let scene = parse_html_scene(&html)
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: parse failed: {e}\n{html}"));
        assert_eq!(scene.layers.len(), 3, "seed={SEED:#x} trial={trial}");

        if let LayerKind::Rect {
            x,
            y,
            width: w,
            height: h,
            radius: r,
            color,
            opacity: op,
            ..
        } = &scene.layers[0].kind
        {
            let expected_x = if explicit_x_override {
                explicit_x
            } else {
                left
            };
            assert!(
                (*x - expected_x).abs() < 1e-3,
                "seed={SEED:#x} trial={trial}: x={x} expected={expected_x}"
            );
            assert!((*y - top).abs() < 1e-3);
            assert!((*w - width).abs() < 1e-3);
            assert!((*h - height).abs() < 1e-3);
            assert!((*r - radius).abs() < 1e-3);
            assert_eq!(color, &bg_final, "duplicate CSS property must let last win");
            assert!((*op - opacity).abs() < 1e-3);
        } else {
            panic!("expected rect");
        }

        if let LayerKind::Text {
            font_size: fs,
            line_height,
            color,
            ..
        } = &scene.layers[1].kind
        {
            assert!((*fs - font_size).abs() < 1e-3);
            assert!((line_height.unwrap() - lh).abs() < 1e-3);
            assert_eq!(color, &bg_final);
        } else {
            panic!("expected text");
        }

        if let LayerKind::Container {
            layout,
            width: cw,
            height: ch,
            gradient,
            ..
        } = &scene.layers[2].kind
        {
            let dir_ok = if dir == "row" {
                matches!(layout.direction, crate::schema::FlexDirectionSpec::Row)
            } else {
                matches!(layout.direction, crate::schema::FlexDirectionSpec::Column)
            };
            assert!(dir_ok, "seed={SEED:#x} trial={trial}: flex-direction={dir}");
            assert!((cw.unwrap() - width).abs() < 1e-3);
            assert!((ch.unwrap() - height).abs() < 1e-3);
            assert!(gradient.is_some(), "linear-gradient inside style must parse");
        } else {
            panic!("expected container");
        }
    }

    // Fuzz style="..." with arbitrary unicode / unbalanced parens / semicolons: must never panic.
    for trial in 0..100 {
        let junk = rng.garbage_str(60).replace('"', "'");
        let html = format!(r#"<scene width="100" height="100"><rect style="{junk}" /></scene>"#);
        let _ = parse_html_scene(&html);
        let _ = trial;
    }
}

// ============================================================================
// 3. Commits 0f086ea, d03b099: HTML self-closing expansion & snake_case auto-fix
// ============================================================================
#[test]
fn prop_html_self_closing_and_snake_case_fix_idempotent() {
    const SEED: u64 = 0x0F08_6EA0_0003;
    let mut rng = SeededRng::new(SEED);

    let snake_pairs = [
        ("font_size", "font-size", "32px"),
        ("border_width", "border-width", "4px"),
        ("border_color", "border-color", "white"),
        ("line_height", "line-height", "1.4"),
        ("text_align", "text-align", "center"),
        ("max_width", "max-width", "400px"),
        ("start_sec", "start-sec", "0.5s"),
        ("end_sec", "end-sec", "2.0s"),
        ("clip_feather", "clip-feather", "8"),
        ("cascade_opacity", "cascade-opacity", "true"),
        ("justify_content", "justify-content", "center"),
        ("align_items", "align-items", "center"),
    ];
    let named_colors = ["white", "black", "red", "blue", "cyan", "transparent", "pink"];

    for trial in 0..250 {
        let count = rng.range_usize(2, 7);
        let mut body = String::new();
        for i in 0..count {
            let x = rng.range_u32(0, 400);
            let y = rng.range_u32(0, 400);
            let col = *rng.choose(&named_colors);
            let short_hex = rng.hex3();
            let &(snake_k, _, val) = rng.choose(&snake_pairs);
            match i % 3 {
                0 => {
                    // Self-closing <rect/> with quoted `/` and `>` inside attributes
                    body.push_str(&format!(
                        r#"  <rect name="a/b>c_{i}" x="{x}px" y="{y}" width="80px" height="40px" color="{col}" border_width="2" />"#
                    ));
                }
                1 => {
                    body.push_str(&format!(
                        r#"  <circle cx="{x}" cy="{y}" r="25px" color="{short_hex}" {snake_k}="{val}" />"#
                    ));
                }
                _ => {
                    body.push_str(&format!(
                        r#"  <text x="{x}" y="{y}" font_size="24px" color="{col}" position="center" />"#
                    ));
                }
            }
            body.push('\n');
        }
        let html = format!(
            "<scene width=\"640\" height=\"360\" fps=\"30\" duration=\"3\">\n{body}</scene>"
        );

        // 1. Self-closing siblings must stay flat siblings, never nested into the previous tag.
        let scene = parse_html_scene(&html)
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: parse failed: {e}"));
        assert_eq!(
            scene.layers.len(),
            count,
            "seed={SEED:#x} trial={trial}: self-closing tags collapsed/nested (got {} vs {})",
            scene.layers.len(),
            count
        );

        // 2. lint_html_source should catch snake_case / unit / named-color issues.
        let pre_issues = lint_html_source(&html);
        assert!(
            !pre_issues.is_empty(),
            "seed={SEED:#x} trial={trial}: expected source lint issues on dirty HTML"
        );

        // 3. fix_html_str must converge cleanly within 2 passes (pass 1 fixes snake_case attr
        //    renames, pass 2 fixes unit/color values on those newly renamed attrs, pass 3 = 0 fixes).
        let (fixed1, fixes1) = fix_html_str(&html);
        assert!(
            !fixes1.is_empty(),
            "seed={SEED:#x} trial={trial}: expected fixes from fix_html_str"
        );
        let (fixed2, _fixes2) = fix_html_str(&fixed1);
        let (fixed3, fixes3) = fix_html_str(&fixed2);
        assert!(
            fixes3.is_empty() && fixed3 == fixed2,
            "seed={SEED:#x} trial={trial}: fix_html_str did not stabilize after 2 passes! fixes3={fixes3:?}"
        );

        // 4. Fixed HTML must still parse with identical layer count and zero snake_case warnings.
        let fixed_scene = parse_html_scene(&fixed2)
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: fixed HTML failed: {e}"));
        assert_eq!(fixed_scene.layers.len(), count);
        let post_snake: Vec<_> = lint_html_source(&fixed2)
            .into_iter()
            .filter(|i| i.code == "snake_case_attr")
            .collect();
        assert!(
            post_snake.is_empty(),
            "seed={SEED:#x} trial={trial}: residual snake_case warnings: {post_snake:?}"
        );
    }
}

// ============================================================================
// 4. Commits 8d68e47, 83b282a, 5166220: stroke-only shapes, radial-gradient, grain-mode
// ============================================================================
#[test]
fn prop_html_stroke_only_radial_gradient_and_grain_mode() {
    const SEED: u64 = 0x8D68_E470_0004;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();

    for trial in 0..120 {
        let stroke_col = format!(
            "#{:02X}{:02X}{:02X}",
            rng.range_u8(120, 255),
            rng.range_u8(40, 255),
            rng.range_u8(40, 255)
        );
        let bw = rng.range_u32(2, 6);
        let cx_pct = rng.range_u32(10, 90);
        let cy_pct = rng.range_u32(10, 90);
        let g1 = rng.hex6();
        let g2 = rng.hex6();
        let use_fine = rng.next_bool();
        let gm_attr = match (use_fine, rng.next_bool()) {
            (true, true) => r#"grain-mode="fine""#,
            (true, false) => r#"grain_mode="fine""#,
            (false, true) => r#"grain-mode="film""#,
            (false, false) => "",
        };

        let html = format!(
            r##"<scene width="80" height="80" fps="30" duration="1" background="#000000">
              <rect x="10" y="10" width="60" height="60" border-color="{stroke_col}" border-width="{bw}" {gm_attr} />
              <circle cx="40" cy="40" r="24" stroke="{stroke_col}" stroke-width="{bw}" />
              <rect x="0" y="0" width="20" height="20" color="radial-gradient(circle at {cx_pct}% {cy_pct}%, {g1}, {g2})" />
            </scene>"##
        );

        let scene = parse_html_scene(&html)
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: parse failed: {e}"));

        // Stroke-only rect & circle MUST default fill color to #00000000, NOT #FFFFFF.
        if let LayerKind::Rect { color, .. } = &scene.layers[0].kind {
            assert_eq!(color, "#00000000", "seed={SEED:#x} trial={trial}");
        }
        assert_eq!(
            scene.layers[0].grain_mode,
            if use_fine {
                GrainMode::Fine
            } else {
                GrainMode::Film
            },
            "seed={SEED:#x} trial={trial}"
        );
        if let LayerKind::Circle { color, .. } = &scene.layers[1].kind {
            assert_eq!(color, "#00000000", "seed={SEED:#x} trial={trial}");
        }
        if let LayerKind::Rect { gradient, .. } = &scene.layers[2].kind {
            let g = gradient
                .as_ref()
                .expect("rect radial-gradient must be parsed");
            assert_eq!(g.kind, GradientTypeSpec::Radial);
            assert!((g.cx.unwrap() - cx_pct as f32 / 100.0).abs() < 1e-4);
            assert!((g.cy.unwrap() - cy_pct as f32 / 100.0).abs() < 1e-4);
            assert_eq!(g.stops.len(), 2);
        }

        // Render stroke-only circle alone and verify center pixel stays pure black background!
        if trial < 40 {
            let single_html = format!(
                r##"<scene width="80" height="80" fps="30" duration="1" background="#000000">
                  <circle cx="40" cy="40" r="24" stroke="{stroke_col}" stroke-width="{bw}" />
                </scene>"##
            );
            let sc = parse_html_scene(&single_html).unwrap();
            let buf = render_frame_at_time(&sc, &assets, 0.0).unwrap();
            assert_eq!(
                px_at(&buf, 80, 40, 40),
                [0, 0, 0, 255],
                "seed={SEED:#x} trial={trial}: stroke-only circle center leaked fill!"
            );
            // Perimeter at (40 + 24, 40) must NOT be background.
            assert_ne!(
                px_at(&buf, 80, 64, 40),
                [0, 0, 0, 255],
                "seed={SEED:#x} trial={trial}: stroke-only circle rim was not rendered!"
            );
        }
    }
}

// ============================================================================
// 5. Commits 1699f0f, 0f543e3, 8f47622: Template variable substitution & defaults
// ============================================================================
#[test]
fn prop_html_template_variable_substitution() {
    const SEED: u64 = 0x0F54_3E30_0005;
    let mut rng = SeededRng::new(SEED);

    for trial in 0..300 {
        let mut vars = HashMap::new();
        let val_a = rng.unicode_str(3);
        let val_b = rng.range_u32(10, 500).to_string();
        vars.insert("a".to_string(), val_a.clone());
        vars.insert("num".to_string(), val_b.clone());

        let def_c = rng.unicode_str(2);
        let def_c_clean = def_c.replace("}}", "").replace("{{", "");
        let tpl = format!(
            "pre-{{{{ a }}}}-{{{{num|999}}}}-{{{{missing|{def_c_clean}}}}}-{{{{unresolved}}}}-{{{{unclosed"
        );
        let out = substitute_variables(&tpl, &vars);
        let expected = format!(
            "pre-{val_a}-{val_b}-{}-{{{{unresolved}}}}-{{{{unclosed",
            def_c_clean.trim()
        );
        assert_eq!(out, expected, "seed={SEED:#x} trial={trial}");
    }

    // `data-composition-variables` defaults must be applied on initial HTML parse (0f543e3).
    for trial in 0..80 {
        let w = rng.range_u32(20, 300);
        let col = rng.hex6();
        let html = format!(
            r#"<html data-composition-variables='[{{"id":"box_w","default":{w}}},{{"id":"tint","default":"{col}"}}]'>
              <scene width="400" height="400" fps="30" duration="1">
                <rect x="10" y="10" width="{{{{box_w}}}}" height="50" color="{{{{tint}}}}" />
              </scene>
            </html>"#
        );
        let sc = parse_html_scene(&html)
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: {e}"));
        if let LayerKind::Rect { width, color, .. } = &sc.layers[0].kind {
            assert!((*width - w as f32).abs() < 1e-3);
            assert_eq!(color, &col);
        } else {
            panic!("expected rect");
        }
    }

    // Commit 83b282a: nested <include> inside <container> preserves PositionSpec::Absolute when x/y or position="absolute" is set.
    let tmp_dir = std::env::temp_dir().join(format!(
        "rustren_prop_inc_{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let comp_path = tmp_dir.join("badge.html");
    std::fs::write(
        &comp_path,
        r##"<component><rect x="{{bx|10}}" y="{{by|20}}" width="30" height="30" color="#FFFFFF" /></component>"##,
    )
    .unwrap();
    for trial in 0..30 {
        let bx = rng.range_u32(5, 200);
        let by = rng.range_u32(5, 200);
        let explicit_rel = trial % 3 == 0;
        let inc_tag = if explicit_rel {
            format!(r#"<include src="badge.html" position="relative" bx="{bx}" by="{by}" />"#)
        } else if trial % 3 == 1 {
            format!(r#"<include src="badge.html" x="{bx}" y="{by}" bx="{bx}" by="{by}" />"#)
        } else {
            format!(r#"<include src="badge.html" position="absolute" bx="{bx}" by="{by}" />"#)
        };
        let host = format!(
            r#"<scene width="400" height="400" fps="30" duration="1"><container width="300" height="300">{inc_tag}</container></scene>"#
        );
        let sc = parse_html_scene_with_base(&host, Some(&tmp_dir))
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: include failed: {e}"));
        if let LayerKind::Container { children, .. } = &sc.layers[0].kind {
            assert_eq!(children.len(), 1);
            let expected_pos = if explicit_rel {
                PositionSpec::Relative
            } else {
                PositionSpec::Absolute
            };
            assert_eq!(
                children[0].position, expected_pos,
                "seed={SEED:#x} trial={trial}: nested <include> position mismatch"
            );
        } else {
            panic!("expected container");
        }
    }
    let _ = std::fs::remove_dir_all(&tmp_dir);

    // Fuzz arbitrary garbage with braces: must never panic or loop infinitely.
    for _ in 0..150 {
        let raw = rng.garbage_str(80);
        let _ = substitute_variables(&raw, &HashMap::new());
    }
}

// ============================================================================
// 6. Commits 46d8c0b, 74517c7, 2b4afe4: Container transform on text, cascade_opacity, clip
// ============================================================================
#[test]
fn prop_container_transform_cascade_opacity_and_clip() {
    const SEED: u64 = 0x46D8_C0B0_0006;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();
    let bg = [0u8, 0, 0, 255];

    for trial in 0..70 {
        let cw = 120u32;
        let ch = 120u32;
        let cx = rng.range_u32(16, 40);
        let cy = rng.range_u32(16, 40);
        let bw = rng.range_u32(36, 56);
        let bh = rng.range_u32(36, 56);

        // (A) Clip invariant: when clip=true, ZERO pixels outside [cx..cx+bw, cy..cy+bh] may differ from bg.
        let clip_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": cw, "height": ch, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "container",
                "x": cx, "y": cy, "width": bw, "height": bh,
                "clip": true,
                "children": [{
                    "type": "rect",
                    "position": "absolute",
                    "x": -30, "y": -30, "width": bw + 60, "height": bh + 60,
                    "color": "#FF3366"
                }]
            }]
        }))
        .unwrap();
        let buf = render_frame_at_time(&clip_scene, &assets, 0.0).unwrap();
        let (x0, y0, x1, y1, cnt) = non_bg_bbox(&buf, cw, ch, bg)
            .unwrap_or_else(|| panic!("seed={SEED:#x} trial={trial}: clipped child disappeared"));
        assert!(cnt > 0);
        assert!(
            x0 >= cx && y0 >= cy && x1 < cx + bw && y1 < cy + bh,
            "seed={SEED:#x} trial={trial}: clipped child leaked outside [{cx}..{}, {cy}..{}]: got [{x0}..{x1}, {y0}..{y1}]",
            cx + bw,
            cy + bh
        );

        // (B) cascade_opacity invariant: opacity=0 hides child; mid opacity attenuates child vs opacity=1.
        let mid_op = rng.range_f32(0.25, 0.7);
        let make_op_scene = |op: f32, clip: bool| -> Scene {
            serde_json::from_value(json!({
                "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
                "layers": [{
                    "type": "container",
                    "x": 0, "y": 0, "width": 64, "height": 64,
                    "clip": clip,
                    "opacity": op,
                    "cascade_opacity": true,
                    "children": [{
                        "type": "rect",
                        "position": "absolute",
                        "x": 16, "y": 16, "width": 32, "height": 32,
                        "color": "#FFFFFF"
                    }]
                }]
            }))
            .unwrap()
        };
        let clip_flag = rng.next_bool();
        let buf_zero = render_frame_at_time(&make_op_scene(0.0, clip_flag), &assets, 0.0).unwrap();
        assert!(
            non_bg_bbox(&buf_zero, 64, 64, bg).is_none(),
            "seed={SEED:#x} trial={trial}: cascade_opacity=true with opacity=0 leaked pixels"
        );
        let buf_mid =
            render_frame_at_time(&make_op_scene(mid_op, clip_flag), &assets, 0.0).unwrap();
        let buf_full = render_frame_at_time(&make_op_scene(1.0, clip_flag), &assets, 0.0).unwrap();
        let p_mid = px_at(&buf_mid, 64, 32, 32)[0];
        let p_full = px_at(&buf_full, 64, 32, 32)[0];
        assert!(
            p_mid > 10 && p_mid < p_full,
            "seed={SEED:#x} trial={trial} op={mid_op}: expected 10 < {p_mid} < {p_full}"
        );

        // (C) Commit 46d8c0b: Unclipped transformed container MUST apply its transform to Text children
        //     (both plain text and per-unit text_animator).
        if trial < 20 {
            let use_anim = trial % 2 == 1;
            let scale_v = rng.range_f32(1.4, 2.0);
            let make_text_container = |scale: f32| -> Scene {
                let mut text_obj = json!({
                    "type": "text",
                    "position": "absolute",
                    "x": 4, "y": 4,
                    "content": "HI",
                    "font_size": 20,
                    "color": "#FFFFFF"
                });
                if use_anim {
                    text_obj["text_animator"] = json!({
                        "mode": "char",
                        "start_sec": 0.0,
                        "stagger_secs": 0.0,
                        "duration_secs": 0.01,
                        "opacity_from": 1.0,
                        "scale_from": 1.0
                    });
                }
                serde_json::from_value(json!({
                    "canvas": { "width": 128, "height": 128, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
                    "layers": [{
                        "type": "container",
                        "x": 20, "y": 20, "width": 80, "height": 80,
                        "clip": false,
                        "pivot_x": 0.0, "pivot_y": 0.0,
                        "scale": scale,
                        "children": [text_obj]
                    }]
                }))
                .unwrap()
            };
            let b1 = render_frame_at_time(&make_text_container(1.0), &assets, 0.5).unwrap();
            let b2 = render_frame_at_time(&make_text_container(scale_v), &assets, 0.5).unwrap();
            let (_, _, _, _, c1) =
                non_bg_bbox(&b1, 128, 128, bg).expect("text must render at scale 1");
            let (_, _, _, _, c2) =
                non_bg_bbox(&b2, 128, 128, bg).expect("text must render at scaled container");
            assert!(
                c2 > c1,
                "seed={SEED:#x} trial={trial} use_anim={use_anim} scale={scale_v}: container scale did not scale text pixels ({c2} <= {c1})"
            );
        }
    }
}

// ============================================================================
// 7. Commit 0abd250: Circle cx/cy (absolute) vs x/y (additive offset) & lint
// ============================================================================
#[test]
fn prop_circle_cx_cy_vs_xy_semantics_and_lint() {
    const SEED: u64 = 0x0ABD_2500_0007;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();

    for trial in 0..120 {
        let base_cx = rng.range_u32(30, 60) as f32;
        let base_cy = rng.range_u32(30, 60) as f32;
        let delta_x = rng.range_u32(10, 25) as f32;
        let target_cx = rng.range_u32(65, 95) as f32;

        // Circle animating X (additive offset): MUST trigger CIRCLE_XY_ANIMATION, NOT POSITION_KEYFRAME_AT_ORIGIN.
        let xy_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 120, "height": 120, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "circle",
                "cx": base_cx, "cy": base_cy, "r": 10,
                "color": "#00FF00",
                "animations": [{
                    "property": "x", "from": 0.0, "to": delta_x, "start_sec": 0.0, "end_sec": 1.0
                }]
            }]
        }))
        .unwrap();
        let xy_codes: HashSet<&str> = collect_lint_warnings_structured(&xy_scene)
            .into_iter()
            .map(|w| w.code)
            .collect();
        assert!(
            xy_codes.contains("CIRCLE_XY_ANIMATION"),
            "seed={SEED:#x} trial={trial}: missing CIRCLE_XY_ANIMATION"
        );
        assert!(
            !xy_codes.contains("POSITION_KEYFRAME_AT_ORIGIN"),
            "seed={SEED:#x} trial={trial}: Circle x/y must be exempt from POSITION_KEYFRAME_AT_ORIGIN"
        );

        // Circle animating Cx (absolute): must NOT trigger CIRCLE_XY_ANIMATION.
        let cx_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 120, "height": 120, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "circle",
                "cx": base_cx, "cy": base_cy, "r": 10,
                "color": "#00FF00",
                "animations": [{
                    "property": "cx", "from": base_cx, "to": target_cx, "start_sec": 0.0, "end_sec": 1.0
                }]
            }]
        }))
        .unwrap();
        let cx_codes: HashSet<&str> = collect_lint_warnings_structured(&cx_scene)
            .into_iter()
            .map(|w| w.code)
            .collect();
        assert!(!cx_codes.contains("CIRCLE_XY_ANIMATION"));
        assert!(!cx_codes.contains("POSITION_KEYFRAME_AT_ORIGIN"));

        // Circle animating Cx toward origin (0) from base_cx > 24: MUST trigger POSITION_KEYFRAME_AT_ORIGIN.
        let origin_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 120, "height": 120, "fps": 30, "duration_secs": 1.0 },
            "layers": [{
                "type": "circle",
                "cx": base_cx, "cy": base_cy, "r": 10,
                "color": "#00FF00",
                "animations": [{
                    "property": "cx", "from": 6.0, "to": 0.0, "start_sec": 0.0, "end_sec": 1.0
                }]
            }]
        }))
        .unwrap();
        let orig_codes: HashSet<&str> = collect_lint_warnings_structured(&origin_scene)
            .into_iter()
            .map(|w| w.code)
            .collect();
        assert!(
            orig_codes.contains("POSITION_KEYFRAME_AT_ORIGIN"),
            "seed={SEED:#x} trial={trial}: expected POSITION_KEYFRAME_AT_ORIGIN on circle cx->0"
        );

        // Visual verification on a subset: X shifts additively to base_cx + delta_x, Cx moves absolutely to target_cx.
        if trial < 30 {
            let b_xy = render_frame_at_time(&xy_scene, &assets, 1.0).unwrap();
            let p_xy = px_at(&b_xy, 120, (base_cx + delta_x) as u32, base_cy as u32);
            assert!(
                p_xy[1] > 200,
                "seed={SEED:#x} trial={trial}: additive X failed to move circle to ({}, {})",
                base_cx + delta_x,
                base_cy
            );
            let b_cx = render_frame_at_time(&cx_scene, &assets, 1.0).unwrap();
            let p_cx = px_at(&b_cx, 120, target_cx as u32, base_cy as u32);
            assert!(
                p_cx[1] > 200,
                "seed={SEED:#x} trial={trial}: absolute Cx failed to move circle to ({target_cx}, {base_cy})"
            );
        }
    }
}

// ============================================================================
// 8. Commits d4c0851, 9bd5513, 8d68e47, fa9805e: Lint rules, monolithic SVG, unknown fields
// ============================================================================
#[test]
fn prop_lint_position_origin_flex_exemption_and_monolithic_svg() {
    const SEED: u64 = 0xD4C0_8510_0008;
    let mut rng = SeededRng::new(SEED);

    for trial in 0..200 {
        let is_portrait = rng.next_bool();
        let (w, h) = if is_portrait {
            (1080u32, 1920u32)
        } else {
            (1920u32, 1080u32)
        };
        let min_font = if is_portrait { 26.0 } else { 14.0 };
        let font_size = rng.range_f32(8.0, 40.0);

        // (A) Flex relative child animating x/y to 0 MUST NOT trigger POSITION_KEYFRAME_AT_ORIGIN (d4c0851).
        //     Low-contrast colors MUST NEVER trigger low_contrast (dropped in 8d68e47).
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": w, "height": h, "fps": 30, "duration_secs": 3.0, "background": "#111111" },
            "layers": [
                {
                    "type": "container",
                    "x": 100, "y": 400, "width": 500, "height": 300,
                    "children": [{
                        "type": "rect",
                        "position": "relative",
                        "x": 120, "y": 120, "width": 50, "height": 50,
                        "color": "#FFFFFF",
                        "animations": [{ "property": "y", "from": 10.0, "to": 0.0, "start_sec": 0.0, "end_sec": 1.0 }]
                    }]
                },
                {
                    "type": "text",
                    "x": 100, "y": 600,
                    "content": "Contrast test",
                    "font_size": font_size,
                    "color": "#121212"
                }
            ]
        }))
        .unwrap();
        let warnings = collect_lint_warnings_structured(&scene);
        let codes: HashSet<&str> = warnings.iter().map(|w| w.code).collect();
        assert!(
            !codes.contains("POSITION_KEYFRAME_AT_ORIGIN"),
            "seed={SEED:#x} trial={trial}: relative flex child falsely triggered POSITION_KEYFRAME_AT_ORIGIN"
        );
        assert!(
            !codes.contains("low_contrast"),
            "seed={SEED:#x} trial={trial}: dropped low_contrast warning reappeared"
        );
        assert_eq!(
            codes.contains("font_size"),
            font_size < min_font,
            "seed={SEED:#x} trial={trial}: font_size={font_size} portrait={is_portrait}"
        );

        // (B) Monolithic SVG thresholds (9bd5513): static inline SVG > 8192B OR >= 40 shapes warns;
        //     animated OR wave_warp OR small (< 40 shapes && <= 8192B) never warns.
        let shapes = rng.range_usize(1, 55);
        let animated = rng.next_bool();
        let mut svg = String::from(r#"<svg viewBox="0 0 100 100">"#);
        for s in 0..shapes {
            svg.push_str(&format!(r#"<rect x="{s}" y="0" width="1" height="1"/>"#));
        }
        svg.push_str("</svg>");
        let mut svg_layer = json!({
            "type": "svg",
            "x": 10, "y": 10, "width": 100, "height": 100,
            "src": svg
        });
        if animated {
            svg_layer["animations"] = json!([
                { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0 }
            ]);
        }
        let svg_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 400, "height": 400, "fps": 30, "duration_secs": 2.0 },
            "layers": [svg_layer]
        }))
        .unwrap();
        let has_mono = collect_lint_warnings_structured(&svg_scene)
            .iter()
            .any(|w| w.code == "static_monolithic_svg");
        let expected_mono = !animated && (shapes >= 40 || svg.len() > 8192);
        assert_eq!(
            has_mono, expected_mono,
            "seed={SEED:#x} trial={trial}: shapes={shapes} animated={animated} bytes={}",
            svg.len()
        );

        // (C) Unknown fields rejection (fa9805e / 1517c87).
        let bogus_key = format!("bogus_field_{}", rng.next_u32());
        let bad_json = json!({
            "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0 },
            "layers": [{
                "type": "rect",
                "x": 0, "y": 0, "width": 10, "height": 10, "color": "#FFFFFF",
                bogus_key: 123
            }]
        })
        .to_string();
        assert!(
            validate_no_unknown_fields(&bad_json).is_err(),
            "seed={SEED:#x} trial={trial}: unknown field was accepted!"
        );
    }
}

// ============================================================================
// 9. Commits b21e26f, 10c48c3: Draft preview scaling, pivot preservation & grain strip
// ============================================================================
#[test]
fn prop_draft_preview_scaling_pivot_and_grain_invariants() {
    const SEED: u64 = 0xB21E_26F0_0009;
    let mut rng = SeededRng::new(SEED);

    let edge_dims: &[(u32, u32, u32, u32)] = &[
        (1920, 1080, 480, 12),
        (1080, 1920, 480, 12),
        (3840, 2160, 360, 15),
        (1921, 1081, 480, 24),
        (4000, 80, 64, 12),   // extreme 50:1 aspect ratio
        (80, 4000, 64, 12),   // extreme 1:50 aspect ratio
        (0, 1080, 480, 12),   // zero width edge case
        (1080, 0, 480, 12),   // zero height edge case
        (640, 360, 0, 0),     // zero max_short_side & zero max_fps
        (100, 100, 480, 12),  // already smaller than draft
    ];

    for trial in 0..250 {
        let (w, h, max_short, max_fps) = if trial < edge_dims.len() {
            edge_dims[trial]
        } else {
            (
                rng.range_u32(16, 4096),
                rng.range_u32(16, 4096),
                rng.range_u32(64, 1080),
                rng.range_u32(1, 60),
            )
        };
        let fps = rng.range_u32(0, 120);
        let dur = rng.range_f32(0.5, 60.0);
        let px = rng.range_f32(0.0, 1.0);
        let py = rng.range_f32(0.0, 1.0);
        let rect_x = rng.range_f32(-200.0, 1000.0);
        let rect_w = rng.range_f32(10.0, 800.0);
        let rot_to = rng.range_f32(-360.0, 360.0);
        let grain_val = rng.range_f32(0.1, 1.0);

        let mut scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": w, "height": h, "fps": fps, "duration_secs": dur },
            "layers": [{
                "type": "container",
                "x": rect_x, "y": 50.0, "width": rect_w, "height": 200.0,
                "pivot_x": px, "pivot_y": py,
                "grain": grain_val,
                "blur": 12.0,
                "matte_layer": {
                    "type": "rect", "x": 10.0, "y": 20.0, "width": 100.0, "height": 100.0,
                    "color": "#FFFFFF", "grain": grain_val, "pivot_x": px, "pivot_y": py
                },
                "animations": [
                    { "property": "x", "from": 0.0, "to": 200.0, "start_sec": 0.0, "end_sec": 1.0 },
                    { "property": "rotation", "from": 0.0, "to": rot_to, "start_sec": 0.0, "end_sec": 1.0 },
                    { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0 }
                ],
                "children": [{
                    "type": "text", "x": 40.0, "y": 60.0, "content": "Draft",
                    "font_size": 48.0, "line_height": 1.4, "grain": grain_val,
                    "pivot_x": px, "pivot_y": py
                }]
            }]
        }))
        .unwrap();

        scene.apply_draft_preview(max_short, max_fps);

        // 1. FPS always in 1..=max_fps.max(1); duration untouched.
        assert!(
            scene.canvas.fps >= 1 && scene.canvas.fps <= max_fps.max(1),
            "seed={SEED:#x} trial={trial}: fps={} out of [1..={}]",
            scene.canvas.fps,
            max_fps.max(1)
        );
        assert!((scene.canvas.duration_secs - dur).abs() < 1e-5);

        // 2. Grain MUST be stripped recursively (root, children, matte_layer) even when not resized.
        let c = &scene.layers[0];
        assert_eq!(c.grain, 0.0, "seed={SEED:#x} trial={trial}: root grain not stripped");
        assert_eq!(
            c.matte_layer.as_ref().unwrap().grain,
            0.0,
            "seed={SEED:#x} trial={trial}: matte_layer grain not stripped"
        );
        if let LayerKind::Container { children, .. } = &c.kind {
            assert_eq!(children[0].grain, 0.0, "child grain not stripped");
            // Normalized pivots MUST be bit-exact preserved everywhere!
            assert_eq!(children[0].pivot_x, px);
            assert_eq!(children[0].pivot_y, py);
        }
        assert_eq!(c.pivot_x, px);
        assert_eq!(c.pivot_y, py);
        assert_eq!(c.matte_layer.as_ref().unwrap().pivot_x, px);
        assert_eq!(c.matte_layer.as_ref().unwrap().pivot_y, py);

        // 3. Non-spatial animations (rotation, opacity) MUST remain untouched.
        assert_eq!(c.animations[1].to, AnimValue::Number(rot_to));
        assert_eq!(c.animations[2].to, AnimValue::Number(1.0));

        // 4. When scaled down: dimensions are even, >= 64, and spatial fields scale by eff_scale.
        let short = w.min(h);
        if short > max_short && max_short > 0 {
            assert_eq!(scene.canvas.width % 2, 0, "seed={SEED:#x} trial={trial}: odd width");
            assert_eq!(scene.canvas.height % 2, 0, "seed={SEED:#x} trial={trial}: odd height");
            assert!(scene.canvas.width >= 64 && scene.canvas.height >= 64);
            let eff_scale = ((scene.canvas.width as f32 / w as f32)
                + (scene.canvas.height as f32 / h as f32))
                * 0.5;
            if let AnimValue::Number(scaled_x_to) = c.animations[0].to {
                assert!(
                    (scaled_x_to - 200.0 * eff_scale).abs() < 1e-2,
                    "seed={SEED:#x} trial={trial}: spatial anim scaled to {scaled_x_to} vs {}",
                    200.0 * eff_scale
                );
            }
            if let LayerKind::Container {
                x, width, children, ..
            } = &c.kind
            {
                assert!((*x - rect_x * eff_scale).abs() < 1e-2);
                assert!((width.unwrap() - rect_w * eff_scale).abs() < 1e-2);
                if let LayerKind::Text {
                    font_size,
                    line_height,
                    ..
                } = &children[0].kind
                {
                    assert!((*font_size - 48.0 * eff_scale).abs() < 1e-2);
                    // Multiplier line_height stays invariant because it multiplies scaled font_size.
                    assert_eq!(*line_height, Some(1.4));
                }
            }
        } else {
            assert_eq!((scene.canvas.width, scene.canvas.height), (w, h));
        }
    }
}

// ============================================================================
// 10. Commit fd5944e: premultiply_rgba prevents white halo bleed on transparent PNGs
// ============================================================================
#[test]
fn prop_premultiply_rgba_no_white_halo_and_invariants() {
    const SEED: u64 = 0xFD59_44E0_000A;
    let mut rng = SeededRng::new(SEED);

    for trial in 0..400 {
        let pixel_count = if trial == 0 {
            0
        } else {
            rng.range_usize(1, 128)
        };
        let trailing = trial % 4; // Test non-4-multiple trailing bytes
        let mut buf = vec![0u8; pixel_count * 4 + trailing];
        for i in 0..pixel_count {
            let off = i * 4;
            if i == 0 && trial % 3 == 0 {
                // Adversarial PNG encoder transparent white pixel: (255, 255, 255, 0)
                buf[off..off + 4].copy_from_slice(&[255, 255, 255, 0]);
            } else {
                buf[off] = rng.range_u8(0, 255);
                buf[off + 1] = rng.range_u8(0, 255);
                buf[off + 2] = rng.range_u8(0, 255);
                buf[off + 3] = match rng.range_u8(0, 5) {
                    0 => 0,
                    1 => 255,
                    _ => rng.range_u8(1, 254),
                };
            }
        }
        for b in &mut buf[pixel_count * 4..] {
            *b = rng.range_u8(1, 255);
        }
        let orig = buf.clone();
        premultiply_rgba(&mut buf);

        // Trailing bytes untouched.
        assert_eq!(&buf[pixel_count * 4..], &orig[pixel_count * 4..]);

        for i in 0..pixel_count {
            let off = i * 4;
            let (r, g, b, a) = (buf[off], buf[off + 1], buf[off + 2], buf[off + 3]);
            let (or, og, ob, oa) = (orig[off], orig[off + 1], orig[off + 2], orig[off + 3]);

            // Alpha is never modified.
            assert_eq!(a, oa, "seed={SEED:#x} trial={trial} px={i}");
            // Premultiplied invariant: every RGB channel <= alpha.
            assert!(
                r <= a && g <= a && b <= a,
                "seed={SEED:#x} trial={trial} px={i}: ({r},{g},{b},{a}) violated RGB <= A"
            );
            // A=0 MUST become (0,0,0,0) (zero white halo).
            if a == 0 {
                assert_eq!([r, g, b, a], [0, 0, 0, 0]);
            }
            // A=255 MUST be bit-identical.
            if a == 255 {
                assert_eq!([r, g, b], [or, og, ob]);
            }
            // Exact rounding check within +/- 1.
            if a > 0 && a < 255 {
                let expected_r = (or as f32 * (a as f32 / 255.0)).round() as u8;
                let expected_g = (og as f32 * (a as f32 / 255.0)).round() as u8;
                let expected_b = (ob as f32 * (a as f32 / 255.0)).round() as u8;
                assert_eq!([r, g, b], [expected_r, expected_g, expected_b]);
            }
        }
    }
}

// ============================================================================
// 11. Commits 4b9c417, 3cd8e2b: VideoAsset clamping, concurrency, budget & eviction
// ============================================================================
#[test]
fn prop_video_asset_clamping_and_concurrency() {
    const SEED: u64 = 0x4B9C_4170_000B;
    let mut rng = SeededRng::new(SEED);

    // 1. Empty VideoAsset must return Err without panicking for any index.
    let empty_vid = VideoAsset::from_frames(4, 4, 30.0, false, vec![], "empty.mp4".into());
    for idx in [0usize, 1, 99, usize::MAX] {
        assert!(empty_vid.frame(idx).is_err());
    }

    // 2. Cache byte budget floor invariant across extreme overrides.
    let min_bytes = MIN_VIDEO_CACHE_MAX_MB * 1024 * 1024;
    for override_b in [0usize, 1, 1024, min_bytes - 1, min_bytes, min_bytes * 4] {
        let got = resolve_video_cache_bytes(Some(override_b));
        assert!(got >= min_bytes && got >= override_b);
    }

    // 3. Multi-threaded concurrent frame reads + index clamping across 8 threads.
    for trial in 0..40 {
        let n_frames = rng.range_usize(1, 24);
        let frames: Vec<Vec<u8>> = (0..n_frames)
            .map(|f| vec![(f as u8).wrapping_mul(11).wrapping_add(trial as u8); 16])
            .collect();
        let asset = Arc::new(VideoAsset::from_frames(
            2,
            2,
            30.0,
            false,
            frames.clone(),
            "clip.mp4".into(),
        ));
        assert!(asset.cache_capacity >= 1);

        std::thread::scope(|s| {
            for tid in 0..8usize {
                let a = Arc::clone(&asset);
                let expected = &frames;
                s.spawn(move || {
                    let mut trng = SeededRng::new(SEED ^ ((trial as u64) << 8) ^ tid as u64);
                    for _ in 0..25 {
                        let req = match trng.range_u8(0, 4) {
                            0 => 0,
                            1 => n_frames,
                            2 => usize::MAX,
                            _ => trng.range_usize(0, n_frames * 2),
                        };
                        let got = a.frame(req).expect("non-empty video must return frame");
                        let clamped = req.min(n_frames - 1);
                        assert_eq!(got.as_slice(), expected[clamped].as_slice());
                    }
                });
            }
        });
    }

    // 4. AssetStore::evict_images_before never drops still-needed images and drops expired ones.
    for trial in 0..100 {
        let t_end_a = rng.range_f32(0.5, 4.0);
        let t_end_b = rng.range_f32(5.0, 9.0);
        let evict_t = rng.range_f32(4.01, 4.99);
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 10.0 },
            "layers": [
                { "type": "image", "src": "early.png", "start_sec": 0.0, "end_sec": t_end_a },
                { "type": "image", "src": "late.png", "start_sec": 4.5, "end_sec": t_end_b }
            ]
        }))
        .unwrap();
        let mut store = empty_assets();
        store
            .images
            .insert("early.png".into(), image::RgbaImage::new(2, 2));
        store
            .images
            .insert("late.png".into(), image::RgbaImage::new(2, 2));

        assert_eq!(store.evict_images_before(&scene, 0.0), 0);
        assert_eq!(store.evict_images_before(&scene, -5.0), 0);
        let evicted = store.evict_images_before(&scene, evict_t);
        assert_eq!(evicted, 1, "seed={SEED:#x} trial={trial}");
        assert!(!store.images.contains_key("early.png"));
        assert!(store.images.contains_key("late.png"));
    }
}

// ============================================================================
// 12. Commits e3e345e, 0f086ea: URL SSRF-before-cache + extension safety & local path resolution
// ============================================================================
#[test]
fn prop_url_extension_sanitization_and_local_asset_resolution() {
    const SEED: u64 = 0xE3E3_45E0_000C;
    let mut rng = SeededRng::new(SEED);
    let cache_dir = Path::new("/tmp/rustren_prop_never_written");

    let blocked_urls = [
        "http://127.0.0.1/file.png",
        "http://127.0.0.1/file.png/../../etc/passwd",
        "http://127.0.0.1/file.superlongextension?a=1",
        "http://169.254.169.254/latest/meta-data.txt",
        "http://[::1]/secret.svg",
        "http://10.0.0.1/asset.mp4?x=1",
        "http://192.168.1.1/a.p%00ng",
        "http://localhost/foo.json",
    ];
    for url in blocked_urls {
        let res = resolve_to_path_with_base(url, cache_dir, None);
        assert!(
            res.is_err(),
            "blocked URL `{url}` must fail before network/cache access"
        );
    }

    // Local path resolution invariants: absolute paths stay verbatim; relative non-existent paths join base_dir.
    for trial in 0..200 {
        let name = format!("nonexistent_asset_{}_{}.png", trial, rng.next_u32());
        let base = Path::new("/nonexistent_base_dir_prop");
        let resolved_rel = resolve_local_asset(&name, Some(base));
        assert_eq!(resolved_rel, base.join(&name));

        let abs = format!("/abs_prop_dir/{name}");
        let resolved_abs = resolve_local_asset(&abs, Some(base));
        assert_eq!(resolved_abs, Path::new(&abs));

        // Fuzz arbitrary unicode paths: never panics.
        let weird = rng.unicode_str(4);
        let _ = resolve_local_asset(&weird, Some(base));
        let _ = resolve_local_asset(&weird, None);
    }
}

// ============================================================================
// 13. Commits 6de570f, 4dcdb1f: Animation eval_property clamping, repeat, yoyo & keyframes
// ============================================================================
#[test]
fn prop_animation_eval_property_clamping_repeat_yoyo() {
    const SEED: u64 = 0x6DE5_70F0_000D;
    let mut rng = SeededRng::new(SEED);

    let monotonic_easings = [
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
        Easing::EaseInQuad,
        Easing::EaseOutQuad,
        Easing::EaseInOutQuad,
        Easing::EaseInExpo,
        Easing::EaseOutExpo,
        Easing::EaseInOutExpo,
    ];
    let all_easings = [
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
        Easing::EaseInQuad,
        Easing::EaseOutQuad,
        Easing::EaseInOutQuad,
        Easing::EaseInExpo,
        Easing::EaseOutExpo,
        Easing::EaseInOutExpo,
        Easing::EaseInBack,
        Easing::EaseOutBack,
        Easing::EaseInOutBack,
        Easing::EaseOutBounce,
        Easing::CubicBezier,
        Easing::Spring,
    ];

    // Endpoint invariants for every easing variant.
    for e in all_easings {
        let e0 = apply_easing(0.0, e);
        let e1 = apply_easing(1.0, e);
        assert!(e0.abs() < 1e-4, "easing {e:?} at 0.0 = {e0}");
        let tol = if matches!(e, Easing::Spring) {
            0.01
        } else {
            1e-4
        };
        assert!((e1 - 1.0).abs() < tol, "easing {e:?} at 1.0 = {e1}");
        // Out-of-range clamping.
        assert_eq!(apply_easing(-100.0, e), e0);
        assert_eq!(apply_easing(100.0, e), e1);
    }

    for trial in 0..350 {
        let from = rng.range_f32(-1000.0, 1000.0);
        let to = rng.range_f32(-1000.0, 1000.0);
        let start = rng.range_f32(0.0, 5.0);
        let dur = if trial % 17 == 0 {
            0.0 // zero-duration boundary
        } else {
            rng.range_f32(0.05, 4.0)
        };
        let end = start + dur;
        let easing = *rng.choose(&monotonic_easings);

        let anim = mk_anim(AnimProperty::X, from, to, start, end, easing);
        let anims = [anim.clone()];

        // Unmatched property returns default verbatim.
        assert_eq!(eval_property(&anims, AnimProperty::Y, start + 0.5, 42.5), 42.5);
        // Before start clamps to `from`; after end clamps to `to`.
        assert_eq!(eval_property(&anims, AnimProperty::X, start - 1.0, 0.0), from);
        assert_eq!(eval_property(&anims, AnimProperty::X, start, 0.0), from);
        if dur > 0.0 {
            assert_eq!(eval_property(&anims, AnimProperty::X, end + 1.0, 0.0), to);
        }

        // Monotonicity + bounding within [min(from, to), max(from, to)] across 8 samples.
        let lo = from.min(to) - 1e-3;
        let hi = from.max(to) + 1e-3;
        let mut prev = eval_property(&anims, AnimProperty::X, start, 0.0);
        for step in 1..=8 {
            let t = start + dur * (step as f32 / 8.0);
            let v = eval_property(&anims, AnimProperty::X, t, 0.0);
            assert!(
                v.is_finite() && v >= lo && v <= hi,
                "seed={SEED:#x} trial={trial}: out of bounds v={v} not in [{lo}, {hi}]"
            );
            if to >= from {
                assert!(v + 1e-3 >= prev, "seed={SEED:#x} trial={trial}: non-monotonic {v} < {prev}");
            } else {
                assert!(v - 1e-3 <= prev, "seed={SEED:#x} trial={trial}: non-monotonic {v} > {prev}");
            }
            prev = v;
        }

        // RepeatSpec::Count(0) always stays at `from`.
        let mut r0 = anim.clone();
        r0.repeat = Some(RepeatSpec::Count(0));
        assert_eq!(eval_property(&[r0], AnimProperty::X, end + 5.0, 0.0), from);

        // RepeatSpec::Count(n) + yoyo parity: even n ends at `from`, odd n ends at `to`.
        if dur > 0.05 {
            let n = rng.range_u32(1, 8);
            let mut ry = anim.clone();
            ry.repeat = Some(RepeatSpec::Count(n));
            ry.yoyo = true;
            let after_all = start + dur * (n as f32) + 0.25;
            let final_v = eval_property(&[ry], AnimProperty::X, after_all, 0.0);
            let expected_final = if n.is_multiple_of(2) { from } else { to };
            assert!(
                (final_v - expected_final).abs() < 1e-4,
                "seed={SEED:#x} trial={trial} n={n}: yoyo end {final_v} != {expected_final}"
            );

            // Infinite repeat stays finite and bounded across random large timestamps.
            let mut rinf = anim.clone();
            rinf.repeat = Some(RepeatSpec::Mode(RepeatMode::Infinite));
            rinf.yoyo = rng.next_bool();
            let sample_t = start + rng.range_f32(0.0, 500.0);
            let v_inf = eval_property(&[rinf], AnimProperty::X, sample_t, 0.0);
            assert!(
                v_inf.is_finite() && v_inf >= lo && v_inf <= hi,
                "seed={SEED:#x} trial={trial}: infinite repeat v={v_inf} out of [{lo}, {hi}]"
            );
        }

        // Multi-keyframe clamping + endpoint exactness.
        let t0 = rng.range_f32(0.0, 2.0);
        let t1 = t0 + rng.range_f32(0.1, 2.0);
        let t2 = t1 + rng.range_f32(0.1, 2.0);
        let v0 = rng.range_f32(-100.0, 100.0);
        let v1 = rng.range_f32(-100.0, 100.0);
        let v2 = rng.range_f32(-100.0, 100.0);
        let kf_anim = Animation {
            property: AnimProperty::Scale,
            expr: None,
            from: AnimValue::Number(0.0),
            to: AnimValue::Number(0.0),
            start_sec: 0.0,
            end_sec: 0.0,
            keyframes: vec![
                Keyframe { time: t0, value: v0.into(), easing: Easing::Linear, bezier: None },
                Keyframe { time: t1, value: v1.into(), easing, bezier: None },
                Keyframe { time: t2, value: v2.into(), easing, bezier: None },
            ],
            easing: Easing::Linear,
            bezier: None,
            spring: None,
            repeat: None,
            yoyo: false,
        };
        assert_eq!(eval_property(std::slice::from_ref(&kf_anim), AnimProperty::Scale, t0 - 1.0, 1.0), v0);
        assert!((eval_property(std::slice::from_ref(&kf_anim), AnimProperty::Scale, t1, 1.0) - v1).abs() < 1e-4);
        assert_eq!(eval_property(&[kf_anim], AnimProperty::Scale, t2 + 1.0, 1.0), v2);
    }
}

// ============================================================================
// 14. Commits 4dcdb1f, 6de570f: Spring physics (under/critical/over-damped) & Cubic Bezier
// ============================================================================
#[test]
fn prop_spring_physics_and_cubic_bezier_stability() {
    const SEED: u64 = 0x4DCD_B1F0_000E;
    let mut rng = SeededRng::new(SEED);

    for trial in 0..400 {
        let stiffness = match trial % 10 {
            0 => 0.0,
            1 => -50.0,
            _ => rng.range_f32(10.0, 1000.0),
        };
        let mass = match trial % 11 {
            0 => 0.0,
            1 => -2.0,
            _ => rng.range_f32(0.1, 10.0),
        };
        let crit_c = 2.0 * (stiffness.max(1e-3) * mass.max(1e-3)).sqrt();
        // Exercise all three regimes: underdamped, critically damped, overdamped, and zero damping.
        let damping = match trial % 4 {
            0 => crit_c * rng.range_f32(0.1, 0.9),  // underdamped
            1 => crit_c,                            // critically damped
            2 => crit_c * rng.range_f32(1.1, 3.0),  // overdamped
            _ => if trial % 8 == 3 { 0.0 } else { -10.0 },
        };
        let cfg = SpringConfig {
            stiffness,
            damping,
            mass,
        };

        // At t <= 0 or NaN, spring starts at 0.0.
        let y0 = eval_spring_physics(0.0, cfg);
        assert!(y0.is_finite() && y0.abs() < 1e-4, "seed={SEED:#x} trial={trial}: y(0)={y0}");
        let y_neg = eval_spring_physics(-5.0, cfg);
        assert!((y_neg - y0).abs() < 1e-6);
        let y_nan = eval_spring_physics(f32::NAN, cfg);
        assert!(y_nan.is_finite() && y_nan.abs() < 1e-4);

        // Over finite t in [0, 20], output must remain finite.
        let t = rng.range_f32(0.0, 20.0);
        let yt = eval_spring_physics(t, cfg);
        assert!(
            yt.is_finite(),
            "seed={SEED:#x} trial={trial} cfg={cfg:?} t={t}: non-finite spring {yt}"
        );

        // Overdamped springs (zeta > 1.05) must NEVER overshoot 1.0 or go negative!
        if trial % 4 == 2 {
            assert!(
                (-1e-3..=1.001).contains(&yt),
                "seed={SEED:#x} trial={trial} cfg={cfg:?} t={t}: overdamped spring overshot ({yt})"
            );
        }

        // Cubic bezier endpoints, finiteness, and identity diagonal [x, x, y, y].
        let p = if trial == 0 {
            [0.0, 0.0, 0.0, 0.0]
        } else if trial == 1 {
            [1.0, 1.0, 1.0, 1.0]
        } else {
            [
                rng.range_f32(0.0, 1.0),
                rng.range_f32(-1.5, 2.5),
                rng.range_f32(0.0, 1.0),
                rng.range_f32(-1.5, 2.5),
            ]
        };
        let b0 = eval_cubic_bezier(0.0, p);
        let b1 = eval_cubic_bezier(1.0, p);
        let bt = eval_cubic_bezier(rng.range_f32(-0.5, 1.5), p);
        assert!(b0.is_finite() && b0.abs() < 1e-3, "seed={SEED:#x} trial={trial} p={p:?} b0={b0}");
        assert!(b1.is_finite() && (b1 - 1.0).abs() < 1e-3, "seed={SEED:#x} trial={trial} p={p:?} b1={b1}");
        assert!(bt.is_finite(), "seed={SEED:#x} trial={trial} p={p:?} bt={bt}");

        // Linear diagonal control points [a, a, b, b] must approximate identity f(t) = t.
        let d1 = rng.range_f32(0.05, 0.95);
        let d2 = rng.range_f32(0.05, 0.95);
        let u = rng.range_f32(0.0, 1.0);
        let diag = eval_cubic_bezier(u, [d1, d1, d2, d2]);
        assert!(
            (diag - u).abs() < 1e-3,
            "seed={SEED:#x} trial={trial}: diagonal bezier [{d1},{d1},{d2},{d2}] at {u} = {diag}"
        );
        let _ = apply_easing_with_bezier(u, Easing::CubicBezier, Some(p));
    }
}

// ============================================================================
// 15. Commits f084807, 9bd5513, 1517c87: Math expressions & Hex/RGB/Named color parsing
// ============================================================================
#[test]
fn prop_math_expression_and_hex_color_parsing() {
    const SEED: u64 = 0xF084_8070_000F;
    let mut rng = SeededRng::new(SEED);

    // 1. Bounded set of math expressions (keeps PARSED_EXPR_CACHE tiny) across 300 randomized inputs.
    for trial in 0..300 {
        let t = rng.range_f32(-100.0, 100.0);
        let val = rng.range_f32(-500.0, 500.0);

        // clamp(val, hi, lo) with inverted bounds must still clamp into [min, max].
        let cl = eval_math_expression("clamp(val, 100, -50)", t, val).unwrap();
        assert!(
            (-50.0..=100.0).contains(&cl),
            "seed={SEED:#x} trial={trial}: clamp returned {cl}"
        );

        // smoothstep with equal edges (e0 == e1) must never divide by 0 / produce NaN!
        let ss_eq = eval_math_expression("smoothstep(1.0, 1.0, t)", t, val).unwrap();
        assert!(ss_eq.is_finite() && (0.0..=1.0).contains(&ss_eq));

        let ss = eval_math_expression("smoothstep(-10.0, 10.0, t)", t, val).unwrap();
        assert!(ss.is_finite() && (0.0..=1.0).contains(&ss));

        let lp = eval_math_expression("lerp(10, 20, clamp(t, 0, 1))", t, val).unwrap();
        assert!(lp.is_finite() && (10.0..=20.0).contains(&lp));

        let trig = eval_math_expression("sin(t * PI) * cos(t) + abs(min(val, 10))", t, val).unwrap();
        assert!(trig.is_finite());
    }
    assert!(eval_math_expression("clamp(1, 2)", 0.0, 0.0).is_err());
    assert!(eval_math_expression("1 + * /", 0.0, 0.0).is_err());

    // 2. Hex / RGBA / Named color parsing + 3-digit expansion + non-ASCII panic safety.
    for trial in 0..300 {
        let r_nib = rng.range_u8(0, 15);
        let g_nib = rng.range_u8(0, 15);
        let b_nib = rng.range_u8(0, 15);
        let short = format!("#{r_nib:x}{g_nib:x}{b_nib:x}");
        let long = format!("#{r_nib:x}{r_nib:x}{g_nib:x}{g_nib:x}{b_nib:x}{b_nib:x}");

        // 3-digit hex MUST equal doubled 6-digit hex in both animation.rs and renderer/mod.rs.
        assert_eq!(
            parse_rgba_u8(&short),
            parse_rgba_u8(&long),
            "seed={SEED:#x} trial={trial}: {short} vs {long}"
        );
        let op = match trial % 6 {
            0 => -1.0,
            1 => 0.0,
            2 => 2.5,
            _ => rng.range_f32(0.0, 1.0),
        };
        let c_short = parse_hex_color(&short, op).unwrap();
        let c_long = parse_hex_color(&long, op).unwrap();
        assert!((c_short.red() - c_long.red()).abs() < 1e-5);
        assert!((c_short.green() - c_long.green()).abs() < 1e-5);
        assert!((c_short.blue() - c_long.blue()).abs() < 1e-5);
        assert!((c_short.alpha() - c_long.alpha()).abs() < 1e-5);

        // eval_color_property interpolating between 3-digit and 8-digit hex always yields parseable hex.
        let c_from = if rng.next_bool() { short.clone() } else { rng.hex8() };
        let c_to = if rng.next_bool() { rng.hex3() } else { rng.hex6() };
        let col_anim = Animation {
            property: AnimProperty::Color,
            expr: None,
            from: AnimValue::Color(c_from),
            to: AnimValue::Color(c_to),
            start_sec: 0.0,
            end_sec: 1.0,
            keyframes: vec![],
            easing: Easing::Linear,
            bezier: None,
            spring: None,
            repeat: None,
            yoyo: false,
        };
        let mid = eval_color_property(&[col_anim], AnimProperty::Color, rng.range_f32(0.01, 0.99), None)
            .expect("color interpolation must return Some");
        assert!(
            parse_rgba_u8(&mid).is_some() && parse_hex_color(&mid, 1.0).is_ok(),
            "seed={SEED:#x} trial={trial}: interpolated color `{mid}` not parseable"
        );

        // Non-ASCII & garbage strings must NEVER panic in parse_rgba_u8 / parse_hex_color.
        let junk = rng.garbage_str(12);
        let _ = parse_rgba_u8(&junk);
        let _ = parse_hex_color(&junk, op);
    }

    // Explicitly check adversarial 3-, 6-, 8-byte UTF-8 inputs on parse_rgba_u8 & parse_hex_color.
    for tricky in ["€", "#€", "€€", "#€€", "🎉🎉", "#🎉🎉", "éa", "#éa", "", "#"] {
        assert!(parse_rgba_u8(tricky).is_none());
        assert!(parse_hex_color(tricky, 1.0).is_err());
    }
    for named in ["white", "BLACK", "  Red ", "transparent", "cyan", "pink"] {
        assert!(named_color_to_hex(named).is_some());
        assert!(parse_hex_color(named, 1.0).is_ok());
    }
}

// ============================================================================
// 16. Commits b21e26f, e070e1e: Anchor geometry, pivot invariance, skew & text_animator
// ============================================================================
#[test]
fn prop_anchor_pivot_skew_transform_and_text_animator() {
    const SEED: u64 = 0xE070_E1E0_0010;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();
    let bg = [0u8, 0, 0, 255];

    let all_anchors = [
        (AnchorSpec::TopLeft, "top_left", 0.0f32, 0.0f32),
        (AnchorSpec::TopCenter, "top_center", 0.5, 0.0),
        (AnchorSpec::TopRight, "top_right", 1.0, 0.0),
        (AnchorSpec::CenterLeft, "center_left", 0.0, 0.5),
        (AnchorSpec::Center, "center", 0.5, 0.5),
        (AnchorSpec::CenterRight, "center_right", 1.0, 0.5),
        (AnchorSpec::BottomLeft, "bottom_left", 0.0, 1.0),
        (AnchorSpec::BottomCenter, "bottom_center", 0.5, 1.0),
        (AnchorSpec::BottomRight, "bottom_right", 1.0, 1.0),
    ];

    // 1. All 9 anchors: rendered bounding box matches exact expected placement.
    for trial in 0..45 {
        let &(spec, anchor_str, ax, ay) = &all_anchors[trial % all_anchors.len()];
        let w = 20u32;
        let h = 20u32;
        let x = rng.range_u32(30, 70) as f32;
        let y = rng.range_u32(30, 70) as f32;
        assert_eq!(spec.factors(), (ax, ay));

        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "rect",
                "x": x, "y": y, "width": w, "height": h,
                "anchor": anchor_str,
                "color": "#00FFAA"
            }]
        }))
        .unwrap();
        let buf = render_frame_at_time(&scene, &assets, 0.0).unwrap();
        let (x0, y0, x1, y1, _) = non_bg_bbox(&buf, 100, 100, bg)
            .unwrap_or_else(|| panic!("seed={SEED:#x} trial={trial}: anchor={anchor_str} missing"));
        let exp_x0 = (x - ax * w as f32).round() as u32;
        let exp_y0 = (y - ay * h as f32).round() as u32;
        assert!(
            x0.abs_diff(exp_x0) <= 1 && y0.abs_diff(exp_y0) <= 1,
            "seed={SEED:#x} trial={trial} anchor={anchor_str}: got ({x0},{y0}) expected ({exp_x0},{exp_y0})"
        );
        assert!(
            (x1 - x0 + 1).abs_diff(w) <= 1 && (y1 - y0 + 1).abs_diff(h) <= 1,
            "seed={SEED:#x} trial={trial}: bbox size mismatch"
        );
    }

    // 2. Pivot invariance: scaling a rect around (pivot_x, pivot_y) keeps the pivot pixel painted!
    for trial in 0..40 {
        let pivot_x = rng.range_f32(0.15, 0.85);
        let pivot_y = rng.range_f32(0.15, 0.85);
        let scale_x = rng.range_f32(0.4, 2.2);
        let scale_y = rng.range_f32(0.4, 2.2);
        let rot = rng.range_f32(-180.0, 180.0);
        let skew_x = if trial % 5 == 0 {
            85.0 * if rng.next_bool() { 1.0 } else { -1.0 }
        } else {
            rng.range_f32(-45.0, 45.0)
        };
        let skew_y = rng.range_f32(-30.0, 30.0);

        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "rect",
                "x": 30, "y": 30, "width": 40, "height": 40,
                "pivot_x": pivot_x, "pivot_y": pivot_y,
                "scale_x": scale_x, "scale_y": scale_y,
                "rotation": rot,
                "skew_x": skew_x, "skew_y": skew_y,
                "color": "#FFFFFF"
            }]
        }))
        .unwrap();
        let buf = render_frame_at_time(&scene, &assets, 0.0).unwrap();
        assert_eq!(buf.len(), 100 * 100 * 4);
        let piv_px = (30.0 + 40.0 * pivot_x).round() as u32;
        let piv_py = (30.0 + 40.0 * pivot_y).round() as u32;
        // At moderate skew, the pivot pixel itself stays fixed inside the transformed rect.
        if skew_x.abs() <= 45.0 {
            assert_ne!(
                px_at(&buf, 100, piv_px, piv_py),
                bg,
                "seed={SEED:#x} trial={trial}: pivot ({piv_px},{piv_py}) drifted off shape"
            );
        }
    }

    // 3. TextAnimator (char & word modes) with Unicode, emoji, RTL, empty text, stagger=0, duration=0.
    let sample_texts = [
        "Hello World",
        "Line 1\nLine 2",
        "Halo 🔥 dunia",
        "مرحبا بالعالم",
        "世界 こんにちは",
        "",
        "   ",
    ];
    for trial in 0..35 {
        let mode = if trial % 2 == 0 { "char" } else { "word" };
        let content = sample_texts[trial % sample_texts.len()];
        let dur = if trial % 7 == 0 { 0.0 } else { rng.range_f32(0.05, 0.5) };
        let stagger = if trial % 6 == 0 { 0.0 } else { rng.range_f32(0.01, 0.08) };
        let t = rng.range_f32(0.0, 1.0);
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 120, "height": 80, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "text",
                "x": 10, "y": 10,
                "content": content,
                "font_size": 20,
                "color": "#FFFFFF",
                "scale_x": rng.range_f32(0.7, 1.5),
                "scale_y": rng.range_f32(0.7, 1.5),
                "text_animator": {
                    "mode": mode,
                    "start_sec": 0.0,
                    "stagger_secs": stagger,
                    "duration_secs": dur,
                    "x_offset": rng.range_f32(-20.0, 20.0),
                    "y_offset": rng.range_f32(-20.0, 20.0),
                    "opacity_from": 0.0,
                    "scale_from": 0.5
                }
            }]
        }))
        .unwrap();
        let buf = render_frame_at_time(&scene, &assets, t)
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: text_animator failed: {e}"));
        assert_eq!(buf.len(), 120 * 80 * 4);
    }
}

// ============================================================================
// 17. Commits e070e1e, 9fa4f13: Comprehensive SSRF IP & URL scheme blocking
// ============================================================================
#[test]
fn prop_ssrf_ip_blocking_comprehensive() {
    const SEED: u64 = 0xE070_E1E0_0011;
    let mut rng = SeededRng::new(SEED);

    // Non-HTTP schemes and malformed authorities must always be blocked.
    for bad in [
        "",
        "   ",
        "file:///etc/passwd",
        "ftp://8.8.8.8/a.png",
        "gopher://127.0.0.1:70/",
        "javascript:alert(1)",
        "data:image/png;base64,AAAA",
        "http://",
        "https:///",
        "http://[::1",
        "http://localhost/x",
        "https://LoCaLhOsT:8080/x",
        "http://public.com@127.0.0.1/x",
        "http://user:pass@169.254.169.254/latest/meta-data",
        "http://[::1]/secret",
        "http://[::]/secret",
        "http://[::ffff:127.0.0.1]/secret",
        "http://[::ffff:169.254.169.254]/meta",
        "http://[::ffff:10.0.0.1]/internal",
        "http://[::ffff:100.64.0.1]/cgnat",
        "http://255.255.255.255/bcast",
    ] {
        assert!(
            validate_remote_url(bad).is_err(),
            "SSRF check failed to block `{bad}`"
        );
    }

    // 450 randomized trials across EVERY blocked IPv4 & IPv6 CIDR range.
    for trial in 0..450 {
        let a = rng.range_u8(0, 255);
        let b = rng.range_u8(0, 255);
        let c = rng.range_u8(0, 255);
        let port = rng.range_u32(1, 65535);
        let scheme = if rng.next_bool() { "http" } else { "https" };
        let url = match trial % 10 {
            0 => format!("{scheme}://127.{a}.{b}.{c}:{port}/x"), // 127.0.0.0/8 loopback
            1 => format!("{scheme}://10.{a}.{b}.{c}/x"),         // 10.0.0.0/8 private
            2 => format!("{scheme}://172.{}.{b}.{c}/x", rng.range_u8(16, 31)), // 172.16.0.0/12
            3 => format!("{scheme}://192.168.{b}.{c}/x"),        // 192.168.0.0/16
            4 => format!("{scheme}://169.254.{b}.{c}/x"),        // 169.254.0.0/16 link-local
            5 => format!("{scheme}://100.{}.{b}.{c}/x", rng.range_u8(64, 127)), // 100.64.0.0/10 CGNAT
            6 => format!("{scheme}://0.{a}.{b}.{c}/x"),          // 0.0.0.0/8 unspecified
            7 => format!("{scheme}://{}.{a}.{b}.{c}/x", rng.range_u8(224, 239)), // 224.0.0.0/4 multicast
            8 => {
                // IPv6 ULA fc00::/7 or link-local fe80::/10 or multicast ff00::/8
                let prefix = match rng.range_u8(0, 2) {
                    0 => format!("fd{:02x}", a),
                    1 => format!("fe{:02x}", 0x80 | (a & 0x3f)),
                    _ => format!("ff{:02x}", a),
                };
                format!("{scheme}://[{prefix}:{b:02x}{c:02x}::1]:{port}/x")
            }
            _ => {
                // IPv4-mapped IPv6 for private/loopback/link-local
                let mapped = match rng.range_u8(0, 3) {
                    0 => format!("127.{a}.{b}.{c}"),
                    1 => format!("10.{a}.{b}.{c}"),
                    2 => format!("192.168.{b}.{c}"),
                    _ => format!("169.254.{b}.{c}"),
                };
                format!("{scheme}://[::ffff:{mapped}]/x")
            }
        };
        assert!(
            validate_remote_url(&url).is_err(),
            "seed={SEED:#x} trial={trial}: SSRF filter ALLOWED blocked IP URL `{url}`"
        );
    }

    // Known public IP literals must be allowed without performing DNS lookup.
    for ok_url in [
        "https://8.8.8.8/img.png",
        "http://1.1.1.1:8080/video.mp4",
        "https://93.184.216.34/asset.svg",
        "https://[2606:4700:4700::1111]/logo.png",
    ] {
        assert!(
            validate_remote_url(ok_url).is_ok(),
            "SSRF filter falsely blocked public IP `{ok_url}`"
        );
    }
}

// ============================================================================
// 18. Commit e070e1e: ServiceLimits FX bounds, nesting depth, layer count & local path blocking
// ============================================================================
#[test]
fn prop_service_limits_fx_depth_and_count_hardening() {
    const SEED: u64 = 0xE070_E1E0_0012;
    let mut rng = SeededRng::new(SEED);
    let limits = ServiceLimits::default();

    for trial in 0..200 {
        // 1. Canvas limits: 0 dims, > max dims, > max pixels, 0 fps, > max fps, <= 0 dur, > max dur.
        let bad_canvas = match trial % 7 {
            0 => json!({"width": 0, "height": 720, "fps": 30, "duration_secs": 5.0}),
            1 => json!({"width": 1280, "height": 0, "fps": 30, "duration_secs": 5.0}),
            2 => json!({"width": 1921, "height": 1080, "fps": 30, "duration_secs": 5.0}),
            3 => json!({"width": 1920, "height": 1920, "fps": 30, "duration_secs": 5.0}), // > 1920*1080 pixels
            4 => json!({"width": 1280, "height": 720, "fps": 0, "duration_secs": 5.0}),
            5 => json!({"width": 1280, "height": 720, "fps": 61, "duration_secs": 5.0}),
            _ => json!({"width": 1280, "height": 720, "fps": 30, "duration_secs": if rng.next_bool() { 0.0 } else { 60.5 }}),
        };
        let sc: Scene = serde_json::from_value(json!({"canvas": bad_canvas, "layers": []})).unwrap();
        assert!(
            validate_scene_for_service(&sc, &limits).is_err(),
            "seed={SEED:#x} trial={trial}: invalid canvas accepted"
        );

        // 2. FX limits: blur > 200, wave_warp |amp| > 500, echo.count > 24.
        let bad_fx_layer = match trial % 3 {
            0 => json!({ "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "color": "#FFFFFF", "blur": rng.range_f32(200.1, 2000.0) }),
            1 => {
                let sign = if rng.next_bool() { 1.0 } else { -1.0 };
                json!({ "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "color": "#FFFFFF", "wave_warp": { "amplitude": sign * rng.range_f32(500.1, 5000.0), "wavelength": 50.0 } })
            }
            _ => json!({ "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "color": "#FFFFFF", "echo": { "count": rng.range_u32(25, 200) } }),
        };
        let fx_sc: Scene = serde_json::from_value(json!({
            "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 2.0 },
            "layers": [bad_fx_layer]
        }))
        .unwrap();
        assert!(
            validate_scene_for_service(&fx_sc, &limits).is_err(),
            "seed={SEED:#x} trial={trial}: excessive FX accepted"
        );

        // 3. Local asset paths rejected across Image/Video/Lottie/Waveform/Caption/uv_warp/relight/matte_layer.
        let local_path = format!("/etc/passwd_{trial}");
        let bad_asset_layer = match trial % 7 {
            0 => json!({ "type": "image", "src": local_path }),
            1 => json!({ "type": "video", "src": local_path }),
            2 => json!({ "type": "lottie", "src": local_path }),
            3 => json!({ "type": "waveform", "width": 100, "height": 40, "audio_src": local_path }),
            4 => json!({ "type": "caption", "src": local_path }),
            5 => json!({ "type": "rect", "width": 10, "height": 10, "color": "#FFFFFF", "uv_warp": { "mask_src": local_path } }),
            _ => json!({
                "type": "rect",
                "width": 10, "height": 10,
                "color": "#FFFFFF",
                "matte_layer": { "type": "image", "src": local_path }
            }),
        };
        let asset_sc: Scene = serde_json::from_value(json!({
            "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 2.0 },
            "layers": [bad_asset_layer]
        }))
        .unwrap();
        assert!(
            validate_scene_for_service(&asset_sc, &limits).is_err(),
            "seed={SEED:#x} trial={trial}: local path bypass in untrusted service mode"
        );
    }

    // 4. Nesting depth > 16 and total layer count > 512 must be rejected.
    let mut deep = json!({ "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "color": "#FFFFFF" });
    for _ in 0..17 {
        deep = json!({ "type": "container", "width": 50, "height": 50, "children": [deep] });
    }
    let deep_sc: Scene = serde_json::from_value(json!({
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 2.0 },
        "layers": [deep]
    }))
    .unwrap();
    assert!(validate_scene_for_service(&deep_sc, &limits).is_err());

    let many: Vec<Value> = (0..513)
        .map(|_| json!({ "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, "color": "#FFFFFF" }))
        .collect();
    let many_sc: Scene = serde_json::from_value(json!({
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 2.0 },
        "layers": many
    }))
    .unwrap();
    assert!(validate_scene_for_service(&many_sc, &limits).is_err());
}

// ============================================================================
// 19. Commits 4f17515, 958d3f7: SRT/VTT caption parsing & half-open cue boundaries
// ============================================================================
#[test]
fn prop_srt_vtt_caption_parsing_and_half_open_boundaries() {
    const SEED: u64 = 0x4F17_5150_0013;
    let mut rng = SeededRng::new(SEED);

    for trial in 0..250 {
        let n_cues = rng.range_usize(1, 8);
        let nl = *rng.choose(&["\n", "\r\n", "\r"]);
        let sep = if rng.next_bool() { ',' } else { '.' };

        let mut srt = String::new();
        let mut vtt = String::from(if rng.next_bool() {
            "\u{feff}WEBVTT\n\nNOTE auto generated\n\nSTYLE\n::cue { color: white; }\n\n"
        } else {
            "WEBVTT\n\n"
        });
        let mut cursor_ms = rng.range_u32(0, 5000);
        let mut expected_spans: Vec<(f32, f32, String)> = Vec::new();

        for idx in 0..n_cues {
            let start_ms = cursor_ms;
            let dur_ms = rng.range_u32(100, 4000);
            let end_ms = start_ms + dur_ms;
            // Make half the adjacent cues strictly back-to-back (end_ms == next start_ms)
            cursor_ms = if rng.next_bool() {
                end_ms
            } else {
                end_ms + rng.range_u32(10, 500)
            };

            let fmt_hms = |ms: u32, comma: char| -> String {
                let h = ms / 3_600_000;
                let m = (ms / 60_000) % 60;
                let s = (ms / 1000) % 60;
                let frac = ms % 1000;
                format!("{h:02}:{m:02}:{s:02}{comma}{frac:03}")
            };
            let fmt_ms_short = |ms: u32| -> String {
                let m = ms / 60_000;
                let s = (ms / 1000) % 60;
                let frac = ms % 1000;
                format!("{m:02}:{s:02}.{frac:03}")
            };

            let text = format!("Cue {idx} {}", rng.unicode_str(2).trim()).trim().to_string();
            let s_str = fmt_hms(start_ms, sep);
            let e_str = fmt_hms(end_ms, sep);
            if rng.next_bool() {
                srt.push_str(&format!("{}{nl}", idx + 1));
            }
            srt.push_str(&format!("{s_str} --> {e_str}{nl}{text}{nl}{nl}"));

            let vtt_s = if rng.next_bool() {
                fmt_ms_short(start_ms)
            } else {
                fmt_hms(start_ms, '.')
            };
            let vtt_e = if rng.next_bool() {
                fmt_ms_short(end_ms)
            } else {
                fmt_hms(end_ms, '.')
            };
            vtt.push_str(&format!(
                "{vtt_s} --> {vtt_e} align:middle position:50%{nl}{text}{nl}{nl}"
            ));
            expected_spans.push((start_ms as f32 / 1000.0, end_ms as f32 / 1000.0, text));
        }

        let srt_cues = parse_srt(&srt);
        let vtt_cues = parse_vtt(&vtt);
        assert_eq!(srt_cues.len(), n_cues, "seed={SEED:#x} trial={trial}: SRT count mismatch");
        assert_eq!(vtt_cues.len(), n_cues, "seed={SEED:#x} trial={trial}: VTT count mismatch");

        for (i, ((es, ee, et), cue)) in expected_spans.iter().zip(&srt_cues).enumerate() {
            assert!((cue.start_sec - es).abs() < 2e-3, "seed={SEED:#x} trial={trial} cue={i}");
            assert!((cue.end_sec - ee).abs() < 2e-3, "seed={SEED:#x} trial={trial} cue={i}");
            assert_eq!(&cue.text, et);
            assert!(cue.end_sec > cue.start_sec && !cue.text.is_empty());

            // Half-open [start_sec, end_sec) boundary check:
            let mid = (cue.start_sec + cue.end_sec) * 0.5;
            assert_eq!(active_cue_at(&srt_cues, mid).unwrap().text, *et);
            assert_eq!(active_cue_at(&srt_cues, cue.start_sec).unwrap().text, *et);
        }

        // Exact cut boundary on back-to-back cues: at cues[i].end_sec == cues[i+1].start_sec,
        // active_cue_at MUST select cues[i+1], never cues[i].
        for win in srt_cues.windows(2) {
            if (win[0].end_sec - win[1].start_sec).abs() < 1e-6 {
                let hit = active_cue_at(&srt_cues, win[1].start_sec).unwrap();
                assert_eq!(hit.text, win[1].text, "seed={SEED:#x} trial={trial}: half-open boundary bug");
            }
        }
        // Past last cue end and NaN/negative must return None.
        let last_end = srt_cues.last().unwrap().end_sec;
        assert!(active_cue_at(&srt_cues, last_end).is_none());
        assert!(active_cue_at(&srt_cues, f32::NAN).is_none());
        assert!(active_cue_at(&srt_cues, -10.0).is_none());
    }

    // Fuzz arbitrary garbage & reversed timestamps: never panics, always enforces end > start & non-empty text.
    for _ in 0..150 {
        let junk = rng.garbage_str(120);
        for cue in parse_srt(&junk).into_iter().chain(parse_vtt(&junk)) {
            assert!(cue.end_sec > cue.start_sec && !cue.text.is_empty());
        }
    }
}

// ============================================================================
// 20. Commits 772491f, 719abd4: Layout overlap, overflow, edge-clip & line-height tolerance
// ============================================================================
#[test]
fn prop_layout_diagnostics_overlap_overflow_and_clipping() {
    const SEED: u64 = 0x7724_91F0_0014;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();

    for trial in 0..100 {
        let cw = 640u32;
        let ch = 480u32;
        let font_size = rng.range_u32(24, 48) as f32;
        let line_h = (font_size * 1.25).ceil();

        // 1. Cleanly separated texts -> ZERO SiblingOverlap diagnostics.
        let sep_y2 = 60.0 + line_h + rng.range_f32(10.0, 60.0);
        let clean_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": cw, "height": ch, "fps": 30, "duration_secs": 1.0 },
            "layers": [
                { "type": "text", "x": 40, "y": 60, "content": "Headline", "font_size": font_size, "color": "#FFFFFF" },
                { "type": "text", "x": 40, "y": sep_y2, "content": "Subhead", "font_size": font_size, "color": "#CCCCCC" }
            ]
        }))
        .unwrap();
        let diags_clean = diagnose_layout_at_time(&clean_scene, &assets, 0.0).unwrap();
        assert!(
            diags_clean
                .iter()
                .all(|d| d.kind != LayoutDiagnosticKind::SiblingOverlap),
            "seed={SEED:#x} trial={trial}: separated texts triggered false SiblingOverlap: {diags_clean:?}"
        );

        // 2. Small text line-height graze (<= 2px overlap) must be tolerated (772491f);
        //    heavy overlap (> 20px) must ALWAYS fire SiblingOverlap.
        let heavy_y2 = 60.0 + 4.0;
        let overlap_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": cw, "height": ch, "fps": 30, "duration_secs": 1.0 },
            "layers": [
                { "type": "text", "x": 40, "y": 60, "content": "Collision A", "font_size": font_size, "color": "#FFFFFF" },
                { "type": "text", "x": 40, "y": heavy_y2, "content": "Collision B", "font_size": font_size, "color": "#FFFFFF" }
            ]
        }))
        .unwrap();
        let diags_ov = diagnose_layout_at_time(&overlap_scene, &assets, 0.0).unwrap();
        assert!(
            diags_ov
                .iter()
                .any(|d| d.kind == LayoutDiagnosticKind::SiblingOverlap),
            "seed={SEED:#x} trial={trial}: heavy overlap missed by diagnose_layout_at_time"
        );

        // 3. Out-of-bounds, edge-clipped, container overflow, and invisible-layer silence.
        let inv_op = rng.range_f32(0.0, 0.049);
        let diag_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": cw, "height": ch, "fps": 30, "duration_secs": 1.0 },
            "layers": [
                { "type": "rect", "x": 800, "y": 100, "width": 50, "height": 50, "color": "#FF0000" },
                { "type": "rect", "x": 800, "y": 200, "width": 50, "height": 50, "color": "#00FF00", "opacity": inv_op },
                {
                    "type": "container",
                    "x": 20, "y": 20, "width": 100, "height": 100,
                    "children": [
                        { "type": "rect", "position": "absolute", "x": 60, "y": 10, "width": 90, "height": 40, "color": "#0000FF" }
                    ]
                }
            ]
        }))
        .unwrap();
        let diags = diagnose_layout_at_time(&diag_scene, &assets, 0.0).unwrap();
        assert!(diags.iter().any(|d| d.kind == LayoutDiagnosticKind::CanvasOutOfBounds && d.path == "layers[0]"));
        assert!(
            !diags.iter().any(|d| d.path == "layers[1]"),
            "seed={SEED:#x} trial={trial}: invisible layer (op={inv_op}) emitted diagnostic"
        );
        assert!(diags.iter().any(|d| d.kind == LayoutDiagnosticKind::ContainerOverflow && d.path == "layers[2].children[0]"));
    }
}

// ============================================================================
// 21. Commits 129e648, 9bd5513: Lottie offscreen clip, split-dim position & 3-digit hex overrides
// ============================================================================
#[test]
fn prop_lottie_clip_split_pos_and_color_overrides() {
    const SEED: u64 = 0x129E_6480_0015;
    let mut rng = SeededRng::new(SEED);
    let bg = [0u8, 0, 0, 255];

    let make_lottie_doc = |pos_json: Value, rect_size: f32, rgb01: [f32; 3]| -> Value {
        json!({
            "v": "5.7.4",
            "fr": 30, "ip": 0, "op": 60,
            "w": 100, "h": 100,
            "layers": [{
                "ty": 4, "ind": 1, "nm": "box", "ip": 0, "op": 60, "st": 0,
                "ks": {
                    "o": { "a": 0, "k": 100 },
                    "r": { "a": 0, "k": 0 },
                    "p": pos_json,
                    "a": { "a": 0, "k": [0, 0] },
                    "s": { "a": 0, "k": [100, 100] }
                },
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        { "ty": "rc", "p": { "a": 0, "k": [0, 0] }, "s": { "a": 0, "k": [rect_size, rect_size] }, "r": { "a": 0, "k": 0 } },
                        { "ty": "fl", "nm": "Fill 1", "c": { "a": 0, "k": [rgb01[0], rgb01[1], rgb01[2], 1.0] }, "o": { "a": 0, "k": 100 } },
                        { "ty": "tr", "p": { "a": 0, "k": [0, 0] }, "a": { "a": 0, "k": [0, 0] }, "s": { "a": 0, "k": [100, 100] }, "r": { "a": 0, "k": 0 }, "o": { "a": 0, "k": 100 } }
                    ]
                }]
            }]
        })
    };

    for trial in 0..80 {
        // Isolate from BUG 8 (COMPILED_VEC_CACHE raw-pointer ABA reuse across dropped AssetStores).
        clear_render_caches();
        let lx = rng.range_u32(15, 35);
        let ly = rng.range_u32(15, 35);
        let lw = rng.range_u32(30, 50);
        let lh = rng.range_u32(30, 50);

        // (A) Commit 129e648: Oversized shape (400x400 inside 100x100 comp) MUST clip strictly to [lx..lx+lw, ly..ly+lh].
        let oversized = make_lottie_doc(json!({"a": 0, "k": [50, 50]}), 400.0, [1.0, 0.0, 0.0]);
        let mut assets = empty_assets();
        assets.lotties.insert("clip.json".into(), oversized);
        let clip_scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 2.0, "background": "#000000" },
            "layers": [{
                "type": "lottie", "src": "clip.json",
                "x": lx, "y": ly, "width": lw, "height": lh
            }]
        }))
        .unwrap();
        let buf = render_frame_at_time(&clip_scene, &assets, 0.0).unwrap();
        let (x0, y0, x1, y1, _) = non_bg_bbox(&buf, 100, 100, bg)
            .unwrap_or_else(|| panic!("seed={SEED:#x} trial={trial}: lottie produced blank frame"));
        assert!(
            x0 >= lx && y0 >= ly && x1 < lx + lw && y1 < ly + lh,
            "seed={SEED:#x} trial={trial}: lottie leaked outside [{lx}..{}, {ly}..{}]: got [{x0}..{x1}, {y0}..{y1}]",
            lx + lw,
            ly + lh
        );

        // (B) Commit 129e648: Split-dimension position (p.s=true) MUST match unified position pixel-for-pixel!
        let px = rng.range_f32(20.0, 80.0).round();
        let py = rng.range_f32(20.0, 80.0).round();
        let unified = make_lottie_doc(json!({"a": 0, "k": [px, py]}), 30.0, [0.0, 1.0, 0.0]);
        let split = make_lottie_doc(
            json!({"s": true, "x": {"a": 0, "k": px}, "y": {"a": 0, "k": py}}),
            30.0,
            [0.0, 1.0, 0.0],
        );
        let mut a_split = empty_assets();
        a_split.lotties.insert("u.json".into(), unified);
        a_split.lotties.insert("s.json".into(), split);
        let mk_sc = |src: &str| -> Scene {
            serde_json::from_value(json!({
                "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
                "layers": [{ "type": "lottie", "src": src, "x": 0, "y": 0, "width": 100, "height": 100 }]
            }))
            .unwrap()
        };
        let bu = render_frame_at_time(&mk_sc("u.json"), &a_split, 0.25).unwrap();
        let bs = render_frame_at_time(&mk_sc("s.json"), &a_split, 0.25).unwrap();
        assert_eq!(
            bu, bs,
            "seed={SEED:#x} trial={trial}: split-dimension p.s=true differed from unified p at ({px},{py})"
        );

        // (C) Commit 9bd5513: 3-digit hex override matches 6-digit hex override; empty override map is a no-op.
        let r_nib = rng.range_u8(2, 15);
        let g_nib = rng.range_u8(2, 15);
        let b_nib = rng.range_u8(2, 15);
        let short_dst = format!("#{r_nib:x}{g_nib:x}{b_nib:x}");
        let long_dst = format!("#{r_nib:x}{r_nib:x}{g_nib:x}{g_nib:x}{b_nib:x}{b_nib:x}");
        let sc_short: Scene = serde_json::from_value(json!({
            "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "lottie", "src": "clip.json",
                "x": 0, "y": 0, "width": 100, "height": 100,
                "color_overrides": { "#f00": short_dst }
            }]
        }))
        .unwrap();
        let sc_long: Scene = serde_json::from_value(json!({
            "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "lottie", "src": "clip.json",
                "x": 0, "y": 0, "width": 100, "height": 100,
                "color_overrides": { "#ff0000": long_dst }
            }]
        }))
        .unwrap();
        let sc_empty_ov: Scene = serde_json::from_value(json!({
            "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "lottie", "src": "clip.json",
                "x": 0, "y": 0, "width": 100, "height": 100,
                "color_overrides": {}
            }]
        }))
        .unwrap();
        let b_short = render_frame_at_time(&sc_short, &assets, 0.0).unwrap();
        let b_long = render_frame_at_time(&sc_long, &assets, 0.0).unwrap();
        assert_eq!(
            b_short, b_long,
            "seed={SEED:#x} trial={trial}: 3-digit hex override != 6-digit override"
        );
        let b_empty = render_frame_at_time(&sc_empty_ov, &assets, 0.0).unwrap();
        assert_eq!(px_at(&b_empty, 100, 50, 50), [255, 0, 0, 255]);
    }
}

// ============================================================================
// 22. Commits d4c0851, 0abd250: structdiff reflexivity, symmetry, >2^53 ints & depth cap
// ============================================================================
#[test]
fn prop_structdiff_reflexive_symmetric_bigint_and_depth_cap() {
    const SEED: u64 = 0xD4C0_8510_0016;
    let mut rng = SeededRng::new(SEED);

    fn gen_json(rng: &mut SeededRng, depth: usize) -> Value {
        if depth == 0 {
            return match rng.range_u8(0, 4) {
                0 => Value::Null,
                1 => Value::Bool(rng.next_bool()),
                2 => json!(rng.range_u32(0, 1000) as i64 - 500),
                3 => json!(rng.unicode_str(2)),
                _ => json!((rng.range_u32(0, 100) as f64) * 0.25),
            };
        }
        match rng.range_u8(0, 3) {
            0 => {
                let len = rng.range_usize(0, 4);
                Value::Array((0..len).map(|_| gen_json(rng, depth - 1)).collect())
            }
            1 | 2 => {
                let keys = ["a", "b", "c", "d", "x", "y"];
                let n = rng.range_usize(0, 5);
                let mut m = Map::new();
                for _ in 0..n {
                    let k = (*rng.choose(&keys)).to_string();
                    m.insert(k, gen_json(rng, depth - 1));
                }
                Value::Object(m)
            }
            _ => gen_json(rng, 0),
        }
    }

    for trial in 0..300 {
        let a = gen_json(&mut rng, 3);
        let b = gen_json(&mut rng, 3);

        // Reflexivity: compare(a, a) is empty.
        assert!(
            structdiff_compare(&a, &a).is_empty(),
            "seed={SEED:#x} trial={trial}: reflexivity violated"
        );

        // Symmetry: added <-> removed swap counts; changed count invariant.
        let ab = structdiff_compare(&a, &b);
        let ba = structdiff_compare(&b, &a);
        assert_eq!(ab.added.len(), ba.removed.len(), "seed={SEED:#x} trial={trial}");
        assert_eq!(ab.removed.len(), ba.added.len(), "seed={SEED:#x} trial={trial}");
        assert_eq!(ab.changed.len(), ba.changed.len(), "seed={SEED:#x} trial={trial}");
        assert_eq!(ab.total(), ba.total());

        // Exact > 2^53 integer comparison (d4c0851): distinct 64-bit ints NEVER collapse as equal!
        let base_i64: i64 = (1i64 << 53) + (rng.next_u32() as i64) * 2;
        let va = json!({ "big": base_i64 });
        let vb = json!({ "big": base_i64 + 1 });
        let d_big = structdiff_compare(&va, &vb);
        assert_eq!(
            d_big.changed.len(),
            1,
            "seed={SEED:#x} trial={trial}: >2^53 ints {base_i64} vs {} collapsed!",
            base_i64 + 1
        );

        let base_u64: u64 = (1u64 << 60) + (rng.next_u32() as u64) * 2;
        let vu_a = json!({ "ubig": base_u64 });
        let vu_b = json!({ "ubig": base_u64 + 1 });
        assert_eq!(structdiff_compare(&vu_a, &vu_b).changed.len(), 1);

        // Number spelling invariance: integer N == float N.0 (within exact range).
        let n = rng.range_u32(0, 100_000) as i64;
        let spelling_a: Value = serde_json::from_str(&format!(r#"{{"n": {n}}}"#)).unwrap();
        let spelling_b: Value = serde_json::from_str(&format!(r#"{{"n": {n}.0}}"#)).unwrap();
        assert!(structdiff_compare(&spelling_a, &spelling_b).is_empty());
    }

    // 128-depth recursion cap (d4c0851): deep trees must never stack-overflow.
    for depth in [129usize, 150, 200] {
        let mut da = json!(1);
        let mut db = json!(2);
        for _ in 0..depth {
            da = json!({ "n": da });
            db = json!({ "n": db });
        }
        assert!(structdiff_compare(&da, &da).is_empty());
        let diff = structdiff_compare(&da, &db);
        assert_eq!(diff.changed.len(), 1);
        assert!(diff.changed[0].contains("nesting deeper than"));
    }
}

// ============================================================================
// 23. Commits b9f2b4a, fae0a7f, 10c48c3: Determinism, static prefix parity & cache isolation
// ============================================================================
#[test]
fn prop_render_determinism_static_prefix_and_cache_key_isolation() {
    const SEED: u64 = 0xB9F2_B4A0_0017;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();

    for trial in 0..40 {
        let bg = rng.hex6();
        let c1 = rng.hex6();
        let c2 = rng.hex6();
        let neg_z = trial % 3 == 0;
        let z_val = if neg_z { -5.0 } else { 0.0 };

        // 1. Static prefix optimization MUST render byte-for-byte identically to uncached full render.
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 64, "height": 64, "fps": 10, "duration_secs": 1.0, "background": bg },
            "layers": [
                { "type": "rect", "x": 4, "y": 4, "width": 56, "height": 56, "color": c1 },
                {
                    "type": "rect", "x": 10, "y": 10, "width": 20, "height": 20, "color": c2,
                    "z_index": z_val,
                    "animations": [{ "property": "x", "from": 10.0, "to": 35.0, "start_sec": 0.0, "end_sec": 1.0 }]
                }
            ]
        }))
        .unwrap();
        let (prefix_len, base) = build_static_prefix_pixmap(&scene, &assets).unwrap();
        if neg_z {
            assert_eq!(prefix_len, 0, "negative z_index must disable static prefix");
        } else {
            assert_eq!(prefix_len, 1);
        }
        for frame_idx in [0u32, 5, 10] {
            let direct = render_frame(&scene, &assets, frame_idx).unwrap();
            let cached =
                render_frame_with_base(&scene, &assets, frame_idx, prefix_len, base.as_ref())
                    .unwrap();
            assert_eq!(
                direct, cached,
                "seed={SEED:#x} trial={trial} frame={frame_idx}: static prefix mismatch"
            );
        }

        // 2. Shadow & wave_warp cache keys must not collide when parameters change (b9f2b4a).
        let mk_fx_scene = |shadow_ox: f32, wave_amp: f32, wave_axis: &str| -> Scene {
            serde_json::from_value(json!({
                "canvas": { "width": 64, "height": 64, "fps": 10, "duration_secs": 1.0, "background": "#000000" },
                "layers": [{
                    "type": "rect", "x": 20, "y": 20, "width": 24, "height": 24, "color": "#FFFFFF",
                    "shadow": { "color": "#FF0000FF", "offset_x": shadow_ox, "offset_y": 4.0, "blur": 2.0 },
                    "wave_warp": { "amplitude": wave_amp, "wavelength": 16.0, "axis": wave_axis, "speed": 0.0, "phase": 0.5 }
                }]
            }))
            .unwrap()
        };
        let b_a = render_frame_at_time(&mk_fx_scene(2.0, 3.0, "x"), &assets, 0.0).unwrap();
        let b_b = render_frame_at_time(&mk_fx_scene(10.0, 3.0, "x"), &assets, 0.0).unwrap();
        let b_c = render_frame_at_time(&mk_fx_scene(2.0, 6.0, "stretch_x"), &assets, 0.0).unwrap();
        assert_ne!(b_a, b_b, "seed={SEED:#x} trial={trial}: shadow offset cache collision");
        assert_ne!(b_a, b_c, "seed={SEED:#x} trial={trial}: wave_warp cache collision");
    }

    // 3. GrainMode::Film holds a static plate across frames (10c48c3); GrainMode::Fine varies per frame.
    let mk_grain = |mode: &str| -> Scene {
        serde_json::from_value(json!({
            "canvas": { "width": 48, "height": 48, "fps": 30, "duration_secs": 1.0, "background": "#202020" },
            "layers": [{
                "type": "rect", "x": 4, "y": 4, "width": 40, "height": 40, "color": "#808080",
                "grain": 0.6, "grain_mode": mode
            }]
        }))
        .unwrap()
    };
    let film = mk_grain("film");
    assert_eq!(
        render_frame_at_time(&film, &assets, 0.0).unwrap(),
        render_frame_at_time(&film, &assets, 0.5).unwrap(),
        "GrainMode::Film must hold static plate across timestamps"
    );
    let fine = mk_grain("fine");
    assert_ne!(
        render_frame_at_time(&fine, &assets, 0.0).unwrap(),
        render_frame_at_time(&fine, &assets, 0.5).unwrap(),
        "GrainMode::Fine must vary across frames"
    );
    // Temporal signature returns None when grain > 0 (not deduplicable).
    assert!(compute_frame_temporal_signature(&fine, 0.0, 0).is_none());
}

// ============================================================================
// 24. Commits d03b099, 1517c87: JSON auto-fix idempotence & non-destructive preservation
// ============================================================================
#[test]
fn prop_json_auto_fix_idempotence_and_preservation() {
    const SEED: u64 = 0xD03B_0990_0018;
    let mut rng = SeededRng::new(SEED);

    let units = ["px", "deg", "s", "%"];
    let named = ["white", "black", "red", "blue", "cyan", "transparent", "orange"];
    let bad_pos = ["center", "middle", "top", "bottom", "left", "right"];

    for trial in 0..250 {
        let num = rng.range_u32(1, 500);
        let unit = *rng.choose(&units);
        let col_named = *rng.choose(&named);
        let col_short = rng.hex3();
        let pos = *rng.choose(&bad_pos);
        let custom_val = rng.unicode_str(2);

        let dirty = json!({
            "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": format!("{}.5s", rng.range_u32(1, 10)) },
            "layers": [{
                "type": "rect",
                "x": format!("{num}{unit}"),
                "y": format!("{}.25px", rng.range_u32(0, 300)),
                "width": "100px",
                "height": "50px",
                "color": col_named,
                "border_color": col_short,
                "position": pos,
                "custom_preserved_meta": custom_val
            }]
        })
        .to_string();

        let (fixed1, applied1) = fix_json_str(&dirty)
            .unwrap_or_else(|| panic!("seed={SEED:#x} trial={trial}: valid JSON returned None"));
        assert!(!applied1.is_empty(), "seed={SEED:#x} trial={trial}: expected fixes");

        // Strict idempotence on pass 2.
        let (fixed2, applied2) = fix_json_str(&fixed1).unwrap();
        assert!(
            applied2.is_empty() && fixed2 == fixed1,
            "seed={SEED:#x} trial={trial}: fix_json_str not idempotent! applied2={applied2:?}"
        );

        // Non-destructive: unknown/extra fields are preserved verbatim.
        let parsed: Value = serde_json::from_str(&fixed1).unwrap();
        assert_eq!(
            parsed["layers"][0]["custom_preserved_meta"].as_str(),
            Some(custom_val.as_str())
        );
        assert!(parsed["layers"][0]["x"].is_number());
        assert!(parsed["layers"][0]["anchor"].is_string());
        assert!(parsed["layers"][0].get("position").is_none());

        // Already-clean JSON must be returned byte-for-byte unchanged (no formatting churn).
        let clean = format!(
            r##"{{"canvas":{{"width":640,"height":360,"fps":30,"duration_secs":2}},"layers":[{{"type":"rect","x":{num},"y":10,"color":"#FF00AA"}}]}}"##
        );
        let (unchanged, zero_fixes) = fix_json_str(&clean).unwrap();
        assert!(zero_fixes.is_empty() && unchanged == clean);
    }

    // Invalid JSON returns None without panicking.
    for _ in 0..80 {
        let junk = format!("{{{}}}", rng.garbage_str(30));
        let _ = fix_json_str(&junk);
    }
}

// ============================================================================
// 25. Commits a891e00, 313fd97, 60ebb2a: QA log parsers, vCPU partition & audio DSP
// ============================================================================
#[test]
fn prop_qa_parsers_and_audio_dsp_invariants() {
    const SEED: u64 = 0xA891_E000_0019;
    let mut rng = SeededRng::new(SEED);

    // 1. vCPU partition invariants across 0..=256 cores.
    for cpus in 0..=256usize {
        let (rayon_t, ffmpeg_t) = compute_vcpu_partition(cpus);
        assert!(rayon_t >= 1 && ffmpeg_t >= 1, "cpus={cpus} -> ({rayon_t}, {ffmpeg_t})");
        if cpus >= 2 {
            assert_eq!(rayon_t + ffmpeg_t, cpus, "cpus={cpus} partition sum mismatch");
        }
    }

    // 2. QA FFmpeg stderr parsers round-trip + fuzz safety.
    for trial in 0..200 {
        let bs = (rng.range_u32(0, 1000) as f64) * 0.01;
        let bd = (rng.range_u32(1, 500) as f64) * 0.01;
        let be = bs + bd;
        let fs = (rng.range_u32(0, 1000) as f64) * 0.01;
        let fd = (rng.range_u32(1, 500) as f64) * 0.01;
        let lufs = -((rng.range_u32(50, 400) as f64) * 0.1);
        let peak = -((rng.range_u32(1, 100) as f64) * 0.1);

        let log = format!(
            "[blackdetect @ 0x1] black_start:{bs:.3} black_end:{be:.3} black_duration:{bd:.3}\n\
             [freezedetect @ 0x2] lavfi.freezedetect.freeze_start: {fs:.3}\n\
             [freezedetect @ 0x2] lavfi.freezedetect.freeze_duration: {fd:.3}\n\
             Summary:\n\
               I: {lufs:.1} LUFS\n\
               Peak: {peak:.1} dBFS\n"
        );
        let blacks = parse_blackdetect(&log);
        assert_eq!(blacks.len(), 1, "seed={SEED:#x} trial={trial}");
        assert!((blacks[0].start_sec - bs).abs() < 1e-2);
        assert!((blacks[0].duration_sec - bd).abs() < 1e-2);

        let freezes = parse_freezedetect(&log);
        assert_eq!(freezes.len(), 1);
        assert!((freezes[0].start_sec - fs).abs() < 1e-2);
        assert!((freezes[0].end_sec - (fs + fd)).abs() < 1e-2);

        let (got_lufs, got_peak) = parse_ebur128_summary(&log);
        assert!((got_lufs.unwrap() - lufs).abs() < 1e-1);
        assert!((got_peak.unwrap() - peak).abs() < 1e-1);

        let junk = rng.garbage_str(80);
        let _ = parse_blackdetect(&junk);
        let _ = parse_freezedetect(&junk);
        let _ = parse_ebur128_summary(&junk);
    }

    // 3. sample_waveform_bars & detect_beats_from_pcm invariants.
    for trial in 0..150 {
        let sr = if trial % 15 == 0 {
            0
        } else {
            *rng.choose(&[1000u32, 8000, 22050])
        };
        let len = if trial % 13 == 0 {
            0
        } else {
            rng.range_usize(1, 3000)
        };
        let mut pcm: Vec<f32> = (0..len).map(|_| rng.range_f32(-1.0, 1.0)).collect();
        if len > 400 && trial % 3 == 0 {
            // Inject periodic impulse spikes to exercise beat detector cooldown.
            for pos in (100..len).step_by(350) {
                for k in 0..20.min(len - pos) {
                    pcm[pos + k] = 0.95;
                }
            }
        }
        let num_bars = if trial % 11 == 0 { 0 } else { rng.range_usize(1, 64) };
        let t = rng.range_f32(-2.0, 5.0);
        let sens = rng.range_f32(-1.0, 5.0);

        let bars = sample_waveform_bars(&pcm, sr, t, num_bars, sens);
        assert_eq!(bars.len(), num_bars.max(1));
        for &b in &bars {
            assert!(
                b.is_finite() && (0.05..=1.0).contains(&b),
                "seed={SEED:#x} trial={trial}: waveform bar {b} out of [0.05, 1.0]"
            );
        }

        let beats = detect_beats_from_pcm(&pcm, sr as usize, sens);
        let max_t = if sr == 0 {
            0.0
        } else {
            len as f32 / sr as f32 + 0.06
        };
        for &bt in &beats {
            assert!(bt.is_finite() && bt >= 0.0 && bt <= max_t);
        }
        for win in beats.windows(2) {
            assert!(
                win[1] > win[0],
                "seed={SEED:#x} trial={trial}: non-monotonic beats {:?} >= {:?}",
                win[0],
                win[1]
            );
        }
    }
}

// ============================================================================
// 26. Commits 782b23a, 35b8851: 2.5D camera rest identity & bounds + semver total order
// ============================================================================
#[test]
fn prop_camera25d_transform_and_semver_order() {
    const SEED: u64 = 0x782B_23A0_001A;
    let mut rng = SeededRng::new(SEED);

    let presets = [
        None,
        Some(CameraPreset::PushIn),
        Some(CameraPreset::PullOut),
        Some(CameraPreset::TruckLeft),
        Some(CameraPreset::TruckRight),
        Some(CameraPreset::WhipLeft),
        Some(CameraPreset::WhipRight),
        Some(CameraPreset::RackFocus),
        Some(CameraPreset::PunchCut),
    ];

    // 1. 2.5D camera: at rest, EVERY depth plane MUST produce exact identity (auto-scale compensation).
    for trial in 0..300 {
        let layer_z = rng.range_f32(-50.0, 50.0);
        let cw = rng.range_f32(16.0, 4096.0);
        let ch = rng.range_f32(16.0, 4096.0);
        let rest = CameraState {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            roll_deg: 0.0,
            focus_z: None,
            dof_strength: 0.0,
            motion_blur: 0.0,
        };
        let tf = compute_plane_camera_transform(rest, layer_z, cw, ch);
        assert!(
            (tf.sx - 1.0).abs() < 1e-4
                && (tf.sy - 1.0).abs() < 1e-4
                && tf.kx.abs() < 1e-4
                && tf.ky.abs() < 1e-4
                && tf.tx.abs() < 1e-3
                && tf.ty.abs() < 1e-3,
            "seed={SEED:#x} trial={trial}: rest camera at z={layer_z} was not identity: {tf:?}"
        );

        // With arbitrary presets, zoom, roll, and edge durations (0.0, negative, huge), transform stays finite & zoom in [0.2, 4.0].
        let spec = WorldCameraSpec {
            x: rng.range_f32(-500.0, 500.0),
            y: rng.range_f32(-500.0, 500.0),
            z: rng.range_f32(-10.0, 10.0),
            roll: rng.range_f32(-180.0, 180.0),
            focus_z: if rng.next_bool() {
                Some(rng.range_f32(-1.0, 1.0))
            } else {
                None
            },
            dof_strength: rng.range_f32(-2.0, 5.0),
            motion_blur: rng.range_f32(-1.0, 2.0),
            preset: *rng.choose(&presets),
            animations: Vec::new(),
        };
        let dur = if trial % 10 == 0 { 0.0 } else { rng.range_f32(0.1, 30.0) };
        let t = rng.range_f32(-1.0, 35.0);
        let cam = spec.eval_at(t, dur);
        assert!(cam.dof_strength >= 0.0 && cam.motion_blur >= 0.0);
        let tf2 = compute_plane_camera_transform(cam, layer_z, cw, ch);
        assert!(
            tf2.sx.is_finite()
                && tf2.sy.is_finite()
                && tf2.kx.is_finite()
                && tf2.ky.is_finite()
                && tf2.tx.is_finite()
                && tf2.ty.is_finite(),
            "seed={SEED:#x} trial={trial}: non-finite 2.5D transform {tf2:?}"
        );
        let scale_mag = tf2.sx.hypot(tf2.ky);
        assert!(
            (0.199..=4.001).contains(&scale_mag),
            "seed={SEED:#x} trial={trial}: 2.5D zoom {scale_mag} escaped [0.2, 4.0]"
        );
    }

    // 2. Semver ordering invariants: irreflexivity, asymmetry, transitivity, v-prefix invariance.
    for trial in 0..300 {
        let mk_v = |rng: &mut SeededRng| -> String {
            let maj = rng.range_u32(0, 5);
            let min = rng.range_u32(0, 10);
            let pat = rng.range_u32(0, 10);
            let pfx = if rng.next_bool() { "v" } else { "" };
            let sfx = if rng.next_bool() { "" } else { "-beta.1" };
            format!("{pfx}{maj}.{min}.{pat}{sfx}")
        };
        let a = mk_v(&mut rng);
        let b = mk_v(&mut rng);
        let c = mk_v(&mut rng);

        assert!(!is_newer(&a, &a), "seed={SEED:#x} trial={trial}: irreflexivity failed for {a}");
        if is_newer(&a, &b) {
            assert!(!is_newer(&b, &a), "asymmetry failed for {a} vs {b}");
        }
        if is_newer(&a, &b) && is_newer(&b, &c) {
            assert!(is_newer(&a, &c), "transitivity failed for {a} > {b} > {c}");
        }
        // Prefix invariance
        let stripped = a.trim_start_matches('v');
        assert_eq!(parse_semver(&a), parse_semver(stripped));

        let junk = rng.garbage_str(24);
        let _ = parse_semver(&junk);
        let _ = is_newer(&junk, "0.6.1");
    }
}

// ============================================================================
// 27. Commit d4c0851: Manifest content-addressed segment cache key invariants
// ============================================================================
#[test]
fn prop_manifest_segment_cache_key_determinism_and_sensitivity() {
    const SEED: u64 = 0xD4C0_8510_001B;
    let mut rng = SeededRng::new(SEED);

    let presets = ["ultrafast", "superfast", "veryfast", "faster", "fast", "medium"];
    for trial in 0..200 {
        let w = rng.range_u32(64, 1920);
        let h = rng.range_u32(64, 1080);
        let fps = rng.range_u32(12, 60);
        let dur = rng.range_f32(0.5, 30.0);
        let crf = rng.range_u8(14, 30);
        let preset = *rng.choose(&presets);
        let draft = rng.next_bool();
        let comp = if rng.next_bool() {
            Some("portrait")
        } else {
            None
        };
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": w, "height": h, "fps": fps, "duration_secs": dur },
            "layers": [{
                "type": "rect", "x": rng.range_u32(0, 500), "y": 10, "width": 50, "height": 50,
                "color": rng.hex6()
            }]
        }))
        .unwrap();
        let raw = format!("raw-scene-bytes-{trial}-{}", rng.next_u64());

        let k1 = compute_segment_cache_key(&scene, Some(raw.as_bytes()), None, comp, crf, preset, draft).unwrap();
        let k2 = compute_segment_cache_key(&scene, Some(raw.as_bytes()), None, comp, crf, preset, draft).unwrap();
        // Determinism + SHA-256 hex length (64 lowercase hex chars).
        assert_eq!(k1, k2, "seed={SEED:#x} trial={trial}: non-deterministic cache key");
        assert_eq!(k1.len(), 64);
        assert!(k1.bytes().all(|b| b.is_ascii_hexdigit()));

        // Sensitivity: flipping draft, crf, composition, or raw bytes MUST change the key.
        let k_draft = compute_segment_cache_key(&scene, Some(raw.as_bytes()), None, comp, crf, preset, !draft).unwrap();
        let k_crf = compute_segment_cache_key(&scene, Some(raw.as_bytes()), None, comp, crf.wrapping_add(1), preset, draft).unwrap();
        let k_raw = compute_segment_cache_key(&scene, Some(b"different-bytes"), None, comp, crf, preset, draft).unwrap();
        let k_no_raw = compute_segment_cache_key(&scene, None, None, comp, crf, preset, draft).unwrap();
        assert_ne!(k1, k_draft, "seed={SEED:#x} trial={trial}: draft flag ignored by cache key");
        assert_ne!(k1, k_crf, "seed={SEED:#x} trial={trial}: crf ignored by cache key");
        assert_ne!(k1, k_raw, "seed={SEED:#x} trial={trial}: raw bytes ignored by cache key");
        assert_eq!(k_no_raw.len(), 64);
    }
}

// ============================================================================
// 28. Exposed REAL Existing Bugs (Minimal Counterexamples Captured Empirically)
// ============================================================================
/// Documents and empirically reproduces 7 real bugs uncovered in current code
/// Regression property tests for all 9 swarm-exposed bugs (fixed in v0.7.0),
/// plus security hardening assertions for HTML `<include>` traversal, SVG local
/// `<image href>`, and `Text.outline.width` DoS bounds.
#[test]
fn prop_fixed_swarm_counterexamples_regression() {
    // BUG 1 FIXED: `parse_override_hex` no longer panics on non-ASCII `#€` / `🎉🎉`.
    let lottie_res = std::panic::catch_unwind(|| {
        let mut assets = empty_assets();
        assets.lotties.insert(
            "tiny.json".into(),
            json!({ "v": "5.7.4", "fr": 30, "ip": 0, "op": 10, "w": 32, "h": 32, "layers": [] }),
        );
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 32, "height": 32, "fps": 30, "duration_secs": 1.0 },
            "layers": [{
                "type": "lottie",
                "src": "tiny.json",
                "width": 32, "height": 32,
                "color_overrides": { "#ff0000": "#€", "#00ff00": "🎉🎉" }
            }]
        }))
        .unwrap();
        render_frame_at_time(&scene, &assets, 0.0)
    });
    assert!(
        lottie_res.is_ok() && lottie_res.unwrap().is_ok(),
        "BUG 1 regression: parse_override_hex must not panic on non-ASCII hex strings"
    );

    // BUG 2 FIXED: `validate_scene_for_service` rejects NaN / Inf duration_secs and huge outline.width.
    let mut nan_dur_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0 },
        "layers": []
    }))
    .unwrap();
    nan_dur_scene.canvas.duration_secs = f32::NAN;
    assert!(validate_scene_for_service(&nan_dur_scene, &ServiceLimits::default()).is_err());
    nan_dur_scene.canvas.duration_secs = f32::INFINITY;
    assert!(validate_scene_for_service(&nan_dur_scene, &ServiceLimits::default()).is_err());

    let dos_outline_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 320, "height": 240, "fps": 30, "duration_secs": 1.0 },
        "layers": [{
            "type": "text", "content": "A",
            "outline": { "width": 5000.0, "color": "#000000" }
        }]
    }))
    .unwrap();
    assert!(validate_scene_for_service(&dos_outline_scene, &ServiceLimits::default()).is_err());

    // BUG 3 FIXED: `fix_json_value` does NOT corrupt `"infpx"`/`"NaN"` into JSON null.
    let mut nan_json = json!({ "layers": [{ "type": "rect", "x": "infpx", "y": "NaN" }] });
    let fixes = fix_json_value(&mut nan_json);
    assert!(fixes.is_empty());
    assert_eq!(nan_json["layers"][0]["x"], "infpx");
    assert_eq!(nan_json["layers"][0]["y"], "NaN");

    // BUG 4 FIXED: `parse_srt` rejects negative and non-finite timestamps.
    let bad_srt = "1\n-01:00:00,000 --> inf:00:00,000\nInfinite cue\n";
    assert!(parse_srt(bad_srt).is_empty());

    // BUG 5 FIXED: `apply_draft_preview` scales absolute-pixel `line_height` (> 5.0).
    let mut draft_lh_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 1920, "height": 1080, "fps": 30, "duration_secs": 2.0 },
        "layers": [{
            "type": "text", "x": 100, "y": 100, "content": "A\nB",
            "font_size": 48.0, "line_height": 64.0
        }]
    }))
    .unwrap();
    draft_lh_scene.apply_draft_preview(480, 12);
    if let LayerKind::Text {
        font_size,
        line_height,
        ..
    } = &draft_lh_scene.layers[0].kind
    {
        let lh = line_height.expect("line_height preserved");
        assert!(*font_size < 25.0 && lh < 35.0, "expected scaled line_height < 35.0, got {lh}");
    }

    // BUG 6 FIXED: `eval_anim_step` uses f64 cycle math without u32 saturation.
    let mut anim_no_yoyo = mk_anim(AnimProperty::X, 0.0, 100.0, 0.0, 0.0, Easing::Spring);
    anim_no_yoyo.spring = Some(SpringConfig {
        stiffness: 120.0,
        damping: 0.0,
        mass: 1.0,
    });
    anim_no_yoyo.repeat = Some(RepeatSpec::Mode(RepeatMode::Infinite));
    let v_fixed = eval_property(&[anim_no_yoyo], AnimProperty::X, 1000.0, -1.0);
    assert!(v_fixed.is_finite() && v_fixed < 0.01, "expected spring at t<=EPSILON near 0, got {v_fixed}");

    // BUG 7 FIXED: `validate_remote_url` blocks WHATWG ?/#/\\ authority tricks and IPv6 IPv4-embedded bypasses.
    for blocked in [
        "http://127.0.0.1:8080?@93.184.216.34",
        "http://169.254.169.254\\latest\\meta-data\\@93.184.216.34",
        "https://127.0.0.1:8443\\v1\\models#@93.184.216.34/models",
        "http://[::127.0.0.1]/",
        "http://[64:ff9b::127.0.0.1]/",
        "http://[2002:7f00:0001::]/",
    ] {
        assert!(
            validate_remote_url(blocked).is_err(),
            "SSRF URL must be blocked: {blocked}"
        );
    }

    // HTML `<include>` traversal & memory-mode containment:
    assert!(parse_html_scene(r#"<scene><include src="/etc/passwd"/></scene>"#).is_err());
    assert!(
        parse_html_scene_with_base(
            r#"<scene><include src="../Cargo.toml"/></scene>"#,
            Some(std::path::Path::new("examples"))
        )
        .is_err()
    );

    // BUG 9 FIXED: Lottie solid layer `parse_hex_rgb` does not panic on non-ASCII `#€€`.
    clear_render_caches();
    let solid_res = std::panic::catch_unwind(|| {
        let mut assets = empty_assets();
        assets.lotties.insert(
            "solid_utf8.json".into(),
            json!({
                "v": "5.7.4", "fr": 30, "ip": 0, "op": 10, "w": 32, "h": 32,
                "layers": [{
                    "ty": 1, "ind": 1, "ip": 0, "op": 10, "st": 0,
                    "sw": 32, "sh": 32, "sc": "#€€",
                    "ks": { "o": {"a":0,"k":100}, "r": {"a":0,"k":0}, "p": {"a":0,"k":[0,0]}, "a": {"a":0,"k":[0,0]}, "s": {"a":0,"k":[100,100]} }
                }]
            }),
        );
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 32, "height": 32, "fps": 30, "duration_secs": 1.0 },
            "layers": [{ "type": "lottie", "src": "solid_utf8.json", "width": 32, "height": 32 }]
        }))
        .unwrap();
        render_frame_at_time(&scene, &assets, 0.0)
    });
    assert!(
        solid_res.is_ok() && solid_res.unwrap().is_ok(),
        "BUG 9 regression: Lottie parse_hex_rgb must not panic on non-ASCII `#€€`"
    );
}

// BUG 8 FIXED: `AssetStore::drop` bumps `LOTTIE_CACHE_EPOCH` whenever Lotties were loaded,
// preventing raw-pointer ABA corruption in `COMPILED_VEC_CACHE`/`COMPILED_SHAPE_CACHE`.
#[test]
fn prop_lottie_drop_prevents_ptr_aba_cache_corruption() {
    clear_render_caches();
    let mk_solid_lottie = |rgb: [f32; 3]| -> Value {
        json!({
            "v": "5.7.4", "fr": 30, "ip": 0, "op": 60, "w": 64, "h": 64,
            "layers": [{
                "ty": 4, "ind": 1, "nm": "b", "ip": 0, "op": 60, "st": 0,
                "ks": {
                    "o": { "a": 0, "k": 100 }, "r": { "a": 0, "k": 0 },
                    "p": { "a": 0, "k": [32, 32] }, "a": { "a": 0, "k": [0, 0] },
                    "s": { "a": 0, "k": [100, 100] }
                },
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        { "ty": "rc", "p": { "a": 0, "k": [0, 0] }, "s": { "a": 0, "k": [64, 64] }, "r": { "a": 0, "k": 0 } },
                        { "ty": "fl", "nm": "F", "c": { "a": 0, "k": [rgb[0], rgb[1], rgb[2], 1.0] }, "o": { "a": 0, "k": 100 } },
                        { "ty": "tr", "p": { "a": 0, "k": [0, 0] }, "a": { "a": 0, "k": [0, 0] }, "s": { "a": 0, "k": [100, 100] }, "r": { "a": 0, "k": 0 }, "o": { "a": 0, "k": 100 } }
                    ]
                }]
            }]
        })
    };
    let sc_l: Scene = serde_json::from_value(json!({
        "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [{ "type": "lottie", "src": "a.json", "x": 0, "y": 0, "width": 64, "height": 64 }]
    }))
    .unwrap();
    for _ in 0..16 {
        let mut a1 = empty_assets();
        a1.lotties.insert("a.json".into(), mk_solid_lottie([1.0, 0.0, 0.0]));
        let b1 = render_frame_at_time(&sc_l, &a1, 0.0).unwrap();
        assert_eq!(px_at(&b1, 64, 32, 32), [255, 0, 0, 255]);
        drop(a1);

        let mut a2 = empty_assets();
        a2.lotties.insert("a.json".into(), mk_solid_lottie([0.0, 1.0, 0.0]));
        let b2 = render_frame_at_time(&sc_l, &a2, 0.0).unwrap();
        assert_eq!(
            px_at(&b2, 64, 32, 32),
            [0, 255, 0, 255],
            "Lottie ABA cache corruption detected after AssetStore drop"
        );
    }
}

#[test]
fn prop_vp9_alpha_webm_composites_transparently_over_background() {
    let dir = std::env::temp_dir().join(format!("rustren_vp9_alpha_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let png_path = dir.join("half.png");
    let webm_path = dir.join("half.webm");

    // 32x32 PNG: left half opaque red (255,0,0,255), right half fully transparent (0,0,0,0).
    let mut img = image::RgbaImage::new(32, 32);
    for y in 0..32 {
        for x in 0..32 {
            if x < 16 {
                img.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
            } else {
                img.put_pixel(x, y, image::Rgba([0, 0, 0, 0]));
            }
        }
    }
    img.save(&png_path).unwrap();

    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-loop",
            "1",
            "-i",
            png_path.to_str().unwrap(),
            "-t",
            "0.2",
            "-r",
            "10",
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-crf",
            "20",
            "-b:v",
            "0",
            webm_path.to_str().unwrap(),
        ])
        .status()
        .expect("ffmpeg must be installed");
    assert!(status.success(), "ffmpeg failed to encode VP9 yuva420p test clip");

    let scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 32, "height": 32, "fps": 10, "duration_secs": 0.2, "background": "#0000FF" },
        "layers": [{
            "type": "video",
            "src": webm_path.to_str().unwrap(),
            "x": 0, "y": 0, "width": 32, "height": 32
        }]
    }))
    .unwrap();
    let assets = AssetStore::load_for_scene(&scene, &dir).unwrap();
    let video = assets.videos.get(webm_path.to_str().unwrap()).unwrap();
    assert!(video.has_alpha, "VP9 WebM alpha_mode=1 must set VideoAsset.has_alpha = true");

    let buf = render_frame_at_time(&scene, &assets, 0.0).unwrap();
    let left = px_at(&buf, 32, 6, 16);
    let right = px_at(&buf, 32, 26, 16);
    assert!(left[0] > 200 && left[2] < 40, "left half must stay opaque red, got {left:?}");
    assert!(right[2] > 220 && right[0] < 30, "right half must reveal #0000FF background (not black), got {right:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prop_three_layer_html_json_draft_and_service_isolation() {
    let html = r##"
        <scene width="1080" height="1920" fps="30" duration="4.0" background="#FFF7ED">
          <three src="stage.html" x="0" y="0" width="1080" height="1920" alpha="true" workers="4" />
          <text x="540" y="100" color="#111111" font-size="48">Sibling After Self-Closing Three</text>
        </scene>
    "##;
    let mut scene = parse_html_scene(html).unwrap();
    assert_eq!(scene.layers.len(), 2, "self-closing <three /> must not swallow following siblings");
    match &scene.layers[0].kind {
        LayerKind::Three {
            src,
            width,
            height,
            alpha,
            workers,
            ..
        } => {
            assert_eq!(src, "stage.html");
            assert_eq!(*width, Some(1080.0));
            assert_eq!(*height, Some(1920.0));
            assert!(*alpha);
            assert_eq!(*workers, Some(4));
        }
        other => panic!("expected LayerKind::Three, got {other:?}"),
    }

    // Service mode must reject `<three>` when local paths are disabled.
    assert!(validate_scene_for_service(&scene, &ServiceLimits::default()).is_err());

    // Draft preview must downscale `<three>` dimensions and canvas fps cleanly.
    scene.apply_draft_preview(480, 12);
    assert!(scene.canvas.fps <= 12);
    if let LayerKind::Three { width, height, .. } = &scene.layers[0].kind {
        assert!(
            (width.unwrap() - scene.canvas.width as f32).abs() < 1.0
                && (height.unwrap() - scene.canvas.height as f32).abs() < 1.0
        );
    }
}

#[test]
fn prop_three_draft_omitted_dimensions_no_double_shrink() {
    let html = r##"
        <scene width="1080" height="1920" fps="30" duration="4.0" background="#000000">
          <three src="stage.html" x="0" y="0" />
        </scene>
    "##;
    let mut scene = parse_html_scene(html).unwrap();
    scene.apply_draft_preview(480, 12);
    assert_eq!(scene.canvas.width, 480);
    match &scene.layers[0].kind {
        LayerKind::Three { width, height, scale, .. } => {
            assert!(width.is_none() && height.is_none());
            assert!(
                (*scale - 1.0).abs() < 1e-6,
                "omitted-size <three> must keep scale=1.0 in --draft (not double-shrink by s^2), got {scale}"
            );
        }
        other => panic!("expected LayerKind::Three, got {other:?}"),
    }
}

#[test]
fn prop_three_composite_store_key_prevents_collision() {
    use crate::assets::three_video_store_key;

    let html = r##"
        <scene width="720" height="1280" fps="30" duration="6.0" background="#000000">
          <three src="stage.html" width="720" height="1280" alpha="false" start="0" end="6.0" />
          <three src="stage.html" width="360" height="640" alpha="false" start="0" end="6.0" />
          <three src="stage.html" width="720" height="1280" alpha="true" start="0" end="6.0" />
          <three src="stage.html" width="720" height="1280" alpha="false" start="1.0" end="4.0" />
          <three src="stage.html" start="0" end="6.0" />
        </scene>
    "##;
    let scene = parse_html_scene(html).unwrap();
    let keys: Vec<String> = scene
        .layers
        .iter()
        .map(|l| match &l.kind {
            LayerKind::Three { src, width, height, alpha, .. } => {
                three_video_store_key(src, l, scene.canvas.duration_secs, *width, *height, *alpha)
            }
            other => panic!("expected Three, got {other:?}"),
        })
        .collect();
    let unique: std::collections::HashSet<&String> = keys.iter().collect();
    assert_eq!(
        unique.len(),
        keys.len(),
        "every distinct <three> configuration must get a distinct AssetStore key: {keys:?}"
    );
}

#[test]
fn prop_three_cache_hash_detects_sidecars_and_ignores_scene_html() {
    use crate::assets::compute_three_cache_hash;

    let dir = std::env::temp_dir().join(format!(
        "rustren_three_hash_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let assets_dir = dir.join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();
    let stage = dir.join("stage.html");
    let scene_html = dir.join("scene.html");
    let helper = dir.join("helper.mjs");
    let state = dir.join("state.json");
    let glb = assets_dir.join("prop.glb");
    let tex = assets_dir.join("billboard.png");
    let script = dir.join("fake_render_three.mjs");

    std::fs::write(&stage, b"<script>window.renderFrame=()=>{};</script>").unwrap();
    std::fs::write(&scene_html, b"<scene><three src='stage.html'/></scene>").unwrap();
    std::fs::write(&helper, b"export const v = 1;").unwrap();
    std::fs::write(&state, b"{\"seq\":1}").unwrap();
    std::fs::write(&glb, b"glTF_v1").unwrap();
    std::fs::write(&tex, b"PNG_v1").unwrap();
    std::fs::write(&script, b"// render_three v1").unwrap();

    let h0 = compute_three_cache_hash(&stage, Some(&script), 720, 1280, 30, "4.000", false, &[])
        .unwrap();

    // Sibling scene.html & rendered media must NOT bust the <three> cache!
    std::fs::write(&scene_html, b"<scene><three src='stage.html'/><text>Edited</text></scene>")
        .unwrap();
    std::fs::write(dir.join("out.mp4"), b"dummy mp4").unwrap();
    std::fs::write(assets_dir.join("bgm.wav"), b"dummy wav").unwrap();
    let h_after_scene_edit =
        compute_three_cache_hash(&stage, Some(&script), 720, 1280, 30, "4.000", false, &[])
            .unwrap();
    assert_eq!(
        h0, h_after_scene_edit,
        "editing sibling scene.html or output media must keep <three> cache hot"
    );

    // Editing texture sidecar MUST invalidate cache.
    std::fs::write(&tex, b"PNG_v2").unwrap();
    let h_tex = compute_three_cache_hash(&stage, Some(&script), 720, 1280, 30, "4.000", false, &[])
        .unwrap();
    assert_ne!(h0, h_tex, "editing PNG texture sidecar must bust cache");

    // Editing .glb model MUST invalidate cache.
    std::fs::write(&glb, b"glTF_v2").unwrap();
    let h_glb = compute_three_cache_hash(&stage, Some(&script), 720, 1280, 30, "4.000", false, &[])
        .unwrap();
    assert_ne!(h_tex, h_glb, "editing .glb model sidecar must bust cache");

    // Editing helper .mjs MUST invalidate cache.
    std::fs::write(&helper, b"export const v = 2;").unwrap();
    let h_mjs = compute_three_cache_hash(&stage, Some(&script), 720, 1280, 30, "4.000", false, &[])
        .unwrap();
    assert_ne!(h_glb, h_mjs, "editing helper .mjs must bust cache");

    // Editing state.json MUST invalidate cache.
    std::fs::write(&state, b"{\"seq\":2}").unwrap();
    let h_json =
        compute_three_cache_hash(&stage, Some(&script), 720, 1280, 30, "4.000", false, &[])
            .unwrap();
    assert_ne!(h_mjs, h_json, "editing state.json must bust cache");

    // Editing render_three.mjs script MUST invalidate cache.
    std::fs::write(&script, b"// render_three v2").unwrap();
    let h_script =
        compute_three_cache_hash(&stage, Some(&script), 720, 1280, 30, "4.000", false, &[])
            .unwrap();
    assert_ne!(h_json, h_script, "editing render_three.mjs must bust cache");

    // Passing distinct extra flags (e.g. png=1) MUST produce a distinct cache entry.
    let h_png = compute_three_cache_hash(
        &stage,
        Some(&script),
        720,
        1280,
        30,
        "4.000",
        false,
        &[("png", "1")],
    )
    .unwrap();
    assert_ne!(h_script, h_png, "extra render flags must partition cache hash");

    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================================
// 20. Delusional-Goal Audit: Rust P0/P1 Invariant & Counterexample Lockdowns
// ============================================================================

#[test]
fn prop_three_nested_local_series_lookup_and_inspect() {
    use crate::assets::{VideoAsset, three_video_store_key};

    // Build an in-memory red 320x240 VideoAsset so we verify lookup, rendering, AND inspect without Chromium.
    let make_dummy_video = |w: u32, h: u32| -> VideoAsset {
        let mut frame = vec![0u8; (w * h * 4) as usize];
        for px in frame.chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        VideoAsset::from_frames(w, h, 30.0, false, vec![frame], std::path::PathBuf::from("dummy.mp4"))
    };

    for timeline_mode in ["local", "series"] {
        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 640, "height": 480, "fps": 30, "duration_secs": 10.0, "background": "#000000" },
            "layers": [{
                "type": "container",
                "x": 20, "y": 30, "width": 320, "height": 240,
                "timeline": timeline_mode,
                "start_sec": 1.0,
                "end_sec": 4.0,
                "children": [{
                    "type": "three",
                    "src": "stage.html",
                    "position": "absolute",
                    "x": 0, "y": 0, "width": 320, "height": 240,
                    "duration_secs": 3.0
                }]
            }]
        }))
        .unwrap();

        let child = match &scene.layers[0].kind {
            LayerKind::Container { children, .. } => &children[0],
            other => panic!("expected container, got {other:?}"),
        };
        let store_key = three_video_store_key(
            "stage.html",
            child,
            scene.canvas.duration_secs,
            Some(320.0),
            Some(240.0),
            false,
        );
        let mut assets = empty_assets();
        assets.videos.insert(store_key, make_dummy_video(320, 240));

        // Direct lookup with narrowed container local duration (3.0 vs canvas 10.0) MUST hit.
        let found = assets.get_three_video("stage.html", child, 3.0, Some(320.0), Some(240.0), false);
        assert!(
            found.is_some(),
            "timeline={timeline_mode}: AssetStore::get_three_video missed nested <three> under narrowed local duration"
        );

        // Rendering at t=2.0 MUST produce actual non-background red pixels from the nested <three>!
        let buf = render_frame_at_time(&scene, &assets, 2.0).unwrap();
        assert_eq!(
            px_at(&buf, 640, 100, 100),
            [255, 0, 0, 255],
            "timeline={timeline_mode}: nested <three> rendered blank instead of video frame"
        );

        // inspect_layout_at_time must also resolve the nested <three> with non-zero dimensions.
        let layers = inspect_layout_at_time(&scene, &assets, 2.0).unwrap();
        let three_box = layers[0]
            .children
            .iter()
            .find(|l| l.layer_type == "three")
            .unwrap_or_else(|| panic!("timeline={timeline_mode}: inspect missing nested <three> layer"));
        assert!(
            (three_box.w - 320.0).abs() < 1.0 && (three_box.h - 240.0).abs() < 1.0,
            "timeline={timeline_mode}: unexpected <three> inspect dims ({}, {})",
            three_box.w,
            three_box.h
        );
    }
}

#[test]
fn prop_evict_images_respects_stagger_and_series_timelines() {
    const SEED: u64 = 0xE71C_7001_0020;
    let mut rng = SeededRng::new(SEED);

    let dummy_img = || image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));

    for trial in 0..80 {
        let stagger = rng.range_f32(0.5, 2.0);
        let c1_start = rng.range_f32(0.0, 1.0);
        let c1_dur = rng.range_f32(1.0, 2.5);
        let c2_dur = rng.range_f32(1.0, 2.5);
        let overlap = rng.range_f32(0.0, 0.4);

        // Series timing:
        // child0: [c1_start, c1_start + c1_dur]
        // child1: [c1_start + c1_dur - overlap, c1_start + c1_dur - overlap + c2_dur]
        let c0_end = c1_start + c1_dur;
        let c1_end = (c0_end - overlap).max(0.0) + c2_dur;
        // Staggered global container child[2] starts at 2*stagger and runs for 1.5s => end = 2*stagger + 1.5
        let stag_end = 2.0 * stagger + 1.5;

        let scene: Scene = serde_json::from_value(json!({
            "canvas": { "width": 128, "height": 128, "fps": 30, "duration_secs": 30.0 },
            "layers": [
                {
                    "type": "container",
                    "timeline": "series",
                    "start_sec": 0.0,
                    "width": 128, "height": 128,
                    "children": [
                        { "type": "image", "src": "s0.png", "start_sec": c1_start, "duration_secs": c1_dur, "width": 32, "height": 32 },
                        { "type": "image", "src": "s1.png", "overlap_secs": overlap, "duration_secs": c2_dur, "width": 32, "height": 32 }
                    ]
                },
                {
                    "type": "container",
                    "timeline": "global",
                    "stagger_secs": stagger,
                    "width": 128, "height": 128,
                    "children": [
                        { "type": "rect", "width": 8, "height": 8, "color": "#FFFFFF", "end_sec": 0.5 },
                        { "type": "rect", "width": 8, "height": 8, "color": "#FFFFFF", "end_sec": 0.5 },
                        { "type": "image", "src": "stag.png", "start_sec": 0.0, "end_sec": 1.5, "width": 32, "height": 32 }
                    ]
                }
            ]
        }))
        .unwrap();

        let mut assets = empty_assets();
        assets.images.insert("s0.png".into(), dummy_img());
        assets.images.insert("s1.png".into(), dummy_img());
        assets.images.insert("stag.png".into(), dummy_img());

        // Before any image's effective end: none of them may be evicted.
        let safe_t = (c0_end.min(c1_end).min(stag_end) - 0.1).max(0.01);
        let dropped = assets.evict_images_before(&scene, safe_t);
        assert_eq!(
            dropped, 0,
            "seed={SEED:#x} trial={trial}: prematurely evicted active images at t={safe_t} (c0_end={c0_end}, c1_end={c1_end}, stag_end={stag_end})"
        );
        assert!(assets.images.contains_key("s0.png"));
        assert!(assets.images.contains_key("s1.png"));
        assert!(assets.images.contains_key("stag.png"));

        // Strictly past s1.png and stag.png ends: all 3 MUST be evicted.
        let past_all = c0_end.max(c1_end).max(stag_end) + 0.25;
        let dropped_all = assets.evict_images_before(&scene, past_all);
        assert_eq!(
            dropped_all, 3,
            "seed={SEED:#x} trial={trial}: failed to evict expired images at t={past_all}"
        );
        assert!(assets.images.is_empty());
    }
}

#[test]
fn prop_series_timeline_child_with_start_sec_renders_pixels() {
    let assets = empty_assets();
    let bg = [0u8, 0, 0, 255];

    let scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 64, "height": 64, "fps": 30, "duration_secs": 6.0, "background": "#000000" },
        "layers": [{
            "type": "container",
            "timeline": "series",
            "x": 0, "y": 0, "width": 64, "height": 64,
            "children": [
                {
                    "type": "rect",
                    "position": "absolute",
                    "x": 8, "y": 8, "width": 20, "height": 20,
                    "color": "#FF0000",
                    "start_sec": 1.0,
                    "duration_secs": 1.5
                },
                {
                    "type": "rect",
                    "position": "absolute",
                    "x": 36, "y": 36, "width": 20, "height": 20,
                    "color": "#00FF00",
                    "start_sec": 0.5,
                    "duration_secs": 1.5
                }
            ]
        }]
    }))
    .unwrap();

    // Child 0 active in [1.0, 2.5]: visible at t=1.5, hidden at t=0.2 and t=3.5.
    let buf_before = render_frame_at_time(&scene, &assets, 0.2).unwrap();
    assert_eq!(px_at(&buf_before, 64, 16, 16), bg);
    let buf_c0 = render_frame_at_time(&scene, &assets, 1.5).unwrap();
    assert_eq!(
        px_at(&buf_c0, 64, 16, 16),
        [255, 0, 0, 255],
        "TimelineMode::Series child 0 with start_sec > 0 must render inside its active series window"
    );
    // Child 1 starts at 2.5 + 0.5 = 3.0 and ends at 4.5.
    let buf_c1 = render_frame_at_time(&scene, &assets, 3.5).unwrap();
    assert_eq!(
        px_at(&buf_c1, 64, 44, 44),
        [0, 255, 0, 255],
        "TimelineMode::Series child 1 with start_sec > 0 must render inside its active series window"
    );
    assert_eq!(px_at(&buf_c1, 64, 16, 16), bg);
}

#[test]
fn prop_html_circle_r_bool_attrs_svg_scale_and_json_include_traversal() {
    use crate::compilers::json::parse_json_scene_with_base;

    // 1. HTML `<circle><animate property="r" .../></circle>` maps to AnimProperty::R & actually grows circle.
    let html_r = r##"
        <scene width="120" height="120" fps="30" duration="1.0" background="#000000">
          <circle cx="60" cy="60" r="10" color="#00FF00">
            <animate property="r" from="10" to="45" start="0" end="1.0" />
          </circle>
        </scene>
    "##;
    let scene_r = parse_html_scene(html_r).unwrap();
    assert_eq!(scene_r.layers[0].animations[0].property, AnimProperty::R);
    let assets = empty_assets();
    let b0 = render_frame_at_time(&scene_r, &assets, 0.0).unwrap();
    let b1 = render_frame_at_time(&scene_r, &assets, 1.0).unwrap();
    assert_eq!(px_at(&b0, 120, 95, 60), [0, 0, 0, 255]);
    assert_eq!(px_at(&b1, 120, 95, 60), [0, 255, 0, 255]);

    // 2. HTML boolean attrs parse `"false"` / `"0"` as false (not truthy non-empty string).
    let html_bools = r##"
        <scene width="320" height="240" fps="30" duration="2.0">
          <container x="0" y="0" width="200" height="200" clip="false">
            <video src="v.mp4" width="100" height="100" muted="false" />
            <lottie src="a.json" width="100" height="100" loop="false" />
            <rect width="40" height="40" color="#FFFFFF">
              <animate property="x" from="0" to="50" start="0" end="1" yoyo="false" />
            </rect>
          </container>
        </scene>
    "##;
    let scene_b = parse_html_scene(html_bools).unwrap();
    match &scene_b.layers[0].kind {
        LayerKind::Container { clip, children, .. } => {
            assert!(!clip, "clip=\"false\" must parse as false");
            match &children[0].kind {
                LayerKind::Video { muted, .. } => assert!(!muted, "muted=\"false\" must parse as false"),
                other => panic!("expected Video, got {other:?}"),
            }
            match &children[1].kind {
                LayerKind::Lottie { loop_animation, .. } => {
                    assert!(!loop_animation, "loop=\"false\" must parse as false");
                }
                other => panic!("expected Lottie, got {other:?}"),
            }
            assert!(!children[2].animations[0].yoyo, "yoyo=\"false\" must parse as false");
        }
        other => panic!("expected Container, got {other:?}"),
    }

    // 3. `svg.scale` validates cleanly against unknown_fields AND preserves scale when split in HTML.
    let svg_json = json!({
        "canvas": { "width": 200, "height": 200, "fps": 30, "duration_secs": 1.0 },
        "layers": [{
            "type": "svg",
            "src": "<svg viewBox=\"0 0 10 10\"><rect width=\"10\" height=\"10\"/></svg>",
            "width": 50, "height": 50, "scale": 2.0
        }]
    })
    .to_string();
    validate_no_unknown_fields(&svg_json).expect("svg.scale must be accepted by unknown_fields");

    let html_split_svg = r##"
        <scene width="200" height="200" fps="30" duration="1.0">
          <svg x="10" y="10" width="100" height="100" scale="1.75" viewBox="0 0 100 100">
            <rect width="20" height="20" fill="#FF0000">
              <animate property="opacity" from="0" to="1" start="0" end="1" />
            </rect>
            <circle cx="50" cy="50" r="10" fill="#00FF00">
              <animate property="opacity" from="0" to="1" start="0" end="1" />
            </circle>
          </svg>
        </scene>
    "##;
    let split_scene = parse_html_scene(html_split_svg).unwrap();
    assert_eq!(split_scene.layers.len(), 2, "animated inline <svg> should split into 2 layers");
    for ch in &split_scene.layers {
        match &ch.kind {
            LayerKind::Svg { scale, .. } => {
                assert!((scale - 1.75).abs() < 1e-5, "split SVG layer lost scale: {scale}");
            }
            other => panic!("expected split Svg layer, got {other:?}"),
        }
    }

    // 4. JSON `include` rejects traversal (`..`) and absolute system paths.
    let traversal_json = json!({
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0 },
        "layers": [{ "type": "include", "src": "../Cargo.toml" }]
    })
    .to_string();
    assert!(
        parse_json_scene_with_base(
            &traversal_json,
            Some(Path::new("examples")),
            Path::new("examples/scene.json")
        )
        .is_err(),
        "JSON include must reject ../ path traversal"
    );
    let abs_json = json!({
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 1.0 },
        "layers": [{ "type": "include", "src": "/etc/passwd" }]
    })
    .to_string();
    assert!(
        parse_json_scene_with_base(
            &abs_json,
            Some(Path::new("examples")),
            Path::new("examples/scene.json")
        )
        .is_err(),
        "JSON include must reject absolute path escape"
    );
}

#[test]
fn prop_cache_isolation_radial_gradient_blur_scale_and_font_fingerprint() {
    clear_render_caches();
    let assets = empty_assets();

    // 1. Text raster cache MUST distinguish radial gradient center (cx, cy).
    let make_grad_text = |cx: f32| -> Scene {
        serde_json::from_value(json!({
            "canvas": { "width": 200, "height": 80, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "text",
                "x": 10, "y": 10,
                "content": "MMMMMM",
                "font_size": 48,
                "color": "#FFFFFF",
                "gradient": {
                    "type": "radial",
                    "cx": cx, "cy": 0.5, "r": 0.35,
                    "stops": [
                        { "offset": 0.0, "color": "#FF0000" },
                        { "offset": 1.0, "color": "#0000FF" }
                    ]
                }
            }]
        }))
        .unwrap()
    };
    let g_left = render_frame_at_time(&make_grad_text(0.05), &assets, 0.0).unwrap();
    let g_right = render_frame_at_time(&make_grad_text(0.95), &assets, 0.0).unwrap();
    assert_ne!(
        g_left, g_right,
        "text raster cache collided across distinct radial gradient cx values"
    );

    // 2. GLOBAL_BLUR_CACHE MUST distinguish scale_x / scale_y on the same static layer.
    let make_blur_rect = |sx: f32| -> Scene {
        serde_json::from_value(json!({
            "canvas": { "width": 160, "height": 120, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
            "layers": [{
                "type": "rect",
                "x": 40, "y": 40, "width": 30, "height": 30,
                "color": "#FFFFFF",
                "blur": 6.0,
                "scale_x": sx
            }]
        }))
        .unwrap()
    };
    let b_s1 = render_frame_at_time(&make_blur_rect(1.0), &assets, 0.0).unwrap();
    let b_s2 = render_frame_at_time(&make_blur_rect(2.5), &assets, 0.0).unwrap();
    assert_ne!(
        b_s1, b_s2,
        "GLOBAL_BLUR_CACHE collided across distinct scale_x values"
    );

    // 3. Equal-length AssetStore.fonts with different bytes must not panic or collide on cache clear.
    let mut a_font_1 = empty_assets();
    a_font_1.fonts.push(b"not-a-real-ttf-A".to_vec());
    let mut a_font_2 = empty_assets();
    a_font_2.fonts.push(b"not-a-real-ttf-B".to_vec());
    let txt_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 96, "height": 48, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [{ "type": "text", "x": 8, "y": 8, "content": "Hi", "font_size": 24, "color": "#FFFFFF" }]
    }))
    .unwrap();
    assert!(render_frame_at_time(&txt_scene, &a_font_1, 0.0).is_ok());
    assert!(render_frame_at_time(&txt_scene, &a_font_2, 0.0).is_ok());
}

#[test]
fn prop_unsorted_animations_and_text_animator_pivot_transform() {
    const SEED: u64 = 0xA014_5047_0024;
    let mut rng = SeededRng::new(SEED);

    // 1. Order-invariance of eval_property & eval_color_property for disjoint animations.
    for trial in 0..150 {
        let mut num_anims: Vec<Animation> = (0..4)
            .map(|i| {
                let start = (i as f32) * 1.5;
                let end = start + 1.0;
                let from = rng.range_f32(-100.0, 100.0);
                let to = rng.range_f32(-100.0, 100.0);
                serde_json::from_value(json!({
                    "property": "x",
                    "from": from, "to": to,
                    "start_sec": start, "end_sec": end,
                    "easing": "linear"
                }))
                .unwrap()
            })
            .collect();
        let sorted_num = num_anims.clone();
        // Fisher-Yates shuffle
        for i in (1..num_anims.len()).rev() {
            let j = rng.range_usize(0, i + 1);
            num_anims.swap(i, j);
        }

        let mut col_anims: Vec<Animation> = (0..3)
            .map(|i| {
                let start = (i as f32) * 2.0;
                let end = start + 1.2;
                let from = rng.hex6();
                let to = rng.hex6();
                serde_json::from_value(json!({
                    "property": "color",
                    "from": from, "to": to,
                    "start_sec": start, "end_sec": end
                }))
                .unwrap()
            })
            .collect();
        let sorted_col = col_anims.clone();
        for i in (1..col_anims.len()).rev() {
            let j = rng.range_usize(0, i + 1);
            col_anims.swap(i, j);
        }

        for sample in 0..10 {
            let t = rng.range_f32(-0.5, 7.0);
            let v_sorted = eval_property(&sorted_num, AnimProperty::X, 42.0, t);
            let v_shuf = eval_property(&num_anims, AnimProperty::X, 42.0, t);
            assert!(
                (v_sorted - v_shuf).abs() < 1e-4,
                "seed={SEED:#x} trial={trial} sample={sample} t={t}: unsorted eval_property diverged ({v_shuf} vs {v_sorted})"
            );
            let c_sorted = eval_color_property(&sorted_col, AnimProperty::Color, t, Some("#112233"));
            let c_shuf = eval_color_property(&col_anims, AnimProperty::Color, t, Some("#112233"));
            assert_eq!(
                c_sorted, c_shuf,
                "seed={SEED:#x} trial={trial} sample={sample} t={t}: unsorted eval_color_property diverged"
            );
        }
    }

    // 2. text_animator with x=200, scale_x=2.0, pivot_x=0.5 must stay centered around x=200 (not shifted off-screen).
    let assets = empty_assets();
    let bg = [0u8, 0, 0, 255];
    let anim_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 400, "height": 160, "fps": 30, "duration_secs": 1.0, "background": "#000000" },
        "layers": [{
            "type": "text",
            "x": 200, "y": 60,
            "anchor": "center",
            "content": "ABC",
            "font_size": 36,
            "color": "#FFFFFF",
            "scale_x": 2.0,
            "pivot_x": 0.5,
            "pivot_y": 0.5,
            "text_animator": {
                "mode": "char",
                "start_sec": 0.0,
                "stagger_secs": 0.0,
                "duration_secs": 0.01,
                "opacity_from": 1.0,
                "scale_from": 1.0
            }
        }]
    }))
    .unwrap();
    let buf = render_frame_at_time(&anim_scene, &assets, 0.5).unwrap();
    let (x0, _, x1, _, cnt) = non_bg_bbox(&buf, 400, 160, bg)
        .expect("text_animator with scale_x=2.0 at x=200 must render visible pixels");
    let center_x = (x0 + x1) as f32 * 0.5;
    assert!(
        cnt > 200 && (center_x - 200.0).abs() < 45.0,
        "text_animator glyph center drifted far from x=200: bbox=[{x0}..{x1}], center={center_x}, cnt={cnt}"
    );
}

#[test]
fn prop_utf8_safe_hex_warp_nan_and_self_closing_svg_lint() {
    use crate::source_map::scan_tags;

    let assets = empty_assets();

    // 1. Non-ASCII hex color on relight + shorthand #FFF must never panic.
    let res = std::panic::catch_unwind(|| {
        let mut a = empty_assets();
        a.images.insert(
            "px.png".into(),
            image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 180, 160, 255])),
        );
        for bad_col in ["🔴🔴🔴", "#€€", "#FFF", "#f0a", ""] {
            let scene: Scene = serde_json::from_value(json!({
                "canvas": { "width": 32, "height": 32, "fps": 30, "duration_secs": 1.0 },
                "layers": [{
                    "type": "image",
                    "src": "px.png",
                    "x": 0, "y": 0, "width": 16, "height": 16,
                    "relight": {
                        "light_x": 0.5, "light_y": 0.5, "light_z": 0.5,
                        "intensity": 1.0,
                        "color": bad_col
                    }
                }]
            }))
            .unwrap();
            render_frame_at_time(&scene, &a, 0.0).unwrap();
        }
    });
    assert!(res.is_ok(), "relight hex color parser panicked on non-ASCII or shorthand hex");

    // 2. wave_warp with NaN / 0 / negative amplitude/wavelength never panics.
    let mut scene_w: Scene = serde_json::from_value(json!({
        "canvas": { "width": 32, "height": 32, "fps": 30, "duration_secs": 1.0 },
        "layers": [{
            "type": "rect",
            "x": 4, "y": 4, "width": 20, "height": 20,
            "color": "#FFFFFF",
            "wave_warp": { "amplitude": 0.0, "wavelength": 0.0, "speed": 1.0 }
        }]
    }))
    .unwrap();
    if let Some(ref mut ww) = scene_w.layers[0].wave_warp {
        ww.amplitude = f32::NAN;
        ww.wavelength = f32::NAN;
    }
    assert!(render_frame_at_time(&scene_w, &assets, 0.5).is_ok());

    // 3. Self-closing `<svg src="logo.svg"/>` does NOT poison HTML lint for subsequent layers.
    let html_sc = r##"
        <scene width="400" height="400" fps="30" duration="1.0">
          <svg src="logo.svg" width="80" height="80" />
          <rect x="10" y="10" width="80" height="80" border_width="8" color="#FFFFFF" />
        </scene>
    "##;
    let tags = scan_tags(html_sc);
    let svg_tag = tags.iter().find(|t| t.name == "svg").expect("svg tag scanned");
    assert!(svg_tag.self_closing, "<svg .../> must be marked self_closing=true");
    let issues = lint_html_source(html_sc);
    assert!(
        issues.iter().any(|i| i.message.contains("border_width")),
        "self-closing <svg/> poisoned HTML source linter; border_width was missed: {issues:?}"
    );
}

#[test]
fn prop_text_align_needs_max_width_exhaustive_180_matrix() {
    let anchors = [
        ("top_left", AnchorSpec::TopLeft),
        ("top_center", AnchorSpec::TopCenter),
        ("top_right", AnchorSpec::TopRight),
        ("center_left", AnchorSpec::CenterLeft),
        ("center", AnchorSpec::Center),
        ("center_right", AnchorSpec::CenterRight),
        ("bottom_left", AnchorSpec::BottomLeft),
        ("bottom_center", AnchorSpec::BottomCenter),
        ("bottom_right", AnchorSpec::BottomRight),
    ];
    let aligns = [
        ("left", crate::schema::TextAlignSpec::Left),
        ("center", crate::schema::TextAlignSpec::Center),
        ("right", crate::schema::TextAlignSpec::Right),
        ("start", crate::schema::TextAlignSpec::Start),
        ("end", crate::schema::TextAlignSpec::End),
    ];

    let mut checked = 0usize;
    for &(anchor_str, anchor_enum) in &anchors {
        for &(align_str, align_enum) in &aligns {
            for has_max_width in [false, true] {
                for in_container in [false, true] {
                    let mut text_obj = json!({
                        "type": "text",
                        "x": 200, "y": 200,
                        "content": "Matrix",
                        "font_size": 32,
                        "color": "#FFFFFF",
                        "anchor": anchor_str,
                        "text_align": align_str
                    });
                    if has_max_width {
                        text_obj["max_width"] = json!(300.0);
                    }
                    let layers = if in_container {
                        json!([{
                            "type": "container",
                            "x": 0, "y": 0, "width": 600, "height": 400,
                            "children": [text_obj]
                        }])
                    } else {
                        json!([text_obj])
                    };
                    let scene: Scene = serde_json::from_value(json!({
                        "canvas": { "width": 800, "height": 600, "fps": 30, "duration_secs": 1.0 },
                        "layers": layers
                    }))
                    .unwrap();

                    let has_warn = collect_lint_warnings_structured(&scene)
                        .iter()
                        .any(|w| w.code == "TEXT_ALIGN_NEEDS_MAX_WIDTH");

                    let expected = !in_container
                        && !has_max_width
                        && match align_enum {
                            crate::schema::TextAlignSpec::Center => !matches!(
                                anchor_enum,
                                AnchorSpec::TopCenter | AnchorSpec::Center | AnchorSpec::BottomCenter
                            ),
                            crate::schema::TextAlignSpec::Right | crate::schema::TextAlignSpec::End => {
                                !matches!(
                                    anchor_enum,
                                    AnchorSpec::TopRight
                                        | AnchorSpec::CenterRight
                                        | AnchorSpec::BottomRight
                                )
                            }
                            crate::schema::TextAlignSpec::Left
                            | crate::schema::TextAlignSpec::Start => false,
                        };
                    assert_eq!(
                        has_warn, expected,
                        "matrix mismatch: anchor={anchor_str} align={align_str} max_width={has_max_width} in_container={in_container}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 180);
}

#[test]
fn prop_temporal_dedup_guards_stagger_series_and_expr() {
    // 1. Staggered container with static children MUST NOT deduplicate frames across stagger offsets.
    let stag_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 4.0 },
        "layers": [{
            "type": "container",
            "stagger_secs": 1.0,
            "width": 100, "height": 100,
            "children": [
                { "type": "rect", "x": 0, "y": 0, "width": 20, "height": 20, "color": "#FF0000" },
                { "type": "rect", "x": 30, "y": 0, "width": 20, "height": 20, "color": "#00FF00" }
            ]
        }]
    }))
    .unwrap();
    let s0 = compute_frame_temporal_signature(&stag_scene, 0.2, 0);
    let s1 = compute_frame_temporal_signature(&stag_scene, 1.5, 0);
    assert!(
        s0.is_none() || s1.is_none() || s0 != s1,
        "stagger_secs container falsely produced identical temporal dedup signature across stagger boundary"
    );

    // 2. Series container MUST NOT deduplicate across child handoffs.
    let series_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 4.0 },
        "layers": [{
            "type": "container",
            "timeline": "series",
            "width": 100, "height": 100,
            "children": [
                { "type": "rect", "x": 0, "y": 0, "width": 20, "height": 20, "color": "#FF0000", "duration_secs": 1.0 },
                { "type": "rect", "x": 30, "y": 0, "width": 20, "height": 20, "color": "#00FF00", "duration_secs": 1.0 }
            ]
        }]
    }))
    .unwrap();
    let r0 = compute_frame_temporal_signature(&series_scene, 0.5, 0);
    let r1 = compute_frame_temporal_signature(&series_scene, 1.5, 0);
    assert!(
        r0.is_none() || r1.is_none() || r0 != r1,
        "series container falsely produced identical temporal dedup signature across shots"
    );

    // 3. Layer with `expr` animation MUST bail out (`None`) instead of collapsing frames.
    let expr_scene: Scene = serde_json::from_value(json!({
        "canvas": { "width": 100, "height": 100, "fps": 30, "duration_secs": 2.0 },
        "layers": [{
            "type": "rect",
            "x": 10, "y": 10, "width": 20, "height": 20, "color": "#FFFFFF",
            "animations": [{
                "property": "x",
                "from": 10.0, "to": 10.0,
                "start_sec": 0.0, "end_sec": 2.0,
                "expr": "10 + sin(t * 6.28) * 30"
            }]
        }]
    }))
    .unwrap();
    assert!(
        compute_frame_temporal_signature(&expr_scene, 0.5, 0).is_none(),
        "expr animation must bail out of temporal frame deduplication"
    );
}

// ============================================================================
// 21. Rustren AI Interface v1: Base64, MCP Rollback, Strict Schema, JSON Patch
// ============================================================================

fn decode_base64_for_test(s: &str) -> Vec<u8> {
    let val = |b: u8| -> u8 {
        match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("invalid base64 char: {}", b as char),
        }
    };
    assert_eq!(s.len() % 4, 0, "base64 length must be a multiple of 4");
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let a = val(chunk[0]) as u32;
        let b = val(chunk[1]) as u32;
        let c = if chunk[2] == b'=' { 0 } else { val(chunk[2]) as u32 };
        let d = if chunk[3] == b'=' { 0 } else { val(chunk[3]) as u32 };
        let n = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((n >> 16) & 0xFF) as u8);
        if chunk[2] != b'=' {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if chunk[3] != b'=' {
            out.push((n & 0xFF) as u8);
        }
    }
    out
}

#[test]
fn prop_mcp_base64_rfc4648_roundtrip_and_padding() {
    use crate::mcp::encode_base64;

    const SEED: u64 = 0xBA5E_6400_0021;
    let mut rng = SeededRng::new(SEED);

    // Exact RFC 4648 test vectors
    assert_eq!(encode_base64(b""), "");
    assert_eq!(encode_base64(b"f"), "Zg==");
    assert_eq!(encode_base64(b"fo"), "Zm8=");
    assert_eq!(encode_base64(b"foo"), "Zm9v");
    assert_eq!(encode_base64(b"foob"), "Zm9vYg==");
    assert_eq!(encode_base64(b"fooba"), "Zm9vYmE=");
    assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");

    for trial in 0..200 {
        let len = if trial < 16 { trial } else { rng.range_usize(1, 512) };
        let mut raw = Vec::with_capacity(len);
        for _ in 0..len {
            raw.push(rng.range_u8(0, 255));
        }
        let encoded = encode_base64(&raw);
        assert_eq!(encoded.len(), len.div_ceil(3) * 4);
        let decoded = decode_base64_for_test(&encoded);
        assert_eq!(decoded, raw, "seed={SEED:#x} trial={trial} len={len}: base64 roundtrip mismatch");
    }
}

#[test]
fn prop_mcp_transactional_rollback_120_adversarial_mutations() {
    use crate::mcp::handle_mcp_request;

    const SEED: u64 = 0x5AFE_74A0_0021;
    let mut rng = SeededRng::new(SEED);
    let dir = std::env::temp_dir().join(format!("rustren_prop_rollback_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scene_path = dir.join("scene.json");
    let html_path = dir.join("readonly.html");

    let golden = r##"{
  "canvas": { "width": 640, "height": 360, "fps": 30, "duration_secs": 3.0, "background": "#0B1020" },
  "layers": [
    {
      "name": "hero",
      "type": "rect",
      "x": 40,
      "y": 40,
      "width": 120,
      "height": 80,
      "color": "#38BDF8",
      "animations": [
        { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0 }
      ]
    }
  ]
}
"##;
    std::fs::write(&scene_path, golden).unwrap();
    let golden_html = "<scene width=\"320\" height=\"180\"><rect width=\"10\" height=\"10\" color=\"#FFF\"/></scene>";
    std::fs::write(&html_path, golden_html).unwrap();

    for trial in 0..120 {
        let bogus_field = format!("typo_field_{}", rng.next_u32());
        let (tool, args) = match trial % 10 {
            0 => (
                "add_layer",
                json!({ "layer": { "type": "rect", "x": 0, "y": 0, "width": 10, "height": 10, bogus_field: 1 } }),
            ),
            1 => ("add_layer", json!({ "layer": { "type": "nonexistent_kind", "x": 0, "y": 0 } })),
            2 => ("remove_layer", json!({ "index": rng.range_u32(1, 50) })),
            3 => ("update_layer", json!({ "name": "hero", "patch": { bogus_field: "bad" } })),
            4 => (
                "add_animation",
                json!({ "index": 0, "animation": { "property": "opacity", "from": 0.0, "to": 1.0, "start_sec": 0.0, "end_sec": 1.0, bogus_field: 7 } }),
            ),
            5 => (
                "update_animation",
                json!({ "index": 0, "animation_index": rng.range_u32(1, 10), "patch": { "end_sec": 2.0 } }),
            ),
            6 => ("reorder_layers", json!({ "order": [0, 0] })),
            7 => (
                "update_canvas",
                json!({ "patch": if trial % 20 == 7 { json!({ "width": 0 }) } else { json!({ "duration_secs": -1.5 }) } }),
            ),
            8 => (
                "patch_scene",
                json!({
                    "operations": [
                        { "op": "replace", "path": "/canvas/fps", "value": 60 },
                        { "op": "replace", "path": "/layers/0/color", "value": "#FF0000" },
                        { "op": "test", "path": "/canvas/fps", "value": 24 }
                    ]
                }),
            ),
            _ => (
                "patch_scene",
                json!({
                    "operations": [
                        { "op": "replace", "path": "/layers/0/x", "value": 99 },
                        { "op": "add", "path": format!("/layers/0/{bogus_field}"), "value": true }
                    ]
                }),
            ),
        };

        let req = json!({
            "jsonrpc": "2.0", "id": trial, "method": "tools/call",
            "params": { "name": tool, "arguments": args }
        });
        let resp = handle_mcp_request(&req, &scene_path).unwrap();
        assert!(
            resp.get("error").is_some(),
            "seed={SEED:#x} trial={trial} tool={tool}: expected validation rejection, got {resp}"
        );
        // INVARIANT: original scene file on disk MUST remain 100% byte-for-byte intact!
        let on_disk = std::fs::read_to_string(&scene_path).unwrap();
        assert_eq!(
            on_disk, golden,
            "seed={SEED:#x} trial={trial} tool={tool}: disk scene corrupted after failed mutation!"
        );
    }

    // Mutating an HTML scene via MCP MUST fail cleanly without modifying the HTML file.
    let html_resp = handle_mcp_request(
        &json!({
            "jsonrpc": "2.0", "id": 999, "method": "tools/call",
            "params": { "name": "update_canvas", "arguments": { "patch": { "fps": 24 } } }
        }),
        &html_path,
    )
    .unwrap();
    assert!(html_resp.get("error").is_some());
    assert_eq!(std::fs::read_to_string(&html_path).unwrap(), golden_html);

    // Zero leftover `.rustren-tmp-*` files in directory!
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".rustren-tmp"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files found: {leftovers:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prop_mcp_strict_schema_and_layer_type_parity() {
    use crate::mcp::tool_definitions;

    let tools = tool_definitions();
    let arr = tools.as_array().unwrap();
    assert_eq!(arr.len(), 20);

    let schema: Value = serde_json::from_str(include_str!("../schema.json")).unwrap();
    let expected_layer_types: HashSet<&str> = schema["$defs"]["Layer"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["$ref"].as_str())
        .filter_map(|r| r.strip_prefix("#/$defs/"))
        .filter(|def| *def != "IncludeLayer")
        .filter_map(|def| schema["$defs"][def]["properties"]["type"]["const"].as_str())
        .collect();

    for tool in arr {
        let name = tool["name"].as_str().unwrap();
        let input_schema = &tool["inputSchema"];
        assert_eq!(input_schema["type"], "object", "tool {name} inputSchema must be object");
        assert_eq!(
            input_schema["additionalProperties"], false,
            "tool {name} must forbid unknown top-level arguments"
        );
        if matches!(
            name,
            "get_layer_details" | "remove_layer" | "update_layer" | "add_animation" | "update_animation"
        ) {
            assert!(
                input_schema.get("anyOf").and_then(|v| v.as_array()).is_some(),
                "tool {name} must declare anyOf(index, name)"
            );
        }
        if name == "add_layer" {
            let mcp_types: HashSet<&str> = input_schema["properties"]["layer"]["properties"]["type"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            assert!(
                expected_layer_types.is_subset(&mcp_types),
                "MCP add_layer enum missing schema layer types: {:?}",
                expected_layer_types.difference(&mcp_types).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn prop_json_patch_rfc6902_randomized_roundtrip_renders_cleanly() {
    use crate::actions::{ActionRequest, JsonPatchOp, apply_action_to_json};

    const SEED: u64 = 0x6902_7A7C_0021;
    let mut rng = SeededRng::new(SEED);
    let assets = empty_assets();

    let mut root = json!({
        "canvas": { "width": 128, "height": 128, "fps": 24, "duration_secs": 2.0, "background": "#000000" },
        "layers": [
            { "name": "a", "type": "rect", "x": 10, "y": 10, "width": 40, "height": 40, "color": "#FF0000" }
        ]
    });

    for trial in 0..40 {
        let color = rng.hex6();
        let nx = rng.range_u32(0, 80);
        let ops = vec![
            JsonPatchOp::Test { path: "/layers/0/name".into(), value: json!("a") },
            JsonPatchOp::Replace { path: "/layers/0/x".into(), value: json!(nx) },
            JsonPatchOp::Replace { path: "/layers/0/color".into(), value: json!(color) },
            JsonPatchOp::Copy { from: "/layers/0".into(), path: "/layers/-".into() },
            JsonPatchOp::Replace { path: "/layers/1/name".into(), value: json!(format!("copy_{trial}")) },
            JsonPatchOp::Move { from: "/layers/1".into(), path: "/layers/0".into() },
            JsonPatchOp::Remove { path: "/layers/0".into() },
        ];
        let outcome = apply_action_to_json(&root, ActionRequest::PatchScene { operations: ops })
            .unwrap_or_else(|e| panic!("seed={SEED:#x} trial={trial}: valid RFC 6902 patch failed: {e:#}"));
        assert!(outcome.mutated);
        assert_eq!(outcome.scene.layers.len(), 1);
        let buf = render_frame_at_time(&outcome.scene, &assets, 0.0).unwrap();
        assert_eq!(buf.len(), 128 * 128 * 4);
        root = serde_json::from_str(outcome.pretty_json.as_deref().unwrap()).unwrap();
    }
}
