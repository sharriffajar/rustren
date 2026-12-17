use glam::{Mat4, Vec3, Vec4};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QaStatus {
    Safe,
    OutOfBounds,
    BehindCamera,
    TooSmall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectQaReport {
    pub name: String,
    pub frame: u32,
    pub time_s: f32,
    pub status: QaStatus,
    pub screen_min: [f32; 2],
    pub screen_max: [f32; 2],
    /// Exact 2D pixel center for pinning rustren HTML/SVG callout leader lines
    pub anchor_px: [f32; 2],
    pub viewport_coverage_pct: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneQaSummary {
    pub width: u32,
    pub height: u32,
    pub passed: bool,
    pub issues: Vec<String>,
    pub samples: Vec<ObjectQaReport>,
}

/// Projects an axis-aligned local bounding box through `model` and `vp` to check 2D screen framing.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_object_qa(
    name: &str,
    frame: u32,
    time_s: f32,
    local_min: Vec3,
    local_max: Vec3,
    model: Mat4,
    vp: Mat4,
    width: u32,
    height: u32,
) -> ObjectQaReport {
    let corners = [
        Vec3::new(local_min.x, local_min.y, local_min.z),
        Vec3::new(local_max.x, local_min.y, local_min.z),
        Vec3::new(local_min.x, local_max.y, local_min.z),
        Vec3::new(local_max.x, local_max.y, local_min.z),
        Vec3::new(local_min.x, local_min.y, local_max.z),
        Vec3::new(local_max.x, local_min.y, local_max.z),
        Vec3::new(local_min.x, local_max.y, local_max.z),
        Vec3::new(local_max.x, local_max.y, local_max.z),
    ];

    let w = width as f32;
    let h = height as f32;
    let mvp = vp * model;

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut all_behind = true;

    for c in corners {
        let clip: Vec4 = mvp * Vec4::new(c.x, c.y, c.z, 1.0);
        if clip.w > 0.001 {
            all_behind = false;
            let ndc = clip.truncate() / clip.w;
            let sx = (ndc.x * 0.5 + 0.5) * w;
            let sy = (-ndc.y * 0.5 + 0.5) * h;
            min_x = min_x.min(sx);
            min_y = min_y.min(sy);
            max_x = max_x.max(sx);
            max_y = max_y.max(sy);
        }
    }

    let center_local = (local_min + local_max) * 0.5;
    let c_clip = mvp * Vec4::new(center_local.x, center_local.y, center_local.z, 1.0);
    let anchor_px = if c_clip.w > 0.001 {
        let ndc = c_clip.truncate() / c_clip.w;
        [
            ((ndc.x * 0.5 + 0.5) * w),
            ((-ndc.y * 0.5 + 0.5) * h),
        ]
    } else {
        [-1.0, -1.0]
    };

    if all_behind {
        return ObjectQaReport {
            name: name.to_string(),
            frame,
            time_s,
            status: QaStatus::BehindCamera,
            screen_min: [0.0, 0.0],
            screen_max: [0.0, 0.0],
            anchor_px,
            viewport_coverage_pct: 0.0,
        };
    }

    let bw = (max_x - min_x).max(0.0);
    let bh = (max_y - min_y).max(0.0);
    let cov = (bw * bh) / (w * h) * 100.0;

    let margin = 4.0;
    let status = if min_x < -margin || min_y < -margin || max_x > w + margin || max_y > h + margin {
        QaStatus::OutOfBounds
    } else if cov < 0.35 {
        QaStatus::TooSmall
    } else {
        QaStatus::Safe
    };

    ObjectQaReport {
        name: name.to_string(),
        frame,
        time_s,
        status,
        screen_min: [min_x, min_y],
        screen_max: [max_x, max_y],
        anchor_px,
        viewport_coverage_pct: (cov * 100.0).round() / 100.0,
    }
}
