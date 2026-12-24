//! Fast zero-render introspection for `.glb`/`.gltf` 3D assets (`rustren inspect-glb`).
//!
//! Exposes exact node names (for `node_transforms`, `node_visible`, `node_emissive`),
//! triangle budgets, material names, glTF animation duration, and world-space bounds
//! in milliseconds so AI agents never need to guess or reverse-engineer generator scripts.

use super::gltf_anim::GltfAnimator;
use jolteon_cpu::loaders::load_scene_path;
use jolteon_ir::Aabb;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct GlbBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub size: [f32; 3],
    pub center: [f32; 3],
}

#[derive(Debug, Clone, Serialize)]
pub struct GlbNodeSummary {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub has_mesh: bool,
    pub object_count: usize,
    pub triangles: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<GlbBounds>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlbInspectReport {
    pub ok: bool,
    pub file: String,
    pub total_nodes: usize,
    pub total_objects: usize,
    pub total_meshes: usize,
    pub total_triangles: usize,
    pub total_materials: usize,
    pub has_embedded_camera: bool,
    pub has_gltf_animations: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animation_duration_sec: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<GlbBounds>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    pub nodes: Vec<GlbNodeSummary>,
}

fn round3(v: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    (v * 1000.0).round() / 1000.0
}

fn aabb_to_bounds(b: &Aabb) -> Option<GlbBounds> {
    if !b.is_valid() {
        return None;
    }
    let ext = b.extent();
    let ctr = b.center();
    Some(GlbBounds {
        min: [round3(b.min.x), round3(b.min.y), round3(b.min.z)],
        max: [round3(b.max.x), round3(b.max.y), round3(b.max.z)],
        size: [round3(ext.x), round3(ext.y), round3(ext.z)],
        center: [round3(ctr.x), round3(ctr.y), round3(ctr.z)],
    })
}

fn collect_object_stats(
    scene: &jolteon_ir::Scene,
    obj_indices: &[usize],
) -> (usize, Vec<String>, Option<GlbBounds>) {
    let mut tris = 0usize;
    let mut mats = BTreeSet::new();
    let mut acc = Aabb::EMPTY;
    for &oi in obj_indices {
        let Some(obj) = scene.objects.get(oi) else {
            continue;
        };
        if let Some(mesh) = scene.meshes.get(obj.mesh_idx) {
            tris += mesh.indices.len();
            if let Some(ov) = obj.material_override {
                if let Some(m) = scene.materials.get(ov as usize)
                    && !m.name.is_empty()
                {
                    mats.insert(m.name.clone());
                }
            } else {
                for &mi in &mesh.tri_materials {
                    if let Some(m) = scene.materials.get(mi as usize)
                        && !m.name.is_empty()
                    {
                        mats.insert(m.name.clone());
                    }
                }
            }
        }
        let ob = scene.object_bounds(oi);
        if ob.is_valid() {
            acc.grow_aabb(ob);
        }
    }
    (tris, mats.into_iter().collect(), aabb_to_bounds(&acc))
}

pub fn inspect_glb(path: &Path) -> Result<GlbInspectReport, String> {
    let alias = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("scene3d");
    let mut scene = jolteon_ir::Scene::default();
    load_scene_path(&mut scene, path, alias)?;
    let animator = GltfAnimator::from_path(path).ok();

    let total_triangles: usize = scene
        .objects
        .iter()
        .filter_map(|o| scene.meshes.get(o.mesh_idx))
        .map(|m| m.indices.len())
        .sum();
    let materials: Vec<String> = scene
        .materials
        .iter()
        .enumerate()
        .map(|(i, m)| {
            if m.name.is_empty() {
                format!("material_{i}")
            } else {
                m.name.clone()
            }
        })
        .collect();
    let scene_bounds = aabb_to_bounds(&scene.hero_bounds(false, 0));

    let (nodes, has_gltf_animations, animation_duration_sec) = if let Some(anim) = animator {
        let entries = anim.node_entries();
        let mut out = Vec::with_capacity(entries.len());
        for (node_idx, name, parent, has_mesh) in entries {
            let desc_objs = anim.descendant_object_indices(node_idx);
            let (triangles, node_mats, bounds) = collect_object_stats(&scene, &desc_objs);
            let display_name = if name.is_empty() {
                format!("node_{node_idx}")
            } else {
                name
            };
            out.push(GlbNodeSummary {
                name: display_name,
                parent,
                has_mesh,
                object_count: desc_objs.len(),
                triangles,
                materials: node_mats,
                bounds,
            });
        }
        (
            out,
            anim.is_animated(),
            anim.animation_duration_sec().map(round3),
        )
    } else {
        let mut out = Vec::with_capacity(scene.objects.len());
        for (oi, obj) in scene.objects.iter().enumerate() {
            let (triangles, node_mats, bounds) = collect_object_stats(&scene, &[oi]);
            let display_name = if obj.name.is_empty() {
                format!("object_{oi}")
            } else {
                obj.name.clone()
            };
            out.push(GlbNodeSummary {
                name: display_name,
                parent: None,
                has_mesh: true,
                object_count: 1,
                triangles,
                materials: node_mats,
                bounds,
            });
        }
        (out, false, None)
    };

    Ok(GlbInspectReport {
        ok: true,
        file: path.display().to_string(),
        total_nodes: nodes.len(),
        total_objects: scene.objects.len(),
        total_meshes: scene.meshes.len(),
        total_triangles,
        total_materials: scene.materials.len(),
        has_embedded_camera: scene.camera_from_asset,
        has_gltf_animations,
        animation_duration_sec,
        bounds: scene_bounds,
        materials,
        nodes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_glb_lists_showreel_gyro_nodes_and_bounds() {
        let gyro = Path::new("examples/showreel/assets/showreel_gyro.glb");
        if !gyro.exists() {
            return;
        }
        let rep = inspect_glb(gyro).expect("inspect showreel_gyro.glb");
        assert!(rep.ok);
        assert!(rep.total_triangles > 0);
        assert!(rep.bounds.is_some());
        let names: Vec<&str> = rep.nodes.iter().map(|n| n.name.as_str()).collect();
        for expected in ["outer_ring", "mid_ring", "inner_rotor", "energy_core"] {
            assert!(
                names.contains(&expected),
                "missing expected node '{expected}' in {names:?}"
            );
        }
    }
}
