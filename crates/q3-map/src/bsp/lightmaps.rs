//! Port of q3map/lightmaps.c: packs every lit surface into 128x128
//! lightmap pages and sets its lightmap texture coordinates.
//!
//! Lightmap allocation has to be done after all flood filling and
//! visible surface determination.

use super::fp::{dot, vector_normalize};
use super::mesh::{put_mesh_on_curve, remove_linear_mesh_columns_rows, subdivide_mesh, subdivide_mesh_quads};
use super::{Bsp, Mesh};
use crate::bspfile::surfaceflags::{SURF_NOLIGHTMAP, SURF_POINTLIGHT};
use crate::bspfile::{LIGHTMAP_HEIGHT, LIGHTMAP_WIDTH, MAX_MAP_SHADERS};
use crate::cmdlib::Result;
use crate::mathlib::{Vec3, add_point_to_bounds, clear_bounds};
use crate::{bail, qprintf};

/// The globals of lightmaps.c.
#[derive(Debug, Clone)]
pub struct LightmapState {
    /// `allocated[LIGHTMAP_WIDTH]`: used height of each column of the
    /// current page.
    pub allocated: [i32; LIGHTMAP_WIDTH],
    /// `numLightmaps` (starts at 1; the current page is `numLightmaps - 1`).
    pub num_lightmaps: i32,
    pub c_exact_lightmap: i32,
    /// `surfsOnShader[0..numSortShaders]`: per shader (in order of first
    /// appearance), its surfaces in push order. C prepends to a
    /// `nextOnShader` chain, so the chain order is this list reversed.
    surfs_on_shader: Vec<(usize, Vec<usize>)>,
}

impl Default for LightmapState {
    fn default() -> Self {
        Self::new()
    }
}

impl LightmapState {
    pub fn new() -> Self {
        LightmapState {
            allocated: [0; LIGHTMAP_WIDTH],
            num_lightmaps: 1,
            c_exact_lightmap: 0,
            surfs_on_shader: Vec::new(),
        }
    }

    /// `PrepareNewLightmap`.
    fn prepare_new_lightmap(&mut self) {
        self.allocated = [0; LIGHTMAP_WIDTH];
        self.num_lightmaps += 1;
    }

    /// `AllocLMBlock`: returns the position of a `w` x `h` block in the
    /// current page, or `None` when it does not fit.
    fn alloc_lm_block(&mut self, w: i32, h: i32) -> Option<(i32, i32)> {
        let mut best = LIGHTMAP_HEIGHT as i32;
        let (mut x, mut y) = (0, 0);

        for i in 0..=(LIGHTMAP_WIDTH as i32 - w) {
            let mut best2 = 0;
            let mut j = 0;
            while j < w {
                let a = self.allocated[(i + j) as usize];
                if a >= best {
                    break;
                }
                if a > best2 {
                    best2 = a;
                }
                j += 1;
            }
            if j == w {
                // this is a valid spot
                x = i;
                best = best2;
                y = best;
            }
        }

        if best + h > LIGHTMAP_HEIGHT as i32 {
            return None;
        }

        for i in 0..w {
            self.allocated[(x + i) as usize] = best + h;
        }

        Some((x, y))
    }

    /// The `AllocLMBlock` / `PrepareNewLightmap` / `AllocLMBlock` sequence.
    fn alloc_or_new_page(&mut self, w: i32, h: i32) -> Option<(i32, i32)> {
        self.alloc_lm_block(w, h).or_else(|| {
            self.prepare_new_lightmap();
            self.alloc_lm_block(w, h)
        })
    }
}

impl Bsp {
    /// The `Error` of a failed allocation (C dereferences `ds->mapBrush`,
    /// which is NULL for patches).
    fn lightmap_failed(&self, s: usize) -> Result<()> {
        let (en, bn) = match self.draw_surfs[s].map_brush {
            Some(b) => (self.brushes[b].entitynum, self.brushes[b].brushnum),
            None => (-1, -1),
        };
        bail!("Entity {}, brush {}: Lightmap allocation failed", en, bn);
    }

    /// `samplesize`, or the shader's `q3map_lightmapsamplesize`.
    fn sample_size(&self, s: usize) -> i32 {
        let si = &self.shaders[self.draw_surfs[s].shader];
        if si.lightmap_sample_size != 0 { si.lightmap_sample_size } else { self.opt.samplesize }
    }

    /// `AllocateLightmapForPatch`.
    fn allocate_lightmap_for_patch(&mut self, s: usize) -> Result<()> {
        let ds = &self.draw_surfs[s];
        let mesh = Mesh { width: ds.patch_width as usize, height: ds.patch_height as usize, verts: ds.verts.clone() };
        let mut newmesh = subdivide_mesh(&mesh, 8.0, 999.0, &mut self.mesh_tables);

        put_mesh_on_curve(&mut newmesh);
        let temp_mesh = remove_linear_mesh_columns_rows(&newmesh, &mut self.mesh_tables);

        let ssize = self.sample_size(s);

        let mut widthtable = [0i32; LIGHTMAP_WIDTH];
        let mut heighttable = [0i32; LIGHTMAP_HEIGHT];
        let subdivided = subdivide_mesh_quads(
            &temp_mesh,
            ssize as f32,
            LIGHTMAP_WIDTH,
            &mut widthtable,
            &mut heighttable,
            &mut self.mesh_tables,
        )?;

        let w = subdivided.width as i32;
        let h = subdivided.height as i32;

        // allocate the lightmap
        self.lm.c_exact_lightmap += w * h;

        let Some((x, y)) = self.lm.alloc_or_new_page(w, h) else {
            return self.lightmap_failed(s);
        };

        // set the lightmap texture coordinates in the drawVerts
        let widths = self.mesh_tables.widths;
        let heights = self.mesh_tables.heights;
        let ds = &mut self.draw_surfs[s];
        ds.lightmap_num = self.lm.num_lightmaps - 1;
        ds.lightmap_width = w;
        ds.lightmap_height = h;
        ds.lightmap_x = x;
        ds.lightmap_y = y;

        let pw = ds.patch_width;
        for i in 0..pw {
            let mut k = 0;
            while k < w {
                if widths[k as usize] >= i {
                    break;
                }
                k += 1;
            }
            if k >= w {
                k = w - 1;
            }
            let fs = (x + k) as f32;
            for j in 0..ds.patch_height {
                let mut k = 0;
                while k < h {
                    if heights[k as usize] >= j {
                        break;
                    }
                    k += 1;
                }
                if k >= h {
                    k = h - 1;
                }
                let ft = (y + k) as f32;
                let v = &mut ds.verts[(i + j * pw) as usize];
                v.lightmap[0] = ((f64::from(fs) + 0.5) / LIGHTMAP_WIDTH as f64) as f32;
                v.lightmap[1] = ((f64::from(ft) + 0.5) / LIGHTMAP_HEIGHT as f64) as f32;
            }
        }
        Ok(())
    }

    /// `AllocateLightmapForSurface`.
    fn allocate_lightmap_for_surface(&mut self, s: usize) -> Result<()> {
        if self.draw_surfs[s].patch {
            return self.allocate_lightmap_for_patch(s);
        }

        let ssize = self.sample_size(s);
        let fssize = ssize as f32;

        let Some(side) = self.draw_surfs[s].side.as_ref() else {
            bail!("AllocateLightmapForSurface: surface without a side");
        };
        let plane = self.planes[side.planenum as usize];

        // bound the surface
        let (mut mins, mut maxs) = clear_bounds();
        for v in &self.draw_surfs[s].verts {
            add_point_to_bounds(Vec3(v.xyz), &mut mins, &mut maxs);
        }

        // round to the lightmap resolution
        let mut size = [0.0f32; 3];
        for i in 0..3 {
            mins[i] = (f64::from(ssize) * f64::from(mins[i] / fssize).floor()) as f32;
            maxs[i] = (f64::from(ssize) * f64::from(maxs[i] / fssize).ceil()) as f32;
            size[i] = (maxs[i] - mins[i]) / fssize + 1.0;
        }

        // the two largest axis will be the lightmap size
        let mut vecs = [Vec3([0.0; 3]); 2];

        let pn = [plane.normal[0].abs(), plane.normal[1].abs(), plane.normal[2].abs()];
        let inv = (1.0 / f64::from(ssize)) as f32;

        let (mut w, mut h, axis);
        if pn[0] >= pn[1] && pn[0] >= pn[2] {
            w = size[1] as i32;
            h = size[2] as i32;
            axis = 0;
            vecs[0][1] = inv;
            vecs[1][2] = inv;
        } else if pn[1] >= pn[0] && pn[1] >= pn[2] {
            w = size[0] as i32;
            h = size[2] as i32;
            axis = 1;
            vecs[0][0] = inv;
            vecs[1][2] = inv;
        } else {
            w = size[0] as i32;
            h = size[1] as i32;
            axis = 2;
            vecs[0][0] = inv;
            vecs[1][1] = inv;
        }

        if plane.normal[axis] == 0.0 {
            bail!("Chose a 0 valued axis");
        }

        if w > LIGHTMAP_WIDTH as i32 {
            let scale = LIGHTMAP_WIDTH as f32 / w as f32;
            vecs[0] = Vec3([scale * vecs[0][0], scale * vecs[0][1], scale * vecs[0][2]]);
            w = LIGHTMAP_WIDTH as i32;
        }

        if h > LIGHTMAP_HEIGHT as i32 {
            let scale = LIGHTMAP_HEIGHT as f32 / h as f32;
            vecs[1] = Vec3([scale * vecs[1][0], scale * vecs[1][1], scale * vecs[1][2]]);
            h = LIGHTMAP_HEIGHT as i32;
        }

        self.lm.c_exact_lightmap += w * h;

        let Some((x, y)) = self.lm.alloc_or_new_page(w, h) else {
            return self.lightmap_failed(s);
        };

        // set the lightmap texture coordinates in the drawVerts
        let ds = &mut self.draw_surfs[s];
        ds.lightmap_num = self.lm.num_lightmaps - 1;
        ds.lightmap_width = w;
        ds.lightmap_height = h;
        ds.lightmap_x = x;
        ds.lightmap_y = y;

        for v in &mut ds.verts {
            let delta = Vec3(v.xyz) - mins;
            let s = (f64::from(dot(delta, vecs[0]) + x as f32) + 0.5) as f32;
            let t = (f64::from(dot(delta, vecs[1]) + y as f32) + 0.5) as f32;
            v.lightmap[0] = s / LIGHTMAP_WIDTH as f32;
            v.lightmap[1] = t / LIGHTMAP_HEIGHT as f32;
        }

        // calculate the world coordinates of the lightmap samples

        // project mins onto plane to get origin
        let mut d = dot(mins, plane.normal) - plane.dist;
        d /= plane.normal[axis];
        let mut origin = mins;
        origin[axis] -= d;

        // project stepped lightmap blocks and subtract to get planevecs
        for vec in &mut vecs {
            let (normalized, len) = vector_normalize(*vec);
            let scale = 1.0 / f64::from(len);
            *vec = Vec3(std::array::from_fn(|k| (scale * f64::from(normalized[k])) as f32));
            let mut d = dot(*vec, plane.normal);
            d /= plane.normal[axis];
            vec[axis] -= d;
        }

        ds.lightmap_origin = origin;
        ds.lightmap_vecs[0] = vecs[0];
        ds.lightmap_vecs[1] = vecs[1];
        ds.lightmap_vecs[2] = plane.normal;
        Ok(())
    }

    /// `AllocateLightmaps`.
    pub fn allocate_lightmaps(&mut self, e: usize) -> Result<()> {
        qprintf!("--- AllocateLightmaps ---\n");

        // sort all surfaces by shader so common shaders will usually
        // be in the same lightmap
        self.lm.surfs_on_shader.clear();

        for i in self.entities[e].first_draw_surf..self.draw_surfs.len() {
            let ds = &self.draw_surfs[i];
            if ds.verts.is_empty() {
                continue; // leftover from a surface subdivision
            }
            if ds.misc_model {
                continue;
            }
            if !ds.patch {
                let Some(side) = ds.side.as_ref() else {
                    bail!("AllocateLightmaps: surface without a side");
                };
                let normal = self.planes[side.planenum as usize].normal;
                self.draw_surfs[i].lightmap_vecs[2] = normal;
            }

            // search for this shader
            let shader = self.draw_surfs[i].shader;
            match self.lm.surfs_on_shader.iter_mut().find(|(sh, _)| *sh == shader) {
                Some((_, list)) => list.push(i),
                None => {
                    if self.lm.surfs_on_shader.len() >= MAX_MAP_SHADERS {
                        bail!("MAX_MAP_SHADERS");
                    }
                    self.lm.surfs_on_shader.push((shader, vec![i]));
                }
            }
        }
        qprintf!("{:5} unique shaders\n", self.lm.surfs_on_shader.len());

        // for each shader, allocate lightmaps for each surface
        let lists = std::mem::take(&mut self.lm.surfs_on_shader);
        for (shader, list) in &lists {
            let flags = self.shaders[*shader].surface_flags;

            // the nextOnShader chain: most recently added first
            for &s in list.iter().rev() {
                // some surfaces don't need lightmaps allocated for them
                if flags & SURF_NOLIGHTMAP != 0 {
                    self.draw_surfs[s].lightmap_num = -1;
                } else if flags & SURF_POINTLIGHT != 0 {
                    self.draw_surfs[s].lightmap_num = -3;
                } else {
                    self.allocate_lightmap_for_surface(s)?;
                }
            }
        }
        self.lm.surfs_on_shader = lists;

        qprintf!("{:7} exact lightmap texels\n", self.lm.c_exact_lightmap);
        qprintf!("{:7} block lightmap texels\n", self.lm.num_lightmaps * (LIGHTMAP_WIDTH * LIGHTMAP_HEIGHT) as i32);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_pack_and_overflow() {
        let mut lm = LightmapState::new();
        // the leftmost of the lowest spots (a later spot must be strictly
        // lower to replace it)
        assert_eq!(lm.alloc_lm_block(64, 10), Some((0, 0)));
        assert_eq!(lm.alloc_lm_block(64, 10), Some((64, 0)));
        assert_eq!(lm.alloc_lm_block(10, 5), Some((0, 10)));
        assert_eq!(lm.alloc_lm_block(128, 120), None);
        assert_eq!(lm.alloc_or_new_page(128, 120), Some((0, 0)));
        assert_eq!(lm.num_lightmaps, 2);
    }
}
