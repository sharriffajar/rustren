//! Minimal zero-dependency GLB TRS animation evaluator for Jolteon scenes.
//!
//! Parses the glTF JSON/BIN chunks directly, evaluates node TRS channels
//! (STEP / LINEAR / CUBICSPLINE), composes the hierarchy, and maps each glTF
//! node with a mesh onto the matching Jolteon `SceneObject` order produced by
//! `jolteon_cpu::loaders::load_scene_path`.

use jolteon_ir::{Mat4, Vec3};
use serde_json::Value;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interp {
    Step,
    Linear,
    CubicSpline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathKind {
    Translation,
    Rotation,
    Scale,
}

struct NodeBase {
    name: String,
    translation: Vec3,
    rotation: [f32; 4],
    scale: Vec3,
    matrix: Option<Mat4>,
    children: Vec<usize>,
    has_mesh: bool,
}

struct ChannelSampler {
    node: usize,
    path: PathKind,
    keys: Vec<f32>,
    values: Vec<f32>,
    comps: usize,
    interp: Interp,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NodeDelta {
    pub translation: Vec3,
    pub rotation_deg: Vec3,
    pub scale: Vec3,
}

pub struct GltfAnimator {
    nodes: Vec<NodeBase>,
    roots: Vec<usize>,
    channels: Vec<ChannelSampler>,
    pub object_nodes: Vec<usize>,
}

impl GltfAnimator {
    pub fn from_path(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("read glb '{}': {e}", path.display()))?;
        Self::from_glb_bytes(&bytes)
    }

    pub fn from_glb_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 12 || &bytes[0..4] != b"glTF" {
            return Err("not a GLB container".into());
        }
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if version != 2 {
            return Err(format!("unsupported GLB version {version}"));
        }
        let mut pos = 12usize;
        let mut json: Option<Value> = None;
        let mut bin: Vec<u8> = Vec::new();
        while pos + 8 <= bytes.len() {
            let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            let start = pos + 8;
            let end = start
                .checked_add(len)
                .ok_or_else(|| "GLB chunk overflow".to_string())?;
            if end > bytes.len() {
                return Err("truncated GLB chunk".into());
            }
            match kind {
                0x4E4F_534A => {
                    json = Some(
                        serde_json::from_slice(&bytes[start..end])
                            .map_err(|e| format!("invalid glTF JSON: {e}"))?,
                    );
                }
                0x004E_4942 => bin = bytes[start..end].to_vec(),
                _ => {}
            }
            pos = end;
        }
        let json = json.ok_or_else(|| "GLB missing JSON chunk".to_string())?;
        Self::from_parsed_json(&json, &bin)
    }

    fn from_parsed_json(root: &Value, bin: &[u8]) -> Result<Self, String> {
        let nodes_j = root
            .get("nodes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let meshes_len = root
            .get("meshes")
            .and_then(Value::as_array)
            .map_or(0, |m| m.len());

        let mut nodes = Vec::with_capacity(nodes_j.len());
        for nj in &nodes_j {
            let matrix = nj.get("matrix").and_then(Value::as_array).and_then(|a| {
                if a.len() != 16 {
                    return None;
                }
                let mut cols = [[0.0f32; 4]; 4];
                for c in 0..4 {
                    for r in 0..4 {
                        cols[c][r] = a[c * 4 + r].as_f64()? as f32;
                    }
                }
                Some(Mat4 { cols })
            });
            let translation = vec3_field(nj.get("translation"));
            let rotation = nj
                .get("rotation")
                .and_then(Value::as_array)
                .and_then(|a| {
                    (a.len() == 4).then(|| {
                        [
                            a[0].as_f64().unwrap_or(0.0) as f32,
                            a[1].as_f64().unwrap_or(0.0) as f32,
                            a[2].as_f64().unwrap_or(0.0) as f32,
                            a[3].as_f64().unwrap_or(1.0) as f32,
                        ]
                    })
                })
                .unwrap_or([0.0, 0.0, 0.0, 1.0]);
            let scale = nj
                .get("scale")
                .and_then(Value::as_array)
                .and_then(|a| {
                    (a.len() == 3).then(|| {
                        Vec3::new(
                            a[0].as_f64().unwrap_or(1.0) as f32,
                            a[1].as_f64().unwrap_or(1.0) as f32,
                            a[2].as_f64().unwrap_or(1.0) as f32,
                        )
                    })
                })
                .unwrap_or(Vec3::ONE);
            let children = nj
                .get("children")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_u64().map(|n| n as usize))
                        .collect()
                })
                .unwrap_or_default();
            let has_mesh = nj.get("mesh").and_then(Value::as_u64).is_some();
            let name = nj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            nodes.push(NodeBase {
                name,
                translation,
                rotation,
                scale,
                matrix,
                children,
                has_mesh,
            });
        }

        let mut has_parent = vec![false; nodes.len()];
        for node in &nodes {
            for &c in &node.children {
                if c < has_parent.len() {
                    has_parent[c] = true;
                }
            }
        }
        let roots: Vec<usize> = (0..nodes.len()).filter(|&i| !has_parent[i]).collect();

        // Replicate jolteon-cpu loader object creation order (depth-first root order,
        // only nodes with a valid mesh index become SceneObjects).
        let mut object_nodes = Vec::new();
        fn collect_objects(
            ni: usize,
            nodes: &[NodeBase],
            meshes_len: usize,
            out: &mut Vec<usize>,
            visited: &mut Vec<bool>,
        ) {
            if ni >= nodes.len() || visited[ni] {
                return;
            }
            visited[ni] = true;
            if nodes[ni].has_mesh && meshes_len > 0 {
                out.push(ni);
            }
            for &c in &nodes[ni].children {
                collect_objects(c, nodes, meshes_len, out, visited);
            }
        }
        let mut visited = vec![false; nodes.len()];
        for &r in &roots {
            collect_objects(r, &nodes, meshes_len, &mut object_nodes, &mut visited);
        }

        let mut channels = Vec::new();
        if let Some(anims) = root.get("animations").and_then(Value::as_array) {
            for anim in anims {
                let samplers_j = anim
                    .get("samplers")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let Some(channels_j) = anim.get("channels").and_then(Value::as_array) else {
                    continue;
                };
                for ch in channels_j {
                    let Some(sampler_idx) = ch
                        .get("sampler")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize)
                    else {
                        continue;
                    };
                    let Some(sampler_j) = samplers_j.get(sampler_idx) else {
                        continue;
                    };
                    let Some(target) = ch.get("target") else {
                        continue;
                    };
                    let Some(node_idx) = target
                        .get("node")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize)
                    else {
                        continue;
                    };
                    if node_idx >= nodes.len() {
                        continue;
                    }
                    let path = match target.get("path").and_then(Value::as_str) {
                        Some("translation") => PathKind::Translation,
                        Some("rotation") => PathKind::Rotation,
                        Some("scale") => PathKind::Scale,
                        _ => continue,
                    };
                    let interp = match sampler_j.get("interpolation").and_then(Value::as_str) {
                        Some("STEP") => Interp::Step,
                        Some("CUBICSPLINE") => Interp::CubicSpline,
                        _ => Interp::Linear,
                    };
                    let Some(input_idx) = sampler_j
                        .get("input")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize)
                    else {
                        continue;
                    };
                    let Some(output_idx) = sampler_j
                        .get("output")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize)
                    else {
                        continue;
                    };
                    let keys = match read_accessor_f32(root, bin, input_idx, 1) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    let comps = match path {
                        PathKind::Rotation => 4,
                        PathKind::Translation | PathKind::Scale => 3,
                    };
                    let values = match read_accessor_f32(root, bin, output_idx, comps) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    if keys.is_empty() {
                        continue;
                    }
                    channels.push(ChannelSampler {
                        node: node_idx,
                        path,
                        keys,
                        values,
                        comps,
                        interp,
                    });
                }
            }
        }

        Ok(Self {
            nodes,
            roots,
            channels,
            object_nodes,
        })
    }

    pub fn is_animated(&self) -> bool {
        !self.channels.is_empty()
    }

    pub fn animation_duration_sec(&self) -> Option<f32> {
        let mut max_t: Option<f32> = None;
        for ch in &self.channels {
            if let Some(&last) = ch.keys.last()
                && last.is_finite()
            {
                max_t = Some(max_t.map_or(last, |cur| cur.max(last)));
            }
        }
        max_t
    }

    /// Return `(node_idx, name, parent_name, has_mesh)` for every node in the glTF hierarchy.
    pub fn node_entries(&self) -> Vec<(usize, String, Option<String>, bool)> {
        let mut parents: Vec<Option<usize>> = vec![None; self.nodes.len()];
        for (pi, node) in self.nodes.iter().enumerate() {
            for &ci in &node.children {
                if ci < parents.len() {
                    parents[ci] = Some(pi);
                }
            }
        }
        self.nodes
            .iter()
            .enumerate()
            .map(|(idx, node)| {
                let parent_name = parents[idx]
                    .and_then(|pi| self.nodes.get(pi))
                    .map(|p| p.name.clone())
                    .filter(|s| !s.is_empty());
                (idx, node.name.clone(), parent_name, node.has_mesh)
            })
            .collect()
    }

    pub fn object_count(&self) -> usize {
        self.object_nodes.len()
    }

    pub fn find_node(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
    }

    /// All loader-created object indices belonging to `node_idx` or any of its descendants.
    pub fn descendant_object_indices(&self, node_idx: usize) -> Vec<usize> {
        let mut stack = vec![node_idx];
        let mut visited = vec![false; self.nodes.len()];
        let mut nodes_in_subtree = Vec::new();
        while let Some(ni) = stack.pop() {
            if ni >= self.nodes.len() || visited[ni] {
                continue;
            }
            visited[ni] = true;
            nodes_in_subtree.push(ni);
            for &c in &self.nodes[ni].children {
                stack.push(c);
            }
        }
        self.object_nodes
            .iter()
            .enumerate()
            .filter_map(|(obj_idx, &ni)| nodes_in_subtree.contains(&ni).then_some(obj_idx))
            .collect()
    }

    /// Compute world matrices including per-node local delta transforms (offset rotation/translation/scale).
    pub fn node_world_matrices_with_deltas(
        &self,
        time_sec: f32,
        deltas: &[(usize, NodeDelta)],
    ) -> Vec<Mat4> {
        let mut translation: Vec<Vec3> = self.nodes.iter().map(|n| n.translation).collect();
        let mut rotation: Vec<[f32; 4]> = self.nodes.iter().map(|n| n.rotation).collect();
        let mut scale: Vec<Vec3> = self.nodes.iter().map(|n| n.scale).collect();
        let mut overridden = vec![false; self.nodes.len()];

        for ch in &self.channels {
            overridden[ch.node] = true;
            match ch.path {
                PathKind::Translation => {
                    let v = sample_vec(ch, time_sec, ch.comps);
                    translation[ch.node] = Vec3::new(v[0], v[1], v[2]);
                }
                PathKind::Rotation => {
                    let v = sample_quat(ch, time_sec);
                    rotation[ch.node] = v;
                }
                PathKind::Scale => {
                    let v = sample_vec(ch, time_sec, ch.comps);
                    scale[ch.node] = Vec3::new(v[0], v[1], v[2]);
                }
            }
        }

        let local_mats: Vec<Mat4> = (0..self.nodes.len())
            .map(|i| {
                let mut local = if let Some(matrix) = self.nodes[i].matrix
                    && !overridden[i]
                {
                    matrix
                } else {
                    Mat4::from_translation(translation[i])
                        * Mat4::from_quat(rotation[i])
                        * Mat4::from_scale(scale[i])
                };
                if let Some(&(_, d)) = deltas.iter().find(|(ni, _)| *ni == i) {
                    local = local
                        * Mat4::from_translation(d.translation)
                        * Mat4::from_euler_deg(
                            d.rotation_deg.x,
                            d.rotation_deg.y,
                            d.rotation_deg.z,
                        )
                        * Mat4::from_scale(d.scale);
                }
                local
            })
            .collect();

        let mut worlds = vec![Mat4::IDENTITY; self.nodes.len()];
        let mut visited = vec![false; self.nodes.len()];
        fn visit(
            ni: usize,
            parent: Mat4,
            nodes: &[NodeBase],
            local: &[Mat4],
            worlds: &mut [Mat4],
            visited: &mut [bool],
        ) {
            if ni >= nodes.len() || visited[ni] {
                return;
            }
            visited[ni] = true;
            let world = parent * local[ni];
            worlds[ni] = world;
            for &c in &nodes[ni].children {
                visit(c, world, nodes, local, worlds, visited);
            }
        }
        let root_parent = Mat4::yup_to_zup();
        for &r in &self.roots {
            visit(
                r,
                root_parent,
                &self.nodes,
                &local_mats,
                &mut worlds,
                &mut visited,
            );
        }
        worlds
    }

    /// Compute transforms for objects in the same order as `jolteon_cpu` created them.
    #[cfg(test)]
    pub fn object_world_matrices(&self, time_sec: f32) -> Vec<Mat4> {
        self.object_world_matrices_with_deltas(time_sec, &[])
    }

    pub fn object_world_matrices_with_deltas(
        &self,
        time_sec: f32,
        deltas: &[(usize, NodeDelta)],
    ) -> Vec<Mat4> {
        let worlds = self.node_world_matrices_with_deltas(time_sec, deltas);
        self.object_nodes
            .iter()
            .map(|&ni| worlds.get(ni).copied().unwrap_or(Mat4::IDENTITY))
            .collect()
    }
}

fn vec3_field(v: Option<&Value>) -> Vec3 {
    v.and_then(Value::as_array)
        .and_then(|a| {
            (a.len() >= 3).then(|| {
                Vec3::new(
                    a[0].as_f64().unwrap_or(0.0) as f32,
                    a[1].as_f64().unwrap_or(0.0) as f32,
                    a[2].as_f64().unwrap_or(0.0) as f32,
                )
            })
        })
        .unwrap_or(Vec3::ZERO)
}

fn read_accessor_f32(
    root: &Value,
    bin: &[u8],
    accessor_idx: usize,
    expected_comps: usize,
) -> Result<Vec<f32>, String> {
    let accessors = root
        .get("accessors")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing accessors".to_string())?;
    let acc = accessors
        .get(accessor_idx)
        .ok_or_else(|| format!("accessor {accessor_idx} out of range"))?;
    let component_type = acc
        .get("componentType")
        .and_then(Value::as_u64)
        .unwrap_or(5126);
    if component_type != 5126 {
        return Err(format!(
            "unsupported animation componentType {component_type}"
        ));
    }
    let count = acc.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
    let acc_type = acc.get("type").and_then(Value::as_str).unwrap_or("SCALAR");
    let comps = match acc_type {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => return Err(format!("unsupported accessor type {acc_type}")),
    };
    if comps != expected_comps {
        return Err(format!(
            "unexpected accessor comps {comps} != {expected_comps}"
        ));
    }
    let bv_idx = acc
        .get("bufferView")
        .and_then(Value::as_u64)
        .ok_or_else(|| "accessor missing bufferView".to_string())? as usize;
    let bvs = root
        .get("bufferViews")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing bufferViews".to_string())?;
    let bv = bvs
        .get(bv_idx)
        .ok_or_else(|| format!("bufferView {bv_idx} out of range"))?;
    let bv_off = bv.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let acc_off = acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let stride = bv
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(comps * 4)
        .max(comps * 4);
    let base = bv_off + acc_off;
    let mut out = Vec::with_capacity(count * comps);
    for i in 0..count {
        let row = base + i * stride;
        for c in 0..comps {
            let off = row + c * 4;
            let end = off + 4;
            let slice = bin
                .get(off..end)
                .ok_or_else(|| "animation accessor out of BIN bounds".to_string())?;
            out.push(f32::from_le_bytes(slice.try_into().unwrap()));
        }
    }
    Ok(out)
}

fn sample_vec(ch: &ChannelSampler, t: f32, comps: usize) -> Vec<f32> {
    let n = ch.keys.len();
    let first_idx = 0usize;
    let last_idx = n.saturating_sub(1);
    if t <= ch.keys[first_idx] {
        return read_output(ch, first_idx, comps, 0);
    }
    if t >= ch.keys[last_idx] {
        return read_output(ch, last_idx, comps, 0);
    }
    let mut lo = 0usize;
    let mut hi = n - 1;
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if ch.keys[mid] <= t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let i0 = lo;
    let i1 = hi;
    let t0 = ch.keys[i0];
    let t1 = ch.keys[i1];
    let dt = (t1 - t0).max(1e-8);
    let u = ((t - t0) / dt).clamp(0.0, 1.0);
    match ch.interp {
        Interp::Step => read_output(ch, i0, comps, 0),
        Interp::Linear => {
            let v0 = read_output(ch, i0, comps, 0);
            let v1 = read_output(ch, i1, comps, 0);
            (0..comps).map(|c| v0[c] + (v1[c] - v0[c]) * u).collect()
        }
        Interp::CubicSpline => {
            let v0 = read_output(ch, i0, comps, 1);
            let v1 = read_output(ch, i1, comps, 1);
            let out_tan = read_output(ch, i0, comps, 2);
            let in_tan = read_output(ch, i1, comps, 0);
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            (0..comps)
                .map(|c| h00 * v0[c] + h10 * dt * out_tan[c] + h01 * v1[c] + h11 * dt * in_tan[c])
                .collect()
        }
    }
}

fn read_output(ch: &ChannelSampler, key_idx: usize, comps: usize, cubic_part: usize) -> Vec<f32> {
    let base = match ch.interp {
        Interp::CubicSpline => (key_idx * 3 + cubic_part) * comps,
        _ => key_idx * comps,
    };
    (0..comps)
        .map(|c| ch.values.get(base + c).copied().unwrap_or(0.0))
        .collect()
}

fn sample_quat(ch: &ChannelSampler, t: f32) -> [f32; 4] {
    let n = ch.keys.len();
    let last = n.saturating_sub(1);
    let mut t0 = ch.keys[0];
    let mut t1 = ch.keys[last];
    let mut v0 = read_output(ch, 0, 4, 0);
    let mut v1 = read_output(ch, last, 4, 0);
    let mut u = 0.0f32;
    if t > t0 && t < t1 {
        let mut lo = 0usize;
        let mut hi = last;
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if ch.keys[mid] <= t {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        t0 = ch.keys[lo];
        t1 = ch.keys[hi];
        u = ((t - t0) / (t1 - t0).max(1e-8)).clamp(0.0, 1.0);
        match ch.interp {
            Interp::Step => {
                v1 = v0.clone();
            }
            Interp::Linear => {
                v0 = read_output(ch, lo, 4, 0);
                v1 = read_output(ch, hi, 4, 0);
            }
            Interp::CubicSpline => {
                let q0 = read_output(ch, lo, 4, 1);
                let q1 = read_output(ch, hi, 4, 1);
                let out_t = read_output(ch, lo, 4, 2);
                let in_t = read_output(ch, hi, 4, 0);
                let dt = (t1 - t0).max(1e-8);
                let u2 = u * u;
                let u3 = u2 * u;
                let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
                let h10 = u3 - 2.0 * u2 + u;
                let h01 = -2.0 * u3 + 3.0 * u2;
                let h11 = u3 - u2;
                let mut q = [0.0f32; 4];
                for c in 0..4 {
                    q[c] = h00 * q0[c] + h10 * dt * out_t[c] + h01 * q1[c] + h11 * dt * in_t[c];
                }
                return normalize_quat(q);
            }
        }
    }
    if u <= 0.0 {
        return normalize_quat([v0[0], v0[1], v0[2], v0[3]]);
    }
    if u >= 1.0 {
        return normalize_quat([v1[0], v1[1], v1[2], v1[3]]);
    }
    let a = [v0[0], v0[1], v0[2], v0[3]];
    let mut b = [v1[0], v1[1], v1[2], v1[3]];
    if dot_quat(a, b) < 0.0 {
        for c in b.iter_mut() {
            *c = -*c;
        }
    }
    let mut out = [0.0f32; 4];
    for c in 0..4 {
        out[c] = a[c] + (b[c] - a[c]) * u;
    }
    normalize_quat(out)
}

fn dot_quat(a: [f32; 4], b: [f32; 4]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

fn normalize_quat(mut q: [f32; 4]) -> [f32; 4] {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len > 1e-12 {
        for c in &mut q {
            *c /= len;
        }
    } else {
        q = [0.0, 0.0, 0.0, 1.0];
    }
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_step_linear_and_cubicspline_channels() {
        let ch = |interp, keys: Vec<f32>, values: Vec<f32>| ChannelSampler {
            node: 0,
            path: PathKind::Translation,
            keys,
            values,
            comps: 3,
            interp,
        };
        let step = ch(
            Interp::Step,
            vec![0.0, 1.0],
            vec![0.0, 0.0, 0.0, 5.0, 0.0, 0.0],
        );
        assert_eq!(sample_vec(&step, 0.5, 3), vec![0.0, 0.0, 0.0]);
        assert_eq!(sample_vec(&step, 1.0, 3), vec![5.0, 0.0, 0.0]);

        let lin = ch(
            Interp::Linear,
            vec![0.0, 2.0],
            vec![0.0, 0.0, 0.0, 10.0, 0.0, 0.0],
        );
        let mid = sample_vec(&lin, 1.0, 3);
        assert!((mid[0] - 5.0).abs() < 1e-5);

        // Cubic spline with zero tangents matches smoothstep between values.
        let cubic = ch(
            Interp::CubicSpline,
            vec![0.0, 1.0],
            vec![
                0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, // key0 in, value, out
                0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, // key1 in, value, out
            ],
        );
        let mid = sample_vec(&cubic, 0.5, 3);
        assert!((mid[0] - 0.5).abs() < 1e-5);
    }
}
