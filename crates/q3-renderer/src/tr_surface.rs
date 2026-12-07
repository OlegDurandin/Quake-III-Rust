//! Tessellating each kind of surface into `tess` (`rb_surfaceTable`):
//! polys, faces, grids, triangles, MD3 meshes, sprites, beams, rails,
//! lightning, flares. Port of `tr_surface.c`. Group E.

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::{SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES, SurfaceRef, TrRenderer};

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
        let _ = (verts, indexes);
        todo!("RB_CheckOverflow")
    }

    /// `RB_AddQuadStamp`.
    pub fn rb_add_quad_stamp(&mut self, origin: Vec3, left: Vec3, up: Vec3, color: [u8; 4]) {
        let _ = (origin, left, up, color);
        todo!("RB_AddQuadStamp")
    }

    /// `RB_AddQuadStampExt`.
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
        let _ = (origin, left, up, color, s1, t1, s2, t2);
        todo!("RB_AddQuadStampExt")
    }

    /// `rb_surfaceTable[*surface](surface)`: tessellates `surface` into
    /// `tess` (`RB_SurfacePolychain`, `RB_SurfaceFace`, `RB_SurfaceGrid`,
    /// `RB_SurfaceTriangles`, `RB_SurfaceMesh`, `RB_SurfaceAnim`,
    /// `RB_SurfaceFlare`, `RB_SurfaceEntity`, `RB_SurfaceDisplayList`,
    /// `RB_SurfaceBad`, `RB_SurfaceSkip`).
    pub fn rb_surface(&mut self, surface: SurfaceRef) -> Q3Result<()> {
        let _ = surface;
        todo!("rb_surfaceTable")
    }
}
