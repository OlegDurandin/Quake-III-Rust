//! Model registration and loading (MD3, MD4; brush models come from the
//! world), tags and bounds. Port of `tr_model.c`. Group E. Also holds
//! `RE_BeginRegistration`, as in C.

use q3_client::refapi::{GlConfig, Orientation};
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::{Model, ModelIndex, TrRenderer};

impl TrRenderer {
    /// `R_ModelInit`: model 0 is the bad model.
    pub fn r_model_init(&mut self) {
        todo!("R_ModelInit")
    }

    /// `RE_RegisterModel`: loads `name` (.md3 with `_1`/`_2` lods, or
    /// .md4); returns the handle, 0 if not found.
    pub fn re_register_model(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        let _ = (com, name);
        todo!("RE_RegisterModel")
    }

    /// `R_AllocModel`: a new empty model; `None` if there are
    /// `MAX_MOD_KNOWN` already. Brush models are allocated by tr_bsp.
    pub fn r_alloc_model(&mut self) -> Option<ModelIndex> {
        todo!("R_AllocModel")
    }

    /// `R_GetModelByHandle`: out of range handles give model 0.
    pub fn r_get_model_by_handle(&self, h_model: i32) -> &Model {
        let _ = h_model;
        todo!("R_GetModelByHandle")
    }

    /// `R_LerpTag`: the interpolated tag `tag_name` of an MD3; `None` if
    /// not found.
    pub fn r_lerp_tag(
        &self,
        handle: i32,
        start_frame: i32,
        end_frame: i32,
        frac: f32,
        tag_name: &str,
    ) -> Option<Orientation> {
        let _ = (handle, start_frame, end_frame, frac, tag_name);
        todo!("R_LerpTag")
    }

    /// `R_ModelBounds`: `(mins, maxs)` (frame 0 for MD3).
    pub fn r_model_bounds(&self, handle: i32) -> (Vec3, Vec3) {
        let _ = handle;
        todo!("R_ModelBounds")
    }

    /// `R_Modellist_f` (`modellist`).
    pub fn r_modellist_f(&self) {
        todo!("R_Modellist_f")
    }

    /// `RE_BeginRegistration`: `R_Init`, then returns `glConfig`; clears
    /// the scene and flares and resets `tr.view_cluster`.
    pub fn re_begin_registration(&mut self, com: &mut Common) -> Q3Result<GlConfig> {
        let _ = com;
        todo!("RE_BeginRegistration")
    }
}
