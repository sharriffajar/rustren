use anyhow::{Context, Result, anyhow};
use std::fs;
use std::path::Path;

use crate::schema::CaptionCue;

fn parse_timestamp(raw: &str) -> Option<f32> {
    let clean = raw.split_whitespace().next()?;
    let norm = clean.replace(',', ".");
    let parts: Vec<&str> = norm.split(':').collect();
    let secs = match parts.len() {
        3 => {
            let h: f32 = parts[0].parse().ok()?;
            let m: f32 = parts[1].parse().ok()?;
            let s: f32 = parts[2].parse().ok()?;
            if h < 0.0 || m < 0.0 || s < 0.0 {
                return None;
            }
            h * 3600.0 + m * 60.0 + s
        }
        2 => {
            let m: f32 = parts[0].parse().ok()?;
            let s: f32 = parts[1].parse().ok()?;
            if m < 0.0 || s < 0.0 {
                return None;
            }
            m * 60.0 + s
        }
        _ => return None,
    };
    if secs.is_finite() && secs >= 0.0 {
        Some(secs)
    } else {
        None
    }
}

/// Parse SubRip (`.srt`) content into `CaptionCue` entries.
pub fn parse_srt(input: &str) -> Vec<CaptionCue> {
    let mut cues = Vec::new();
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.len() < 2 {
            continue;
        }
        let timing_idx = if lines[0].contains("-->") {
            0
        } else if lines[1].contains("-->") {
            1
        } else {
            continue;
        };
        let Some((start_s, end_s)) = lines[timing_idx].split_once("-->") else {
            continue;
        };
        let (Some(start_sec), Some(end_sec)) = (parse_timestamp(start_s), parse_timestamp(end_s))
        else {
            continue;
        };
        let text = lines[timing_idx + 1..].join("\n");
        if !text.is_empty() && end_sec > start_sec {
            cues.push(CaptionCue {
                start_sec,
                end_sec,
                text,
                words: Vec::new(),
            });
        }
    }
    cues
}

/// Parse WebVTT (`.vtt`) content into `CaptionCue` entries.
pub fn parse_vtt(input: &str) -> Vec<CaptionCue> {
    let trimmed = input.strip_prefix('\u{feff}').unwrap_or(input);
    let normalized = trimmed.replace("\r\n", "\n").replace('\r', "\n");
    let mut filtered = Vec::new();
    for block in normalized.split("\n\n") {
        let first = block.lines().next().unwrap_or("").trim();
        if first.starts_with("WEBVTT")
            || first.starts_with("NOTE")
            || first.starts_with("STYLE")
            || first.starts_with("REGION")
        {
            continue;
        }
        filtered.push(block);
    }
    parse_srt(&filtered.join("\n\n"))
}

/// Parse `.srt`, `.vtt`, or word-level `.json` caption files.
pub fn parse_caption_file(path: &Path) -> Result<Vec<CaptionCue>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read caption file: {}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "srt" => Ok(parse_srt(&raw)),
        "vtt" => Ok(parse_vtt(&raw)),
        "json" => {
            if let Ok(cues) = serde_json::from_str::<Vec<CaptionCue>>(&raw) {
                return Ok(cues);
            }
            #[derive(serde::Deserialize)]
            struct Wrapper {
                cues: Vec<CaptionCue>,
            }
            let w: Wrapper = serde_json::from_str(&raw).with_context(|| {
                format!(
                    "Invalid caption JSON in {} (expected array of cues or {{\"cues\": [...]}})",
                    path.display()
                )
            })?;
            Ok(w.cues)
        }
        other => Err(anyhow!(
            "Unsupported caption file extension '.{other}' (expected .srt, .vtt, or .json)"
        )),
    }
}

/// Return the active cue at `time_sec`, if any (half-open `[start_sec, end_sec)` so back-to-back cues cut cleanly).
pub fn active_cue_at(cues: &[CaptionCue], time_sec: f32) -> Option<&CaptionCue> {
    cues.iter()
        .find(|c| time_sec >= c.start_sec && time_sec < c.end_sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_srt_and_vtt_and_active_cue() {
        let srt = "1\n00:00:00,500 --> 00:00:02,000\nHalo dunia!\n\n2\n00:00:02,500 --> 00:00:04,250\nBaris satu\nBaris dua\n";
        let cues = parse_srt(srt);
        assert_eq!(cues.len(), 2);
        assert!((cues[0].start_sec - 0.5).abs() < 1e-4);
        assert!((cues[0].end_sec - 2.0).abs() < 1e-4);
        assert_eq!(cues[0].text, "Halo dunia!");
        assert_eq!(cues[1].text, "Baris satu\nBaris dua");
        assert!(active_cue_at(&cues, 0.2).is_none());
        assert_eq!(active_cue_at(&cues, 1.0).unwrap().text, "Halo dunia!");

        let vtt = "WEBVTT\n\n00:01.000 --> 00:03.500\nCaption VTT\n";
        let vtt_cues = parse_vtt(vtt);
        assert_eq!(vtt_cues.len(), 1);
        assert!((vtt_cues[0].start_sec - 1.0).abs() < 1e-4);
        assert!((vtt_cues[0].end_sec - 3.5).abs() < 1e-4);
    }
}
