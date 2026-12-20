//! The renderer.
//!
//! Port of `code/renderer` (OpenGL 1.x fixed function). This file holds the
//! types of `tr_local.h`; each C file is a module that adds methods to
//! [`TrRenderer`] (`impl TrRenderer { pub fn r_find_shader(..) }`), named
//! after the C function in snake case (`R_FindShader` → `r_find_shader`,
//! `RB_BeginSurface` → `rb_begin_surface`, `GL_Bind` → `gl_bind`,
//! `RE_RenderScene` → `re_render_scene`). Pure helpers stay free functions.
//!
//! # Modules and ownership groups (for parallel porting)
//!
//! Each group owns its files outright; nobody else edits them. This file,
//! [`qgl`], [`qfiles`] and [`glimp`] are shared: change them only by
//! appending (a new field, a new constant) and say so in the report.
//! Module-private C statics go into the module's own state struct (held by
//! [`TrRenderer`], e.g. [`tr_shader::ShaderModState`]), which the owning
//! group may change freely.
//!
//! | Group | Modules (C files) | ~C lines |
//! |-------|-------------------|----------|
//! | A shaders & images | [`tr_shader`], [`tr_image`], [`tr_image_tga`], [`tr_image_jpg`], [`tr_image_bmp`], [`tr_image_pcx`], [`tr_image_png`], [`tr_noise`] | 5600 |
//! | B world | [`tr_bsp`], [`tr_world`], [`tr_curve`], [`tr_light`], [`tr_marks`] | 4000 |
//! | C front end & API | [`tr_main`], [`tr_scene`], [`tr_cmds`], [`tr_init`] (+ the `Renderer` impl), [`cvars`] | 3550 |
//! | D back end | [`tr_backend`], [`tr_shade`], [`tr_shade_calc`], [`tr_sky`], [`tr_shadows`] (+ [`qgl`] fixes) | 4900 |
//! | E models & surfaces | [`tr_model`], [`tr_mesh`], [`tr_animation`], [`tr_surface`], [`tr_flares`], [`tr_font`] | 3500 |
//!
//! # Conventions
//!
//! - Pointers become indices: [`ImageIndex`] into `tr.images`,
//!   [`ShaderIndex`] into `tr.shaders` (a `qhandle_t` for a shader *is* its
//!   index), model / skin handles into `tr.models` / `tr.skins`, world
//!   surfaces / nodes / planes into the [`World`] vectors. `NULL` image or
//!   shader pointers become `Option`.
//! - The "surface type as first field" trick becomes [`SurfaceRef`] (what a
//!   draw surface points at) and [`SurfaceData`] (a world surface's
//!   geometry); `rb_surfaceTable` is a `match` in `rb_surface`
//!   (tr_surface).
//! - `trRefEntity_t *` becomes [`EntityRef`] (world entity, a scene entity
//!   in `back_end_data.entities`, or the 2D entity).
//! - Function pointers (`optimalStageIteratorFunc`,
//!   `currentStageIteratorFunc`) become [`StageIterator`].
//! - Engine services (`ri.*`): functions that read/write files, register
//!   commands, set cvars or flush the back end take `com: &mut Common`.
//!   `ri.Error` becomes `Q3Result` (`drop_error!` / `fatal_error!`),
//!   `ri.Printf` `com_printf!`, cvars are the [`RendererCvars`] handles,
//!   `ri.Milliseconds` is [`TrRenderer::milliseconds`], `ri.Hunk_*` /
//!   `ri.Malloc` are owned `Vec`s.
//! - No SMP: there is one [`BackEndData`] and the render command list is
//!   executed on the same thread (`r_smp` is registered but ignored, as in
//!   ioq3). `dlightBits[SMP_FRAMES]` arrays are a single `i32`.
//! - ioq3 fixes adopted in the shared types: `tess.shader_time` and
//!   `refdef.float_time` are `f64` (ioq3: precision of shader time after
//!   long uptimes). Module owners note other ioq3 fixes in doc comments.
//! - Float math as C: `float` math in `f32`, `double` literals / math in
//!   `f64` where C promotes (e.g. `MD3_XYZ_SCALE` is a double).
//!
//! Not supported (documented stubs): `videoMap` shader stages need the
//! client's cinematics (`ri.CIN_*`), which the renderer can't reach yet;
//! they draw with the default image until a hook exists. `r_debugSurface`
//! (`ri.CM_DrawDebugSurface`) may use `com.cm` in `r_render_view`.
//! TrueType fonts (FreeType) aren't available: only the prebuilt
//! `fonts/fontImage_*.dat` fonts load (as with retail).

pub mod backend;
pub mod cvars;
pub mod glimp;
pub mod light_bounce;
pub mod probes;
pub mod lightmap_upsample;
pub mod qfiles;
pub mod qgl;
pub mod quality;

pub mod tr_animation;
pub mod tr_backend;
pub mod tr_bsp;
pub mod tr_cmds;
pub mod tr_curve;
pub mod tr_flares;
pub mod tr_font;
pub mod tr_image;
pub mod tr_image_bmp;
pub mod tr_image_jpg;
pub mod tr_image_png;
pub mod tr_image_pcx;
pub mod tr_image_prefetch;
pub mod tr_image_tga;
pub mod tr_init;
pub mod tr_light;
mod native_math;
pub mod tr_main;
pub mod tr_marks;
pub mod tr_mesh;
pub mod tr_model;
pub mod tr_model_gltf;
pub mod tr_model_smooth;
pub mod tr_props;
pub mod tr_noise;
pub mod tr_scene;
pub mod tr_shade;
pub mod tr_shade_calc;
pub mod tr_shader;
pub mod tr_shadows;
pub mod tr_sky;
pub mod tr_surface;
pub mod tr_world;

use std::rc::Rc;
use std::time::Instant;

use q3_client::refapi::{
    GlConfig, MAX_DLIGHTS, MAX_ENTITIES, MAX_RENDER_STRING_LENGTH, MAX_RENDER_STRINGS, PolyVert,
    RefEntity,
};
use q3_common::cvar::Cvars;
use q3_shared::MAX_MAP_AREA_BYTES;
use q3_shared::math::{Plane, Vec3};

pub use backend::{Backend, TessSink};
pub use cvars::RendererCvars;
pub use glimp::GlWindow;
pub use qfiles::{DShader, DrawVert, Md3, Md4, SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES};
pub use qgl::Gl;

// ===========================================================================
// handles and limits
// ===========================================================================

/// An index into `tr.images` (`image_t *`).
pub type ImageIndex = usize;
/// An index into `tr.shaders` (`shader_t *`); equal to the shader's
/// `qhandle_t`.
pub type ShaderIndex = usize;
/// An index into `tr.models` (`model_t *`); equal to its `qhandle_t`.
pub type ModelIndex = usize;
/// An index into `tr.skins` (`skin_t *`); equal to its `qhandle_t`.
pub type SkinIndex = usize;

/// `MAX_SHADERS`: 14 bits of sorted shader index in the sort key.
pub const MAX_SHADERS: usize = 16384;
/// `MAX_STATE_NAME`.
pub const MAX_STATE_NAME: usize = 32;
/// `MAX_SHADER_STAGES`.
pub const MAX_SHADER_STAGES: usize = 8;
/// `TR_MAX_TEXMODS`.
pub const TR_MAX_TEXMODS: usize = 4;
/// `MAX_SHADER_DEFORMS`.
pub const MAX_SHADER_DEFORMS: usize = 3;
/// `MAX_IMAGE_ANIMATIONS`.
pub const MAX_IMAGE_ANIMATIONS: usize = 8;
/// `NUM_TEXTURE_BUNDLES`.
pub const NUM_TEXTURE_BUNDLES: usize = 2;

/// `LIGHTMAP_2D`: shader is for 2D rendering.
pub const LIGHTMAP_2D: i32 = -4;
/// `LIGHTMAP_BY_VERTEX`: pre-lit triangle models.
pub const LIGHTMAP_BY_VERTEX: i32 = -3;
pub const LIGHTMAP_WHITEIMAGE: i32 = -2;
pub const LIGHTMAP_NONE: i32 = -1;

/// `MAX_FACE_POINTS`.
pub const MAX_FACE_POINTS: usize = 64;
/// `MAX_PATCH_SIZE`: max dimensions of a patch mesh in a map file.
pub const MAX_PATCH_SIZE: usize = 32;
/// `MAX_GRID_SIZE`: max dimensions of a grid mesh in memory.
pub const MAX_GRID_SIZE: usize = 65;
/// `VERTEXSIZE`: floats per `srfSurfaceFace_t` point (xyz, st, lightmap st,
/// packed color).
pub const VERTEXSIZE: usize = 8;

pub const SIDE_FRONT: i32 = 0;
pub const SIDE_BACK: i32 = 1;
pub const SIDE_ON: i32 = 2;

/// `CONTENTS_NODE`: `mnode_t.contents` of a decision node.
pub const CONTENTS_NODE: i32 = -1;

/// `MAX_MOD_KNOWN`.
pub const MAX_MOD_KNOWN: usize = 1024;
/// `MAX_DRAWIMAGES`.
pub const MAX_DRAWIMAGES: usize = 2048;
/// `MAX_LIGHTMAPS`.
pub const MAX_LIGHTMAPS: usize = 256;
/// `MAX_SKINS`.
pub const MAX_SKINS: usize = 1024;

/// `MAX_DRAWSURFS`.
pub const MAX_DRAWSURFS: usize = 0x10000;
/// `DRAWSURF_MASK`: `R_AddDrawSurf` wraps around the draw surface array.
pub const DRAWSURF_MASK: usize = MAX_DRAWSURFS - 1;

// The draw surface sort key (1.32 layout):
//   17-31 sorted shader index, 7-16 entity index, 2-6 fog index,
//   0-1 dlight map.
pub const QSORT_SHADERNUM_SHIFT: u32 = 17;
pub const QSORT_ENTITYNUM_SHIFT: u32 = 7;
pub const QSORT_FOGNUM_SHIFT: u32 = 2;

/// `FOG_TABLE_SIZE`.
pub const FOG_TABLE_SIZE: usize = 256;
/// `FUNCTABLE_SIZE`.
pub const FUNCTABLE_SIZE: usize = 1024;
/// `FUNCTABLE_SIZE2`.
pub const FUNCTABLE_SIZE2: u32 = 10;
/// `FUNCTABLE_MASK`.
pub const FUNCTABLE_MASK: usize = FUNCTABLE_SIZE - 1;

/// `CULL_IN`: completely unclipped.
pub const CULL_IN: i32 = 0;
/// `CULL_CLIP`: clipped by one or more planes.
pub const CULL_CLIP: i32 = 1;
/// `CULL_OUT`: completely outside the clipping planes.
pub const CULL_OUT: i32 = 2;

/// `MAX_RENDER_COMMANDS`: the C byte budget of a frame's command list.
pub const MAX_RENDER_COMMANDS: usize = 0x40000;
/// `MAX_POLYS`: default `r_maxpolys`.
pub const MAX_POLYS: usize = 600;
/// `MAX_POLYVERTS`: default `r_maxpolyverts`.
pub const MAX_POLYVERTS: usize = 3000;

// GL_State bits (`GLS_*`).
pub const GLS_SRCBLEND_ZERO: u32 = 0x0000_0001;
pub const GLS_SRCBLEND_ONE: u32 = 0x0000_0002;
pub const GLS_SRCBLEND_DST_COLOR: u32 = 0x0000_0003;
pub const GLS_SRCBLEND_ONE_MINUS_DST_COLOR: u32 = 0x0000_0004;
pub const GLS_SRCBLEND_SRC_ALPHA: u32 = 0x0000_0005;
pub const GLS_SRCBLEND_ONE_MINUS_SRC_ALPHA: u32 = 0x0000_0006;
pub const GLS_SRCBLEND_DST_ALPHA: u32 = 0x0000_0007;
pub const GLS_SRCBLEND_ONE_MINUS_DST_ALPHA: u32 = 0x0000_0008;
pub const GLS_SRCBLEND_ALPHA_SATURATE: u32 = 0x0000_0009;
pub const GLS_SRCBLEND_BITS: u32 = 0x0000_000f;

pub const GLS_DSTBLEND_ZERO: u32 = 0x0000_0010;
pub const GLS_DSTBLEND_ONE: u32 = 0x0000_0020;
pub const GLS_DSTBLEND_SRC_COLOR: u32 = 0x0000_0030;
pub const GLS_DSTBLEND_ONE_MINUS_SRC_COLOR: u32 = 0x0000_0040;
pub const GLS_DSTBLEND_SRC_ALPHA: u32 = 0x0000_0050;
pub const GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA: u32 = 0x0000_0060;
pub const GLS_DSTBLEND_DST_ALPHA: u32 = 0x0000_0070;
pub const GLS_DSTBLEND_ONE_MINUS_DST_ALPHA: u32 = 0x0000_0080;
pub const GLS_DSTBLEND_BITS: u32 = 0x0000_00f0;

pub const GLS_DEPTHMASK_TRUE: u32 = 0x0000_0100;
pub const GLS_POLYMODE_LINE: u32 = 0x0000_1000;
pub const GLS_DEPTHTEST_DISABLE: u32 = 0x0001_0000;
pub const GLS_DEPTHFUNC_EQUAL: u32 = 0x0002_0000;

pub const GLS_ATEST_GT_0: u32 = 0x1000_0000;
pub const GLS_ATEST_LT_80: u32 = 0x2000_0000;
pub const GLS_ATEST_GE_80: u32 = 0x4000_0000;
pub const GLS_ATEST_BITS: u32 = 0x7000_0000;

pub const GLS_DEFAULT: u32 = GLS_DEPTHMASK_TRUE;

/// `myftol`: float to int truncation.
#[inline]
pub fn myftol(f: f32) -> i32 {
    f as i32
}

// ===========================================================================
// images
// ===========================================================================

/// `image_t`. The hash chain (`next`) lives in
/// [`tr_image::ImageModState`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Image {
    /// `imgName`: game path, including extension.
    pub name: String,
    /// Source image size.
    pub width: i32,
    pub height: i32,
    /// After power of two and picmip, not including the clamp to
    /// `GL_MAX_TEXTURE_SIZE`.
    pub upload_width: i32,
    pub upload_height: i32,
    /// The GL texture name.
    pub texnum: u32,
    /// For texture usage in frame statistics.
    pub frame_used: i32,
    pub internal_format: i32,
    /// Only needed for voodoo2.
    pub tmu: i32,
    pub mipmap: bool,
    pub allow_picmip: bool,
    /// `GL_CLAMP` or `GL_REPEAT`.
    pub wrap_clamp_mode: u32,
    /// Our extension: the mean colour of the picture in linear light
    /// ([`crate::tr_image::average_linear`]), the shader colour of the
    /// bounced light ([`crate::light_bounce`]).
    pub average: [f32; 3],
    /// Our extension: the mean metalness of its material map (`_orm`,
    /// blue), 0 without one; the screen-space reflections take metals for
    /// reflectors.
    pub metallic: f32,
}

// ===========================================================================
// shaders
// ===========================================================================

/// `shaderSort_t`, as float sort values (`shader_t.sort` is a float so
/// scripts can say `sort 5.5`).
pub mod sort {
    pub const SS_BAD: f32 = 0.0;
    /// Mirrors, portals, viewscreens.
    pub const SS_PORTAL: f32 = 1.0;
    /// Sky box.
    pub const SS_ENVIRONMENT: f32 = 2.0;
    pub const SS_OPAQUE: f32 = 3.0;
    /// Scorch marks, etc.
    pub const SS_DECAL: f32 = 4.0;
    /// Ladders, grates, grills that may have small blended edges.
    pub const SS_SEE_THROUGH: f32 = 5.0;
    pub const SS_BANNER: f32 = 6.0;
    pub const SS_FOG: f32 = 7.0;
    /// For items that should be drawn in front of the water plane.
    pub const SS_UNDERWATER: f32 = 8.0;
    /// Regular transparency and filters.
    pub const SS_BLEND0: f32 = 9.0;
    /// Generally only used for additive type effects.
    pub const SS_BLEND1: f32 = 10.0;
    pub const SS_BLEND2: f32 = 11.0;
    pub const SS_BLEND3: f32 = 12.0;
    pub const SS_BLEND6: f32 = 13.0;
    pub const SS_STENCIL_SHADOW: f32 = 14.0;
    /// Gun smoke puffs.
    pub const SS_ALMOST_NEAREST: f32 = 15.0;
    /// Blood blobs.
    pub const SS_NEAREST: f32 = 16.0;
}

/// `genFunc_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GenFunc {
    #[default]
    None,
    Sin,
    Square,
    Triangle,
    Sawtooth,
    InverseSawtooth,
    Noise,
}

/// `deform_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Deform {
    #[default]
    None,
    Wave,
    Normals,
    Bulge,
    Move,
    ProjectionShadow,
    Autosprite,
    Autosprite2,
    /// `DEFORM_TEXT0..7`: the refdef text line 0..=7.
    Text(u8),
}

/// `alphaGen_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AlphaGen {
    #[default]
    Identity,
    Skip,
    Entity,
    OneMinusEntity,
    Vertex,
    OneMinusVertex,
    LightingSpecular,
    Waveform,
    Portal,
    Const,
}

/// `colorGen_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorGen {
    #[default]
    Bad,
    /// `tr.identityLight`.
    IdentityLighting,
    /// Always (1,1,1,1).
    Identity,
    /// Grabbed from the entity's modulate field.
    Entity,
    /// 1 - entity modulate.
    OneMinusEntity,
    /// `tess.vertexColors`.
    ExactVertex,
    /// `tess.vertexColors * tr.identityLight`.
    Vertex,
    OneMinusVertex,
    /// Programmatically generated.
    Waveform,
    LightingDiffuse,
    /// Standard fog.
    Fog,
    /// Fixed color.
    Const,
}

/// `texCoordGen_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TexCoordGen {
    #[default]
    Bad,
    /// Clear to 0,0.
    Identity,
    Lightmap,
    Texture,
    EnvironmentMapped,
    Fog,
    /// S and T from world coordinates.
    Vector,
}

/// `acff_t`: how a stage's colors are adjusted for fog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Acff {
    #[default]
    None,
    ModulateRgb,
    ModulateRgba,
    ModulateAlpha,
}

/// `waveForm_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WaveForm {
    pub func: GenFunc,
    pub base: f32,
    pub amplitude: f32,
    pub phase: f32,
    pub frequency: f32,
}

/// `texMod_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TexMod {
    #[default]
    None,
    Transform,
    Turbulent,
    Scroll,
    Scale,
    Stretch,
    Rotate,
    EntityTranslate,
}

/// `deformStage_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DeformStage {
    /// Vertex coordinate modification type.
    pub deformation: Deform,
    pub move_vector: Vec3,
    pub deformation_wave: WaveForm,
    pub deformation_spread: f32,
    pub bulge_width: f32,
    pub bulge_height: f32,
    pub bulge_speed: f32,
}

/// `texModInfo_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TexModInfo {
    pub kind: TexMod,
    /// `TMOD_TURBULENT` and `TMOD_STRETCH`.
    pub wave: WaveForm,
    /// `TMOD_TRANSFORM`: `s' = s * m[0][0] + t * m[1][0] + trans[0]`,
    /// `t' = s * m[0][1] + t * m[1][1] + trans[1]`.
    pub matrix: [[f32; 2]; 2],
    pub translate: [f32; 2],
    /// `TMOD_SCALE`.
    pub scale: [f32; 2],
    /// `TMOD_SCROLL`: `s' = s + scroll[0] * time`.
    pub scroll: [f32; 2],
    /// `TMOD_ROTATE`: + = clockwise.
    pub rotate_speed: f32,
}

/// `textureBundle_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextureBundle {
    pub image: [Option<ImageIndex>; MAX_IMAGE_ANIMATIONS],
    pub num_image_animations: usize,
    pub image_animation_speed: f32,
    pub tc_gen: TexCoordGen,
    pub tc_gen_vectors: [Vec3; 2],
    /// Up to [`TR_MAX_TEXMODS`].
    pub tex_mods: Vec<TexModInfo>,
    /// `videoMap` cinematic handle (see the crate docs).
    pub video_map_handle: i32,
    pub is_lightmap: bool,
    pub vertex_lightmap: bool,
    pub is_video_map: bool,
}

/// `shaderStage_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShaderStage {
    pub active: bool,
    pub bundle: [TextureBundle; NUM_TEXTURE_BUNDLES],
    pub rgb_wave: WaveForm,
    pub rgb_gen: ColorGen,
    pub alpha_wave: WaveForm,
    pub alpha_gen: AlphaGen,
    /// For `CGEN_CONST` and `AGEN_CONST`.
    pub constant_color: [u8; 4],
    /// `GLS_*` mask.
    pub state_bits: u32,
    pub adjust_colors_for_fog: Acff,
    pub is_detail: bool,
}

/// `cullType_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CullType {
    #[default]
    FrontSided,
    BackSided,
    TwoSided,
}

/// `fogPass_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FogPass {
    /// Surface is translucent and will just be adjusted properly.
    #[default]
    None,
    /// Surface is opaque but possibly alpha tested.
    Equal,
    /// Surface is translucent, but still needs a fog pass (fog surface).
    Le,
}

/// `skyParms_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SkyParms {
    pub cloud_height: f32,
    pub outerbox: [Option<ImageIndex>; 6],
    pub innerbox: [Option<ImageIndex>; 6],
}

/// A sky shader's `q3map_sun <r> <g> <b> <intensity> <degrees> <elevation>`
/// (our addition: the C renderer keeps only the last one parsed, in
/// `tr.sunLight` / `tr.sunDirection`; the wgpu renderer's sun shadows
/// want the one of the map's sky). Same math as q3map's `ParseShaderFile`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sun {
    /// The colour normalized to length 1, times the intensity: q3map's
    /// `sunLight`, in lightmap byte units before the overbright shift.
    pub light: Vec3,
    /// Unit vector towards the sun: `(cos a cos b, sin a cos b, sin b)`
    /// for `a` degrees around from +x and elevation `b`.
    pub direction: Vec3,
}

/// `fogParms_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FogParms {
    pub color: Vec3,
    pub depth_for_opaque: f32,
}

/// The stage iterator function pointers of `shader_t` / `tess`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StageIterator {
    /// `RB_StageIteratorGeneric` (tr_shade).
    #[default]
    Generic,
    /// `RB_StageIteratorSky` (tr_sky).
    Sky,
    /// `RB_StageIteratorVertexLitTexture` (tr_shade).
    VertexLitTexture,
    /// `RB_StageIteratorLightmappedMultitexture` (tr_shade).
    LightmappedMultitexture,
}

/// `shader_t`. The hash chain (`next`) lives in
/// [`tr_shader::ShaderModState`]. The unused 1.32 "state shader" fields
/// (`numStates`, `currentShader`, `parentShader`, `shaderStates`, ...)
/// are left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shader {
    /// Game path, including extension.
    pub name: String,
    /// For a shader to match, both name and lightmap index must match.
    pub lightmap_index: i32,
    /// This shader == `tr.shaders[index]`.
    pub index: usize,
    /// This shader == `tr.sorted_shaders[sorted_index]`.
    pub sorted_index: usize,
    /// Lower numbered shaders draw before higher numbered ([`sort`]).
    pub sort: f32,
    /// Failed to load: handle 0 is returned, but the name stays allocated
    /// so it isn't looked for again.
    pub default_shader: bool,
    /// Found in a .shader file.
    pub explicitly_defined: bool,
    /// `SURF_*` flags if explicitly defined.
    pub surface_flags: i32,
    pub content_flags: i32,
    /// Merge across entities (smoke, blood).
    pub entity_mergable: bool,
    pub is_sky: bool,
    pub sky: SkyParms,
    /// `q3map_sun` of this shader (our addition; see [`Sun`]).
    pub sun: Option<Sun>,
    /// `q3map_surfacelight`: the light the map compiler made this
    /// surface give (our addition, 0 if none; the C renderer skips it).
    /// The modern renderers make its self-lit stages brighter than white.
    pub surface_light: f32,
    pub fog_parms: FogParms,
    /// Distance to fog out at.
    pub portal_range: f32,
    /// 0, `GL_MODULATE` or `GL_ADD`.
    pub multitexture_env: u32,
    pub cull_type: CullType,
    /// Set for decals and other items that must be offset.
    pub polygon_offset: bool,
    /// For console fonts, 2D elements, etc.
    pub no_mip_maps: bool,
    /// For images that must always be full resolution.
    pub no_pic_mip: bool,
    /// Draw a blended pass, possibly with depth test equals.
    pub fog_pass: FogPass,
    pub needs_normal: bool,
    pub needs_st1: bool,
    pub needs_st2: bool,
    pub needs_color: bool,
    /// Up to [`MAX_SHADER_DEFORMS`].
    pub deforms: Vec<DeformStage>,
    pub num_unfogged_passes: usize,
    /// The active stages (C: `stages[MAX_SHADER_STAGES]`, NULL-terminated).
    pub stages: Vec<ShaderStage>,
    /// `optimalStageIteratorFunc`.
    pub optimal_stage_iterator: StageIterator,
    /// Time this shader is clamped to.
    pub clamp_time: f32,
    /// Current time offset for this shader (`remapShader`).
    pub time_offset: f32,
    /// The shader this one is remapped to.
    pub remapped_shader: Option<ShaderIndex>,
}

// ===========================================================================
// scene
// ===========================================================================

/// `dlight_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Dlight {
    pub origin: Vec3,
    /// 0.0 to 1.0, should be color normalized.
    pub color: Vec3,
    pub radius: f32,
    /// Origin in the local coordinate system.
    pub transformed: Vec3,
    /// Texture detail is lost though when the lightmap is dark.
    pub additive: bool,
}

/// `trRefEntity_t`: the client's entity plus derived lighting.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TrRefEntity {
    pub e: RefEntity,
    /// Compensates for non-normalized axes.
    pub axis_length: f32,
    /// True for bmodels that touch a dlight.
    pub need_dlights: bool,
    pub lighting_calculated: bool,
    /// Normalized direction towards the light.
    pub light_dir: Vec3,
    /// Color normalized to 0-255.
    pub ambient_light: Vec3,
    /// `ambientLightInt`: 32 bit rgba packed (C writes it bytewise).
    pub ambient_light_int: [u8; 4],
    pub directed_light: Vec3,
}

/// `orientationr_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OrientationR {
    /// In world coordinates.
    pub origin: Vec3,
    /// Orientation in world.
    pub axis: [Vec3; 3],
    /// `viewParms->or.origin` in local coordinates.
    pub view_origin: Vec3,
    pub model_matrix: [f32; 16],
}

/// `viewParms_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ViewParms {
    /// `or`.
    pub ori: OrientationR,
    pub world: OrientationR,
    /// May differ from `ori.origin` for portals.
    pub pvs_origin: Vec3,
    /// True if this view is through a portal.
    pub is_portal: bool,
    /// The portal is a mirror: invert the face culling.
    pub is_mirror: bool,
    /// Copied from `tr.frame_scene_num`.
    pub frame_scene_num: i32,
    /// Copied from `tr.frame_count`.
    pub frame_count: i32,
    /// Clip anything behind this if mirroring.
    pub portal_plane: Plane,
    pub viewport_x: i32,
    pub viewport_y: i32,
    pub viewport_width: i32,
    pub viewport_height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub projection_matrix: [f32; 16],
    pub frustum: [Plane; 4],
    pub vis_bounds: [Vec3; 2],
    pub z_far: f32,
}

/// `trRefdef_t`: the client's `refdef_t` plus the scene's slices of
/// [`BackEndData`] (C pointers into `backEndData` become start/count).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrRefdef {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub vieworg: Vec3,
    /// Transformation matrix.
    pub viewaxis: [Vec3; 3],
    /// Time in msec for shader effects and other time dependent rendering.
    pub time: i32,
    /// `RDF_NOWORLDMODEL`, etc.
    pub rdflags: i32,
    /// 1 bits prevent the associated area from rendering at all.
    pub areamask: [u8; MAX_MAP_AREA_BYTES],
    /// True if the areamask changed since the last scene.
    pub areamask_modified: bool,
    /// `tr.refdef.time / 1000.0` (ioq3: double).
    pub float_time: f64,
    /// Text messages for deform text shaders.
    pub text: [[u8; MAX_RENDER_STRING_LENGTH]; MAX_RENDER_STRINGS],
    /// `entities`: `back_end_data.entities[first_entity..][..num_entities]`.
    pub first_entity: usize,
    pub num_entities: usize,
    /// `dlights`: `back_end_data.dlights[first_dlight..][..num_dlights]`.
    pub first_dlight: usize,
    pub num_dlights: usize,
    /// `polys`: `back_end_data.polys[first_poly..][..num_polys]`.
    pub first_poly: usize,
    pub num_polys: usize,
    /// `drawSurfs` is always `back_end_data.draw_surfs` (from 0); this is
    /// the total count of the frame so far.
    pub num_draw_surfs: usize,
    /// Our extension: the view is face `layer % 6` of reflection probe
    /// `layer / 6` of `tr.probes` ([`crate::probes`]).
    pub probe_layer: Option<u32>,
}

impl Default for TrRefdef {
    fn default() -> Self {
        TrRefdef {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            fov_x: 0.0,
            fov_y: 0.0,
            vieworg: Vec3::ZERO,
            viewaxis: [Vec3::ZERO; 3],
            time: 0,
            rdflags: 0,
            areamask: [0; MAX_MAP_AREA_BYTES],
            areamask_modified: false,
            float_time: 0.0,
            text: [[0; MAX_RENDER_STRING_LENGTH]; MAX_RENDER_STRINGS],
            first_entity: 0,
            num_entities: 0,
            first_dlight: 0,
            num_dlights: 0,
            first_poly: 0,
            num_polys: 0,
            num_draw_surfs: 0,
            probe_layer: None,
        }
    }
}

/// Which `trRefEntity_t` a `currentEntity` pointer points at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EntityRef {
    /// `&tr.worldEntity`.
    #[default]
    World,
    /// A scene entity: an absolute index into `back_end_data.entities`
    /// (`refdef.first_entity + entityNum`).
    Scene(usize),
    /// `&backEnd.entity2D`.
    TwoD,
}

// ===========================================================================
// surfaces
// ===========================================================================

/// `surfaceType_t` (for code that switches on the kind of a surface).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SurfaceType {
    #[default]
    Bad,
    /// Ignore.
    Skip,
    Face,
    Grid,
    Triangles,
    Poly,
    Md3,
    Md4,
    Flare,
    /// Beams, rails, lightning, etc. that are determined by the entity.
    Entity,
    DisplayList,
}

/// What a draw surface points at (`surfaceType_t *` in `drawSurf_t`).
/// The kind is the [`SurfaceType`]; the payload says where the data is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SurfaceRef {
    #[default]
    Bad,
    Skip,
    /// A world (or brush model) surface: `tr.world.surfaces[i].data`.
    World(u32),
    /// `back_end_data.polys[i]` (absolute index).
    Poly(u32),
    /// Surface `surface` of lod `lod` of the MD3 model `tr.models[model]`.
    Md3 {
        model: u16,
        lod: u8,
        surface: u8,
    },
    /// Surface `surface` of lod 0 of the MD4 model `tr.models[model]`.
    Md4 {
        model: u16,
        surface: u16,
    },
    /// `entitySurface`: drawn from `backEnd.currentEntity`.
    Entity,
    /// `srfDisplayList_t` (unused by the game).
    DisplayList(u32),
}

/// `drawSurf_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DrawSurf {
    /// Bit combination for fast compares (`QSORT_*`).
    pub sort: u32,
    pub surface: SurfaceRef,
}

/// `srfPoly_t`: a polygon the cgame added to the scene.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SrfPoly {
    pub h_shader: i32,
    pub fog_index: i32,
    /// `verts`: `back_end_data.poly_verts[first_vert..][..num_verts]`.
    pub first_vert: usize,
    pub num_verts: usize,
}

/// `srfFlare_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SrfFlare {
    pub origin: Vec3,
    pub normal: Vec3,
    pub color: Vec3,
}

/// `srfGridMesh_t`: a tessellated patch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SrfGridMesh {
    /// Dynamic lighting information.
    pub dlight_bits: i32,
    /// Culling information.
    pub mesh_bounds: [Vec3; 2],
    pub local_origin: Vec3,
    pub mesh_radius: f32,
    /// LOD information, which may differ from the culling information to
    /// allow groups of curves to LOD as a unit.
    pub lod_origin: Vec3,
    pub lod_radius: f32,
    pub lod_fixed: i32,
    pub lod_stitched: i32,
    pub width: usize,
    pub height: usize,
    /// `width` entries.
    pub width_lod_error: Vec<f32>,
    /// `height` entries.
    pub height_lod_error: Vec<f32>,
    /// `width * height`, row-major.
    pub verts: Vec<DrawVert>,
}

/// `srfSurfaceFace_t`: a planar surface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SrfSurfaceFace {
    pub plane: Plane,
    /// Dynamic lighting information.
    pub dlight_bits: i32,
    /// xyz, st, lightmap st, color bytes packed into the 8th float.
    pub points: Vec<[f32; VERTEXSIZE]>,
    /// Triangle indexes into `points` (C: `ofsIndices` from the struct).
    pub indices: Vec<i32>,
}

/// `srfTriangles_t`: misc_models turned into geometry by q3map.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SrfTriangles {
    /// Dynamic lighting information.
    pub dlight_bits: i32,
    /// Culling information.
    pub bounds: [Vec3; 2],
    pub local_origin: Vec3,
    pub radius: f32,
    pub indexes: Vec<i32>,
    pub verts: Vec<DrawVert>,
}

/// The geometry of a world surface (`msurface_t.data`).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum SurfaceData {
    #[default]
    Bad,
    Skip,
    Face(Box<SrfSurfaceFace>),
    Grid(Box<SrfGridMesh>),
    Triangles(Box<SrfTriangles>),
    Flare(SrfFlare),
}

impl SurfaceData {
    pub fn surface_type(&self) -> SurfaceType {
        match self {
            SurfaceData::Bad => SurfaceType::Bad,
            SurfaceData::Skip => SurfaceType::Skip,
            SurfaceData::Face(_) => SurfaceType::Face,
            SurfaceData::Grid(_) => SurfaceType::Grid,
            SurfaceData::Triangles(_) => SurfaceType::Triangles,
            SurfaceData::Flare(_) => SurfaceType::Flare,
        }
    }
}

// ===========================================================================
// brush models and the world
// ===========================================================================

/// `msurface_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MSurface {
    /// If == `tr.view_count`, already added.
    pub view_count: i32,
    pub shader: ShaderIndex,
    pub fog_index: i32,
    pub data: SurfaceData,
}

/// `mnode_t`: a node or a leaf (`contents != CONTENTS_NODE`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MNode {
    /// -1 for nodes, to differentiate from leafs.
    pub contents: i32,
    /// Node needs to be traversed if current.
    pub visframe: i32,
    /// For bounding box culling.
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Index into `world.nodes`; `None` for the root.
    pub parent: Option<usize>,
    // node specific
    /// Index into `world.planes`.
    pub plane: usize,
    /// Indexes into `world.nodes`.
    pub children: [usize; 2],
    // leaf specific
    pub cluster: i32,
    pub area: i32,
    /// `firstmarksurface`: index into `world.mark_surfaces`.
    pub first_mark_surface: usize,
    pub num_mark_surfaces: usize,
}

/// `bmodel_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BModel {
    /// For culling.
    pub bounds: [Vec3; 2],
    /// Index into `world.surfaces`.
    pub first_surface: usize,
    pub num_surfaces: usize,
}

/// `fog_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Fog {
    pub original_brush_number: i32,
    pub bounds: [Vec3; 2],
    /// In packed byte format (`ColorBytes4`).
    pub color_int: u32,
    /// Texture coordinate vector scales.
    pub tc_scale: f32,
    pub parms: FogParms,
    /// For clipping distance in fog when outside.
    pub has_surface: bool,
    pub surface: [f32; 4],
}

/// `world_t`: the loaded BSP (`tr.world`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct World {
    /// e.g. `maps/tim_dm2.bsp`.
    pub name: String,
    /// e.g. `tim_dm2`.
    pub base_name: String,
    pub data_size: i32,
    pub shaders: Vec<DShader>,
    pub bmodels: Vec<BModel>,
    pub planes: Vec<Plane>,
    /// Nodes then leafs.
    pub nodes: Vec<MNode>,
    pub num_decision_nodes: usize,
    pub surfaces: Vec<MSurface>,
    /// Indexes into `surfaces`.
    pub mark_surfaces: Vec<usize>,
    /// Fog 0 is "no fog" (`numfogs` = file fogs + 1).
    pub fogs: Vec<Fog>,
    pub light_grid_origin: Vec3,
    pub light_grid_size: Vec3,
    pub light_grid_inverse_size: Vec3,
    pub light_grid_bounds: [i32; 3],
    pub light_grid_data: Vec<u8>,
    pub num_clusters: i32,
    pub cluster_bytes: i32,
    /// The PVS rows (`None` = not vised); may come from
    /// `RE_SetWorldVisData` (the collision model's copy).
    pub vis: Option<Vec<u8>>,
    /// `cluster_bytes` of 0xff.
    pub novis: Vec<u8>,
    pub entity_string: String,
    /// Byte offset into `entity_string` for `R_GetEntityToken`.
    pub entity_parse_point: usize,
}

// ===========================================================================
// models and skins
// ===========================================================================

/// `modtype_t` and the per-type data of `model_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ModelData {
    #[default]
    Bad,
    /// `MOD_BRUSH`: index into `tr.world.bmodels`.
    Brush(usize),
    /// `MOD_MESH`: `md3[MD3_MAX_LODS]`; lods missing from the file repeat
    /// the previous one, as in `R_RegisterModel`.
    Mesh(Vec<Rc<Md3>>),
    /// `MOD_MD4`.
    Md4(Rc<Md4>),
}

/// `model_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub name: String,
    /// `model == tr.models[index]`.
    pub index: usize,
    /// Just for listing purposes.
    pub data_size: i32,
    pub data: ModelData,
    pub num_lods: usize,
}

/// `skinSurface_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkinSurface {
    pub name: String,
    pub shader: ShaderIndex,
}

/// `skin_t`: retextures models without modifying the model file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Skin {
    /// Game path, including extension.
    pub name: String,
    /// Up to `MD3_MAX_SURFACES`.
    pub surfaces: Vec<SkinSurface>,
}

// ===========================================================================
// global state
// ===========================================================================

/// `frontEndCounters_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrontEndCounters {
    pub c_sphere_cull_patch_in: i32,
    pub c_sphere_cull_patch_clip: i32,
    pub c_sphere_cull_patch_out: i32,
    pub c_box_cull_patch_in: i32,
    pub c_box_cull_patch_clip: i32,
    pub c_box_cull_patch_out: i32,
    pub c_sphere_cull_md3_in: i32,
    pub c_sphere_cull_md3_clip: i32,
    pub c_sphere_cull_md3_out: i32,
    pub c_box_cull_md3_in: i32,
    pub c_box_cull_md3_clip: i32,
    pub c_box_cull_md3_out: i32,
    pub c_leafs: i32,
    pub c_dlight_surfaces: i32,
    pub c_dlight_surfaces_culled: i32,
}

/// `glstate_t`: the GL state the back end has set (the front end never
/// modifies it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GlState {
    pub currenttextures: [u32; 2],
    pub currenttmu: i32,
    pub finish_called: bool,
    pub tex_env: [u32; 2],
    pub face_culling: CullType,
    pub gl_state_bits: u32,
}

/// `backEndCounters_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BackEndCounters {
    pub c_surfaces: i32,
    pub c_shaders: i32,
    pub c_vertexes: i32,
    pub c_indexes: i32,
    pub c_total_indexes: i32,
    pub c_over_draw: f32,
    pub c_dlight_vertexes: i32,
    pub c_dlight_indexes: i32,
    pub c_flare_adds: i32,
    pub c_flare_tests: i32,
    pub c_flare_renders: i32,
    /// Total msec for the back end run.
    pub msec: i32,
}

/// `backEndState_t`: all state modified by the back end.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BackEndState {
    pub refdef: TrRefdef,
    pub view_parms: ViewParms,
    /// `or`.
    pub ori: OrientationR,
    pub pc: BackEndCounters,
    pub is_hyperspace: bool,
    pub current_entity: EntityRef,
    /// Flag for drawing the sun.
    pub sky_rendered_this_view: bool,
    /// If true, drawstretchpic doesn't need to change modes.
    pub projection_2d: bool,
    pub color_2d: [u8; 4],
    /// Shader needs to be finished.
    pub vertexes_2d: bool,
    /// `currentEntity` is `EntityRef::TwoD` when doing 2D rendering.
    pub entity_2d: TrRefEntity,
}

/// `trGlobals_t` (`tr`): most renderer globals. Cleared at shutdown.
#[derive(Debug, Clone, PartialEq)]
pub struct TrGlobals {
    /// Cleared at shutdown, set at `BeginRegistration`.
    pub registered: bool,
    /// Incremented every time a new vis cluster is entered.
    pub vis_count: i32,
    /// Incremented every frame.
    pub frame_count: i32,
    /// Incremented every scene.
    pub scene_count: i32,
    /// Incremented every view (twice a scene if portaled) and every
    /// `R_MarkFragments` call.
    pub view_count: i32,
    /// Zeroed at `RE_BeginFrame`.
    pub frame_scene_num: i32,
    pub world_map_loaded: bool,
    pub world: Option<Box<World>>,
    /// From `RE_SetWorldVisData`, shared with `CM_LoadMap`.
    pub external_vis_data: Option<Vec<u8>>,

    pub default_image: ImageIndex,
    pub scratch_image: [ImageIndex; 32],
    pub fog_image: ImageIndex,
    /// Inverse-square highlight for projective adding.
    pub dlight_image: ImageIndex,
    pub flare_image: ImageIndex,
    /// Full of 0xff.
    pub white_image: ImageIndex,
    /// Full of `tr.identity_light_byte`.
    pub identity_light_image: ImageIndex,

    pub default_shader: ShaderIndex,
    pub shadow_shader: ShaderIndex,
    pub projection_shadow_shader: ShaderIndex,
    pub flare_shader: ShaderIndex,
    pub sun_shader: ShaderIndex,

    /// `lightmaps[numLightmaps]`.
    pub lightmaps: Vec<ImageIndex>,

    pub current_entity: EntityRef,
    /// `currentEntity` is `EntityRef::World` when rendering the world.
    pub world_entity: TrRefEntity,
    pub current_entity_num: i32,
    /// `current_entity_num << QSORT_ENTITYNUM_SHIFT`.
    pub shifted_entity_num: u32,
    pub current_model: Option<ModelIndex>,

    pub view_parms: ViewParms,

    /// `1.0 / (1 << overbright_bits)`.
    pub identity_light: f32,
    /// `identity_light * 255`.
    pub identity_light_byte: i32,
    /// `r_overBrightBits`, but 0 without hardware gamma.
    pub overbright_bits: i32,

    /// `or`: for the current entity.
    pub ori: OrientationR,
    pub refdef: TrRefdef,
    pub view_cluster: i32,

    /// From the sky shader of this level.
    pub sun_light: Vec3,
    pub sun_direction: Vec3,
    /// Our extension: the reflection probes of the map and their capture
    /// ([`crate::probes`]).
    pub probes: crate::probes::ProbeCapture,

    pub pc: FrontEndCounters,
    /// Not in `pc` due to the clearing issue.
    pub front_end_msec: i32,

    /// Up to [`MAX_MOD_KNOWN`]; index 0 is the bad model.
    pub models: Vec<Model>,
    /// Up to [`MAX_DRAWIMAGES`].
    pub images: Vec<Image>,
    /// Up to [`MAX_SHADERS`]. Shader handles from other modules index
    /// this; shader indexes in draw surface sort keys index
    /// `sorted_shaders`.
    pub shaders: Vec<Shader>,
    /// Lower indexes are drawn first (opaque before translucent).
    pub sorted_shaders: Vec<ShaderIndex>,
    /// Up to [`MAX_SKINS`]; index 0 is the default skin.
    pub skins: Vec<Skin>,

    pub sin_table: [f32; FUNCTABLE_SIZE],
    pub square_table: [f32; FUNCTABLE_SIZE],
    pub triangle_table: [f32; FUNCTABLE_SIZE],
    pub saw_tooth_table: [f32; FUNCTABLE_SIZE],
    pub inverse_saw_tooth_table: [f32; FUNCTABLE_SIZE],
    pub fog_table: [f32; FOG_TABLE_SIZE],
}

impl Default for TrGlobals {
    fn default() -> Self {
        TrGlobals {
            registered: false,
            vis_count: 0,
            frame_count: 0,
            scene_count: 0,
            view_count: 0,
            frame_scene_num: 0,
            world_map_loaded: false,
            world: None,
            external_vis_data: None,
            default_image: 0,
            scratch_image: [0; 32],
            fog_image: 0,
            dlight_image: 0,
            flare_image: 0,
            white_image: 0,
            identity_light_image: 0,
            default_shader: 0,
            shadow_shader: 0,
            projection_shadow_shader: 0,
            flare_shader: 0,
            sun_shader: 0,
            lightmaps: Vec::new(),
            current_entity: EntityRef::World,
            world_entity: TrRefEntity::default(),
            current_entity_num: 0,
            shifted_entity_num: 0,
            current_model: None,
            view_parms: ViewParms::default(),
            identity_light: 0.0,
            identity_light_byte: 0,
            overbright_bits: 0,
            ori: OrientationR::default(),
            refdef: TrRefdef::default(),
            view_cluster: 0,
            sun_light: Vec3::ZERO,
            sun_direction: Vec3::ZERO,
            probes: Default::default(),
            pc: FrontEndCounters::default(),
            front_end_msec: 0,
            models: Vec::new(),
            images: Vec::new(),
            shaders: Vec::new(),
            sorted_shaders: Vec::new(),
            skins: Vec::new(),
            sin_table: [0.0; FUNCTABLE_SIZE],
            square_table: [0.0; FUNCTABLE_SIZE],
            triangle_table: [0.0; FUNCTABLE_SIZE],
            saw_tooth_table: [0.0; FUNCTABLE_SIZE],
            inverse_saw_tooth_table: [0.0; FUNCTABLE_SIZE],
            fog_table: [0.0; FOG_TABLE_SIZE],
        }
    }
}

// ===========================================================================
// tessellator
// ===========================================================================

/// `stageVars_t`: per-stage colors and texture coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct StageVars {
    pub colors: [[u8; 4]; SHADER_MAX_VERTEXES],
    pub texcoords: [[[f32; 2]; SHADER_MAX_VERTEXES]; NUM_TEXTURE_BUNDLES],
}

/// `shaderCommands_t` (`tess`): the vertexes of the surfaces being batched
/// for the current shader. Boxed in [`TrRenderer`], so the arrays handed
/// to `gl*Pointer` never move.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderCommands {
    /// `glIndex_t` = `GLuint` ([`qgl::GL_INDEX_TYPE`]).
    pub indexes: [u32; SHADER_MAX_INDEXES],
    pub xyz: [[f32; 4]; SHADER_MAX_VERTEXES],
    pub normal: [[f32; 4]; SHADER_MAX_VERTEXES],
    /// `[vertex][0 = texture, 1 = lightmap]`.
    pub tex_coords: [[[f32; 2]; 2]; SHADER_MAX_VERTEXES],
    pub vertex_colors: [[u8; 4]; SHADER_MAX_VERTEXES],
    pub vertex_dlight_bits: [i32; SHADER_MAX_VERTEXES],
    pub svars: StageVars,
    pub constant_color255: [[u8; 4]; SHADER_MAX_VERTEXES],
    pub shader: ShaderIndex,
    /// ioq3: double.
    pub shader_time: f64,
    pub fog_num: i32,
    /// Or of all `vertex_dlight_bits`.
    pub dlight_bits: i32,
    pub num_indexes: usize,
    pub num_vertexes: usize,
    /// Info extracted from the current shader (C `xstages` is
    /// `tr.shaders[shader].stages`).
    pub num_passes: usize,
    /// `currentStageIteratorFunc`.
    pub current_stage_iterator: StageIterator,
}

impl ShaderCommands {
    /// An empty tessellator on the heap.
    pub fn new_boxed() -> Box<ShaderCommands> {
        Box::new(ShaderCommands {
            indexes: [0; SHADER_MAX_INDEXES],
            xyz: [[0.0; 4]; SHADER_MAX_VERTEXES],
            normal: [[0.0; 4]; SHADER_MAX_VERTEXES],
            tex_coords: [[[0.0; 2]; 2]; SHADER_MAX_VERTEXES],
            vertex_colors: [[0; 4]; SHADER_MAX_VERTEXES],
            vertex_dlight_bits: [0; SHADER_MAX_VERTEXES],
            svars: StageVars {
                colors: [[0; 4]; SHADER_MAX_VERTEXES],
                texcoords: [[[0.0; 2]; SHADER_MAX_VERTEXES]; NUM_TEXTURE_BUNDLES],
            },
            constant_color255: [[255; 4]; SHADER_MAX_VERTEXES],
            shader: 0,
            shader_time: 0.0,
            fog_num: 0,
            dlight_bits: 0,
            num_indexes: 0,
            num_vertexes: 0,
            num_passes: 0,
            current_stage_iterator: StageIterator::Generic,
        })
    }
}

// ===========================================================================
// render commands
// ===========================================================================

/// The back end command queue (`renderCommand_t` and the command structs).
#[derive(Debug, Clone, PartialEq)]
pub enum RenderCommand {
    /// `setColorCommand_t`.
    SetColor { color: [f32; 4] },
    /// `stretchPicCommand_t`.
    StretchPic {
        shader: ShaderIndex,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
    },
    /// `drawSurfsCommand_t`: `back_end_data.draw_surfs[first..][..num]`.
    DrawSurfs {
        refdef: Box<TrRefdef>,
        view_parms: Box<ViewParms>,
        first_draw_surf: usize,
        num_draw_surfs: usize,
    },
    /// `drawBufferCommand_t`: a GL buffer enum.
    DrawBuffer { buffer: u32 },
    /// `swapBuffersCommand_t`.
    SwapBuffers,
    /// `screenshotCommand_t`.
    Screenshot {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        file_name: String,
        jpeg: bool,
    },
}

/// `renderCommandList_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RenderCommandList {
    pub cmds: Vec<RenderCommand>,
    /// The bytes the C structs would use, to keep `R_GetCommandBuffer`'s
    /// [`MAX_RENDER_COMMANDS`] overflow behaviour.
    pub used: usize,
}

/// `backEndData_t`: everything the back end needs for a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct BackEndData {
    /// [`MAX_DRAWSURFS`] entries (indexed with [`DRAWSURF_MASK`]).
    pub draw_surfs: Vec<DrawSurf>,
    /// [`MAX_DLIGHTS`] entries.
    pub dlights: Vec<Dlight>,
    /// [`MAX_ENTITIES`] entries.
    pub entities: Vec<TrRefEntity>,
    /// `max_polys` entries.
    pub polys: Vec<SrfPoly>,
    /// `max_polyverts` entries.
    pub poly_verts: Vec<PolyVert>,
    pub commands: RenderCommandList,
}

impl BackEndData {
    /// `R_InitCommandBuffers` / `R_Init` allocation.
    pub fn new(max_polys: usize, max_polyverts: usize) -> BackEndData {
        BackEndData {
            draw_surfs: vec![DrawSurf::default(); MAX_DRAWSURFS],
            dlights: vec![Dlight::default(); MAX_DLIGHTS],
            entities: vec![TrRefEntity::default(); MAX_ENTITIES],
            polys: vec![SrfPoly::default(); max_polys],
            poly_verts: vec![PolyVert::default(); max_polyverts],
            commands: RenderCommandList::default(),
        }
    }
}

// ===========================================================================
// the renderer
// ===========================================================================

/// The renderer: the C globals `tr`, `backEnd`, `backEndData`, `tess`,
/// `glState`, `glConfig`, the `r_*` cvars and the module statics.
pub struct TrRenderer {
    pub tr: TrGlobals,
    pub back_end: BackEndState,
    pub back_end_data: BackEndData,
    pub tess: Box<ShaderCommands>,
    /// Loaded at `R_Init` (`InitOpenGL`); `None` before and after shutdown.
    pub gl: Option<Rc<Gl>>,
    /// Kept across `tr` clears (outside of `tr` in C).
    pub gl_state: GlState,
    /// Kept across `tr` clears.
    pub gl_config: GlConfig,
    pub window: Box<dyn GlWindow>,
    pub cvars: RendererCvars,
    /// `max_polys` (from `r_maxpolys` at `R_Init`).
    pub max_polys: usize,
    /// `max_polyverts`.
    pub max_polyverts: usize,
    /// `ri.Milliseconds` epoch.
    pub start: Instant,

    // module state (C statics), one per module that has any
    pub image_mod: tr_image::ImageModState,
    pub shader_mod: tr_shader::ShaderModState,
    pub noise: tr_noise::NoiseModState,
    pub scene: tr_scene::SceneModState,
    pub flares: tr_flares::FlareModState,
    pub fonts: tr_font::FontModState,
    pub sky: tr_sky::SkyModState,
    pub shadows: tr_shadows::ShadowModState,
    pub shade: tr_shade::ShadeModState,
    /// A `screenshot` waiting for the end of the frame (shader gamma only,
    /// see [`TrRenderer::rb_execute_render_commands`]).
    pub pending_screenshot: Option<RenderCommand>,
    /// `r_bloom`, `r_ssao` (our extensions): the viewport and projection
    /// of a world view drawn but not post-processed yet; done before the
    /// next non-3D command.
    pub pending_post: Option<([i32; 4], [f32; 16])>,
    /// `r_fbo`: the window's back buffer holds this frame's final picture
    /// (between `GlWindow::present` and the swap).
    pub presented: bool,
    /// Our extension: the GPU back end in place of GL (see [`backend`]);
    /// taken out while it runs.
    pub backend: Option<Box<dyn Backend>>,
    /// Our extension: what `RB_EndSurface` hands batches to without GL;
    /// taken out while it runs.
    pub tess_sink: Option<Box<dyn TessSink>>,
    /// Made by [`TrRenderer::with_backend`]: true even while the backend
    /// is taken out.
    pub has_backend: bool,
    /// Our extension (stage 4): the world's static props ([`tr_props`]).
    pub props: Vec<RefEntity>,
}

impl TrRenderer {
    /// A renderer drawing into `window`, not yet started (the client's
    /// `BeginRegistration` runs `R_Init`). Until then the cvar handles are
    /// detached placeholders: `R_Init` registers them with the engine's
    /// cvars.
    pub fn new(window: Box<dyn GlWindow>) -> TrRenderer {
        TrRenderer {
            tr: TrGlobals::default(),
            back_end: BackEndState::default(),
            back_end_data: BackEndData::new(0, 0),
            tess: ShaderCommands::new_boxed(),
            gl: None,
            gl_state: GlState::default(),
            gl_config: GlConfig::default(),
            window,
            cvars: RendererCvars::register(&mut Cvars::new()),
            max_polys: MAX_POLYS,
            max_polyverts: MAX_POLYVERTS,
            start: Instant::now(),
            image_mod: Default::default(),
            shader_mod: Default::default(),
            noise: Default::default(),
            scene: Default::default(),
            flares: Default::default(),
            fonts: Default::default(),
            sky: Default::default(),
            shadows: Default::default(),
            shade: Default::default(),
            pending_screenshot: None,
            pending_post: None,
            presented: false,
            backend: None,
            tess_sink: None,
            has_backend: false,
            props: Vec::new(),
        }
    }

    /// The GL entry points. Panics if the renderer isn't started (a bug:
    /// nothing draws before `R_Init`). Returns an `Rc` so callers can hold
    /// it while mutating `self`.
    pub fn gl(&self) -> Rc<Gl> {
        self.gl.clone().expect("renderer used before R_Init")
    }

    /// `ri.Milliseconds`.
    pub fn milliseconds(&self) -> i32 {
        self.start.elapsed().as_millis() as i32
    }

    /// The entity an [`EntityRef`] points at.
    pub fn entity(&self, r: EntityRef) -> &TrRefEntity {
        match r {
            EntityRef::World => &self.tr.world_entity,
            EntityRef::Scene(i) => &self.back_end_data.entities[i],
            EntityRef::TwoD => &self.back_end.entity_2d,
        }
    }

    /// The entity an [`EntityRef`] points at, mutably.
    pub fn entity_mut(&mut self, r: EntityRef) -> &mut TrRefEntity {
        match r {
            EntityRef::World => &mut self.tr.world_entity,
            EntityRef::Scene(i) => &mut self.back_end_data.entities[i],
            EntityRef::TwoD => &mut self.back_end.entity_2d,
        }
    }

    /// The loaded world. Panics without one (C dereferences `tr.world`).
    pub fn world(&self) -> &World {
        self.tr.world.as_deref().expect("no world loaded")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_layout() {
        // the tessellator arrays are handed to GL as tightly packed arrays
        assert_eq!(size_of::<[[f32; 4]; 2]>(), 32);
        assert_eq!(size_of::<[[[f32; 2]; 2]; 2]>(), 32);
        assert_eq!(size_of::<[[u8; 4]; 2]>(), 8);
        assert_eq!(size_of::<DrawVert>(), 44);
        // the sort key fields fit their bit ranges
        const _: () = assert!(MAX_SHADERS <= 1 << (32 - QSORT_SHADERNUM_SHIFT));
        const _: () = assert!(MAX_ENTITIES < 1 << (QSORT_SHADERNUM_SHIFT - QSORT_ENTITYNUM_SHIFT));
        assert!(size_of::<DrawSurf>() <= 12);
        let t = ShaderCommands::new_boxed();
        assert_eq!(t.indexes.len(), 6000);
    }
}
