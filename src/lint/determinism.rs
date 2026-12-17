use std::path::Path;

use super::LintWarning;
use crate::schema::{Layer, LayerKind, RepeatMode, RepeatSpec, Scene};

fn is_remote(src: &str) -> bool {
    src.starts_with("http://") || src.starts_with("https://")
}

/// Flag scene patterns that can hurt cross-machine determinism (network assets,
/// system font fallbacks, or infinite repeat cycles).
#[cfg(test)]
pub fn collect_determinism_warnings(scene: &Scene) -> Vec<String> {
    collect_determinism_warnings_structured(scene)
        .into_iter()
        .map(|w| w.to_text())
        .collect()
}

/// Structured variant of determinism checks.
pub fn collect_determinism_warnings_structured(scene: &Scene) -> Vec<LintWarning> {
    let mut out = Vec::new();
    let mut has_text = false;
    for (i, audio) in scene.audio.iter().enumerate() {
        if is_remote(&audio.src) {
            out.push(LintWarning::new(
                "determinism_remote_url",
                format!("audio[{i}]"),
                format!("determinism: audio[{i}] uses remote URL '{}'", audio.src),
                Some("use a local asset path for deterministic renders".to_string()),
            ));
        }
    }
    collect_layer_determinism(&scene.layers, "layers", &mut has_text, &mut out);
    if has_text && scene.fonts.is_empty() {
        out.push(LintWarning::new(
            "determinism_system_fonts",
            "fonts",
            "determinism: fonts[] is empty; text rendering relies on host system fonts",
            Some("bundle the fonts used by text layers in fonts[]".to_string()),
        ));
    }
    out
}

fn collect_layer_determinism(
    layers: &[Layer],
    prefix: &str,
    has_text: &mut bool,
    out: &mut Vec<LintWarning>,
) {
    for (i, layer) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        for (ai, anim) in layer.animations.iter().enumerate() {
            if matches!(anim.repeat, Some(RepeatSpec::Mode(RepeatMode::Infinite))) {
                out.push(LintWarning::new(
                    "determinism_infinite_repeat",
                    format!("{path}.animations[{ai}]"),
                    format!(
                        "determinism: {path}.animations[{ai}] uses repeat='infinite' (unbounded cycle)"
                    ),
                    Some("use a finite repeat count for deterministic output".to_string()),
                ));
            }
        }
        match &layer.kind {
            LayerKind::Text { .. } => *has_text = true,
            LayerKind::Image { src, .. }
            | LayerKind::Video { src, .. }
            | LayerKind::Three { src, .. }
            | LayerKind::Svg { src, .. }
                if is_remote(src) =>
            {
                out.push(LintWarning::new(
                    "determinism_remote_url",
                    path.clone(),
                    format!("determinism: {path} uses remote URL '{src}'"),
                    Some("use a local asset path for deterministic renders".to_string()),
                ));
            }
            LayerKind::Container { children, .. } => {
                collect_layer_determinism(children, &format!("{path}.children"), has_text, out);
            }
            _ => {}
        }
    }
}

fn check_asset_exists(
    src: &str,
    path: String,
    kind: &str,
    field_label: &str,
    base_dir: Option<&Path>,
    out: &mut Vec<LintWarning>,
) {
    if src.trim().is_empty() || is_remote(src) || src.trim_start().starts_with('<') {
        return;
    }
    let resolved = crate::assets::resolve_local_asset(src, base_dir);
    if !resolved.exists() {
        out.push(LintWarning::new(
            "missing_asset",
            path,
            format!("{kind} not found: {}", resolved.display()),
            Some(format!(
                "create the file or fix the {field_label} path for {src}"
            )),
        ));
    }
}

/// Check that local (non-URL) assets referenced by the scene exist on disk.
pub fn check_local_assets(scene: &Scene, base_dir: Option<&Path>) -> Vec<LintWarning> {
    let mut out = Vec::new();
    for (i, font) in scene.fonts.iter().enumerate() {
        check_asset_exists(font, format!("fonts[{i}]"), "font file", "src", base_dir, &mut out);
    }
    for (i, audio) in scene.audio.iter().enumerate() {
        check_asset_exists(&audio.src, format!("audio[{i}]"), "audio file", "src", base_dir, &mut out);
    }
    check_layer_assets(&scene.layers, "layers", base_dir, &mut out);
    out
}

fn check_layer_assets(
    layers: &[Layer],
    prefix: &str,
    base_dir: Option<&Path>,
    out: &mut Vec<LintWarning>,
) {
    for (i, layer) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        let asset = match &layer.kind {
            LayerKind::Image { src, .. } => Some((src.as_str(), "image")),
            LayerKind::Svg { src, .. } => Some((src.as_str(), "svg")),
            LayerKind::Video { src, .. } => Some((src.as_str(), "video")),
            LayerKind::Three { src, .. } => Some((src.as_str(), "three")),
            LayerKind::Lottie { src, .. } => Some((src.as_str(), "lottie")),
            LayerKind::Caption { src: Some(src), .. } => Some((src.as_str(), "caption")),
            LayerKind::Waveform { audio_src: Some(src), .. } => Some((src.as_str(), "waveform audio")),
            LayerKind::Scene3d { src, .. } => Some((src.as_str(), "3D scene")),
            #[cfg(feature = "exp-3d")]
            LayerKind::Mesh3d { src: Some(src), .. } => Some((src.as_str(), "3D model")),
            LayerKind::Container { children, .. } => {
                check_layer_assets(children, &format!("{path}.children"), base_dir, out);
                None
            }
            _ => None,
        };
        if let Some((src, kind)) = asset {
            check_asset_exists(src, path.clone(), kind, "src", base_dir, out);
        }
        #[cfg(feature = "exp-3d")]
        if let LayerKind::Mesh3d { texture: Some(texture), .. } = &layer.kind {
            check_asset_exists(texture, path, "mesh texture", "texture", base_dir, out);
        }
    }
}
