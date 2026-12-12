//! Drawing a finished tessellator batch: what the stage iterators of
//! `tr_shade.c` (`RB_StageIteratorGeneric`, `..._VertexLitTexture`,
//! `..._LightmappedMultitexture`) do with GL.

use q3_common::error::Q3Result;
use q3_renderer::{TessSink, TrRenderer};

/// The [`TessSink`] of the wgpu renderer.
///
/// M0: draws nothing (TODO: compute the stage colors and texture
/// coordinates with `tr_shade_calc` and record the draws).
#[derive(Debug, Default)]
pub struct WgpuTessSink;

impl TessSink for WgpuTessSink {
    fn flush(&mut self, _tr: &mut TrRenderer) -> Q3Result<()> {
        Ok(())
    }
}
