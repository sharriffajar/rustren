use anyhow::Result;
use cosmic_text::{
    Align, Attrs, Buffer, Color as CosmicColor, Family, FontSystem, Metrics, Shaping, Weight,
};
use std::collections::HashMap;

use crate::schema::{FontWeightSpec, TextAlignSpec, TextDirectionSpec, TextSpan};

use super::super::layout::LayoutBox;
use super::super::parse_hex_color;

const MAX_TEXT_MEASURE_CACHE_ENTRIES: usize = 2048;

thread_local! {
    static THREAD_TEXT_MEASURE_CACHE: std::cell::RefCell<HashMap<u64, (f32, f32, usize)>> =
        std::cell::RefCell::new(HashMap::new());
}

pub(in super::super) fn clear_text_measure_cache() {
    THREAD_TEXT_MEASURE_CACHE.with(|c| c.borrow_mut().clear());
}

pub(in super::super) fn is_rtl_content(
    content: &str,
    spans: &[TextSpan],
    direction: TextDirectionSpec,
) -> bool {
    match direction {
        TextDirectionSpec::Rtl => true,
        TextDirectionSpec::Ltr => false,
        TextDirectionSpec::Auto => {
            let contains_rtl = |s: &str| {
                s.chars().any(|c| {
                    let u = c as u32;
                    (0x0590..=0x08FF).contains(&u)
                        || (0xFB1D..=0xFDFF).contains(&u)
                        || (0xFE70..=0xFEFF).contains(&u)
                })
            };
            contains_rtl(content) || spans.iter().any(|sp| contains_rtl(&sp.text))
        }
    }
}

fn is_emoji_char(c: char) -> bool {
    matches!(
        c as u32,
        0x2600..=0x27BF | 0x1F300..=0x1FAFF | 0xFE0F | 0x200D
    )
}

fn find_color_emoji_family(font_system: &FontSystem) -> Option<&'static str> {
    ["Noto Color Emoji", "Apple Color Emoji", "Segoe UI Emoji"]
        .into_iter()
        .find(|&candidate| {
            font_system
                .db()
                .faces()
                .any(|f| f.families.iter().any(|(name, _)| name == candidate))
        })
        .map(|v| v as _)
}

/// Resolve `line_height`: values in `(0.0, 5.0]` are treated as CSS-style
/// multipliers (`line_height * font_size`), while values `> 5.0` are kept as
/// absolute pixel heights for backward compatibility with legacy scenes.
pub(crate) fn resolve_line_height(font_size: f32, line_height: Option<f32>) -> f32 {
    match line_height {
        Some(v) if v > 0.0 && v <= 5.0 => font_size * v,
        Some(v) if v > 5.0 => v,
        _ => font_size * 1.25,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_text_buffer(
    font_system: &mut FontSystem,
    content: &str,
    spans: &[TextSpan],
    font_size: f32,
    line_height: Option<f32>,
    font_family: Option<&str>,
    font_weight: FontWeightSpec,
    text_align: TextAlignSpec,
    direction: TextDirectionSpec,
    default_color: CosmicColor,
    opacity: f32,
    max_width: Option<f32>,
    max_height: Option<f32>,
    scale: f32,
) -> Result<Buffer> {
    let lh = resolve_line_height(font_size, line_height) * scale;
    let metrics = Metrics::new((font_size * scale).max(1.0), lh.max(1.0));
    let mut buffer = Buffer::new(font_system, metrics);
    buffer.set_size(font_system, max_width, max_height);
    let family = match font_family {
        Some(name) => Family::Name(name),
        None => Family::SansSerif,
    };
    let weight = Weight(font_weight.to_u16());
    let is_rtl = is_rtl_content(content, spans, direction);
    let align = match text_align {
        TextAlignSpec::Left => Align::Left,
        TextAlignSpec::Center => Align::Center,
        TextAlignSpec::Right => Align::Right,
        TextAlignSpec::Start => {
            if is_rtl {
                Align::Right
            } else {
                Align::Left
            }
        }
        TextAlignSpec::End => {
            if is_rtl {
                Align::Left
            } else {
                Align::Right
            }
        }
    };
    let default_attrs = Attrs::new()
        .family(family)
        .weight(weight)
        .color(default_color);
    if spans.is_empty() {
        let emoji_fam = if font_family.is_none() && content.chars().any(is_emoji_char) {
            find_color_emoji_family(font_system)
        } else {
            None
        };
        if let Some(efam) = emoji_fam {
            let mut auto_spans: Vec<(&str, Attrs)> = Vec::new();
            let mut run_start = 0usize;
            let mut cur_is_emoji: Option<bool> = None;
            for (idx, ch) in content.char_indices() {
                let em = is_emoji_char(ch);
                match cur_is_emoji {
                    Some(prev) if prev != em => {
                        let a = if prev {
                            default_attrs.family(Family::Name(efam))
                        } else {
                            default_attrs
                        };
                        auto_spans.push((&content[run_start..idx], a));
                        run_start = idx;
                        cur_is_emoji = Some(em);
                    }
                    None => cur_is_emoji = Some(em),
                    _ => {}
                }
            }
            if run_start < content.len() {
                let a = if cur_is_emoji.unwrap_or(false) {
                    default_attrs.family(Family::Name(efam))
                } else {
                    default_attrs
                };
                auto_spans.push((&content[run_start..], a));
            }
            buffer.set_rich_text(font_system, auto_spans, default_attrs, Shaping::Advanced);
        } else {
            buffer.set_text(font_system, content, default_attrs, Shaping::Advanced);
        }
    } else {
        let mut rich_spans = Vec::with_capacity(spans.len());
        for sp in spans {
            let mut a = default_attrs;
            if let Some(fam) = sp.font_family.as_deref() {
                a = a.family(Family::Name(fam));
            }
            if let Some(w) = sp.font_weight {
                a = a.weight(Weight(w.to_u16()));
            }
            if let Some(fs) = sp.font_size {
                let sfs = (fs * scale).max(1.0);
                let slh = (resolve_line_height(fs, line_height) * scale).max(1.0);
                a = a.metrics(Metrics::new(sfs, slh));
            }
            if let Some(col_hex) = sp.color.as_deref() {
                let c = parse_hex_color(col_hex, opacity)?;
                a = a.color(CosmicColor::rgba(
                    (c.red() * 255.0) as u8,
                    (c.green() * 255.0) as u8,
                    (c.blue() * 255.0) as u8,
                    (c.alpha() * 255.0) as u8,
                ));
            }
            rich_spans.push((sp.text.as_str(), a));
        }
        buffer.set_rich_text(font_system, rich_spans, default_attrs, Shaping::Advanced);
    }
    for line in buffer.lines.iter_mut() {
        line.set_align(Some(align));
    }
    buffer.shape_until_scroll(font_system, false);
    Ok(buffer)
}

#[allow(clippy::too_many_arguments)]
pub(in super::super) fn measure_text_size_and_lines(
    font_system: &mut FontSystem,
    content: &str,
    spans: &[TextSpan],
    font_size: f32,
    line_height: Option<f32>,
    letter_spacing: f32,
    font_family: Option<&str>,
    font_weight: FontWeightSpec,
    max_width: Option<f32>,
    scale: f32,
) -> (f32, f32, usize) {
    let key = {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut feed = |bytes: &[u8]| {
            for &b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        };
        feed(&(font_system.db().faces().count() as u64).to_le_bytes());
        feed(content.as_bytes());
        feed(&[0xff]);
        for sp in spans {
            feed(sp.text.as_bytes());
            feed(&[0xfe]);
            if let Some(fw) = sp.font_weight {
                feed(&fw.to_u16().to_le_bytes());
            }
            if let Some(ref ff) = sp.font_family {
                feed(ff.as_bytes());
            }
            feed(&[0xfd]);
            feed(&sp.font_size.map(f32::to_bits).unwrap_or(0).to_le_bytes());
        }
        feed(&font_size.to_bits().to_le_bytes());
        feed(&line_height.map(f32::to_bits).unwrap_or(0).to_le_bytes());
        feed(&letter_spacing.to_bits().to_le_bytes());
        if let Some(ff) = font_family {
            feed(ff.as_bytes());
        }
        feed(&font_weight.to_u16().to_le_bytes());
        feed(
            &max_width
                .map(f32::to_bits)
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        );
        feed(&scale.to_bits().to_le_bytes());
        h
    };
    if let Some(cached) = THREAD_TEXT_MEASURE_CACHE.with(|c| c.borrow().get(&key).copied()) {
        return cached;
    }

    let lh = resolve_line_height(font_size, line_height) * scale;
    let Ok(buffer) = build_text_buffer(
        font_system,
        content,
        spans,
        font_size,
        line_height,
        font_family,
        font_weight,
        TextAlignSpec::Left,
        TextDirectionSpec::Auto,
        CosmicColor::rgba(255, 255, 255, 255),
        1.0,
        max_width,
        None,
        scale,
    ) else {
        return (0.0, lh.ceil(), 1);
    };

    let ls = letter_spacing * scale;
    let mut max_w: f32 = 0.0;
    let mut line_count: usize = 0;
    for run in buffer.layout_runs() {
        let extra = (run.glyphs.len().saturating_sub(1) as f32) * ls.max(0.0);
        max_w = max_w.max((run.line_w + extra).max(0.0));
        line_count += 1;
    }
    if line_count == 0 {
        line_count = 1;
    }
    let measured = (max_w.ceil(), (line_count as f32 * lh).ceil(), line_count);
    THREAD_TEXT_MEASURE_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= MAX_TEXT_MEASURE_CACHE_ENTRIES {
            map.clear();
        }
        map.insert(key, measured);
    });
    measured
}

#[allow(clippy::too_many_arguments)]
pub(in super::super) fn measure_text_size(
    font_system: &mut FontSystem,
    content: &str,
    spans: &[TextSpan],
    font_size: f32,
    line_height: Option<f32>,
    letter_spacing: f32,
    font_family: Option<&str>,
    font_weight: FontWeightSpec,
    max_width: Option<f32>,
    scale: f32,
) -> (f32, f32) {
    let (w, h, _) = measure_text_size_and_lines(
        font_system,
        content,
        spans,
        font_size,
        line_height,
        letter_spacing,
        font_family,
        font_weight,
        max_width,
        scale,
    );
    (w, h)
}

pub(in super::super) fn resolve_text_box_width(
    layout_override: Option<LayoutBox>,
    effective_max_w: Option<f32>,
    measured_w: f32,
    text_align: TextAlignSpec,
) -> f32 {
    if let Some(b) = layout_override {
        b.w
    } else {
        match text_align {
            TextAlignSpec::Center | TextAlignSpec::Right => effective_max_w.unwrap_or(measured_w),
            _ => measured_w.min(effective_max_w.unwrap_or(measured_w)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_line_height;

    #[test]
    fn test_resolve_line_height_multiplier_and_pixels() {
        assert!((resolve_line_height(40.0, None) - 50.0).abs() < 1e-4);
        assert!((resolve_line_height(40.0, Some(1.0)) - 40.0).abs() < 1e-4);
        assert!((resolve_line_height(40.0, Some(1.35)) - 54.0).abs() < 1e-4);
        assert!((resolve_line_height(40.0, Some(56.0)) - 56.0).abs() < 1e-4);
    }
}
