use serde::{Deserialize, de::Error as _};

use super::{def_fns, default_one};

def_fns! {
    fn default_spring_stiffness() -> f32 = 120.0;
    fn default_spring_damping() -> f32 = 14.0;
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
pub struct SpringConfig {
    #[serde(default = "default_spring_stiffness")]
    pub stiffness: f32,
    #[serde(default = "default_spring_damping")]
    pub damping: f32,
    #[serde(default = "default_one")]
    pub mass: f32,
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self {
            stiffness: 120.0,
            damping: 14.0,
            mass: 1.0,
        }
    }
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

impl Default for AnimValue {
    fn default() -> Self {
        Self::Number(0.0)
    }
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

#[derive(Debug, Clone)]
pub struct Animation {
    pub property: AnimProperty,
    pub var_key: Option<String>,
    pub expr: Option<String>,
    pub from: AnimValue,
    pub to: AnimValue,
    pub start_sec: f32,
    pub end_sec: f32,
    pub keyframes: Vec<Keyframe>,
    pub easing: Easing,
    pub bezier: Option<[f32; 4]>,
    pub spring: Option<SpringConfig>,
    pub repeat: Option<RepeatSpec>,
    pub yoyo: bool,
}

#[derive(Deserialize)]
struct RawAnimation {
    property: String,
    #[serde(default)]
    expr: Option<String>,
    #[serde(default)]
    from: AnimValue,
    #[serde(default)]
    to: AnimValue,
    #[serde(default)]
    start_sec: f32,
    #[serde(default)]
    end_sec: f32,
    #[serde(default)]
    keyframes: Vec<Keyframe>,
    #[serde(default)]
    easing: Easing,
    #[serde(default)]
    bezier: Option<[f32; 4]>,
    #[serde(default)]
    spring: Option<SpringConfig>,
    #[serde(default)]
    repeat: Option<RepeatSpec>,
    #[serde(default)]
    yoyo: bool,
}

impl<'de> Deserialize<'de> for Animation {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = RawAnimation::deserialize(deserializer)?;
        let (property, var_key) = if let Some(key) = raw.property.strip_prefix("vars.") {
            if key.is_empty() {
                return Err(D::Error::custom(
                    "animation property 'vars.' requires a key name",
                ));
            }
            (AnimProperty::Vars, Some(key.to_string()))
        } else {
            let prop = serde_json::from_value::<AnimProperty>(serde_json::Value::String(
                raw.property.clone(),
            ))
            .map_err(D::Error::custom)?;
            (prop, None)
        };
        Ok(Self {
            property,
            var_key,
            expr: raw.expr,
            from: raw.from,
            to: raw.to,
            start_sec: raw.start_sec,
            end_sec: raw.end_sec,
            keyframes: raw.keyframes,
            easing: raw.easing,
            bezier: raw.bezier,
            spring: raw.spring,
            repeat: raw.repeat,
            yoyo: raw.yoyo,
        })
    }
}

/// Canonical snake_case names for every [`AnimProperty`] variant (verified against `schema.json`).
#[cfg(test)]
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
    "camera_az",
    "camera_el",
    "camera_fov",
    "camera_dist",
    "camera_target_x",
    "camera_target_y",
    "camera_target_z",
    "vars",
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
    CameraAz,
    CameraEl,
    CameraFov,
    CameraDist,
    CameraTargetX,
    CameraTargetY,
    CameraTargetZ,
    Vars,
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
