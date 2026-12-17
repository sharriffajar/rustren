use serde::Deserialize;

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

#[derive(Debug, Clone, Deserialize)]
pub struct Animation {
    pub property: AnimProperty,
    #[serde(default)]
    pub expr: Option<String>,
    #[serde(default)]
    pub from: AnimValue,
    #[serde(default)]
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

impl Animation {
    pub(crate) fn simple(
        property: AnimProperty,
        from: f32,
        to: f32,
        start_sec: f32,
        end_sec: f32,
        easing: Easing,
    ) -> Self {
        Self {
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
}

/// Canonical snake_case names for every [`AnimProperty`] variant (verified against `schema.json`).
#[cfg(test)]
pub const ANIM_PROPERTY_NAMES: &[&str] = &[
    "volume", "x", "y", "width", "height", "opacity", "scale", "scale_x", "scale_y", "focal_x",
    "focal_y", "rotation", "skew_x", "skew_y", "rotate_x", "rotate_y", "rotate_z", "perspective",
    "z_index", "cx", "cy", "r", "radius", "color", "border_color", "path_progress", "progress",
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
