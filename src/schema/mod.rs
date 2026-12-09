mod animation;
mod draft;
mod layer;
mod text;

pub use animation::*;
pub use layer::*;
pub use text::*;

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

pub(super) fn default_opacity() -> f32 {
    1.0
}

pub(super) fn default_scale() -> f32 {
    1.0
}

pub(super) fn default_pivot() -> f32 {
    0.5
}
