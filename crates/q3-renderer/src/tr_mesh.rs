//! Adding MD3 surfaces: LOD, culling, fog, shader/skin selection. Port of
//! `tr_mesh.c`. Group E.

use crate::TrRenderer;

impl TrRenderer {
    /// `R_AddMD3Surfaces`: the surfaces of scene entity `ent` (an index
    /// into `back_end_data.entities`; it is `tr.current_entity`, and its
    /// model is `tr.current_model`).
    pub fn r_add_md3_surfaces(&mut self, ent: usize) {
        let _ = ent;
        todo!("R_AddMD3Surfaces")
    }
}
