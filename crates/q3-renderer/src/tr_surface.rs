//! Tessellating each kind of surface into `tess` (`rb_surfaceTable`):
//! polys, faces, grids, triangles, MD3 meshes, sprites, beams, rails,
//! lightning, flares. Port of `tr_surface.c`. Group E.
//!
//! All of this is back end: `backEnd.currentEntity` is valid,
//! `RB_BeginSurface` has been called for the surface's shader and the
//! modelview matrix is set.

use q3_client::refapi::{RT_BEAM, RT_LIGHTNING, RT_RAIL_CORE, RT_RAIL_RINGS, RT_SPRITE};
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::com_printf;
use q3_shared::math::{
    Vec3, make_normal_vectors, perpendicular_vector, rotate_point_around_vector,
};

use crate::qfiles::{MD3_XYZ_SCALE, Md3Surface, Md3XyzNormal};
use crate::qgl::{GL_LINES, GL_TRIANGLE_STRIP};
use crate::tr_flares::FlareKey;
use crate::native_math::{render_mul_add, render_normalize_fast};
use crate::{
    FUNCTABLE_MASK, FUNCTABLE_SIZE, GLS_DEFAULT, GLS_DSTBLEND_ONE, GLS_SRCBLEND_ONE, MAX_GRID_SIZE,
    ModelData, SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES, ShaderCommands, SrfSurfaceFace,
    SrfTriangles, SurfaceData, SurfaceRef, TrRenderer,
};

/// `NUM_BEAM_SEGS`.
const NUM_BEAM_SEGS: usize = 6;

/// Decodes an MD3 lat/long normal with the sine table (`LerpMeshVertexes`):
/// X = cos(lat) * sin(long), Y = sin(lat) * sin(long), Z = cos(long).
#[inline]
pub(crate) fn decode_md3_normal(sin_table: &[f32; FUNCTABLE_SIZE], normal: i16) -> [f32; 3] {
    let n = normal as i32;
    let lat = (((n >> 8) & 0xff) as usize) * (FUNCTABLE_SIZE / 256);
    let lng = ((n & 0xff) as usize) * (FUNCTABLE_SIZE / 256);
    [
        sin_table[(lat + (FUNCTABLE_SIZE / 4)) & FUNCTABLE_MASK] * sin_table[lng],
        sin_table[lat] * sin_table[lng],
        sin_table[(lng + (FUNCTABLE_SIZE / 4)) & FUNCTABLE_MASK],
    ]
}

/// `VectorArrayNormalize`: `VectorNormalizeFast` on each normal (the
/// inputs are always close to length 1).
fn vector_array_normalize(normals: &mut [[f32; 4]]) {
    for n in normals {
        let mut v = Vec3::new(n[0], n[1], n[2]);
        render_normalize_fast(&mut v);
        n[..3].copy_from_slice(&v.0);
    }
}

/// `LerpMeshVertexes`: the xyz and normals of `surf` for `frame` /
/// `oldframe` into `tess` at `tess.num_vertexes`. The frames are clamped
/// to the surface's (they were validated against the model's frame count
/// by `R_AddMD3Surfaces`; C reads past the surface for a surface with
/// fewer frames).
fn lerp_mesh_vertexes(
    tess: &mut ShaderCommands,
    sin_table: &[f32; FUNCTABLE_SIZE],
    surf: &Md3Surface,
    frame: i32,
    oldframe: i32,
    backlerp: f32,
) {
    let num_verts = surf.num_verts;
    let last = surf.num_frames.saturating_sub(1) as i32;
    let frame_verts = |f: i32| -> &[Md3XyzNormal] {
        let start = f.clamp(0, last) as usize * num_verts;
        surf.xyz_normals
            .get(start..start + num_verts)
            .unwrap_or(&[])
    };
    let base = tess.num_vertexes;
    let new_xyz = frame_verts(frame);

    let new_xyz_scale = (MD3_XYZ_SCALE * (1.0 - backlerp as f64)) as f32;
    let new_normal_scale = (1.0 - backlerp as f64) as f32;

    if backlerp == 0.0 {
        // just copy the vertexes
        for (j, v) in new_xyz.iter().enumerate() {
            let out = &mut tess.xyz[base + j];
            for k in 0..3 {
                out[k] = v.xyz[k] as f32 * new_xyz_scale;
            }
            let n = decode_md3_normal(sin_table, v.normal);
            tess.normal[base + j][..3].copy_from_slice(&n);
        }
    } else {
        // interpolate and copy the vertex and normal
        let old_xyz = frame_verts(oldframe);
        let old_xyz_scale = (MD3_XYZ_SCALE * backlerp as f64) as f32;
        let old_normal_scale = backlerp;

        for (j, (nv, ov)) in new_xyz.iter().zip(old_xyz).enumerate() {
            // interpolate the xyz
            let out = &mut tess.xyz[base + j];
            for k in 0..3 {
                out[k] = render_mul_add(ov.xyz[k] as f32, old_xyz_scale, nv.xyz[k] as f32 * new_xyz_scale);
            }

            // FIXME: interpolate lat/long instead?
            let un = decode_md3_normal(sin_table, nv.normal);
            let uo = decode_md3_normal(sin_table, ov.normal);
            let out = &mut tess.normal[base + j];
            for k in 0..3 {
                out[k] = render_mul_add(uo[k], old_normal_scale, un[k] * new_normal_scale);
            }
        }
        vector_array_normalize(&mut tess.normal[base..base + num_verts]);
    }
}

/// `RB_SurfaceTriangles`.
fn rb_surface_triangles(tess: &mut ShaderCommands, srf: &SrfTriangles, needs_normal: bool) {
    let dlight_bits = srf.dlight_bits;
    tess.dlight_bits |= dlight_bits;

    let nv = tess.num_vertexes;
    let ni = tess.num_indexes;
    for (i, &idx) in srf.indexes.iter().enumerate() {
        tess.indexes[ni + i] = (nv as i32 + idx) as u32;
    }
    tess.num_indexes += srf.indexes.len();

    for (i, dv) in srf.verts.iter().enumerate() {
        let n = nv + i;
        tess.xyz[n][..3].copy_from_slice(&dv.xyz.0);
        if needs_normal {
            tess.normal[n][..3].copy_from_slice(&dv.normal.0);
        }
        tess.tex_coords[n][0] = dv.st;
        tess.tex_coords[n][1] = dv.lightmap;
        tess.vertex_colors[n] = dv.color;
        tess.vertex_dlight_bits[n] = dlight_bits;
    }

    tess.num_vertexes += srf.verts.len();
}

/// `RB_SurfaceFace`. The packed color (8th float of each point) is the
/// four color bytes in memory order (`f32::from_ne_bytes`).
fn rb_surface_face(tess: &mut ShaderCommands, surf: &SrfSurfaceFace, needs_normal: bool) {
    let dlight_bits = surf.dlight_bits;
    tess.dlight_bits |= dlight_bits;

    let bob = tess.num_vertexes;
    let ni = tess.num_indexes;
    for (i, &idx) in surf.indices.iter().enumerate() {
        tess.indexes[ni + i] = (idx as u32).wrapping_add(bob as u32);
    }
    tess.num_indexes += surf.indices.len();

    let num_points = surf.points.len();
    if needs_normal {
        let normal = surf.plane.normal;
        for n in &mut tess.normal[bob..bob + num_points] {
            n[..3].copy_from_slice(&normal.0);
        }
    }

    for (i, v) in surf.points.iter().enumerate() {
        let ndx = bob + i;
        tess.xyz[ndx][..3].copy_from_slice(&v[..3]);
        tess.tex_coords[ndx][0] = [v[3], v[4]];
        tess.tex_coords[ndx][1] = [v[5], v[6]];
        tess.vertex_colors[ndx] = v[7].to_ne_bytes();
        tess.vertex_dlight_bits[ndx] = dlight_bits;
    }

    tess.num_vertexes += num_points;
}

impl TrRenderer {
    /// `RB_CHECKOVERFLOW`: flushes the batch if `verts` / `indexes` more
    /// wouldn't fit.
    #[inline]
    pub fn rb_checkoverflow(&mut self, verts: usize, indexes: usize) -> Q3Result<()> {
        if self.tess.num_vertexes + verts >= SHADER_MAX_VERTEXES
            || self.tess.num_indexes + indexes >= SHADER_MAX_INDEXES
        {
            self.rb_check_overflow(verts, indexes)?;
        }
        Ok(())
    }

    /// `RB_CheckOverflow`: ends and restarts the surface; ERR_DROP if a
    /// single surface is too big.
    pub fn rb_check_overflow(&mut self, verts: usize, indexes: usize) -> Q3Result<()> {
        if self.tess.num_vertexes + verts < SHADER_MAX_VERTEXES
            && self.tess.num_indexes + indexes < SHADER_MAX_INDEXES
        {
            return Ok(());
        }

        self.rb_end_surface()?;

        if verts >= SHADER_MAX_VERTEXES {
            drop_error!(
                "RB_CheckOverflow: verts > MAX ({} > {})",
                verts,
                SHADER_MAX_VERTEXES
            );
        }
        if indexes >= SHADER_MAX_INDEXES {
            drop_error!(
                "RB_CheckOverflow: indices > MAX ({} > {})",
                indexes,
                SHADER_MAX_INDEXES
            );
        }

        self.rb_begin_surface(self.tess.shader, self.tess.fog_num);
        Ok(())
    }

    /// A quad of four corners in order with one colour, through the
    /// tessellator: what a [`Backend`](crate::backend::Backend) draws in
    /// place of the immediate-mode GL of `RB_SurfaceAxis` and
    /// `RB_SurfaceBeam` (our extension). Dropped with a message if the
    /// batch can't be flushed, as `RB_AddQuadStampExt`.
    pub fn backend_quad(&mut self, corners: [Vec3; 4], color: [u8; 4]) {
        if let Err(e) = self.rb_checkoverflow(4, 6) {
            com_printf!("backend_quad: {}\n", e);
            return;
        }
        let normal = (corners[1] - corners[0]).cross(corners[3] - corners[0]).normalized().0;
        let tess = &mut *self.tess;
        let ndx = tess.num_vertexes;
        let ni = tess.num_indexes;
        let n = ndx as u32;
        tess.indexes[ni..ni + 6].copy_from_slice(&[n, n + 1, n + 2, n, n + 2, n + 3]);
        let st = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        for (k, c) in corners.iter().enumerate() {
            tess.xyz[ndx + k] = [c[0], c[1], c[2], 1.0];
            tess.normal[ndx + k] = [normal[0], normal[1], normal[2], 0.0];
            tess.tex_coords[ndx + k] = [st[k], st[k]];
            tess.vertex_colors[ndx + k] = color;
        }
        tess.num_vertexes += 4;
        tess.num_indexes += 6;
    }

    /// `RB_AddQuadStamp`.
    pub fn rb_add_quad_stamp(&mut self, origin: Vec3, left: Vec3, up: Vec3, color: [u8; 4]) {
        self.rb_add_quad_stamp_ext(origin, left, up, color, 0.0, 0.0, 1.0, 1.0);
    }

    /// `RB_AddQuadStampExt`. A failure to flush a full batch (which C
    /// would ERR_DROP on) is printed and the quad dropped.
    #[allow(clippy::too_many_arguments)]
    pub fn rb_add_quad_stamp_ext(
        &mut self,
        origin: Vec3,
        left: Vec3,
        up: Vec3,
        color: [u8; 4],
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
    ) {
        if let Err(e) = self.rb_checkoverflow(4, 6) {
            com_printf!("RB_AddQuadStampExt: {}\n", e);
            return;
        }

        let normal = -self.back_end.view_parms.ori.axis[0];
        let tess = &mut *self.tess;
        let ndx = tess.num_vertexes;
        let ni = tess.num_indexes;

        // triangle indexes for a simple quad
        let n = ndx as u32;
        tess.indexes[ni..ni + 6].copy_from_slice(&[n, n + 1, n + 3, n + 3, n + 1, n + 2]);

        for k in 0..3 {
            tess.xyz[ndx][k] = origin[k] + left[k] + up[k];
            tess.xyz[ndx + 1][k] = origin[k] - left[k] + up[k];
            tess.xyz[ndx + 2][k] = origin[k] - left[k] - up[k];
            tess.xyz[ndx + 3][k] = origin[k] + left[k] - up[k];
        }

        // constant normal all the way around
        for n in &mut tess.normal[ndx..ndx + 4] {
            n[..3].copy_from_slice(&normal.0);
        }

        // standard square texture coordinates
        let st = [[s1, t1], [s2, t1], [s2, t2], [s1, t2]];
        for (i, st) in st.into_iter().enumerate() {
            tess.tex_coords[ndx + i] = [st, st];
        }

        // constant color all the way around
        // should this be identity and let the shader specify from entity?
        tess.vertex_colors[ndx..ndx + 4].fill(color);

        tess.num_vertexes += 4;
        tess.num_indexes += 6;
    }

    /// `rb_surfaceTable[*surface](surface)`: tessellates `surface` into
    /// `tess` (`RB_SurfacePolychain`, `RB_SurfaceFace`, `RB_SurfaceGrid`,
    /// `RB_SurfaceTriangles`, `RB_SurfaceMesh`, `RB_SurfaceAnim`,
    /// `RB_SurfaceFlare`, `RB_SurfaceEntity`, `RB_SurfaceDisplayList`,
    /// `RB_SurfaceBad`, `RB_SurfaceSkip`).
    pub fn rb_surface(&mut self, surface: SurfaceRef) -> Q3Result<()> {
        match surface {
            SurfaceRef::Bad => self.rb_surface_bad(),
            SurfaceRef::Skip => {}
            SurfaceRef::World(i) => self.rb_surface_world(i as usize)?,
            SurfaceRef::Poly(i) => self.rb_surface_polychain(i as usize)?,
            SurfaceRef::Md3 {
                model,
                lod,
                surface,
            } => self.rb_surface_mesh(model as usize, lod as usize, surface as usize)?,
            SurfaceRef::Md4 { model, surface } => {
                self.rb_surface_anim(model as usize, surface as usize)?
            }
            SurfaceRef::Entity => self.rb_surface_entity()?,
            SurfaceRef::DisplayList(list) => self.rb_surface_display_list(list),
        }
        Ok(())
    }

    /// `RB_SurfaceBad`.
    fn rb_surface_bad(&self) {
        com_printf!("Bad surface tesselated.\n");
    }

    /// A world surface: dispatches on its `SurfaceData`.
    fn rb_surface_world(&mut self, i: usize) -> Q3Result<()> {
        let Some(world) = self.tr.world.as_deref() else {
            self.rb_surface_bad();
            return Ok(());
        };
        let Some(surf) = world.surfaces.get(i) else {
            self.rb_surface_bad();
            return Ok(());
        };
        let (verts, indexes) = match &surf.data {
            SurfaceData::Bad => {
                self.rb_surface_bad();
                return Ok(());
            }
            SurfaceData::Skip => return Ok(()),
            SurfaceData::Grid(_) => return self.rb_surface_grid(i),
            SurfaceData::Flare(f) => {
                let f = *f;
                self.rb_surface_flare(i, f.origin, f.color, f.normal);
                return Ok(());
            }
            SurfaceData::Face(f) => (f.points.len(), f.indices.len()),
            SurfaceData::Triangles(t) => (t.verts.len(), t.indexes.len()),
        };

        self.rb_checkoverflow(verts, indexes)?;

        let needs_normal = self.tr.shaders[self.tess.shader].needs_normal;
        let world = self.tr.world.as_deref().unwrap();
        let tess = &mut *self.tess;
        match &world.surfaces[i].data {
            SurfaceData::Face(f) => rb_surface_face(tess, f, needs_normal),
            SurfaceData::Triangles(t) => rb_surface_triangles(tess, t, needs_normal),
            _ => {}
        }
        Ok(())
    }

    /// `RB_SurfacePolychain`: a cgame polygon as a triangle fan.
    fn rb_surface_polychain(&mut self, i: usize) -> Q3Result<()> {
        let Some(&p) = self.back_end_data.polys.get(i) else {
            return Ok(());
        };
        self.rb_checkoverflow(p.num_verts, 3 * p.num_verts.saturating_sub(2))?;

        let verts = &self.back_end_data.poly_verts[p.first_vert..p.first_vert + p.num_verts];
        let tess = &mut *self.tess;

        // fan triangles into the tess array
        let first = tess.num_vertexes;
        for (j, v) in verts.iter().enumerate() {
            let n = first + j;
            tess.xyz[n][..3].copy_from_slice(&v.xyz.0);
            tess.tex_coords[n][0] = v.st;
            tess.vertex_colors[n] = v.modulate;
        }

        // generate fan indexes into the tess array
        for j in 0..p.num_verts.saturating_sub(2) {
            let ni = tess.num_indexes;
            tess.indexes[ni] = first as u32;
            tess.indexes[ni + 1] = (first + j + 1) as u32;
            tess.indexes[ni + 2] = (first + j + 2) as u32;
            tess.num_indexes += 3;
        }

        tess.num_vertexes = first + p.num_verts;
        Ok(())
    }

    /// `RB_SurfaceMesh`: an MD3 surface, lerped between the current
    /// entity's frames.
    fn rb_surface_mesh(&mut self, model: usize, lod: usize, surface: usize) -> Q3Result<()> {
        let md3 = match &self.tr.models.get(model).map(|m| &m.data) {
            Some(ModelData::Mesh(lods)) => match lods.get(lod) {
                Some(m) => m.clone(),
                None => return Ok(()),
            },
            _ => return Ok(()),
        };
        let Some(surface) = md3.surfaces.get(surface) else {
            return Ok(());
        };
        let e = self.entity(self.back_end.current_entity).e;

        let backlerp = if e.oldframe == e.frame {
            0.0
        } else {
            e.backlerp
        };

        self.rb_checkoverflow(surface.num_verts, surface.triangles.len() * 3)?;

        let tess = &mut *self.tess;
        lerp_mesh_vertexes(
            tess,
            &self.tr.sin_table,
            surface,
            e.frame,
            e.oldframe,
            backlerp,
        );

        let bob = tess.num_indexes;
        let doug = tess.num_vertexes;
        for (j, t) in surface.triangles.iter().enumerate() {
            for k in 0..3 {
                tess.indexes[bob + j * 3 + k] = (doug as i32 + t[k]) as u32;
            }
        }
        tess.num_indexes += surface.triangles.len() * 3;

        for (j, st) in surface.st.iter().enumerate() {
            tess.tex_coords[doug + j][0] = *st;
            // FIXME: fill in lightmapST for completeness?
        }

        tess.num_vertexes += surface.num_verts;
        Ok(())
    }

    /// `LodErrorForVolume`: the allowed curve error for a grid at `local`
    /// (in the current entity's space) with `radius`.
    fn lod_error_for_volume(&self, local: Vec3, radius: f32) -> f32 {
        let curve_error = self.cvars.r_lod_curve_error.value();
        // never let it go negative
        if curve_error < 0.0 {
            return 0.0;
        }

        let or = &self.back_end.ori;
        let mut world = Vec3::ZERO;
        for k in 0..3 {
            world[k] = local[0] * or.axis[0][k]
                + local[1] * or.axis[1][k]
                + local[2] * or.axis[2][k]
                + or.origin[k];
        }

        let vor = &self.back_end.view_parms.ori;
        let world = world - vor.origin;
        let mut d = world.dot(vor.axis[0]);

        if d < 0.0 {
            d = -d;
        }
        d -= radius;
        if d < 1.0 {
            d = 1.0;
        }

        curve_error / d
    }

    /// `RB_SurfaceGrid`: just copy the grid of points and triangulate,
    /// skipping the rows and columns whose error is below the allowed LOD
    /// error. Very large grids are issued in several batches.
    fn rb_surface_grid(&mut self, i: usize) -> Q3Result<()> {
        // the grid is re-borrowed from the world after each flush
        // (RB_EndSurface / RB_BeginSurface need all of `self`)
        let (dlight_bits, lod_origin, lod_radius) = {
            let SurfaceData::Grid(cv) = &self.world().surfaces[i].data else {
                return Ok(());
            };
            (cv.dlight_bits, cv.lod_origin, cv.lod_radius)
        };
        self.tess.dlight_bits |= dlight_bits;

        // determine the allowable discrepance
        let lod_error = self.lod_error_for_volume(lod_origin, lod_radius);

        // determine which rows and columns of the subdivision
        // we are actually going to use
        let mut width_table = [0usize; MAX_GRID_SIZE];
        let mut height_table = [0usize; MAX_GRID_SIZE];
        let (lod_width, lod_height) = {
            let SurfaceData::Grid(cv) = &self.world().surfaces[i].data else {
                return Ok(());
            };
            let mut lod_width = 1;
            for (k, &err) in cv
                .width_lod_error
                .iter()
                .enumerate()
                .take(cv.width.saturating_sub(1))
                .skip(1)
            {
                if err <= lod_error {
                    width_table[lod_width] = k;
                    lod_width += 1;
                }
            }
            width_table[lod_width] = cv.width.saturating_sub(1);
            lod_width += 1;

            let mut lod_height = 1;
            for (k, &err) in cv
                .height_lod_error
                .iter()
                .enumerate()
                .take(cv.height.saturating_sub(1))
                .skip(1)
            {
                if err <= lod_error {
                    height_table[lod_height] = k;
                    lod_height += 1;
                }
            }
            height_table[lod_height] = cv.height.saturating_sub(1);
            lod_height += 1;
            (lod_width, lod_height)
        };

        // very large grids may have more points or indexes than can be fit
        // in the tess structure, so we may have to issue it in multiple passes
        let mut used = 0;
        while used < lod_height - 1 {
            // see how many rows of both verts and indexes we can add without overflowing
            let (vrows, irows) = loop {
                let vrows = (SHADER_MAX_VERTEXES - self.tess.num_vertexes) / lod_width;
                let irows = (SHADER_MAX_INDEXES - self.tess.num_indexes) / (lod_width * 6);

                // if we don't have enough space for at least one strip, flush the buffer
                if vrows < 2 || irows < 1 {
                    self.rb_end_surface()?;
                    self.rb_begin_surface(self.tess.shader, self.tess.fog_num);
                } else {
                    break (vrows, irows);
                }
            };

            let mut rows = irows;
            if vrows < irows + 1 {
                rows = vrows - 1;
            }
            if used + rows > lod_height {
                rows = lod_height - used;
            }

            let needs_normal = self.tr.shaders[self.tess.shader].needs_normal;
            let SurfaceData::Grid(cv) = &self.tr.world.as_deref().unwrap().surfaces[i].data else {
                return Ok(());
            };
            let tess = &mut *self.tess;
            let num_vertexes = tess.num_vertexes;

            let mut n = num_vertexes;
            for r in 0..rows {
                for &wt in &width_table[..lod_width] {
                    let dv = &cv.verts[height_table[used + r] * cv.width + wt];
                    tess.xyz[n][..3].copy_from_slice(&dv.xyz.0);
                    tess.tex_coords[n][0] = dv.st;
                    tess.tex_coords[n][1] = dv.lightmap;
                    if needs_normal {
                        tess.normal[n][..3].copy_from_slice(&dv.normal.0);
                    }
                    tess.vertex_colors[n] = dv.color;
                    tess.vertex_dlight_bits[n] = dlight_bits;
                    n += 1;
                }
            }

            // add the indexes
            let h = rows - 1;
            let w = lod_width - 1;
            let mut num_indexes = tess.num_indexes;
            for r in 0..h {
                for c in 0..w {
                    // vertex order to be recognized as tristrips
                    let v1 = (num_vertexes + r * lod_width + c + 1) as u32;
                    let v2 = v1 - 1;
                    let v3 = v2 + lod_width as u32;
                    let v4 = v3 + 1;

                    tess.indexes[num_indexes..num_indexes + 6]
                        .copy_from_slice(&[v2, v3, v1, v1, v3, v4]);
                    num_indexes += 6;
                }
            }
            tess.num_indexes = num_indexes;

            tess.num_vertexes += rows * lod_width;

            used += rows - 1;
        }
        Ok(())
    }

    /// `RB_SurfaceFlare`.
    ///
    /// ioq3 fix: adds the flare (`RB_AddFlare`) when `r_flares` is set
    /// (1.32's version is empty, so map flares never showed).
    fn rb_surface_flare(&mut self, i: usize, origin: Vec3, color: Vec3, normal: Vec3) {
        if self.cvars.r_flares.integer() != 0 {
            self.rb_add_flare(
                FlareKey::Surface(i as u32),
                self.tess.fog_num,
                origin,
                color,
                Some(normal),
            );
        }
    }

    /// `RB_SurfaceDisplayList`: all appropriate state must be set in
    /// `RB_BeginSurface` (unused by the game).
    fn rb_surface_display_list(&mut self, list: u32) {
        let gl = self.gl();
        // SAFETY: back end; the context is current.
        unsafe { gl.call_list(list) };
    }

    /// `RB_SurfaceEntity`: entities that have a single procedurally
    /// generated surface.
    fn rb_surface_entity(&mut self) -> Q3Result<()> {
        match self.entity(self.back_end.current_entity).e.re_type {
            RT_SPRITE => self.rb_surface_sprite(),
            RT_BEAM => self.rb_surface_beam()?,
            RT_RAIL_CORE => self.rb_surface_rail_core()?,
            RT_RAIL_RINGS => self.rb_surface_rail_rings()?,
            RT_LIGHTNING => self.rb_surface_lightning_bolt()?,
            _ => self.rb_surface_axis()?,
        }
        Ok(())
    }

    /// `RB_SurfaceSprite`: a camera-facing quad.
    fn rb_surface_sprite(&mut self) {
        let e = self.entity(self.back_end.current_entity).e;
        let axis = self.back_end.view_parms.ori.axis;

        // calculate the xyz locations for the four corners
        let radius = e.radius;
        let (mut left, up) = if e.rotation == 0.0 {
            (axis[1].scale(radius), axis[2].scale(radius))
        } else {
            let ang = (std::f64::consts::PI * e.rotation as f64 / 180.0) as f32;
            let s = (ang as f64).sin() as f32;
            let c = (ang as f64).cos() as f32;

            let left = axis[1].scale(c * radius).ma(-s * radius, axis[2]);
            let up = axis[2].scale(c * radius).ma(s * radius, axis[1]);
            (left, up)
        };
        if self.back_end.view_parms.is_mirror {
            left = -left;
        }

        self.rb_add_quad_stamp(e.origin, left, up, e.shader_rgba);
    }

    /// `RB_SurfaceBeam`: drawn immediately (not through the shader).
    fn rb_surface_beam(&mut self) -> Q3Result<()> {
        let e = self.entity(self.back_end.current_entity).e;

        let direction = e.oldorigin - e.origin;
        let mut normalized_direction = direction;
        if normalized_direction.normalize() == 0.0 {
            return Ok(());
        }

        let perpvec = perpendicular_vector(normalized_direction).scale(4.0);

        let mut start_points = [Vec3::ZERO; NUM_BEAM_SEGS];
        let mut end_points = [Vec3::ZERO; NUM_BEAM_SEGS];
        for i in 0..NUM_BEAM_SEGS {
            let degrees = ((360.0f64 / NUM_BEAM_SEGS as f64) * i as f64) as f32;
            start_points[i] = rotate_point_around_vector(normalized_direction, perpvec, degrees);
            end_points[i] = start_points[i] + direction;
        }

        if self.has_backend {
            // no GL: the strip's quads go through the tessellator instead
            for i in 0..NUM_BEAM_SEGS {
                let (a, b) = (start_points[i], start_points[(i + 1) % NUM_BEAM_SEGS]);
                self.backend_quad([a, a + direction, b + direction, b], [255, 0, 0, 255]);
            }
            return Ok(());
        }

        self.gl_bind(self.tr.white_image);
        self.gl_state(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE)?;

        let gl = self.gl();
        // SAFETY: back end; the context is current and the points outlive
        // the calls.
        unsafe {
            gl.color3f(1.0, 0.0, 0.0);
            gl.begin(GL_TRIANGLE_STRIP);
            for i in 0..=NUM_BEAM_SEGS {
                gl.vertex3fv(start_points[i % NUM_BEAM_SEGS].0.as_ptr());
                gl.vertex3fv(end_points[i % NUM_BEAM_SEGS].0.as_ptr());
            }
            gl.end();
        }
        Ok(())
    }

    /// `DoRailCore`: a quad from `start` to `end`, `span_width` wide along
    /// `up`.
    ///
    /// ioq3 fix: checks for overflow first (1.32 writes past a full batch).
    fn do_rail_core(
        &mut self,
        start: Vec3,
        end: Vec3,
        up: Vec3,
        len: f32,
        span_width: f32,
    ) -> Q3Result<()> {
        self.rb_checkoverflow(4, 6)?;

        let rgba = self.entity(self.back_end.current_entity).e.shader_rgba;
        let t = len / 256.0f32;
        let span_width2 = -span_width;
        let tess = &mut *self.tess;
        let vbase = tess.num_vertexes;

        // FIXME: use quad stamp?
        let verts = [
            (start.ma(span_width, up), [0.0, 0.0], true),
            (start.ma(span_width2, up), [0.0, 1.0], false),
            (end.ma(span_width, up), [t, 0.0], false),
            (end.ma(span_width2, up), [t, 1.0], false),
        ];
        for (k, (xyz, st, dim)) in verts.into_iter().enumerate() {
            let n = vbase + k;
            tess.xyz[n][..3].copy_from_slice(&xyz.0);
            tess.tex_coords[n][0] = st;
            for c in 0..3 {
                tess.vertex_colors[n][c] = if dim {
                    (rgba[c] as f64 * 0.25) as u8
                } else {
                    rgba[c]
                };
            }
        }
        tess.num_vertexes += 4;

        let b = vbase as u32;
        let ni = tess.num_indexes;
        tess.indexes[ni..ni + 6].copy_from_slice(&[b, b + 1, b + 2, b + 2, b + 1, b + 3]);
        tess.num_indexes += 6;
        Ok(())
    }

    /// `DoRailDiscs`: `num_segs` rings along `dir` from `start`.
    fn do_rail_discs(
        &mut self,
        mut num_segs: i32,
        start: Vec3,
        dir: Vec3,
        right: Vec3,
        up: Vec3,
    ) -> Q3Result<()> {
        let span_width = self.cvars.r_rail_width.integer();

        if num_segs > 1 {
            num_segs -= 1;
        }
        if num_segs == 0 {
            return Ok(());
        }

        let scale = 0.25f32;

        let mut pos = [Vec3::ZERO; 4];
        for (i, p) in pos.iter_mut().enumerate() {
            let a = (45 + i * 90) as f64 * std::f64::consts::PI / 180.0f32 as f64;
            let c = a.cos() as f32;
            let s = a.sin() as f32;
            let mut v = Vec3::ZERO;
            for k in 0..3 {
                v[k] = (right[k] * c + up[k] * s) * scale * span_width as f32;
            }
            *p = start + v;

            if num_segs > 1 {
                // offset by 1 segment if we're doing a long distance shot
                *p += dir;
            }
        }

        let rgba = self.entity(self.back_end.current_entity).e.shader_rgba;
        for _ in 0..num_segs {
            self.rb_checkoverflow(4, 6)?;

            let tess = &mut *self.tess;
            for (j, p) in pos.iter_mut().enumerate() {
                let n = tess.num_vertexes;
                tess.xyz[n][..3].copy_from_slice(&p.0);
                tess.tex_coords[n][0] = [(j < 2) as i32 as f32, (j != 0 && j != 3) as i32 as f32];
                tess.vertex_colors[n][..3].copy_from_slice(&rgba[..3]);
                tess.num_vertexes += 1;

                *p += dir;
            }

            let b = (tess.num_vertexes - 4) as u32;
            let ni = tess.num_indexes;
            tess.indexes[ni..ni + 6].copy_from_slice(&[b, b + 1, b + 3, b + 3, b + 1, b + 2]);
            tess.num_indexes += 6;
        }
        Ok(())
    }

    /// `RB_SurfaceRailRings`.
    fn rb_surface_rail_rings(&mut self) -> Q3Result<()> {
        let e = self.entity(self.back_end.current_entity).e;
        let start = e.oldorigin;
        let end = e.origin;

        // compute variables
        let mut vec = end - start;
        let len = vec.normalize() as i32;
        let (right, up) = make_normal_vectors(vec);
        let seg_len = self.cvars.r_rail_segment_length.value();
        let mut num_segs = (len as f32 / seg_len) as i32;
        if num_segs <= 0 {
            num_segs = 1;
        }

        let vec = vec.scale(seg_len);

        self.do_rail_discs(num_segs, start, vec, right, up)
    }

    /// The side vector of a rail / lightning bolt: perpendicular to the
    /// view directions of both ends.
    fn rail_side_vector(&self, start: Vec3, end: Vec3) -> Vec3 {
        let view = self.back_end.view_parms.ori.origin;
        let mut v1 = start - view;
        v1.normalize();
        let mut v2 = end - view;
        v2.normalize();
        let mut right = v1.cross(v2);
        right.normalize();
        right
    }

    /// `RB_SurfaceRailCore`.
    fn rb_surface_rail_core(&mut self) -> Q3Result<()> {
        let e = self.entity(self.back_end.current_entity).e;
        let start = e.oldorigin;
        let end = e.origin;

        let mut vec = end - start;
        let len = vec.normalize() as i32;

        // compute side vector
        let right = self.rail_side_vector(start, end);

        let width = self.cvars.r_rail_core_width.integer() as f32;
        self.do_rail_core(start, end, right, len as f32, width)
    }

    /// `RB_SurfaceLightningBolt`: four rail cores rotated 45 degrees apart.
    fn rb_surface_lightning_bolt(&mut self) -> Q3Result<()> {
        let e = self.entity(self.back_end.current_entity).e;
        let end = e.oldorigin;
        let start = e.origin;

        // compute variables
        let mut vec = end - start;
        let len = vec.normalize() as i32;

        // compute side vector
        let mut right = self.rail_side_vector(start, end);

        for _ in 0..4 {
            self.do_rail_core(start, end, right, len as f32, 8.0)?;
            right = rotate_point_around_vector(vec, right, 45.0);
        }
        Ok(())
    }

    /// `RB_SurfaceAxis`: draws x/y/z lines from the origin for orientation
    /// debugging.
    ///
    /// ioq3 fix: sets `GLS_DEFAULT` first (the lines otherwise draw with
    /// whatever blend state the last shader left).
    ///
    /// With a [`Backend`](crate::backend::Backend) there is no GL: each
    /// axis is a 3 unit wide quad facing the camera, through the
    /// tessellator (our fix; it panicked under wgpu when a model failed to
    /// load).
    pub fn rb_surface_axis(&mut self) -> Q3Result<()> {
        if self.has_backend {
            let eye = self.back_end.ori.view_origin;
            for (k, color) in [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]].into_iter().enumerate() {
                let mut end = Vec3::ZERO;
                end[k] = 16.0;
                let mid = end.scale(0.5);
                let mut side = end.cross(eye - mid);
                if side.normalize() == 0.0 {
                    continue;
                }
                let w = side.scale(1.5);
                self.backend_quad([Vec3::ZERO - w, end - w, end + w, Vec3::ZERO + w], color);
            }
            return Ok(());
        }
        self.gl_bind(self.tr.white_image);
        self.gl_state(GLS_DEFAULT)?;
        let gl = self.gl();
        // SAFETY: back end; the context is current.
        unsafe {
            gl.line_width(3.0);
            gl.begin(GL_LINES);
            gl.color3f(1.0, 0.0, 0.0);
            gl.vertex3f(0.0, 0.0, 0.0);
            gl.vertex3f(16.0, 0.0, 0.0);
            gl.color3f(0.0, 1.0, 0.0);
            gl.vertex3f(0.0, 0.0, 0.0);
            gl.vertex3f(0.0, 16.0, 0.0);
            gl.color3f(0.0, 0.0, 1.0);
            gl.vertex3f(0.0, 0.0, 0.0);
            gl.vertex3f(0.0, 0.0, 16.0);
            gl.end();
            gl.line_width(1.0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use q3_client::refapi::{PolyVert, RT_SPRITE};

    use super::*;
    use crate::tr_model::r_parse_md3;
    use crate::tr_model::test_util::*;
    use crate::{EntityRef, SrfPoly};

    #[test]
    fn mesh_lerp() {
        let Some(mut com) = retail_common() else {
            return;
        };
        let mut r = renderer();
        let name = "models/players/sarge/upper.md3";
        let md3 = r_parse_md3(&com.fs.read_file(name).unwrap(), name).unwrap();
        let surf = md3.surfaces[0].clone();
        let m = r.r_alloc_model().unwrap();
        r.tr.models[m].data = ModelData::Mesh(vec![Rc::new(md3)]);
        r.back_end.current_entity = EntityRef::Scene(0);

        // frame 3 exactly: the decompressed vertexes of that frame
        r.back_end_data.entities[0].e.frame = 3;
        r.back_end_data.entities[0].e.oldframe = 3;
        let sref = SurfaceRef::Md3 {
            model: m as u16,
            lod: 0,
            surface: 0,
        };
        r.rb_surface(sref).unwrap();
        let nv = surf.num_verts;
        assert_eq!(r.tess.num_vertexes, nv);
        assert_eq!(r.tess.num_indexes, surf.triangles.len() * 3);
        let v = surf.xyz_normals[3 * nv + 5];
        for k in 0..3 {
            assert_eq!(r.tess.xyz[5][k], v.xyz[k] as f32 * (1.0 / 64.0));
        }
        let n = &r.tess.normal[5];
        assert!(((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() - 1.0).abs() < 1e-3);
        assert_eq!(r.tess.tex_coords[5][0], surf.st[5]);

        // a second surface in the batch: indexes offset by the first's vertexes
        r.back_end_data.entities[0].e.frame = 4;
        r.back_end_data.entities[0].e.backlerp = 0.25;
        r.rb_surface(sref).unwrap();
        assert_eq!(r.tess.num_vertexes, 2 * nv);
        let ni = surf.triangles.len() * 3;
        assert_eq!(
            r.tess.indexes[ni],
            (nv as i32 + surf.triangles[0][0]) as u32
        );
        let (a, b) = (surf.xyz_normals[3 * nv + 5], surf.xyz_normals[4 * nv + 5]);
        for k in 0..3 {
            let want = a.xyz[k] as f32 * (0.25 / 64.0) + b.xyz[k] as f32 * (0.75 / 64.0);
            assert!((r.tess.xyz[nv + 5][k] - want).abs() < 1e-4);
        }
        let n = &r.tess.normal[nv + 5];
        assert!(((n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() - 1.0).abs() < 1e-2);
    }

    #[test]
    fn sprite_quad() {
        let mut r = renderer();
        r.back_end.current_entity = EntityRef::Scene(0);
        let e = &mut r.back_end_data.entities[0].e;
        e.re_type = RT_SPRITE;
        e.origin = Vec3::new(100.0, 0.0, 0.0);
        e.radius = 8.0;
        e.shader_rgba = [1, 2, 3, 4];
        r.rb_surface(SurfaceRef::Entity).unwrap();

        let t = &r.tess;
        assert_eq!((t.num_vertexes, t.num_indexes), (4, 6));
        assert_eq!(&t.indexes[..6], &[0, 1, 3, 3, 1, 2]);
        // view axis is identity: left = +Y * r, up = +Z * r
        assert_eq!(&t.xyz[0][..3], &[100.0, 8.0, 8.0]);
        assert_eq!(&t.xyz[1][..3], &[100.0, -8.0, 8.0]);
        assert_eq!(&t.xyz[2][..3], &[100.0, -8.0, -8.0]);
        assert_eq!(&t.xyz[3][..3], &[100.0, 8.0, -8.0]);
        assert_eq!(t.tex_coords[2], [[1.0, 1.0], [1.0, 1.0]]);
        assert_eq!(&t.normal[0][..3], &[-1.0, 0.0, 0.0]);
        assert_eq!(t.vertex_colors[3], [1, 2, 3, 4]);

        // rotated 90 degrees: left = -up axis, up = +left axis
        r.tess.num_vertexes = 0;
        r.tess.num_indexes = 0;
        r.back_end_data.entities[0].e.rotation = 90.0;
        r.rb_surface(SurfaceRef::Entity).unwrap();
        let p = &r.tess.xyz[0];
        assert!(
            (p[1] - 8.0).abs() < 1e-5 && (p[2] + 8.0).abs() < 1e-5,
            "{p:?}"
        );
    }

    #[test]
    fn polychain_fan() {
        let mut r = renderer();
        r.back_end_data = crate::BackEndData::new(4, 16);
        for (i, pv) in r.back_end_data.poly_verts.iter_mut().take(5).enumerate() {
            *pv = PolyVert {
                xyz: Vec3::new(i as f32, 0.0, 0.0),
                st: [i as f32, 1.0],
                modulate: [i as u8; 4],
            };
        }
        r.back_end_data.polys[0] = SrfPoly {
            h_shader: 0,
            fog_index: 0,
            first_vert: 0,
            num_verts: 5,
        };
        r.tess.num_vertexes = 2;
        r.rb_surface(SurfaceRef::Poly(0)).unwrap();
        assert_eq!(r.tess.num_vertexes, 7);
        assert_eq!(r.tess.num_indexes, 9);
        assert_eq!(&r.tess.indexes[..9], &[2, 3, 4, 2, 4, 5, 2, 5, 6]);
        assert_eq!(r.tess.xyz[6][0], 4.0);
        assert_eq!(r.tess.vertex_colors[4], [2; 4]);
    }

    #[test]
    fn md3_normal_decode() {
        let r = renderer();
        // lat 0, lng 0: straight up
        assert_eq!(decode_md3_normal(&r.tr.sin_table, 0), [0.0, 0.0, 1.0]);
        // lng 64 (90 degrees), lat 0: +X
        let n = decode_md3_normal(&r.tr.sin_table, 64);
        assert!((n[0] - 1.0).abs() < 1e-6 && n[1].abs() < 1e-6 && n[2].abs() < 1e-6);
        // lat 64, lng 64: +Y
        let n = decode_md3_normal(&r.tr.sin_table, (64 << 8) | 64);
        assert!(n[0].abs() < 1e-6 && (n[1] - 1.0).abs() < 1e-6);
    }
}
