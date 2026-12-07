//! World map loading: lightmaps, shaders, surfaces (faces, patches with
//! stitching, triangle soups, flares), nodes, fogs, light grid, entities.
//! Port of `tr_bsp.c`. Group B.
//!
//! Raw pointers into the file buffer become owned data
//! in [`World`](crate::World). Patch grids are tessellated with
//! [`tr_curve`](crate::tr_curve).

use q3_common::common::Common;
use q3_common::error::Q3Result;

use crate::TrRenderer;

impl TrRenderer {
    /// `RE_LoadWorldMap`: loads `name` (e.g. `maps/q3dm17.bsp`) into
    /// `tr.world`, creating its lightmaps and shaders. ERR_DROP if a world
    /// is already loaded, the file is missing or has the wrong version.
    pub fn re_load_world_map(&mut self, com: &mut Common, name: &str) -> Q3Result<()> {
        let _ = (com, name);
        todo!("RE_LoadWorldMap")
    }

    /// `RE_SetWorldVisData`: the collision model's PVS, used instead of the
    /// BSP's own visibility lump when present.
    pub fn re_set_world_vis_data(&mut self, vis: &[u8]) {
        let _ = vis;
        todo!("RE_SetWorldVisData")
    }

    /// `R_GetEntityToken`: the next token of the world's entity string
    /// (`COM_Parse`); `None` at the end.
    pub fn r_get_entity_token(&mut self) -> Option<String> {
        todo!("R_GetEntityToken")
    }
}
