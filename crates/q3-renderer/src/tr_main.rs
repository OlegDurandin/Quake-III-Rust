//! The front end's view setup: culling, entity orientation, portals and
//! mirrors, draw surface generation and sorting. Port of `tr_main.c`.
//! Group C.

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::{OrientationR, ShaderIndex, SurfaceRef, TrRefEntity, TrRenderer, ViewParms};

/// `R_RotateForEntity`: the orientation (and model matrix) of `ent` as
/// seen from `view_parms`.
pub fn r_rotate_for_entity(ent: &TrRefEntity, view_parms: &ViewParms) -> OrientationR {
    let _ = (ent, view_parms);
    todo!("R_RotateForEntity")
}

/// `R_TransformModelToClip`: `(eye, clip)` coordinates of `src`.
pub fn r_transform_model_to_clip(
    src: Vec3,
    model_matrix: &[f32; 16],
    projection_matrix: &[f32; 16],
) -> ([f32; 4], [f32; 4]) {
    let _ = (src, model_matrix, projection_matrix);
    todo!("R_TransformModelToClip")
}

/// `R_TransformClipToWindow`: `(normalized, window)` coordinates of a clip
/// space point in `view`.
pub fn r_transform_clip_to_window(clip: &[f32; 4], view: &ViewParms) -> ([f32; 4], [f32; 4]) {
    let _ = (clip, view);
    todo!("R_TransformClipToWindow")
}

impl TrRenderer {
    /// `R_AddDrawSurf`: appends a draw surface for the current entity
    /// (`tr.shifted_entity_num`) to `back_end_data.draw_surfs` (wrapping
    /// with `DRAWSURF_MASK`, as C does).
    pub fn r_add_draw_surf(
        &mut self,
        surface: SurfaceRef,
        shader: ShaderIndex,
        fog_index: i32,
        dlight_map: i32,
    ) {
        let _ = (surface, shader, fog_index, dlight_map);
        todo!("R_AddDrawSurf")
    }

    /// `R_DecomposeSort`: `(entity_num, shader, fog_num, dlight_map)` of a
    /// sort key; `shader` is a `tr.shaders` index (via `sorted_shaders`).
    pub fn r_decompose_sort(&self, sort: u32) -> (i32, ShaderIndex, i32, i32) {
        let _ = sort;
        todo!("R_DecomposeSort")
    }

    /// `R_CullLocalBox`: `CULL_IN` / `CULL_CLIP` / `CULL_OUT` of a box in
    /// the current entity's (`tr.ori`) space.
    pub fn r_cull_local_box(&self, bounds: &[Vec3; 2]) -> i32 {
        let _ = bounds;
        todo!("R_CullLocalBox")
    }

    /// `R_CullPointAndRadius`: a world space sphere against the frustum.
    pub fn r_cull_point_and_radius(&self, origin: Vec3, radius: f32) -> i32 {
        let _ = (origin, radius);
        todo!("R_CullPointAndRadius")
    }

    /// `R_CullLocalPointAndRadius`: a sphere in the current entity's space.
    pub fn r_cull_local_point_and_radius(&self, origin: Vec3, radius: f32) -> i32 {
        let _ = (origin, radius);
        todo!("R_CullLocalPointAndRadius")
    }

    /// `R_LocalNormalToWorld` (with `tr.ori`).
    pub fn r_local_normal_to_world(&self, local: Vec3) -> Vec3 {
        let _ = local;
        todo!("R_LocalNormalToWorld")
    }

    /// `R_LocalPointToWorld` (with `tr.ori`).
    pub fn r_local_point_to_world(&self, local: Vec3) -> Vec3 {
        let _ = local;
        todo!("R_LocalPointToWorld")
    }

    /// `R_RenderView`: generates and sorts the draw surfaces of a view
    /// (recursing for portals) and queues a draw surfaces command. `com`
    /// is for `R_DebugGraphics` (`ri.CM_DrawDebugSurface` → `com.cm`, and
    /// the render command flush).
    pub fn r_render_view(&mut self, com: &mut Common, parms: &ViewParms) -> Q3Result<()> {
        let _ = (com, parms);
        todo!("R_RenderView")
    }
}
