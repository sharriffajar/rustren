use std::borrow::Cow;

use crate::animation::apply_easing;
use crate::schema::{DynamicTextSpec, Layer};

use super::super::layout::effective_end_sec;

pub(in super::super) fn resolve_dynamic_text<'a>(
    layer: &Layer,
    content: &'a str,
    dynamic: Option<&DynamicTextSpec>,
    time_sec: f32,
    scene_duration: f32,
) -> Cow<'a, str> {
    let Some(spec) = dynamic else {
        return Cow::Borrowed(content);
    };
    let layer_end = effective_end_sec(layer, scene_duration);
    match spec {
        DynamicTextSpec::Typewriter {
            text,
            start_sec,
            end_sec,
            cursor,
        } => {
            let s = start_sec.unwrap_or(layer.start_sec);
            let e = end_sec.unwrap_or(layer_end);
            let p = if e > s {
                ((time_sec - s) / (e - s)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let total_chars = text.chars().count();
            let take_n = ((total_chars as f32) * p).round() as usize;
            let mut out: String = text.chars().take(take_n).collect();
            if let Some(cur) = cursor
                && (p < 1.0 || ((time_sec * 2.0) as u32).is_multiple_of(2))
            {
                out.push_str(cur);
            }
            Cow::Owned(out)
        }
        DynamicTextSpec::Counter {
            from,
            to,
            decimals,
            prefix,
            suffix,
            start_sec,
            end_sec,
            easing,
        } => {
            let s = start_sec.unwrap_or(layer.start_sec);
            let e = end_sec.unwrap_or(layer_end);
            let raw_p = if e > s {
                ((time_sec - s) / (e - s)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let p = apply_easing(raw_p, *easing);
            let val = from + (to - from) * p;
            Cow::Owned(format!(
                "{prefix}{val:.decimals$}{suffix}",
                decimals = *decimals
            ))
        }
        DynamicTextSpec::Timecode { format, offset_sec } => {
            let t = (time_sec + *offset_sec).max(0.0);
            let total_secs = t.floor() as u32;
            let mins = total_secs / 60;
            let secs = total_secs % 60;
            let centis = ((t - t.floor()) * 100.0).floor() as u32;
            let fmt = format.to_ascii_lowercase();
            let s = if fmt == "mm:ss.cc" || fmt == "mm:ss:cc" {
                format!("{mins:02}:{secs:02}.{centis:02}")
            } else if fmt == "hh:mm:ss" {
                let hrs = mins / 60;
                let m = mins % 60;
                format!("{hrs:02}:{m:02}:{secs:02}")
            } else {
                format!("{mins:02}:{secs:02}")
            };
            Cow::Owned(s)
        }
    }
}
