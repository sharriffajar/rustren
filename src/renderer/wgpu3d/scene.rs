use serde::{Deserialize, Serialize};

pub use crate::schema::SpringConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneSpec {
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_duration")]
    pub duration: f32,
    #[serde(default = "default_msaa")]
    pub msaa: u32,
    /// When true, renders with transparent RGBA background for compositing in rustren 2D
    #[serde(default)]
    pub alpha: bool,
    #[serde(default = "default_bg")]
    pub background: [f32; 4],
    #[serde(default = "default_true")]
    pub cull_backface: bool,
    #[serde(default)]
    pub floor: FloorSpec,
    #[serde(default)]
    pub camera: CameraSpec,
    #[serde(default)]
    pub post: PostSpec,
    pub objects: Vec<ObjectSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FloorSpec {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_floor_y")]
    pub y: f32,
    #[serde(default = "default_grid_color")]
    pub grid_color: [f32; 3],
}
impl Default for FloorSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            y: 0.0,
            grid_color: [0.22, 0.65, 0.95],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraSpec {
    #[serde(default = "default_fov")]
    pub fov_deg: f32,
    #[serde(default = "default_cam_target")]
    pub target: [f32; 3],
    #[serde(default = "default_cam_dist")]
    pub distance: f32,
    #[serde(default = "default_cam_height")]
    pub height: f32,
    #[serde(default)]
    pub start_angle_deg: f32,
    #[serde(default = "default_orbit_deg")]
    pub orbit_deg: f32,
    #[serde(default)]
    pub use_spring_intro: bool,
}
impl Default for CameraSpec {
    fn default() -> Self {
        Self {
            fov_deg: 40.0,
            target: [0.0, 0.95, 0.0],
            distance: 4.6,
            height: 1.85,
            start_angle_deg: -25.0,
            orbit_deg: 360.0,
            use_spring_intro: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostSpec {
    /// 0.0 = 3-Point PBR, 1.0 = 3-Band Anime Cel Shading
    #[serde(default)]
    pub cel_blend: f32,
    /// Optional time range [start_s, end_s] to morph PBR -> Cel automatically
    #[serde(default)]
    pub cel_morph_window: Option<[f32; 2]>,
    #[serde(default = "default_true")]
    pub ink_outline: bool,
    #[serde(default = "default_ink_threshold")]
    pub ink_threshold: f32,
    #[serde(default = "default_ink_color")]
    pub ink_color: [f32; 3],
    #[serde(default = "default_true")]
    pub bloom: bool,
    #[serde(default = "default_bloom_threshold")]
    pub bloom_threshold: f32,
    #[serde(default = "default_bloom_strength")]
    pub bloom_strength: f32,
    #[serde(default = "default_true")]
    pub aces_tonemap: bool,
}
impl Default for PostSpec {
    fn default() -> Self {
        Self {
            cel_blend: 0.0,
            cel_morph_window: None,
            ink_outline: true,
            ink_threshold: 0.018,
            ink_color: [0.03, 0.04, 0.08],
            bloom: true,
            bloom_threshold: 0.72,
            bloom_strength: 0.55,
            aces_tonemap: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectSpec {
    pub name: String,
    pub glb: String,
    #[serde(default)]
    pub pos: [f32; 3],
    /// Degrees [x, y, z]
    #[serde(default)]
    pub rot_deg: [f32; 3],
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_true")]
    pub auto_normalize: bool,
    #[serde(default = "default_tint")]
    pub tint: [f32; 4],
    /// Optional exploded-view displacement [x, y, z] animated via spring()
    #[serde(default)]
    pub explode_offset: [f32; 3],
    #[serde(default)]
    pub explode_start_s: f32,
    #[serde(default)]
    pub spin_y_deg_per_s: f32,
    #[serde(default)]
    pub hop_amp: f32,
    #[serde(default = "default_hop_freq")]
    pub hop_freq: f32,
    #[serde(default = "default_one_u32")]
    pub instances: u32,
    #[serde(default = "default_spacing")]
    pub instance_spacing: f32,
    #[serde(default)]
    pub wireframe: bool,
}

fn default_width() -> u32 {
    1280
}
fn default_height() -> u32 {
    720
}
fn default_fps() -> u32 {
    30
}
fn default_duration() -> f32 {
    5.0
}
fn default_msaa() -> u32 {
    4
}
fn default_bg() -> [f32; 4] {
    [0.025, 0.042, 0.085, 1.0]
}
fn default_true() -> bool {
    true
}
fn default_floor_y() -> f32 {
    0.0
}
fn default_grid_color() -> [f32; 3] {
    [0.22, 0.65, 0.95]
}
fn default_fov() -> f32 {
    40.0
}
fn default_cam_target() -> [f32; 3] {
    [0.0, 0.95, 0.0]
}
fn default_cam_dist() -> f32 {
    4.6
}
fn default_cam_height() -> f32 {
    1.85
}
fn default_orbit_deg() -> f32 {
    360.0
}
fn default_ink_threshold() -> f32 {
    0.018
}
fn default_ink_color() -> [f32; 3] {
    [0.03, 0.04, 0.08]
}
fn default_bloom_threshold() -> f32 {
    0.72
}
fn default_bloom_strength() -> f32 {
    0.55
}
fn default_scale() -> f32 {
    1.0
}
fn default_tint() -> [f32; 4] {
    [1.0, 1.0, 1.0, 1.0]
}
fn default_hop_freq() -> f32 {
    4.2
}
fn default_one_u32() -> u32 {
    1
}
fn default_spacing() -> f32 {
    2.4
}

/// Deterministic damped harmonic oscillator (0.0 -> 1.0), reusing rustren's spring physics.
pub fn spring(t_sec: f32, cfg: SpringConfig) -> f32 {
    crate::animation::eval_spring_physics(t_sec, cfg)
}

#[allow(dead_code)]
pub fn interpolate_clamped(x: f32, in_min: f32, in_max: f32, out_min: f32, out_max: f32) -> f32 {
    if (in_max - in_min).abs() < 1e-6 {
        return out_max;
    }
    let u = ((x - in_min) / (in_max - in_min)).clamp(0.0, 1.0);
    out_min + u * (out_max - out_min)
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl SceneSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.width < 64 || self.height < 64 {
            return Err(format!(
                "Invalid resolution {}x{}",
                self.width, self.height
            ));
        }
        if self.fps == 0 || self.duration <= 0.0 {
            return Err("fps and duration must be positive".into());
        }
        if self.msaa != 1 && self.msaa != 4 {
            return Err(format!("msaa must be 1 or 4, got {}", self.msaa));
        }
        if self.objects.is_empty() {
            return Err("Scene must contain at least one object".into());
        }
        Ok(())
    }

    pub fn total_frames(&self) -> u32 {
        (self.duration * self.fps as f32).round().max(1.0) as u32
    }

    pub fn cel_blend_at(&self, t: f32) -> f32 {
        if let Some([a, b]) = self.post.cel_morph_window {
            smoothstep(a, b, t)
        } else {
            self.post.cel_blend.clamp(0.0, 1.0)
        }
    }
}
