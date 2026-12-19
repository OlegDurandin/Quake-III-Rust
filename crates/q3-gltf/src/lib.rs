//! glTF 2.0 models for the engine (our extension, stage 4 of the renderer
//! replacement): the triangles and PBR materials of a `.glb` or `.gltf`
//! file, in Quake III's axes and units, for the renderer's models
//! (`q3-renderer`'s `tr_model_gltf`) and the map compiler's static props.
//!
//! Parsing is the `gltf` crate's (MIT/Apache-2.0); images are returned
//! undecoded (PNG or JPEG bytes) for the renderer's own loaders.
//!
//! # Axes and units
//!
//! glTF is right-handed with +Y up, +Z the front of the asset, in metres.
//! Quake III is right-handed with +Z up and +X the way a model faces, in
//! map units. [`to_q3`] maps glTF (x, y, z) to Quake (z, x, y): a cyclic
//! permutation, so handedness and the winding of the triangles are kept,
//! and scales by [`UNITS_PER_METRE`] (a player is 56 units, about 1.75 m).
//!
//! # What is read
//!
//! The default scene (else the first, else every root node), with the
//! node transforms; every triangle-list primitive's `POSITION`, `NORMAL`
//! (made flat when missing), `TEXCOORD_0` and indexes; the metallic-
//! roughness material with its factors and its base colour, metallic-
//! roughness, normal, occlusion and emissive textures (texture coordinate
//! set 0 only). Not read: animation, skins, morph targets, cameras, lights,
//! extensions, sampler settings (textures repeat).

use std::collections::HashMap;

pub mod write;

/// Map units per glTF metre.
pub const UNITS_PER_METRE: f32 = 32.0;

/// A glTF position or direction (unscaled) in Quake III's axes.
pub fn to_q3(v: [f32; 3]) -> [f32; 3] {
    [v[2], v[0], v[1]]
}

/// A model: its primitives, materials and images.
#[derive(Debug, Clone, Default)]
pub struct Model {
    pub primitives: Vec<Primitive>,
    pub materials: Vec<Material>,
    pub images: Vec<Image>,
}

/// One primitive, transformed to map units in Quake's axes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Primitive {
    /// Index into [`Model::materials`]; `None` for glTF's default material.
    pub material: Option<usize>,
    pub positions: Vec<[f32; 3]>,
    /// Unit normals.
    pub normals: Vec<[f32; 3]>,
    /// Texture coordinates (glTF's: origin at the top left, v down, as
    /// Quake's).
    pub uvs: Vec<[f32; 2]>,
    /// Triangles, counter-clockwise seen from the front (glTF's winding).
    pub indices: Vec<u32>,
}

/// How a material's alpha is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlphaMode {
    #[default]
    Opaque,
    Mask,
    Blend,
}

/// A metallic-roughness material. Textures are indexes into
/// [`Model::images`].
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub name: String,
    /// Linear RGBA.
    pub base_color: [f32; 4],
    pub base_color_texture: Option<usize>,
    pub metallic: f32,
    pub roughness: f32,
    /// Roughness in green, metallic in blue.
    pub metallic_roughness_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub normal_scale: f32,
    /// Occlusion in red.
    pub occlusion_texture: Option<usize>,
    /// Linear RGB.
    pub emissive: [f32; 3],
    pub emissive_texture: Option<usize>,
    pub alpha_mode: AlphaMode,
    pub alpha_cutoff: f32,
    pub double_sided: bool,
}

impl Default for Material {
    /// glTF's default material.
    fn default() -> Material {
        Material {
            name: String::new(),
            base_color: [1.0; 4],
            base_color_texture: None,
            metallic: 1.0,
            roughness: 1.0,
            metallic_roughness_texture: None,
            normal_texture: None,
            normal_scale: 1.0,
            occlusion_texture: None,
            emissive: [0.0; 3],
            emissive_texture: None,
            alpha_mode: AlphaMode::Opaque,
            alpha_cutoff: 0.5,
            double_sided: false,
        }
    }
}

/// An image, undecoded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Image {
    /// The image's name in the file, if any.
    pub name: String,
    pub bytes: Vec<u8>,
    /// `image/png` or `image/jpeg` when the file says.
    pub mime_type: Option<String>,
}

impl Image {
    /// Whether the bytes are a PNG (by signature).
    pub fn is_png(&self) -> bool {
        self.bytes.starts_with(b"\x89PNG")
    }
}

/// Loads a `.glb` or `.gltf` file. `read` gives the bytes of a file the
/// glTF names by relative URI (buffers and images outside a `.glb`),
/// already resolved against the model's directory by the caller; `data:`
/// URIs are not supported. `scale` multiplies [`UNITS_PER_METRE`].
pub fn load(bytes: &[u8], read: &mut dyn FnMut(&str) -> Option<Vec<u8>>, scale: f32) -> Result<Model, String> {
    let gltf::Gltf { document, blob } = gltf::Gltf::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut buffers = Vec::new();
    for b in document.buffers() {
        let data = match b.source() {
            gltf::buffer::Source::Bin => blob.clone().ok_or("no binary chunk")?,
            gltf::buffer::Source::Uri(uri) => fetch(uri, read)?,
        };
        if data.len() < b.length() {
            return Err(format!("buffer {} is short", b.index()));
        }
        buffers.push(data);
    }
    let mut model = Model::default();
    for img in document.images() {
        let (bytes, mime) = match img.source() {
            gltf::image::Source::View { view, mime_type } => {
                let buf = buffers.get(view.buffer().index()).ok_or("bad buffer view")?;
                let range = view.offset()..view.offset() + view.length();
                (buf.get(range).ok_or("buffer view out of range")?.to_vec(), Some(mime_type.to_owned()))
            }
            gltf::image::Source::Uri { uri, mime_type } => (fetch(uri, read)?, mime_type.map(str::to_owned)),
        };
        model.images.push(Image { name: img.name().unwrap_or_default().to_owned(), bytes, mime_type: mime });
    }
    let tex = |t: Option<gltf::texture::Texture>| t.map(|t| t.source().index());
    for m in document.materials() {
        let pbr = m.pbr_metallic_roughness();
        model.materials.push(Material {
            name: m.name().unwrap_or_default().to_owned(),
            base_color: pbr.base_color_factor(),
            base_color_texture: tex(pbr.base_color_texture().filter(|i| i.tex_coord() == 0).map(|i| i.texture())),
            metallic: pbr.metallic_factor(),
            roughness: pbr.roughness_factor(),
            metallic_roughness_texture: tex(pbr.metallic_roughness_texture().filter(|i| i.tex_coord() == 0).map(|i| i.texture())),
            normal_texture: tex(m.normal_texture().filter(|i| i.tex_coord() == 0).map(|i| i.texture())),
            normal_scale: m.normal_texture().map_or(1.0, |n| n.scale()),
            occlusion_texture: tex(m.occlusion_texture().filter(|i| i.tex_coord() == 0).map(|i| i.texture())),
            emissive: m.emissive_factor(),
            emissive_texture: tex(m.emissive_texture().filter(|i| i.tex_coord() == 0).map(|i| i.texture())),
            alpha_mode: match m.alpha_mode() {
                gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
                gltf::material::AlphaMode::Mask => AlphaMode::Mask,
                gltf::material::AlphaMode::Blend => AlphaMode::Blend,
            },
            alpha_cutoff: m.alpha_cutoff().unwrap_or(0.5),
            double_sided: m.double_sided(),
        });
    }
    let roots: Vec<gltf::Node> = match document.default_scene().or_else(|| document.scenes().next()) {
        Some(s) => s.nodes().collect(),
        None => {
            let children: std::collections::HashSet<usize> = document.nodes().flat_map(|n| n.children().map(|c| c.index())).collect();
            document.nodes().filter(|n| !children.contains(&n.index())).collect()
        }
    };
    // depth first, in the file's order (the stack pops the last pushed)
    let mut stack: Vec<(gltf::Node, [[f32; 4]; 4])> = roots.into_iter().rev().map(|n| (n, IDENTITY)).collect();
    let mut seen = 0usize;
    while let Some((node, parent)) = stack.pop() {
        // a node graph with a cycle is invalid glTF: stop rather than loop
        seen += 1;
        if seen > 100_000 {
            return Err("node graph too deep".into());
        }
        let m = mul(parent, node.transform().matrix());
        if let Some(mesh) = node.mesh() {
            for p in mesh.primitives() {
                if p.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                model.primitives.push(primitive(&p, &buffers, m, scale * UNITS_PER_METRE)?);
            }
        }
        stack.extend(node.children().collect::<Vec<_>>().into_iter().rev().map(|c| (c, m)));
    }
    Ok(model)
}

fn fetch(uri: &str, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    if uri.starts_with("data:") {
        return Err("data URIs are not supported".into());
    }
    if uri.contains("..") || uri.starts_with('/') || uri.contains(':') {
        return Err(format!("{uri}: only relative paths below the model"));
    }
    read(uri).ok_or_else(|| format!("{uri}: not found"))
}

const IDENTITY: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// `a * b`, column-major (glTF's `matrix`).
fn mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut r = [[0.0; 4]; 4];
    for (c, col) in r.iter_mut().enumerate() {
        for (row, v) in col.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[k][row] * b[c][k]).sum();
        }
    }
    r
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-12 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 0.0, 1.0] }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn primitive(p: &gltf::Primitive, buffers: &[Vec<u8>], m: [[f32; 4]; 4], units: f32) -> Result<Primitive, String> {
    let reader = p.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
    let local: Vec<[f32; 3]> = reader.read_positions().ok_or("primitive without positions")?.collect();
    let n = local.len();
    let indices: Vec<u32> = match reader.read_indices() {
        Some(i) => i.into_u32().collect(),
        None => (0..n as u32).collect(),
    };
    if indices.iter().any(|&i| i as usize >= n) {
        return Err("index out of range".into());
    }
    let mut indices: Vec<u32> = indices[..indices.len() / 3 * 3].to_vec();
    let point = |v: [f32; 3]| {
        let w = [0, 1, 2].map(|r| m[0][r] * v[0] + m[1][r] * v[1] + m[2][r] * v[2] + m[3][r]);
        to_q3(w).map(|c| c * units)
    };
    // normals by the inverse transpose of the linear part: its cofactors
    let c = |i: usize, j: usize| m[i][j];
    let cof = [
        cross([c(1, 0), c(1, 1), c(1, 2)], [c(2, 0), c(2, 1), c(2, 2)]),
        cross([c(2, 0), c(2, 1), c(2, 2)], [c(0, 0), c(0, 1), c(0, 2)]),
        cross([c(0, 0), c(0, 1), c(0, 2)], [c(1, 0), c(1, 1), c(1, 2)]),
    ];
    let det = cof[0][0] * m[0][0] + cof[0][1] * m[0][1] + cof[0][2] * m[0][2];
    let normal = |v: [f32; 3]| {
        let w = [0, 1, 2].map(|r| cof[0][r] * v[0] + cof[1][r] * v[1] + cof[2][r] * v[2]);
        normalize(to_q3(w).map(|x| x * det.signum()))
    };
    let positions: Vec<[f32; 3]> = local.iter().map(|&v| point(v)).collect();
    // a mirroring transform turns the triangles inside out: flip them back
    if det < 0.0 {
        for t in indices.as_chunks_mut::<3>().0 {
            t.swap(1, 2);
        }
    }
    let normals: Vec<[f32; 3]> = match reader.read_normals() {
        Some(it) => it.map(normal).collect(),
        None => flat_normals(&positions, &indices),
    };
    let uvs: Vec<[f32; 2]> = match reader.read_tex_coords(0) {
        Some(t) => t.into_f32().collect(),
        None => vec![[0.0; 2]; n],
    };
    if normals.len() != n || uvs.len() != n {
        return Err("attribute counts differ".into());
    }
    Ok(Primitive { material: p.material().index(), positions, normals, uvs, indices })
}

/// Per-vertex normals from the faces using each vertex (area weighted).
fn flat_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f32; 3]; positions.len()];
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| positions[i as usize]);
        let f = cross(sub(b, a), sub(c, a));
        for &i in t {
            for k in 0..3 {
                acc[i as usize][k] += f[k];
            }
        }
    }
    acc.into_iter().map(normalize).collect()
}

/// Splits a primitive into pieces of at most `max_verts` vertexes and
/// `max_tris` triangles (the engine's per-surface limits), in order.
pub fn split(p: &Primitive, max_verts: usize, max_tris: usize) -> Vec<Primitive> {
    let mut out = Vec::new();
    let mut cur = Primitive { material: p.material, ..Default::default() };
    let mut remap: HashMap<u32, u32> = HashMap::new();
    for t in p.indices.as_chunks::<3>().0 {
        let new = t.iter().filter(|i| !remap.contains_key(i)).count();
        if cur.indices.len() / 3 >= max_tris || remap.len() + new > max_verts {
            out.push(std::mem::replace(&mut cur, Primitive { material: p.material, ..Default::default() }));
            remap.clear();
        }
        for &i in t {
            let j = *remap.entry(i).or_insert_with(|| {
                cur.positions.push(p.positions[i as usize]);
                cur.normals.push(p.normals[i as usize]);
                cur.uvs.push(p.uvs[i as usize]);
                cur.positions.len() as u32 - 1
            });
            cur.indices.push(j);
        }
    }
    if !cur.indices.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests;
