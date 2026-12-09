//! Port of q3map/patch.c: `patchDef2` parsing, patch draw surfaces and the
//! LOD grouping of patches that share edges.
//!
//! C leaves the lightmap, normal and colour of parsed control points
//! uninitialised (malloc); here they are zero. Normals are computed by
//! `DrawSurfaceForMesh`, lightmap coordinates by the lightmap allocator and
//! colours are forced to 255 when emitted, so this does not reach output.

use super::mesh::{make_mesh_normals, put_mesh_on_curve};
use super::{BPRIMIT_OLDBRUSHES, Bsp, MAX_PATCH_SIZE, Mesh, ParseMesh};
use crate::bspfile::{DrawVert, MAX_MAP_BRUSHSIDES, parse_epair};
use crate::cmdlib::Result;
use crate::mathlib::{Vec3, add_point_to_bounds, clear_bounds};
use crate::scriplib::Script;
use crate::{bail, printf, qprintf};

/// `PrintCtrl`.
pub fn print_ctrl(ctrl: &[Vec3; 9]) {
    for i in 0..3 {
        for j in 0..3 {
            let c = ctrl[i * 3 + j];
            printf!("({:5.2} {:5.2} {:5.2}) ", c[0], c[1], c[2]);
        }
        printf!("\n");
    }
}

/// `GrowGroup_r`: marks every patch connected to `patch_num`.
fn grow_group(patch_num: usize, patch_count: usize, bordering: &[u8], group: &mut [u8]) {
    let mut stack = vec![patch_num];
    while let Some(p) = stack.pop() {
        if group[p] != 0 {
            continue;
        }
        group[p] = 1;
        let row = &bordering[p * patch_count..(p + 1) * patch_count];
        for i in (0..patch_count).rev() {
            if row[i] != 0 && group[i] == 0 {
                stack.push(i);
            }
        }
    }
}

impl Bsp {
    /// `DrawSurfaceForMesh`: also stores the computed normals in `m`.
    pub fn draw_surface_for_mesh(&mut self, m: &mut Mesh) -> Result<usize> {
        // to make valid normals for patches with degenerate edges,
        // we need to make a copy of the mesh and put the aproximating
        // points onto the curve
        let mut copy = m.clone();
        put_mesh_on_curve(&mut copy);
        make_mesh_normals(&mut copy);
        for (v, c) in m.verts.iter_mut().zip(copy.verts.iter()) {
            v.normal = c.normal;
        }
        let i = self.alloc_draw_surf()?;
        let ds = &mut self.draw_surfs[i];
        ds.map_brush = None;
        ds.side = None;
        ds.patch = true;
        ds.patch_width = m.width as i32;
        ds.patch_height = m.height as i32;
        ds.verts = m.verts.clone();
        ds.lightmap_num = -1;
        ds.fog_num = -1;
        Ok(i)
    }

    /// `ParsePatch` (after the `patchDef2` token): links the patch to the
    /// current entity.
    pub fn parse_patch(&mut self, script: &mut Script) -> Result<()> {
        script.match_token("{")?;

        // get texture
        script.get_token(true)?;
        let texture = script.token().to_owned();

        // save the shader name for retexturing
        if self.map_indexed_shaders.len() == MAX_MAP_BRUSHSIDES {
            bail!("MAX_MAP_BRUSHSIDES");
        }
        self.map_indexed_shaders.push(texture.clone());

        let info = script.parse_1d_matrix(5)?;
        let width = info[0] as i32;
        let height = info[1] as i32;
        if width < 0 || width > MAX_PATCH_SIZE as i32 || height < 0 || height > MAX_PATCH_SIZE as i32 {
            bail!("ParsePatch: bad size");
        }
        let (width, height) = (width as usize, height as usize);
        let mut verts = vec![DrawVert::default(); width * height];

        script.match_token("(")?;
        for j in 0..width {
            script.match_token("(")?;
            for i in 0..height {
                let v = script.parse_1d_matrix(5)?;
                let dv = &mut verts[i * width + j];
                dv.xyz = [v[0], v[1], v[2]];
                dv.st = [v[3], v[4]];
            }
            script.match_token(")")?;
        }
        script.match_token(")")?;

        // if brush primitives format, we may have some epairs to ignore here
        script.get_token(true)?;
        if self.brush_primit != BPRIMIT_OLDBRUSHES && script.token() != "}" {
            let _ = parse_epair(script)?;
        } else {
            script.unget_token();
        }
        script.match_token("}")?;
        script.match_token("}")?;

        if self.opt.no_curve_brushes {
            return Ok(());
        }

        // find default flags and values
        let shader = self.shader_info_for_shader(&format!("textures/{texture}"))?;
        let pm = ParseMesh {
            mesh: Mesh { width, height, verts },
            shader,
            grouped: false,
        };
        // link to the entity
        if let Some(e) = self.entities.last_mut() {
            e.patches.push_front(pm);
        }
        Ok(())
    }

    /// `PatchMapDrawSurfs`: patches that share an edge choose their level of
    /// detail as a unit (the group bounds go to `lightmapVecs[0..2]`).
    pub fn patch_map_draw_surfs(&mut self, e: usize) -> Result<()> {
        qprintf!("----- PatchMapDrawSurfs -----\n");

        // C order (head first): meshes[k] is the k-th element of the list
        let mut stored = std::mem::take(&mut self.entities[e].patches.0);
        let patch_count = stored.len();
        if patch_count == 0 {
            return Ok(());
        }
        // index in `stored` of the k-th mesh in C order
        let idx = |k: usize| patch_count - 1 - k;

        let mut bordering = vec![0u8; patch_count * patch_count];
        // build the bordering matrix
        for k in 0..patch_count {
            bordering[k * patch_count + k] = 1;
            for l in k + 1..patch_count {
                let check = &stored[idx(k)].mesh;
                let scan = &stored[idx(l)].mesh;
                let connected = scan.verts.iter().any(|v1| {
                    check.verts.iter().any(|v2| {
                        f64::from((v1.xyz[0] - v2.xyz[0]).abs()) < 1.0
                            && f64::from((v1.xyz[1] - v2.xyz[1]).abs()) < 1.0
                            && f64::from((v1.xyz[2] - v2.xyz[2]).abs()) < 1.0
                    })
                });
                let b = u8::from(connected);
                bordering[k * patch_count + l] = b;
                bordering[l * patch_count + k] = b;
            }
        }

        // build groups
        let mut grouped = vec![false; patch_count];
        let mut group_count = 0;
        let mut group = vec![0u8; patch_count];
        let mut result = Ok(());
        for i in 0..patch_count {
            if !grouped[i] {
                group_count += 1;
            }
            // recursively find all patches that belong in the same group
            group.iter_mut().for_each(|g| *g = 0);
            grow_group(i, patch_count, &bordering, &mut group);

            // bound them
            let (mut mins, mut maxs) = clear_bounds();
            for j in 0..patch_count {
                if group[j] != 0 {
                    grouped[j] = true;
                    for v in &stored[idx(j)].mesh.verts {
                        add_point_to_bounds(Vec3(v.xyz), &mut mins, &mut maxs);
                    }
                }
            }

            // create drawsurf
            let scan = &mut stored[idx(i)];
            scan.grouped = true;
            match self.draw_surface_for_mesh(&mut scan.mesh) {
                Ok(ds) => {
                    let d = &mut self.draw_surfs[ds];
                    d.shader = scan.shader;
                    d.lightmap_vecs[0] = mins;
                    d.lightmap_vecs[1] = maxs;
                }
                Err(err) => {
                    result = Err(err);
                    break;
                }
            }
        }
        self.entities[e].patches.0 = std::mem::take(&mut stored);
        result?;

        qprintf!("{:5} patches\n", patch_count);
        qprintf!("{:5} patch LOD groups\n", group_count);
        Ok(())
    }
}
