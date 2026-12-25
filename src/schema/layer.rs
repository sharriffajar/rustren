use serde::Deserialize;

use super::*;

def_fns! {
    fn default_echo_count() -> u32 = 5;
    fn default_echo_step() -> f32 = 0.03;
    fn default_echo_decay() -> f32 = 0.65;
    fn default_shadow_color() -> String = "#00000080".to_string();
    fn default_caption_preset() -> String = "pill".to_string();
    fn default_caption_weight() -> FontWeightSpec = FontWeightSpec::Bold;
    fn default_caption_align() -> TextAlignSpec = TextAlignSpec::Center;
    fn default_caption_highlight() -> String = "#FACC15".to_string();
    fn default_caption_bg() -> Option<String> = Some("#000000B3".to_string());
    fn default_caption_padding() -> f32 = 16.0;
    fn default_caption_radius() -> f32 = 14.0;
    fn default_font_size() -> f32 = 48.0;
}

def_fns! {
    fn default_scene3d_engine() -> String = "fast".to_string();
    fn default_scene3d_spp() -> u32 = 16;
    fn default_scene3d_taa_frames() -> u32 = 1;
    fn default_scene3d_tonemap() -> String = "agx_punchy".to_string();
    fn default_scene3d_env() -> String = "studio_3point".to_string();
    fn default_scene3d_camera_az() -> f32 = 32.0;
    fn default_scene3d_camera_el() -> f32 = 22.0;
    fn default_scene3d_camera_fill() -> f32 = 0.72;
    fn default_scene3d_camera_fov() -> f32 = 40.0;
    fn default_scene3d_studio_preset() -> String = "dark_studio".to_string();
}

#[derive(Debug, Clone, Deserialize)]
pub struct Layer {
    #[serde(default)]
    pub name: Option<String>,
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
    #[serde(default = "default_one")]
    pub scale_x: f32,
    #[serde(default = "default_one")]
    pub scale_y: f32,
    #[serde(default = "default_half")]
    pub pivot_x: f32,
    #[serde(default = "default_half")]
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

    pub(crate) fn kind_name(&self) -> &'static str {
        match &self.kind {
            LayerKind::Text { .. } => "text",
            LayerKind::Image { .. } => "image",
            LayerKind::Rect { .. } => "rect",
            LayerKind::Video { .. } => "video",
            LayerKind::Lottie { .. } => "lottie",
            LayerKind::Caption { .. } => "caption",
            LayerKind::Svg { .. } => "svg",
            LayerKind::Container { .. } => "container",
            LayerKind::Scene3d { .. } => "scene3d",
            LayerKind::Vector2d { .. } => "vector2d",
            LayerKind::Web { .. } => "web",
        }
    }

    /// Static position (`(cx, cy)` for Circle, `(x, y)` for all other kinds).
    pub(crate) fn xy(&self) -> (f32, f32) {
        match &self.kind {
            LayerKind::Rect { x, y, .. }
            | LayerKind::Text { x, y, .. }
            | LayerKind::Image { x, y, .. }
            | LayerKind::Svg { x, y, .. }
            | LayerKind::Video { x, y, .. }
            | LayerKind::Caption { x, y, .. }
            | LayerKind::Lottie { x, y, .. }
            | LayerKind::Container { x, y, .. } => (*x, *y),
            LayerKind::Scene3d { x, y, .. }
            | LayerKind::Vector2d { x, y, .. }
            | LayerKind::Web { x, y, .. } => (*x, *y),
        }
    }

    #[cfg(feature = "server")]
    pub(crate) fn translate(&mut self, dx: f32, dy: f32) {
        match &mut self.kind {
            LayerKind::Rect { x, y, .. }
            | LayerKind::Text { x, y, .. }
            | LayerKind::Image { x, y, .. }
            | LayerKind::Svg { x, y, .. }
            | LayerKind::Video { x, y, .. }
            | LayerKind::Lottie { x, y, .. }
            | LayerKind::Caption { x, y, .. }
            | LayerKind::Container { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            LayerKind::Scene3d { x, y, .. }
            | LayerKind::Vector2d { x, y, .. }
            | LayerKind::Web { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
        }
    }

    #[cfg(feature = "server")]
    pub(crate) fn scale_by(&mut self, factor: f32) {
        match &mut self.kind {
            LayerKind::Rect { scale, .. }
            | LayerKind::Text { scale, .. }
            | LayerKind::Image { scale, .. }
            | LayerKind::Video { scale, .. }
            | LayerKind::Lottie { scale, .. }
            | LayerKind::Caption { scale, .. }
            | LayerKind::Container { scale, .. } => *scale *= factor,
            LayerKind::Scene3d { scale, .. }
            | LayerKind::Vector2d { scale, .. }
            | LayerKind::Web { scale, .. } => *scale *= factor,
            _ => {}
        }
    }

    #[cfg(feature = "server")]
    pub(crate) fn rotate_by(&mut self, deg: f32) {
        match &mut self.kind {
            LayerKind::Rect { rotation, .. }
            | LayerKind::Image { rotation, .. }
            | LayerKind::Svg { rotation, .. }
            | LayerKind::Video { rotation, .. }
            | LayerKind::Container { rotation, .. } => *rotation += deg,
            _ => {}
        }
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

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FitSpec {
    #[default]
    Fill,
    Cover,
    Contain,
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

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LinearGradientSpec {
    #[serde(rename = "type")]
    pub kind: GradientTypeSpec,
    pub from: Option<String>,
    pub to: Option<String>,
    pub stops: Vec<GradientStopSpec>,
    pub angle: f32,
    pub cx: Option<f32>,
    pub cy: Option<f32>,
    pub fx: Option<f32>,
    pub fy: Option<f32>,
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
        #[serde(default = "default_one")]
        path_progress: f32,
        #[serde(default)]
        stroke_dashoffset: Option<f32>,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default = "default_one")]
        scale: f32,
        #[serde(default)]
        rotation: f32,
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
        #[serde(default = "default_white")]
        color: String,
        #[serde(default)]
        gradient: Option<LinearGradientSpec>,
        #[serde(default)]
        outline: Option<TextOutlineSpec>,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default)]
        max_width: Option<f32>,
        #[serde(default = "default_one")]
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
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_one")]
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
        #[serde(default = "default_one")]
        path_progress: f32,
        #[serde(default)]
        stroke_dashoffset: Option<f32>,
        #[serde(default)]
        stroke_dasharray: Option<Vec<f32>>,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_one")]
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
        #[serde(default = "default_one")]
        playback_rate: f32,
        #[serde(default, alias = "loop")]
        loop_video: bool,
        #[serde(default = "default_half")]
        focal_x: f32,
        #[serde(default = "default_half")]
        focal_y: f32,
        #[serde(default)]
        luma_key: Option<f32>,
        #[serde(default = "default_one")]
        volume: f32,
        #[serde(default)]
        muted: bool,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_one")]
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
        #[serde(default = "default_one")]
        speed: f32,
        #[serde(default)]
        progress: Option<f32>,
        #[serde(default)]
        color_overrides: Option<std::collections::HashMap<String, String>>,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default = "default_one")]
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
        #[serde(default = "default_white")]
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
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default = "default_one")]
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
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default = "default_one")]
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
    Scene3d {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        src: String,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default = "default_one")]
        scale: f32,
        /// Keep transparent background as RGBA alpha for compositing over 2D layers.
        #[serde(default = "default_true")]
        transparent: bool,
        #[serde(default = "default_scene3d_engine")]
        engine: String,
        #[serde(default = "default_scene3d_spp")]
        spp: u32,
        #[serde(default = "default_scene3d_taa_frames")]
        taa_frames: u32,
        #[serde(default)]
        csm_cascades: Option<u32>,
        #[serde(default)]
        rt_render_scale: Option<f32>,
        #[serde(default = "default_scene3d_tonemap")]
        tonemap: String,
        #[serde(default)]
        exposure_ev: f32,
        #[serde(default = "default_scene3d_env")]
        env: String,
        #[serde(default = "default_scene3d_camera_az")]
        camera_az: f32,
        #[serde(default = "default_scene3d_camera_el")]
        camera_el: f32,
        #[serde(default = "default_scene3d_camera_fill")]
        camera_fill: f32,
        #[serde(default = "default_scene3d_camera_fov")]
        camera_fov: f32,
        #[serde(default)]
        camera_dist: Option<f32>,
        #[serde(default)]
        camera_target: Option<[f32; 3]>,
        #[serde(default = "default_true")]
        frame_scene: bool,
        #[serde(default = "default_true")]
        strict: bool,
        #[serde(default)]
        studio_cyclorama: bool,
        #[serde(default = "default_scene3d_studio_preset")]
        studio_preset: String,
        #[serde(default)]
        cyclorama_color: Option<String>,
        #[serde(default)]
        cyclorama_roughness: Option<f32>,
        #[serde(default)]
        cyclorama_metallic: Option<f32>,
        #[serde(default)]
        key_intensity: Option<f32>,
        #[serde(default)]
        rim_intensity: Option<f32>,
        #[serde(default)]
        key_color: Option<String>,
        #[serde(default)]
        rim_color: Option<String>,
        #[serde(default)]
        node_transforms: Vec<NodeTransformSpec>,
        #[serde(default, alias = "visible")]
        node_visible: Vec<NodeVisibleSpec>,
        #[serde(default, alias = "emissive")]
        node_emissive: Vec<NodeEmissiveSpec>,
    },
    Vector2d {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        src: String,
        #[serde(default)]
        script: String,
        #[serde(default = "default_true")]
        transparent: bool,
        #[serde(default)]
        strict: bool,
        #[serde(default)]
        vars: std::collections::BTreeMap<String, f64>,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default = "default_one")]
        scale: f32,
        #[serde(skip)]
        draft: bool,
    },
    #[serde(alias = "cef")]
    Web {
        #[serde(default)]
        x: f32,
        #[serde(default)]
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        src: String,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default = "default_one")]
        scale: f32,
        /// Original authored CSS viewport `(width, height)` preserved across
        /// `--draft` downscaling so fixed-pixel HTML/CSS pages do not crop.
        #[serde(skip)]
        draft_viewport: Option<(u32, u32)>,
    },
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct LayoutSpec {
    pub direction: FlexDirectionSpec,
    pub flex_wrap: bool,
    pub justify_content: Option<AlignSpec>,
    pub align_items: Option<AlignSpec>,
    pub gap: f32,
    pub row_gap: Option<f32>,
    pub column_gap: Option<f32>,
    pub padding: f32,
    pub padding_top: Option<f32>,
    pub padding_right: Option<f32>,
    pub padding_bottom: Option<f32>,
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
