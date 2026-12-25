use super::*;

impl Scene {
    pub fn apply_profile(&mut self, profile_name: &str) -> anyhow::Result<()> {
        let Some(p) = self.profiles.get(profile_name) else {
            anyhow::bail!(
                "Profile '{}' not found in scene.profiles. Available: {:?}",
                profile_name,
                self.profiles.keys().collect::<Vec<_>>()
            );
        };
        if let Some(w) = p.width {
            self.canvas.width = w;
        }
        if let Some(h) = p.height {
            self.canvas.height = h;
        }
        if let Some(fps) = p.fps {
            self.canvas.fps = fps;
        }
        if let Some(d) = p.duration_secs {
            self.canvas.duration_secs = d;
        }
        if let Some(bg) = &p.background {
            self.canvas.background = bg.clone();
        }
        Ok(())
    }

    /// Scale the scene uniformly to a fast draft preview resolution (bounding the shorter
    /// side to `max_short_side`, nearest even >= 64) and cap FPS to `1..=max_fps` while
    /// keeping `duration_secs`, audio timing, and normalized fields (`pivot_x`/`pivot_y`) intact.
    pub fn apply_draft_preview(&mut self, max_short_side: u32, max_fps: u32) {
        self.canvas.fps = self.canvas.fps.clamp(1, max_fps.max(1));
        for layer in &mut self.layers {
            strip_grain(layer);
            apply_draft_scene3d(layer);
        }

        let (w, h) = (self.canvas.width, self.canvas.height);
        let short_side = w.min(h);
        if short_side <= max_short_side || max_short_side == 0 {
            return;
        }

        let scale = max_short_side as f32 / short_side as f32;
        let nearest_even = |v: f32| -> u32 { (((v / 2.0).round() as u32) * 2).max(64) };
        let (out_w, out_h) = (
            nearest_even(w as f32 * scale),
            nearest_even(h as f32 * scale),
        );
        self.canvas.width = out_w;
        self.canvas.height = out_h;

        let eff_scale = ((out_w as f32 / w as f32) + (out_h as f32 / h as f32)) * 0.5;
        if let Some(world) = &mut self.world {
            world.x *= eff_scale;
            world.y *= eff_scale;
            scale_animations_spatial(&mut world.animations, eff_scale);
        }
        for layer in &mut self.layers {
            scale_layer_spatial(layer, eff_scale);
        }
    }
}

fn apply_draft_scene3d(layer: &mut Layer) {
    match &mut layer.kind {
        LayerKind::Vector2d { draft, .. } => {
            *draft = true;
        }
        LayerKind::Scene3d {
            spp,
            taa_frames,
            csm_cascades,
            rt_render_scale,
            strict,
            ..
        } => {
            *spp = 1;
            *taa_frames = 1;
            *csm_cascades = Some(1);
            *rt_render_scale = Some(0.5);
            *strict = false;
        }
        LayerKind::Container { children, .. } => {
            for child in children {
                apply_draft_scene3d(child);
            }
        }
        _ => {}
    }
}

fn strip_grain(layer: &mut Layer) {
    layer.grain = 0.0;
    if let Some(matte) = layer.matte_layer.as_mut() {
        strip_grain(matte);
    }
    if let LayerKind::Container { children, .. } = &mut layer.kind {
        children.iter_mut().for_each(strip_grain);
    }
}

fn scale_opt(v: &mut Option<f32>, s: f32) {
    if let Some(x) = v {
        *x *= s;
    }
}

fn scale_anim_value(val: &mut AnimValue, s: f32) {
    if let AnimValue::Number(n) = val {
        *n *= s;
    }
}

fn scale_animations_spatial(anims: &mut [Animation], s: f32) {
    for a in anims {
        if !matches!(
            a.property,
            AnimProperty::X
                | AnimProperty::Y
                | AnimProperty::Cx
                | AnimProperty::Cy
                | AnimProperty::R
                | AnimProperty::Width
                | AnimProperty::Height
                | AnimProperty::Radius
                | AnimProperty::Perspective
                | AnimProperty::StrokeDashoffset
        ) {
            continue;
        }
        scale_anim_value(&mut a.from, s);
        scale_anim_value(&mut a.to, s);
        for kf in &mut a.keyframes {
            scale_anim_value(&mut kf.value, s);
        }
        if let Some(expr) = &mut a.expr {
            *expr = format!("({}) * {:.6}", expr, s);
        }
    }
}

fn scale_layer_spatial(layer: &mut Layer, s: f32) {
    // Do NOT scale normalized `pivot_x`/`pivot_y` ([0.0..1.0]).
    layer.blur *= s;
    layer.perspective *= s;
    for m in [
        &mut layer.margin,
        &mut layer.margin_top,
        &mut layer.margin_right,
        &mut layer.margin_bottom,
        &mut layer.margin_left,
    ] {
        scale_opt(m, s);
    }
    if let Some(sh) = &mut layer.shadow {
        sh.offset_x *= s;
        sh.offset_y *= s;
        sh.blur *= s;
    }
    if let Some(ww) = &mut layer.wave_warp {
        ww.amplitude *= s;
        ww.wavelength *= s;
    }
    if let Some(uv) = &mut layer.uv_warp {
        uv.amplitude_x *= s;
        uv.amplitude_y *= s;
        uv.wavelength *= s;
    }
    if let Some(matte) = &mut layer.matte_layer {
        scale_layer_spatial(matte, s);
    }
    scale_animations_spatial(&mut layer.animations, s);

    match &mut layer.kind {
        LayerKind::Rect {
            x,
            y,
            width,
            height,
            radius,
            border_width,
            stroke_dashoffset,
            ..
        } => {
            for v in [x, y, width, height, radius, border_width] {
                *v *= s;
            }
            scale_opt(stroke_dashoffset, s);
        }
        LayerKind::Text {
            x,
            y,
            font_size,
            line_height,
            letter_spacing,
            max_width,
            outline,
            spans,
            text_animator,
            ..
        } => {
            let orig_font_size = *font_size;
            for v in [x, y, font_size, letter_spacing] {
                *v *= s;
            }
            if let Some(lh) = line_height.as_mut()
                && *lh > 5.0
            {
                let scaled_lh = *lh * s;
                *lh = if scaled_lh > 5.0 || orig_font_size <= 0.0 {
                    scaled_lh
                } else {
                    *lh / orig_font_size
                };
            }
            scale_opt(max_width, s);
            if let Some(ol) = outline {
                ol.width *= s;
            }
            for sp in spans {
                scale_opt(&mut sp.font_size, s);
            }
            if let Some(ta) = text_animator {
                ta.x_offset *= s;
                ta.y_offset *= s;
            }
        }
        LayerKind::Image {
            x,
            y,
            width,
            height,
            scale,
            ..
        }
        | LayerKind::Video {
            x,
            y,
            width,
            height,
            scale,
            ..
        } => {
            *x *= s;
            *y *= s;
            if width.is_none() && height.is_none() {
                *scale *= s;
            } else {
                scale_opt(width, s);
                scale_opt(height, s);
            }
        }
        LayerKind::Svg {
            x,
            y,
            width,
            height,
            stroke_dashoffset,
            stroke_dasharray,
            ..
        } => {
            *x *= s;
            *y *= s;
            if width.is_none() && height.is_none() {
                layer.scale_x *= s;
                layer.scale_y *= s;
            } else {
                scale_opt(width, s);
                scale_opt(height, s);
            }
            scale_opt(stroke_dashoffset, s);
            if let Some(da) = stroke_dasharray {
                for v in da {
                    *v *= s;
                }
            }
        }
        LayerKind::Lottie {
            x,
            y,
            width,
            height,
            ..
        } => {
            *x *= s;
            *y *= s;
            if width.is_none() && height.is_none() {
                // Renderer defaults omitted Lottie width/height to 200.0 logical px
                *width = Some(200.0 * s);
                *height = Some(200.0 * s);
            } else {
                scale_opt(width, s);
                scale_opt(height, s);
            }
        }
        LayerKind::Caption {
            x,
            y,
            font_size,
            padding,
            radius,
            outline,
            max_width,
            ..
        } => {
            for v in [x, y, font_size, padding, radius] {
                *v *= s;
            }
            if let Some(o) = outline {
                o.width *= s;
            }
            scale_opt(max_width, s);
        }
        LayerKind::Container {
            x,
            y,
            width,
            height,
            layout,
            border_width,
            radius,
            clip_feather,
            children,
            ..
        } => {
            for v in [
                x,
                y,
                border_width,
                radius,
                clip_feather,
                &mut layout.gap,
                &mut layout.padding,
            ] {
                *v *= s;
            }
            for o in [
                width,
                height,
                &mut layout.row_gap,
                &mut layout.column_gap,
                &mut layout.padding_top,
                &mut layout.padding_right,
                &mut layout.padding_bottom,
                &mut layout.padding_left,
            ] {
                scale_opt(o, s);
            }
            for child in children {
                scale_layer_spatial(child, s);
            }
        }
        LayerKind::Scene3d {
            x,
            y,
            width,
            height,
            ..
        }
        | LayerKind::Vector2d {
            x,
            y,
            width,
            height,
            ..
        } => {
            for v in [x, y, width, height] {
                *v *= s;
            }
        }
        LayerKind::Web {
            x,
            y,
            width,
            height,
            draft_viewport,
            ..
        } => {
            if draft_viewport.is_none() && *width > 0.0 && *height > 0.0 {
                *draft_viewport = Some((
                    width.round().max(1.0) as u32,
                    height.round().max(1.0) as u32,
                ));
            }
            for v in [x, y, width, height] {
                *v *= s;
            }
        }
    }
}

#[cfg(test)]
mod draft_preview_tests {
    use super::*;

    fn mk_scene(w: u32, h: u32, fps: u32) -> Scene {
        serde_json::from_str(&format!(
            r#"{{"canvas": {{"width": {w}, "height": {h}, "fps": {fps}, "duration_secs": 3.0}}, "layers": []}}"#
        ))
        .unwrap()
    }

    #[test]
    fn test_apply_draft_preview_forces_scene3d_draft_quality() {
        let mut sc: Scene = serde_json::from_str(
            r#"{
            "canvas": { "width": 1920, "height": 1080, "fps": 24, "duration_secs": 1.0 },
            "layers": [{
                "type": "scene3d", "width": 1920, "height": 1080, "src": "model.glb",
                "spp": 4, "taa_frames": 4, "csm_cascades": 3, "rt_render_scale": 1.0, "strict": true
            }]
        }"#,
        )
        .unwrap();
        sc.apply_draft_preview(480, 12);
        match &sc.layers[0].kind {
            LayerKind::Scene3d {
                spp,
                taa_frames,
                csm_cascades,
                rt_render_scale,
                strict,
                ..
            } => {
                assert_eq!(*spp, 1);
                assert_eq!(*taa_frames, 1);
                assert_eq!(*csm_cascades, Some(1));
                assert_eq!(*rt_render_scale, Some(0.5));
                assert!(!*strict);
            }
            _ => panic!("expected scene3d layer"),
        }
    }

    #[test]
    fn test_apply_draft_preview_preserves_web_viewport() {
        let mut sc: Scene = serde_json::from_str(
            r#"{
            "canvas": { "width": 1280, "height": 720, "fps": 24, "duration_secs": 2.0 },
            "layers": [{
                "type": "web", "x": 576, "y": 160, "width": 640, "height": 400, "src": "card.html"
            }]
        }"#,
        )
        .unwrap();
        sc.apply_draft_preview(480, 12);
        match &sc.layers[0].kind {
            LayerKind::Web {
                width,
                height,
                draft_viewport,
                ..
            } => {
                assert_eq!(*draft_viewport, Some((640, 400)));
                assert!((*width - 427.0).abs() < 1.5, "got {width}");
                assert!((*height - 266.67).abs() < 1.5, "got {height}");
            }
            _ => panic!("expected web layer"),
        }
    }

    #[test]
    fn test_apply_draft_preview_marks_vector2d_half_raster_draft() {
        let mut sc: Scene = serde_json::from_str(
            r##"{
            "canvas": { "width": 1920, "height": 1080, "fps": 24, "duration_secs": 1.0 },
            "layers": [{
                "type": "vector2d", "x": 100, "y": 50, "width": 800, "height": 400,
                "script": "artboard(w=800,h=400); r = rect(100,50,at=(10,10)) | fill('#fff');"
            }]
        }"##,
        )
        .unwrap();
        sc.apply_draft_preview(480, 12);
        match &sc.layers[0].kind {
            LayerKind::Vector2d {
                x,
                y,
                width,
                height,
                draft,
                ..
            } => {
                assert!(*draft);
                assert!(*width < 400.0 && *height < 200.0 && *x > 0.0 && *y > 0.0);
                assert!((*width / 800.0 - *height / 400.0).abs() < 1e-4);
            }
            _ => panic!("expected vector2d layer"),
        }
    }

    #[test]
    fn test_apply_draft_preview_dimension_and_fps_boundaries() {
        let cases = [
            (1920, 1080, 30, 854, 480, 12),
            (1080, 1920, 60, 480, 854, 12),
            (1080, 1080, 24, 480, 480, 12),
            (320, 240, 30, 320, 240, 12),
            (32, 32, 10, 32, 32, 10),
            (321, 241, 0, 321, 241, 1),
        ];
        for (w, h, fps, ew, eh, efps) in cases {
            let mut sc = mk_scene(w, h, fps);
            sc.apply_draft_preview(480, 12);
            assert_eq!(
                (sc.canvas.width, sc.canvas.height, sc.canvas.fps),
                (ew, eh, efps)
            );
            assert!((sc.canvas.duration_secs - 3.0).abs() < 1e-5);
        }
    }

    #[test]
    fn test_apply_draft_preview_preserves_pivot_and_scales_spatial_fields_and_expr() {
        let mut sc: Scene = serde_json::from_str(r##"{
            "canvas": { "width": 1920, "height": 1080, "fps": 30, "duration_secs": 2.0 },
            "layers": [{
                "type": "container",
                "x": 100, "y": 200, "width": 800, "height": 400,
                "pivot_x": 0.5, "pivot_y": 0.5,
                "blur": 9.0,
                "matte_layer": {
                    "type": "rect", "x": 90, "y": 90, "width": 180, "height": 180, "color": "#FFFFFF"
                },
                "animations": [
                    { "property": "x", "from": 0, "to": 180, "start_sec": 0, "end_sec": 1, "expr": "100 + t * 50" },
                    { "property": "rotation", "from": 0, "to": 90, "start_sec": 0, "end_sec": 1 }
                ],
                "children": [
                    { "type": "lottie", "src": "rig.json", "x": 90, "y": 90 }
                ]
            }]
        }"##).unwrap();

        sc.apply_draft_preview(480, 12);
        let c = &sc.layers[0];
        assert!((c.pivot_x - 0.5).abs() < 1e-5);
        assert!((c.pivot_y - 0.5).abs() < 1e-5);
        assert!(c.blur < 4.5 && c.blur > 3.5);
        let matte = c.matte_layer.as_ref().unwrap();
        if let LayerKind::Rect { width, .. } = matte.kind {
            assert!(width < 85.0 && width > 75.0);
        } else {
            panic!("expected matte rect");
        }
        assert!(
            c.animations[0]
                .expr
                .as_deref()
                .unwrap()
                .contains("(100 + t * 50) * ")
        );
        assert_eq!(c.animations[1].to, AnimValue::Number(90.0));
        if let LayerKind::Container { children, .. } = &c.kind {
            if let LayerKind::Lottie { width, height, .. } = &children[0].kind {
                assert!(width.unwrap() < 95.0 && width.unwrap() > 85.0);
                assert!(height.unwrap() < 95.0 && height.unwrap() > 85.0);
            } else {
                panic!("expected lottie child");
            }
        }
    }
}
