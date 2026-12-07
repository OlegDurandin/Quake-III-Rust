//! Scene building: entities, polys and dlights the cgame adds each frame.
//! Port of `tr_scene.c`. Group C.

use q3_client::refapi::{PolyVert, RefDef, RefEntity};
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::TrRenderer;

/// The statics of tr_scene.c: the frame's counts in [`crate::BackEndData`]
/// and where the current scene starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SceneModState {
    pub first_scene_draw_surf: usize,
    pub num_dlights: usize,
    pub first_scene_dlight: usize,
    pub num_entities: usize,
    pub first_scene_entity: usize,
    pub num_polys: usize,
    pub first_scene_poly: usize,
    pub num_poly_verts: usize,
}

impl TrRenderer {
    /// `R_ToggleSmpFrame`: starts a new frame's back end data (no SMP: just
    /// resets the command list and the scene counts).
    pub fn r_toggle_smp_frame(&mut self) {
        todo!("R_ToggleSmpFrame")
    }

    /// `RE_ClearScene`: the next scene starts after the current one.
    pub fn re_clear_scene(&mut self) {
        todo!("RE_ClearScene")
    }

    /// `R_AddPolygonSurfaces`: draw surfaces for the scene's polys.
    pub fn r_add_polygon_surfaces(&mut self) {
        todo!("R_AddPolygonSurfaces")
    }

    /// `RE_AddPolyToScene`: `num` polys of `verts.len() / num` vertexes.
    /// ERR_DROP for a null shader.
    pub fn re_add_poly_to_scene(
        &mut self,
        h_shader: i32,
        verts: &[PolyVert],
        num: i32,
    ) -> Q3Result<()> {
        let _ = (h_shader, verts, num);
        todo!("RE_AddPolyToScene")
    }

    /// `RE_AddRefEntityToScene`. ERR_DROP for a bad `reType`.
    pub fn re_add_ref_entity_to_scene(&mut self, ent: &RefEntity) -> Q3Result<()> {
        let _ = ent;
        todo!("RE_AddRefEntityToScene")
    }

    /// `RE_AddLightToScene`.
    pub fn re_add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
        let _ = (org, intensity, r, g, b);
        todo!("RE_AddLightToScene")
    }

    /// `RE_AddAdditiveLightToScene`.
    pub fn re_add_additive_light_to_scene(
        &mut self,
        org: Vec3,
        intensity: f32,
        r: f32,
        g: f32,
        b: f32,
    ) {
        let _ = (org, intensity, r, g, b);
        todo!("RE_AddAdditiveLightToScene")
    }

    /// `RE_RenderScene`: renders the scene into `fd`'s viewport.
    /// ERR_DROP without a world model unless `RDF_NOWORLDMODEL`.
    pub fn re_render_scene(&mut self, com: &mut Common, fd: &RefDef) -> Q3Result<()> {
        let _ = (com, fd);
        todo!("RE_RenderScene")
    }
}
