use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Scene {
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    pub canvas: Canvas,
    #[serde(default)]
    pub world: Option<WorldCameraSpec>,
    #[serde(default)]
    pub profiles: std::collections::HashMap<String, CompositionProfile>,
    #[serde(default)]
    pub fonts: Vec<String>,
    #[serde(default)]
    pub audio: Vec<AudioTrack>,
    #[serde(default)]
    pub audio_mastering: Option<AudioMasteringSpec>,
    pub layers: Vec<Layer>,
}

/// Native FFmpeg audio mastering targets applied to the final mixed audio stream.
#[derive(Debug, Clone, Deserialize)]
pub struct AudioMasteringSpec {
    /// Integrated loudness target in LUFS (e.g. -14.0 for YouTube/TikTok, -16.0 for podcasts)
    #[serde(default = "default_loudnorm_lufs")]
    pub loudnorm_lufs: f32,
    /// True peak ceiling in dBTP (default -1.5)
    #[serde(default = "default_true_peak_db")]
    pub true_peak_db: f32,
    /// Loudness range target in LU (default 11.0)
    #[serde(default = "default_lra")]
    pub lra: f32,
}

fn default_loudnorm_lufs() -> f32 {
    -14.0
}

fn default_true_peak_db() -> f32 {
    -1.5
}

fn default_lra() -> f32 {
    11.0
}

fn default_duck_db() -> f32 {
    -10.0
}

fn default_duck_attack_ms() -> f32 {
    25.0
}

fn default_duck_release_ms() -> f32 {
    250.0
}

/// Film grain rendering mode:
/// - `film` (default): coarse 2x2 grain held as one static plate (organic 16mm look, no per-frame entropy, much smaller MP4)
/// - `fine`: 1x1 per-pixel noise at 30fps (highest detail, very high H.264 bitrate; avoid on >30s videos)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrainMode {
    Fine,
    #[default]
    Film,
}

/// Coordinate space for a layer: `screen` (default, v1.1 behavior, unaffected by 2.5D camera)
/// or `world` (opt-in v1.2 2.5D diorama plane).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerSpace {
    #[default]
    Screen,
    World,
}

/// Semantic depth slots for 2.5D diorama planes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepthSlot {
    Backdrop,
    Far,
    Mid,
    Subject,
    Foreground,
}

impl DepthSlot {
    pub fn default_z(self) -> f32 {
        match self {
            DepthSlot::Backdrop => -1.0,
            DepthSlot::Far => -0.5,
            DepthSlot::Mid => 0.0,
            DepthSlot::Subject => 0.25,
            DepthSlot::Foreground => 0.65,
        }
    }
}

/// High-level 2.5D camera motion presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraPreset {
    PushIn,
    PullOut,
    TruckLeft,
    TruckRight,
    WhipLeft,
    WhipRight,
    RackFocus,
    PunchCut,
}

/// Opt-in 2.5D scalar virtual camera (`schema_version: "1.2"`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct WorldCameraSpec {
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub z: f32,
    #[serde(default)]
    pub roll: f32,
    #[serde(default)]
    pub focus_z: Option<f32>,
    #[serde(default = "default_dof_strength")]
    pub dof_strength: f32,
    #[serde(default)]
    pub motion_blur: f32,
    #[serde(default)]
    pub preset: Option<CameraPreset>,
    #[serde(default)]
    pub animations: Vec<Animation>,
}

fn default_dof_strength() -> f32 {
    1.2
}

/// Rigidity-masked procedural UV warp (`schema_version: "1.2"`).
#[derive(Debug, Clone, Deserialize)]
pub struct UvWarpSpec {
    #[serde(default)]
    pub mask_src: Option<String>,
    #[serde(default = "default_uv_amp")]
    pub amplitude_x: f32,
    #[serde(default)]
    pub amplitude_y: f32,
    #[serde(default = "default_uv_freq")]
    pub freq: f32,
    #[serde(default = "default_uv_wavelength")]
    pub wavelength: f32,
    #[serde(default)]
    pub phase: f32,
    #[serde(default = "default_scale")]
    pub speed: f32,
}

fn default_uv_amp() -> f32 {
    6.0
}
fn default_uv_freq() -> f32 {
    0.5
}
fn default_uv_wavelength() -> f32 {
    120.0
}

/// 2D point light for half-res normal/emission relighting (`schema_version: "1.2"`).
#[derive(Debug, Clone, Deserialize)]
pub struct Light2DSpec {
    #[serde(default = "default_pivot")]
    pub x: f32,
    #[serde(default = "default_pivot")]
    pub y: f32,
    #[serde(default = "default_light_z")]
    pub z: f32,
    #[serde(default = "default_light_color")]
    pub color: String,
    #[serde(default = "default_light_intensity")]
    pub intensity: f32,
    #[serde(default = "default_light_radius")]
    pub radius: f32,
    #[serde(default)]
    pub flicker_amp: f32,
    #[serde(default)]
    pub flicker_freq: f32,
}

fn default_light_z() -> f32 {
    0.35
}
fn default_light_color() -> String {
    "#ffddaa".to_string()
}
fn default_light_intensity() -> f32 {
    1.2
}
fn default_light_radius() -> f32 {
    0.65
}

/// Half-res 2D normal & emission relighting pass (`schema_version: "1.2"`).
#[derive(Debug, Clone, Deserialize)]
pub struct RelightSpec {
    #[serde(default)]
    pub normal_src: Option<String>,
    #[serde(default)]
    pub emission_src: Option<String>,
    #[serde(default = "default_ambient")]
    pub ambient: f32,
    #[serde(default)]
    pub lights: Vec<Light2DSpec>,
}

fn default_ambient() -> f32 {
    0.25
}

fn default_schema_version() -> String {
    "1.0".to_string()
}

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
        let max_fps = max_fps.max(1);
        self.canvas.fps = self.canvas.fps.clamp(1, max_fps);

        // Draft previews are for judging motion and timing, so drop grain
        // entirely: it is texture only, and per-pixel noise dominates the
        // bitrate of a fast test render.
        for layer in &mut self.layers {
            strip_grain(layer);
        }

        let w = self.canvas.width;
        let h = self.canvas.height;
        let short_side = w.min(h);
        if short_side <= max_short_side || max_short_side == 0 {
            return;
        }

        let scale = max_short_side as f32 / short_side as f32;
        let nearest_even = |v: f32| -> u32 { (((v / 2.0).round() as u32) * 2).max(64) };
        let out_w = nearest_even(w as f32 * scale);
        let out_h = nearest_even(h as f32 * scale);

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

fn strip_grain(layer: &mut Layer) {
    layer.grain = 0.0;
    if let Some(matte) = layer.matte_layer.as_mut() {
        strip_grain(matte);
    }
    if let LayerKind::Container { children, .. } = &mut layer.kind {
        for child in children {
            strip_grain(child);
        }
    }
}

fn scale_anim_value(val: &mut AnimValue, s: f32) {
    if let AnimValue::Number(n) = val {
        *n *= s;
    }
}

fn scale_animations_spatial(anims: &mut [Animation], s: f32) {
    for a in anims {
        let is_spatial = matches!(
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
        );
        if !is_spatial {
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
    if let Some(v) = &mut layer.margin {
        *v *= s;
    }
    if let Some(v) = &mut layer.margin_top {
        *v *= s;
    }
    if let Some(v) = &mut layer.margin_right {
        *v *= s;
    }
    if let Some(v) = &mut layer.margin_bottom {
        *v *= s;
    }
    if let Some(v) = &mut layer.margin_left {
        *v *= s;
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
            *x *= s;
            *y *= s;
            *width *= s;
            *height *= s;
            *radius *= s;
            *border_width *= s;
            if let Some(sd) = stroke_dashoffset {
                *sd *= s;
            }
        }
        LayerKind::Circle {
            cx,
            cy,
            r,
            border_width,
            stroke_dashoffset,
            ..
        } => {
            *cx *= s;
            *cy *= s;
            *r *= s;
            *border_width *= s;
            if let Some(sd) = stroke_dashoffset {
                *sd *= s;
            }
        }
        LayerKind::Text {
            x,
            y,
            font_size,
            letter_spacing,
            max_width,
            outline,
            spans,
            text_animator,
            ..
        } => {
            *x *= s;
            *y *= s;
            *font_size *= s;
            *letter_spacing *= s;
            if let Some(mw) = max_width {
                *mw *= s;
            }
            if let Some(ol) = outline {
                ol.width *= s;
            }
            for sp in spans {
                if let Some(fs) = &mut sp.font_size {
                    *fs *= s;
                }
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
                if let Some(w) = width {
                    *w *= s;
                }
                if let Some(h) = height {
                    *h *= s;
                }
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
                if let Some(w) = width {
                    *w *= s;
                }
                if let Some(h) = height {
                    *h *= s;
                }
            }
            if let Some(sd) = stroke_dashoffset {
                *sd *= s;
            }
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
                if let Some(w) = width {
                    *w *= s;
                }
                if let Some(h) = height {
                    *h *= s;
                }
            }
        }
        LayerKind::Waveform {
            x,
            y,
            width,
            height,
            bar_gap,
            ..
        } => {
            *x *= s;
            *y *= s;
            *width *= s;
            *height *= s;
            *bar_gap *= s;
        }
        LayerKind::Particles {
            x,
            y,
            width,
            height,
            size,
            gravity,
            speed,
            ..
        } => {
            *x *= s;
            *y *= s;
            *width *= s;
            *height *= s;
            *size *= s;
            *gravity *= s;
            *speed *= s;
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
            *x *= s;
            *y *= s;
            *font_size *= s;
            *padding *= s;
            *radius *= s;
            if let Some(o) = outline {
                o.width *= s;
            }
            if let Some(mw) = max_width {
                *mw *= s;
            }
        }
        LayerKind::Path {
            x,
            y,
            points,
            morph_keyframes,
            border_width,
            ..
        } => {
            *x *= s;
            *y *= s;
            for pt in points.iter_mut() {
                pt[0] *= s;
                pt[1] *= s;
            }
            for kf in morph_keyframes.iter_mut() {
                for pt in kf.points.iter_mut() {
                    pt[0] *= s;
                    pt[1] *= s;
                }
            }
            *border_width *= s;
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
            *x *= s;
            *y *= s;
            if let Some(w) = width {
                *w *= s;
            }
            if let Some(h) = height {
                *h *= s;
            }
            *border_width *= s;
            *radius *= s;
            *clip_feather *= s;
            layout.gap *= s;
            if let Some(v) = &mut layout.row_gap {
                *v *= s;
            }
            if let Some(v) = &mut layout.column_gap {
                *v *= s;
            }
            layout.padding *= s;
            if let Some(v) = &mut layout.padding_top {
                *v *= s;
            }
            if let Some(v) = &mut layout.padding_right {
                *v *= s;
            }
            if let Some(v) = &mut layout.padding_bottom {
                *v *= s;
            }
            if let Some(v) = &mut layout.padding_left {
                *v *= s;
            }
            for child in children {
                scale_layer_spatial(child, s);
            }
        }
        #[cfg(feature = "exp-3d")]
        LayerKind::Mesh3d {
            x,
            y,
            width,
            height,
            ..
        } => {
            *x *= s;
            *y *= s;
            *width *= s;
            *height *= s;
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CompositionProfile {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub duration_secs: Option<f32>,
    pub background: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_secs: f32,
    #[serde(default = "default_bg")]
    pub background: String,
}

fn default_bg() -> String {
    "#000000".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct AudioTrack {
    #[serde(default)]
    pub id: Option<String>,
    pub src: String,
    #[serde(default)]
    pub start_sec: f32,
    #[serde(default = "default_opacity")]
    pub volume: f32,
    #[serde(default)]
    pub trim_start_sec: Option<f32>,
    #[serde(default)]
    pub trim_end_sec: Option<f32>,
    #[serde(default = "default_scale")]
    pub playback_rate: f32,
    #[serde(default)]
    pub fade_in_secs: f32,
    #[serde(default)]
    pub fade_out_secs: f32,
    /// Optional `id` of another track that sidechain-ducks this track when active
    #[serde(default)]
    pub duck_by: Option<String>,
    /// Target ducking attenuation in dB (negative, default -10.0)
    #[serde(default = "default_duck_db")]
    pub duck_db: f32,
    /// Sidechain attack time in milliseconds (default 25.0)
    #[serde(default = "default_duck_attack_ms")]
    pub duck_attack_ms: f32,
    /// Sidechain release time in milliseconds (default 250.0)
    #[serde(default = "default_duck_release_ms")]
    pub duck_release_ms: f32,
    #[serde(default)]
    pub animations: Vec<Animation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Layer {
    #[serde(default)]
    pub name: Option<String>,
    /// Optional `name` of another root layer in the same space whose transform (position, rotation, scale) this layer inherits.
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub start_sec: f32,
    pub end_sec: Option<f32>,
    #[serde(default)]
    pub duration_secs: Option<f32>,
    #[serde(default)]
    pub overlap_secs: f32,
    #[serde(default)]
    pub position: PositionSpec,
    #[serde(default)]
    pub flex_grow: Option<f32>,
    #[serde(default)]
    pub margin: Option<f32>,
    #[serde(default)]
    pub margin_top: Option<f32>,
    #[serde(default)]
    pub margin_right: Option<f32>,
    #[serde(default)]
    pub margin_bottom: Option<f32>,
    #[serde(default)]
    pub margin_left: Option<f32>,
    #[serde(default)]
    pub blend_mode: BlendModeSpec,
    #[serde(default)]
    pub blur: f32,
    #[serde(default)]
    pub motion_blur: f32,
    #[serde(default)]
    pub shadow: Option<ShadowSpec>,
    #[serde(default)]
    pub anchor: AnchorSpec,
    #[serde(default = "default_scale")]
    pub scale_x: f32,
    #[serde(default = "default_scale")]
    pub scale_y: f32,
    #[serde(default = "default_pivot")]
    pub pivot_x: f32,
    #[serde(default = "default_pivot")]
    pub pivot_y: f32,
    #[serde(default)]
    pub skew_x: f32,
    #[serde(default)]
    pub skew_y: f32,
    #[serde(default)]
    pub rotate_x: f32,
    #[serde(default)]
    pub rotate_y: f32,
    #[serde(default)]
    pub perspective: f32,
    #[serde(default = "default_true")]
    pub backface_visible: bool,
    #[serde(default, alias = "z")]
    pub z_index: f32,
    #[serde(default)]
    pub grain: f32,
    #[serde(default)]
    pub grain_mode: GrainMode,
    #[serde(default)]
    pub vignette: f32,
    #[serde(default)]
    pub halftone: f32,
    #[serde(default)]
    pub wave_warp: Option<WaveWarpSpec>,
    #[serde(default)]
    pub track_matte: TrackMatteMode,
    #[serde(default)]
    pub matte_layer: Option<Box<Layer>>,
    #[serde(default)]
    pub space: LayerSpace,
    #[serde(default)]
    pub depth_slot: Option<DepthSlot>,
    #[serde(default)]
    pub depth_z: Option<f32>,
    #[serde(default)]
    pub uv_warp: Option<UvWarpSpec>,
    #[serde(default)]
    pub relight: Option<RelightSpec>,
    #[serde(default)]
    pub echo: Option<EchoSpec>,
    #[serde(flatten)]
    pub kind: LayerKind,
    #[serde(default)]
    pub animations: Vec<Animation>,
}

impl Layer {
    /// Effective normalized depth for 2.5D world-space planes.
    pub fn effective_depth_z(&self) -> f32 {
        self.depth_z
            .or_else(|| self.depth_slot.map(|s| s.default_z()))
            .unwrap_or(0.0)
    }
}

impl Layer {
    /// Return effective `(top, right, bottom, left)` margins with side overrides falling back to `margin`.
    pub fn margin_trbl(&self) -> (f32, f32, f32, f32) {
        let base = self.margin.unwrap_or(0.0);
        (
            self.margin_top.unwrap_or(base),
            self.margin_right.unwrap_or(base),
            self.margin_bottom.unwrap_or(base),
            self.margin_left.unwrap_or(base),
        )
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrackMatteMode {
    #[default]
    None,
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaveAxisSpec {
    #[default]
    X,
    Y,
    StretchX,
    StretchY,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct WaveWarpSpec {
    pub amplitude: f32,
    pub wavelength: f32,
    #[serde(default)]
    pub speed: f32,
    #[serde(default)]
    pub phase: f32,
    #[serde(default)]
    pub axis: WaveAxisSpec,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EchoSpec {
    #[serde(default = "default_echo_count")]
    pub count: u32,
    #[serde(default = "default_echo_step")]
    pub step_sec: f32,
    #[serde(default = "default_echo_decay")]
    pub decay: f32,
    #[serde(default)]
    pub tint_colors: Vec<String>,
}

fn default_echo_count() -> u32 {
    5
}
fn default_echo_step() -> f32 {
    0.03
}
fn default_echo_decay() -> f32 {
    0.65
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TimelineMode {
    #[default]
    Global,
    #[serde(alias = "parallel")]
    Local,
    Series,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BlendModeSpec {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ShadowSpec {
    #[serde(default = "default_shadow_color")]
    pub color: String,
    #[serde(default)]
    pub offset_x: f32,
    #[serde(default)]
    pub offset_y: f32,
    #[serde(default)]
    pub blur: f32,
}

fn default_shadow_color() -> String {
    "#00000080".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct TextSpan {
    pub text: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub font_weight: Option<FontWeightSpec>,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub font_size: Option<f32>,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FitSpec {
    #[default]
    Fill,
    Cover,
    Contain,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PathKeyframe {
    pub time: f32,
    pub points: Vec<[f32; 2]>,
    #[serde(default)]
    pub easing: Easing,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaptionWord {
    pub text: String,
    pub start_sec: f32,
    pub end_sec: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaptionCue {
    pub start_sec: f32,
    pub end_sec: f32,
    pub text: String,
    #[serde(default)]
    pub words: Vec<CaptionWord>,
}

fn default_caption_preset() -> String {
    "pill".to_string()
}

fn default_caption_weight() -> FontWeightSpec {
    FontWeightSpec::Bold
}

fn default_caption_align() -> TextAlignSpec {
    TextAlignSpec::Center
}

fn default_caption_highlight() -> String {
    "#FACC15".to_string()
}

fn default_caption_bg() -> Option<String> {
    Some("#000000B3".to_string())
}

fn default_caption_padding() -> f32 {
    16.0
}

fn default_caption_radius() -> f32 {
    14.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct TextOutlineSpec {
    #[serde(default = "default_text_outline_color")]
    pub color: String,
    #[serde(default = "default_text_outline_width")]
    pub width: f32,
}

fn default_text_outline_color() -> String {
    "#000000".to_string()
}

fn default_text_outline_width() -> f32 {
    2.0
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextAnimatorModeSpec {
    #[default]
    Char,
    Word,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TextAnimatorSpec {
    #[serde(default)]
    pub mode: TextAnimatorModeSpec,
    #[serde(default)]
    pub start_sec: f32,
    #[serde(default = "default_text_animator_stagger")]
    pub stagger_secs: f32,
    #[serde(default = "default_text_animator_duration")]
    pub duration_secs: f32,
    #[serde(default)]
    pub y_offset: f32,
    #[serde(default)]
    pub x_offset: f32,
    #[serde(default = "default_opacity")]
    pub opacity_from: f32,
    #[serde(default = "default_scale")]
    pub scale_from: f32,
    #[serde(default)]
    pub easing: Easing,
}

fn default_text_animator_stagger() -> f32 {
    0.05
}

fn default_text_animator_duration() -> f32 {
    0.4
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnchorSpec {
    #[default]
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl AnchorSpec {
    pub fn factors(self) -> (f32, f32) {
        match self {
            Self::TopLeft => (0.0, 0.0),
            Self::TopCenter => (0.5, 0.0),
            Self::TopRight => (1.0, 0.0),
            Self::CenterLeft => (0.0, 0.5),
            Self::Center => (0.5, 0.5),
            Self::CenterRight => (1.0, 0.5),
            Self::BottomLeft => (0.0, 1.0),
            Self::BottomCenter => (0.5, 1.0),
            Self::BottomRight => (1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DynamicTextSpec {
    Typewriter {
        text: String,
        #[serde(default)]
        start_sec: Option<f32>,
        #[serde(default)]
        end_sec: Option<f32>,
        #[serde(default)]
        cursor: Option<String>,
    },
    Counter {
        from: f32,
        to: f32,
        #[serde(default)]
        decimals: usize,
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        suffix: String,
        #[serde(default)]
        start_sec: Option<f32>,
        #[serde(default)]
        end_sec: Option<f32>,
        #[serde(default)]
        easing: Easing,
    },
    Timecode {
        #[serde(default = "default_timecode_format")]
        format: String,
        #[serde(default)]
        offset_sec: f32,
    },
}

fn default_timecode_format() -> String {
    "mm:ss".to_string()
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PositionSpec {
    #[default]
    Relative,
    Absolute,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GradientTypeSpec {
    #[default]
    Linear,
    Radial,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GradientStopSpec {
    pub offset: f32,
    pub color: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinearGradientSpec {
    #[serde(default, rename = "type")]
    pub kind: GradientTypeSpec,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub stops: Vec<GradientStopSpec>,
    #[serde(default)]
    pub angle: f32,
    #[serde(default)]
    pub cx: Option<f32>,
    #[serde(default)]
    pub cy: Option<f32>,
    #[serde(default)]
    pub fx: Option<f32>,
    #[serde(default)]
    pub fy: Option<f32>,
    #[serde(default)]
    pub r: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerKind {
    Rect {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        radius: f32,
        color: String,
        #[serde(default)]
        gradient: Option<LinearGradientSpec>,
        #[serde(default)]
        border_color: Option<String>,
        #[serde(default)]
        border_width: f32,
        #[serde(default = "default_opacity")]
        path_progress: f32,
        #[serde(default)]
        stroke_dashoffset: Option<f32>,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default = "default_scale")]
        scale: f32,
        #[serde(default)]
        rotation: f32,
    },
    Circle {
        #[serde(default)]
        cx: f32,
        #[serde(default)]
        cy: f32,
        r: f32,
        color: String,
        #[serde(default)]
        gradient: Option<LinearGradientSpec>,
        #[serde(default)]
        border_color: Option<String>,
        #[serde(default)]
        border_width: f32,
        #[serde(default = "default_opacity")]
        path_progress: f32,
        #[serde(default)]
        stroke_dashoffset: Option<f32>,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Text {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        content: String,
        #[serde(default)]
        dynamic: Option<DynamicTextSpec>,
        #[serde(default)]
        spans: Vec<TextSpan>,
        #[serde(default = "default_font_size")]
        font_size: f32,
        #[serde(default)]
        line_height: Option<f32>,
        #[serde(default)]
        letter_spacing: f32,
        #[serde(default)]
        font_family: Option<String>,
        #[serde(default)]
        font_weight: FontWeightSpec,
        #[serde(default)]
        text_align: TextAlignSpec,
        #[serde(default)]
        direction: TextDirectionSpec,
        #[serde(default = "default_text_color")]
        color: String,
        #[serde(default)]
        gradient: Option<LinearGradientSpec>,
        #[serde(default)]
        outline: Option<TextOutlineSpec>,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        max_width: Option<f32>,
        #[serde(default = "default_scale")]
        scale: f32,
        #[serde(default)]
        text_animator: Option<TextAnimatorSpec>,
    },
    Image {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: Option<f32>,
        height: Option<f32>,
        src: String,
        #[serde(default)]
        fit: FitSpec,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Svg {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: Option<f32>,
        height: Option<f32>,
        src: String,
        #[serde(default = "default_opacity")]
        path_progress: f32,
        #[serde(default)]
        stroke_dashoffset: Option<f32>,
        #[serde(default)]
        stroke_dasharray: Option<Vec<f32>>,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Video {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: Option<f32>,
        height: Option<f32>,
        src: String,
        #[serde(default)]
        fit: FitSpec,
        #[serde(default)]
        trim_start_sec: f32,
        #[serde(default)]
        trim_end_sec: Option<f32>,
        #[serde(default = "default_scale")]
        playback_rate: f32,
        #[serde(default, alias = "loop")]
        loop_video: bool,
        #[serde(default = "default_pivot")]
        focal_x: f32,
        #[serde(default = "default_pivot")]
        focal_y: f32,
        #[serde(default)]
        luma_key: Option<f32>,
        #[serde(default = "default_opacity")]
        volume: f32,
        #[serde(default)]
        muted: bool,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Waveform {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default = "default_waveform_bars")]
        bars: usize,
        #[serde(default = "default_waveform_gap")]
        bar_gap: f32,
        #[serde(default = "default_color_white")]
        color: String,
        #[serde(default = "default_waveform_seed")]
        seed: u64,
        #[serde(default = "default_scale")]
        speed: f32,
        #[serde(default)]
        audio_src: Option<String>,
        #[serde(default)]
        audio_offset_sec: f32,
        #[serde(default = "default_scale")]
        sensitivity: f32,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Lottie {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: Option<f32>,
        height: Option<f32>,
        src: String,
        #[serde(default)]
        loop_animation: bool,
        #[serde(default = "default_scale")]
        speed: f32,
        #[serde(default)]
        progress: Option<f32>,
        #[serde(default)]
        color_overrides: Option<std::collections::HashMap<String, String>>,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Particles {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default = "default_particles_box")]
        width: f32,
        #[serde(default = "default_particles_box")]
        height: f32,
        #[serde(default = "default_particles_count")]
        count: usize,
        #[serde(default = "default_waveform_seed")]
        seed: u64,
        #[serde(default = "default_scale")]
        speed: f32,
        #[serde(default = "default_particles_gravity")]
        gravity: f32,
        #[serde(default = "default_particles_spread")]
        spread: f32,
        #[serde(default = "default_particles_angle")]
        angle: f32,
        #[serde(default = "default_particles_size")]
        size: f32,
        #[serde(default = "default_color_white")]
        color: String,
        #[serde(default)]
        colors: Vec<String>,
        #[serde(default)]
        shape: ParticleShapeSpec,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Caption {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        src: Option<String>,
        #[serde(default)]
        cues: Vec<CaptionCue>,
        #[serde(default = "default_caption_preset")]
        preset: String,
        #[serde(default = "default_font_size")]
        font_size: f32,
        #[serde(default)]
        line_height: Option<f32>,
        #[serde(default)]
        font_family: Option<String>,
        #[serde(default = "default_caption_weight")]
        font_weight: FontWeightSpec,
        #[serde(default = "default_caption_align")]
        text_align: TextAlignSpec,
        #[serde(default = "default_color_white")]
        color: String,
        #[serde(default = "default_caption_highlight")]
        highlight_color: String,
        #[serde(default = "default_caption_bg")]
        background: Option<String>,
        #[serde(default = "default_caption_padding")]
        padding: f32,
        #[serde(default = "default_caption_radius")]
        radius: f32,
        #[serde(default)]
        outline: Option<TextOutlineSpec>,
        #[serde(default)]
        max_width: Option<f32>,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Path {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        points: Vec<[f32; 2]>,
        #[serde(default)]
        morph_keyframes: Vec<PathKeyframe>,
        #[serde(default)]
        closed: bool,
        #[serde(default)]
        smooth: bool,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        gradient: Option<LinearGradientSpec>,
        #[serde(default)]
        border_color: Option<String>,
        #[serde(default)]
        border_width: f32,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_scale")]
        scale: f32,
    },
    Container {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
        #[serde(default)]
        layout: LayoutSpec,
        #[serde(default)]
        background: Option<String>,
        #[serde(default)]
        gradient: Option<LinearGradientSpec>,
        #[serde(default)]
        border_color: Option<String>,
        #[serde(default)]
        border_width: f32,
        #[serde(default)]
        radius: f32,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default = "default_scale")]
        scale: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default)]
        clip: bool,
        #[serde(default)]
        clip_feather: f32,
        #[serde(default)]
        cascade_opacity: bool,
        #[serde(default)]
        timeline: TimelineMode,
        #[serde(default)]
        stagger_secs: f32,
        #[serde(default)]
        children: Vec<Layer>,
    },
    #[cfg(feature = "exp-3d")]
    Mesh3d {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default = "default_mesh3d_primitive")]
        primitive: Mesh3dPrimitive,
        #[serde(default)]
        src: Option<String>,
        #[serde(default)]
        texture: Option<String>,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default = "default_scale")]
        scale: f32,
        #[serde(default)]
        rotate_x: f32,
        #[serde(default)]
        rotate_y: f32,
        #[serde(default)]
        rotate_z: f32,
        #[serde(default = "default_mesh3d_fov")]
        fov: f32,
        #[serde(default = "default_mesh3d_color")]
        color: String,
        #[serde(default)]
        light_dir: Option<[f32; 3]>,
        #[serde(default)]
        wireframe: bool,
    },
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LayoutSpec {
    #[serde(default)]
    pub direction: FlexDirectionSpec,
    #[serde(default)]
    pub flex_wrap: bool,
    #[serde(default)]
    pub justify_content: Option<AlignSpec>,
    #[serde(default)]
    pub align_items: Option<AlignSpec>,
    #[serde(default)]
    pub gap: f32,
    #[serde(default)]
    pub row_gap: Option<f32>,
    #[serde(default)]
    pub column_gap: Option<f32>,
    #[serde(default)]
    pub padding: f32,
    #[serde(default)]
    pub padding_top: Option<f32>,
    #[serde(default)]
    pub padding_right: Option<f32>,
    #[serde(default)]
    pub padding_bottom: Option<f32>,
    #[serde(default)]
    pub padding_left: Option<f32>,
}

impl LayoutSpec {
    /// Return effective `(top, right, bottom, left)` padding with side overrides falling back to `padding`.
    pub fn padding_trbl(&self) -> (f32, f32, f32, f32) {
        let base = self.padding;
        (
            self.padding_top.unwrap_or(base),
            self.padding_right.unwrap_or(base),
            self.padding_bottom.unwrap_or(base),
            self.padding_left.unwrap_or(base),
        )
    }

    /// Return effective `(column_gap, row_gap)` with axis overrides falling back to `gap`.
    pub fn gaps(&self) -> (f32, f32) {
        (
            self.column_gap.unwrap_or(self.gap),
            self.row_gap.unwrap_or(self.gap),
        )
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlexDirectionSpec {
    #[default]
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignSpec {
    #[serde(alias = "flex_start")]
    Start,
    Center,
    #[serde(alias = "flex_end")]
    End,
    SpaceBetween,
    SpaceAround,
    Stretch,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ParticleShapeSpec {
    #[default]
    Circle,
    Rect,
    Confetti,
}

#[cfg(feature = "exp-3d")]
#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mesh3dPrimitive {
    #[default]
    Cube,
    Sphere,
    Pyramid,
    Torus,
}

#[cfg(feature = "exp-3d")]
fn default_mesh3d_primitive() -> Mesh3dPrimitive {
    Mesh3dPrimitive::Cube
}

#[cfg(feature = "exp-3d")]
fn default_mesh3d_fov() -> f32 {
    45.0
}

#[cfg(feature = "exp-3d")]
fn default_mesh3d_color() -> String {
    "#38BDF8".to_string()
}

fn default_true() -> bool {
    true
}

fn default_particles_box() -> f32 {
    400.0
}

fn default_particles_count() -> usize {
    40
}

fn default_particles_gravity() -> f32 {
    120.0
}

fn default_particles_spread() -> f32 {
    360.0
}

fn default_particles_angle() -> f32 {
    -90.0
}

fn default_particles_size() -> f32 {
    8.0
}

fn default_waveform_bars() -> usize {
    24
}

fn default_waveform_gap() -> f32 {
    4.0
}

fn default_waveform_seed() -> u64 {
    42
}

fn default_color_white() -> String {
    "#FFFFFF".to_string()
}

fn default_opacity() -> f32 {
    1.0
}

fn default_scale() -> f32 {
    1.0
}

fn default_pivot() -> f32 {
    0.5
}

fn default_font_size() -> f32 {
    48.0
}

fn default_text_color() -> String {
    "#FFFFFF".to_string()
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
pub struct SpringConfig {
    #[serde(default = "default_spring_stiffness")]
    pub stiffness: f32,
    #[serde(default = "default_spring_damping")]
    pub damping: f32,
    #[serde(default = "default_spring_mass")]
    pub mass: f32,
}

fn default_spring_stiffness() -> f32 {
    120.0
}

fn default_spring_damping() -> f32 {
    14.0
}

fn default_spring_mass() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    Infinite,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum RepeatSpec {
    Count(u32),
    Mode(RepeatMode),
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum AnimValue {
    Number(f32),
    Color(String),
}

impl From<f32> for AnimValue {
    fn from(v: f32) -> Self {
        Self::Number(v)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Keyframe {
    pub time: f32,
    pub value: AnimValue,
    #[serde(default)]
    pub easing: Easing,
    #[serde(default)]
    pub bezier: Option<[f32; 4]>,
}

fn default_anim_zero() -> AnimValue {
    AnimValue::Number(0.0)
}

#[derive(Debug, Clone, Deserialize)]
pub struct Animation {
    pub property: AnimProperty,
    #[serde(default)]
    pub expr: Option<String>,
    #[serde(default = "default_anim_zero")]
    pub from: AnimValue,
    #[serde(default = "default_anim_zero")]
    pub to: AnimValue,
    #[serde(default)]
    pub start_sec: f32,
    #[serde(default)]
    pub end_sec: f32,
    #[serde(default)]
    pub keyframes: Vec<Keyframe>,
    #[serde(default)]
    pub easing: Easing,
    #[serde(default)]
    pub bezier: Option<[f32; 4]>,
    #[serde(default)]
    pub spring: Option<SpringConfig>,
    #[serde(default)]
    pub repeat: Option<RepeatSpec>,
    #[serde(default)]
    pub yoyo: bool,
}

/// Canonical snake_case names for every [`AnimProperty`] variant, using the
/// same spelling the serializer emits. Used to keep `schema.json` in sync.
#[allow(dead_code)]
pub const ANIM_PROPERTY_NAMES: &[&str] = &[
    "volume",
    "x",
    "y",
    "width",
    "height",
    "opacity",
    "scale",
    "scale_x",
    "scale_y",
    "focal_x",
    "focal_y",
    "rotation",
    "skew_x",
    "skew_y",
    "rotate_x",
    "rotate_y",
    "rotate_z",
    "perspective",
    "z_index",
    "cx",
    "cy",
    "r",
    "radius",
    "color",
    "border_color",
    "path_progress",
    "progress",
    "stroke_dashoffset",
];

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnimProperty {
    Volume,
    X,
    Y,
    Width,
    Height,
    Opacity,
    Scale,
    ScaleX,
    ScaleY,
    FocalX,
    FocalY,
    Rotation,
    SkewX,
    SkewY,
    RotateX,
    RotateY,
    RotateZ,
    Perspective,
    #[serde(alias = "z")]
    ZIndex,
    Cx,
    Cy,
    R,
    Radius,
    #[serde(alias = "background")]
    Color,
    BorderColor,
    PathProgress,
    Progress,
    StrokeDashoffset,
}

#[derive(Debug, Clone, Copy, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    EaseInQuad,
    EaseOutQuad,
    EaseInOutQuad,
    EaseInExpo,
    EaseOutExpo,
    EaseInOutExpo,
    EaseInBack,
    EaseOutBack,
    EaseInOutBack,
    EaseOutBounce,
    CubicBezier,
    Spring,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextDirectionSpec {
    #[default]
    Auto,
    Ltr,
    Rtl,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignSpec {
    #[default]
    Left,
    Center,
    Right,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FontWeightSpec {
    Thin,
    ExtraLight,
    Light,
    #[default]
    Normal,
    Medium,
    SemiBold,
    Bold,
    ExtraBold,
    Black,
}

impl FontWeightSpec {
    pub fn to_u16(self) -> u16 {
        match self {
            FontWeightSpec::Thin => 100,
            FontWeightSpec::ExtraLight => 200,
            FontWeightSpec::Light => 300,
            FontWeightSpec::Normal => 400,
            FontWeightSpec::Medium => 500,
            FontWeightSpec::SemiBold => 600,
            FontWeightSpec::Bold => 700,
            FontWeightSpec::ExtraBold => 800,
            FontWeightSpec::Black => 900,
        }
    }

    pub fn from_u16(n: u16) -> Option<Self> {
        match n {
            100 => Some(FontWeightSpec::Thin),
            200 => Some(FontWeightSpec::ExtraLight),
            300 => Some(FontWeightSpec::Light),
            400 => Some(FontWeightSpec::Normal),
            500 => Some(FontWeightSpec::Medium),
            600 => Some(FontWeightSpec::SemiBold),
            700 => Some(FontWeightSpec::Bold),
            800 => Some(FontWeightSpec::ExtraBold),
            900 => Some(FontWeightSpec::Black),
            _ => None,
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "thin" | "100" => Some(FontWeightSpec::Thin),
            "extralight" | "extra_light" | "extra-light" | "200" => {
                Some(FontWeightSpec::ExtraLight)
            }
            "light" | "300" => Some(FontWeightSpec::Light),
            "normal" | "regular" | "400" => Some(FontWeightSpec::Normal),
            "medium" | "500" => Some(FontWeightSpec::Medium),
            "semibold" | "semi_bold" | "semi-bold" | "600" => Some(FontWeightSpec::SemiBold),
            "bold" | "700" => Some(FontWeightSpec::Bold),
            "extrabold" | "extra_bold" | "extra-bold" | "800" => Some(FontWeightSpec::ExtraBold),
            "black" | "heavy" | "900" => Some(FontWeightSpec::Black),
            _ => None,
        }
    }
}

impl<'de> serde::Deserialize<'de> for FontWeightSpec {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct FontWeightVisitor;
        impl<'de> serde::de::Visitor<'de> for FontWeightVisitor {
            type Value = FontWeightSpec;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(
                    f,
                    "a font weight name (thin..black) or numeric weight (100..900)"
                )
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                FontWeightSpec::from_str_loose(v)
                    .ok_or_else(|| E::custom(format!("invalid font_weight '{v}'")))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                u16::try_from(v)
                    .ok()
                    .and_then(FontWeightSpec::from_u16)
                    .ok_or_else(|| E::custom(format!("invalid font_weight {v}")))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                u16::try_from(v)
                    .ok()
                    .and_then(FontWeightSpec::from_u16)
                    .ok_or_else(|| E::custom(format!("invalid font_weight {v}")))
            }
        }
        deserializer.deserialize_any(FontWeightVisitor)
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
        // Normalized pivot_x/pivot_y MUST remain untouched
        assert!((c.pivot_x - 0.5).abs() < 1e-5);
        assert!((c.pivot_y - 0.5).abs() < 1e-5);
        // Blur & matte_layer scaled
        assert!(c.blur < 4.5 && c.blur > 3.5);
        let matte = c.matte_layer.as_ref().unwrap();
        if let LayerKind::Rect { width, .. } = matte.kind {
            assert!(width < 85.0 && width > 75.0);
        } else {
            panic!("expected matte rect");
        }
        // Spatial expr wrapped; angular rotation untouched
        assert!(
            c.animations[0]
                .expr
                .as_deref()
                .unwrap()
                .contains("(100 + t * 50) * ")
        );
        assert_eq!(c.animations[1].to, AnimValue::Number(90.0));
        // Omitted Lottie width/height scaled from 200.0 fallback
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
