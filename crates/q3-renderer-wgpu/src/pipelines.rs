//! GPU state layer of the wgpu back end: what the GL renderer sets with
//! `GL_State`, `GL_Cull`, `GL_TexEnv`, `glPolygonOffset`, `glAlphaFunc`
//! and `glClipPlane` (code/renderer/tr_backend.c, tr_shade.c) becomes a
//! [`PipelineKey`] and an immutable `wgpu::RenderPipeline` built from
//! `shaders/stage.wgsl`.
//!
//! # Decisions
//!
//! - **Alpha test** (`GLS_ATEST_*`) is the `ATEST` pipeline-override
//!   constant, not a uniform. The test is part of the `GL_State` bits that
//!   already key the pipeline, there are only four values, and an override
//!   folds the comparison away so pipelines without a test carry no
//!   `discard` (keeping early depth on Apple GPUs for opaque surfaces).
//! - **Multitexture** (`GL_TexEnv` of unit 1) is the `TEX_ENV` override,
//!   for the same reasons ([`TexEnv`]).
//! - **Portal clip plane** (`glClipPlane(GL_CLIP_PLANE0)`) is the
//!   `CLIP_PLANE` override plus a fragment `discard` on the interpolated
//!   eye-space plane distance. wgpu 30 exposes `Features::CLIP_DISTANCES`
//!   on Metal, but it needs `enable clip_distances;` in the WGSL module,
//!   which then fails to compile on devices without the feature; the
//!   discard is exact (the distance is affine in position) and costs only
//!   portal views. Switching to `@builtin(clip_distances)` later is local
//!   to the shader.
//! - **Polygon offset** (`shader.polygonOffset`, `glPolygonOffset(
//!   r_offsetFactor, r_offsetUnits)` = -1, -2) is a [`wgpu::DepthBiasState`]
//!   with `slope_scale = factor` and `constant = units`. Both GL and
//!   WebGPU count the constant in the depth format's minimum resolvable
//!   difference (2^-24 for 24-bit depth; for `Depth32Float` the driver
//!   scales it by the exponent of the primitive's depth, as GL does for
//!   float buffers), so the cvar values carry over unchanged. The values
//!   belong to the [`PipelineCache`], not the key: they are cvars, and
//!   changing them flushes the cache.
//! - **Line mode** (`GLS_POLYMODE_LINE`, `r_showtris` only) maps to
//!   `PolygonMode::Line` when the device has `Features::POLYGON_MODE_LINE`
//!   (Metal does), and silently falls back to filled triangles otherwise.
//! - **Depth-range hack** (`RF_DEPTHHACK`, the first-person weapon:
//!   `glDepthRange(0, 0.3)`) is not pipeline state: the caller sets it with
//!   `RenderPass::set_viewport(x, y, w, h, 0.0, 0.3)` for those entities and
//!   back to `0.0, 1.0` afterwards.
//! - **Depth test off** (`GLS_DEPTHTEST_DISABLE`): GL does not write depth
//!   while the test is disabled, so the pipeline uses `Always` with writes
//!   off regardless of `GLS_DEPTHMASK_TRUE`.
//! - **Stencil** (`r_shadows 2` only, tr_shadows.c) is a [`StencilMode`]
//!   in the key: the two passes of `RB_ShadowTessEnd` (`glStencilOp(
//!   GL_KEEP, GL_KEEP, GL_INCR / GL_DECR )` under `glStencilFunc(
//!   GL_ALWAYS, 1, 255 )`, colour writes off) and the darkening of
//!   `RB_ShadowFinish` (`GL_NOTEQUAL 0`). The volumes stay two pipelines
//!   culled one way each, drawn one after the other as GL does, rather
//!   than one two-sided stencil pass: `GL_INCR` / `GL_DECR` saturate, so
//!   interleaving them per triangle could end on a different count. The
//!   stencil reference is the render pass default, 0 (only
//!   `NOTEQUAL 0` reads it).
//! - **Lit passes** (our extension, [`crate::lighting`]): the per-pixel
//!   dlights, the static bump/specular pass and the model specular are
//!   pipelines of `shaders/lit.wgsl`, selected by [`LitKey`] in the key
//!   (its flags are override constants too). They read [`LitVertex`]es,
//!   64 bytes, which the sink writes into the same vertex buffer as pairs
//!   of [`StageVertex`] slots starting at an even slot, so the buffer
//!   bound once per pass serves both strides (`base_vertex` counts in
//!   64-byte vertexes). The bind group layouts are the stage's.
//! - **Sun shadows** (our extension, [`crate::shadowmap`]): the casters
//!   are depth-only pipelines of `shaders/shadow.wgsl` into the
//!   `Depth32Float` shadow map ([`PipelineCache::caster`], keyed by the
//!   alpha test; a fragment stage only for alpha-tested stages), drawn
//!   two-sided with a slope-scaled depth bias. The receivers are
//!   [`LitPass::ShadowWorld`] / [`LitPass::ShadowModel`] keys: the lit
//!   vertex layout, `shadow.wgsl`'s `vs_receive` / `fs_receive`, and a
//!   third bind group (group 2: the shadow map and its comparison sampler,
//!   [`PipelineCache::shadow_bind_group_layout`]); they multiply the
//!   colour (`dst * src`).
//! - **Clamping**: the fragment shader clamps to [0, 1] as each GL texture
//!   stage does, but blending into an `Rgba16Float` target is not clamped
//!   (an 8-bit GL framebuffer is), so additive stages can exceed 1; the
//!   final copy to the swap chain must saturate.
//!
//! # Coordinate conventions
//!
//! `FrontFace::Ccw` as in GL. Q3 renders front-sided surfaces with
//! `glCullFace(GL_FRONT)`, i.e. its visible faces are clockwise on screen;
//! [`cull_mode`] keeps that. The projection matrix comes from
//! `R_SetupProjection` (GL clip depth -1..1) and must go through
//! [`gl_projection_to_wgpu`]; the modelview is the GL one
//! (`or.modelMatrix`, `s_flipMatrix` included).

use std::collections::HashMap;
use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use q3_renderer::{
    CullType, GLS_ATEST_BITS, GLS_ATEST_GE_80, GLS_ATEST_GT_0, GLS_ATEST_LT_80, GLS_DEPTHFUNC_EQUAL, GLS_DEPTHMASK_TRUE,
    GLS_DEPTHTEST_DISABLE, GLS_DSTBLEND_BITS, GLS_DSTBLEND_DST_ALPHA, GLS_DSTBLEND_ONE, GLS_DSTBLEND_ONE_MINUS_DST_ALPHA,
    GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, GLS_DSTBLEND_ONE_MINUS_SRC_COLOR, GLS_DSTBLEND_SRC_ALPHA, GLS_DSTBLEND_SRC_COLOR,
    GLS_DSTBLEND_ZERO, GLS_POLYMODE_LINE, GLS_SRCBLEND_ALPHA_SATURATE, GLS_SRCBLEND_BITS, GLS_SRCBLEND_DST_ALPHA,
    GLS_SRCBLEND_DST_COLOR, GLS_SRCBLEND_ONE, GLS_SRCBLEND_ONE_MINUS_DST_ALPHA, GLS_SRCBLEND_ONE_MINUS_DST_COLOR,
    GLS_SRCBLEND_ONE_MINUS_SRC_ALPHA, GLS_SRCBLEND_SRC_ALPHA, GLS_SRCBLEND_ZERO,
};
use wgpu::{BlendComponent, BlendFactor, BlendOperation, BlendState, CompareFunction, DepthBiasState, DepthStencilState, Face};

/// WGSL source of the stage shader.
pub const STAGE_WGSL: &str = include_str!("shaders/stage.wgsl");

/// WGSL source of the lit passes (our extension).
pub const LIT_WGSL: &str = include_str!("shaders/lit.wgsl");

/// WGSL source of the sun shadows' casters and receivers (our extension).
pub const SHADOW_WGSL: &str = include_str!("shaders/shadow.wgsl");

/// WGSL of the dlight shadow lookup (our extension), which takes the place
/// of [`DLIGHT_SHADOW_STUB`] in [`LIT_WGSL`] for the shadowed dlight pass
/// ([`LitKey::dlight_shadow`]).
pub const DLIGHT_SHADOW_WGSL: &str = include_str!("shaders/dlight_shadow.wgsl");

/// The stub of `dlight_shadow` in lit.wgsl (no group 2: fully lit).
pub const DLIGHT_SHADOW_STUB: &str = "fn dlight_shadow(l: vec3<f32>, n: vec3<f32>, slot: f32) -> f32 {\n    return 1.0;\n}\n";

/// [`LIT_WGSL`] with the dlight shadow lookup.
pub fn lit_shadow_wgsl() -> String {
    LIT_WGSL.replace(DLIGHT_SHADOW_STUB, DLIGHT_SHADOW_WGSL)
}

/// WGSL of the environment's reflection from the reflection probes (our
/// extension), which takes the place of [`ENV_STUB`] in [`LIT_WGSL`] for
/// the static pass with [`LitKey::env`]; group 3 is then
/// [`PipelineCache::env_bind_group_layout`] ([`crate::probes`]).
pub const ENV_WGSL: &str = include_str!("shaders/env.wgsl");

/// The stub of `env_light` in lit.wgsl (no group 3: no reflection).
pub const ENV_STUB: &str = "fn env_light(pos: vec3<f32>, n: vec3<f32>, v: vec3<f32>, rough: f32) -> vec4<f32> {\n    return vec4<f32>(0.0);\n}\n// The light around the normal `n` at `pos` (world space), with the mean\n// luminance of the probe's light in every direction in alpha; or none\n// (all 0).\nfn env_irradiance(pos: vec3<f32>, n: vec3<f32>) -> vec4<f32> {\n    return vec4<f32>(0.0);\n}\n// Whether the probes are bound (this module is the env one).\nfn env_on() -> bool {\n    return false;\n}\n";

/// [`LIT_WGSL`] with the probes' reflection, patched.
pub fn lit_env_source(patches: &[ShaderPatch]) -> String {
    patch_source(&LIT_WGSL.replace(ENV_STUB, ENV_WGSL), patches)
}

/// A replacement of one function of the lit and sun shadow shaders, by
/// which another back end changes the lighting without copying the
/// shaders ([`PipelineCache::with_patches`]). `stub` is the function's
/// whole text as in the shader (one of the `*_STUB` constants), `with` the
/// new function: same name and signature.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderPatch {
    pub stub: &'static str,
    pub with: String,
}

/// lit.wgsl's `specular` (normalised Blinn-Phong, see
/// [`crate::lighting::specular`]): the highlight of light `l` seen from
/// `v` on normal `n` (unit vectors) for a texel of luminance `lum`, times
/// N·L; it may use the override constant `SPECULAR_SCALE`.
pub const SPECULAR_STUB: &str = r#"fn specular(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, lum: f32) -> f32 {
    let n_l = dot(n, l);
    let h = normalize(l + v + vec3<f32>(0.0, 0.0, 1e-6));
    let mat = material(lum);
    let g = select(clamp(lum, 0.0, 1.0), 1.0 - mat.x, mat.z > 0.0);
    let s = 8.0 + 40.0 * g;
    let gloss = SPECULAR_SCALE * g;
    return select(0.0, gloss * (s + 8.0) / 25.132741 * pow(max(dot(n, h), 0.0), s) * n_l, n_l > 0.0);
}
"#;

/// shadow.wgsl's `pcf`: the sun's shadow filter at map coordinates and
/// depth `c` of cascade `layer` (1 lit, 0 shadowed). It may read
/// `shadow_map` (also with `textureLoad`), `shadow_samp` and `cas`.
pub const SUN_PCF_STUB: &str = r#"fn pcf(c: vec3<f32>, layer: u32) -> f32 {
    if (c.z >= 1.0 || (cas.drawn & (1u << layer)) == 0u) {
        return 1.0; // beyond the depth range, or no caster in the cascade
    }
    let texel = 1.0 / f32(textureDimensions(shadow_map).x);
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = f32((2 - abs(x)) * (2 - abs(y)));
            sum += w * textureSampleCompareLevel(shadow_map, shadow_samp, c.xy + vec2<f32>(f32(x), f32(y)) * texel, i32(layer), c.z);
        }
    }
    return sum / 16.0;
}
"#;

/// shadow.wgsl's `margin`: how far (uv) the filter reaches, which a
/// cascade must hold around a receiver to be picked.
pub const SUN_MARGIN_STUB: &str = r#"fn margin() -> f32 {
    return 2.5 / f32(textureDimensions(shadow_map).x);
}
"#;

/// dlight_shadow.wgsl's `dlight_pcf`: a dlight shadow's filter (see its
/// comment). It may read `dl_map`, `dl_samp` and `dls`.
pub const DLIGHT_PCF_STUB: &str = r#"fn dlight_pcf(uv: vec2<f32>, layer: i32, depth: f32, k: f32) -> f32 {
    // 3x3 tent of bilinear comparisons, as the sun's pcf
    let texel = dls.misc.y;
    var sum = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = f32((2 - abs(x)) * (2 - abs(y)));
            sum += w * textureSampleCompareLevel(dl_map, dl_samp, uv + vec2<f32>(f32(x), f32(y)) * texel, layer, depth);
        }
    }
    return sum / 16.0;
}
"#;

/// `src` with `patches` applied (those whose stub it holds).
pub fn patch_source(src: &str, patches: &[ShaderPatch]) -> String {
    let mut out = src.to_owned();
    for p in patches {
        out = out.replace(p.stub, &p.with);
    }
    out
}

/// lit.wgsl, with the dlight shadow lookup if `shadow`, patched.
pub fn lit_source(shadow: bool, patches: &[ShaderPatch]) -> String {
    patch_source(&if shadow { lit_shadow_wgsl() } else { LIT_WGSL.to_owned() }, patches)
}

/// The `GLS_*` bits that select pipeline state; [`PipelineKey::new`]
/// masks the rest away.
pub const PIPELINE_STATE_BITS: u32 = GLS_SRCBLEND_BITS
    | GLS_DSTBLEND_BITS
    | GLS_DEPTHMASK_TRUE
    | GLS_POLYMODE_LINE
    | GLS_DEPTHTEST_DISABLE
    | GLS_DEPTHFUNC_EQUAL
    | GLS_ATEST_BITS;

// ---------------------------------------------------------------------------
// Vertex and uniform layouts
// ---------------------------------------------------------------------------

/// One vertex of a stage draw: `tess.xyz`, `svars.texcoords[0..2]` and
/// `svars.colors` interleaved.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct StageVertex {
    pub position: [f32; 3],
    pub tc0: [f32; 2],
    pub tc1: [f32; 2],
    /// RGBA, read as `Unorm8x4`.
    pub color: [u8; 4],
}

const STAGE_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x2, 3 => Unorm8x4];

impl StageVertex {
    /// The vertex buffer layout matching `VsIn` in stage.wgsl.
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<StageVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &STAGE_VERTEX_ATTRIBUTES,
    };
}

/// One vertex of a lit pass (our extension; `VsIn` of lit.wgsl). Every
/// vector is in the entity's local space (`tess.xyz`'s).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct LitVertex {
    pub position: [f32; 3],
    /// The colour image's (or normal map's) texture coordinates.
    pub tc0: [f32; 2],
    /// The lightmap's (static pass).
    pub tc1: [f32; 2],
    /// `tess.normal`, `Snorm8x4`.
    pub normal: [i8; 4],
    /// Dlight: light origin minus position; static and model passes: the
    /// unit direction towards the light.
    pub light: [f32; 3],
    /// Dlight: its radius; static: the light grid's ambient fraction.
    pub light_param: f32,
    /// Dlight: its colour, alpha 255 if additive; model: the directed
    /// light. `Unorm8x4`.
    pub color: [u8; 4],
    /// The view origin (`or.viewOrigin`).
    pub view: [f32; 3],
}

const LIT_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x2, 2 => Float32x2, 3 => Snorm8x4, 4 => Float32x3, 5 => Float32, 6 => Unorm8x4, 7 => Float32x3
];

impl LitVertex {
    /// The vertex buffer layout matching `VsIn` in lit.wgsl.
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<LitVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &LIT_VERTEX_ATTRIBUTES,
    };
}

/// Which lit pass a pipeline draws (our extension).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LitPass {
    /// A stage of stage.wgsl.
    #[default]
    None,
    /// `r_dlightMode 1`: one dynamic light, added.
    Dlight,
    /// After a lightmap-times-diffuse stage: `dst * ratio + specular`
    /// (`r_deluxeLight`, `r_specular`).
    Static,
    /// After a model's `rgbGen lightingDiffuse` stage: the specular, added.
    ModelSpecular,
    /// `r_sunShadows`: after a lightmapped stage, `dst * shadow`
    /// (shadow.wgsl, `MODE` 1).
    ShadowWorld,
    /// `r_sunShadows`: after a model's diffuse stage (`MODE` 2).
    ShadowModel,
}

impl LitPass {
    /// The `PASS` override value.
    pub fn shader_value(self) -> u32 {
        match self {
            LitPass::None => 0,
            LitPass::Dlight => 1,
            LitPass::Static => 2,
            LitPass::ModelSpecular => 3,
            LitPass::ShadowWorld => 1,
            LitPass::ShadowModel => 2,
        }
    }

    /// A sun shadow receiver (group 2 bound: the shadow map).
    pub fn is_shadow(self) -> bool {
        matches!(self, LitPass::ShadowWorld | LitPass::ShadowModel)
    }
}

/// The lit part of a [`PipelineKey`] (our extension).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct LitKey {
    pub pass: LitPass,
    /// Texture unit 1 (dlight) or 0 (static, model) is the normal map.
    pub normal_map: bool,
    pub specular: bool,
    pub deluxe: bool,
    /// `r_specularScale` in thousandths.
    pub specular_scale: u16,
    /// The dlight pass of a shadowed dlight (`r_dlightShadows`): lit.wgsl
    /// with [`DLIGHT_SHADOW_WGSL`], group 2 the maps
    /// ([`crate::dlightshadow`]).
    pub dlight_shadow: bool,
    /// The static or model pass lit by the reflection probes too: lit.wgsl
    /// with [`ENV_WGSL`], group 3 the probes.
    pub env: bool,
}

/// Group 0 binding 0 (`DrawUniforms` in stage.wgsl), bound with a dynamic
/// offset so that per-entity matrices only cost a slot write and a
/// `set_bind_group` offset. Column-major, as `glLoadMatrixf` takes them.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct DrawUniforms {
    /// GL modelview (`backEnd.or.modelMatrix`).
    pub modelview: [f32; 16],
    /// Projection after [`gl_projection_to_wgpu`].
    pub projection: [f32; 16],
    /// Portal plane in eye space ([`portal_plane_to_eye`]); ignored by
    /// pipelines without `clip_plane`.
    pub clip_plane: [f32; 4],
    /// Our extension: x how much brighter than white a self-lit stage is
    /// drawn, as its colour scale minus 1 (0 for the rest; stage.wgsl,
    /// [`crate::stage::emissive_scale`]). A uniform rather than a pipeline
    /// constant, so that a lamp first seen (after a teleport) compiles no
    /// pipeline; y, z, w unused.
    pub emissive: [f32; 4],
    /// Our extension: the entity's local space in the world's
    /// (`backEnd.or`): column `i` is `axis[i]` with `origin[i]` in w. The
    /// static pass's reflection probes (lit.wgsl's `world_point`) need the
    /// world position, normal and view of a brush model's surface (doors,
    /// lifts, platforms), whose vertices are local. [`WORLD_AXES`] for the
    /// world and the rest.
    pub to_world: [[f32; 4]; 3],
}

/// [`DrawUniforms::to_world`] of the world: no rotation, no move.
pub const WORLD_AXES: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// [`DrawUniforms::to_world`] of an orientation (`orientationr_t`).
pub fn to_world_axes(axis: [[f32; 3]; 3], origin: [f32; 3]) -> [[f32; 4]; 3] {
    std::array::from_fn(|i| [axis[i][0], axis[i][1], axis[i][2], origin[i]])
}

/// Size of [`DrawUniforms`] (the binding's `min_binding_size`).
pub const DRAW_UNIFORMS_SIZE: u64 = std::mem::size_of::<DrawUniforms>() as u64;

/// Distance between [`DrawUniforms`] slots in the uniform buffer: the
/// struct size rounded up to `min_uniform_buffer_offset_alignment`.
pub fn draw_uniforms_stride(limits: &wgpu::Limits) -> u64 {
    let align = limits.min_uniform_buffer_offset_alignment.max(1) as u64;
    DRAW_UNIFORMS_SIZE.div_ceil(align) * align
}

/// Remaps a GL projection matrix (clip z in -w..w) to wgpu's 0..w:
/// `z' = 0.5 * z + 0.5 * w`. Column-major in and out.
pub fn gl_projection_to_wgpu(m: &[f32; 16]) -> [f32; 16] {
    let mut r = *m;
    for col in 0..4 {
        r[col * 4 + 2] = 0.5 * m[col * 4 + 2] + 0.5 * m[col * 4 + 3];
    }
    r
}

/// The `portal_clip_plane` result (in the axis space of `s_flipMatrix`'s
/// input, which `glClipPlane` transforms by the inverse modelview) moved
/// into the GL eye space the shader evaluates it in. `s_flipMatrix` is a
/// rotation, so the plane normal goes through it unchanged in length:
/// `(x, y, z) -> (-y, z, -x)`.
pub fn portal_plane_to_eye(plane: [f64; 4]) -> [f32; 4] {
    [-plane[1] as f32, plane[2] as f32, -plane[0] as f32, plane[3] as f32]
}

// ---------------------------------------------------------------------------
// State mapping
// ---------------------------------------------------------------------------

/// The `GL_TexEnv` mode of texture unit 1 (`shader.multitextureEnv`, or
/// `GL_REPLACE` under `r_lightmap 1`). Unit 0 is always `GL_MODULATE`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TexEnv {
    /// Single texture: `t0 * color`.
    #[default]
    None,
    /// `t0 * color * t1`.
    Modulate,
    /// `rgb = t0 * color + t1`, `a = t0.a * color.a * t1.a`.
    Add,
    /// `rgb = mix(t0 * color, t1, t1.a)`, `a = t0.a * color.a`.
    Decal,
    /// `t1`.
    Replace,
}

impl TexEnv {
    /// From a `GL_*` env enum (`shader_t.multitextureEnv`); 0 is
    /// [`TexEnv::None`]; `None` for an enum `GL_TexEnv` rejects.
    pub fn from_gl(env: u32) -> Option<TexEnv> {
        use q3_renderer::qgl::{GL_ADD, GL_DECAL, GL_MODULATE, GL_REPLACE};
        Some(match env {
            0 => TexEnv::None,
            GL_MODULATE => TexEnv::Modulate,
            GL_ADD => TexEnv::Add,
            GL_DECAL => TexEnv::Decal,
            GL_REPLACE => TexEnv::Replace,
            _ => return None,
        })
    }

    /// The `TEX_ENV` override value.
    pub fn shader_value(self) -> u32 {
        match self {
            TexEnv::None => 0,
            TexEnv::Modulate => 1,
            TexEnv::Add => 2,
            TexEnv::Decal => 3,
            TexEnv::Replace => 4,
        }
    }
}

/// `glAlphaFunc` of the `GLS_ATEST_*` bits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AlphaTest {
    #[default]
    None,
    /// `GL_GREATER 0`.
    Gt0,
    /// `GL_LESS 0.5`.
    Lt80,
    /// `GL_GEQUAL 0.5`.
    Ge80,
}

impl AlphaTest {
    /// From `state_bits`; an invalid combination is no test, as
    /// `GL_State` leaves the alpha test alone (`assert( 0 )`).
    pub fn from_state_bits(state_bits: u32) -> AlphaTest {
        match state_bits & GLS_ATEST_BITS {
            GLS_ATEST_GT_0 => AlphaTest::Gt0,
            GLS_ATEST_LT_80 => AlphaTest::Lt80,
            GLS_ATEST_GE_80 => AlphaTest::Ge80,
            _ => AlphaTest::None,
        }
    }

    /// The `ATEST` override value.
    pub fn shader_value(self) -> u32 {
        match self {
            AlphaTest::None => 0,
            AlphaTest::Gt0 => 1,
            AlphaTest::Lt80 => 2,
            AlphaTest::Ge80 => 3,
        }
    }
}

/// The source factor of the `GLS_SRCBLEND_*` bits (`src_blend_factor`
/// in tr_backend.rs); `None` if invalid.
pub fn src_blend_factor(state_bits: u32) -> Option<BlendFactor> {
    Some(match state_bits & GLS_SRCBLEND_BITS {
        GLS_SRCBLEND_ZERO => BlendFactor::Zero,
        GLS_SRCBLEND_ONE => BlendFactor::One,
        GLS_SRCBLEND_DST_COLOR => BlendFactor::Dst,
        GLS_SRCBLEND_ONE_MINUS_DST_COLOR => BlendFactor::OneMinusDst,
        GLS_SRCBLEND_SRC_ALPHA => BlendFactor::SrcAlpha,
        GLS_SRCBLEND_ONE_MINUS_SRC_ALPHA => BlendFactor::OneMinusSrcAlpha,
        GLS_SRCBLEND_DST_ALPHA => BlendFactor::DstAlpha,
        GLS_SRCBLEND_ONE_MINUS_DST_ALPHA => BlendFactor::OneMinusDstAlpha,
        // (f, f, f, 1) with f = min(As, 1 - Ad), as GL_SRC_ALPHA_SATURATE
        GLS_SRCBLEND_ALPHA_SATURATE => BlendFactor::SrcAlphaSaturated,
        _ => return None,
    })
}

/// The destination factor of the `GLS_DSTBLEND_*` bits
/// (`dst_blend_factor` in tr_backend.rs); `None` if invalid.
pub fn dst_blend_factor(state_bits: u32) -> Option<BlendFactor> {
    Some(match state_bits & GLS_DSTBLEND_BITS {
        GLS_DSTBLEND_ZERO => BlendFactor::Zero,
        GLS_DSTBLEND_ONE => BlendFactor::One,
        GLS_DSTBLEND_SRC_COLOR => BlendFactor::Src,
        GLS_DSTBLEND_ONE_MINUS_SRC_COLOR => BlendFactor::OneMinusSrc,
        GLS_DSTBLEND_SRC_ALPHA => BlendFactor::SrcAlpha,
        GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA => BlendFactor::OneMinusSrcAlpha,
        GLS_DSTBLEND_DST_ALPHA => BlendFactor::DstAlpha,
        GLS_DSTBLEND_ONE_MINUS_DST_ALPHA => BlendFactor::OneMinusDstAlpha,
        _ => return None,
    })
}

/// `GL_State`'s ERR_DROP check: blending is on when any blend bit is set,
/// and then both halves must be valid.
pub fn validate_blend_bits(state_bits: u32) -> Result<(), &'static str> {
    if state_bits & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS) == 0 {
        return Ok(());
    }
    if src_blend_factor(state_bits).is_none() {
        return Err("GL_State: invalid src blend state bits");
    }
    if dst_blend_factor(state_bits).is_none() {
        return Err("GL_State: invalid dst blend state bits");
    }
    Ok(())
}

/// The blend of `GL_State`: `None` (disabled) when no blend bits are set,
/// else `glBlendFunc(src, dst)` applied to colour and alpha alike with
/// `GL_FUNC_ADD`. Invalid bits ([`validate_blend_bits`] fails) give
/// `None`; the caller should drop the stage as GL does.
pub fn blend_state(state_bits: u32) -> Option<BlendState> {
    if state_bits & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS) == 0 {
        return None;
    }
    let src_factor = src_blend_factor(state_bits)?;
    let dst_factor = dst_blend_factor(state_bits)?;
    let c = BlendComponent { src_factor, dst_factor, operation: BlendOperation::Add };
    Some(BlendState { color: c, alpha: c })
}

/// `glPolygonOffset` values (`r_offsetFactor`, `r_offsetUnits`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PolygonOffset {
    pub factor: f32,
    pub units: f32,
}

impl Default for PolygonOffset {
    /// The cvar defaults: -1, -2.
    fn default() -> Self {
        PolygonOffset { factor: -1.0, units: -2.0 }
    }
}

impl PolygonOffset {
    /// The equivalent wgpu bias; see the module docs for the units.
    pub fn depth_bias(self) -> DepthBiasState {
        DepthBiasState { constant: self.units.round() as i32, slope_scale: self.factor, clamp: 0.0 }
    }
}

/// The stencil state of a draw (`GL_STENCIL_TEST`, `glStencilFunc`,
/// `glStencilOp`), used by the stencil shadows of tr_shadows.c only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum StencilMode {
    /// `GL_STENCIL_TEST` off.
    #[default]
    None,
    /// `RB_ShadowTessEnd`'s first pass: `GL_ALWAYS`, `GL_KEEP, GL_KEEP,
    /// GL_INCR` (saturating), no colour writes.
    ShadowIncr,
    /// Its second pass: `GL_DECR` (saturating at 0), no colour writes.
    ShadowDecr,
    /// `RB_ShadowFinish`: `GL_NOTEQUAL` against 0, `GL_KEEP` throughout.
    NotZero,
}

impl StencilMode {
    /// The wgpu stencil state (both faces alike: the shadow volume passes
    /// cull one of them).
    pub fn state(self) -> wgpu::StencilState {
        use wgpu::{StencilFaceState, StencilOperation as Op};
        let face = |compare, pass_op| StencilFaceState { compare, fail_op: Op::Keep, depth_fail_op: Op::Keep, pass_op };
        let face = match self {
            StencilMode::None => return wgpu::StencilState::default(),
            StencilMode::ShadowIncr => face(CompareFunction::Always, Op::IncrementClamp),
            StencilMode::ShadowDecr => face(CompareFunction::Always, Op::DecrementClamp),
            StencilMode::NotZero => face(CompareFunction::NotEqual, Op::Keep),
        };
        let write_mask = if self == StencilMode::NotZero { 0 } else { 0xff };
        wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask }
    }

    /// The colour writes: `glColorMask( GL_FALSE, ... )` around the shadow
    /// volumes.
    pub fn color_writes(self) -> wgpu::ColorWrites {
        match self {
            StencilMode::ShadowIncr | StencilMode::ShadowDecr => wgpu::ColorWrites::empty(),
            StencilMode::None | StencilMode::NotZero => wgpu::ColorWrites::ALL,
        }
    }
}

/// The depth state of `GL_State` (`glDepthFunc` LEQUAL / EQUAL,
/// `glDepthMask`, `GL_DEPTH_TEST`) plus polygon offset and the
/// [`StencilMode`].
pub fn depth_stencil(state_bits: u32, polygon_offset: Option<PolygonOffset>, stencil: StencilMode, format: wgpu::TextureFormat) -> DepthStencilState {
    let (compare, write) = if state_bits & GLS_DEPTHTEST_DISABLE != 0 {
        // a disabled GL depth test also disables depth writes
        (CompareFunction::Always, false)
    } else if state_bits & GLS_DEPTHFUNC_EQUAL != 0 {
        (CompareFunction::Equal, state_bits & GLS_DEPTHMASK_TRUE != 0)
    } else {
        (CompareFunction::LessEqual, state_bits & GLS_DEPTHMASK_TRUE != 0)
    };
    DepthStencilState {
        format,
        depth_write_enabled: Some(write),
        depth_compare: Some(compare),
        stencil: stencil.state(),
        bias: polygon_offset.map(PolygonOffset::depth_bias).unwrap_or_default(),
    }
}

/// `GL_Cull`: front-sided surfaces cull GL front (CCW) faces, back-sided
/// cull GL back faces, and a mirror view swaps the two. Use with
/// `FrontFace::Ccw`.
pub fn cull_mode(cull: CullType, mirror: bool) -> Option<Face> {
    let cull_front = match cull {
        CullType::TwoSided => return None,
        CullType::FrontSided => !mirror,
        CullType::BackSided => mirror,
    };
    Some(if cull_front { Face::Front } else { Face::Back })
}

// ---------------------------------------------------------------------------
// Pipeline key and cache
// ---------------------------------------------------------------------------

/// Render-target description shared by every pipeline of a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetFormats {
    pub color: wgpu::TextureFormat,
    pub sample_count: u32,
    /// `None` for passes without depth (2D only).
    pub depth: Option<wgpu::TextureFormat>,
}

/// Everything that selects a [`wgpu::RenderPipeline`] for one stage draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PipelineKey {
    /// `GLS_*` bits masked with [`PIPELINE_STATE_BITS`].
    pub state_bits: u32,
    /// `GL_Cull` resolved through [`cull_mode`] (the mirror flip is
    /// applied here, so front-sided in a mirror shares a pipeline with
    /// back-sided outside one).
    pub cull: Option<Face>,
    /// `shader.polygonOffset`.
    pub polygon_offset: bool,
    pub tex_env: TexEnv,
    /// Portal view (`viewParms.isPortal`).
    pub clip_plane: bool,
    /// The stencil test and colour mask of the stencil shadows.
    pub stencil: StencilMode,
    /// A lit pass (our extension); [`LitPass::None`] for the stages.
    pub lit: LitKey,
    pub color_format: wgpu::TextureFormat,
    pub sample_count: u32,
    pub depth_format: Option<wgpu::TextureFormat>,
}

impl PipelineKey {
    pub fn new(state_bits: u32, cull: CullType, mirror: bool, polygon_offset: bool, tex_env: TexEnv, clip_plane: bool, targets: TargetFormats) -> PipelineKey {
        PipelineKey {
            state_bits: state_bits & PIPELINE_STATE_BITS,
            cull: cull_mode(cull, mirror),
            polygon_offset,
            tex_env,
            clip_plane,
            stencil: StencilMode::None,
            lit: LitKey::default(),
            color_format: targets.color,
            sample_count: targets.sample_count,
            depth_format: targets.depth,
        }
    }

    /// The key with stencil mode `stencil`.
    pub fn with_stencil(self, stencil: StencilMode) -> PipelineKey {
        PipelineKey { stencil, ..self }
    }

    /// The key of lit pass `lit`.
    pub fn with_lit(self, lit: LitKey) -> PipelineKey {
        PipelineKey { lit, ..self }
    }

    pub fn alpha_test(&self) -> AlphaTest {
        AlphaTest::from_state_bits(self.state_bits)
    }
}

/// Builds and memoises the stage pipelines. Owns the shared layouts:
/// group 0 = [`DrawUniforms`] (dynamic offset), group 1 = texture0,
/// sampler0, texture1, sampler1. Single-texture pipelines still need
/// group 1 complete: bind any texture (e.g. `*white`) as texture1.
pub struct PipelineCache {
    module: wgpu::ShaderModule,
    lit_module: wgpu::ShaderModule,
    /// lit.wgsl with the dlight shadow lookup ([`lit_shadow_wgsl`]).
    lit_shadow_module: wgpu::ShaderModule,
    /// lit.wgsl with the probes' reflection ([`lit_env_source`]).
    lit_env_module: wgpu::ShaderModule,
    shadow_module: wgpu::ShaderModule,
    view_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    /// Group 2 of the sun shadow receivers, and their layout.
    shadow_layout: wgpu::BindGroupLayout,
    receive_layout: wgpu::PipelineLayout,
    /// Group 3 of the static pass with reflection probes, and its layout
    /// (group 2 unused).
    env_layout: wgpu::BindGroupLayout,
    env_pipeline_layout: wgpu::PipelineLayout,
    polygon_offset: PolygonOffset,
    line_mode: bool,
    pipelines: HashMap<PipelineKey, wgpu::RenderPipeline>,
    casters: HashMap<AlphaTest, wgpu::RenderPipeline>,
    /// When a pipeline was last built that the saved list does not have
    /// ([`PipelineCache::unsaved_since`]); `None` once it is saved.
    unsaved: Option<std::time::Instant>,
}

/// The texture formats a saved [`PipelineKey`] may name, by index
/// ([`PipelineKey::encode`]).
const SAVED_FORMATS: [wgpu::TextureFormat; 9] = [
    wgpu::TextureFormat::Rgba16Float,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Rgba8UnormSrgb,
    wgpu::TextureFormat::Bgra8UnormSrgb,
    wgpu::TextureFormat::Depth24PlusStencil8,
    wgpu::TextureFormat::Depth32Float,
    wgpu::TextureFormat::Depth24Plus,
    wgpu::TextureFormat::Depth32FloatStencil8,
];
const SAVED_TEX_ENVS: [TexEnv; 5] = [TexEnv::None, TexEnv::Modulate, TexEnv::Add, TexEnv::Decal, TexEnv::Replace];
const SAVED_STENCILS: [StencilMode; 4] = [StencilMode::None, StencilMode::ShadowIncr, StencilMode::ShadowDecr, StencilMode::NotZero];
const SAVED_PASSES: [LitPass; 6] = [LitPass::None, LitPass::Dlight, LitPass::Static, LitPass::ModelSpecular, LitPass::ShadowWorld, LitPass::ShadowModel];

/// The most keys [`PipelineCache::prewarm`] builds (a damaged or runaway
/// list costs at most that).
pub const MAX_PREWARM: usize = 4096;

impl PipelineKey {
    /// The key as one line of the saved pipeline list (our extension,
    /// [`PipelineCache::listing`]): 16 numbers. `None` for a target format
    /// the list does not know.
    pub fn encode(&self) -> Option<String> {
        let idx = |f: wgpu::TextureFormat| SAVED_FORMATS.iter().position(|&s| s == f);
        let pos = |v: usize| v.to_string();
        let cull = match self.cull {
            None => 0,
            Some(Face::Front) => 1,
            Some(Face::Back) => 2,
        };
        let depth = match self.depth_format {
            None => 255,
            Some(f) => idx(f)?,
        };
        let l = self.lit;
        let fields = [
            self.state_bits as usize,
            cull,
            self.polygon_offset as usize,
            SAVED_TEX_ENVS.iter().position(|&t| t == self.tex_env)?,
            self.clip_plane as usize,
            SAVED_STENCILS.iter().position(|&t| t == self.stencil)?,
            SAVED_PASSES.iter().position(|&t| t == l.pass)?,
            l.normal_map as usize,
            l.specular as usize,
            l.deluxe as usize,
            l.specular_scale as usize,
            l.dlight_shadow as usize,
            l.env as usize,
            idx(self.color_format)?,
            self.sample_count as usize,
            depth,
        ];
        Some(fields.map(pos).join(" "))
    }

    /// The key of a line of [`PipelineKey::encode`]; `None` for one that
    /// is not 16 numbers in range, or whose blend bits are invalid.
    pub fn decode(line: &str) -> Option<PipelineKey> {
        let v: Vec<u32> = line.split_whitespace().map(|t| t.parse().ok()).collect::<Option<_>>()?;
        let [bits, cull, offset, env, clip, stencil, pass, normal, spec, deluxe, scale, dshadow, envr, color, samples, depth] = v[..] else { return None };
        let flag = |b: u32| (b <= 1).then_some(b == 1);
        let at = |i: u32| SAVED_FORMATS.get(i as usize).copied();
        if bits & !PIPELINE_STATE_BITS != 0 || validate_blend_bits(bits).is_err() || !matches!(samples, 1 | 2 | 4 | 8) {
            return None;
        }
        Some(PipelineKey {
            state_bits: bits,
            cull: match cull {
                0 => None,
                1 => Some(Face::Front),
                2 => Some(Face::Back),
                _ => return None,
            },
            polygon_offset: flag(offset)?,
            tex_env: *SAVED_TEX_ENVS.get(env as usize)?,
            clip_plane: flag(clip)?,
            stencil: *SAVED_STENCILS.get(stencil as usize)?,
            lit: LitKey {
                pass: *SAVED_PASSES.get(pass as usize)?,
                normal_map: flag(normal)?,
                specular: flag(spec)?,
                deluxe: flag(deluxe)?,
                specular_scale: u16::try_from(scale).ok()?,
                dlight_shadow: flag(dshadow)?,
                env: flag(envr)?,
            },
            color_format: at(color)?,
            sample_count: samples,
            depth_format: if depth == 255 { None } else { Some(at(depth)?) },
        })
    }
}

impl PipelineCache {
    pub fn new(device: &wgpu::Device, polygon_offset: PolygonOffset) -> PipelineCache {
        PipelineCache::with_patches(device, polygon_offset, &[])
    }

    /// [`PipelineCache::new`] with `patches` applied to the lit and sun
    /// shadow shaders: how `q3-renderer-next` puts in its own BRDF and
    /// shadow filters.
    pub fn with_patches(device: &wgpu::Device, polygon_offset: PolygonOffset, patches: &[ShaderPatch]) -> PipelineCache {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("q3 stage"),
            source: wgpu::ShaderSource::Wgsl(STAGE_WGSL.into()),
        });
        let lit_module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("q3 lit"), source: wgpu::ShaderSource::Wgsl(lit_source(false, patches).into()) });
        let lit_shadow_module = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("q3 lit dlight shadow"), source: wgpu::ShaderSource::Wgsl(lit_source(true, patches).into()) });
        let lit_env_module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("q3 lit env"), source: wgpu::ShaderSource::Wgsl(lit_env_source(patches).into()) });
        let shadow_module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("q3 sun shadow"), source: wgpu::ShaderSource::Wgsl(patch_source(SHADOW_WGSL, patches).into()) });
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("q3 draw uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                // the fragment stage reads `emissive` (stage.wgsl)
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(DRAW_UNIFORMS_SIZE),
                },
                count: None,
            }],
        });
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let samp = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("q3 stage textures"),
            entries: &[tex(0), samp(1), tex(2), samp(3)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("q3 stage"),
            bind_group_layouts: &[Some(&view_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("q3 sun shadow map"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(crate::shadowmap::SHADOW_UNIFORMS_SIZE),
                    },
                    count: None,
                },
            ],
        });
        let receive_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("q3 sun shadow receiver"),
            bind_group_layouts: &[Some(&view_layout), Some(&texture_layout), Some(&shadow_layout)],
            immediate_size: 0,
        });
        let env_entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let env_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("q3 reflection probes"),
            entries: &[
                env_entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::CubeArray,
                        multisampled: false,
                    },
                ),
                env_entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                env_entry(
                    2,
                    wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                ),
                env_entry(
                    3,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                ),
                env_entry(4, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
            ],
        });
        let env_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("q3 lit env"),
            bind_group_layouts: &[Some(&view_layout), Some(&texture_layout), None, Some(&env_layout)],
            immediate_size: 0,
        });
        let line_mode = device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
        PipelineCache {
            module,
            lit_module,
            lit_shadow_module,
            lit_env_module,
            shadow_module,
            view_layout,
            texture_layout,
            pipeline_layout,
            shadow_layout,
            receive_layout,
            env_layout,
            env_pipeline_layout,
            polygon_offset,
            line_mode,
            pipelines: HashMap::new(),
            casters: HashMap::new(),
            unsaved: None,
        }
    }

    /// Every pipeline built so far, one [`PipelineKey::encode`] line each,
    /// sorted: the list [`PipelineCache::prewarm`] reads back.
    pub fn listing(&self) -> String {
        let mut lines: Vec<String> = self.pipelines.keys().filter_map(PipelineKey::encode).collect();
        lines.sort();
        lines.iter().map(|l| format!("{l}\n")).collect()
    }

    /// Builds the pipelines of a saved [`PipelineCache::listing`] that are
    /// not built yet, at most [`MAX_PREWARM`] (our extension): done while
    /// the renderer starts, so that the first sight of a model or a room
    /// (after a teleport) compiles no shader mid-game, which costs tens to
    /// hundreds of milliseconds when the driver's shader cache is cold
    /// (after a reboot or a new build). Lines it cannot read, and keys the
    /// device rejects, are skipped.
    /// Returns how many it built.
    pub fn prewarm(&mut self, device: &wgpu::Device, listing: &str) -> usize {
        let mut n = 0;
        for key in listing.lines().filter_map(PipelineKey::decode).take(MAX_PREWARM) {
            if key.state_bits & GLS_POLYMODE_LINE != 0 && !self.line_mode {
                continue;
            }
            if !self.pipelines.contains_key(&key) {
                // a key this device cannot build (a list from another
                // GPU or settings) is skipped, not an uncaptured error
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let p = self.build(device, &key);
                if pollster::block_on(scope.pop()).is_none() {
                    self.pipelines.insert(key, p);
                    n += 1;
                }
            }
        }
        n
    }

    /// When the last pipeline the saved list lacks was built, if any.
    pub fn unsaved_since(&self) -> Option<std::time::Instant> {
        self.unsaved
    }

    /// The list is saved: nothing is missing from it.
    pub fn mark_saved(&mut self) {
        self.unsaved = None;
    }

    /// Group 2 layout of the sun shadow receivers: the cascades' maps
    /// (`texture_depth_2d_array`), a comparison sampler and the view's
    /// [`ShadowUniforms`](crate::shadowmap::ShadowUniforms) (dynamic
    /// offset).
    pub fn shadow_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.shadow_layout
    }

    /// Group 3 layout of the static pass with [`LitKey::env`]: the probes'
    /// cube array, its sampler, the probes (storage), the cell grid
    /// (`texture_3d<u32>`) and the grid's uniforms (env.wgsl).
    pub fn env_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.env_layout
    }

    /// The depth-only pipeline drawing a sun shadow caster under alpha
    /// test `atest` into the shadow map (see the module docs).
    pub fn caster(&mut self, device: &wgpu::Device, atest: AlphaTest) -> &wgpu::RenderPipeline {
        let (module, layout) = (&self.shadow_module, &self.pipeline_layout);
        self.casters.entry(atest).or_insert_with(|| {
            let constants = [("ATEST", atest.shader_value() as f64)];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("q3 sun shadow caster"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_caster"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(StageVertex::LAYOUT)],
                },
                primitive: wgpu::PrimitiveState { cull_mode: None, front_face: wgpu::FrontFace::Ccw, ..Default::default() },
                depth_stencil: Some(DepthStencilState {
                    format: crate::shadowmap::SHADOW_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: crate::shadowmap::caster_depth_bias(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: (atest != AlphaTest::None).then(|| wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_caster"),
                    compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// Group 0 layout: [`DrawUniforms`] with a dynamic offset.
    pub fn view_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.view_layout
    }

    /// Group 1 layout: texture0, sampler0, texture1, sampler1.
    pub fn texture_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.texture_layout
    }

    pub fn polygon_offset(&self) -> PolygonOffset {
        self.polygon_offset
    }

    /// New `r_offsetFactor` / `r_offsetUnits`; drops every pipeline if
    /// they changed.
    pub fn set_polygon_offset(&mut self, offset: PolygonOffset) {
        if offset != self.polygon_offset {
            self.polygon_offset = offset;
            self.pipelines.clear();
        }
    }

    /// Whether `GLS_POLYMODE_LINE` draws lines on this device.
    pub fn supports_line_mode(&self) -> bool {
        self.line_mode
    }

    pub fn len(&self) -> usize {
        self.pipelines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pipelines.is_empty()
    }

    /// The pipeline for `key`, built on first use.
    pub fn get(&mut self, device: &wgpu::Device, key: PipelineKey) -> &wgpu::RenderPipeline {
        if !self.pipelines.contains_key(&key) {
            let p = self.build(device, &key);
            self.pipelines.insert(key, p);
            self.unsaved = Some(std::time::Instant::now());
        }
        &self.pipelines[&key]
    }

    fn build(&self, device: &wgpu::Device, key: &PipelineKey) -> wgpu::RenderPipeline {
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        let stage_constants = [
            ("TEX_ENV", key.tex_env.shader_value() as f64),
            ("ATEST", key.alpha_test().shader_value() as f64),
            ("CLIP_PLANE", flag(key.clip_plane)),
        ];
        let l = key.lit;
        let lit_constants = [
            ("PASS", l.pass.shader_value() as f64),
            ("NORMAL_MAP", flag(l.normal_map)),
            ("SPECULAR", flag(l.specular)),
            ("DELUXE", flag(l.deluxe)),
            ("SPECULAR_SCALE", l.specular_scale as f64 / 1000.0),
            ("CLIP_PLANE", flag(key.clip_plane)),
        ];
        let shadow_constants = [("MODE", l.pass.shader_value() as f64), ("CLIP_PLANE", flag(key.clip_plane))];
        let lit = l.pass != LitPass::None;
        let (module, constants, layout): (_, &[(&str, f64)], _) = if l.pass.is_shadow() {
            (&self.shadow_module, &shadow_constants, LitVertex::LAYOUT)
        } else if l.dlight_shadow {
            (&self.lit_shadow_module, &lit_constants, LitVertex::LAYOUT)
        } else if l.env {
            (&self.lit_env_module, &lit_constants, LitVertex::LAYOUT)
        } else if lit {
            (&self.lit_module, &lit_constants, LitVertex::LAYOUT)
        } else {
            (&self.module, &stage_constants, StageVertex::LAYOUT)
        };
        // group 2: the sun's maps, or the dlights' (the same layout)
        let (pipeline_layout, vs, fs) = if l.pass.is_shadow() {
            (&self.receive_layout, "vs_receive", "fs_receive")
        } else if l.dlight_shadow {
            (&self.receive_layout, "vs_main", "fs_main")
        } else if l.env {
            (&self.env_pipeline_layout, "vs_main", "fs_main")
        } else {
            (&self.pipeline_layout, "vs_main", "fs_main")
        };
        let keep_alpha = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
        let blend = if l.pass == LitPass::Static {
            // the static pass: rgb = src + dst * src.a, alpha kept
            Some(BlendState {
                color: BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::SrcAlpha, operation: BlendOperation::Add },
                alpha: keep_alpha,
            })
        } else if l.pass.is_shadow() {
            // the sun shadow: rgb = dst * src, alpha kept
            Some(BlendState { color: BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::Src, operation: BlendOperation::Add }, alpha: keep_alpha })
        } else {
            blend_state(key.state_bits)
        };
        let polygon_mode =
            if key.state_bits & GLS_POLYMODE_LINE != 0 && self.line_mode { wgpu::PolygonMode::Line } else { wgpu::PolygonMode::Fill };
        let offset = key.polygon_offset.then_some(self.polygon_offset);
        let label = format!("q3 stage {:#010x} {:?} {:?} {:?} {:?}", key.state_bits, key.tex_env, key.cull, key.stencil, key.lit);
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(&label),
            layout: Some(pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(vs),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(layout)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: key.cull,
                unclipped_depth: false,
                polygon_mode,
                conservative: false,
            },
            depth_stencil: key.depth_format.map(|f| depth_stencil(key.state_bits, offset, key.stencil, f)),
            multisample: wgpu::MultisampleState { count: key.sample_count, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fs),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                targets: &[Some(wgpu::ColorTargetState {
                    format: key.color_format,
                    blend,
                    write_mask: key.stencil.color_writes(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

// ---------------------------------------------------------------------------
// Samplers
// ---------------------------------------------------------------------------

/// `r_textureMode` (`modes[]` in tr_image.c).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TextureMode {
    Nearest,
    Linear,
    NearestMipmapNearest,
    LinearMipmapNearest,
    NearestMipmapLinear,
    #[default]
    LinearMipmapLinear,
}

impl TextureMode {
    /// `GL_TextureMode`'s case-insensitive lookup; `None` for a bad name.
    pub fn from_name(name: &str) -> Option<TextureMode> {
        const NAMES: [(&str, TextureMode); 6] = [
            ("GL_NEAREST", TextureMode::Nearest),
            ("GL_LINEAR", TextureMode::Linear),
            ("GL_NEAREST_MIPMAP_NEAREST", TextureMode::NearestMipmapNearest),
            ("GL_LINEAR_MIPMAP_NEAREST", TextureMode::LinearMipmapNearest),
            ("GL_NEAREST_MIPMAP_LINEAR", TextureMode::NearestMipmapLinear),
            ("GL_LINEAR_MIPMAP_LINEAR", TextureMode::LinearMipmapLinear),
        ];
        NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|&(_, m)| m)
    }

    /// `(min, mipmap, mag)` = `gl_filter_min` split into its two parts,
    /// and `gl_filter_max`.
    pub fn filters(self) -> (wgpu::FilterMode, wgpu::MipmapFilterMode, wgpu::FilterMode) {
        use wgpu::FilterMode::{Linear as L, Nearest as N};
        use wgpu::MipmapFilterMode::{Linear as ML, Nearest as MN};
        match self {
            TextureMode::Nearest => (N, MN, N),
            TextureMode::Linear => (L, MN, L),
            TextureMode::NearestMipmapNearest => (N, MN, N),
            TextureMode::LinearMipmapNearest => (L, MN, L),
            TextureMode::NearestMipmapLinear => (N, ML, N),
            TextureMode::LinearMipmapLinear => (L, ML, L),
        }
    }

    fn has_mipmaps(self) -> bool {
        !matches!(self, TextureMode::Nearest | TextureMode::Linear)
    }
}

/// What selects a sampler for an image.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct SamplerKey {
    /// `wrapClampMode == GL_CLAMP` (uploaded as `GL_CLAMP_TO_EDGE`, the
    /// ioq3 fix) instead of `GL_REPEAT`.
    pub clamp: bool,
    /// `image_t.mipmap`: without mipmaps `Upload32` sets both filters to
    /// `gl_filter_max`.
    pub mipmap: bool,
    pub mode: TextureMode,
    /// `r_ext_texture_filter_anisotropic`; 1 = off. See
    /// [`SamplerKey::descriptor`] for the modes it works in.
    pub anisotropy: u16,
}

impl SamplerKey {
    /// From `image_t.wrapClampMode` (a `GL_*` enum).
    pub fn for_image(wrap_clamp_mode: u32, mipmap: bool, mode: TextureMode, anisotropy: u16) -> SamplerKey {
        use q3_renderer::qgl::{GL_CLAMP, GL_CLAMP_TO_EDGE};
        SamplerKey { clamp: matches!(wrap_clamp_mode, GL_CLAMP | GL_CLAMP_TO_EDGE), mipmap, mode, anisotropy }
    }

    /// The descriptor this key builds.
    ///
    /// wgpu filters anisotropically only if the minification,
    /// magnification and mipmap filters are all linear (else
    /// `anisotropy_clamp` must be 1), where GL also does it under
    /// `GL_LINEAR_MIPMAP_NEAREST`, the default `r_textureMode`. With
    /// anisotropy on, a mipmapped image in that mode is therefore sampled
    /// as `GL_LINEAR_MIPMAP_LINEAR` (else the anisotropy cvars would do
    /// nothing by default; the picture then matches GL's in that mode).
    /// Other modes with a nearest filter get no anisotropy.
    pub fn descriptor(&self) -> wgpu::SamplerDescriptor<'static> {
        let address = if self.clamp { wgpu::AddressMode::ClampToEdge } else { wgpu::AddressMode::Repeat };
        let (mut min, mut mip, mag) = self.mode.filters();
        if !self.mipmap {
            min = mag;
            mip = wgpu::MipmapFilterMode::Nearest;
        } else if self.anisotropy > 1 && self.mode == TextureMode::LinearMipmapNearest {
            mip = wgpu::MipmapFilterMode::Linear;
        }
        let lod_max_clamp = if self.mipmap && self.mode.has_mipmaps() { 32.0 } else { 0.0 };
        let all_linear = min == wgpu::FilterMode::Linear
            && mag == wgpu::FilterMode::Linear
            && mip == wgpu::MipmapFilterMode::Linear;
        let anisotropy_clamp = if all_linear { self.anisotropy.clamp(1, 16) } else { 1 };
        wgpu::SamplerDescriptor {
            label: Some("q3 image"),
            address_mode_u: address,
            address_mode_v: address,
            address_mode_w: address,
            mag_filter: mag,
            min_filter: min,
            mipmap_filter: mip,
            lod_min_clamp: 0.0,
            lod_max_clamp,
            compare: None,
            anisotropy_clamp,
            border_color: None,
        }
    }
}

/// Memoised samplers by [`SamplerKey`]. Clear it on `r_textureMode` or
/// anisotropy changes only if the old samplers are no longer referenced
/// (bind groups keep their own handles, so clearing is always safe).
#[derive(Default)]
pub struct SamplerCache {
    samplers: HashMap<SamplerKey, wgpu::Sampler>,
}

impl SamplerCache {
    pub fn new() -> SamplerCache {
        SamplerCache::default()
    }

    pub fn get(&mut self, device: &wgpu::Device, key: SamplerKey) -> &wgpu::Sampler {
        self.samplers.entry(key).or_insert_with(|| device.create_sampler(&key.descriptor()))
    }

    pub fn clear(&mut self) {
        self.samplers.clear();
    }

    pub fn len(&self) -> usize {
        self.samplers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samplers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    /// Every stub is its shader's text, once, so a patch lands.
    #[test]
    fn stubs_are_in_the_shaders() {
        assert_eq!(LIT_WGSL.matches(SPECULAR_STUB).count(), 1);
        assert_eq!(SHADOW_WGSL.matches(SUN_PCF_STUB).count(), 1);
        assert_eq!(SHADOW_WGSL.matches(SUN_MARGIN_STUB).count(), 1);
        assert_eq!(DLIGHT_SHADOW_WGSL.matches(DLIGHT_PCF_STUB).count(), 1);
        let p = [ShaderPatch { stub: SPECULAR_STUB, with: "fn specular(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, lum: f32) -> f32 { return 0.0; }\n".into() }];
        for shadow in [false, true] {
            let src = lit_source(shadow, &p);
            assert!(!src.contains(SPECULAR_STUB) && src.contains("{ return 0.0; }"));
        }
        assert_eq!(lit_source(true, &[]), lit_shadow_wgsl());
        assert!(lit_shadow_wgsl().contains(DLIGHT_PCF_STUB));
        assert_eq!(crate::post::SSAO_WGSL.matches(crate::post::SSAO_AO_STUB).count(), 1);
        assert_eq!(crate::post::SSR_WGSL.matches(crate::post::SSR_DIR_STUB).count(), 1);
    }

    use super::*;
    use q3_renderer::qgl;

    /// The wgpu factor equivalent to a `glBlendFunc` enum.
    fn gl_factor(e: u32) -> BlendFactor {
        match e {
            qgl::GL_ZERO => BlendFactor::Zero,
            qgl::GL_ONE => BlendFactor::One,
            qgl::GL_SRC_COLOR => BlendFactor::Src,
            qgl::GL_ONE_MINUS_SRC_COLOR => BlendFactor::OneMinusSrc,
            qgl::GL_DST_COLOR => BlendFactor::Dst,
            qgl::GL_ONE_MINUS_DST_COLOR => BlendFactor::OneMinusDst,
            qgl::GL_SRC_ALPHA => BlendFactor::SrcAlpha,
            qgl::GL_ONE_MINUS_SRC_ALPHA => BlendFactor::OneMinusSrcAlpha,
            qgl::GL_DST_ALPHA => BlendFactor::DstAlpha,
            qgl::GL_ONE_MINUS_DST_ALPHA => BlendFactor::OneMinusDstAlpha,
            qgl::GL_SRC_ALPHA_SATURATE => BlendFactor::SrcAlphaSaturated,
            _ => panic!("unexpected GL blend enum {e:#x}"),
        }
    }

    #[test]
    fn blend_factors_match_gl_backend() {
        for src in 0..=GLS_SRCBLEND_BITS {
            for dst in 0..=(GLS_DSTBLEND_BITS >> 4) {
                let bits = src | (dst << 4);
                let gl_src = q3_renderer::tr_backend::src_blend_factor(bits).map(gl_factor);
                let gl_dst = q3_renderer::tr_backend::dst_blend_factor(bits).map(gl_factor);
                assert_eq!(src_blend_factor(bits), gl_src, "src bits {bits:#x}");
                assert_eq!(dst_blend_factor(bits), gl_dst, "dst bits {bits:#x}");
                let expect = if bits == 0 {
                    None
                } else {
                    match (gl_src, gl_dst) {
                        (Some(s), Some(d)) => {
                            let c = BlendComponent { src_factor: s, dst_factor: d, operation: BlendOperation::Add };
                            Some(BlendState { color: c, alpha: c })
                        }
                        _ => None,
                    }
                };
                assert_eq!(blend_state(bits), expect, "bits {bits:#x}");
                assert_eq!(validate_blend_bits(bits).is_ok(), bits == 0 || (gl_src.is_some() && gl_dst.is_some()));
            }
        }
    }

    #[test]
    fn blend_state_examples() {
        assert_eq!(blend_state(GLS_DEPTHMASK_TRUE), None);
        let add = blend_state(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE).unwrap();
        assert_eq!((add.color.src_factor, add.color.dst_factor), (BlendFactor::One, BlendFactor::One));
        assert_eq!(add.alpha, add.color);
        let sat = blend_state(GLS_SRCBLEND_ALPHA_SATURATE | GLS_DSTBLEND_ONE).unwrap();
        assert_eq!(sat.color.src_factor, BlendFactor::SrcAlphaSaturated);
        let filter = blend_state(GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO).unwrap();
        assert_eq!((filter.color.src_factor, filter.color.dst_factor), (BlendFactor::Dst, BlendFactor::Zero));
        assert!(validate_blend_bits(GLS_SRCBLEND_ONE).is_err());
        assert!(validate_blend_bits(GLS_DSTBLEND_ONE).is_err());
        assert_eq!(blend_state(GLS_SRCBLEND_ONE), None);
    }

    #[test]
    fn depth_state_mapping() {
        let f = wgpu::TextureFormat::Depth24PlusStencil8;
        let d = depth_stencil(GLS_DEPTHMASK_TRUE, None, StencilMode::None, f);
        assert_eq!((d.depth_compare, d.depth_write_enabled), (Some(CompareFunction::LessEqual), Some(true)));
        assert!(!d.bias.is_enabled());
        let d = depth_stencil(0, None, StencilMode::None, f);
        assert_eq!((d.depth_compare, d.depth_write_enabled), (Some(CompareFunction::LessEqual), Some(false)));
        let d = depth_stencil(GLS_DEPTHFUNC_EQUAL, None, StencilMode::None, f);
        assert_eq!((d.depth_compare, d.depth_write_enabled), (Some(CompareFunction::Equal), Some(false)));
        let d = depth_stencil(GLS_DEPTHFUNC_EQUAL | GLS_DEPTHMASK_TRUE, None, StencilMode::None, f);
        assert_eq!((d.depth_compare, d.depth_write_enabled), (Some(CompareFunction::Equal), Some(true)));
        let d = depth_stencil(GLS_DEPTHTEST_DISABLE | GLS_DEPTHMASK_TRUE, None, StencilMode::None, f);
        assert_eq!((d.depth_compare, d.depth_write_enabled), (Some(CompareFunction::Always), Some(false)));
        let d = depth_stencil(GLS_DEPTHMASK_TRUE, Some(PolygonOffset::default()), StencilMode::None, wgpu::TextureFormat::Depth32Float);
        assert_eq!(d.bias, DepthBiasState { constant: -2, slope_scale: -1.0, clamp: 0.0 });
        assert_eq!(d.format, wgpu::TextureFormat::Depth32Float);
        assert_eq!(d.stencil, wgpu::StencilState::default());
    }

    #[test]
    fn stencil_modes() {
        use wgpu::StencilOperation as Op;
        let f = wgpu::TextureFormat::Depth24PlusStencil8;
        assert!(!StencilMode::None.state().is_enabled());
        let incr = depth_stencil(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ZERO, None, StencilMode::ShadowIncr, f).stencil;
        assert_eq!((incr.front.compare, incr.front.pass_op, incr.front.depth_fail_op, incr.front.fail_op), (CompareFunction::Always, Op::IncrementClamp, Op::Keep, Op::Keep));
        assert_eq!(incr.back, incr.front);
        assert_eq!((incr.read_mask, incr.write_mask), (0xff, 0xff));
        let decr = StencilMode::ShadowDecr.state();
        assert_eq!((decr.front.compare, decr.front.pass_op), (CompareFunction::Always, Op::DecrementClamp));
        let test = StencilMode::NotZero.state();
        assert_eq!((test.front.compare, test.front.pass_op, test.write_mask), (CompareFunction::NotEqual, Op::Keep, 0));
        assert!(test.is_enabled());
        assert_eq!(StencilMode::ShadowIncr.color_writes(), wgpu::ColorWrites::empty());
        assert_eq!(StencilMode::ShadowDecr.color_writes(), wgpu::ColorWrites::empty());
        assert_eq!(StencilMode::NotZero.color_writes(), wgpu::ColorWrites::ALL);
        assert_eq!(StencilMode::None.color_writes(), wgpu::ColorWrites::ALL);

        // the stencil mode is part of the key; new() starts without one
        let t = TargetFormats { color: wgpu::TextureFormat::Rgba16Float, sample_count: 1, depth: Some(f) };
        let k = PipelineKey::new(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ZERO, CullType::BackSided, false, false, TexEnv::None, false, t);
        assert_eq!(k.stencil, StencilMode::None);
        let ki = k.with_stencil(StencilMode::ShadowIncr);
        let kd = k.with_stencil(StencilMode::ShadowDecr);
        assert!(ki != k && ki != kd);
        assert_eq!(ki.with_stencil(StencilMode::None), k);
    }

    #[test]
    fn cull_mapping() {
        assert_eq!(cull_mode(CullType::FrontSided, false), Some(Face::Front));
        assert_eq!(cull_mode(CullType::FrontSided, true), Some(Face::Back));
        assert_eq!(cull_mode(CullType::BackSided, false), Some(Face::Back));
        assert_eq!(cull_mode(CullType::BackSided, true), Some(Face::Front));
        assert_eq!(cull_mode(CullType::TwoSided, false), None);
        assert_eq!(cull_mode(CullType::TwoSided, true), None);
    }

    #[test]
    fn tex_env_and_alpha_test() {
        assert_eq!(TexEnv::from_gl(0), Some(TexEnv::None));
        assert_eq!(TexEnv::from_gl(qgl::GL_MODULATE), Some(TexEnv::Modulate));
        assert_eq!(TexEnv::from_gl(qgl::GL_ADD), Some(TexEnv::Add));
        assert_eq!(TexEnv::from_gl(qgl::GL_DECAL), Some(TexEnv::Decal));
        assert_eq!(TexEnv::from_gl(qgl::GL_REPLACE), Some(TexEnv::Replace));
        assert_eq!(TexEnv::from_gl(qgl::GL_CLAMP), None);
        let vals: Vec<u32> = [TexEnv::None, TexEnv::Modulate, TexEnv::Add, TexEnv::Decal, TexEnv::Replace].iter().map(|e| e.shader_value()).collect();
        assert_eq!(vals, [0, 1, 2, 3, 4]);

        assert_eq!(AlphaTest::from_state_bits(GLS_DEPTHMASK_TRUE), AlphaTest::None);
        assert_eq!(AlphaTest::from_state_bits(GLS_ATEST_GT_0), AlphaTest::Gt0);
        assert_eq!(AlphaTest::from_state_bits(GLS_ATEST_LT_80 | GLS_DEPTHMASK_TRUE), AlphaTest::Lt80);
        assert_eq!(AlphaTest::from_state_bits(GLS_ATEST_GE_80), AlphaTest::Ge80);
        assert_eq!(AlphaTest::from_state_bits(GLS_ATEST_GT_0 | GLS_ATEST_GE_80), AlphaTest::None);
        assert_eq!(AlphaTest::Ge80.shader_value(), 3);
    }

    #[test]
    fn layouts() {
        assert_eq!(std::mem::size_of::<StageVertex>(), 32);
        assert_eq!(StageVertex::LAYOUT.array_stride, 32);
        let offs: Vec<u64> = StageVertex::LAYOUT.attributes.iter().map(|a| a.offset).collect();
        assert_eq!(offs, [0, 12, 20, 28]);
        assert_eq!(StageVertex::LAYOUT.attributes[3].format, wgpu::VertexFormat::Unorm8x4);
        assert_eq!(DRAW_UNIFORMS_SIZE, 208);
        assert_eq!(draw_uniforms_stride(&wgpu::Limits::default()), 256);
        // a lit vertex fills exactly two stage vertex slots
        assert_eq!(std::mem::size_of::<LitVertex>(), 2 * std::mem::size_of::<StageVertex>());
        let offs: Vec<u64> = LitVertex::LAYOUT.attributes.iter().map(|a| a.offset).collect();
        assert_eq!(offs, [0, 12, 20, 28, 32, 44, 48, 52]);
    }

    #[test]
    fn key_masks_bits_and_folds_mirror() {
        let t = TargetFormats { color: wgpu::TextureFormat::Rgba16Float, sample_count: 4, depth: Some(wgpu::TextureFormat::Depth24PlusStencil8) };
        let a = PipelineKey::new(GLS_DEPTHMASK_TRUE | 0x0400_0000, CullType::FrontSided, true, false, TexEnv::None, false, t);
        let b = PipelineKey::new(GLS_DEPTHMASK_TRUE, CullType::BackSided, false, false, TexEnv::None, false, t);
        assert_eq!(a.state_bits, GLS_DEPTHMASK_TRUE);
        assert_eq!(a, b);
    }

    /// `R_SetupProjection`'s matrix (column-major, GL clip depth).
    fn q3_projection(znear: f32, zfar: f32) -> [f32; 16] {
        let depth = zfar - znear;
        let mut m = [0.0f32; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = -(zfar + znear) / depth;
        m[11] = -1.0;
        m[14] = -2.0 * zfar * znear / depth;
        m
    }

    fn mul(m: &[f32; 16], v: [f32; 4]) -> [f32; 4] {
        let mut r = [0.0; 4];
        for (row, out) in r.iter_mut().enumerate() {
            *out = (0..4).map(|c| m[c * 4 + row] * v[c]).sum();
        }
        r
    }

    #[test]
    fn projection_remap() {
        let p = gl_projection_to_wgpu(&q3_projection(4.0, 2048.0));
        let near = mul(&p, [0.0, 0.0, -4.0, 1.0]);
        let far = mul(&p, [0.0, 0.0, -2048.0, 1.0]);
        assert!((near[2] / near[3]).abs() < 1e-6);
        assert!((far[2] / far[3] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn portal_plane_into_eye_space() {
        let flip = q3_renderer::tr_backend::S_FLIP_MATRIX;
        let plane = [0.3, -0.5, 0.8, 12.0];
        let pe = portal_plane_to_eye(plane);
        for p in [[1.0f32, 2.0, 3.0], [-7.0, 0.5, 4.0], [0.0, 0.0, 0.0]] {
            let q3 = plane[0] as f32 * p[0] + plane[1] as f32 * p[1] + plane[2] as f32 * p[2] + plane[3] as f32;
            let e = mul(&flip, [p[0], p[1], p[2], 1.0]);
            let eye: f32 = (0..4).map(|i| pe[i] * e[i]).sum();
            assert!((q3 - eye).abs() < 1e-4, "{q3} vs {eye}");
        }
    }

    #[test]
    fn samplers() {
        assert_eq!(TextureMode::from_name("gl_linear_mipmap_nearest"), Some(TextureMode::LinearMipmapNearest));
        assert_eq!(TextureMode::from_name("GL_NEAREST"), Some(TextureMode::Nearest));
        assert_eq!(TextureMode::from_name("bogus"), None);

        let d = SamplerKey::for_image(qgl::GL_REPEAT, true, TextureMode::default(), 8).descriptor();
        assert_eq!(d.address_mode_u, wgpu::AddressMode::Repeat);
        assert_eq!((d.min_filter, d.mag_filter, d.mipmap_filter), (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear));
        assert_eq!(d.anisotropy_clamp, 8);

        let d = SamplerKey::for_image(qgl::GL_CLAMP, false, TextureMode::default(), 8).descriptor();
        assert_eq!(d.address_mode_v, wgpu::AddressMode::ClampToEdge);
        assert_eq!(d.mipmap_filter, wgpu::MipmapFilterMode::Nearest);
        assert_eq!(d.lod_max_clamp, 0.0);
        assert_eq!(d.anisotropy_clamp, 1);

        let d = SamplerKey::for_image(qgl::GL_REPEAT, true, TextureMode::NearestMipmapLinear, 16).descriptor();
        assert_eq!((d.min_filter, d.mag_filter, d.mipmap_filter), (wgpu::FilterMode::Nearest, wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Linear));
        assert_eq!(d.anisotropy_clamp, 1);

        // GL_LINEAR_MIPMAP_NEAREST (the default r_textureMode): as is
        // without anisotropy, trilinear with it (wgpu filters
        // anisotropically only when every filter is linear)
        let lmn = TextureMode::LinearMipmapNearest;
        let d = SamplerKey::for_image(qgl::GL_REPEAT, true, lmn, 1).descriptor();
        assert_eq!((d.min_filter, d.mag_filter, d.mipmap_filter), (wgpu::FilterMode::Linear, wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest));
        assert_eq!(d.anisotropy_clamp, 1);
        let d = SamplerKey::for_image(qgl::GL_REPEAT, true, lmn, 8).descriptor();
        assert_eq!(d.mipmap_filter, wgpu::MipmapFilterMode::Linear);
        assert_eq!(d.anisotropy_clamp, 8);
        // not for an image without mipmaps
        let d = SamplerKey::for_image(qgl::GL_REPEAT, false, lmn, 8).descriptor();
        assert_eq!((d.mipmap_filter, d.lod_max_clamp, d.anisotropy_clamp), (wgpu::MipmapFilterMode::Nearest, 0.0, 1));
    }

    // -----------------------------------------------------------------------
    // Headless GPU tests
    // -----------------------------------------------------------------------

    const W: u32 = 8;
    const H: u32 = 8;
    const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
    const CLEAR: [f32; 4] = [0.25, 0.25, 0.25, 1.0];
    const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

    struct Gpu {
        device: wgpu::Device,
        queue: wgpu::Queue,
    }

    fn gpu() -> Option<Gpu> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let features = adapter.features() & wgpu::Features::POLYGON_MODE_LINE;
        let desc = wgpu::DeviceDescriptor { label: Some("q3 pipelines test"), required_features: features, ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&desc)).ok()?;
        device.on_uncaptured_error(std::sync::Arc::new(|e| panic!("wgpu uncaptured error: {e}")));
        Some(Gpu { device, queue })
    }

    /// One draw of a test case.
    #[derive(Clone, Copy)]
    struct Draw {
        state_bits: u32,
        cull: CullType,
        mirror: bool,
        polygon_offset: bool,
        tex_env: TexEnv,
        clip_plane: Option<[f32; 4]>,
        t0: [u8; 4],
        t1: [u8; 4],
        color: [u8; 4],
        z: f32,
        ccw: bool,
        depth_range: (f32, f32),
        stencil: StencilMode,
    }

    fn draw(state_bits: u32, t0: [u8; 4]) -> Draw {
        Draw {
            state_bits,
            cull: CullType::TwoSided,
            mirror: false,
            polygon_offset: false,
            tex_env: TexEnv::None,
            clip_plane: None,
            t0,
            t1: [255; 4],
            color: [255; 4],
            z: 0.5,
            ccw: true,
            depth_range: (0.0, 1.0),
            stencil: StencilMode::None,
        }
    }

    /// A full-viewport quad, counter-clockwise in NDC (GL front) or not.
    fn quad(z: f32, color: [u8; 4], ccw: bool) -> Vec<StageVertex> {
        let v = |x: f32, y: f32| StageVertex { position: [x, y, z], tc0: [0.5, 0.5], tc1: [0.5, 0.5], color };
        let (a, b, c, d) = (v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0));
        if ccw { vec![a, b, c, a, c, d] } else { vec![a, c, b, a, d, c] }
    }

    fn texture(g: &Gpu, rgba: [u8; 4]) -> wgpu::TextureView {
        let size = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
        let t = g.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        g.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            size,
        );
        t.create_view(&wgpu::TextureViewDescriptor::default())
    }

    fn f16_to_f32(h: u16) -> f32 {
        let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
        let exp = ((h >> 10) & 0x1f) as i32;
        let man = (h & 0x3ff) as f32;
        sign * match exp {
            0 => man * 2f32.powi(-24),
            31 => f32::INFINITY,
            _ => (1.0 + man / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    /// Renders `draws` in one pass and reads back the resolved target.
    fn render(g: &Gpu, cache: &mut PipelineCache, samplers: &mut SamplerCache, sample_count: u32, draws: &[Draw]) -> Vec<[f32; 4]> {
        let dev = &g.device;
        let scope = dev.push_error_scope(wgpu::ErrorFilter::Validation);
        let targets = TargetFormats { color: COLOR, sample_count, depth: Some(DEPTH) };
        let extent = wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 };
        let target = |format, samples, usage| {
            dev.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let resolved = target(COLOR, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let resolved_view = resolved.create_view(&Default::default());
        let msaa = (sample_count > 1).then(|| target(COLOR, sample_count, wgpu::TextureUsages::RENDER_ATTACHMENT));
        let msaa_view = msaa.as_ref().map(|t| t.create_view(&Default::default()));
        let depth = target(DEPTH, sample_count, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let depth_view = depth.create_view(&Default::default());

        let stride = draw_uniforms_stride(&dev.limits());
        let ubuf = dev.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: stride * draws.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: cache.view_bind_group_layout(),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ubuf, offset: 0, size: NonZeroU64::new(DRAW_UNIFORMS_SIZE) }),
            }],
        });
        let sampler = samplers.get(dev, SamplerKey::for_image(qgl::GL_CLAMP, false, TextureMode::default(), 1)).clone();

        let mut prepared = Vec::new();
        for (i, d) in draws.iter().enumerate() {
            let u = DrawUniforms { modelview: IDENTITY, projection: IDENTITY, clip_plane: d.clip_plane.unwrap_or([0.0; 4]), emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES };
            g.queue.write_buffer(&ubuf, i as u64 * stride, bytemuck::bytes_of(&u));
            let verts = quad(d.z, d.color, d.ccw);
            let vbuf = dev.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (verts.len() * std::mem::size_of::<StageVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            g.queue.write_buffer(&vbuf, 0, bytemuck::cast_slice(&verts));
            let (v0, v1) = (texture(g, d.t0), texture(g, d.t1));
            let tex_bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: cache.texture_bind_group_layout(),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&v0) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&v1) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&sampler) },
                ],
            });
            let key = PipelineKey::new(d.state_bits, d.cull, d.mirror, d.polygon_offset, d.tex_env, d.clip_plane.is_some(), targets).with_stencil(d.stencil);
            let pipeline = cache.get(dev, key).clone();
            prepared.push((pipeline, vbuf, tex_bg, verts.len() as u32, (i as u64 * stride) as u32, d.depth_range));
        }

        let mut enc = dev.create_command_encoder(&Default::default());
        {
            let (view, resolve) = match &msaa_view {
                Some(m) => (m, Some(&resolved_view)),
                None => (&resolved_view, None),
            };
            let clear = wgpu::Color { r: CLEAR[0] as f64, g: CLEAR[1] as f64, b: CLEAR[2] as f64, a: CLEAR[3] as f64 };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: resolve,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            for (pipeline, vbuf, tex_bg, count, offset, (zmin, zmax)) in &prepared {
                // RF_DEPTHHACK is a viewport depth range, not pipeline state
                pass.set_viewport(0.0, 0.0, W as f32, H as f32, *zmin, *zmax);
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &view_bg, &[*offset]);
                pass.set_bind_group(1, tex_bg, &[]);
                pass.set_vertex_buffer(0, vbuf.slice(..));
                pass.draw(0..*count, 0..1);
            }
        }
        let row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = dev.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * H) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &resolved, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &readback, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(H) } },
            extent,
        );
        g.queue.submit([enc.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("map readback"));
        dev.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let data = readback.get_mapped_range(..).expect("mapped range");
        let mut out = Vec::with_capacity((W * H) as usize);
        for y in 0..H {
            for x in 0..W {
                let o = (y * row + x * 8) as usize;
                let c: [f32; 4] = std::array::from_fn(|i| f16_to_f32(u16::from_le_bytes([data[o + i * 2], data[o + i * 2 + 1]])));
                out.push(c);
            }
        }
        drop(data);
        readback.unmap();
        if let Some(e) = pollster::block_on(scope.pop()) {
            panic!("wgpu validation error: {e}");
        }
        out
    }

    fn px(img: &[[f32; 4]], x: u32, y: u32) -> [f32; 4] {
        img[(y * W + x) as usize]
    }

    #[track_caller]
    fn assert_rgb(got: [f32; 4], want: [f32; 3], what: &str) {
        for i in 0..3 {
            assert!((got[i] - want[i]).abs() < 0.01, "{what}: got {got:?}, want {want:?}");
        }
    }

    const B: f32 = 128.0 / 255.0;
    const Q: f32 = 64.0 / 255.0;

    /// Keys of every kind, for the saved list's tests.
    fn sample_keys() -> Vec<PipelineKey> {
        let t = TargetFormats { color: wgpu::TextureFormat::Rgba16Float, sample_count: 4, depth: Some(wgpu::TextureFormat::Depth24PlusStencil8) };
        let flat = TargetFormats { color: wgpu::TextureFormat::Rgba8Unorm, sample_count: 1, depth: None };
        let k = PipelineKey::new(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL, CullType::BackSided, true, true, TexEnv::Modulate, true, t);
        let lit = LitKey { pass: LitPass::ModelSpecular, normal_map: true, specular: true, deluxe: false, specular_scale: 1250, dlight_shadow: true, env: true };
        vec![
            k,
            k.with_stencil(StencilMode::ShadowDecr),
            k.with_lit(lit),
            PipelineKey::new(GLS_DEPTHTEST_DISABLE, CullType::TwoSided, false, false, TexEnv::Replace, false, flat),
        ]
    }

    #[test]
    fn saved_keys_read_back_as_they_were() {
        for k in sample_keys() {
            let line = k.encode().expect("known formats");
            assert_eq!(PipelineKey::decode(&line), Some(k), "{line}");
        }
        // damaged lines are skipped, not trusted
        let good = sample_keys()[0].encode().unwrap();
        for bad in ["", "1 2 3", &format!("{good} 7"), &good.replacen('1', "x", 1), &good.replace(" 4 5", " 4 99"), &good.replace(" 4 5", " 3 5")] {
            assert_eq!(PipelineKey::decode(bad), None, "{bad:?}");
        }
        // blend bits outside the pipeline's or invalid ones
        let mut k = sample_keys()[0];
        k.state_bits = 0x0000_000f;
        assert_eq!(k.encode().and_then(|l| PipelineKey::decode(&l)), None);
    }

    #[test]
    fn gpu_prewarm_builds_a_saved_list() {
        let Some(g) = gpu() else { return };
        let mut a = PipelineCache::new(&g.device, PolygonOffset::default());
        for k in sample_keys() {
            a.get(&g.device, k);
        }
        assert!(a.unsaved_since().is_some());
        let list = a.listing();
        a.mark_saved();
        assert!(a.unsaved_since().is_none());
        let mut b = PipelineCache::new(&g.device, PolygonOffset::default());
        // a line of another device or a damaged one costs nothing
        let n = b.prewarm(&g.device, &format!("{list}garbage\n"));
        assert_eq!(n, sample_keys().len());
        assert_eq!(b.listing(), list);
        // built already: none again, and nothing new to save
        assert_eq!(b.prewarm(&g.device, &list), 0);
        assert!(b.unsaved_since().is_none());
    }

    #[test]
    fn gpu_draws() {
        let Some(g) = gpu() else { return };
        let mut cache = PipelineCache::new(&g.device, PolygonOffset::default());
        let mut samplers = SamplerCache::new();
        let bg = [CLEAR[0], CLEAR[1], CLEAR[2]];

        for samples in [1, 4] {
            let mut run = |draws: &[Draw]| render(&g, &mut cache, &mut samplers, samples, draws);
            let center = |img: Vec<[f32; 4]>| px(&img, W / 2, H / 2);
            let tag = |s: &str| format!("{s} x{samples}");

            // opaque: t0 * vertex colour
            let mut d = draw(GLS_DEPTHMASK_TRUE, [255, 128, 0, 255]);
            d.color = [128, 128, 128, 255];
            assert_rgb(center(run(&[d])), [B, B * B, 0.0], &tag("opaque"));

            // additive
            let d = draw(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE, [128, 64, 0, 255]);
            assert_rgb(center(run(&[d])), [0.25 + B, 0.25 + Q, 0.25], &tag("additive"));

            // alpha blend
            let d = draw(GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, [255, 255, 0, 128]);
            let v = 0.25 * (1.0 - B) + B;
            assert_rgb(center(run(&[d])), [v, v, 0.25 * (1.0 - B)], &tag("blend"));

            // filter (lightmap pass)
            let d = draw(GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO, [128, 255, 0, 255]);
            assert_rgb(center(run(&[d])), [0.25 * B, 0.25, 0.0], &tag("filter"));

            // multitexture
            let mut d = draw(GLS_DEPTHMASK_TRUE, [255, 128, 64, 255]);
            d.tex_env = TexEnv::Modulate;
            d.t1 = [128, 128, 255, 255];
            assert_rgb(center(run(&[d])), [B, B * B, Q], &tag("mt modulate"));
            let mut d = draw(GLS_DEPTHMASK_TRUE, [128, 64, 0, 255]);
            d.tex_env = TexEnv::Add;
            d.t1 = [64, 64, 64, 255];
            assert_rgb(center(run(&[d])), [B + Q, Q + Q, Q], &tag("mt add"));
            let mut d = draw(GLS_DEPTHMASK_TRUE, [200, 200, 200, 255]);
            d.tex_env = TexEnv::Add;
            d.t1 = [200, 200, 200, 255];
            assert_rgb(center(run(&[d])), [1.0, 1.0, 1.0], &tag("mt add clamps"));
            let mut d = draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]);
            d.tex_env = TexEnv::Decal;
            d.t1 = [0, 0, 255, 128];
            assert_rgb(center(run(&[d])), [1.0 - B, 0.0, B], &tag("mt decal"));
            let mut d = draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]);
            d.tex_env = TexEnv::Replace;
            d.t1 = [0, 255, 0, 255];
            assert_rgb(center(run(&[d])), [0.0, 1.0, 0.0], &tag("mt replace"));

            // alpha test
            let red = |bits, a| draw(GLS_DEPTHMASK_TRUE | bits, [255, 0, 0, a]);
            assert_rgb(center(run(&[red(GLS_ATEST_GT_0, 0)])), bg, &tag("atest gt0 discard"));
            assert_rgb(center(run(&[red(GLS_ATEST_GT_0, 1)])), [1.0, 0.0, 0.0], &tag("atest gt0 keep"));
            assert_rgb(center(run(&[red(GLS_ATEST_GE_80, 64)])), bg, &tag("atest ge80 discard"));
            assert_rgb(center(run(&[red(GLS_ATEST_GE_80, 128)])), [1.0, 0.0, 0.0], &tag("atest ge80 keep"));
            assert_rgb(center(run(&[red(GLS_ATEST_LT_80, 200)])), bg, &tag("atest lt80 discard"));
            assert_rgb(center(run(&[red(GLS_ATEST_LT_80, 64)])), [1.0, 0.0, 0.0], &tag("atest lt80 keep"));
            // a discarded fragment writes no depth either
            let mut behind = draw(GLS_DEPTHMASK_TRUE, [0, 255, 0, 255]);
            behind.z = 0.7;
            assert_rgb(center(run(&[red(GLS_ATEST_GE_80, 64), behind])), [0.0, 1.0, 0.0], &tag("atest no depth"));

            // portal clip plane: keep eye x >= 0 (right half)
            let mut d = draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]);
            d.clip_plane = Some([1.0, 0.0, 0.0, 0.0]);
            let img = run(&[d]);
            assert_rgb(px(&img, 1, H / 2), bg, &tag("clip plane left"));
            assert_rgb(px(&img, W - 2, H / 2), [1.0, 0.0, 0.0], &tag("clip plane right"));

            // polygon offset pulls a coplanar decal one depth unit behind in front
            let base = draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]);
            let decal = |offset| {
                let mut d = draw(GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, [0, 0, 255, 255]);
                d.z = 0.5 + 2f32.powi(-24);
                d.polygon_offset = offset;
                d
            };
            assert_rgb(center(run(&[draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]), decal(false)])), [1.0, 0.0, 0.0], &tag("no offset"));
            assert_rgb(center(run(&[base, decal(true)])), [0.0, 0.0, 1.0], &tag("polygon offset"));

            // depth-range hack: the weapon at z 0.9 lands at 0.27 and occludes z 0.5
            let mut weapon = draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]);
            weapon.z = 0.9;
            weapon.depth_range = (0.0, 0.3);
            let world = draw(GLS_DEPTHMASK_TRUE, [0, 255, 0, 255]);
            assert_rgb(center(run(&[weapon, world])), [1.0, 0.0, 0.0], &tag("depth hack"));

            // GLS_DEPTHFUNC_EQUAL and GLS_DEPTHTEST_DISABLE
            let mut eq = draw(GLS_DEPTHFUNC_EQUAL, [0, 255, 0, 255]);
            eq.z = 0.5;
            assert_rgb(center(run(&[draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]), eq])), [0.0, 1.0, 0.0], &tag("depth equal"));
            let mut far = draw(GLS_DEPTHTEST_DISABLE | GLS_DEPTHMASK_TRUE, [0, 0, 255, 255]);
            far.z = 0.9;
            let mut after = draw(GLS_DEPTHMASK_TRUE, [0, 255, 0, 255]);
            after.z = 0.95;
            assert_rgb(center(run(&[far, after])), [0.0, 1.0, 0.0], &tag("depthtest disable writes no depth"));

            // culling: Q3 front faces are clockwise on screen
            for (cull, mirror, ccw, visible) in [
                (CullType::FrontSided, false, false, true),
                (CullType::FrontSided, false, true, false),
                (CullType::FrontSided, true, true, true),
                (CullType::BackSided, false, true, true),
                (CullType::BackSided, false, false, false),
                (CullType::TwoSided, true, false, true),
            ] {
                let mut d = draw(GLS_DEPTHMASK_TRUE, [255, 0, 0, 255]);
                (d.cull, d.mirror, d.ccw) = (cull, mirror, ccw);
                let want = if visible { [1.0, 0.0, 0.0] } else { bg };
                assert_rgb(center(run(&[d])), want, &tag(&format!("cull {cull:?} mirror {mirror} ccw {ccw}")));
            }

            // stencil shadows: the volume passes write no colour; NOTEQUAL 0
            // darkens where the count is left non-zero
            let vol = |mode, clip: Option<[f32; 4]>, z| {
                let mut d = draw(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ZERO, [255, 0, 0, 255]);
                (d.stencil, d.clip_plane, d.z) = (mode, clip, z);
                d
            };
            let mut finish = draw(GLS_DEPTHMASK_TRUE | GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ZERO, [255, 255, 255, 255]);
            finish.color = [153, 153, 153, 255];
            finish.stencil = StencilMode::NotZero;
            finish.z = 0.1;
            let dark = [CLEAR[0] * 0.6, CLEAR[1] * 0.6, CLEAR[2] * 0.6];
            let right = Some([1.0, 0.0, 0.0, 0.0]);
            let img = run(&[vol(StencilMode::ShadowIncr, right, 0.5), finish]);
            assert_rgb(px(&img, 1, H / 2), bg, &tag("stencil outside"));
            assert_rgb(px(&img, W - 2, H / 2), dark, &tag("stencil incr"));
            let img = run(&[vol(StencilMode::ShadowIncr, None, 0.5), vol(StencilMode::ShadowDecr, None, 0.5), finish]);
            assert_rgb(px(&img, W / 2, H / 2), bg, &tag("stencil incr decr"));
            // decrementing at 0 saturates: decr then incr leaves 1
            let img = run(&[vol(StencilMode::ShadowDecr, None, 0.5), vol(StencilMode::ShadowIncr, None, 0.5), finish]);
            assert_rgb(px(&img, W / 2, H / 2), dark, &tag("stencil decr saturates"));
            // a volume behind the scene (depth fail) keeps the count
            let wall = draw(GLS_DEPTHMASK_TRUE, [0, 255, 0, 255]);
            let img = run(&[wall, vol(StencilMode::ShadowIncr, None, 0.7), finish]);
            assert_rgb(px(&img, W / 2, H / 2), [0.0, 1.0, 0.0], &tag("stencil depth fail"));
            let img = run(&[wall, vol(StencilMode::ShadowIncr, None, 0.3), finish]);
            assert_rgb(px(&img, W / 2, H / 2), [0.0, 0.6, 0.0], &tag("stencil depth pass"));

            // r_showtris line mode: must build and draw without validation errors
            let d = draw(GLS_POLYMODE_LINE | GLS_DEPTHMASK_TRUE, [255, 255, 255, 255]);
            run(&[d]);
        }
        assert!(cache.len() > 20, "{} pipelines", cache.len());
        assert_eq!(samplers.len(), 1);

        // a changed polygon offset flushes the cache
        cache.set_polygon_offset(PolygonOffset { factor: -2.0, units: -4.0 });
        assert!(cache.is_empty());
    }
}
