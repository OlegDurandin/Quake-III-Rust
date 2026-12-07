//! Stencil shadow volumes (`r_shadows 2`) and projected planar shadows
//! (`r_shadows 3`). Port of `tr_shadows.c`. Group D.
//!
//! For a projection shadow:
//!
//! ```text
//! point[x] += light vector * ( z - shadow plane )
//! point[y] +=
//! point[z] = shadow plane
//! ```

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::qgl;
use crate::{
    CullType, GLS_DEPTHMASK_TRUE, GLS_DSTBLEND_ZERO, GLS_SRCBLEND_DST_COLOR, GLS_SRCBLEND_ONE,
    SHADER_MAX_VERTEXES, TrRenderer,
};

/// `MAX_EDGE_DEFS`.
pub const MAX_EDGE_DEFS: usize = 32;

/// `edgeDef_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EdgeDef {
    pub i2: i32,
    pub facing: i32,
}

/// The statics of tr_shadows.c.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowModState {
    /// `edgeDefs[SHADER_MAX_VERTEXES][MAX_EDGE_DEFS]`.
    pub edge_defs: Vec<[EdgeDef; MAX_EDGE_DEFS]>,
    /// `numEdgeDefs`.
    pub num_edge_defs: Vec<i32>,
    /// `facing[SHADER_MAX_INDEXES/3]`.
    pub facing: Vec<i32>,
    /// ioq3 `shadowXyz`: the vertexes projected away from the light (C
    /// stores them after the surface's own vertexes in `tess.xyz`).
    pub shadow_xyz: Vec<[f32; 3]>,
}

impl Default for ShadowModState {
    fn default() -> Self {
        ShadowModState {
            edge_defs: vec![[EdgeDef::default(); MAX_EDGE_DEFS]; SHADER_MAX_VERTEXES],
            num_edge_defs: vec![0; SHADER_MAX_VERTEXES],
            facing: vec![0; crate::SHADER_MAX_INDEXES / 3],
            shadow_xyz: vec![[0.0; 3]; SHADER_MAX_VERTEXES],
        }
    }
}

impl ShadowModState {
    /// `R_AddEdgeDef`.
    pub fn add_edge_def(&mut self, i1: usize, i2: usize, facing: i32) {
        let c = self.num_edge_defs[i1] as usize;
        if c == MAX_EDGE_DEFS {
            return; // overflow
        }
        self.edge_defs[i1][c] = EdgeDef { i2: i2 as i32, facing };
        self.num_edge_defs[i1] += 1;
    }

    /// The edge setup of `RB_ShadowTessEnd`: projects the vertexes away
    /// from the light and records which triangles face it.
    pub fn build_edges(&mut self, xyz: &[[f32; 4]], indexes: &[u32], light_dir: Vec3) {
        let nv = xyz.len().min(SHADER_MAX_VERTEXES);

        // project vertexes away from light direction
        for (i, v) in xyz.iter().take(nv).enumerate() {
            let p = Vec3::new(v[0], v[1], v[2]).ma(-512.0, light_dir);
            self.shadow_xyz[i] = p.0;
        }

        // decide which triangles face the light
        self.num_edge_defs[..nv].fill(0);

        for (i, tri) in indexes.as_chunks::<3>().0.iter().enumerate() {
            let (i1, i2, i3) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            // bounds safety on the index data (not in C)
            if i1 >= nv || i2 >= nv || i3 >= nv || i >= self.facing.len() {
                continue;
            }

            let v1 = Vec3::new(xyz[i1][0], xyz[i1][1], xyz[i1][2]);
            let v2 = Vec3::new(xyz[i2][0], xyz[i2][1], xyz[i2][2]);
            let v3 = Vec3::new(xyz[i3][0], xyz[i3][1], xyz[i3][2]);

            let d1 = v2 - v1;
            let d2 = v3 - v1;
            let normal = d1.cross(d2);

            let d = normal.dot(light_dir);
            self.facing[i] = if d > 0.0 { 1 } else { 0 };

            // create the edges
            let f = self.facing[i];
            self.add_edge_def(i1, i2, f);
            self.add_edge_def(i2, i3, f);
            self.add_edge_def(i3, i1, f);
        }
    }

    /// The silhouette edges `R_RenderShadowEdges` draws for the first
    /// `num_vertexes` vertexes: an edge is NOT a silhouette edge if its
    /// face doesn't face the light, or if it has a reverse paired edge that
    /// also faces the light. A well behaved polyhedron would have exactly
    /// two faces for each edge, but lots of models have dangling edges or
    /// overfanned edges.
    pub fn silhouette_edges(&self, num_vertexes: usize) -> Vec<(usize, usize)> {
        let mut edges = Vec::new();
        for i in 0..num_vertexes.min(SHADER_MAX_VERTEXES) {
            let c = self.num_edge_defs[i] as usize;
            for j in 0..c {
                let e = self.edge_defs[i][j];
                if e.facing == 0 {
                    continue;
                }

                let mut hit = [0; 2];

                let i2 = e.i2 as usize;
                let c2 = self.num_edge_defs[i2] as usize;
                for e2 in &self.edge_defs[i2][..c2] {
                    if e2.i2 as usize == i {
                        hit[(e2.facing & 1) as usize] += 1;
                    }
                }

                // if it doesn't share the edge with another front facing
                // triangle, it is a sil edge
                if hit[1] == 0 {
                    edges.push((i, i2));
                }
            }
        }
        edges
    }
}

/// The ground plane math of `RB_ProjectionShadowDeform`: flattens `xyz`
/// onto the plane at height `ground_dist` below the entity along
/// `light_dir`, for the entity axis `axis`.
pub fn projection_shadow_deform(
    xyz: &mut [[f32; 4]],
    axis: &[Vec3; 3],
    ground_dist: f32,
    light_dir: Vec3,
) {
    let ground = Vec3::new(axis[0][2], axis[1][2], axis[2][2]);

    let mut light_dir = light_dir;
    let mut d = light_dir.dot(ground);
    // don't let the shadows get too long or go negative
    if (d as f64) < 0.5 {
        light_dir = light_dir.ma((0.5 - d as f64) as f32, ground);
        d = light_dir.dot(ground);
    }
    let d = (1.0 / d as f64) as f32;

    let light = Vec3::new(light_dir[0] * d, light_dir[1] * d, light_dir[2] * d);

    for p in xyz {
        let h = Vec3::new(p[0], p[1], p[2]).dot(ground) + ground_dist;

        p[0] -= light[0] * h;
        p[1] -= light[1] * h;
        p[2] -= light[2] * h;
    }
}

impl TrRenderer {
    /// `R_RenderShadowEdges`.
    fn r_render_shadow_edges(&self, edges: &[(usize, usize)]) {
        let gl = self.gl();
        let sx = &self.shadows.shadow_xyz;
        // SAFETY: current context; the vertex pointers are to `tess` and
        // `self.shadows` arrays.
        unsafe {
            for &(i, i2) in edges {
                gl.begin(qgl::GL_TRIANGLE_STRIP);
                gl.vertex3fv(self.tess.xyz[i].as_ptr());
                gl.vertex3fv(sx[i].as_ptr());
                gl.vertex3fv(self.tess.xyz[i2].as_ptr());
                gl.vertex3fv(sx[i2].as_ptr());
                gl.end();
            }
        }
    }

    /// `RB_ShadowTessEnd`: renders the shadow volume of `tess` into the
    /// stencil buffer.
    ///
    /// ioq3 fixes: the projected vertexes go to their own array (C needs
    /// half of `tess.xyz` free and skips bigger surfaces), and culling is
    /// set through `GL_Cull` so the state cache stays right (the mirror
    /// handling is in `GL_Cull`).
    pub fn rb_shadow_tess_end(&mut self) -> Q3Result<()> {
        if self.gl_config.stencil_bits < 4 {
            return Ok(());
        }

        let light_dir = self.entity(self.back_end.current_entity).light_dir;

        let nv = self.tess.num_vertexes.min(SHADER_MAX_VERTEXES);
        let ni = self.tess.num_indexes.min(crate::SHADER_MAX_INDEXES);
        self.shadows.build_edges(&self.tess.xyz[..nv], &self.tess.indexes[..ni], light_dir);
        let edges = self.shadows.silhouette_edges(nv);

        // draw the silhouette edges

        self.gl_bind(self.tr.white_image);
        self.gl_state(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ZERO)?;
        let gl = self.gl();
        // SAFETY: current context.
        unsafe {
            gl.color3f(0.2, 0.2, 0.2);

            // don't write to the color buffer
            gl.color_mask(qgl::GL_FALSE, qgl::GL_FALSE, qgl::GL_FALSE, qgl::GL_FALSE);

            gl.enable(qgl::GL_STENCIL_TEST);
            gl.stencil_func(qgl::GL_ALWAYS, 1, 255);
        }

        self.gl_cull(CullType::BackSided);
        // SAFETY: current context.
        unsafe { gl.stencil_op(qgl::GL_KEEP, qgl::GL_KEEP, qgl::GL_INCR) };

        self.r_render_shadow_edges(&edges);

        self.gl_cull(CullType::FrontSided);
        // SAFETY: current context.
        unsafe { gl.stencil_op(qgl::GL_KEEP, qgl::GL_KEEP, qgl::GL_DECR) };

        self.r_render_shadow_edges(&edges);

        // reenable writing to the color buffer
        // SAFETY: current context.
        unsafe { gl.color_mask(qgl::GL_TRUE, qgl::GL_TRUE, qgl::GL_TRUE, qgl::GL_TRUE) };
        Ok(())
    }

    /// `RB_ShadowFinish`: darkens everything that is in a shadow volume.
    /// This is delayed until everything has been shadowed, because
    /// otherwise shadows from different body parts would overlap and
    /// double darken.
    ///
    /// ioq3 fix: culling is disabled through `GL_Cull`.
    pub fn rb_shadow_finish(&mut self) -> Q3Result<()> {
        if self.cvars.r_shadows.integer() != 2 {
            return Ok(());
        }
        if self.gl_config.stencil_bits < 4 {
            return Ok(());
        }
        let gl = self.gl();
        // SAFETY: current context.
        unsafe {
            gl.enable(qgl::GL_STENCIL_TEST);
            gl.stencil_func(qgl::GL_NOTEQUAL, 0, 255);

            gl.disable(qgl::GL_CLIP_PLANE0);
        }
        self.gl_cull(CullType::TwoSided);

        self.gl_bind(self.tr.white_image);

        // SAFETY: current context.
        unsafe {
            gl.load_identity();
            gl.color3f(0.6, 0.6, 0.6);
        }
        self.gl_state(GLS_DEPTHMASK_TRUE | GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO)?;

        // SAFETY: current context.
        unsafe {
            gl.begin(qgl::GL_QUADS);
            gl.vertex3f(-100.0, 100.0, -10.0);
            gl.vertex3f(100.0, 100.0, -10.0);
            gl.vertex3f(100.0, -100.0, -10.0);
            gl.vertex3f(-100.0, -100.0, -10.0);
            gl.end();

            gl.color4f(1.0, 1.0, 1.0, 1.0);
            gl.disable(qgl::GL_STENCIL_TEST);
        }
        Ok(())
    }

    /// `RB_ProjectionShadowDeform`: flattens `tess` onto the entity's
    /// shadow plane.
    pub fn rb_projection_shadow_deform(&mut self) {
        let ent = *self.entity(self.back_end.current_entity);
        let ground_dist = self.back_end.ori.origin[2] - ent.e.shadow_plane;
        let axis = self.back_end.ori.axis;
        let n = self.tess.num_vertexes.min(SHADER_MAX_VERTEXES);
        projection_shadow_deform(&mut self.tess.xyz[..n], &axis, ground_dist, ent.light_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_onto_ground() {
        let axis = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        // light straight down: points drop onto z = -ground_dist
        let mut xyz = [[1.0, 2.0, 30.0, 0.0], [5.0, 6.0, -4.0, 0.0]];
        projection_shadow_deform(&mut xyz, &axis, 24.0, Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(xyz, [[1.0, 2.0, -24.0, 0.0], [5.0, 6.0, -24.0, 0.0]]);

        // a slanted light shifts along its direction
        let mut xyz = [[0.0, 0.0, 10.0, 0.0]];
        let l = Vec3::new(1.0, 0.0, 1.0);
        projection_shadow_deform(&mut xyz, &axis, 0.0, l);
        assert_eq!(xyz, [[-10.0, 0.0, 0.0, 0.0]]);

        // too flat lights are steepened to d = 0.5
        let mut xyz = [[0.0, 0.0, 10.0, 0.0]];
        projection_shadow_deform(&mut xyz, &axis, 0.0, Vec3::new(1.0, 0.0, 0.0));
        assert!(xyz[0][2].abs() < 1e-6);
        assert!((xyz[0][0] + 20.0).abs() < 1e-5, "{xyz:?}");
    }

    #[test]
    fn silhouette_of_a_tetrahedron() {
        let mut s = ShadowModState::default();
        // a closed tetrahedron with outward winding (CCW seen from outside
        // gives an outward cross product)
        let xyz = [
            [0.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let indexes = [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3];
        // light pointing down -z: `facing` means normal . lightDir > 0
        s.build_edges(&xyz, &indexes, Vec3::new(0.0, 0.0, -1.0));
        // only the bottom face (normal -z) faces along the light direction
        assert_eq!(&s.facing[..4], &[1, 0, 0, 0]);
        let mut edges = s.silhouette_edges(4);
        edges.sort();
        // the bottom triangle's three edges are the silhouette
        assert_eq!(edges, vec![(0, 2), (1, 0), (2, 1)]);
        assert_eq!(s.shadow_xyz[3], [0.0, 0.0, 513.0]);

        // a light along the slanted face's normal makes it the only facing one
        s.build_edges(&xyz, &indexes, Vec3::new(1.0, 1.0, 1.0));
        assert_eq!(&s.facing[..4], &[0, 0, 0, 1]);
        assert_eq!(s.silhouette_edges(4).len(), 3);
    }

    #[test]
    fn edge_def_overflow() {
        let mut s = ShadowModState::default();
        for k in 0..MAX_EDGE_DEFS + 5 {
            s.add_edge_def(0, k % 7, 1);
        }
        assert_eq!(s.num_edge_defs[0] as usize, MAX_EDGE_DEFS);
    }
}
