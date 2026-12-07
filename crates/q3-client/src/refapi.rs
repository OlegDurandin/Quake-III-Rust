//! The renderer interface.
//!
//! Port of `tr_public.h` (`refexport_t`) and `tr_types.h`. The structs that
//! cross the cgame / ui VM boundary keep the C layout. [`NullRenderer`]
//! stands in until the renderer is ported (phase 7) and for dedicated use.

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::state::Pod;
use q3_shared::{BIG_INFO_STRING, MAX_MAP_AREA_BYTES, MAX_QPATH, MAX_STRING_CHARS};

/// `MAX_DLIGHTS`.
pub const MAX_DLIGHTS: usize = 32;
/// `MAX_ENTITIES`.
pub const MAX_ENTITIES: usize = 1023;

// refEntity_t renderfx flags
pub const RF_MINLIGHT: i32 = 1;
pub const RF_THIRD_PERSON: i32 = 2;
pub const RF_FIRST_PERSON: i32 = 4;
pub const RF_DEPTHHACK: i32 = 8;
pub const RF_NOSHADOW: i32 = 64;
pub const RF_LIGHTING_ORIGIN: i32 = 128;
pub const RF_SHADOW_PLANE: i32 = 256;
pub const RF_WRAP_FRAMES: i32 = 512;

// refdef_t flags
pub const RDF_NOWORLDMODEL: i32 = 1;
pub const RDF_HYPERSPACE: i32 = 4;

// refEntityType_t
pub const RT_MODEL: i32 = 0;
pub const RT_POLY: i32 = 1;
pub const RT_SPRITE: i32 = 2;
pub const RT_BEAM: i32 = 3;
pub const RT_RAIL_CORE: i32 = 4;
pub const RT_RAIL_RINGS: i32 = 5;
pub const RT_LIGHTNING: i32 = 6;
pub const RT_PORTALSURFACE: i32 = 7;

/// `MAX_RENDER_STRINGS`.
pub const MAX_RENDER_STRINGS: usize = 8;
/// `MAX_RENDER_STRING_LENGTH`.
pub const MAX_RENDER_STRING_LENGTH: usize = 32;

/// `GLYPHS_PER_FONT`.
pub const GLYPHS_PER_FONT: usize = 256;

/// `polyVert_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PolyVert {
    pub xyz: Vec3,
    pub st: [f32; 2],
    pub modulate: [u8; 4],
}
// SAFETY: repr(C), f32 and u8 fields, no padding (24 bytes).
unsafe impl Pod for PolyVert {}

/// `refEntity_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RefEntity {
    /// `refEntityType_t` (`RT_*`).
    pub re_type: i32,
    pub renderfx: i32,
    /// Opaque type outside refresh.
    pub h_model: i32,
    /// So multi-part models can be lit identically (RF_LIGHTING_ORIGIN).
    pub lighting_origin: Vec3,
    /// Projection shadows go here, stencils go slightly lower.
    pub shadow_plane: f32,
    /// Rotation vectors.
    pub axis: [Vec3; 3],
    /// Axis are not normalized, i.e. they have scale.
    pub non_normalized_axes: i32,
    /// Also used as MODEL_BEAM's "from".
    pub origin: Vec3,
    /// Also used as MODEL_BEAM's diameter.
    pub frame: i32,
    /// Also used as MODEL_BEAM's "to".
    pub oldorigin: Vec3,
    pub oldframe: i32,
    /// 0.0 = current, 1.0 = old.
    pub backlerp: f32,
    /// Inline skin index.
    pub skin_num: i32,
    /// 0 for default skin.
    pub custom_skin: i32,
    /// Use one image for the entire thing.
    pub custom_shader: i32,
    /// Colors used by rgbgen entity shaders.
    pub shader_rgba: [u8; 4],
    /// Texture coordinates used by tcMod entity modifiers.
    pub shader_tex_coord: [f32; 2],
    /// Subtracted from refdef time to control effect start times.
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
}
// SAFETY: repr(C), 4-byte fields only, no padding (140 bytes).
unsafe impl Pod for RefEntity {}

/// `refdef_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RefDef {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub vieworg: Vec3,
    /// Transformation matrix.
    pub viewaxis: [Vec3; 3],
    pub time: i32,
    /// `RDF_*`.
    pub rdflags: i32,
    pub areamask: [u8; MAX_MAP_AREA_BYTES],
    pub text: [[u8; MAX_RENDER_STRING_LENGTH]; MAX_RENDER_STRINGS],
}
impl Default for RefDef {
    fn default() -> Self {
        // SAFETY: all-zero is a valid RefDef (Pod)
        unsafe { std::mem::zeroed() }
    }
}
// SAFETY: repr(C), 4-byte fields then byte arrays, no padding (368 bytes).
unsafe impl Pod for RefDef {}

/// `stereoFrame_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StereoFrame {
    #[default]
    Center,
    Left,
    Right,
}

/// `glconfig_t`: the OpenGL configuration, handed to the cgame and ui.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlConfig {
    pub renderer_string: [u8; MAX_STRING_CHARS],
    pub vendor_string: [u8; MAX_STRING_CHARS],
    pub version_string: [u8; MAX_STRING_CHARS],
    pub extensions_string: [u8; BIG_INFO_STRING],
    /// Queried from GL.
    pub max_texture_size: i32,
    /// Multitexture ability.
    pub max_active_textures: i32,
    pub color_bits: i32,
    pub depth_bits: i32,
    pub stencil_bits: i32,
    /// `glDriverType_t`.
    pub driver_type: i32,
    /// `glHardwareType_t`.
    pub hardware_type: i32,
    pub device_supports_gamma: i32,
    /// `textureCompression_t`.
    pub texture_compression: i32,
    pub texture_env_add_available: i32,
    pub vid_width: i32,
    pub vid_height: i32,
    pub window_aspect: f32,
    pub display_frequency: i32,
    pub is_fullscreen: i32,
    pub stereo_enabled: i32,
    /// Dual processor.
    pub smp_active: i32,
}
impl Default for GlConfig {
    fn default() -> Self {
        // SAFETY: all-zero is a valid GlConfig (Pod)
        unsafe { std::mem::zeroed() }
    }
}
// SAFETY: repr(C), byte arrays (multiples of 4) then 4-byte fields.
unsafe impl Pod for GlConfig {}

/// `markFragment_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MarkFragment {
    pub first_point: i32,
    pub num_points: i32,
}
// SAFETY: repr(C), two i32.
unsafe impl Pod for MarkFragment {}

/// `orientation_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Orientation {
    pub origin: Vec3,
    pub axis: [Vec3; 3],
}
// SAFETY: repr(C), f32 only.
unsafe impl Pod for Orientation {}

/// `glyphInfo_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GlyphInfo {
    pub height: i32,
    pub top: i32,
    pub bottom: i32,
    pub pitch: i32,
    pub x_skip: i32,
    pub image_width: i32,
    pub image_height: i32,
    pub s: f32,
    pub t: f32,
    pub s2: f32,
    pub t2: f32,
    pub glyph: i32,
    pub shader_name: [u8; 32],
}
// SAFETY: repr(C), 4-byte fields and a 32-byte array (80 bytes).
unsafe impl Pod for GlyphInfo {}

/// `fontInfo_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontInfo {
    pub glyphs: [GlyphInfo; GLYPHS_PER_FONT],
    pub glyph_scale: f32,
    pub name: [u8; MAX_QPATH],
}
impl Default for FontInfo {
    fn default() -> Self {
        // SAFETY: all-zero is a valid FontInfo (Pod)
        unsafe { std::mem::zeroed() }
    }
}
// SAFETY: repr(C), Pod fields, no padding (20548 bytes).
unsafe impl Pod for FontInfo {}

/// `refexport_t`: what the client needs from the renderer. Handles are
/// `qhandle_t` (0 = none / default).
///
/// The C renderer reaches the engine through `refimport_t ri`; here the
/// entry points that load files, register commands, set cvars or flush the
/// back end (which may write screenshots) get the engine core as `com`.
/// Entry points that can `Com_Error` in C return a [`Q3Result`].
pub trait Renderer {
    /// `Shutdown`.
    fn shutdown(&mut self, com: &mut Common, destroy_window: bool);
    /// `BeginRegistration`: starts the renderer (if needed) and returns its
    /// configuration.
    fn begin_registration(&mut self, com: &mut Common) -> Q3Result<GlConfig>;
    fn register_model(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn register_skin(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn register_shader(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn register_shader_no_mip(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn load_world(&mut self, com: &mut Common, name: &str) -> Q3Result<()>;
    /// `SetWorldVisData`: the collision model's PVS, shared with the
    /// renderer.
    fn set_world_vis_data(&mut self, vis: &[u8]);
    fn end_registration(&mut self, com: &mut Common) -> Q3Result<()>;
    fn clear_scene(&mut self);
    fn add_ref_entity_to_scene(&mut self, re: &RefEntity) -> Q3Result<()>;
    /// `AddPolyToScene`: `num` polys of `verts.len() / num` vertexes each.
    fn add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert], num: i32) -> Q3Result<()>;
    /// `LightForPoint`: `(ambient, directed, dir)` or `None` if there is no
    /// light grid.
    fn light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)>;
    fn add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32);
    fn add_additive_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32);
    fn render_scene(&mut self, com: &mut Common, fd: &RefDef) -> Q3Result<()>;
    /// `SetColor`; `None` = 1,1,1,1.
    fn set_color(&mut self, rgba: Option<[f32; 4]>);
    #[allow(clippy::too_many_arguments)]
    fn draw_stretch_pic(&mut self, x: f32, y: f32, w: f32, h: f32, s1: f32, t1: f32, s2: f32, t2: f32, shader: i32);
    #[allow(clippy::too_many_arguments)]
    fn draw_stretch_raw(
        &mut self,
        com: &mut Common,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) -> Q3Result<()>;
    #[allow(clippy::too_many_arguments)]
    fn upload_cinematic(&mut self, w: i32, h: i32, cols: i32, rows: i32, data: &[u8], client: i32, dirty: bool);
    fn begin_frame(&mut self, com: &mut Common, stereo: StereoFrame) -> Q3Result<()>;
    /// `EndFrame`: `(frontEndMsec, backEndMsec)`.
    fn end_frame(&mut self, com: &mut Common) -> Q3Result<(i32, i32)>;
    /// `MarkFragments`: fills `points` and `fragments` (up to their
    /// lengths) and returns the number of fragments.
    fn mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32;
    /// `LerpTag`: `None` if the tag isn't found (C returns qfalse and an
    /// identity tag).
    fn lerp_tag(&mut self, model: i32, start_frame: i32, end_frame: i32, frac: f32, tag_name: &str) -> Option<Orientation>;
    /// `ModelBounds`: `(mins, maxs)`.
    fn model_bounds(&mut self, model: i32) -> (Vec3, Vec3);
    fn register_font(&mut self, com: &mut Common, font_name: &str, point_size: i32) -> Q3Result<FontInfo>;
    fn remap_shader(&mut self, com: &mut Common, old_shader: &str, new_shader: &str, offset_time: &str) -> Q3Result<()>;
    /// `GetEntityToken`: the next token of the world's entity string.
    fn get_entity_token(&mut self) -> Option<String>;
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool;
    /// The renderer's console commands (`imagelist`, `screenshot`, ...,
    /// which `R_Init` adds with owner `CmdOwner::Client`): the client hands
    /// the commands it doesn't know to the renderer. The arguments are in
    /// `com.args`. False if `name` isn't a renderer command.
    fn execute_command(&mut self, _com: &mut Common, _name: &str) -> Q3Result<bool> {
        Ok(false)
    }
}

/// A renderer that draws nothing: registration hands out handles, queries
/// return empty results.
#[derive(Debug, Default)]
pub struct NullRenderer {
    next_handle: i32,
}

impl NullRenderer {
    fn handle(&mut self) -> i32 {
        self.next_handle += 1;
        self.next_handle
    }
}

impl Renderer for NullRenderer {
    fn shutdown(&mut self, _com: &mut Common, _destroy_window: bool) {
        self.next_handle = 0;
    }
    fn begin_registration(&mut self, _com: &mut Common) -> Q3Result<GlConfig> {
        let mut c = GlConfig { vid_width: 640, vid_height: 480, window_aspect: 640.0 / 480.0, ..Default::default() };
        c.renderer_string[..4].copy_from_slice(b"null");
        Ok(c)
    }
    fn register_model(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn register_skin(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn register_shader(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn register_shader_no_mip(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn load_world(&mut self, _com: &mut Common, _name: &str) -> Q3Result<()> {
        Ok(())
    }
    fn set_world_vis_data(&mut self, _vis: &[u8]) {}
    fn end_registration(&mut self, _com: &mut Common) -> Q3Result<()> {
        Ok(())
    }
    fn clear_scene(&mut self) {}
    fn add_ref_entity_to_scene(&mut self, _re: &RefEntity) -> Q3Result<()> {
        Ok(())
    }
    fn add_poly_to_scene(&mut self, _shader: i32, _verts: &[PolyVert], _num: i32) -> Q3Result<()> {
        Ok(())
    }
    fn light_for_point(&mut self, _point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
        None
    }
    fn add_light_to_scene(&mut self, _org: Vec3, _intensity: f32, _r: f32, _g: f32, _b: f32) {}
    fn add_additive_light_to_scene(&mut self, _org: Vec3, _intensity: f32, _r: f32, _g: f32, _b: f32) {}
    fn render_scene(&mut self, _com: &mut Common, _fd: &RefDef) -> Q3Result<()> {
        Ok(())
    }
    fn set_color(&mut self, _rgba: Option<[f32; 4]>) {}
    fn draw_stretch_pic(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: i32) {}
    fn draw_stretch_raw(&mut self, _: &mut Common, _: i32, _: i32, _: i32, _: i32, _: i32, _: i32, _: &[u8], _: i32, _: bool) -> Q3Result<()> {
        Ok(())
    }
    fn upload_cinematic(&mut self, _: i32, _: i32, _: i32, _: i32, _: &[u8], _: i32, _: bool) {}
    fn begin_frame(&mut self, _com: &mut Common, _stereo: StereoFrame) -> Q3Result<()> {
        Ok(())
    }
    fn end_frame(&mut self, _com: &mut Common) -> Q3Result<(i32, i32)> {
        Ok((0, 0))
    }
    fn mark_fragments(&mut self, _: &[Vec3], _: Vec3, _: &mut [Vec3], _: &mut [MarkFragment]) -> i32 {
        0
    }
    fn lerp_tag(&mut self, _: i32, _: i32, _: i32, _: f32, _: &str) -> Option<Orientation> {
        None
    }
    fn model_bounds(&mut self, _model: i32) -> (Vec3, Vec3) {
        (Vec3::ZERO, Vec3::ZERO)
    }
    fn register_font(&mut self, _com: &mut Common, _font_name: &str, _point_size: i32) -> Q3Result<FontInfo> {
        Ok(FontInfo::default())
    }
    fn remap_shader(&mut self, _: &mut Common, _: &str, _: &str, _: &str) -> Q3Result<()> {
        Ok(())
    }
    fn get_entity_token(&mut self) -> Option<String> {
        None
    }
    fn in_pvs(&mut self, _p1: Vec3, _p2: Vec3) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_sizes() {
        assert_eq!(size_of::<PolyVert>(), 24);
        assert_eq!(size_of::<RefEntity>(), 140);
        assert_eq!(size_of::<RefDef>(), 368);
        assert_eq!(size_of::<GlConfig>(), 3 * 1024 + 8192 + 17 * 4);
        assert_eq!(size_of::<GlyphInfo>(), 80);
        assert_eq!(size_of::<FontInfo>(), 256 * 80 + 4 + 64);
        assert_eq!(size_of::<Orientation>(), 48);
    }
}
