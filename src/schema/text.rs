use serde::Deserialize;

use super::{default_opacity, default_scale, Easing};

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
