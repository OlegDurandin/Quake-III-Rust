//! Dynamic lights and the light grid. Port of `tr_light.c`. Group B.

use q3_shared::math::Vec3;

use crate::{Dlight, OrientationR, TrRenderer};

/// `R_TransformDlights`: each dlight's origin in the local coordinate
/// system of `ori` (`transformed`).
pub fn r_transform_dlights(dlights: &mut [Dlight], ori: &OrientationR) {
    let _ = (dlights, ori);
    todo!("R_TransformDlights")
}

impl TrRenderer {
    /// `R_DlightBmodel`: dlight bits of brush model `bmodel` (an index into
    /// `tr.world.bmodels`) for `tr.current_entity`.
    pub fn r_dlight_bmodel(&mut self, bmodel: usize) {
        let _ = bmodel;
        todo!("R_DlightBmodel")
    }

    /// `R_SetupEntityLighting`: ambient/directed light and direction of
    /// scene entity `ent` (index into `back_end_data.entities`) from the
    /// light grid of `tr.refdef` and its dlights.
    pub fn r_setup_entity_lighting(&mut self, ent: usize) {
        let _ = ent;
        todo!("R_SetupEntityLighting")
    }

    /// `R_LightForPoint`: `(ambient, directed, dir)` from the light grid;
    /// `None` without a world light grid.
    pub fn r_light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
        let _ = point;
        todo!("R_LightForPoint")
    }
}
