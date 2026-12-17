use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3};

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, Debug)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    /// x = metallic, y = roughness
    pub mat: [f32; 2],
}

pub struct LoadedTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct LoadedMesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub local_min: Vec3,
    pub local_max: Vec3,
    pub base_texture: Option<LoadedTexture>,
}

#[allow(clippy::too_many_arguments)]
fn visit_node(
    node: &gltf::Node,
    parent: Mat4,
    buffers: &[gltf::buffer::Data],
    images: &[gltf::image::Data],
    verts: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    first_tex: &mut Option<LoadedTexture>,
) {
    let local = Mat4::from_cols_array_2d(&node.transform().matrix());
    let world = parent * local;
    let norm_mat = Mat3::from_mat4(world).inverse().transpose();

    if let Some(mesh) = node.mesh() {
        for prim in mesh.primitives() {
            let reader = prim.reader(|b| Some(&buffers[b.index()]));
            let positions: Vec<[f32; 3]> = match reader.read_positions() {
                Some(it) => it.collect(),
                None => continue,
            };
            let uvs: Vec<[f32; 2]> = reader
                .read_tex_coords(0)
                .map(|t| t.into_f32().collect())
                .unwrap_or_else(|| vec![[0.0, 0.0]; positions.len()]);

            let raw_indices: Vec<u32> = match reader.read_indices() {
                Some(it) => it.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };

            let mut normals: Vec<Vec3> = match reader.read_normals() {
                Some(it) => it
                    .map(|n| (norm_mat * Vec3::from(n)).normalize_or_zero())
                    .collect(),
                None => vec![Vec3::ZERO; positions.len()],
            };

            let world_pos: Vec<Vec3> = positions
                .iter()
                .map(|p| world.transform_point3(Vec3::from(*p)))
                .collect();

            // Auto-compute smooth vertex normals if GLB omitted normals
            if reader.read_normals().is_none() {
                for tri in raw_indices.chunks_exact(3) {
                    let a = world_pos[tri[0] as usize];
                    let b = world_pos[tri[1] as usize];
                    let c = world_pos[tri[2] as usize];
                    let fnrm = (b - a).cross(c - a);
                    normals[tri[0] as usize] += fnrm;
                    normals[tri[1] as usize] += fnrm;
                    normals[tri[2] as usize] += fnrm;
                }
                for n in &mut normals {
                    *n = if n.length_squared() > 1e-8 {
                        n.normalize()
                    } else {
                        Vec3::Y
                    };
                }
            }

            let pbr = prim.material().pbr_metallic_roughness();
            let base_color = pbr.base_color_factor();
            let metallic = pbr.metallic_factor();
            let roughness = pbr.roughness_factor();

            if first_tex.is_none()
                && let Some(info) = pbr.base_color_texture()
            {
                let src_idx = info.texture().source().index();
                if let Some(img) = images.get(src_idx) {
                    let rgba = convert_gltf_image_to_rgba(img);
                    *first_tex = Some(LoadedTexture {
                        width: img.width,
                        height: img.height,
                        rgba,
                    });
                }
            }

            let base_idx = verts.len() as u32;
            for i in 0..world_pos.len() {
                verts.push(Vertex {
                    pos: world_pos[i].to_array(),
                    normal: normals[i].to_array(),
                    uv: uvs[i],
                    color: base_color,
                    mat: [metallic, roughness],
                });
            }
            for idx in raw_indices {
                indices.push(base_idx + idx);
            }
        }
    }

    for child in node.children() {
        visit_node(&child, world, buffers, images, verts, indices, first_tex);
    }
}

fn convert_gltf_image_to_rgba(img: &gltf::image::Data) -> Vec<u8> {
    match img.format {
        gltf::image::Format::R8G8B8A8 => img.pixels.clone(),
        gltf::image::Format::R8G8B8 => {
            let mut out = Vec::with_capacity((img.width * img.height * 4) as usize);
            for rgb in img.pixels.chunks_exact(3) {
                out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            out
        }
        gltf::image::Format::R8 => {
            let mut out = Vec::with_capacity((img.width * img.height * 4) as usize);
            for &g in &img.pixels {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => vec![255u8; (img.width * img.height * 4) as usize],
    }
}

enum Normalization {
    None,
    Floor,
    Centered,
}

pub fn load_glb_mesh(path: &str, auto_normalize: bool) -> Result<LoadedMesh, String> {
    load_glb_mesh_impl(
        path,
        if auto_normalize {
            Normalization::Floor
        } else {
            Normalization::None
        },
    )
}

/// Loads a GLB preserving embedded materials/textures and normalizes the mesh
/// into the same centered unit cube as the CPU `Mesh3d` rasterizer.
pub fn load_glb_mesh_centered(path: &str) -> Result<LoadedMesh, String> {
    load_glb_mesh_impl(path, Normalization::Centered)
}

fn load_glb_mesh_impl(path: &str, normalization: Normalization) -> Result<LoadedMesh, String> {
    let (doc, buffers, images) = gltf::import(path)
        .map_err(|e| format!("Failed to load '{}': {}", path, e))?;
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut base_texture = None;

    for scene in doc.scenes() {
        for node in scene.nodes() {
            visit_node(
                &node,
                Mat4::IDENTITY,
                &buffers,
                &images,
                &mut vertices,
                &mut indices,
                &mut base_texture,
            );
        }
    }
    if vertices.is_empty() {
        return Err(format!(
            "GLB '{}' contains no renderable mesh primitives",
            path
        ));
    }

    let mut min_v = Vec3::splat(f32::INFINITY);
    let mut max_v = Vec3::splat(f32::NEG_INFINITY);
    for v in &vertices {
        let p = Vec3::from(v.pos);
        min_v = min_v.min(p);
        max_v = max_v.max(p);
    }

    match normalization {
        Normalization::None => {}
        Normalization::Floor => {
            let size = max_v - min_v;
            let max_dim = size.x.max(size.y).max(size.z).max(1e-4);
            let scale = 2.0 / max_dim;
            let cx = (min_v.x + max_v.x) * 0.5;
            let cz = (min_v.z + max_v.z) * 0.5;
            let mut nmin = Vec3::splat(f32::INFINITY);
            let mut nmax = Vec3::splat(f32::NEG_INFINITY);
            for v in &mut vertices {
                v.pos[0] = (v.pos[0] - cx) * scale;
                v.pos[1] = (v.pos[1] - min_v.y) * scale;
                v.pos[2] = (v.pos[2] - cz) * scale;
                let p = Vec3::from(v.pos);
                nmin = nmin.min(p);
                nmax = nmax.max(p);
            }
            min_v = nmin;
            max_v = nmax;
        }
        Normalization::Centered => {
            let center = (min_v + max_v) * 0.5;
            let extent = (max_v - min_v).max_element().max(1e-4);
            let scale = 1.0 / extent;
            let mut nmin = Vec3::splat(f32::INFINITY);
            let mut nmax = Vec3::splat(f32::NEG_INFINITY);
            for v in &mut vertices {
                let p = (Vec3::from(v.pos) - center) * scale;
                v.pos = p.to_array();
                nmin = nmin.min(p);
                nmax = nmax.max(p);
            }
            min_v = nmin;
            max_v = nmax;
        }
    }

    Ok(LoadedMesh {
        vertices,
        indices,
        local_min: min_v,
        local_max: max_v,
        base_texture,
    })
}
