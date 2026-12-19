use serde::Deserialize;

use super::{Easing, def_fns, default_black, default_one};

def_fns! {
    fn default_outline_width() -> f32 = 2.0;
    fn default_animator_stagger() -> f32 = 0.05;
    fn default_animator_duration() -> f32 = 0.4;
    fn default_timecode_format() -> String = "mm:ss".to_string();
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

#[derive(Debug, Clone, Deserialize)]
pub struct TextOutlineSpec {
    #[serde(default = "default_black")]
    pub color: String,
    #[serde(default = "default_outline_width")]
    pub width: f32,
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
    #[serde(default = "default_animator_stagger")]
    pub stagger_secs: f32,
    #[serde(default = "default_animator_duration")]
    pub duration_secs: f32,
    #[serde(default)]
    pub y_offset: f32,
    #[serde(default)]
    pub x_offset: f32,
    #[serde(default = "default_one")]
    pub opacity_from: f32,
    #[serde(default = "default_one")]
    pub scale_from: f32,
    #[serde(default)]
    pub easing: Easing,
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

#[repr(u16)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FontWeightSpec {
    Thin = 100,
    ExtraLight = 200,
    Light = 300,
    #[default]
    Normal = 400,
    Medium = 500,
    SemiBold = 600,
    Bold = 700,
    ExtraBold = 800,
    Black = 900,
}

impl FontWeightSpec {
    pub fn to_u16(self) -> u16 {
        self as u16
    }

    pub fn from_u16(n: u16) -> Option<Self> {
        Some(match n {
            100 => Self::Thin,
            200 => Self::ExtraLight,
            300 => Self::Light,
            400 => Self::Normal,
            500 => Self::Medium,
            600 => Self::SemiBold,
            700 => Self::Bold,
            800 => Self::ExtraBold,
            900 => Self::Black,
            _ => return None,
        })
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "thin" | "100" => Self::Thin,
            "extralight" | "extra_light" | "extra-light" | "200" => Self::ExtraLight,
            "light" | "300" => Self::Light,
            "normal" | "regular" | "400" => Self::Normal,
            "medium" | "500" => Self::Medium,
            "semibold" | "semi_bold" | "semi-bold" | "600" => Self::SemiBold,
            "bold" | "700" => Self::Bold,
            "extrabold" | "extra_bold" | "extra-bold" | "800" => Self::ExtraBold,
            "black" | "heavy" | "900" => Self::Black,
            _ => return None,
        })
    }
}

impl<'de> serde::Deserialize<'de> for FontWeightSpec {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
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
                u64::try_from(v)
                    .ok()
                    .and_then(|n| self.visit_u64::<E>(n).ok())
                    .ok_or_else(|| E::custom(format!("invalid font_weight {v}")))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}
