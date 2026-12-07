//! Stencil shadow volumes (`r_shadows 2`) and projected planar shadows
//! (`r_shadows 3`). Port of `tr_shadows.c`. Group D.

use q3_common::error::Q3Result;

use crate::{SHADER_MAX_VERTEXES, TrRenderer};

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
}

impl Default for ShadowModState {
    fn default() -> Self {
        ShadowModState {
            edge_defs: vec![[EdgeDef::default(); MAX_EDGE_DEFS]; SHADER_MAX_VERTEXES],
            num_edge_defs: vec![0; SHADER_MAX_VERTEXES],
            facing: vec![0; crate::SHADER_MAX_INDEXES / 3],
        }
    }
}

impl TrRenderer {
    /// `RB_ShadowTessEnd`: renders the shadow volume of `tess` into the
    /// stencil buffer.
    pub fn rb_shadow_tess_end(&mut self) -> Q3Result<()> {
        todo!("RB_ShadowTessEnd")
    }

    /// `RB_ShadowFinish`: darkens the stenciled pixels.
    pub fn rb_shadow_finish(&mut self) -> Q3Result<()> {
        todo!("RB_ShadowFinish")
    }

    /// `RB_ProjectionShadowDeform`: flattens `tess` onto the entity's
    /// shadow plane.
    pub fn rb_projection_shadow_deform(&mut self) {
        todo!("RB_ProjectionShadowDeform")
    }
}
