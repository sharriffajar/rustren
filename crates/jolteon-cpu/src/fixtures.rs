//! Procedural Z-up meshes & studio stages so `jolteon` works 100% solo or alongside Forma/Hullyeah.

use jolteon_ir::{Mesh, Vec2, Vec3, PI, TAU};

/// Axis-aligned box centered at origin (`sx × sy × sz`), Z-up with crisp per-face normals & UVs.
pub fn make_box(name: &str, sx: f32, sy: f32, sz: f32) -> Mesh {
    let (hx, hy, hz) = (sx * 0.5, sy * 0.5, sz * 0.5);
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]],
        ),
        (
            [0.0, 0.0, -1.0],
            [
                [-hx, hy, -hz],
                [hx, hy, -hz],
                [hx, -hy, -hz],
                [-hx, -hy, -hz],
            ],
        ),
        (
            [0.0, -1.0, 0.0],
            [
                [-hx, -hy, -hz],
                [hx, -hy, -hz],
                [hx, -hy, hz],
                [-hx, -hy, hz],
            ],
        ),
        (
            [0.0, 1.0, 0.0],
            [[hx, hy, -hz], [-hx, hy, -hz], [-hx, hy, hz], [hx, hy, hz]],
        ),
        (
            [1.0, 0.0, 0.0],
            [[hx, -hy, -hz], [hx, hy, -hz], [hx, hy, hz], [hx, -hy, hz]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [
                [-hx, hy, -hz],
                [-hx, -hy, -hz],
                [-hx, -hy, hz],
                [-hx, hy, hz],
            ],
        ),
    ];
    let uvs_q = [
        Vec2::new(0.0, 0.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(1.0, 1.0),
        Vec2::new(0.0, 1.0),
    ];
    let mut positions = Vec::with_capacity(24);
    let mut normals = Vec::with_capacity(24);
    let mut uvs = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(12);
    for (n, verts) in faces {
        let base = positions.len() as u32;
        for (k, v) in verts.iter().enumerate() {
            positions.push(Vec3::from_array(*v));
            normals.push(Vec3::from_array(n));
            uvs.push(uvs_q[k]);
        }
        indices.push([base, base + 1, base + 2]);
        indices.push([base, base + 2, base + 3]);
    }
    let tri_materials = vec![0; indices.len()];
    let mut m = Mesh {
        name: name.into(),
        positions,
        normals,
        uvs,
        tangents: Vec::new(),
        indices,
        tri_materials,
        bounds: Default::default(),
        ..Default::default()
    };
    m.ensure_tangents();
    m.recompute_bounds();
    m
}

/// UV sphere centered at origin (`radius`, Z-up).
pub fn make_sphere(name: &str, radius: f32, segs: u32, rings: u32) -> Mesh {
    let segs = segs.max(8);
    let rings = rings.max(6);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for iy in 0..=rings {
        let v = iy as f32 / rings as f32;
        let theta = v * PI;
        let (st, ct) = (theta.sin(), theta.cos());
        for ix in 0..=segs {
            let u = ix as f32 / segs as f32;
            let phi = u * TAU;
            let n = Vec3::new(st * phi.cos(), st * phi.sin(), ct);
            positions.push(n * radius);
            normals.push(n);
            uvs.push(Vec2::new(u, v));
        }
    }
    let stride = segs + 1;
    for iy in 0..rings {
        for ix in 0..segs {
            let a = iy * stride + ix;
            let b = a + 1;
            let c = a + stride;
            let d = c + 1;
            if iy > 0 {
                indices.push([a, c, b]);
            }
            if iy + 1 < rings {
                indices.push([b, c, d]);
            }
        }
    }
    let tri_materials = vec![0; indices.len()];
    let mut m = Mesh {
        name: name.into(),
        positions,
        normals,
        uvs,
        tangents: Vec::new(),
        indices,
        tri_materials,
        bounds: Default::default(),
        ..Default::default()
    };
    m.ensure_tangents();
    m.recompute_bounds();
    m
}

/// Z-up cylinder centered at origin (`radius`, `height`).
pub fn make_cylinder(name: &str, radius: f32, height: f32, segs: u32) -> Mesh {
    let segs = segs.max(8);
    let hz = height * 0.5;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();

    // Side wall
    for i in 0..=segs {
        let u = i as f32 / segs as f32;
        let a = u * TAU;
        let (ca, sa) = (a.cos(), a.sin());
        positions.push(Vec3::new(radius * ca, radius * sa, -hz));
        normals.push(Vec3::new(ca, sa, 0.0));
        uvs.push(Vec2::new(u, 0.0));
        positions.push(Vec3::new(radius * ca, radius * sa, hz));
        normals.push(Vec3::new(ca, sa, 0.0));
        uvs.push(Vec2::new(u, 1.0));
    }
    for i in 0..segs {
        let b = i * 2;
        indices.push([b, b + 2, b + 3]);
        indices.push([b, b + 3, b + 1]);
    }
    // Top & bottom caps
    for &(z, nz, flip) in &[(hz, 1.0f32, false), (-hz, -1.0f32, true)] {
        let center_idx = positions.len() as u32;
        positions.push(Vec3::new(0.0, 0.0, z));
        normals.push(Vec3::new(0.0, 0.0, nz));
        uvs.push(Vec2::new(0.5, 0.5));
        let ring_start = positions.len() as u32;
        for i in 0..segs {
            let a = (i as f32 / segs as f32) * TAU;
            let (ca, sa) = (a.cos(), a.sin());
            positions.push(Vec3::new(radius * ca, radius * sa, z));
            normals.push(Vec3::new(0.0, 0.0, nz));
            uvs.push(Vec2::new(0.5 + 0.5 * ca, 0.5 + 0.5 * sa));
        }
        for i in 0..segs {
            let n_i = (i + 1) % segs;
            if flip {
                indices.push([center_idx, ring_start + n_i, ring_start + i]);
            } else {
                indices.push([center_idx, ring_start + i, ring_start + n_i]);
            }
        }
    }
    let tri_materials = vec![0; indices.len()];
    let mut m = Mesh {
        name: name.into(),
        positions,
        normals,
        uvs,
        tangents: Vec::new(),
        indices,
        tri_materials,
        bounds: Default::default(),
        ..Default::default()
    };
    m.ensure_tangents();
    m.recompute_bounds();
    m
}

/// Torus centered at origin in XY plane (`major_r`, `minor_r`).
pub fn make_torus(name: &str, major_r: f32, minor_r: f32, segs_u: u32, segs_v: u32) -> Mesh {
    let su = segs_u.max(12);
    let sv = segs_v.max(8);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for iu in 0..=su {
        let u = iu as f32 / su as f32;
        let phi = u * TAU;
        let (cp, sp) = (phi.cos(), phi.sin());
        for iv in 0..=sv {
            let v = iv as f32 / sv as f32;
            let theta = v * TAU;
            let (ct, st) = (theta.cos(), theta.sin());
            let r = major_r + minor_r * ct;
            positions.push(Vec3::new(r * cp, r * sp, minor_r * st));
            normals.push(Vec3::new(ct * cp, ct * sp, st).normalize());
            uvs.push(Vec2::new(u, v));
        }
    }
    let stride = sv + 1;
    for iu in 0..su {
        for iv in 0..sv {
            let a = iu * stride + iv;
            let b = a + stride;
            indices.push([a, b, b + 1]);
            indices.push([a, b + 1, a + 1]);
        }
    }
    let tri_materials = vec![0; indices.len()];
    let mut m = Mesh {
        name: name.into(),
        positions,
        normals,
        uvs,
        tangents: Vec::new(),
        indices,
        tri_materials,
        bounds: Default::default(),
        ..Default::default()
    };
    m.ensure_tangents();
    m.recompute_bounds();
    m
}

/// Flat Z=0 ground plane (`size × size`).
pub fn make_plane(name: &str, size: f32) -> Mesh {
    let h = size * 0.5;
    let positions = vec![
        Vec3::new(-h, -h, 0.0),
        Vec3::new(h, -h, 0.0),
        Vec3::new(h, h, 0.0),
        Vec3::new(-h, h, 0.0),
    ];
    let normals = vec![Vec3::Z; 4];
    let uvs = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(1.0, 1.0),
        Vec2::new(0.0, 1.0),
    ];
    let indices = vec![[0, 1, 2], [0, 2, 3]];
    let mut m = Mesh {
        name: name.into(),
        positions,
        normals,
        uvs,
        tangents: Vec::new(),
        indices,
        tri_materials: vec![0, 0],
        bounds: Default::default(),
        ..Default::default()
    };
    m.ensure_tangents();
    m.recompute_bounds();
    m
}

/// Seamless 360-degree circular photography studio cove/bowl
/// (flat floor blending into a curved wall all the way around, so orbiting cameras
/// never see a backdrop edge or horizon seam).
pub fn make_studio_cyclorama(name: &str, size: f32) -> Mesh {
    let segments: u32 = 128;
    let outer_r = (size * 0.5).max(1.0);
    let cove_r = outer_r * 0.30;
    let floor_r = outer_r - cove_r;
    let wall_top_z = (size * 0.42).max(cove_r + 0.5);

    // Profile rings: (radius, z, radial_normal, z_normal), moving outward/upward.
    let mut profile: Vec<(f32, f32, f32, f32)> = Vec::new();
    for k in 1..=4 {
        let r = floor_r * (k as f32 / 4.0);
        profile.push((r, 0.0, 0.0, 1.0));
    }
    let arc_steps = 16;
    for i in 1..=arc_steps {
        let a = (i as f32 / arc_steps as f32) * (PI * 0.5);
        let r = floor_r + cove_r * a.sin();
        let z = cove_r * (1.0 - a.cos());
        profile.push((r, z, -a.sin(), a.cos()));
    }
    for k in 1..=4 {
        let z = cove_r + (wall_top_z - cove_r) * (k as f32 / 4.0);
        profile.push((outer_r, z, -1.0, 0.0));
    }

    let mut positions = Vec::with_capacity(1 + profile.len() * segments as usize);
    let mut normals = Vec::with_capacity(positions.capacity());
    let mut uvs = Vec::with_capacity(positions.capacity());
    // Center vertex of the flat floor.
    positions.push(Vec3::ZERO);
    normals.push(Vec3::Z);
    uvs.push(Vec2::new(0.5, 0.5));

    for (ri, &(r, z, nr, nz)) in profile.iter().enumerate() {
        let v = ri as f32 / (profile.len() - 1) as f32;
        for k in 0..segments {
            let phi = (k as f32 / segments as f32) * TAU;
            let (sp, cp) = phi.sin_cos();
            let radial = Vec3::new(cp, sp, 0.0);
            positions.push(radial * r + Vec3::Z * z);
            normals.push((radial * nr + Vec3::Z * nz).normalize());
            uvs.push(Vec2::new(k as f32 / segments as f32, v));
        }
    }

    let mut indices = Vec::with_capacity((segments as usize) * (1 + 2 * profile.len()));
    // Floor center fan to the first ring.
    for k in 0..segments {
        let a = 1 + k;
        let b = 1 + (k + 1) % segments;
        indices.push([0, a, b]);
    }
    // Quads between consecutive profile rings, wrapping fully around 360 degrees.
    for ri in 0..profile.len().saturating_sub(1) {
        let inner = 1 + (ri as u32) * segments;
        let outer = inner + segments;
        for k in 0..segments {
            let k1 = (k + 1) % segments;
            let a = inner + k;
            let b = inner + k1;
            let c = outer + k;
            let d = outer + k1;
            indices.push([a, c, b]);
            indices.push([b, c, d]);
        }
    }

    let tri_materials = vec![0; indices.len()];
    let mut m = Mesh {
        name: name.into(),
        positions,
        normals,
        uvs,
        tangents: Vec::new(),
        indices,
        tri_materials,
        bounds: Default::default(),
        ..Default::default()
    };
    m.ensure_tangents();
    m.recompute_bounds();
    m
}
