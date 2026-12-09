use tiny_skia::BlendMode as SkiaBlendMode;

use crate::schema::BlendModeSpec;

mod blur_shadow;
mod pose;
mod surface;
mod warp;

pub(super) use blur_shadow::{
    build_shadow_pixmap_cropped, clear_pixmap_rect, combine_shadow_and_foreground,
    crop_pixmap_padded, fast_blur_1d_rgba, fast_blur_rgba, find_alpha_bounds,
    hash_silhouette_alpha,
};
pub(super) use pose::{
    can_use_blur_cache, finished_cursor_blink_signature, is_extrinsic_pose_prop,
    layer_base_opacity, layer_pose_offset_and_scale, set_layer_base_scale, set_layer_opacity,
};
pub(super) use surface::{apply_surface_effects_cropped, splitmix64};
pub(super) use warp::{apply_wave_warp, warp_perspective_3d_cropped};

pub(super) fn map_blend_mode(mode: BlendModeSpec) -> SkiaBlendMode {
    match mode {
        BlendModeSpec::Normal => SkiaBlendMode::SourceOver,
        BlendModeSpec::Multiply => SkiaBlendMode::Multiply,
        BlendModeSpec::Screen => SkiaBlendMode::Screen,
        BlendModeSpec::Overlay => SkiaBlendMode::Overlay,
        BlendModeSpec::Darken => SkiaBlendMode::Darken,
        BlendModeSpec::Lighten => SkiaBlendMode::Lighten,
        BlendModeSpec::ColorDodge => SkiaBlendMode::ColorDodge,
        BlendModeSpec::ColorBurn => SkiaBlendMode::ColorBurn,
        BlendModeSpec::HardLight => SkiaBlendMode::HardLight,
        BlendModeSpec::SoftLight => SkiaBlendMode::SoftLight,
        BlendModeSpec::Difference => SkiaBlendMode::Difference,
        BlendModeSpec::Exclusion => SkiaBlendMode::Exclusion,
    }
}
