//! Port of q3map/misc_model.c: `misc_model` entities become triangle-soup
//! draw surfaces (MD3 through `R_LoadMD3`, ASE through [`aselib`], a port of
//! common/aselib.c kept as a child module of this file).
//!
//! Models are read from the game directory (`gamedir + model`), as the C
//! tool does off Windows (no pak search).

#[path = "aselib.rs"]
pub mod aselib;

use self::aselib::Ase;
use super::fp::{fmadd, fmadd64};
use super::Bsp;
use crate::bspfile::DrawVert;
use crate::cmdlib::{Result, try_load_file};
use crate::mathlib::{Q_PI, Vec3};
use crate::{bail, printf, qprintf};

/// `MD3_IDENT`.
pub const MD3_IDENT: i32 = (b'3' as i32) << 24 | (b'P' as i32) << 16 | (b'D' as i32) << 8 | b'I' as i32;
/// `MD3_VERSION`.
pub const MD3_VERSION: i32 = 15;
/// `MD3_XYZ_SCALE`.
const MD3_XYZ_SCALE: f64 = 1.0 / 64.0;
/// `SHADER_MAX_VERTEXES`.
const SHADER_MAX_VERTEXES: i32 = 1000;
/// `SHADER_MAX_INDEXES`.
const SHADER_MAX_INDEXES: i32 = 6 * SHADER_MAX_VERTEXES;
/// `MAX_LOADED_MODELS`.
const MAX_LOADED_MODELS: usize = 1024;

/// One `md3Surface_t` with the first frame's vertexes (the only frame the
/// BSP stage uses).
#[derive(Debug, Clone, Default)]
pub struct Md3Surface {
    /// The first `md3Shader_t` name.
    pub shader: String,
    pub triangles: Vec<[i32; 3]>,
    pub st: Vec<[f32; 2]>,
    /// `md3XyzNormal_t` of frame 0: `(xyz, normal)`.
    pub xyz_normals: Vec<([i16; 3], i16)>,
}

/// An `md3Header_t` as far as `InsertMD3Model` reads it.
#[derive(Debug, Clone, Default)]
pub struct Md3 {
    pub surfaces: Vec<Md3Surface>,
}

/// The counters and model cache of misc_model.c.
#[derive(Debug, Clone, Default)]
pub struct ModelState {
    pub c_triangle_models: i32,
    pub c_triangle_surfaces: i32,
    pub c_triangle_vertexes: i32,
    pub c_triangle_indexes: i32,
    /// `loadedModels`: name and header (`None` = failed to load).
    pub loaded: Vec<(String, Option<Md3>)>,
}

fn rd_i32(b: &[u8], o: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn rd_i16(b: &[u8], o: usize) -> Option<i16> {
    Some(i16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn rd_f32(b: &[u8], o: usize) -> Option<f32> {
    Some(f32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn rd_name(b: &[u8], o: usize) -> Option<String> {
    let s = b.get(o..o + 64)?;
    let n = s.iter().position(|&c| c == 0).unwrap_or(64);
    Some(s[..n].iter().map(|&c| c as char).collect())
}

/// Parses an MD3 file. `Err` is a fatal C `Error`; `Ok(None)` is a C
/// `return NULL` (message already printed); a truncated file is reported
/// as having no frames rather than read past its end.
pub fn parse_md3(mod_name: &str, b: &[u8]) -> Result<Option<Md3>> {
    let bad = || {
        printf!("R_LoadMD3: {} is truncated\n", mod_name);
        Ok(None)
    };
    let Some(version) = rd_i32(b, 4) else { return bad() };
    if version != MD3_VERSION {
        printf!("R_LoadMD3: {} has wrong version ({} should be {})\n", mod_name, version, MD3_VERSION);
        return Ok(None);
    }
    let (Some(num_frames), Some(num_surfaces), Some(ofs_surfaces)) = (rd_i32(b, 76), rd_i32(b, 84), rd_i32(b, 100))
    else {
        return bad();
    };
    if num_frames < 1 {
        printf!("R_LoadMD3: {} has no frames\n", mod_name);
        return Ok(None);
    }
    let mut md3 = Md3::default();
    let mut so = ofs_surfaces as usize;
    for _ in 0..num_surfaces {
        let f = |o: usize| rd_i32(b, so + o);
        let (Some(num_verts), Some(num_tris), Some(ofs_tris), Some(ofs_shaders), Some(ofs_st), Some(ofs_xyz), Some(ofs_end)) =
            (f(80), f(84), f(88), f(92), f(96), f(100), f(104))
        else {
            return bad();
        };
        if num_verts > SHADER_MAX_VERTEXES {
            bail!("R_LoadMD3: {} has more than {} verts on a surface ({})", mod_name, SHADER_MAX_VERTEXES, num_verts);
        }
        if num_tris * 3 > SHADER_MAX_INDEXES {
            bail!(
                "R_LoadMD3: {} has more than {} triangles on a surface ({})",
                mod_name,
                SHADER_MAX_INDEXES / 3,
                num_tris
            );
        }
        let mut s = Md3Surface::default();
        let Some(shader) = rd_name(b, so + ofs_shaders as usize) else { return bad() };
        s.shader = shader;
        for j in 0..num_tris.max(0) as usize {
            let o = so + ofs_tris as usize + j * 12;
            let (Some(a), Some(c), Some(d)) = (rd_i32(b, o), rd_i32(b, o + 4), rd_i32(b, o + 8)) else {
                return bad();
            };
            s.triangles.push([a, c, d]);
        }
        for j in 0..num_verts.max(0) as usize {
            let o = so + ofs_st as usize + j * 8;
            let (Some(u), Some(v)) = (rd_f32(b, o), rd_f32(b, o + 4)) else { return bad() };
            s.st.push([u, v]);
            let o = so + ofs_xyz as usize + j * 8;
            let (Some(x), Some(y), Some(z), Some(n)) = (rd_i16(b, o), rd_i16(b, o + 2), rd_i16(b, o + 4), rd_i16(b, o + 6))
            else {
                return bad();
            };
            s.xyz_normals.push(([x, y, z], n));
        }
        md3.surfaces.push(s);
        // find the next surface
        so = (so as i64 + i64::from(ofs_end)) as usize;
    }
    Ok(Some(md3))
}

impl Bsp {
    /// `R_LoadMD3`.
    fn r_load_md3(&self, mod_name: &str) -> Result<Option<Md3>> {
        let filename = format!("{}{}", self.dirs.gamedir, mod_name);
        match try_load_file(&filename) {
            Some(b) if !b.is_empty() => parse_md3(mod_name, &b),
            _ => Ok(None),
        }
    }

    /// `LoadModel`: cached by exact name (failures too).
    fn load_model(&mut self, model_name: &str) -> Result<Option<usize>> {
        // see if we already have it loaded
        if let Some(i) = self.models.loaded.iter().position(|(n, _)| n == model_name) {
            return Ok(self.models.loaded[i].1.as_ref().map(|_| i));
        }
        // load it
        if self.models.loaded.len() == MAX_LOADED_MODELS {
            bail!("MAX_LOADED_MODELS");
        }
        let md3 = self.r_load_md3(model_name)?;
        let ok = md3.is_some();
        self.models.loaded.push((model_name.to_owned(), md3));
        Ok(ok.then_some(self.models.loaded.len() - 1))
    }

    /// `InsertMD3Model`: converts a model entity to raw geometry surfaces.
    fn insert_md3_model(&mut self, model_name: &str, origin: Vec3, angle: f32) -> Result<()> {
        let angle = (f64::from(angle / 180.0) * Q_PI) as f32;
        let angle_cos = f64::from(angle).cos() as f32;
        let angle_sin = f64::from(angle).sin() as f32;

        // load the model
        let Some(mi) = self.load_model(model_name)? else {
            return Ok(());
        };
        let md3 = self.models.loaded[mi].1.clone().expect("loaded model");

        // each md3 surface will become a new bsp surface
        self.models.c_triangle_models += 1;
        self.models.c_triangle_surfaces += md3.surfaces.len() as i32;

        // expand, translate, and rotate the vertexes
        for surf in &md3.surfaces {
            let shader = self.shader_info_for_shader(&surf.shader)?;
            let n = self.alloc_draw_surf()?;
            let mut indexes = Vec::with_capacity(surf.triangles.len() * 3);
            for t in &surf.triangles {
                indexes.extend_from_slice(t);
            }
            self.models.c_triangle_indexes += (surf.triangles.len() * 3) as i32;
            self.models.c_triangle_vertexes += surf.st.len() as i32;
            let mut verts = Vec::with_capacity(surf.st.len());
            for (st, &(xyz, normal)) in surf.st.iter().zip(surf.xyz_normals.iter()) {
                let (x0, x1) = (f32::from(xyz[0]), f32::from(xyz[1]));
                let mut outv = DrawVert {
                    st: *st,
                    lightmap: [0.0, 0.0],
                    // the colors will be set by the lighting pass
                    color: [255; 4],
                    ..Default::default()
                };
                let rx = fmadd(x0, angle_cos, -(x1 * angle_sin));
                let ry = fmadd(x0, angle_sin, x1 * angle_cos);
                outv.xyz[0] = fmadd64(MD3_XYZ_SCALE, f64::from(rx), f64::from(origin[0])) as f32;
                outv.xyz[1] = fmadd64(MD3_XYZ_SCALE, f64::from(ry), f64::from(origin[1])) as f32;
                outv.xyz[2] = fmadd64(MD3_XYZ_SCALE, f64::from(xyz[2]), f64::from(origin[2])) as f32;

                // decode the lat/lng normal to a 3 float normal
                let lat = ((i32::from(normal) >> 8) & 0xff) as f32;
                let lng = (i32::from(normal) & 0xff) as f32;
                let lat = (f64::from(lat) * (Q_PI / 128.0)) as f32;
                let lng = (f64::from(lng) * (Q_PI / 128.0)) as f32;
                let (lat, lng) = (f64::from(lat), f64::from(lng));
                let temp = [
                    (lat.cos() * lng.sin()) as f32,
                    (lat.sin() * lng.sin()) as f32,
                    lng.cos() as f32,
                ];
                // rotate the normal
                outv.normal[0] = fmadd(temp[0], angle_cos, -(temp[1] * angle_sin));
                outv.normal[1] = fmadd(temp[0], angle_sin, temp[1] * angle_cos);
                outv.normal[2] = temp[2];
                verts.push(outv);
            }
            let out = &mut self.draw_surfs[n];
            out.misc_model = true;
            out.shader = shader;
            out.verts = verts;
            out.indexes = indexes;
            out.lightmap_num = -1;
            out.fog_num = -1;
        }
        Ok(())
    }

    /// `InsertASEModel`: converts an ASE model to raw geometry surfaces.
    /// (Like C, the angle is computed but not applied, and the normals are
    /// zero: `ASE_GetSurfaceAnimation` does not fill them in.)
    fn insert_ase_model(&mut self, model_name: &str, origin: Vec3, _angle: f32) -> Result<()> {
        let filename = format!("{}{}", self.dirs.gamedir, model_name);
        // load the model
        let ase = Ase::load(&filename, &self.dirs.gamedir)?;
        // each ase surface will become a new bsp surface
        let num_surfaces = ase.num_surfaces();
        self.models.c_triangle_models += 1;
        self.models.c_triangle_surfaces += num_surfaces as i32;
        for i in 0..num_surfaces {
            let Some(pset) = ase.surface_animation(i) else {
                continue;
            };
            let shader = self.shader_info_for_shader(&pset.materialname)?;
            let n = self.alloc_draw_surf()?;
            let num = 3 * pset.triangles.len();
            self.models.c_triangle_indexes += num as i32;
            self.models.c_triangle_vertexes += num as i32;
            let indexes: Vec<i32> = (0..num as i32).collect();
            let mut verts = Vec::with_capacity(num);
            for j in 0..num {
                let index = j % 3;
                let tri = &pset.triangles[j / 3];
                verts.push(DrawVert {
                    st: tri.texcoords[index],
                    lightmap: [0.0, 0.0],
                    color: [255; 4],
                    xyz: std::array::from_fn(|k| origin[k] + tri.verts[index][k]),
                    normal: [0.0; 3],
                });
            }
            let out = &mut self.draw_surfs[n];
            out.misc_model = true;
            out.shader = shader;
            out.verts = verts;
            out.indexes = indexes;
            out.lightmap_num = -1;
            out.fog_num = -1;
        }
        Ok(())
    }

    /// `AddTriangleModels`.
    pub fn add_triangle_models(&mut self) -> Result<()> {
        qprintf!("----- AddTriangleModels -----\n");
        for entity_num in 1..self.entities.len() {
            let ent = &self.entities[entity_num].ent;
            // convert misc_models into raw geometry
            if !ent.value_for_key("classname").eq_ignore_ascii_case("misc_model") {
                continue;
            }
            // get the angle for rotation  FIXME: support full matrix positioning
            let angle = ent.float_for_key("angle");
            let origin = ent.vector_for_key("origin");
            let model = ent.value_for_key("model").to_owned();
            if model.is_empty() {
                printf!(
                    "WARNING: misc_model at {} {} {} without a model key\n",
                    origin[0] as i32,
                    origin[1] as i32,
                    origin[2] as i32
                );
                continue;
            }
            if model.contains(".md3") || model.contains(".MD3") {
                self.insert_md3_model(&model, origin, angle)?;
                continue;
            }
            if model.contains(".ase") || model.contains(".ASE") {
                self.insert_ase_model(&model, origin, angle)?;
                continue;
            }
            printf!("Unknown misc_model type: {}\n", model);
        }
        qprintf!("{:5} triangle models\n", self.models.c_triangle_models);
        qprintf!("{:5} triangle surfaces\n", self.models.c_triangle_surfaces);
        qprintf!("{:5} triangle vertexes\n", self.models.c_triangle_vertexes);
        qprintf!("{:5} triangle indexes\n", self.models.c_triangle_indexes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_tree_md3() {
        let base = std::env::var("Q3MAP_GAMEDIR")
            .unwrap_or_else(|_| "/Users/oleg/Research/Quake-III-Rust/target/maps/quake3/baseq3".into());
        let path = format!("{base}/models/rq3/trees/birch0.md3");
        let Ok(b) = std::fs::read(&path) else { return };
        let md3 = parse_md3("birch0", &b).unwrap().unwrap();
        assert!(!md3.surfaces.is_empty());
        for s in &md3.surfaces {
            assert_eq!(s.st.len(), s.xyz_normals.len());
            assert!(s.triangles.iter().flatten().all(|&i| i >= 0 && (i as usize) < s.st.len()));
            assert!(!s.shader.is_empty());
        }
        assert_eq!(rd_i32(&b, 0), Some(MD3_IDENT));
    }
}
