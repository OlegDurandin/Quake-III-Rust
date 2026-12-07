//! Light flares: visibility tests by reading back depth, fading, drawing.
//! Port of `tr_flares.c`. Group E.

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::TrRenderer;

/// `MAX_FLARES`.
pub const MAX_FLARES: usize = 128;
/// `FLARE_STDCOEFF`.
pub const FLARE_STDCOEFF: &str = "150";

/// What a flare belongs to (C: the `void *surface` identity pointer).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlareKey {
    /// A world flare surface (index into `tr.world.surfaces`).
    #[default]
    None,
    Surface(u32),
    /// A dlight (`RB_AddDlightFlares`), by index in the refdef's dlights.
    Dlight(u32),
}

/// `flare_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Flare {
    pub surface: FlareKey,
    /// For recursive portals.
    pub frame_scene_num: i32,
    pub fog_num: i32,
    pub added_frame: i32,
    pub in_portal: bool,
    pub visible: bool,
    pub draws_since_last: i32,
    pub fade_time: i32,
    pub eye_z: f32,
    pub window_x: i32,
    pub window_y: i32,
    pub draw_intensity: f32,
    pub origin: Vec3,
    pub color: Vec3,
}

/// The statics of tr_flares.c (C: a fixed pool of `MAX_FLARES` with
/// active / inactive linked lists).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlareModState {
    pub flares: Vec<Flare>,
    /// Active flares, most recently added first (`r_activeFlares`).
    pub active: Vec<usize>,
    /// Free pool entries (`r_inactiveFlares`).
    pub inactive: Vec<usize>,
}

impl TrRenderer {
    /// `R_ClearFlares`.
    pub fn r_clear_flares(&mut self) {
        todo!("R_ClearFlares")
    }

    /// `RB_AddFlare`: projects `point` and records the flare for this view
    /// if it is on screen.
    pub fn rb_add_flare(
        &mut self,
        surface: FlareKey,
        fog_num: i32,
        point: Vec3,
        color: Vec3,
        normal: Option<Vec3>,
    ) {
        let _ = (surface, fog_num, point, color, normal);
        todo!("RB_AddFlare")
    }

    /// `RB_AddDlightFlares`.
    pub fn rb_add_dlight_flares(&mut self) {
        todo!("RB_AddDlightFlares")
    }

    /// `RB_RenderFlares`: tests visibility (reads depth) and draws the
    /// active flares.
    pub fn rb_render_flares(&mut self) -> Q3Result<()> {
        todo!("RB_RenderFlares")
    }
}
