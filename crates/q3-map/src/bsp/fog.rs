//! Port of q3map/fog.c: draw surfaces that cross fog brushes are split
//! along the brush and the inside fragments get the fog number.
//!
//! Deviation: FogDrawSurfs takes `ds->side - b->sides` as the visible side
//! of the fog brush. For the reversed inside face ClipSidesIntoTree makes
//! (a malloc'd copy of the side, not part of the brush) that pointer
//! difference is garbage in C; here such a surface is never a visible side.

use super::fp::{dot, dot3, fmadd};
use super::map::compute_axis_base;
use super::mesh::{invert_mesh, transpose_mesh};
use super::surface::winding_from_draw_surf;
use super::{BPRIMIT_OLDBRUSHES, Bsp, MAX_BRUSH_SIDES, MAX_PATCH_SIZE, MapDrawSurface, Mesh};
use crate::bspfile::{DFog, DrawVert, MAX_MAP_FOGS, qpath_from_str, surfaceflags::CONTENTS_FOG};
use crate::cmdlib::Result;
use crate::mathlib::{Vec3, add_point_to_bounds, clear_bounds};
use crate::polylib::{ON_EPSILON, Winding};
use crate::{bail, printf, qprintf};

/// The counters of fog.c.
#[derive(Debug, Clone, Default)]
pub struct FogState {
    pub c_fog_fragment: i32,
    pub c_fog_patch_fragments: i32,
}

/// `DrawSurfToMesh`.
fn draw_surf_to_mesh(ds: &MapDrawSurface) -> Mesh {
    let (w, h) = (ds.patch_width as usize, ds.patch_height as usize);
    Mesh {
        width: w,
        height: h,
        verts: ds.verts[..w * h].to_vec(),
    }
}

/// The 10 leading floats of a `drawVert_t` (xyz, st, lightmap, normal) as
/// `Vec10Copy` / `dv->xyz[0..10]` address them.
fn vert_floats(v: &DrawVert) -> [f32; 10] {
    [
        v.xyz[0], v.xyz[1], v.xyz[2], v.st[0], v.st[1], v.lightmap[0], v.lightmap[1], v.normal[0], v.normal[1],
        v.normal[2],
    ]
}

/// `SplitMeshByPlane`: `(front, back)`; consumes `m`.
pub fn split_mesh_by_plane(mut m: Mesh, normal: Vec3, dist: f32) -> Result<(Option<Mesh>, Option<Mesh>)> {
    let mut d = vec![0.0f32; MAX_PATCH_SIZE * MAX_PATCH_SIZE];
    let di = |h: usize, w: usize| h * MAX_PATCH_SIZE + w;
    let mut split: i32 = -1;
    for i in 0..2 {
        let (mut c_front, mut c_back) = (0, 0);
        for h in 0..m.height {
            for w in 0..m.width {
                let v = dot(Vec3(m.verts[h * m.width + w].xyz), normal) - dist;
                d[di(h, w)] = v;
                if f64::from(v) > ON_EPSILON {
                    c_front += 1;
                } else if f64::from(v) < -ON_EPSILON {
                    c_back += 1;
                }
            }
        }
        if c_front == 0 {
            return Ok((None, Some(m)));
        }
        if c_back == 0 {
            return Ok((Some(m), None));
        }
        // find a split point
        split = -1;
        for w in 0..m.width - 1 {
            if (d[di(0, w)] < 0.0) != (d[di(0, w + 1)] < 0.0) {
                split = w as i32;
                break;
            }
        }
        if split == -1 {
            if i == 1 {
                qprintf!("No crossing points in patch\n");
                return Ok((Some(m), None));
            }
            m = transpose_mesh(m);
            invert_mesh(&mut m);
            continue;
        }
        // make sure the split point stays the same for all other rows
        let s = split as usize;
        for h in 1..m.height {
            for w in 0..m.width - 1 {
                if (d[di(h, w)] < 0.0) != (d[di(h, w + 1)] < 0.0) && w != s {
                    printf!("multiple crossing points for patch -- can't clip\n");
                    return Ok((Some(m), None));
                }
            }
            if (d[di(h, s)] < 0.0) == (d[di(h, s + 1)] < 0.0) {
                printf!("differing crossing points for patch -- can't clip\n");
                return Ok((Some(m), None));
            }
        }
        break;
    }
    let split = split as usize;

    // create two new meshes
    let mut fw = split + 2;
    let front_aprox = fw & 1 == 0;
    if front_aprox {
        fw += 1;
    }
    if fw > MAX_PATCH_SIZE {
        bail!("MAX_PATCH_SIZE after split");
    }
    let mut bw = m.width - split;
    let back_aprox = bw & 1 == 0;
    if back_aprox {
        bw += 1;
    }
    if bw > MAX_PATCH_SIZE {
        bail!("MAX_PATCH_SIZE after split");
    }
    let mut f = Mesh {
        width: fw,
        height: m.height,
        verts: vec![DrawVert::default(); fw * m.height],
    };
    let mut b = Mesh {
        width: bw,
        height: m.height,
        verts: vec![DrawVert::default(); bw * m.height],
    };
    let f_is_front = d[di(0, 0)] > 0.0;

    // distribute the points
    for w in 0..m.width {
        for h in 0..m.height {
            let v = m.verts[h * m.width + w];
            if w <= split {
                f.verts[h * fw + w] = v;
            } else {
                b.verts[h * bw + w - split + usize::from(back_aprox)] = v;
            }
        }
    }

    // clip the crossing line
    for h in 0..m.height {
        let v1 = vert_floats(&m.verts[h * m.width + split]);
        let v2 = vert_floats(&m.verts[h * m.width + split + 1]);
        let frac = d[di(h, split)] / (d[di(h, split)] - d[di(h, split + 1)]);
        let x: [f32; 10] = std::array::from_fn(|i| fmadd(frac, v2[i] - v1[i], v1[i]));
        // dv->xyz[10] = 0: all 4 colors to 0
        let dv = DrawVert {
            xyz: [x[0], x[1], x[2]],
            st: [x[3], x[4]],
            lightmap: [x[5], x[6]],
            normal: [x[7], x[8], x[9]],
            color: [0; 4],
        };
        f.verts[h * fw + split + 1] = dv;
        if front_aprox {
            f.verts[h * fw + split + 2] = dv;
        }
        b.verts[h * bw] = dv;
        if back_aprox {
            b.verts[h * bw + 1] = dv;
        }
    }

    Ok(if f_is_front { (Some(f), Some(b)) } else { (Some(b), Some(f)) })
}

impl Bsp {
    /// `ChopPatchByBrush`: only the top and bottom planes (sides 4 and 5)
    /// split, to avoid messy patch clipping.
    fn chop_patch_by_brush(&mut self, dsi: usize, bi: usize) -> Result<bool> {
        let mut m = draw_surf_to_mesh(&self.draw_surfs[dsi]);
        let mut outside: Vec<Mesh> = Vec::new();
        for i in 4..=5 {
            let pn = self.brushes[bi].sides[i].planenum as usize;
            let plane = self.planes[pn];
            let (front, back) = split_mesh_by_plane(m, plane.normal, plane.dist)?;
            let Some(back) = back else {
                // nothing actually contained inside
                return Ok(false);
            };
            m = back;
            if let Some(front) = front {
                if outside.len() == MAX_BRUSH_SIDES {
                    bail!("MAX_BRUSH_SIDES");
                }
                outside.push(front);
            }
        }
        // all of outside fragments become seperate drawsurfs
        self.fog.c_fog_patch_fragments += outside.len() as i32;
        let shader = self.draw_surfs[dsi].shader;
        for mut o in outside {
            let n = self.draw_surface_for_mesh(&mut o)?;
            self.draw_surfs[n].shader = shader;
        }
        // replace ds with m
        let ds = &mut self.draw_surfs[dsi];
        ds.patch_width = m.width as i32;
        ds.patch_height = m.height as i32;
        ds.verts = m.verts;
        Ok(true)
    }

    /// `ChopFaceByBrush`: the fragment inside the brush replaces the
    /// surface, the outside fragments become new surfaces on the same side.
    fn chop_face_by_brush(&mut self, dsi: usize, bi: usize) -> Result<bool> {
        let mut w = winding_from_draw_surf(&self.draw_surfs[dsi]);
        let ds_side = self.draw_surfs[dsi].side.clone().expect("face draw surface without a side");
        let map_brush = self.draw_surfs[dsi].map_brush;
        let sides: Vec<(i32, bool)> = self.brushes[bi].sides.iter().map(|s| (s.planenum, s.back_side)).collect();
        let mut outside: Vec<Winding> = Vec::new();
        for (planenum, back_side) in sides {
            if back_side {
                continue;
            }
            let plane = self.planes[planenum as usize];
            // handle coplanar outfacing (don't fog)
            if ds_side.planenum == planenum {
                return Ok(false);
            }
            // handle coplanar infacing (keep inside)
            if (ds_side.planenum ^ 1) == planenum {
                continue;
            }
            // general case
            let (front, back) = super::winding::clip_winding_epsilon(&w, plane.normal, plane.dist, ON_EPSILON as f32)?;
            let Some(back) = back else {
                // nothing actually contained inside
                return Ok(false);
            };
            if let Some(front) = front {
                if outside.len() == MAX_BRUSH_SIDES {
                    bail!("MAX_BRUSH_SIDES");
                }
                outside.push(front);
            }
            w = back;
        }

        // all of outside fragments become seperate drawsurfs
        // linked to the same side
        self.fog.c_fog_fragment += outside.len() as i32;
        for o in &outside {
            self.draw_surface_for_side(map_brush, &ds_side, o)?;
        }

        // replace ds->verts with the verts for w
        let si = ds_side.shader.expect("side without a shader");
        let (width, height, global_texture) = {
            let s = &self.shaders[si];
            (s.width, s.height, s.global_texture)
        };
        let pn = ds_side.planenum as usize;
        let (tex_x, tex_y) = compute_axis_base(&mut self.planes[pn].normal);
        let normal = self.planes[pn].normal;
        let mut mins = [9999.0f32; 2];
        let mut verts = vec![DrawVert::default(); w.p.len()];
        for (dv, p) in verts.iter_mut().zip(w.p.iter()) {
            dv.xyz = p.0;
            if self.brush_primit == BPRIMIT_OLDBRUSHES {
                // calculate texture s/t
                let v = &ds_side.vecs;
                dv.st[0] = v[0][3] + dot3(&[v[0][0], v[0][1], v[0][2]], &dv.xyz);
                dv.st[1] = v[1][3] + dot3(&[v[1][0], v[1][1], v[1][2]], &dv.xyz);
                dv.st[0] /= width as f32;
                dv.st[1] /= height as f32;
            } else {
                // calculate texture s/t from brush primitive texture matrix
                let x = dot(*p, tex_x);
                let y = dot(*p, tex_y);
                let m = &ds_side.tex_mat;
                dv.st[0] = fmadd(m[0][0], x, m[0][1] * y) + m[0][2];
                dv.st[1] = fmadd(m[1][0], x, m[1][1] * y) + m[1][2];
            }
            if dv.st[0] < mins[0] {
                mins[0] = dv.st[0];
            }
            if dv.st[1] < mins[1] {
                mins[1] = dv.st[1];
            }
            // copy normal
            dv.normal = normal.0;
        }
        // adjust the texture coordinates to be as close to 0 as possible
        if !global_texture {
            let m0 = f64::from(mins[0]).floor() as f32;
            let m1 = f64::from(mins[1]).floor() as f32;
            for dv in verts.iter_mut() {
                dv.st[0] -= m0;
                dv.st[1] -= m1;
            }
        }
        self.draw_surfs[dsi].verts = verts;
        Ok(true)
    }

    /// `FogDrawSurfs`: call after the surface list has been pruned, before
    /// tjunction fixing and lightmap allocation.
    pub fn fog_draw_surfs(&mut self) -> Result<()> {
        qprintf!("----- FogDrawsurfs -----\n");
        let mut c_fogged = 0;
        self.fog.c_fog_fragment = 0;

        // find all fog brushes
        let list: Vec<usize> = self.entities[0].brushes.iter().copied().collect();
        for bi in list {
            if (self.brushes[bi].contents & CONTENTS_FOG) == 0 {
                continue;
            }
            if self.out.fogs.len() == MAX_MAP_FOGS {
                bail!("MAX_MAP_FOGS");
            }
            // dfogs[] is a zeroed global in C
            self.out.fogs.push(DFog {
                brush_num: self.brushes[bi].output_number,
                visible_side: 0,
                ..Default::default()
            });
            let fog_num = self.out.fogs.len() - 1;

            // find a side with a valid shaderInfo
            // non-axial fog columns may have bevel planes that need to be skipped
            let found = self.brushes[bi]
                .sides
                .iter()
                .filter_map(|s| s.shader)
                .find(|&si| (self.shaders[si].contents & CONTENTS_FOG) != 0);
            let Some(si) = found else {
                continue; // shouldn't happen
            };
            self.out.fogs[fog_num].shader = qpath_from_str(&self.shaders[si].shader);
            self.out.fogs[fog_num].visible_side = -1;

            let (bmins, bmaxs) = (self.brushes[bi].mins, self.brushes[bi].maxs);
            // clip each surface into this, but don't clip any of
            // the resulting fragments to the same brush
            let num_base = self.draw_surfs.len();
            for i in 0..num_base {
                // bound the drawsurf
                let (mut mins, mut maxs) = clear_bounds();
                for v in &self.draw_surfs[i].verts {
                    add_point_to_bounds(Vec3(v.xyz), &mut mins, &mut maxs);
                }
                // check against the fog brush
                if (0..3).any(|k| mins[k] > bmaxs[k] || maxs[k] < bmins[k]) {
                    continue; // bboxes don't intersect
                }
                if self.draw_surfs[i].map_brush == Some(bi)
                    && let Some(s) = self.draw_surfs[i].side.as_ref().and_then(|s| s.index)
                        && s <= 6 {
                            // not one of the reversed inside faces
                            // this is a visible fog plane
                            if self.out.fogs[fog_num].visible_side != -1 {
                                printf!(
                                    "WARNING: fog brush {} has multiple visible sides\n",
                                    self.brushes[bi].brushnum
                                );
                            }
                            self.out.fogs[fog_num].visible_side = s as i32;
                        }
                let ds = &self.draw_surfs[i];
                if ds.misc_model {
                    // we could write splitting code for trimodels if we wanted to...
                    c_fogged += 1;
                    self.draw_surfs[i].fog_num = fog_num as i32;
                } else if ds.patch {
                    if self.chop_patch_by_brush(i, bi)? {
                        c_fogged += 1;
                        self.draw_surfs[i].fog_num = fog_num as i32;
                    }
                } else if self.chop_face_by_brush(i, bi)? {
                    c_fogged += 1;
                    self.draw_surfs[i].fog_num = fog_num as i32;
                }
            }
        }

        // split the drawsurfs by the fog brushes
        qprintf!("{:5} fogs\n", self.out.fogs.len());
        qprintf!("{:5} fog polygon fragments\n", self.fog.c_fog_fragment);
        qprintf!("{:5} fog patch fragments\n", self.fog.c_fog_patch_fragments);
        qprintf!("{:5} fogged drawsurfs\n", c_fogged);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_flat_patch() {
        // 3x3 flat patch from x=0..64, split at x=40
        let mut verts = Vec::new();
        for j in 0..3 {
            for i in 0..3 {
                verts.push(DrawVert { xyz: [i as f32 * 32.0, j as f32 * 32.0, 0.0], color: [255; 4], ..Default::default() });
            }
        }
        let m = Mesh { width: 3, height: 3, verts };
        let (f, b) = split_mesh_by_plane(m, Vec3([1.0, 0.0, 0.0]), 40.0).unwrap();
        let (f, b) = (f.unwrap(), b.unwrap());
        // d[0][0] < 0, so the low-x part is the back side
        assert_eq!(b.width, 3);
        assert_eq!(f.width, 3);
        assert_eq!(b.verts[2].xyz[0], 40.0);
        assert_eq!(f.verts[0].xyz[0], 40.0);
        assert_eq!(f.verts[0].color, [0; 4]);
        let m2 = Mesh { width: 3, height: 3, verts: b.verts.clone() };
        let (f2, b2) = split_mesh_by_plane(m2, Vec3([1.0, 0.0, 0.0]), 100.0).unwrap();
        assert!(f2.is_none() && b2.is_some());
    }
}
