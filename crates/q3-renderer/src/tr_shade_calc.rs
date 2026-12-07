//! Per-vertex deforms, colors and texture coordinates for the stages of
//! `tess`. Port of `tr_shade_calc.c`. Group D.
//!
//! C passes the destination array; here it is always
//! `tess.svars.colors` (color functions) or `tess.svars.texcoords[bundle]`
//! (texture coordinate functions). Wave forms and texmods are `Copy`, so
//! callers copy them out of the shader stage before calling.

use crate::{TexModInfo, TrRenderer, WaveForm};

impl TrRenderer {
    /// `RB_DeformTessGeometry`: applies the shader's deforms to `tess`.
    pub fn rb_deform_tess_geometry(&mut self) {
        todo!("RB_DeformTessGeometry")
    }

    /// `RB_CalcEnvironmentTexCoords`.
    pub fn rb_calc_environment_tex_coords(&mut self, bundle: usize) {
        let _ = bundle;
        todo!("RB_CalcEnvironmentTexCoords")
    }

    /// `RB_CalcFogTexCoords`.
    pub fn rb_calc_fog_tex_coords(&mut self, bundle: usize) {
        let _ = bundle;
        todo!("RB_CalcFogTexCoords")
    }

    /// `RB_CalcScrollTexCoords`.
    pub fn rb_calc_scroll_tex_coords(&mut self, scroll: [f32; 2], bundle: usize) {
        let _ = (scroll, bundle);
        todo!("RB_CalcScrollTexCoords")
    }

    /// `RB_CalcRotateTexCoords`.
    pub fn rb_calc_rotate_tex_coords(&mut self, rot_speed: f32, bundle: usize) {
        let _ = (rot_speed, bundle);
        todo!("RB_CalcRotateTexCoords")
    }

    /// `RB_CalcScaleTexCoords`.
    pub fn rb_calc_scale_tex_coords(&mut self, scale: [f32; 2], bundle: usize) {
        let _ = (scale, bundle);
        todo!("RB_CalcScaleTexCoords")
    }

    /// `RB_CalcTurbulentTexCoords`.
    pub fn rb_calc_turbulent_tex_coords(&mut self, wf: &WaveForm, bundle: usize) {
        let _ = (wf, bundle);
        todo!("RB_CalcTurbulentTexCoords")
    }

    /// `RB_CalcTransformTexCoords`.
    pub fn rb_calc_transform_tex_coords(&mut self, tmi: &TexModInfo, bundle: usize) {
        let _ = (tmi, bundle);
        todo!("RB_CalcTransformTexCoords")
    }

    /// `RB_CalcStretchTexCoords`.
    pub fn rb_calc_stretch_tex_coords(&mut self, wf: &WaveForm, bundle: usize) {
        let _ = (wf, bundle);
        todo!("RB_CalcStretchTexCoords")
    }

    /// `RB_CalcModulateColorsByFog`.
    pub fn rb_calc_modulate_colors_by_fog(&mut self) {
        todo!("RB_CalcModulateColorsByFog")
    }

    /// `RB_CalcModulateAlphasByFog`.
    pub fn rb_calc_modulate_alphas_by_fog(&mut self) {
        todo!("RB_CalcModulateAlphasByFog")
    }

    /// `RB_CalcModulateRGBAsByFog`.
    pub fn rb_calc_modulate_rgbas_by_fog(&mut self) {
        todo!("RB_CalcModulateRGBAsByFog")
    }

    /// `RB_CalcWaveAlpha`.
    pub fn rb_calc_wave_alpha(&mut self, wf: &WaveForm) {
        let _ = wf;
        todo!("RB_CalcWaveAlpha")
    }

    /// `RB_CalcWaveColor`.
    pub fn rb_calc_wave_color(&mut self, wf: &WaveForm) {
        let _ = wf;
        todo!("RB_CalcWaveColor")
    }

    /// `RB_CalcAlphaFromEntity`.
    pub fn rb_calc_alpha_from_entity(&mut self) {
        todo!("RB_CalcAlphaFromEntity")
    }

    /// `RB_CalcAlphaFromOneMinusEntity`.
    pub fn rb_calc_alpha_from_one_minus_entity(&mut self) {
        todo!("RB_CalcAlphaFromOneMinusEntity")
    }

    /// `RB_CalcColorFromEntity`.
    pub fn rb_calc_color_from_entity(&mut self) {
        todo!("RB_CalcColorFromEntity")
    }

    /// `RB_CalcColorFromOneMinusEntity`.
    pub fn rb_calc_color_from_one_minus_entity(&mut self) {
        todo!("RB_CalcColorFromOneMinusEntity")
    }

    /// `RB_CalcSpecularAlpha`.
    pub fn rb_calc_specular_alpha(&mut self) {
        todo!("RB_CalcSpecularAlpha")
    }

    /// `RB_CalcDiffuseColor`.
    pub fn rb_calc_diffuse_color(&mut self) {
        todo!("RB_CalcDiffuseColor")
    }
}
