//! Adding world and brush model surfaces to the view: PVS marking, BSP
//! traversal with frustum culling, dlight bits. Port of `tr_world.c`.
//! Group B.

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::TrRenderer;

impl TrRenderer {
    /// `R_AddBrushModelSurfaces`: the surfaces of the brush model of scene
    /// entity `ent` (an index into `back_end_data.entities`; it is
    /// `tr.current_entity`).
    pub fn r_add_brush_model_surfaces(&mut self, ent: usize) {
        let _ = ent;
        todo!("R_AddBrushModelSurfaces")
    }

    /// `R_AddWorldSurfaces`: marks the leaves visible from the view
    /// cluster (`R_MarkLeaves`) and adds the world's surfaces.
    pub fn r_add_world_surfaces(&mut self) -> Q3Result<()> {
        todo!("R_AddWorldSurfaces")
    }

    /// `R_inPVS`. C reads the collision model's PVS (`CM_ClusterPVS`); the
    /// renderer's own world vis is the same data.
    pub fn r_in_pvs(&self, p1: Vec3, p2: Vec3) -> bool {
        let _ = (p1, p2);
        todo!("R_inPVS")
    }
}
