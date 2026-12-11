use super::*;

#[test]
fn test_parse_simple_html() {
    let html = r##"
    <scene width="1920" height="1080" fps="60" duration="10.0" background="#101010">
        <rect x="100" y="200" width="400" height="300" color="#FF0000" radius="16">
            <animate property="opacity" from="0" to="1" start="0" end="1.5" easing="ease_out" />
        </rect>
        <text x="150" y="250" font-size="32" color="#FFFFFF">Hello HTML Video</text>
    </scene>
    "##;

    let scene = parse_html_scene(html).unwrap();
    assert_eq!(scene.canvas.width, 1920);
    assert_eq!(scene.canvas.height, 1080);
    assert_eq!(scene.canvas.fps, 60);
    assert_eq!(scene.canvas.duration_secs, 10.0);
    assert_eq!(scene.canvas.background, "#101010");
    assert_eq!(scene.layers.len(), 2);

    match &scene.layers[0].kind {
        LayerKind::Rect {
            width,
            color,
            radius,
            ..
        } => {
            assert_eq!(*width, 400.0);
            assert_eq!(color, "#FF0000");
            assert_eq!(*radius, 16.0);
        }
        _ => panic!("Expected Rect layer"),
    }

    assert_eq!(scene.layers[0].animations.len(), 1);
    assert_eq!(
        scene.layers[0].animations[0].property,
        AnimProperty::Opacity
    );

    match &scene.layers[1].kind {
        LayerKind::Text {
            content,
            font_size,
            color,
            ..
        } => {
            assert_eq!(content, "Hello HTML Video");
            assert_eq!(*font_size, 32.0);
            assert_eq!(color, "#FFFFFF");
        }
        _ => panic!("Expected Text layer"),
    }
}

#[test]
fn test_substitute_variables_and_defaults() {
    let mut vars = HashMap::new();
    vars.insert("title".to_string(), "Rustren".to_string());
    let tpl = "Hello {{title}}! Color: {{color|#FF0000}}, Missing: {{other}}";
    let out = substitute_variables(tpl, &vars);
    assert_eq!(out, "Hello Rustren! Color: #FF0000, Missing: {{other}}");
}

#[test]
fn test_html_include_component_with_variables() {
    let dir = std::env::temp_dir().join("rustren_test_include");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let card_html = r##"
    <component>
        <rect x="0" y="0" width="300" height="200" color="{{bg|#111111}}"></rect>
        <text x="20" y="40" font-size="24" color="#FFFFFF">{{label|Default}}</text>
    </component>
    "##;
    std::fs::write(dir.join("card.html"), card_html).unwrap();

    let main_html = r##"
    <scene width="1280" height="720" fps="30" duration="3.0">
        <include src="card.html" bg="#238636" label="Card A" />
        <include src="card.html" label="Card B" />
    </scene>
    "##;
    let main_path = dir.join("main.html");
    std::fs::write(&main_path, main_html).unwrap();

    let compiler = HtmlCompiler;
    let compiled = compiler.compile(&main_path).unwrap();
    let scene = compiled.as_static();
    assert_eq!(scene.layers.len(), 4);

    match &scene.layers[0].kind {
        LayerKind::Rect { color, .. } => assert_eq!(color, "#238636"),
        _ => panic!("Expected Rect"),
    }
    match &scene.layers[1].kind {
        LayerKind::Text { content, .. } => assert_eq!(content, "Card A"),
        _ => panic!("Expected Text"),
    }
    match &scene.layers[2].kind {
        LayerKind::Rect { color, .. } => assert_eq!(color, "#111111"), // default fallback
        _ => panic!("Expected Rect"),
    }
    match &scene.layers[3].kind {
        LayerKind::Text { content, .. } => assert_eq!(content, "Card B"),
        _ => panic!("Expected Text"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_self_closing_container_and_scoped_animations() {
    let html = r##"
    <scene width="800" height="600" fps="30" duration="3.0" background="#000000">
        <container id="stage" x="10" y="10" width="500" height="200">
            <container id="dot" width="24" height="24" background="#FF0000" />
            <container id="inner" width="100" height="40">
                <animate property="width" from="0" to="90" start="0.0" end="1.0" />
                <text font-size="20" color="#FFFFFF">Badge</text>
            </container>
        </container>
        <animate target="dot" property="opacity" from="1" to="0.2" start="0.5" end="1.0" />
    </scene>
    "##;

    let scene = parse_html_scene(html).unwrap();
    assert_eq!(scene.layers.len(), 1);
    let LayerKind::Container { children, .. } = &scene.layers[0].kind else {
        panic!("Expected stage container");
    };
    assert!(
        scene.layers[0].animations.is_empty(),
        "Parent stage container must not inherit nested child <animate> tags"
    );
    assert_eq!(
        children.len(),
        2,
        "Self-closing <container /> must not swallow siblings"
    );
    assert_eq!(
        children[0].animations.len(),
        1,
        "Targeted root <animate> should attach to dot"
    );
    assert_eq!(children[1].animations.len(), 1);
}

#[test]
fn test_2d_box_spacing_border_shadow_and_flex_wrap() {
    let html = r##"
    <scene width="800" height="600" fps="30" duration="2.0" background="#000000">
        <container x="40" y="40" width="400" direction="row" flex-wrap="wrap" padding="4 10" gap="12 8" border="2px solid #ff0000" shadow="0 4 12 rgba(0, 0, 0, 0.5)">
            <rect width="120" height="40" margin-top="10" margin-left="6" color="#ffffff" />
        </container>
    </scene>
    "##;

    let scene = parse_html_scene(html).unwrap();
    let container = &scene.layers[0];
    let sh = container.shadow.as_ref().expect("shadow parsed");
    assert_eq!(sh.offset_x, 0.0);
    assert_eq!(sh.offset_y, 4.0);
    assert_eq!(sh.blur, 12.0);
    assert_eq!(sh.color, "rgba(0, 0, 0, 0.5)");

    let LayerKind::Container {
        layout,
        border_color,
        border_width,
        children,
        ..
    } = &container.kind
    else {
        panic!("Expected container");
    };
    assert_eq!(border_color.as_deref(), Some("#ff0000"));
    assert_eq!(*border_width, 2.0);
    assert!(layout.flex_wrap);
    assert_eq!(layout.padding_trbl(), (4.0, 10.0, 4.0, 10.0));
    assert_eq!(layout.gaps(), (8.0, 12.0));
    assert_eq!(children[0].margin_trbl(), (10.0, 0.0, 0.0, 6.0));
}

#[test]
fn test_inline_rich_text_spans_and_svg_path_split() {
    let html = r##"
    <scene width="800" height="600" fps="30" duration="3.0" background="#000000">
        <text x="20" y="20" font-size="24" color="#ffffff">Hello <span color="#00ff00" font-weight="700">World</span>!</text>
        <svg x="0" y="0" width="800" height="600" viewBox="0 0 800 600" fill="none">
            <path d="M 10 10 L 100 100" stroke="#ffffff" stroke-width="2" />
            <path id="conn1" d="M 100 100 L 300 100" stroke="#ffb020" stroke-width="5" opacity="0.0">
                <animate property="opacity" from="0.0" to="1.0" start="0.5" end="1.2" />
            </path>
        </svg>
    </scene>
    "##;

    let scene = parse_html_scene(html).unwrap();
    assert_eq!(
        scene.layers.len(),
        3,
        "Text + static SVG + animated SVG path"
    );

    let LayerKind::Text { spans, .. } = &scene.layers[0].kind else {
        panic!("Expected Text");
    };
    assert_eq!(spans.len(), 3);
    assert_eq!(spans[0].text, "Hello ");
    assert_eq!(spans[1].text, "World");
    assert_eq!(spans[1].color.as_deref(), Some("#00ff00"));
    assert_eq!(spans[1].font_weight, Some(FontWeightSpec::Bold));
    assert_eq!(spans[2].text, "!");

    let LayerKind::Svg {
        src: static_src, ..
    } = &scene.layers[1].kind
    else {
        panic!("Expected static Svg");
    };
    assert!(static_src.contains("M 10 10 L 100 100"));

    let anim_layer = &scene.layers[2];
    assert_eq!(anim_layer.name.as_deref(), Some("conn1"));
    assert_eq!(anim_layer.animations.len(), 1);
    let LayerKind::Svg {
        src: anim_src,
        opacity,
        ..
    } = &anim_layer.kind
    else {
        panic!("Expected animated Svg");
    };
    assert_eq!(*opacity, 0.0);
    assert!(anim_src.contains("M 100 100 L 300 100"));
    assert!(!anim_src.contains("opacity=\"0.0\""));
}

#[test]
fn test_html_lottie_progress_color_overrides_and_monolithic_svg_lint() {
    let html = r##"
        <scene width="1280" height="720" fps="30" duration="3">
          <lottie src="hero.json" progress="0.25" color-overrides='{"accent":"#38BDF8","#f00":"#00FF00"}'>
            <animate prop="progress" from="0.0" to="1.0" start="0.0" end="2.0" />
          </lottie>
          <svg width="1280" height="720">
            <rect x="0" y="0" width="1280" height="2" fill="#334155" />
            <rect x="0" y="718" width="1280" height="2" fill="#334155" />
          </svg>
        </scene>
    "##;
    let scene = parse_html_scene(html).unwrap();
    let LayerKind::Lottie {
        progress,
        color_overrides,
        ..
    } = &scene.layers[0].kind
    else {
        panic!("Expected Lottie layer");
    };
    assert_eq!(*progress, Some(0.25));
    let map = color_overrides.as_ref().expect("color_overrides parsed");
    assert_eq!(map.get("accent").map(String::as_str), Some("#38BDF8"));
    assert_eq!(map.get("#f00").map(String::as_str), Some("#00FF00"));
    assert_eq!(
        scene.layers[0].animations[0].property,
        AnimProperty::Progress
    );

    // Simple 2-rect 1280x720 background SVG must NOT trigger static_monolithic_svg
    let warnings = crate::lint::collect_lint_warnings_structured(&scene);
    assert!(!warnings.iter().any(|w| w.code == "static_monolithic_svg"));

    // Complex 42-shape monolithic static SVG MUST trigger static_monolithic_svg with fix_for
    let many_paths: String = (0..42)
        .map(|i| format!("<path d=\"M {i} 0 L {i} 10\" />"))
        .collect();
    let mono_html = format!(
        "<scene width=\"1280\" height=\"720\" fps=\"30\" duration=\"3\"><svg width=\"400\" height=\"400\">{many_paths}</svg></scene>"
    );
    let mono_scene = parse_html_scene(&mono_html).unwrap();
    let warnings2 = crate::lint::collect_lint_warnings_structured(&mono_scene);
    let mono_w = warnings2
        .iter()
        .find(|w| w.code == "static_monolithic_svg")
        .expect("Expected static_monolithic_svg warning");
    assert!(mono_w.fix.is_some());

    // <rect color="radial-gradient(...)"> must parse gradient just like <circle>
    let rect_grad_html = r##"
        <scene width="640" height="360" fps="30" duration="1">
          <rect x="10" y="20" width="100" height="100" color="radial-gradient(circle at 30% 30%, #FFFFFF, #38BDF8)" />
        </scene>
    "##;
    let rg_scene = parse_html_scene(rect_grad_html).unwrap();
    let LayerKind::Rect { gradient, .. } = &rg_scene.layers[0].kind else {
        panic!("Expected Rect layer");
    };
    let g = gradient
        .as_ref()
        .expect("Expected parsed radial gradient on rect");
    assert_eq!(g.kind, GradientTypeSpec::Radial);
    assert_eq!(g.cx, Some(0.3));
    assert_eq!(g.cy, Some(0.3));
}

#[test]
fn test_orphan_path_rejected_and_svg_path_allowed() {
    // 1. Direct child of <scene> -> error
    let orphan_scene = r##"
        <scene width="1280" height="720" fps="30" duration="2">
          <path d="M 0 0 L 100 100" stroke="#FFFFFF" />
        </scene>
    "##;
    let err1 = parse_html_scene(orphan_scene).unwrap_err().to_string();
    assert!(
        err1.contains("<path>") && err1.contains("<svg"),
        "unexpected err: {err1}"
    );

    // 2. Nested inside orphan <g> (outside <svg>) -> error
    let orphan_g = r##"
        <scene width="1280" height="720" fps="30" duration="2">
          <g><path d="M 0 0 L 100 100" stroke="#FFFFFF" /></g>
        </scene>
    "##;
    let err2 = parse_html_scene(orphan_g).unwrap_err().to_string();
    assert!(
        err2.contains("<path>") && err2.contains("<svg"),
        "unexpected err: {err2}"
    );

    // 3. Valid <svg><path .../></svg> -> ok
    let valid_direct = r##"
        <scene width="1280" height="720" fps="30" duration="2">
          <svg width="200" height="200" viewBox="0 0 200 200">
            <path d="M 0 0 L 100 100" stroke="#FFFFFF" />
          </svg>
        </scene>
    "##;
    assert!(parse_html_scene(valid_direct).is_ok());

    // 4. Valid <svg><g><path .../></g></svg> -> ok
    let valid_grouped = r##"
        <scene width="1280" height="720" fps="30" duration="2">
          <svg width="200" height="200" viewBox="0 0 200 200">
            <g><path d="M 0 0 L 100 100" stroke="#FFFFFF" /></g>
          </svg>
        </scene>
    "##;
    assert!(parse_html_scene(valid_grouped).is_ok());
}

#[test]
fn test_inline_style_css_fallback_and_px_stripping() {
    let html = r##"
        <scene width="1080" height="1920" fps="30" duration="4">
          <div style="left: 80px; top: 120px; width: 900px; height: 420px; background-color: #111827; border-radius: 24px; display: flex; flex-direction: column; gap: 16px; padding: 32px; opacity: 0.9">
            <p style="font-size: 48px; font-weight: bold; color: #F8FAFC; max-width: 820px">Hello CSS</p>
          </div>
        </scene>
    "##;
    let scene = parse_html_scene(html).expect("inline style HTML should parse");
    assert_eq!(scene.layers.len(), 1);
    match &scene.layers[0].kind {
        LayerKind::Container {
            x,
            y,
            width,
            height,
            background,
            radius,
            layout,
            opacity,
            children,
            ..
        } => {
            assert_eq!(*x, 80.0);
            assert_eq!(*y, 120.0);
            assert_eq!(*width, Some(900.0));
            assert_eq!(*height, Some(420.0));
            assert_eq!(background.as_deref(), Some("#111827"));
            assert_eq!(*radius, 24.0);
            assert!((*opacity - 0.9).abs() < 1e-4);
            assert!(matches!(layout.direction, FlexDirectionSpec::Column));
            assert_eq!(layout.gap, 16.0);
            assert_eq!(layout.padding, 32.0);
            assert_eq!(children.len(), 1);
            match &children[0].kind {
                LayerKind::Text {
                    content,
                    font_size,
                    font_weight,
                    color,
                    max_width,
                    ..
                } => {
                    assert_eq!(content, "Hello CSS");
                    assert_eq!(*font_size, 48.0);
                    assert_eq!(*font_weight, FontWeightSpec::Bold);
                    assert_eq!(color, "#F8FAFC");
                    assert_eq!(*max_width, Some(820.0));
                }
                other => panic!("expected Text child, got {other:?}"),
            }
        }
        other => panic!("expected Container, got {other:?}"),
    }
}
