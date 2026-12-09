use super::LintWarning;
use crate::schema::{Layer, LayerKind, Scene};

/// Flag scene patterns that can hurt cross-machine determinism (network assets,
/// system font fallbacks, or infinite repeat cycles).
#[allow(dead_code)]
pub fn collect_determinism_warnings(scene: &Scene) -> Vec<String> {
    collect_determinism_warnings_structured(scene)
        .into_iter()
        .map(|w| w.to_text())
        .collect()
}

/// Structured variant of [`collect_determinism_warnings`].
pub fn collect_determinism_warnings_structured(scene: &Scene) -> Vec<LintWarning> {
    let mut out = Vec::new();
    let mut has_text = false;
    for (i, audio) in scene.audio.iter().enumerate() {
        if audio.src.starts_with("http://") || audio.src.starts_with("https://") {
            let path = format!("audio[{i}]");
            out.push(LintWarning {
                code: "determinism_remote_url",
                path,
                message: format!("determinism: audio[{i}] uses remote URL '{}'", audio.src),
                fix: Some("use a local asset path for deterministic renders".to_string()),
                affected_paths: Vec::new(),
            });
        }
    }
    collect_layer_determinism(&scene.layers, "layers", &mut has_text, &mut out);
    if has_text && scene.fonts.is_empty() {
        out.push(LintWarning {
            code: "determinism_system_fonts",
            path: "fonts".to_string(),
            message: "determinism: fonts[] is empty; text rendering relies on host system fonts"
                .to_string(),
            fix: Some("bundle the fonts used by text layers in fonts[]".to_string()),
            affected_paths: Vec::new(),
        });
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
            if matches!(
                anim.repeat,
                Some(crate::schema::RepeatSpec::Mode(
                    crate::schema::RepeatMode::Infinite
                ))
            ) {
                out.push(LintWarning {
                    code: "determinism_infinite_repeat",
                    path: format!("{path}.animations[{ai}]"),
                    message: format!(
                        "determinism: {path}.animations[{ai}] uses repeat='infinite' (unbounded cycle)"
                    ),
                    fix: Some("use a finite repeat count for deterministic output".to_string()),
                    affected_paths: Vec::new(),
                });
            }
        }
        match &layer.kind {
            LayerKind::Text { .. } => {
                *has_text = true;
            }
            LayerKind::Image { src, .. }
            | LayerKind::Video { src, .. }
            | LayerKind::Svg { src, .. } => {
                if src.starts_with("http://") || src.starts_with("https://") {
                    out.push(LintWarning {
                        code: "determinism_remote_url",
                        path: path.clone(),
                        message: format!("determinism: {path} uses remote URL '{src}'"),
                        fix: Some("use a local asset path for deterministic renders".to_string()),
                        affected_paths: Vec::new(),
                    });
                }
            }
            LayerKind::Container { children, .. } => {
                collect_layer_determinism(children, &format!("{path}.children"), has_text, out);
            }
            _ => {}
        }
    }
}

/// Check that local (non-URL) assets referenced by the scene exist on disk.
/// Remote URLs are left to the render-time download path and are only flagged
/// by [`collect_determinism_warnings_structured`].
pub fn check_local_assets(scene: &Scene, base_dir: Option<&std::path::Path>) -> Vec<LintWarning> {
    fn resolve(src: &str, base_dir: Option<&std::path::Path>) -> std::path::PathBuf {
        crate::assets::resolve_local_asset(src, base_dir)
    }
    fn is_remote(src: &str) -> bool {
        src.starts_with("http://") || src.starts_with("https://")
    }

    let mut out = Vec::new();

    let check = |src: &str, path: String, kind: &'static str, out: &mut Vec<LintWarning>| {
        if src.trim().is_empty() || is_remote(src) || src.trim_start().starts_with('<') {
            return;
        }
        let resolved = resolve(src, base_dir);
        if !resolved.exists() {
            out.push(LintWarning {
                code: "missing_asset",
                path,
                message: format!("{kind} not found: {}", resolved.display()),
                fix: Some(format!("create the file or fix the src path for {src}")),
                affected_paths: Vec::new(),
            });
        }
    };

    for (i, font) in scene.fonts.iter().enumerate() {
        check(font, format!("fonts[{i}]"), "font file", &mut out);
    }
    for (i, audio) in scene.audio.iter().enumerate() {
        check(&audio.src, format!("audio[{i}]"), "audio file", &mut out);
    }
    check_layer_assets(&scene.layers, "layers", base_dir, &mut out);
    out
}

fn check_layer_assets(
    layers: &[Layer],
    prefix: &str,
    base_dir: Option<&std::path::Path>,
    out: &mut Vec<LintWarning>,
) {
    fn resolve(src: &str, base_dir: Option<&std::path::Path>) -> std::path::PathBuf {
        crate::assets::resolve_local_asset(src, base_dir)
    }
    fn is_remote(src: &str) -> bool {
        src.starts_with("http://") || src.starts_with("https://")
    }

    for (i, layer) in layers.iter().enumerate() {
        let path = format!("{prefix}[{i}]");
        let (src, kind): (Option<&str>, &'static str) = match &layer.kind {
            LayerKind::Image { src, .. } => (Some(src), "image"),
            LayerKind::Svg { src, .. } => (Some(src), "svg"),
            LayerKind::Video { src, .. } => (Some(src), "video"),
            LayerKind::Lottie { src, .. } => (Some(src), "lottie"),
            LayerKind::Caption { src: Some(src), .. } => (Some(src), "caption"),
            LayerKind::Waveform {
                audio_src: Some(src),
                ..
            } => (Some(src), "waveform audio"),
            #[cfg(feature = "exp-3d")]
            LayerKind::Mesh3d { src: Some(src), .. } => (Some(src), "3D model"),
            LayerKind::Container { children, .. } => {
                check_layer_assets(children, &format!("{path}.children"), base_dir, out);
                (None, "")
            }
            _ => (None, ""),
        };
        if let Some(src) = src
            && !src.trim().is_empty()
            && !is_remote(src)
            && !src.trim_start().starts_with('<')
        {
            let resolved = resolve(src, base_dir);
            if !resolved.exists() {
                out.push(LintWarning {
                    code: "missing_asset",
                    path: path.clone(),
                    message: format!("{kind} not found: {}", resolved.display()),
                    fix: Some(format!("create the file or fix the src path for {src}")),
                    affected_paths: Vec::new(),
                });
            }
        }

        // `Mesh3d.texture` is a second, independent asset on the same layer.
        #[cfg(feature = "exp-3d")]
        if let LayerKind::Mesh3d {
            texture: Some(texture),
            ..
        } = &layer.kind
            && !texture.trim().is_empty()
            && !is_remote(texture)
        {
            let resolved = resolve(texture, base_dir);
            if !resolved.exists() {
                out.push(LintWarning {
                    code: "missing_asset",
                    path: path.clone(),
                    message: format!("mesh texture not found: {}", resolved.display()),
                    fix: Some(format!(
                        "create the file or fix the texture path for {texture}"
                    )),
                    affected_paths: Vec::new(),
                });
            }
        }
    }
}
