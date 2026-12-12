//! Stencil shadows (`r_shadows 2`, tr_shadows.c) on wgpu.
//!
//! The silhouette math is the front end's (tr_shadows.rs:
//! [`ShadowModState::build_edges`](q3_renderer::tr_shadows::ShadowModState::build_edges),
//! `silhouette_edges`). Each silhouette edge becomes a quad from the edge
//! to its copy pushed 512 units away from the light; the quads are drawn
//! twice into the stencil with colour writes off, as `RB_ShadowTessEnd`
//! does: back-sided (GL culling of GL back faces) incrementing, then
//! front-sided decrementing, both saturating ([`StencilMode`]). After all
//! the surfaces of a view `RB_ShadowFinish` multiplies the colour by 0.6
//! wherever the count is not 0. The view's depth and stencil are cleared
//! together at the start of the view (`RB_BeginDrawingView` clears the
//! stencil when `r_shadows` is 2).
//!
//! `r_shadows 1` (blob marks) and `3` (`deformVertexes projectionShadow`)
//! are plain surfaces through the generic stage iterator.

use q3_common::error::Q3Result;
use q3_renderer::{
    CullType, GLS_DEPTHMASK_TRUE, GLS_DSTBLEND_ZERO, GLS_SRCBLEND_DST_COLOR, GLS_SRCBLEND_ONE, SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES, TrRenderer,
};

use crate::WgpuTessSink;
use crate::frame::{Frame, IDENTITY};
use crate::pipelines::{StageVertex, StencilMode, TexEnv};
use crate::stage::{bind, key};

/// The indexes of `R_RenderShadowEdges`' four-vertex triangle strip per
/// edge (`xyz[i]`, `shadowXyz[i]`, `xyz[i2]`, `shadowXyz[i2]`) as a
/// triangle list with the strip's winding.
pub fn edge_quad_indexes(num_edges: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(num_edges * 6);
    for e in 0..num_edges as u32 {
        let v = e * 4;
        out.extend_from_slice(&[v, v + 1, v + 2, v + 2, v + 1, v + 3]);
    }
    out
}

impl WgpuTessSink {
    /// `RB_ShadowTessEnd`: renders the shadow volume of `tess` into the
    /// stencil buffer.
    ///
    /// ioq3 fixes, as in tr_shadows.rs: the projected vertexes have their
    /// own array, and the culling goes through `GL_Cull` (with the mirror
    /// flip).
    pub(crate) fn shadow_tess_end(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        if tr.gl_config.stencil_bits < 4 {
            return Ok(());
        }

        let light_dir = tr.entity(tr.back_end.current_entity).light_dir;

        let nv = tr.tess.num_vertexes.min(SHADER_MAX_VERTEXES);
        let ni = tr.tess.num_indexes.min(SHADER_MAX_INDEXES);
        tr.shadows.build_edges(&tr.tess.xyz[..nv], &tr.tess.indexes[..ni], light_dir);
        let edges = tr.shadows.silhouette_edges(nv);
        if edges.is_empty() {
            return Ok(());
        }

        // draw the silhouette edges
        let t0 = bind(tr, frame, tr.tr.white_image);
        let (xyz, sx) = (&tr.tess.xyz, &tr.shadows.shadow_xyz);
        let v = |p: [f32; 3]| StageVertex { position: p, tc0: [0.0; 2], tc1: [0.0; 2], color: [51, 51, 51, 255] };
        let p = |i: usize| [xyz[i][0], xyz[i][1], xyz[i][2]];
        let base = frame.push_vertices(edges.iter().flat_map(|&(i, i2)| [v(p(i)), v(sx[i]), v(p(i2)), v(sx[i2])]));
        let indices = frame.push_indices(&edge_quad_indexes(edges.len()));

        let bits = GLS_SRCBLEND_ONE | GLS_DSTBLEND_ZERO;
        let incr = key(tr, frame, bits, CullType::BackSided, false, TexEnv::None).with_stencil(StencilMode::ShadowIncr);
        frame.draw(incr, t0, None, indices, base);
        let decr = key(tr, frame, bits, CullType::FrontSided, false, TexEnv::None).with_stencil(StencilMode::ShadowDecr);
        frame.draw(decr, t0, None, indices, base);
        Ok(())
    }
}

/// `RB_ShadowFinish`: darkens everything that is in a shadow volume.
/// This is delayed until everything has been shadowed, because otherwise
/// shadows from different body parts would overlap and double darken.
///
/// A quad 10 units in front of the eye under the view's projection, with
/// an identity modelview, no clip plane and no culling (ioq3 fix: through
/// `GL_Cull`), `GL_DST_COLOR, GL_ZERO` by 0.6 where the stencil is not 0.
pub fn shadow_finish(tr: &mut TrRenderer, frame: &mut Frame) {
    if tr.cvars.r_shadows.integer() != 2 {
        return;
    }
    if tr.gl_config.stencil_bits < 4 {
        return;
    }
    let (uniforms, clip_plane) = (frame.uniforms_value(), frame.clip_plane);
    frame.clip_plane = false;
    frame.set_modelview(IDENTITY);

    let t0 = bind(tr, frame, tr.tr.white_image);
    let bits = GLS_DEPTHMASK_TRUE | GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO;
    let k = key(tr, frame, bits, CullType::TwoSided, false, TexEnv::None).with_stencil(StencilMode::NotZero);
    let corners = [[-100.0, 100.0, -10.0], [100.0, 100.0, -10.0], [100.0, -100.0, -10.0], [-100.0, -100.0, -10.0]];
    let base = frame.push_vertices(corners.into_iter().map(|p| StageVertex { position: p, tc0: [0.0; 2], tc1: [0.0; 2], color: [153, 153, 153, 255] }));
    let indices = frame.push_indices(&[0, 1, 2, 0, 2, 3]);
    frame.draw(k, t0, None, indices, base);

    frame.set_uniforms(uniforms);
    frame.clip_plane = clip_plane;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_quads() {
        assert_eq!(edge_quad_indexes(2), [0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7]);
    }
}
