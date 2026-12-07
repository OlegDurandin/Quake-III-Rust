//! The renderer types shared by the renderer, the client and the cgame / ui
//! modules.
//!
//! Port of `code/renderer/tr_types.h`. The structs keep the C layout: they
//! also cross the cgame / ui QVM boundary as raw memory.

use crate::math::Vec3;
use crate::state::Pod;
use crate::{BIG_INFO_STRING, MAX_MAP_AREA_BYTES, MAX_QPATH, MAX_STRING_CHARS};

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

impl Orientation {
    /// The identity orientation (what `R_LerpTag` returns for a missing
    /// tag).
    pub const IDENTITY: Orientation = Orientation {
        origin: Vec3::ZERO,
        axis: [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)],
    };
}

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
