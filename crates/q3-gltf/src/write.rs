//! A `.glb` writer for our own content (the reference room's props,
//! made in code; see ASSETS.md): triangle meshes with metallic-roughness
//! materials and embedded PNG images. The inverse of [`crate::load`]: it
//! takes Quake axes and map units and writes glTF's (metres, +Y up).

use std::fmt::Write as _;

use crate::{AlphaMode, Image, Material, Primitive, UNITS_PER_METRE};

/// A Quake position or direction in glTF's axes: the inverse of
/// [`crate::to_q3`].
pub fn from_q3(v: [f32; 3]) -> [f32; 3] {
    [v[1], v[2], v[0]]
}

/// Writes `primitives` (map units, Quake axes) with their `materials` and
/// `images` (PNG bytes) as one `.glb`, each primitive a mesh of its own
/// node, named `name`.
pub fn glb(name: &str, primitives: &[Primitive], materials: &[Material], images: &[Image]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = String::new();
    let mut accessors = String::new();
    let mut nview = 0usize;
    let mut naccessor = 0usize;
    let mut push_view = |bin: &mut Vec<u8>, bytes: &[u8], target: Option<u32>| -> usize {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let off = bin.len();
        bin.extend_from_slice(bytes);
        let t = target.map_or(String::new(), |t| format!(",\"target\":{t}"));
        let _ = write!(views, "{}{{\"buffer\":0,\"byteOffset\":{off},\"byteLength\":{}{t}}}", if nview > 0 { "," } else { "" }, bytes.len());
        nview += 1;
        nview - 1
    };
    let mut add_accessor = |view: usize, count: usize, kind: &str, ctype: u32, minmax: Option<([f32; 3], [f32; 3])>| -> usize {
        let mm = minmax.map_or(String::new(), |(lo, hi)| format!(",\"min\":[{},{},{}],\"max\":[{},{},{}]", lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]));
        let _ = write!(accessors, "{}{{\"bufferView\":{view},\"componentType\":{ctype},\"count\":{count},\"type\":\"{kind}\"{mm}}}", if naccessor > 0 { "," } else { "" });
        naccessor += 1;
        naccessor - 1
    };
    let f32s = |v: &[[f32; 3]]| v.iter().flat_map(|p| p.iter().flat_map(|c| c.to_le_bytes())).collect::<Vec<u8>>();
    let mut meshes = String::new();
    for (i, p) in primitives.iter().enumerate() {
        let pos: Vec<[f32; 3]> = p.positions.iter().map(|&v| from_q3(v).map(|c| c / UNITS_PER_METRE)).collect();
        let nrm: Vec<[f32; 3]> = p.normals.iter().map(|&v| from_q3(v)).collect();
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for v in &pos {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        let vp = push_view(&mut bin, &f32s(&pos), Some(34962));
        let ap = add_accessor(vp, pos.len(), "VEC3", 5126, Some((lo, hi)));
        let vn = push_view(&mut bin, &f32s(&nrm), Some(34962));
        let an = add_accessor(vn, nrm.len(), "VEC3", 5126, None);
        let uv: Vec<u8> = p.uvs.iter().flat_map(|t| t.iter().flat_map(|c| c.to_le_bytes())).collect();
        let vt = push_view(&mut bin, &uv, Some(34962));
        let at = add_accessor(vt, p.uvs.len(), "VEC2", 5126, None);
        let idx: Vec<u8> = p.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let vi = push_view(&mut bin, &idx, Some(34963));
        let ai = add_accessor(vi, p.indices.len(), "SCALAR", 5125, None);
        let mat = p.material.map_or(String::new(), |m| format!(",\"material\":{m}"));
        let _ = write!(
            meshes,
            "{}{{\"primitives\":[{{\"attributes\":{{\"POSITION\":{ap},\"NORMAL\":{an},\"TEXCOORD_0\":{at}}},\"indices\":{ai}{mat}}}]}}",
            if i > 0 { "," } else { "" }
        );
    }
    let mut imgs = String::new();
    for (i, im) in images.iter().enumerate() {
        let v = push_view(&mut bin, &im.bytes, None);
        let mime = if im.is_png() { "image/png" } else { "image/jpeg" };
        let _ = write!(imgs, "{}{{\"name\":{},\"bufferView\":{v},\"mimeType\":\"{mime}\"}}", if i > 0 { "," } else { "" }, json_str(&im.name));
    }
    let textures = (0..images.len()).map(|i| format!("{{\"source\":{i}}}")).collect::<Vec<_>>().join(",");
    let mats = materials.iter().map(material_json).collect::<Vec<_>>().join(",");
    let nodes = (0..primitives.len()).map(|i| format!("{{\"mesh\":{i}}}")).collect::<Vec<_>>().join(",");
    let scene_nodes = (0..primitives.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut json = format!(
        "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"q3-gltf (Quake-III-Rust)\"}},\"scene\":0,\"scenes\":[{{\"name\":{},\"nodes\":[{scene_nodes}]}}],\"nodes\":[{nodes}],\"meshes\":[{meshes}],\"accessors\":[{accessors}],\"bufferViews\":[{views}],\"buffers\":[{{\"byteLength\":{}}}]",
        json_str(name),
        bin.len()
    );
    if !materials.is_empty() {
        let _ = write!(json, ",\"materials\":[{mats}]");
    }
    if !images.is_empty() {
        let _ = write!(json, ",\"images\":[{imgs}],\"textures\":[{textures}]");
    }
    json.push('}');
    while !json.len().is_multiple_of(4) {
        json.push(' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(json.as_bytes());
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn material_json(m: &Material) -> String {
    let tex = |key: &str, t: Option<usize>| t.map_or(String::new(), |i| format!(",\"{key}\":{{\"index\":{i}}}"));
    let b = m.base_color;
    let mut pbr = format!("\"baseColorFactor\":[{},{},{},{}],\"metallicFactor\":{},\"roughnessFactor\":{}", b[0], b[1], b[2], b[3], m.metallic, m.roughness);
    pbr += &tex("baseColorTexture", m.base_color_texture);
    pbr += &tex("metallicRoughnessTexture", m.metallic_roughness_texture);
    let mut s = format!("{{\"name\":{},\"pbrMetallicRoughness\":{{{pbr}}}", json_str(&m.name));
    if let Some(i) = m.normal_texture {
        let _ = write!(s, ",\"normalTexture\":{{\"index\":{i},\"scale\":{}}}", m.normal_scale);
    }
    s += &tex("occlusionTexture", m.occlusion_texture);
    s += &tex("emissiveTexture", m.emissive_texture);
    if m.emissive != [0.0; 3] {
        let e = m.emissive;
        let _ = write!(s, ",\"emissiveFactor\":[{},{},{}]", e[0], e[1], e[2]);
    }
    match m.alpha_mode {
        AlphaMode::Opaque => {}
        AlphaMode::Mask => {
            let _ = write!(s, ",\"alphaMode\":\"MASK\",\"alphaCutoff\":{}", m.alpha_cutoff);
        }
        AlphaMode::Blend => s += ",\"alphaMode\":\"BLEND\"",
    }
    if m.double_sided {
        s += ",\"doubleSided\":true";
    }
    s.push('}');
    s
}
