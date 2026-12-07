//! Shading the tessellated surfaces: stage iterators, multitexture,
//! dlight and fog passes. Port of `tr_shade.c`. Group D.

use q3_common::error::Q3Result;

use crate::{ShaderIndex, StageIterator, TrRenderer};

/// The statics of tr_shade.c.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShadeModState {
    /// `setArraysOnce`.
    pub set_arrays_once: bool,
}

impl TrRenderer {
    /// `RB_BeginSurface`: starts batching surfaces for `shader` (following
    /// its remap) with fog `fog_num`.
    pub fn rb_begin_surface(&mut self, shader: ShaderIndex, fog_num: i32) {
        let _ = (shader, fog_num);
        todo!("RB_BeginSurface")
    }

    /// `RB_EndSurface`: draws the batch with the shader's stage iterator
    /// (and shadows, `r_showtris`, `r_shownormals`). ERR_DROP if the batch
    /// overflowed.
    pub fn rb_end_surface(&mut self) -> Q3Result<()> {
        todo!("RB_EndSurface")
    }

    /// Calls the stage iterator `it` (the C function pointer
    /// `tess.currentStageIteratorFunc`; `Sky` is in tr_sky).
    pub fn rb_run_stage_iterator(&mut self, it: StageIterator) -> Q3Result<()> {
        let _ = it;
        todo!("currentStageIteratorFunc")
    }

    /// `RB_StageIteratorGeneric`.
    pub fn rb_stage_iterator_generic(&mut self) -> Q3Result<()> {
        todo!("RB_StageIteratorGeneric")
    }

    /// `RB_StageIteratorVertexLitTexture`.
    pub fn rb_stage_iterator_vertex_lit_texture(&mut self) -> Q3Result<()> {
        todo!("RB_StageIteratorVertexLitTexture")
    }

    /// `RB_StageIteratorLightmappedMultitexture`.
    pub fn rb_stage_iterator_lightmapped_multitexture(&mut self) -> Q3Result<()> {
        todo!("RB_StageIteratorLightmappedMultitexture")
    }
}
