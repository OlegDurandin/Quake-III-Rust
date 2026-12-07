//! Sky boxes, cloud layers and the sun. Port of `tr_sky.c`. Group D.

use q3_common::error::Q3Result;

use crate::TrRenderer;

/// `SKY_SUBDIVISIONS`.
pub const SKY_SUBDIVISIONS: usize = 8;
/// `HALF_SKY_SUBDIVISIONS`.
pub const HALF_SKY_SUBDIVISIONS: usize = SKY_SUBDIVISIONS / 2;

/// The statics of tr_sky.c.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyModState {
    pub sky_mins: [[f32; 6]; 2],
    pub sky_maxs: [[f32; 6]; 2],
    pub sky_min: f32,
    pub sky_max: f32,
    /// `s_cloudTexCoords`.
    pub cloud_tex_coords: [[[[f32; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
    /// `s_cloudTexP`.
    pub cloud_tex_p: [[[f32; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
    /// `s_skyPoints`.
    pub sky_points: [[[f32; 4]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
    /// `s_skyTexCoords`.
    pub sky_tex_coords: [[[f32; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
}

impl Default for SkyModState {
    fn default() -> Self {
        SkyModState {
            sky_mins: [[0.0; 6]; 2],
            sky_maxs: [[0.0; 6]; 2],
            sky_min: 0.0,
            sky_max: 0.0,
            cloud_tex_coords: [[[[0.0; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
            cloud_tex_p: [[[0.0; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
            sky_points: [[[0.0; 4]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
            sky_tex_coords: [[[0.0; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
        }
    }
}

impl TrRenderer {
    /// `RB_StageIteratorSky`: draws the outer box, the cloud layers
    /// (`R_BuildCloudData`) and the inner box of the sky surfaces in
    /// `tess`.
    pub fn rb_stage_iterator_sky(&mut self) -> Q3Result<()> {
        todo!("RB_StageIteratorSky")
    }

    /// `R_InitSkyTexCoords`: the cloud layer texture coordinates for
    /// `cloud_layer_height` (called by the shader parser for `skyParms`).
    pub fn r_init_sky_tex_coords(&mut self, cloud_layer_height: f32) {
        let _ = cloud_layer_height;
        todo!("R_InitSkyTexCoords")
    }

    /// `RB_DrawSun`.
    pub fn rb_draw_sun(&mut self) -> Q3Result<()> {
        todo!("RB_DrawSun")
    }
}
