//! MD4 skeletal models. Port of `tr_animation.c`. Group E.

use q3_common::error::Q3Result;

use crate::{ModelIndex, TrRenderer};

impl TrRenderer {
    /// `R_AddAnimSurfaces`: the lod 0 surfaces of scene entity `ent`'s MD4
    /// model.
    pub fn r_add_anim_surfaces(&mut self, ent: usize) {
        let _ = ent;
        todo!("R_AddAnimSurfaces")
    }

    /// `RB_SurfaceAnim`: tessellates MD4 surface `surface` (lod 0) of
    /// `model` for `backEnd.currentEntity`.
    pub fn rb_surface_anim(&mut self, model: ModelIndex, surface: usize) -> Q3Result<()> {
        let _ = (model, surface);
        todo!("RB_SurfaceAnim")
    }
}
