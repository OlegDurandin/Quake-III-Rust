//! glTF models (our extension, stage 4 of the renderer replacement):
//! `RE_RegisterModel` of a `.glb` or `.gltf` name loads it through
//! `q3-gltf` and turns it into an MD3 of one frame, so every renderer
//! draws it as any other model (light grid lighting, dynamic lights,
//! shadows, motion vectors), and the cgame can use it as one.
//!
//! # Materials
//!
//! Each material is a shader. If a shader script names the material
//! (`<model stem>_<material name>`, e.g. `models/props/lamp_glass` for
//! material `glass` of `models/props/lamp.glb`), the script is used as
//! written: that is how a material gets blending, an alpha test, two sides
//! or a glow. Otherwise the shader is the default one of an image (an
//! opaque `rgbGen lightingDiffuse` stage) made from the material: its base
//! colour texture times its base colour factor (or the factor alone), with
//! the material maps of `tr_image` from its normal texture and from its
//! roughness and metallic (texture times factor). Occlusion, emissive,
//! alpha modes and double sides need a script.
//!
//! # Geometry
//!
//! A primitive becomes one or more surfaces (split at the tessellator's
//! [`SHADER_MAX_VERTEXES`] and the MD3 limits), at most
//! [`MD3_MAX_SURFACES`]. Positions are MD3's 1/64-unit integers, so a model
//! must fit within 512 units of its origin; normals are MD3's latitude and
//! longitude bytes. The triangles are turned from glTF's counter-clockwise
//! fronts to MD3's clockwise ones.

use std::f32::consts::TAU;

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::{MAX_QPATH, com_dprintf, com_printf};

use crate::qfiles::{MD3_MAX_SURFACES, MD3_MAX_TRIANGLES, MD3_MAX_VERTS, MD3_XYZ_SCALE, Md3, Md3Frame, Md3Shader, Md3Surface, Md3XyzNormal};
use crate::tr_image::RawImage;
use crate::{LIGHTMAP_NONE, SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES, TrRenderer};

/// Whether `name` is a glTF model's.
pub fn is_gltf(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".glb") || n.ends_with(".gltf")
}

/// An MD3 normal (latitude in the high byte, longitude in the low) of
/// unit vector `n`: the inverse of tr_surface's decoding,
/// `(cos lat sin lng, sin lat sin lng, cos lng)` in 256 steps a turn.
pub fn encode_normal(n: [f32; 3]) -> i16 {
    let lng = n[2].clamp(-1.0, 1.0).acos();
    let lat = n[1].atan2(n[0]);
    let byte = |a: f32| ((a / TAU * 256.0).round() as i32).rem_euclid(256);
    ((byte(lat) << 8) | byte(lng)) as u16 as i16
}

/// A linear colour factor as the multiplier of an sRGB texel (the
/// textures are drawn as they are stored, in display space).
fn display(f: f32) -> f32 {
    f.clamp(0.0, 1.0).powf(1.0 / 2.2)
}

impl TrRenderer {
    /// Loads glTF model `name` from `buf` as an MD3 (see the module docs);
    /// `None` with a warning if the file is bad. Images are created and
    /// shaders registered here.
    pub(crate) fn r_load_gltf(&mut self, com: &mut Common, buf: &[u8], name: &str) -> Q3Result<Option<Md3>> {
        let dir = name.rfind('/').map_or("", |p| &name[..=p]).to_owned();
        let model = match q3_gltf::load(buf, &mut |uri| com.fs.read_file(&format!("{dir}{uri}")), 1.0) {
            Ok(m) => m,
            Err(e) => {
                com_printf!("^3WARNING: RE_RegisterModel: {name}: {e}\n");
                return Ok(None);
            }
        };
        let stem = name.rfind('.').map_or(name, |p| &name[..p]).to_owned();
        // the shader of each material, and of glTF's default (last)
        let mut shaders = Vec::with_capacity(model.materials.len() + 1);
        for (i, m) in model.materials.iter().chain(std::iter::once(&q3_gltf::Material::default())).enumerate() {
            shaders.push(self.gltf_material_shader(com, &model, m, &stem, i)?);
        }
        let mut md3 = Md3 { name: name.to_owned(), num_skins: 0, ..Default::default() };
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let mut radius = 0f32;
        // RB_CHECKOVERFLOW fails at the maximum itself, so one under it
        let max_verts = (SHADER_MAX_VERTEXES - 1).min(MD3_MAX_VERTS);
        let max_tris = ((SHADER_MAX_INDEXES - 1) / 3).min(MD3_MAX_TRIANGLES);
        let limit = i16::MAX as f32 * MD3_XYZ_SCALE as f32;
        let mut clamped = false;
        'prims: for p in &model.primitives {
            let mi = p.material.unwrap_or(model.materials.len()).min(shaders.len() - 1);
            for piece in q3_gltf::split(p, max_verts, max_tris) {
                if md3.surfaces.len() >= MD3_MAX_SURFACES {
                    com_printf!("^3WARNING: {name}: more than {MD3_MAX_SURFACES} surfaces, the rest dropped\n");
                    break 'prims;
                }
                let mut xyz_normals = Vec::with_capacity(piece.positions.len());
                for (v, n) in piece.positions.iter().zip(&piece.normals) {
                    let mut q = [0i16; 3];
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                        clamped |= v[k].abs() > limit;
                        q[k] = (v[k].clamp(-limit, limit) / MD3_XYZ_SCALE as f32).round() as i16;
                    }
                    radius = radius.max((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt());
                    xyz_normals.push(Md3XyzNormal { xyz: q, normal: encode_normal(*n) });
                }
                let (shader_name, shader_index) = shaders[mi].clone();
                md3.surfaces.push(Md3Surface {
                    name: format!("{}_{}", model.materials.get(mi).map_or("default", |m| m.name.as_str()), md3.surfaces.len()).to_ascii_lowercase(),
                    flags: 0,
                    num_frames: 1,
                    num_verts: piece.positions.len(),
                    shaders: vec![Md3Shader { name: shader_name, shader_index }],
                    // glTF's counter-clockwise fronts to MD3's clockwise
                    triangles: piece.indices.as_chunks::<3>().0.iter().map(|t| [t[0] as i32, t[2] as i32, t[1] as i32]).collect(),
                    st: piece.uvs.clone(),
                    xyz_normals,
                });
            }
        }
        if md3.surfaces.is_empty() {
            com_printf!("^3WARNING: RE_RegisterModel: {name}: no triangles\n");
            return Ok(None);
        }
        if clamped {
            com_printf!("^3WARNING: {name}: vertexes beyond {limit} units of the origin were clamped\n");
        }
        md3.frames.push(Md3Frame {
            bounds: [Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2])],
            local_origin: Vec3::new(0.0, 0.0, 0.0),
            radius,
            name: "gltf".into(),
        });
        com_dprintf!("{name}: glTF, {} surfaces\n", md3.surfaces.len());
        Ok(Some(md3))
    }

    /// The shader of material `index` of `model`: `(name, tr.shaders index)`
    /// (see the module docs).
    fn gltf_material_shader(&mut self, com: &mut Common, model: &q3_gltf::Model, m: &q3_gltf::Material, stem: &str, index: usize) -> Q3Result<(String, usize)> {
        let label = if m.name.is_empty() { format!("m{index}") } else { m.name.replace([' ', '"', '\\'], "_") };
        let scripted = format!("{stem}_{label}");
        if scripted.len() < MAX_QPATH && self.find_shader_in_shader_text(&scripted).is_some() {
            let s = self.r_find_shader(com, &scripted, LIGHTMAP_NONE, true)?;
            return Ok((scripted, s));
        }
        // the image of the default shader: a name of its own, as a file's
        let image_name = format!("{stem}_m{index}.tga");
        if image_name.len() >= MAX_QPATH {
            com_printf!("^3WARNING: {stem}: name too long for its materials\n");
            return Ok((image_name, 0));
        }
        if self.r_find_loaded_image(&image_name).is_none() {
            let decode = |i: Option<usize>| -> Option<RawImage> {
                let img = model.images.get(i?)?;
                let what = format!("{stem}#{}", i?);
                let r = if img.is_png() { crate::tr_image_png::load_png(&what, &img.bytes) } else { crate::tr_image_jpg::load_jpg(&what, &img.bytes) };
                match r {
                    Ok(r) => Some(r),
                    Err(e) => {
                        com_printf!("^3WARNING: {what}: {}\n", e.message);
                        None
                    }
                }
            };
            let f = m.base_color;
            let mut base = decode(m.base_color_texture).unwrap_or_else(|| RawImage { data: vec![255; 4 * 4 * 4], width: 4, height: 4 });
            let mul = [display(f[0]), display(f[1]), display(f[2]), f[3].clamp(0.0, 1.0)];
            for px in base.data.as_chunks_mut::<4>().0 {
                for k in 0..4 {
                    px[k] = (px[k] as f32 * mul[k]).round() as u8;
                }
            }
            let normal = decode(m.normal_texture);
            let mut orm = decode(m.metallic_roughness_texture).unwrap_or_else(|| RawImage { data: vec![255; 4 * 4 * 4], width: 4, height: 4 });
            for px in orm.data.as_chunks_mut::<4>().0 {
                px[0] = 255;
                px[1] = (px[1] as f32 * m.roughness.clamp(0.0, 1.0)).round() as u8;
                px[2] = (px[2] as f32 * m.metallic.clamp(0.0, 1.0)).round() as u8;
            }
            self.r_create_image_with_material(&image_name, &base.data, base.width, base.height, true, true, crate::qgl::GL_REPEAT, Some([normal, Some(orm)]))?;
        }
        let s = self.r_find_shader(com, &image_name, LIGHTMAP_NONE, true)?;
        Ok((image_name, if self.tr.shaders[s].default_shader { 0 } else { s }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The encoding is the inverse of tr_surface's decoding.
    #[test]
    fn normals_round_trip() {
        let sin: [f32; crate::FUNCTABLE_SIZE] = std::array::from_fn(|i| (i as f32 * TAU / crate::FUNCTABLE_SIZE as f32).sin());
        for n in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.6, 0.0, 0.8], [0.48, -0.6, 0.64]] {
            let d = crate::tr_surface::decode_md3_normal(&sin, encode_normal(n));
            for k in 0..3 {
                assert!((d[k] - n[k]).abs() < 0.03, "{n:?} -> {d:?}");
            }
        }
    }

    #[test]
    fn gltf_names() {
        assert!(is_gltf("models/props/crate.glb") && is_gltf("A.GLTF"));
        assert!(!is_gltf("models/props/crate.md3"));
    }
}
