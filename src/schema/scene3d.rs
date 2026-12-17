use serde::Deserialize;

use super::Easing;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NodeTransformKeyframe {
    #[serde(alias = "t")]
    pub time: f32,
    #[serde(alias = "translate")]
    pub translation: Option<[f32; 3]>,
    #[serde(alias = "rotate")]
    pub rotation: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
    pub easing: Easing,
}

/// Per-node transform animation (offsets relative to the imported GLB rest/animated pose).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NodeTransformSpec {
    pub node: String,
    #[serde(alias = "translate")]
    pub translation: Option<[f32; 3]>,
    #[serde(alias = "rotate")]
    pub rotation: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
    pub keyframes: Vec<NodeTransformKeyframe>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NodeVisibleKeyframe {
    #[serde(alias = "t")]
    pub time: f32,
    pub visible: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct NodeVisibleSpec {
    pub node: String,
    pub visible: bool,
    pub keyframes: Vec<NodeVisibleKeyframe>,
}

impl Default for NodeVisibleSpec {
    fn default() -> Self {
        Self {
            node: String::new(),
            visible: true,
            keyframes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NodeEmissiveKeyframe {
    #[serde(alias = "t")]
    pub time: f32,
    pub color: Option<String>,
    #[serde(alias = "luminance")]
    pub intensity: Option<f32>,
    pub easing: Easing,
}

/// Per-node emissive override / animation. `intensity` maps to OpenPBR emission luminance.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct NodeEmissiveSpec {
    pub node: String,
    pub color: Option<String>,
    #[serde(alias = "luminance")]
    pub intensity: Option<f32>,
    pub keyframes: Vec<NodeEmissiveKeyframe>,
}

/// Parse `#rgb`/`#rrggbb`/`#rrggbbaa` sRGB hex color into linear RGB for Jolteon lights/material/emission.
pub fn parse_hex_linear(hex: &str) -> Option<[f32; 3]> {
    let s = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if !s.is_ascii() {
        return None;
    }
    let (r, g, b) = match s.len() {
        3 => {
            let r = u8::from_str_radix(&s[0..1].repeat(2), 16).ok()?;
            let g = u8::from_str_radix(&s[1..2].repeat(2), 16).ok()?;
            let b = u8::from_str_radix(&s[2..3].repeat(2), 16).ok()?;
            (r, g, b)
        }
        6 | 8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok()?;
            let g = u8::from_str_radix(&s[2..4], 16).ok()?;
            let b = u8::from_str_radix(&s[4..6], 16).ok()?;
            (r, g, b)
        }
        _ => return None,
    };
    let srgb_to_linear = |c: u8| {
        let v = c as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    Some([
        srgb_to_linear(r),
        srgb_to_linear(g),
        srgb_to_linear(b),
    ])
}
