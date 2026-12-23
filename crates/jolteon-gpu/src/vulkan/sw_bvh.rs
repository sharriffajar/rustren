//! Tier 2 Pure-Compute 2-Level Software BVH (`TLAS` + per-mesh `BLAS`) packed into a single
//! `StructuredBuffer<uint>` for Vulkan 1.1+ GPUs without hardware ray tracing (`VK_KHR_ray_query`).
//!
//! Layout (`u32` words, little-endian):
//! - `0..8`: header `[tlas_node_off, tlas_node_cnt, inst_data_off, inst_cnt, blas_node_off, blas_tri_off, 0, 0]`
//! - `blas_node_off..blas_tri_off`: static per-mesh BLAS BVH2 nodes (`8 u32` = 32 B each)
//! - `blas_tri_off..tlas_node_off`: static local `prim_id` arrays (`1 u32` each)
//! - `tlas_node_off..inst_data_off`: dynamic TLAS BVH2 nodes (`8 u32` = 32 B each)
//! - `inst_data_off..`: dynamic `SwTlasInstance` records in TLAS leaf order (`16 u32` = 64 B each)
//!
//! Because BLAS data lives in the immutable prefix `[8..blas_end_word]`, animated frames rebuild
//! only the tiny TLAS suffix in place with zero BLAS rebuilds and zero GPU buffer reallocations.

use super::{Buffer, Context, Device};
use crate::upload::{BlasMeshDesc, GpuVertex, TlasInstanceDesc};
use jolteon_ir::{Mat4, Vec3};
use std::sync::Arc;

const HEADER_WORDS: usize = 8;
const NODE_WORDS: usize = 8;
const INST_WORDS: usize = 16;
const LEAF_BIT: u32 = 0x8000_0000;
const BLAS_LEAF_MAX: usize = 4;
const TLAS_LEAF_MAX: usize = 1;
const MAX_BLAS_DEPTH: usize = 40;
const MAX_TLAS_DEPTH: usize = 26;
const SAH_BINS: usize = 12;

#[derive(Clone, Copy, Debug)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Bounds {
    const EMPTY: Self = Self {
        min: Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY),
        max: Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY),
    };

    #[inline]
    fn grow_point(&mut self, p: Vec3) {
        self.min = Vec3::new(
            self.min.x.min(p.x),
            self.min.y.min(p.y),
            self.min.z.min(p.z),
        );
        self.max = Vec3::new(
            self.max.x.max(p.x),
            self.max.y.max(p.y),
            self.max.z.max(p.z),
        );
    }

    #[inline]
    fn grow_bounds(&mut self, other: Self) {
        self.min = Vec3::new(
            self.min.x.min(other.min.x),
            self.min.y.min(other.min.y),
            self.min.z.min(other.min.z),
        );
        self.max = Vec3::new(
            self.max.x.max(other.max.x),
            self.max.y.max(other.max.y),
            self.max.z.max(other.max.z),
        );
    }

    #[inline]
    fn centroid(self) -> Vec3 {
        Vec3::new(
            0.5 * (self.min.x + self.max.x),
            0.5 * (self.min.y + self.max.y),
            0.5 * (self.min.z + self.max.z),
        )
    }

    #[inline]
    fn surface_area(self) -> f32 {
        let e = self.max - self.min;
        if e.x < 0.0 || e.y < 0.0 || e.z < 0.0 {
            return 0.0;
        }
        2.0 * (e.x * e.y + e.y * e.z + e.z * e.x)
    }

    #[inline]
    fn pad_flat(self) -> Self {
        const EPS: f32 = 1e-5;
        let pad = |lo: f32, hi: f32| {
            if hi - lo < EPS {
                (lo - EPS * 0.5, hi + EPS * 0.5)
            } else {
                (lo, hi)
            }
        };
        let (x0, x1) = pad(self.min.x, self.max.x);
        let (y0, y1) = pad(self.min.y, self.max.y);
        let (z0, z1) = pad(self.min.z, self.max.z);
        Self {
            min: Vec3::new(x0, y0, z0),
            max: Vec3::new(x1, y1, z1),
        }
    }

    #[inline]
    fn transform(self, m: Mat4) -> Self {
        if !self.min.x.is_finite() || !self.max.x.is_finite() {
            return Self::EMPTY;
        }
        let mut out = Self::EMPTY;
        for &x in &[self.min.x, self.max.x] {
            for &y in &[self.min.y, self.max.y] {
                for &z in &[self.min.z, self.max.z] {
                    out.grow_point(m.transform_point(Vec3::new(x, y, z)));
                }
            }
        }
        out.pad_flat()
    }
}

#[derive(Clone, Copy)]
struct BuildItem {
    bounds: Bounds,
    centroid: Vec3,
    payload: u32,
}

#[derive(Clone, Copy)]
struct SwBvhNode {
    min: [f32; 3],
    left_or_first: u32,
    max: [f32; 3],
    right_or_count: u32,
}

impl SwBvhNode {
    #[inline]
    fn write_words(self, out: &mut Vec<u32>) {
        out.push(self.min[0].to_bits());
        out.push(self.min[1].to_bits());
        out.push(self.min[2].to_bits());
        out.push(self.left_or_first);
        out.push(self.max[0].to_bits());
        out.push(self.max[1].to_bits());
        out.push(self.max[2].to_bits());
        out.push(self.right_or_count);
    }
}

#[inline]
fn axis_val(v: Vec3, axis: usize) -> f32 {
    match axis {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

fn build_bvh2(
    items: &mut [BuildItem],
    nodes: &mut Vec<SwBvhNode>,
    ordered_payloads: &mut Vec<u32>,
    leaf_max: usize,
    max_depth: usize,
) -> (u32, Bounds) {
    if items.is_empty() {
        let root = nodes.len() as u32;
        nodes.push(SwBvhNode {
            min: [f32::INFINITY; 3],
            left_or_first: 0,
            max: [f32::NEG_INFINITY; 3],
            right_or_count: LEAF_BIT,
        });
        return (root, Bounds::EMPTY);
    }
    let root = build_bvh2_rec(items, nodes, ordered_payloads, leaf_max, max_depth, 0);
    let b = Bounds {
        min: Vec3::from_array(nodes[root as usize].min),
        max: Vec3::from_array(nodes[root as usize].max),
    };
    (root, b)
}

fn build_bvh2_rec(
    items: &mut [BuildItem],
    nodes: &mut Vec<SwBvhNode>,
    ordered_payloads: &mut Vec<u32>,
    leaf_max: usize,
    max_depth: usize,
    depth: usize,
) -> u32 {
    let mut bounds = Bounds::EMPTY;
    let mut c_bounds = Bounds::EMPTY;
    for item in items.iter() {
        bounds.grow_bounds(item.bounds);
        c_bounds.grow_point(item.centroid);
    }
    let padded = bounds.pad_flat();
    let node_idx = nodes.len() as u32;
    nodes.push(SwBvhNode {
        min: [padded.min.x, padded.min.y, padded.min.z],
        left_or_first: 0,
        max: [padded.max.x, padded.max.y, padded.max.z],
        right_or_count: LEAF_BIT,
    });

    let n = items.len();
    if n <= leaf_max || depth >= max_depth {
        let first = ordered_payloads.len() as u32;
        for item in items.iter() {
            ordered_payloads.push(item.payload);
        }
        nodes[node_idx as usize].left_or_first = first;
        nodes[node_idx as usize].right_or_count = LEAF_BIT | (n as u32);
        return node_idx;
    }

    let c_ext = c_bounds.max - c_bounds.min;
    let split_idx = choose_sah_split(items, bounds, c_bounds, c_ext);
    let (left_slice, right_slice) = items.split_at_mut(split_idx);
    let left_child = build_bvh2_rec(
        left_slice,
        nodes,
        ordered_payloads,
        leaf_max,
        max_depth,
        depth + 1,
    );
    let right_child = build_bvh2_rec(
        right_slice,
        nodes,
        ordered_payloads,
        leaf_max,
        max_depth,
        depth + 1,
    );
    nodes[node_idx as usize].left_or_first = left_child;
    nodes[node_idx as usize].right_or_count = right_child;
    node_idx
}

fn choose_sah_split(
    items: &mut [BuildItem],
    node_bounds: Bounds,
    c_bounds: Bounds,
    c_ext: Vec3,
) -> usize {
    let n = items.len();
    let mut best_axis = 0usize;
    let mut best_split_pos = 0.0f32;
    let mut best_cost = f32::INFINITY;
    let parent_area = node_bounds.surface_area().max(1e-12);

    if n >= 6 {
        for axis in 0..3 {
            let extent = axis_val(c_ext, axis);
            if extent <= 1e-7 {
                continue;
            }
            let c_min = axis_val(c_bounds.min, axis);
            let scale = (SAH_BINS as f32) / extent;
            let mut bin_bounds = [Bounds::EMPTY; SAH_BINS];
            let mut bin_counts = [0u32; SAH_BINS];
            for item in items.iter() {
                let b = (((axis_val(item.centroid, axis) - c_min) * scale) as usize)
                    .min(SAH_BINS - 1);
                bin_counts[b] += 1;
                bin_bounds[b].grow_bounds(item.bounds);
            }

            let mut left_area = [0.0f32; SAH_BINS - 1];
            let mut left_count = [0u32; SAH_BINS - 1];
            let mut acc_b = Bounds::EMPTY;
            let mut acc_c = 0u32;
            for i in 0..(SAH_BINS - 1) {
                acc_b.grow_bounds(bin_bounds[i]);
                acc_c += bin_counts[i];
                left_area[i] = acc_b.surface_area();
                left_count[i] = acc_c;
            }

            let mut right_b = Bounds::EMPTY;
            let mut right_c = 0u32;
            for i in (0..(SAH_BINS - 1)).rev() {
                right_b.grow_bounds(bin_bounds[i + 1]);
                right_c += bin_counts[i + 1];
                if left_count[i] == 0 || right_c == 0 {
                    continue;
                }
                let cost = (left_area[i] * left_count[i] as f32
                    + right_b.surface_area() * right_c as f32)
                    / parent_area;
                if cost < best_cost {
                    best_cost = cost;
                    best_axis = axis;
                    best_split_pos = c_min + extent * ((i + 1) as f32 / SAH_BINS as f32);
                }
            }
        }
    }

    if best_cost.is_finite() {
        let mut i = 0usize;
        let mut j = n;
        while i < j {
            if axis_val(items[i].centroid, best_axis) < best_split_pos {
                i += 1;
            } else {
                j -= 1;
                items.swap(i, j);
            }
        }
        if i > 0 && i < n {
            return i;
        }
    }

    // Fallback: median split along longest centroid extent axis.
    let axis = if c_ext.x >= c_ext.y && c_ext.x >= c_ext.z {
        0
    } else if c_ext.y >= c_ext.z {
        1
    } else {
        2
    };
    let mid = n / 2;
    items.select_nth_unstable_by(mid, |a, b| {
        axis_val(a.centroid, axis).total_cmp(&axis_val(b.centroid, axis))
    });
    mid.max(1).min(n - 1)
}

#[derive(Clone, Copy, Debug)]
struct SwBlasMeta {
    root_node: u32,
    bounds: Bounds,
}

fn pack_blas_prefix(
    verts: &[GpuVertex],
    indices: &[u32],
    meshes: &[BlasMeshDesc],
) -> (Vec<u32>, Vec<SwBlasMeta>, usize) {
    let mut blas_nodes: Vec<SwBvhNode> = Vec::new();
    let mut blas_tris: Vec<u32> = Vec::new();
    let mut metas = Vec::with_capacity(meshes.len());
    let mut items: Vec<BuildItem> = Vec::new();

    for m in meshes {
        items.clear();
        items.reserve(m.tri_count);
        for local_prim in 0..m.tri_count {
            let idx_base = (m.tri_offset + local_prim) * 3;
            let v0 = verts[m.vert_offset + indices[idx_base] as usize].pos_u;
            let v1 = verts[m.vert_offset + indices[idx_base + 1] as usize].pos_u;
            let v2 = verts[m.vert_offset + indices[idx_base + 2] as usize].pos_u;
            let p0 = Vec3::new(v0[0], v0[1], v0[2]);
            let p1 = Vec3::new(v1[0], v1[1], v1[2]);
            let p2 = Vec3::new(v2[0], v2[1], v2[2]);
            let mut b = Bounds::EMPTY;
            b.grow_point(p0);
            b.grow_point(p1);
            b.grow_point(p2);
            items.push(BuildItem {
                bounds: b,
                centroid: b.centroid(),
                payload: local_prim as u32,
            });
        }
        let (root_node, bounds) = build_bvh2(
            &mut items,
            &mut blas_nodes,
            &mut blas_tris,
            BLAS_LEAF_MAX,
            MAX_BLAS_DEPTH,
        );
        metas.push(SwBlasMeta { root_node, bounds });
    }

    let blas_node_off = HEADER_WORDS;
    let blas_tri_off = blas_node_off + blas_nodes.len() * NODE_WORDS;
    let blas_end_word = blas_tri_off + blas_tris.len();

    let mut words = Vec::with_capacity(blas_end_word);
    words.resize(HEADER_WORDS, 0);
    for node in &blas_nodes {
        node.write_words(&mut words);
    }
    words.extend_from_slice(&blas_tris);
    debug_assert_eq!(words.len(), blas_end_word);
    (words, metas, blas_tri_off)
}

fn pack_tlas_suffix(
    blas_metas: &[SwBlasMeta],
    instances: &[TlasInstanceDesc],
) -> (Vec<u32>, usize, usize) {
    let mut items = Vec::with_capacity(instances.len());
    for (inst_id, inst) in instances.iter().enumerate() {
        let Some(meta) = blas_metas.get(inst.blas_index as usize) else {
            continue;
        };
        let world_b = meta.bounds.transform(inst.transform);
        if !world_b.min.x.is_finite() || !world_b.max.x.is_finite() {
            continue;
        }
        items.push(BuildItem {
            bounds: world_b,
            centroid: world_b.centroid(),
            payload: inst_id as u32,
        });
    }

    let mut tlas_nodes: Vec<SwBvhNode> = Vec::with_capacity(items.len().max(1) * 2);
    let mut ordered_inst_ids: Vec<u32> = Vec::with_capacity(items.len());
    let _ = build_bvh2(
        &mut items,
        &mut tlas_nodes,
        &mut ordered_inst_ids,
        TLAS_LEAF_MAX,
        MAX_TLAS_DEPTH,
    );

    let tlas_node_count = tlas_nodes.len();
    let inst_count = ordered_inst_ids.len();
    let mut suffix = Vec::with_capacity(tlas_node_count * NODE_WORDS + inst_count * INST_WORDS);
    for node in &tlas_nodes {
        node.write_words(&mut suffix);
    }

    for &orig_idx in &ordered_inst_ids {
        let inst = &instances[orig_idx as usize];
        let meta = blas_metas[inst.blas_index as usize];
        let inv = inst.transform.inverse();
        let c = inv.cols;
        // Guard against degenerate singular instance matrices.
        let finite = c
            .iter()
            .flat_map(|col| col.iter())
            .all(|v| v.is_finite());
        let rows: [[f32; 4]; 3] = if finite {
            [
                [c[0][0], c[1][0], c[2][0], c[3][0]],
                [c[0][1], c[1][1], c[2][1], c[3][1]],
                [c[0][2], c[1][2], c[2][2], c[3][2]],
            ]
        } else {
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]
        };
        for row in &rows {
            for &f in row {
                suffix.push(f.to_bits());
            }
        }
        suffix.push(meta.root_node);
        suffix.push(inst.mask);
        suffix.push(orig_idx);
        suffix.push(u32::from(inst.opaque));
    }

    (suffix, tlas_node_count, inst_count)
}

#[inline]
fn build_header(
    blas_tri_off: usize,
    blas_end_word: usize,
    tlas_node_count: usize,
    inst_count: usize,
) -> [u32; HEADER_WORDS] {
    let tlas_node_off = blas_end_word;
    let inst_data_off = tlas_node_off + tlas_node_count * NODE_WORDS;
    [
        tlas_node_off as u32,
        tlas_node_count as u32,
        inst_data_off as u32,
        inst_count as u32,
        HEADER_WORDS as u32,
        blas_tri_off as u32,
        0,
        0,
    ]
}

pub(super) struct SwAccelerationStructure {
    buffer: Buffer,
    blas_metas: Vec<SwBlasMeta>,
    blas_tri_off: usize,
    blas_end_word: usize,
}

impl SwAccelerationStructure {
    pub(super) fn build(
        device: &Device,
        verts: &[GpuVertex],
        indices: &[u32],
        meshes: &[BlasMeshDesc],
        instances: &[TlasInstanceDesc],
    ) -> Result<Self, String> {
        if meshes.is_empty() || instances.is_empty() {
            return Err("Vulkan SW-BVH: empty mesh or instance list".into());
        }
        let (mut words, blas_metas, blas_tri_off) = pack_blas_prefix(verts, indices, meshes);
        let blas_end_word = words.len();
        let (tlas_suffix, tlas_node_count, inst_count) = pack_tlas_suffix(&blas_metas, instances);
        let header = build_header(blas_tri_off, blas_end_word, tlas_node_count, inst_count);
        words[..HEADER_WORDS].copy_from_slice(&header);
        words.extend_from_slice(&tlas_suffix);

        // Pre-allocate modest TLAS headroom so animated frames adding/toggling instances
        // update the TLAS suffix in place without reallocating the resident BLAS buffer.
        let headroom_words = (instances.len().max(16) * 2) * (NODE_WORDS * 2 + INST_WORDS);
        let cap_words = words.len().max(blas_end_word + headroom_words);
        let mut buffer = device.new_buffer_empty(cap_words * std::mem::size_of::<u32>())?;
        buffer
            .as_mut_slice::<u32>(words.len())
            .copy_from_slice(&words);

        Ok(Self {
            buffer,
            blas_metas,
            blas_tri_off,
            blas_end_word,
        })
    }

    pub(super) fn rebuild_tlas(
        &mut self,
        device: &Device,
        instances: &[TlasInstanceDesc],
    ) -> Result<(), String> {
        if instances.is_empty() {
            return Err("Vulkan SW-BVH: empty instance list for TLAS rebuild".into());
        }
        let (tlas_suffix, tlas_node_count, inst_count) =
            pack_tlas_suffix(&self.blas_metas, instances);
        let header = build_header(
            self.blas_tri_off,
            self.blas_end_word,
            tlas_node_count,
            inst_count,
        );
        let needed_words = self.blas_end_word + tlas_suffix.len();
        if needed_words * std::mem::size_of::<u32>() <= self.buffer.len_bytes() {
            let dst = self.buffer.as_mut_slice::<u32>(needed_words);
            dst[..HEADER_WORDS].copy_from_slice(&header);
            dst[self.blas_end_word..needed_words].copy_from_slice(&tlas_suffix);
            return Ok(());
        }

        // Grow buffer while preserving resident BLAS prefix verbatim.
        let cap_words = needed_words + instances.len() * (NODE_WORDS * 2 + INST_WORDS);
        let mut next = device.new_buffer_empty(cap_words * std::mem::size_of::<u32>())?;
        {
            let old_prefix = self.buffer.as_slice::<u32>(self.blas_end_word);
            let dst = next.as_mut_slice::<u32>(needed_words);
            dst[..HEADER_WORDS].copy_from_slice(&header);
            dst[HEADER_WORDS..self.blas_end_word].copy_from_slice(&old_prefix[HEADER_WORDS..]);
            dst[self.blas_end_word..needed_words].copy_from_slice(&tlas_suffix);
        }
        self.buffer = next;
        Ok(())
    }

    pub(super) fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub(super) fn context(&self) -> &Arc<Context> {
        &self.buffer.ctx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri_verts(tris: &[[[f32; 3]; 3]]) -> (Vec<GpuVertex>, Vec<u32>) {
        let mut verts = Vec::with_capacity(tris.len() * 3);
        let mut indices = Vec::with_capacity(tris.len() * 3);
        for (i, t) in tris.iter().enumerate() {
            for (k, &p) in t.iter().enumerate() {
                verts.push(GpuVertex {
                    pos_u: [p[0], p[1], p[2], 0.0],
                    attr: [0; 4],
                });
                indices.push((i * 3 + k) as u32);
            }
        }
        (verts, indices)
    }

    #[test]
    fn packs_valid_two_level_sw_bvh_and_refits_tlas_cleanly() {
        let mut tris = Vec::new();
        for i in 0..24 {
            let x = i as f32 * 0.5;
            tris.push([[x, 0.0, 0.0], [x + 0.4, 0.0, 0.0], [x + 0.2, 0.4, 0.0]]);
        }
        let (verts, indices) = tri_verts(&tris);
        let meshes = vec![BlasMeshDesc {
            scene_mesh_idx: 0,
            vert_offset: 0,
            vert_count: verts.len(),
            tri_offset: 0,
            tri_count: tris.len(),
            opaque: true,
        }];
        let (prefix, metas, blas_tri_off) = pack_blas_prefix(&verts, &indices, &meshes);
        assert_eq!(metas.len(), 1);
        assert!(blas_tri_off > HEADER_WORDS);
        assert_eq!(prefix.len(), blas_tri_off + tris.len());

        let instances = vec![
            TlasInstanceDesc {
                transform: Mat4::IDENTITY,
                blas_index: 0,
                mask: 0x01,
                opaque: true,
            },
            TlasInstanceDesc {
                transform: Mat4::from_translation(Vec3::new(0.0, 3.0, -2.0)),
                blas_index: 0,
                mask: 0x05,
                opaque: false,
            },
        ];
        let (suffix, tlas_nodes, inst_count) = pack_tlas_suffix(&metas, &instances);
        assert_eq!(inst_count, 2);
        assert!(tlas_nodes >= 3);
        assert_eq!(suffix.len(), tlas_nodes * NODE_WORDS + inst_count * INST_WORDS);

        let header = build_header(blas_tri_off, prefix.len(), tlas_nodes, inst_count);
        assert_eq!(header[0] as usize, prefix.len());
        assert_eq!(header[1] as usize, tlas_nodes);
        assert_eq!(header[2] as usize, prefix.len() + tlas_nodes * NODE_WORDS);
        assert_eq!(header[3] as usize, inst_count);
        assert_eq!(header[4] as usize, HEADER_WORDS);
        assert_eq!(header[5] as usize, blas_tri_off);
    }
}
