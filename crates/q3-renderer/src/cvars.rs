//! The renderer's cvars (`r_*`, registered by `R_Register` in tr_init.c).
//!
//! Owned by group C (tr_init). Other groups needing a new cvar (e.g. an
//! ioq3 addition) append a field here and to [`RendererCvars::register`].

use q3_common::cvar::{CvarRef, Cvars, flags};

use crate::{MAX_POLYS, MAX_POLYVERTS};

/// Every `cvar_t *r_*` of tr_init.c.
#[derive(Debug, Clone)]
pub struct RendererCvars {
    pub r_flare_size: CvarRef,
    pub r_flare_fade: CvarRef,
    pub r_rail_width: CvarRef,
    pub r_rail_core_width: CvarRef,
    pub r_rail_segment_length: CvarRef,
    pub r_ignore_fast_path: CvarRef,
    pub r_verbose: CvarRef,
    pub r_ignore: CvarRef,
    pub r_display_refresh: CvarRef,
    pub r_detail_textures: CvarRef,
    pub r_znear: CvarRef,
    pub r_smp: CvarRef,
    pub r_show_smp: CvarRef,
    pub r_skip_back_end: CvarRef,
    pub r_ignorehwgamma: CvarRef,
    pub r_allow_high_dpi: CvarRef,
    pub r_measure_overdraw: CvarRef,
    pub r_in_game_video: CvarRef,
    pub r_fastsky: CvarRef,
    pub r_draw_sun: CvarRef,
    pub r_dynamiclight: CvarRef,
    pub r_dlight_backs: CvarRef,
    pub r_lodbias: CvarRef,
    pub r_lodscale: CvarRef,
    pub r_norefresh: CvarRef,
    pub r_drawentities: CvarRef,
    pub r_drawworld: CvarRef,
    pub r_speeds: CvarRef,
    pub r_fullbright: CvarRef,
    pub r_novis: CvarRef,
    pub r_nocull: CvarRef,
    pub r_face_plane_cull: CvarRef,
    pub r_showcluster: CvarRef,
    pub r_nocurves: CvarRef,
    pub r_allow_extensions: CvarRef,
    pub r_ext_compressed_textures: CvarRef,
    pub r_ext_gamma_control: CvarRef,
    pub r_ext_multitexture: CvarRef,
    pub r_ext_compiled_vertex_array: CvarRef,
    pub r_ext_texture_env_add: CvarRef,
    /// ioq3: anisotropic filtering of mipmapped textures (off by default).
    pub r_ext_texture_filter_anisotropic: CvarRef,
    /// ioq3: its degree, clamped to the driver's maximum.
    pub r_ext_max_anisotropy: CvarRef,
    /// ioq3: multisample antialiasing, samples per pixel (0 = off; 0..4 as
    /// in ioq3, 8 allowed too).
    pub r_ext_multisample: CvarRef,
    /// Our extension: a soft shoulder instead of the hard clip of
    /// overbright light in the gamma ramp (0 = off, the retail ramp).
    pub r_tonemap: CvarRef,
    /// Our extension, named as in Quake3e: a glow around bright parts of
    /// the 3D view (0 = off), what counts as bright (displayed
    /// brightness, 0..1+) and how strong the glow is.
    pub r_bloom: CvarRef,
    pub r_bloom_threshold: CvarRef,
    pub r_bloom_intensity: CvarRef,
    /// Our extension: screen-space ambient occlusion (0 = off), its reach
    /// in world units and its strength.
    pub r_ssao: CvarRef,
    /// Our extension, named as in Quake3e: draw into a floating-point
    /// scene buffer and present it through a shader (latched).
    pub r_fbo: CvarRef,
    /// Our extension: with `r_fbo`, draw at 2x the window's size in each
    /// direction and average down (latched).
    pub r_supersample: CvarRef,
    pub r_ssao_radius: CvarRef,
    pub r_ssao_intensity: CvarRef,
    /// Our extension, read only by the wgpu renderer for now (the GL one
    /// ignores them): FXAA on the presented frame (0/1), contrast-adaptive
    /// sharpening (0 = off .. 1), saturation and contrast of the presented
    /// frame (1 = neutral).
    pub r_fxaa: CvarRef,
    pub r_sharpen: CvarRef,
    pub r_saturation: CvarRef,
    pub r_contrast: CvarRef,
    /// Our extension, read only by the wgpu renderer: temporal
    /// antialiasing of the main world view (0/1).
    pub r_taa: CvarRef,
    /// Our extension, read only by the wgpu renderer: extended dynamic
    /// range output where the display has it (0/1, latched: picks the
    /// surface format).
    pub r_hdr: CvarRef,
    /// Our extension: the most the `r_hdr` shoulder may rise above SDR
    /// white, as a multiple of it (the display's headroom caps it too).
    pub r_hdr_peak: CvarRef,
    /// Our extension, read only by the wgpu renderer: screen-space
    /// reflections on the shiny surfaces (0/1, 2 shows them alone).
    pub r_ssr: CvarRef,
    /// Our extension, read only by the wgpu renderer: shafts of sunlight
    /// in the air (0/1, 2 shows them alone).
    pub r_volumetric: CvarRef,
    /// Our extension: the strength of `r_volumetric`'s light.
    pub r_volumetric_intensity: CvarRef,
    /// Our extension (wgpu): depth of field's strength, 0 off.
    pub r_dof: CvarRef,
    /// Our extension (wgpu): motion blur's shutter in 1/60 s, 0 off.
    pub r_motion_blur: CvarRef,
    /// Our extension (wgpu): how much the corners darken, 0 off.
    pub r_vignette: CvarRef,
    /// Our extension (wgpu): film grain's amplitude, 0 off.
    pub r_film_grain: CvarRef,
    /// Our extension (wgpu): chromatic aberration in pixels, 0 off.
    pub r_chromatic_aberration: CvarRef,
    pub r_ignore_gl_errors: CvarRef,
    pub r_logfile: CvarRef,
    pub r_stencilbits: CvarRef,
    pub r_depthbits: CvarRef,
    pub r_colorbits: CvarRef,
    pub r_stereo: CvarRef,
    pub r_primitives: CvarRef,
    pub r_texturebits: CvarRef,
    pub r_draw_buffer: CvarRef,
    pub r_gl_driver: CvarRef,
    pub r_lightmap: CvarRef,
    pub r_vertex_light: CvarRef,
    pub r_ui_full_screen: CvarRef,
    pub r_shadows: CvarRef,
    pub r_flares: CvarRef,
    pub r_mode: CvarRef,
    pub r_nobind: CvarRef,
    pub r_single_shader: CvarRef,
    pub r_round_images_down: CvarRef,
    pub r_color_mip_levels: CvarRef,
    pub r_picmip: CvarRef,
    pub r_showtris: CvarRef,
    pub r_showsky: CvarRef,
    pub r_shownormals: CvarRef,
    pub r_finish: CvarRef,
    pub r_clear: CvarRef,
    pub r_swap_interval: CvarRef,
    pub r_texture_mode: CvarRef,
    pub r_offset_factor: CvarRef,
    pub r_offset_units: CvarRef,
    pub r_gamma: CvarRef,
    pub r_intensity: CvarRef,
    pub r_lockpvs: CvarRef,
    pub r_noportals: CvarRef,
    pub r_portal_only: CvarRef,
    pub r_subdivisions: CvarRef,
    /// Our extension: MD3 models subdivided and rounded at load
    /// ([`crate::tr_model_smooth`]); latched.
    pub r_smooth_models: CvarRef,
    /// Our extension: `r_staticProps`, the `misc_prop` models of a map.
    pub r_static_props: CvarRef,
    pub r_lod_curve_error: CvarRef,
    pub r_fullscreen: CvarRef,
    pub r_customwidth: CvarRef,
    pub r_customheight: CvarRef,
    pub r_customaspect: CvarRef,
    pub r_over_bright_bits: CvarRef,
    pub r_map_over_bright_bits: CvarRef,
    pub r_debug_surface: CvarRef,
    pub r_simple_mip_maps: CvarRef,
    pub r_show_images: CvarRef,
    pub r_ambient_scale: CvarRef,
    pub r_directed_scale: CvarRef,
    pub r_debug_light: CvarRef,
    pub r_debug_sort: CvarRef,
    pub r_print_shaders: CvarRef,
    pub r_save_font_data: CvarRef,
    pub r_maxpolys: CvarRef,
    pub r_maxpolyverts: CvarRef,
}

impl RendererCvars {
    /// The `Cvar_Get` calls of `R_Register` (without its `AssertCvarRange`
    /// checks and command registration, which `r_register` in tr_init
    /// does). Getting an existing cvar again returns the same handle, so
    /// this is called both when the renderer is created and at every
    /// `R_Init` (which applies latched values, as in C).
    ///
    /// Platform defaults follow the non-Linux, non-Mac C build
    /// (`r_ext_texture_env_add 1`, `r_stencilbits 8`, `r_gamma 1`);
    /// `r_glDriver` is informational only (there is no driver to load).
    pub fn register(cv: &mut Cvars) -> RendererCvars {
        use flags::{ARCHIVE, CHEAT, LATCH, TEMP};
        let al = ARCHIVE | LATCH;
        RendererCvars {
            // latched and archived variables
            r_gl_driver: cv.get("r_glDriver", "opengl32", al),
            r_allow_extensions: cv.get("r_allowExtensions", "1", al),
            r_ext_compressed_textures: cv.get("r_ext_compressed_textures", "0", al),
            r_ext_gamma_control: cv.get("r_ext_gamma_control", "1", al),
            r_ext_multitexture: cv.get("r_ext_multitexture", "1", al),
            r_ext_compiled_vertex_array: cv.get("r_ext_compiled_vertex_array", "1", al),
            r_ext_texture_env_add: cv.get("r_ext_texture_env_add", "1", al),
            r_ext_texture_filter_anisotropic: cv.get("r_ext_texture_filter_anisotropic", "0", al),
            r_ext_max_anisotropy: cv.get("r_ext_max_anisotropy", "2", al),
            r_ext_multisample: cv.get("r_ext_multisample", "0", al),
            r_tonemap: cv.get("r_tonemap", "0", ARCHIVE),
            r_bloom: cv.get("r_bloom", "0", ARCHIVE),
            r_bloom_threshold: cv.get("r_bloom_threshold", "0.6", ARCHIVE),
            r_bloom_intensity: cv.get("r_bloom_intensity", "0.5", ARCHIVE),
            r_ssao: cv.get("r_ssao", "0", ARCHIVE),
            r_fbo: cv.get("r_fbo", "0", al),
            r_supersample: cv.get("r_supersample", "1", al),
            r_ssao_radius: cv.get("r_ssao_radius", "24", ARCHIVE),
            r_ssao_intensity: cv.get("r_ssao_intensity", "1.5", ARCHIVE),
            r_fxaa: cv.get("r_fxaa", "0", ARCHIVE),
            r_sharpen: cv.get("r_sharpen", "0", ARCHIVE),
            r_saturation: cv.get("r_saturation", "1", ARCHIVE),
            r_contrast: cv.get("r_contrast", "1", ARCHIVE),
            r_taa: cv.get("r_taa", "0", ARCHIVE),
            r_hdr: cv.get("r_hdr", "1", ARCHIVE | LATCH),
            r_hdr_peak: cv.get("r_hdrPeak", "4", ARCHIVE),
            r_ssr: cv.get("r_ssr", "0", ARCHIVE),
            r_volumetric: cv.get("r_volumetric", "0", ARCHIVE),
            r_volumetric_intensity: cv.get("r_volumetricIntensity", "1", ARCHIVE),
            r_dof: cv.get("r_dof", "0", ARCHIVE),
            r_motion_blur: cv.get("r_motionBlur", "0", ARCHIVE),
            r_vignette: cv.get("r_vignette", "0", ARCHIVE),
            r_film_grain: cv.get("r_filmGrain", "0", ARCHIVE),
            r_chromatic_aberration: cv.get("r_chromaticAberration", "0", ARCHIVE),
            r_picmip: cv.get("r_picmip", "1", al),
            r_round_images_down: cv.get("r_roundImagesDown", "1", al),
            r_color_mip_levels: cv.get("r_colorMipLevels", "0", LATCH),
            r_detail_textures: cv.get("r_detailtextures", "1", al),
            r_texturebits: cv.get("r_texturebits", "0", al),
            r_colorbits: cv.get("r_colorbits", "0", al),
            r_stereo: cv.get("r_stereo", "0", al),
            r_stencilbits: cv.get("r_stencilbits", "8", al),
            r_depthbits: cv.get("r_depthbits", "0", al),
            r_over_bright_bits: cv.get("r_overBrightBits", "1", al),
            r_ignorehwgamma: cv.get("r_ignorehwgamma", "0", al),
            // not in 1.32 or ioquake3 (whose SDL window is never high-dpi)
            r_allow_high_dpi: cv.get("r_allowHighDPI", "1", al),
            r_mode: cv.get("r_mode", "3", al),
            r_fullscreen: cv.get("r_fullscreen", "1", al),
            r_customwidth: cv.get("r_customwidth", "1600", al),
            r_customheight: cv.get("r_customheight", "1024", al),
            r_customaspect: cv.get("r_customaspect", "1", al),
            r_simple_mip_maps: cv.get("r_simpleMipMaps", "1", al),
            r_vertex_light: cv.get("r_vertexLight", "0", al),
            r_ui_full_screen: cv.get("r_uifullscreen", "0", 0),
            r_subdivisions: cv.get("r_subdivisions", "4", al),
            r_smooth_models: cv.get("r_smoothModels", "0", al),
            r_static_props: cv.get("r_staticProps", "1", flags::ARCHIVE),
            r_smp: cv.get("r_smp", "0", al),
            r_ignore_fast_path: cv.get("r_ignoreFastPath", "1", al),

            // temporary latched variables that can only change over a restart
            r_display_refresh: cv.get("r_displayRefresh", "0", LATCH),
            r_fullbright: cv.get("r_fullbright", "0", LATCH | CHEAT),
            r_map_over_bright_bits: cv.get("r_mapOverBrightBits", "2", LATCH),
            r_intensity: cv.get("r_intensity", "1", LATCH),
            r_single_shader: cv.get("r_singleShader", "0", CHEAT | LATCH),

            // archived variables that can change at any time
            r_lod_curve_error: cv.get("r_lodCurveError", "250", ARCHIVE | CHEAT),
            r_lodbias: cv.get("r_lodbias", "0", ARCHIVE),
            r_flares: cv.get("r_flares", "0", ARCHIVE),
            r_znear: cv.get("r_znear", "4", CHEAT),
            r_ignore_gl_errors: cv.get("r_ignoreGLErrors", "1", ARCHIVE),
            r_fastsky: cv.get("r_fastsky", "0", ARCHIVE),
            r_in_game_video: cv.get("r_inGameVideo", "1", ARCHIVE),
            r_draw_sun: cv.get("r_drawSun", "0", ARCHIVE),
            r_dynamiclight: cv.get("r_dynamiclight", "1", ARCHIVE),
            r_dlight_backs: cv.get("r_dlightBacks", "1", ARCHIVE),
            r_finish: cv.get("r_finish", "0", ARCHIVE),
            r_texture_mode: cv.get("r_textureMode", "GL_LINEAR_MIPMAP_NEAREST", ARCHIVE),
            r_swap_interval: cv.get("r_swapInterval", "0", ARCHIVE),
            r_gamma: cv.get("r_gamma", "1", ARCHIVE),
            r_face_plane_cull: cv.get("r_facePlaneCull", "1", ARCHIVE),
            r_rail_width: cv.get("r_railWidth", "16", ARCHIVE),
            r_rail_core_width: cv.get("r_railCoreWidth", "6", ARCHIVE),
            r_rail_segment_length: cv.get("r_railSegmentLength", "32", ARCHIVE),
            r_primitives: cv.get("r_primitives", "0", ARCHIVE),
            r_ambient_scale: cv.get("r_ambientScale", "0.6", CHEAT),
            r_directed_scale: cv.get("r_directedScale", "1", CHEAT),

            // temporary variables that can change at any time
            r_show_images: cv.get("r_showImages", "0", TEMP),
            r_debug_light: cv.get("r_debuglight", "0", TEMP),
            r_debug_sort: cv.get("r_debugSort", "0", CHEAT),
            r_print_shaders: cv.get("r_printShaders", "0", 0),
            r_save_font_data: cv.get("r_saveFontData", "0", 0),
            r_nocurves: cv.get("r_nocurves", "0", CHEAT),
            r_drawworld: cv.get("r_drawworld", "1", CHEAT),
            r_lightmap: cv.get("r_lightmap", "0", 0),
            r_portal_only: cv.get("r_portalOnly", "0", CHEAT),
            r_flare_size: cv.get("r_flareSize", "40", CHEAT),
            r_flare_fade: cv.get("r_flareFade", "7", CHEAT),
            r_show_smp: cv.get("r_showSmp", "0", CHEAT),
            r_skip_back_end: cv.get("r_skipBackEnd", "0", CHEAT),
            r_measure_overdraw: cv.get("r_measureOverdraw", "0", CHEAT),
            r_lodscale: cv.get("r_lodscale", "5", CHEAT),
            r_norefresh: cv.get("r_norefresh", "0", CHEAT),
            r_drawentities: cv.get("r_drawentities", "1", CHEAT),
            r_ignore: cv.get("r_ignore", "1", CHEAT),
            r_nocull: cv.get("r_nocull", "0", CHEAT),
            r_novis: cv.get("r_novis", "0", CHEAT),
            r_showcluster: cv.get("r_showcluster", "0", CHEAT),
            r_speeds: cv.get("r_speeds", "0", CHEAT),
            r_verbose: cv.get("r_verbose", "0", CHEAT),
            r_logfile: cv.get("r_logFile", "0", CHEAT),
            r_debug_surface: cv.get("r_debugSurface", "0", CHEAT),
            r_nobind: cv.get("r_nobind", "0", CHEAT),
            r_showtris: cv.get("r_showtris", "0", CHEAT),
            r_showsky: cv.get("r_showsky", "0", CHEAT),
            r_shownormals: cv.get("r_shownormals", "0", CHEAT),
            r_clear: cv.get("r_clear", "0", CHEAT),
            r_offset_factor: cv.get("r_offsetfactor", "-1", CHEAT),
            r_offset_units: cv.get("r_offsetunits", "-2", CHEAT),
            r_draw_buffer: cv.get("r_drawBuffer", "GL_BACK", CHEAT),
            r_lockpvs: cv.get("r_lockpvs", "0", CHEAT),
            r_noportals: cv.get("r_noportals", "0", CHEAT),
            r_shadows: cv.get("cg_shadows", "1", 0),
            r_maxpolys: cv.get("r_maxpolys", &MAX_POLYS.to_string(), 0),
            r_maxpolyverts: cv.get("r_maxpolyverts", &MAX_POLYVERTS.to_string(), 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_is_idempotent() {
        let mut cv = Cvars::new();
        let a = RendererCvars::register(&mut cv);
        let b = RendererCvars::register(&mut cv);
        assert!(std::rc::Rc::ptr_eq(&a.r_picmip, &b.r_picmip));
        assert_eq!(
            a.r_texture_mode.string().as_str(),
            "GL_LINEAR_MIPMAP_NEAREST"
        );
        assert_eq!(a.r_maxpolys.integer(), 600);
        assert_eq!(a.r_shadows.name(), "cg_shadows");
    }
}
