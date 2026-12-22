//! Drawing a finished tessellator batch: the stage iterators of
//! `tr_shade.c` (`RB_StageIteratorGeneric`, `..._VertexLitTexture`,
//! `..._LightmappedMultitexture`), `RB_FogPass`, `ProjectDlightTexture`
//! and `DrawTris`, recording into the [`Frame`] instead of calling GL.
//!
//! The vertex math is the front end's (`rb_deform_tess_geometry`,
//! `compute_colors`, `compute_tex_coords`, `rb_calc_*`, tr_shade_calc);
//! each stage's result is copied into the frame's vertex buffer as
//! [`StageVertex`]es, and the batch's indexes are recorded once and shared
//! by its stages (`glDrawElements( tess.indexes )` for every pass).
//!
//! The sky iterator is in [`crate::sky`], the stencil shadow volumes in
//! [`crate::shadows`].
//!
//! Our extension, the modern lighting of [`crate::lighting`] (all off by
//! default, and then nothing here differs from retail):
//!
//! - `r_dlightMode 1` replaces `ProjectDlightTexture` with
//!   [`WgpuTessSink::per_pixel_dlights`]: per affecting dlight, the
//!   triangles inside its footprint's box are drawn again by the lit
//!   pipeline, blended and depth-tested as retail's pass is, on the same
//!   surfaces (`tess_needs_dlights`, not `SURF_NODLIGHT` or sky). The
//!   normal map and the gloss come from the first non-lightmap texture of
//!   the shader ([`albedo_stage`]) with that stage's texture coordinates.
//! - `r_deluxeLight` / `r_specular` add [`WgpuTessSink::static_pass`]
//!   right after each opaque lightmap-times-diffuse draw (the collapsed
//!   multitexture stage of `DrawMultitextured`, or the lightmapped
//!   multitexture iterator), with a light-grid direction per vertex.
//! - `r_specular` adds [`WgpuTessSink::model_specular`] right after each
//!   opaque `rgbGen lightingDiffuse` stage of an entity.
//! - `r_sunShadows` ([`crate::shadowmap`]) records the first stage of each
//!   opaque entity batch as a shadow caster
//!   (`WgpuTessSink::shadow_caster`), and adds a receiver pass right
//!   after each opaque lightmap stage
//!   (`WgpuTessSink::shadow_receive_world`) and each model diffuse stage
//!   (`WgpuTessSink::shadow_receive_model`).

use std::cell::RefCell;
use std::rc::Rc;

use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_renderer::qgl::{GL_MODULATE, GL_REPLACE};
use q3_renderer::{
    ColorGen, CullType, EntityRef, FUNCTABLE_SIZE, FUNCTABLE_SIZE2, FogPass, GLS_ATEST_GE_80, GLS_ATEST_GT_0, GLS_ATEST_LT_80, GLS_DSTBLEND_BITS, GLS_SRCBLEND_BITS, GLS_DEFAULT, GLS_DEPTHFUNC_EQUAL, GLS_DEPTHMASK_TRUE, GLS_DSTBLEND_ONE,
    GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, GLS_POLYMODE_LINE, GLS_SRCBLEND_DST_COLOR, GLS_SRCBLEND_ONE, GLS_SRCBLEND_SRC_ALPHA, ImageIndex,
    SHADER_MAX_INDEXES, StageIterator, TessSink, TrRenderer, sort,
};
use q3_shared::com_printf;
use q3_shared::math::Vec3;
use q3_shared::surfaceflags::{SURF_NODLIGHT, SURF_SKY};
use q3_shared::tr_types::{RF_DEPTHHACK, RF_FIRST_PERSON};

use crate::frame::{Frame, TexBinding};
use crate::lighting::{self, LightingSettings};
use crate::normalmap::wants_normal_map;
use crate::pipelines::{LitKey, LitPass, LitVertex, PipelineKey, SamplerKey, StageVertex, TargetFormats, TexEnv, validate_blend_bits};
use crate::textures::NORMAL_MAP_BIT;

/// `GLHW_PERMEDIA2` of `glHardwareType_t`.
const GLHW_PERMEDIA2: i32 = 4;

/// The [`TessSink`] of the wgpu renderer: records each batch's draws into
/// the frame it shares with the [`WgpuBackend`](crate::WgpuBackend).
pub struct WgpuTessSink {
    frame: Rc<RefCell<Frame>>,
    /// `ProjectDlightTexture` scratch: `texCoordsArray`, `colorArray`,
    /// `clipBits`, `hitIndexes`.
    dlight_tex_coords: Vec<[f32; 2]>,
    dlight_colors: Vec<[u8; 4]>,
    dlight_clip_bits: Vec<u8>,
    pub(crate) dlight_hit_indexes: Vec<u32>,
    /// The lighting settings of the batch (our extension).
    lit: LightingSettings,
    /// Lit pass scratch: its vertexes and the light grid per vertex.
    pub(crate) lit_vertices: Vec<LitVertex>,
    pub(crate) grid: Vec<([f32; 3], f32)>,
}

/// Where a stage's vertex attributes come from.
#[derive(Clone, Copy)]
enum Source {
    /// `tess.svars.texcoords[0]`, `[1]` and `tess.svars.colors`
    /// (`RB_StageIteratorGeneric`, `RB_FogPass`).
    Svars,
    /// `tess.texCoords[i][0]`, `[1]` and `tess.svars.colors`
    /// (`RB_StageIteratorVertexLitTexture`).
    TessTexCoordsSvarsColors,
    /// `tess.texCoords[i][0]`, `[1]` and `tess.constantColor255`
    /// (`RB_StageIteratorLightmappedMultitexture`).
    TessTexCoordsWhite,
}

/// `GL_Bind`: `image` (the default image if invalid; the dlight image
/// with `r_nobind`) sampled as its upload asks.
pub(crate) fn bind(tr: &mut TrRenderer, frame: &Frame, image: ImageIndex) -> TexBinding {
    let mut image = if image < tr.tr.images.len() {
        image
    } else {
        com_printf!("WARNING: GL_Bind: NULL image\n");
        tr.tr.default_image
    };
    if tr.cvars.r_nobind.integer() != 0 && tr.tr.dlight_image < tr.tr.images.len() {
        // performance evaluation option
        image = tr.tr.dlight_image;
    }
    let frame_count = tr.tr.frame_count;
    let Some(img) = tr.tr.images.get_mut(image) else {
        return TexBinding { image, sampler: SamplerKey::default() };
    };
    img.frame_used = frame_count;
    TexBinding { image, sampler: SamplerKey::for_image(img.wrap_clamp_mode, img.mipmap, frame.texture_mode, frame.anisotropy) }
}

/// `GL_Bind` of a possibly NULL image.
pub(crate) fn bind_opt(tr: &mut TrRenderer, frame: &Frame, image: Option<ImageIndex>) -> TexBinding {
    match image {
        Some(i) => bind(tr, frame, i),
        None => {
            com_printf!("WARNING: GL_Bind: NULL image\n");
            bind(tr, frame, tr.tr.default_image)
        }
    }
}

/// `R_BindAnimatedImage`: the image of bundle `unit` of stage `stage` of
/// `tess.shader` for `tess.shaderTime`.
///
/// ioq3 fix: the frame index is computed in 64 bits and wrapped without a
/// negative modulus. `videoMap` bundles bind their scratch image
/// (`image[0]`), which `RE_UploadCinematic` fills.
fn bind_animated_image(tr: &mut TrRenderer, frame: &Frame, stage: usize, unit: usize) -> TexBinding {
    let bundle = &tr.tr.shaders[tr.tess.shader].stages[stage].bundle[unit];
    if bundle.is_video_map || bundle.num_image_animations <= 1 {
        let image = bundle.image[0];
        return bind_opt(tr, frame, image);
    }

    // it is necessary to do this messy calc to make sure animations line up
    // exactly with waveforms of the same frequency
    let mut index = (tr.tess.shader_time * bundle.image_animation_speed as f64 * FUNCTABLE_SIZE as f64) as i64;
    index >>= FUNCTABLE_SIZE2;
    if index < 0 {
        index = 0; // may happen with shader time offsets
    }
    let n = bundle.num_image_animations.min(bundle.image.len()) as i64;
    index %= n;
    let image = bundle.image[index as usize];
    bind_opt(tr, frame, image)
}

/// `GL_State`'s ERR_DROP for invalid blend bits.
fn check_state(state_bits: u32) -> Q3Result<()> {
    if let Err(e) = validate_blend_bits(state_bits) {
        drop_error!("{e}");
    }
    Ok(())
}

/// The pipeline of a draw: `GL_State( state_bits )`, `GL_Cull( cull )`
/// (with the view's mirror flip), the polygon offset, the env of unit 1
/// and the portal clip plane of the current view.
pub(crate) fn key(tr: &TrRenderer, frame: &Frame, state_bits: u32, cull: CullType, polygon_offset: bool, tex_env: TexEnv) -> PipelineKey {
    PipelineKey::new(state_bits, cull, tr.back_end.view_parms.is_mirror, polygon_offset, tex_env, frame.clip_plane, frame.targets)
}

/// `glDrawElements( tess.indexes )`: the batch's indexes in the frame,
/// recorded on first use.
fn batch_indices(tr: &TrRenderer, frame: &mut Frame) -> (u32, u32) {
    if let Some(b) = frame.batch_indices {
        return b;
    }
    let n = tr.tess.num_indexes.min(SHADER_MAX_INDEXES);
    let b = frame.push_indices(&tr.tess.indexes[..n]);
    frame.batch_indices = Some(b);
    b
}

/// The batch's positions for the motion vectors ([`crate::motion`]): a
/// depth-writing batch of a scene entity in the main view, not the
/// first-person weapon.
fn record_motion(tr: &TrRenderer, frame: &mut Frame) {
    if !frame.motion.recording || tr.tess.current_stage_iterator == StageIterator::Sky {
        return;
    }
    let EntityRef::Scene(index) = tr.back_end.current_entity else { return };
    let e = &tr.entity(tr.back_end.current_entity).e;
    if e.renderfx & (RF_DEPTHHACK | RF_FIRST_PERSON) != 0 {
        return;
    }
    let sh = &tr.tr.shaders[tr.tess.shader];
    if !sh.stages.first().is_some_and(|s| s.state_bits & GLS_DEPTHMASK_TRUE != 0) || tr.tess.num_indexes == 0 {
        return;
    }
    let entity = frame.motion.entity_slot(index, e);
    let t = &*tr.tess;
    let base = frame.push_vertices((0..t.num_vertexes).map(|i| StageVertex { position: [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]], tc0: [0.0; 2], tc1: [0.0; 2], color: [0; 4] }));
    let (first_index, index_count) = batch_indices(tr, frame);
    frame.motion.batches.push(crate::motion::MotionBatch { first_index, index_count, base_vertex: base, entity });
}

/// The batch's vertexes with the stage's texture coordinates and colours.
fn push_stage_vertices(tr: &TrRenderer, frame: &mut Frame, src: Source) -> i32 {
    let t = &*tr.tess;
    let n = t.num_vertexes;
    let pos = |i: usize| [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]];
    match src {
        Source::Svars => frame.push_vertices((0..n).map(|i| StageVertex {
            position: pos(i),
            tc0: t.svars.texcoords[0][i],
            tc1: t.svars.texcoords[1][i],
            color: t.svars.colors[i],
        })),
        Source::TessTexCoordsSvarsColors => frame.push_vertices((0..n).map(|i| StageVertex {
            position: pos(i),
            tc0: t.tex_coords[i][0],
            tc1: t.tex_coords[i][1],
            color: t.svars.colors[i],
        })),
        Source::TessTexCoordsWhite => frame.push_vertices((0..n).map(|i| StageVertex {
            position: pos(i),
            tc0: t.tex_coords[i][0],
            tc1: t.tex_coords[i][1],
            color: t.constant_color255[i],
        })),
    }
}

/// `tess.dlightBits && tess.shader->sort <= SS_OPAQUE`.
fn tess_needs_dlights(tr: &TrRenderer) -> bool {
    tr.tess.dlight_bits != 0 && tr.tr.shaders[tr.tess.shader].sort <= sort::SS_OPAQUE
}

/// `tess.fogNum && tess.shader->fogPass`.
fn tess_needs_fog_pass(tr: &TrRenderer) -> bool {
    tr.tess.fog_num != 0 && tr.tr.shaders[tr.tess.shader].fog_pass != FogPass::None
}

/// The packed fog color of `tess.fog_num` (`fog->colorInt`).
fn tess_fog_color(tr: &TrRenderer) -> [u8; 4] {
    tr.tr.world.as_deref().and_then(|w| w.fogs.get(tr.tess.fog_num as usize)).map(|f| f.color_int.to_le_bytes()).unwrap_or([0; 4])
}

/// Appends lit vertexes (our extension) as pairs of [`StageVertex`]
/// slots from an even slot; returns their base vertex in 64-byte units
/// (see the lit passes in [`crate::pipelines`]).
pub(crate) fn push_lit_vertices(frame: &mut Frame, verts: &[LitVertex]) -> i32 {
    if frame.vertices.len() % 2 == 1 {
        frame.vertices.push(StageVertex::default());
    }
    let base = frame.vertices.len() / 2;
    frame.vertices.extend_from_slice(bytemuck::cast_slice::<LitVertex, StageVertex>(verts));
    base as i32
}

/// A normal as `Snorm8x4`.
pub(crate) fn snorm_normal(n: [f32; 4]) -> [i8; 4] {
    let s = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [s(n[0]), s(n[1]), s(n[2]), 0]
}

/// The stage and bundle of the shader's albedo for the per-pixel dlights:
/// the first texture that is not a lightmap or an environment map (the
/// diffuse of a collapsed lightmap stage is bundle 0, as
/// `CollapseMultitexture` puts the lightmap in bundle 1).
fn albedo_stage(tr: &TrRenderer) -> Option<(usize, usize)> {
    let sh = &tr.tr.shaders[tr.tess.shader];
    for (s, st) in sh.stages.iter().enumerate() {
        for (b, bd) in st.bundle.iter().enumerate().take(2) {
            if bd.image[0].is_some() && !bd.is_lightmap && !bd.vertex_lightmap && bd.tc_gen != q3_renderer::TexCoordGen::EnvironmentMapped {
                return Some((s, b));
            }
        }
    }
    None
}

/// The normal map of `tex` (same sampler) when `r_normalMapping` made one
/// for its image.
fn normal_binding(tr: &TrRenderer, lit: &LightingSettings, tex: TexBinding) -> Option<TexBinding> {
    if !lit.normal_mapping {
        return None;
    }
    let img = tr.tr.images.get(tex.image)?;
    wants_normal_map(img).then_some(TexBinding { image: tex.image | NORMAL_MAP_BIT, sampler: tex.sampler })
}

/// The [`LitKey`] of a pass.
fn lit_key(lit: &LightingSettings, pass: LitPass, normal_map: bool) -> LitKey {
    LitKey {
        pass,
        normal_map,
        specular: lit.specular,
        deluxe: lit.deluxe && pass == LitPass::Static,
        specular_scale: (lit.specular_scale * 1000.0).round() as u16,
        dlight_shadow: false,
        env: false,
    }
}

/// One pipeline of each shader variant the stage code can ask for under
/// `lit`, drawn into `targets` (our extension): the stages (`TEX_ENV`,
/// `ATEST`), and the static, model specular, dlight and sun shadow passes
/// with and without the reflection probes (`env_reflect`), each with and
/// without a portal's clip plane. The renderer builds them when it starts,
/// behind the loading screen: a variant first seen mid-game compiles its
/// shader then, which costs 100–400 ms when the driver's shader cache is
/// cold (the portal of a teleporter showing the static pass with the
/// probes, after a new build or a reboot). A pipeline that differs from
/// these only in state (blending, culling) reuses the compiled shader and
/// builds in about a millisecond.
pub(crate) fn shader_variant_keys(lit: &LightingSettings, env_reflect: bool, targets: TargetFormats) -> Vec<PipelineKey> {
    let normals: &[bool] = if lit.normal_mapping { &[false, true] } else { &[false] };
    let envs: &[bool] = if env_reflect { &[false, true] } else { &[false] };
    let shadows: &[bool] = if lit.dlight_shadows > 0 { &[false, true] } else { &[false] };
    let mut keys = Vec::new();
    for clip_plane in [false, true] {
        let base = |bits: u32| PipelineKey::new(bits, CullType::FrontSided, false, false, TexEnv::None, clip_plane, targets);
        for tex_env in [TexEnv::None, TexEnv::Modulate, TexEnv::Add, TexEnv::Decal, TexEnv::Replace] {
            for atest in [0, GLS_ATEST_GT_0, GLS_ATEST_LT_80, GLS_ATEST_GE_80] {
                keys.push(PipelineKey::new(GLS_DEPTHMASK_TRUE | atest, CullType::FrontSided, false, false, tex_env, clip_plane, targets));
            }
        }
        for &normal in normals {
            if lit.static_pass() {
                for &env in envs {
                    keys.push(base(GLS_DEPTHFUNC_EQUAL).with_lit(LitKey { env, ..lit_key(lit, LitPass::Static, normal) }));
                }
            }
            if lit.specular {
                for &env in envs {
                    let bits = GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL;
                    keys.push(base(bits).with_lit(LitKey { env, ..lit_key(lit, LitPass::ModelSpecular, normal) }));
                }
            }
            if lit.per_pixel_dlights {
                for &dlight_shadow in shadows {
                    for bits in [GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL, GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL] {
                        keys.push(base(bits).with_lit(LitKey { dlight_shadow, ..lit_key(lit, LitPass::Dlight, normal) }));
                    }
                }
            }
        }
        if lit.sun_shadows > 0 {
            for pass in [LitPass::ShadowWorld, LitPass::ShadowModel] {
                keys.push(base(GLS_DEPTHFUNC_EQUAL).with_lit(LitKey { pass, ..LitKey::default() }));
            }
        }
    }
    keys
}

/// True for stage state without blending.
pub(crate) fn opaque_stage(state_bits: u32) -> bool {
    state_bits & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS) == 0
}

/// Whether stage `stage` (just drawn, its lightmap in bundle `bundle`) is
/// an opaque lightmap stage of an opaque shader: the sun shadow's world
/// receivers (our extension, [`crate::shadowmap`]).
fn wants_shadow_receive(tr: &TrRenderer, stage: usize, bundle: usize) -> bool {
    let sh = &tr.tr.shaders[tr.tess.shader];
    let st = &sh.stages[stage];
    tr.cvars.r_lightmap.integer() == 0
        && sh.sort <= sort::SS_OPAQUE
        && opaque_stage(st.state_bits)
        && st.bundle[bundle].is_lightmap
        && st.bundle[bundle].image[0].is_some()
}

/// Whether the stage just drawn is an opaque `rgbGen lightingDiffuse`
/// stage of an entity (the model specular and the sun shadow's model
/// receivers).
fn model_diffuse_stage(tr: &TrRenderer, stage: usize) -> bool {
    let st = &tr.tr.shaders[tr.tess.shader].stages[stage];
    st.rgb_gen == ColorGen::LightingDiffuse
        && opaque_stage(st.state_bits)
        && tr.tr.shaders[tr.tess.shader].sort <= sort::SS_OPAQUE
        && matches!(tr.back_end.current_entity, EntityRef::Scene(_))
}

/// How much brighter than white the shader's light makes a self-lit
/// stage: `log10(q3map_surfacelight) / 4`, between 0.5 and 1.25 (lava's
/// 150 about half of a ceiling lamp's 10000; the compiler scales the light
/// by the area too, so this is only a hint).
fn surface_light_weight(surface_light: f32) -> f32 {
    (surface_light.max(1.0).log10() / 4.0).clamp(0.5, 1.25)
}

/// The colour scale of stage `stage` (our extension, stage.wgsl's
/// `u.emissive`, [`Frame::draw_scaled`]): `1 + gain * weight` for the self-lit stages of a shader
/// with `q3map_surfacelight` (not a sky): its additive stages that are not
/// lightmaps (the glow over a lamp's lit texture: `blendFunc GL_ONE
/// GL_ONE`), and in a shader without a lightmap (lava, flames) its stages
/// that are opaque or additive and not lit by the vertexes or the light
/// grid. Lamps and lava then go above white in the HDR scene, so bloom
/// picks them up and the tone curve keeps them bright. 1 for the rest and
/// while `gain` ([`Frame::emissive`]) is 0. The light they give is in the
/// lightmaps already (q3map's surface lights), so it lights nothing more.
pub(crate) fn emissive_scale(tr: &TrRenderer, frame: &Frame, stage: usize) -> f32 {
    let gain = frame.emissive;
    let sh = &tr.tr.shaders[tr.tess.shader];
    if gain <= 0.0 || sh.surface_light <= 0.0 || sh.is_sky {
        return 1.0;
    }
    let st = &sh.stages[stage];
    let lightmap = |st: &q3_renderer::ShaderStage| st.bundle.iter().any(|b| b.is_lightmap || b.vertex_lightmap);
    if lightmap(st) || st.bundle[0].tc_gen == q3_renderer::TexCoordGen::EnvironmentMapped {
        return 1.0;
    }
    let blend = st.state_bits & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS);
    let additive = blend == GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE;
    let unlit = !sh.stages.iter().any(lightmap)
        && (blend == 0 || additive)
        && matches!(st.rgb_gen, ColorGen::Identity | ColorGen::IdentityLighting | ColorGen::Waveform | ColorGen::Const);
    if additive || unlit {
        1.0 + gain * surface_light_weight(sh.surface_light)
    } else {
        1.0
    }
}

/// Whether stage `stage` (just drawn) gets the static pass: an opaque
/// lightmap-times-diffuse stage of an opaque shader.
fn wants_static_pass(tr: &TrRenderer, lit: &LightingSettings, stage: usize, env: u32) -> bool {
    let sh = &tr.tr.shaders[tr.tess.shader];
    let st = &sh.stages[stage];
    lit.static_pass()
        && tr.cvars.r_lightmap.integer() == 0
        && env == GL_MODULATE
        && sh.sort <= sort::SS_OPAQUE
        && opaque_stage(st.state_bits)
        && st.bundle[1].is_lightmap
        && st.bundle[1].image[0].is_some()
        && !st.bundle[0].is_lightmap
}

impl WgpuTessSink {
    /// A sink recording into `frame`.
    pub fn new(frame: Rc<RefCell<Frame>>) -> WgpuTessSink {
        WgpuTessSink {
            frame,
            dlight_tex_coords: Vec::new(),
            dlight_colors: Vec::new(),
            dlight_clip_bits: Vec::new(),
            dlight_hit_indexes: Vec::new(),
            lit: LightingSettings::default(),
            lit_vertices: Vec::new(),
            grid: Vec::new(),
        }
    }

    /// `RB_IterateStagesGeneric`.
    fn iterate_stages_generic(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool) -> Q3Result<()> {
        let sh = &tr.tr.shaders[tr.tess.shader];
        let (num_stages, cull, multitexture_env) = (sh.stages.len(), sh.cull_type, sh.multitexture_env);
        for stage in 0..num_stages {
            tr.compute_colors(stage);
            tr.compute_tex_coords(stage);

            let st = &tr.tr.shaders[tr.tess.shader].stages[stage];
            let multi = st.bundle[1].image[0].is_some();
            let vertex_lightmap = st.bundle[0].vertex_lightmap;
            let is_lightmap = st.bundle[0].is_lightmap || st.bundle[1].is_lightmap;
            let state_bits = st.state_bits;
            check_state(state_bits)?;
            let r_lightmap = tr.cvars.r_lightmap.integer() != 0;

            let base = push_stage_vertices(tr, frame, Source::Svars);
            let indices = batch_indices(tr, frame);
            if multi {
                // DrawMultitextured
                let env = if r_lightmap { GL_REPLACE } else { multitexture_env };
                let Some(tex_env) = TexEnv::from_gl(env) else {
                    drop_error!("GL_TexEnv: invalid env '{env}' passed");
                };
                let t0 = bind_animated_image(tr, frame, stage, 0);
                let t1 = bind_animated_image(tr, frame, stage, 1);
                let k = key(tr, frame, state_bits, cull, polygon_offset, tex_env);
                frame.draw_scaled(k, t0, Some(t1), indices, base, emissive_scale(tr, frame, stage));
                if stage == 0 {
                    self.shadow_caster(tr, frame, base, indices, t0, state_bits);
                    self.dlight_caster(tr, frame, base, indices, t0, state_bits);
                    self.reflector(tr, frame, base, indices, state_bits);
                }
                if wants_static_pass(tr, &self.lit, stage, env) {
                    self.static_pass(tr, frame, t0, t1, true, cull, polygon_offset);
                }
                if frame.shadow.current.is_some() && env == GL_MODULATE && wants_shadow_receive(tr, stage, 1) {
                    self.shadow_receive_world(tr, frame, t1, &|tr, i| tr.tess.svars.texcoords[1][i], cull, polygon_offset);
                }
            } else {
                let cv = &tr.cvars;
                let t0 = if vertex_lightmap
                    && ((cv.r_vertex_light.integer() != 0 && cv.r_ui_full_screen.integer() == 0) || tr.gl_config.hardware_type == GLHW_PERMEDIA2)
                    && r_lightmap
                {
                    bind(tr, frame, tr.tr.white_image)
                } else {
                    bind_animated_image(tr, frame, stage, 0)
                };
                let k = key(tr, frame, state_bits, cull, polygon_offset, TexEnv::None);
                frame.draw_scaled(k, t0, None, indices, base, emissive_scale(tr, frame, stage));
                if stage == 0 {
                    self.shadow_caster(tr, frame, base, indices, t0, state_bits);
                    self.dlight_caster(tr, frame, base, indices, t0, state_bits);
                    self.reflector(tr, frame, base, indices, state_bits);
                }
                if self.lit.specular && model_diffuse_stage(tr, stage) {
                    self.model_specular(tr, frame, t0, cull, polygon_offset);
                }
                if frame.shadow.current.is_some() {
                    if model_diffuse_stage(tr, stage) {
                        self.shadow_receive_model(tr, frame, cull, polygon_offset);
                    } else if wants_shadow_receive(tr, stage, 0) {
                        self.shadow_receive_world(tr, frame, t0, &|tr, i| tr.tess.svars.texcoords[0][i], cull, polygon_offset);
                    }
                }
            }
            // allow skipping out to show just lightmaps during development
            if r_lightmap && (is_lightmap || vertex_lightmap) {
                break;
            }
        }
        Ok(())
    }

    /// `ProjectDlightTexture`: dynamic lighting with another rendering
    /// pass, additive with `tr.dlightImage` over the triangles the light
    /// reaches.
    ///
    /// ioq3 fix: with `r_dlightBacks 0`, vertexes facing away from the
    /// light are fully clipped (the default 1 behaves as retail).
    fn project_dlight_texture(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool) -> Q3Result<()> {
        let num_dlights = tr.back_end.refdef.num_dlights;
        if num_dlights == 0 {
            return Ok(());
        }
        let nv = tr.tess.num_vertexes;
        self.dlight_tex_coords.resize(nv.max(self.dlight_tex_coords.len()), [0.0; 2]);
        self.dlight_colors.resize(nv.max(self.dlight_colors.len()), [0; 4]);
        self.dlight_clip_bits.resize(nv.max(self.dlight_clip_bits.len()), 0);
        let dlight_backs = tr.cvars.r_dlight_backs.integer() != 0;
        let cull = tr.tr.shaders[tr.tess.shader].cull_type;

        for l in 0..num_dlights {
            if tr.tess.dlight_bits & (1 << l) == 0 {
                continue; // this surface definitely doesn't have any of this light
            }
            let Some(&dl) = tr.back_end_data.dlights.get(tr.back_end.refdef.first_dlight + l) else { break };
            let origin = dl.transformed;
            let radius = dl.radius;
            let scale = 1.0f32 / radius;
            let float_color = [dl.color[0] * 255.0, dl.color[1] * 255.0, dl.color[2] * 255.0];

            for i in 0..nv {
                let xyz = tr.tess.xyz[i];
                let mut dist = origin - Vec3::new(xyz[0], xyz[1], xyz[2]);
                let mut clip = 0u8;
                let modulate;

                tr.back_end.pc.c_dlight_vertexes += 1;

                let tc = &mut self.dlight_tex_coords[i];
                tc[0] = 0.5f32 + dist[0] * scale;
                tc[1] = 0.5f32 + dist[1] * scale;

                let n = tr.tess.normal[i];
                if !dlight_backs && dist[0] * n[0] + dist[1] * n[1] + dist[2] * n[2] < 0.0 {
                    clip = 63;
                    modulate = 0.0f32;
                } else {
                    if tc[0] < 0.0 {
                        clip |= 1;
                    } else if tc[0] > 1.0 {
                        clip |= 2;
                    }
                    if tc[1] < 0.0 {
                        clip |= 4;
                    } else if tc[1] > 1.0 {
                        clip |= 8;
                    }
                    // modulate the strength based on the height and color
                    if dist[2] > radius {
                        clip |= 16;
                        modulate = 0.0;
                    } else if dist[2] < -radius {
                        clip |= 32;
                        modulate = 0.0;
                    } else {
                        dist[2] = dist[2].abs();
                        modulate = if dist[2] < radius * 0.5f32 { 1.0 } else { 2.0f32 * (radius - dist[2]) * scale };
                    }
                }
                self.dlight_clip_bits[i] = clip;
                self.dlight_colors[i] = [
                    (float_color[0] * modulate) as i32 as u8,
                    (float_color[1] * modulate) as i32 as u8,
                    (float_color[2] * modulate) as i32 as u8,
                    255,
                ];
            }

            // build a list of triangles that need light
            self.dlight_hit_indexes.clear();
            let ni = tr.tess.num_indexes.min(SHADER_MAX_INDEXES);
            let bits = |x: u32| self.dlight_clip_bits.get(x as usize).copied().unwrap_or(63);
            for tri in tr.tess.indexes[..ni].chunks_exact(3) {
                if bits(tri[0]) & bits(tri[1]) & bits(tri[2]) != 0 {
                    continue; // not lighted
                }
                self.dlight_hit_indexes.extend_from_slice(tri);
            }
            if self.dlight_hit_indexes.is_empty() {
                continue;
            }

            let t = &*tr.tess;
            let (tcs, colors) = (&self.dlight_tex_coords, &self.dlight_colors);
            let base = frame.push_vertices((0..nv).map(|i| StageVertex {
                position: [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]],
                tc0: tcs[i],
                tc1: [0.0; 2],
                color: colors[i],
            }));
            let indices = frame.push_indices(&self.dlight_hit_indexes);
            let t0 = bind(tr, frame, tr.tr.dlight_image);
            // include GLS_DEPTHFUNC_EQUAL so alpha tested surfaces don't add light
            // where they aren't rendered
            let bits = if dl.additive {
                GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            } else {
                GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            };
            let k = key(tr, frame, bits, cull, polygon_offset, TexEnv::None);
            frame.draw(k, t0, None, indices, base);
            let n = self.dlight_hit_indexes.len() as i32;
            tr.back_end.pc.c_total_indexes += n;
            tr.back_end.pc.c_dlight_indexes += n;
        }
        Ok(())
    }

    /// `r_dlightMode 1` (our extension, in place of
    /// `ProjectDlightTexture`): per affecting dlight, the triangles that
    /// may be inside its footprint drawn again by the lit pipeline with the
    /// light's colour times [`dlight_falloff`] (and the bumps and
    /// specular), under retail's state: `GLS_SRCBLEND_DST_COLOR |
    /// GLS_DSTBLEND_ONE`, or `GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE` for
    /// additive dlights, with `GLS_DEPTHFUNC_EQUAL`. Its colour is retail's
    /// too, so a light is as bright as retail's.
    ///
    /// World batches take every dlight of the view, not only their
    /// `dlightBits`: the front end marks a world surface with the dlights
    /// of the first BSP leaf it is found in (`R_RecursiveWorldNode`,
    /// `R_AddWorldSurface`; ioq3 alike), so a surface spanning leaves can
    /// miss a light that reaches it, and retail's light then stops at the
    /// surface's edge. Lighting every surface in reach removes those
    /// cut-offs (and so can light a little more of a scene than retail;
    /// with only the `dlightBits` the footprint matches retail's within a
    /// few percent). The per-vertex box test below, the footprint's
    /// extent, culls the triangles instead.
    ///
    /// [`dlight_falloff`]: crate::lighting::dlight_falloff
    pub(crate) fn per_pixel_dlights(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool) {
        let num_dlights = tr.back_end.refdef.num_dlights;
        if num_dlights == 0 {
            return;
        }
        let nv = tr.tess.num_vertexes;
        self.dlight_clip_bits.resize(nv.max(self.dlight_clip_bits.len()), 0);
        let cull = tr.tr.shaders[tr.tess.shader].cull_type;
        let (albedo, tc_bundle) = match albedo_stage(tr) {
            Some((s, b)) => {
                tr.compute_tex_coords(s);
                (bind_animated_image(tr, frame, s, b), Some(b))
            }
            None => (bind(tr, frame, tr.tr.white_image), None),
        };
        let lit = self.lit;
        let normal = normal_binding(tr, &lit, albedo);
        let lit_key = lit_key(&lit, LitPass::Dlight, normal.is_some());
        let view = tr.back_end.ori.view_origin;

        let world = tr.back_end.current_entity == EntityRef::World;
        let mask = if world { -1 } else { tr.tess.dlight_bits };
        // r_dlightShadows: the view's shadowed dlights (world surfaces only:
        // their space is the world's)
        let shadows = frame.dlight.current.filter(|_| world);
        for l in 0..num_dlights {
            if mask & (1 << l) == 0 {
                continue; // this surface definitely doesn't have any of this light
            }
            let Some(&dl) = tr.back_end_data.dlights.get(tr.back_end.refdef.first_dlight + l) else { break };
            let (o, r) = (dl.transformed, dl.radius);
            let extent = [r * lighting::DLIGHT_OUTER, r * lighting::DLIGHT_OUTER, r];
            for i in 0..nv {
                let p = tr.tess.xyz[i];
                let mut clip = 0u8;
                for a in 0..3 {
                    if p[a] < o[a] - extent[a] {
                        clip |= 1 << (2 * a);
                    } else if p[a] > o[a] + extent[a] {
                        clip |= 2 << (2 * a);
                    }
                }
                self.dlight_clip_bits[i] = clip;
            }
            tr.back_end.pc.c_dlight_vertexes += nv as i32;

            // the triangles that may be lit
            self.dlight_hit_indexes.clear();
            let ni = tr.tess.num_indexes.min(SHADER_MAX_INDEXES);
            let bits = |x: u32| self.dlight_clip_bits.get(x as usize).copied().unwrap_or(63);
            for tri in tr.tess.indexes[..ni].chunks_exact(3) {
                if bits(tri[0]) & bits(tri[1]) & bits(tri[2]) != 0 {
                    continue;
                }
                self.dlight_hit_indexes.extend_from_slice(tri);
            }
            if self.dlight_hit_indexes.is_empty() {
                continue;
            }

            // ProjectDlightTexture's floatColor (its modulate is the falloff)
            let c = |v: f32| (v * 255.0).clamp(0.0, 255.0) as u8;
            let color = [c(dl.color[0]), c(dl.color[1]), c(dl.color[2]), 255];
            let slot = shadows.and_then(|v| frame.dlight.views[v].slot(l));
            let tc1 = [slot.map_or(-1.0, |s| s as f32), 0.0];
            let t = &*tr.tess;
            self.lit_vertices.clear();
            self.lit_vertices.extend((0..nv).map(|i| {
                let p = t.xyz[i];
                LitVertex {
                    position: [p[0], p[1], p[2]],
                    tc0: tc_bundle.map_or([0.0; 2], |b| t.svars.texcoords[b][i]),
                    tc1,
                    normal: snorm_normal(t.normal[i]),
                    light: [o[0] - p[0], o[1] - p[1], o[2] - p[2]],
                    light_param: r,
                    color,
                    view: [view[0], view[1], view[2]],
                }
            }));
            let base = push_lit_vertices(frame, &self.lit_vertices);
            let indices = frame.push_indices(&self.dlight_hit_indexes);
            // include GLS_DEPTHFUNC_EQUAL so alpha tested surfaces don't add light
            // where they aren't rendered
            let bits = if dl.additive {
                GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            } else {
                GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            };
            let lit_key = LitKey { dlight_shadow: slot.is_some(), ..lit_key };
            let k = key(tr, frame, bits, cull, polygon_offset, TexEnv::None).with_lit(lit_key);
            frame.draw(k, albedo, normal, indices, base);
            let n = self.dlight_hit_indexes.len() as i32;
            tr.back_end.pc.c_total_indexes += n;
            tr.back_end.pc.c_dlight_indexes += n;
        }
    }

    /// The static pass (our extension: `r_deluxeLight`, `r_specular`)
    /// after a lightmap-times-diffuse draw of `diffuse` and `lightmap`:
    /// `dst * ratio + specular` under `GLS_DEPTHFUNC_EQUAL`, with the
    /// light grid's direction and ambient fraction per vertex
    /// (`R_LightForPoint` at the vertex in world space). `svars` takes the
    /// texture coordinates from `tess.svars` (else `tess.texCoords`).
    fn static_pass(&mut self, tr: &mut TrRenderer, frame: &mut Frame, diffuse: TexBinding, lightmap: TexBinding, svars: bool, cull: CullType, polygon_offset: bool) {
        let nv = tr.tess.num_vertexes;
        let ori = tr.back_end.ori;
        self.grid.clear();
        for i in 0..nv {
            let p = tr.tess.xyz[i];
            let world = ori.origin + ori.axis[0] * p[0] + ori.axis[1] * p[1] + ori.axis[2] * p[2];
            let n = tr.tess.normal[i];
            self.grid.push(match tr.r_light_for_point(world) {
                Some((ambient, directed, dir)) => {
                    let local = [dir.dot(ori.axis[0]), dir.dot(ori.axis[1]), dir.dot(ori.axis[2])];
                    (local, lighting::ambient_fraction(ambient.0, directed.0))
                }
                // no light grid: all ambient, no bump
                None => ([n[0], n[1], n[2]], 1.0),
            });
        }
        let lit = self.lit;
        let normal = normal_binding(tr, &lit, diffuse);
        // the probes' reflection, on the world and on brush models (doors,
        // lifts, platforms: the shader moves their local surface into the
        // world by DrawUniforms::to_world), never in a probe's own face
        let env = frame.env && tr.back_end.refdef.probe_layer.is_none();
        let lit_key = LitKey { env, ..lit_key(&lit, LitPass::Static, normal.is_some()) };
        let view = ori.view_origin;
        let t = &*tr.tess;
        let grid = &self.grid;
        self.lit_vertices.clear();
        self.lit_vertices.extend((0..nv).map(|i| {
            let p = t.xyz[i];
            let (tc0, tc1) = if svars { (t.svars.texcoords[0][i], t.svars.texcoords[1][i]) } else { (t.tex_coords[i][0], t.tex_coords[i][1]) };
            LitVertex {
                position: [p[0], p[1], p[2]],
                tc0,
                tc1,
                normal: snorm_normal(t.normal[i]),
                light: grid[i].0,
                light_param: grid[i].1,
                color: [0; 4],
                view: [view[0], view[1], view[2]],
            }
        }));
        let base = push_lit_vertices(frame, &self.lit_vertices);
        let indices = batch_indices(tr, frame);
        let k = key(tr, frame, GLS_DEPTHFUNC_EQUAL, cull, polygon_offset, TexEnv::None).with_lit(lit_key);
        frame.draw(k, normal.unwrap_or(diffuse), Some(lightmap), indices, base);
    }

    /// The model specular (our extension: `r_specular`) after an opaque
    /// `rgbGen lightingDiffuse` stage of `diffuse`: Blinn-Phong from the
    /// entity's light direction (`R_SetupEntityLighting`'s `lightDir`,
    /// local) coloured by its directed light, added under
    /// `GLS_DEPTHFUNC_EQUAL`.
    ///
    /// With the reflection probes ([`Frame::env`]) the pass also lights
    /// the model from them (`LitKey::env`, lit.wgsl), in world space, so
    /// that the probes' cells and boxes apply: `tc1` and `light_param`
    /// carry the world position, the normal, the light and the view are
    /// the world's, and `color`'s alpha is the entity's ambient light
    /// (its luminance, 0..1), which the probes spread around the model by
    /// direction. The position stays local, drawn by the entity's
    /// modelview like the stage under it: `GLS_DEPTHFUNC_EQUAL` needs the
    /// very same depth.
    fn model_specular(&mut self, tr: &mut TrRenderer, frame: &mut Frame, diffuse: TexBinding, cull: CullType, polygon_offset: bool) {
        let ent = *tr.entity(tr.back_end.current_entity);
        let lit = self.lit;
        let normal = normal_binding(tr, &lit, diffuse);
        let env = frame.env && tr.back_end.refdef.probe_layer.is_none();
        let lit_key = LitKey { env, ..lit_key(&lit, LitPass::ModelSpecular, normal.is_some()) };
        let d = ent.directed_light;
        let c = |v: f32| v.clamp(0.0, 255.0) as u8;
        let color = [c(d[0]), c(d[1]), c(d[2]), 255];
        let ori = tr.back_end.ori;
        // local to world: a direction, and a point
        let rotate = |v: [f32; 3]| -> [f32; 3] {
            let w = ori.axis[0] * v[0] + ori.axis[1] * v[1] + ori.axis[2] * v[2];
            [w[0], w[1], w[2]]
        };
        let place = |v: [f32; 3]| -> [f32; 3] {
            let r = rotate(v);
            [ori.origin[0] + r[0], ori.origin[1] + r[1], ori.origin[2] + r[2]]
        };
        let local_light = [ent.light_dir[0], ent.light_dir[1], ent.light_dir[2]];
        let (light, view) = if env {
            let eye = tr.back_end.view_parms.ori.origin;
            (rotate(local_light), [eye[0], eye[1], eye[2]])
        } else {
            let v = ori.view_origin;
            (local_light, [v[0], v[1], v[2]])
        };
        let a = ent.ambient_light;
        let ambient = c(0.299 * a[0] + 0.587 * a[1] + 0.114 * a[2]);
        let color = if env { [color[0], color[1], color[2], ambient] } else { color };
        let nv = tr.tess.num_vertexes;
        let t = &*tr.tess;
        self.lit_vertices.clear();
        self.lit_vertices.extend((0..nv).map(|i| {
            let p = [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]];
            let n = t.normal[i];
            if env {
                let w = place(p);
                let wn = rotate([n[0], n[1], n[2]]);
                // the shader's to_view is view - position: the world's
                let view = [view[0] - w[0] + p[0], view[1] - w[1] + p[1], view[2] - w[2] + p[2]];
                LitVertex { position: p, tc0: t.svars.texcoords[0][i], tc1: [w[0], w[1]], normal: snorm_normal([wn[0], wn[1], wn[2], 0.0]), light, light_param: w[2], color, view }
            } else {
                LitVertex { position: p, tc0: t.svars.texcoords[0][i], tc1: [0.0; 2], normal: snorm_normal(n), light, light_param: 0.0, color, view }
            }
        }));
        let base = push_lit_vertices(frame, &self.lit_vertices);
        let indices = batch_indices(tr, frame);
        let k = key(tr, frame, GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL, cull, polygon_offset, TexEnv::None).with_lit(lit_key);
        // unit 1: the albedo, the tint of an authored metal's highlight
        frame.draw(k, normal.unwrap_or(diffuse), Some(diffuse), indices, base);
    }

    /// `RB_FogPass`: blends a fog texture on top of everything else.
    fn fog_pass(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool) {
        let color = tess_fog_color(tr);
        let n = tr.tess.num_vertexes;
        tr.tess.svars.colors[..n].fill(color);
        tr.rb_calc_fog_tex_coords(0);

        let t0 = bind(tr, frame, tr.tr.fog_image);
        let sh = &tr.tr.shaders[tr.tess.shader];
        let bits = if sh.fog_pass == FogPass::Equal {
            GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA | GLS_DEPTHFUNC_EQUAL
        } else {
            GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA
        };
        let k = key(tr, frame, bits, sh.cull_type, polygon_offset, TexEnv::None);
        let base = push_stage_vertices(tr, frame, Source::Svars);
        let indices = batch_indices(tr, frame);
        frame.draw(k, t0, None, indices, base);
    }

    /// The dynamic lights and the fog after a batch's stages.
    fn dlights_and_fog(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool, check_surface_flags: bool) -> Q3Result<()> {
        // now do any dynamic lighting needed
        let flags_ok = !check_surface_flags || tr.tr.shaders[tr.tess.shader].surface_flags & (SURF_NODLIGHT | SURF_SKY) == 0;
        if self.lit.per_pixel_dlights {
            // our extension: the world's batches are tested against every
            // dlight (see per_pixel_dlights)
            let world = tr.back_end.current_entity == EntityRef::World && tr.back_end.refdef.num_dlights > 0;
            let opaque = tr.tr.shaders[tr.tess.shader].sort <= sort::SS_OPAQUE;
            if (tess_needs_dlights(tr) || (world && opaque)) && flags_ok {
                self.per_pixel_dlights(tr, frame, polygon_offset);
            }
        } else if tess_needs_dlights(tr) && flags_ok {
            self.project_dlight_texture(tr, frame, polygon_offset)?;
        }
        // now do fog
        if tess_needs_fog_pass(tr) {
            self.fog_pass(tr, frame, polygon_offset);
        }
        Ok(())
    }

    /// `RB_StageIteratorGeneric`.
    pub(crate) fn stage_iterator_generic(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        tr.rb_deform_tess_geometry();
        let polygon_offset = tr.tr.shaders[tr.tess.shader].polygon_offset;
        self.iterate_stages_generic(tr, frame, polygon_offset)?;
        self.dlights_and_fog(tr, frame, polygon_offset, true)
    }

    /// `RB_StageIteratorVertexLitTexture`.
    fn stage_iterator_vertex_lit_texture(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        // compute colors
        tr.rb_calc_diffuse_color();
        let sh = &tr.tr.shaders[tr.tess.shader];
        let (cull, state_bits) = (sh.cull_type, sh.stages.first().map_or(GLS_DEFAULT, |s| s.state_bits));
        check_state(state_bits)?;
        let t0 = bind_animated_image(tr, frame, 0, 0);
        let k = key(tr, frame, state_bits, cull, false, TexEnv::None);
        let base = push_stage_vertices(tr, frame, Source::TessTexCoordsSvarsColors);
        let indices = batch_indices(tr, frame);
        frame.draw(k, t0, None, indices, base);
        self.shadow_caster(tr, frame, base, indices, t0, state_bits);
        if frame.shadow.current.is_some() && !tr.tr.shaders[tr.tess.shader].stages.is_empty() && model_diffuse_stage(tr, 0) {
            self.shadow_receive_model(tr, frame, cull, false);
        }
        self.dlights_and_fog(tr, frame, false, false)
    }

    /// `RB_StageIteratorLightmappedMultitexture`.
    fn stage_iterator_lightmapped_multitexture(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        let cull = tr.tr.shaders[tr.tess.shader].cull_type;
        let tex_env = if tr.cvars.r_lightmap.integer() != 0 { TexEnv::Replace } else { TexEnv::Modulate };
        let t0 = bind_animated_image(tr, frame, 0, 0);
        let t1 = bind_animated_image(tr, frame, 0, 1);
        let k = key(tr, frame, GLS_DEFAULT, cull, false, tex_env);
        let base = push_stage_vertices(tr, frame, Source::TessTexCoordsWhite);
        let indices = batch_indices(tr, frame);
        frame.draw(k, t0, Some(t1), indices, base);
        self.shadow_caster(tr, frame, base, indices, t0, GLS_DEFAULT);
        self.reflector(tr, frame, base, indices, GLS_DEFAULT);
        if wants_static_pass(tr, &self.lit, 0, GL_MODULATE) {
            self.static_pass(tr, frame, t0, t1, false, cull, false);
        }
        if frame.shadow.current.is_some() && wants_shadow_receive(tr, 0, 1) {
            self.shadow_receive_world(tr, frame, t1, &|tr, i| tr.tess.tex_coords[i][1], cull, false);
        }
        self.dlights_and_fog(tr, frame, false, false)
    }

    /// `DrawTris` (`r_showtris`): the batch's triangle outlines in white,
    /// never occluded (depth range 0..0).
    fn draw_tris(&mut self, tr: &mut TrRenderer, frame: &mut Frame) {
        let t0 = bind(tr, frame, tr.tr.white_image);
        let cull = tr.tr.shaders[tr.tess.shader].cull_type;
        let k = key(tr, frame, GLS_POLYMODE_LINE | GLS_DEPTHMASK_TRUE, cull, false, TexEnv::None);
        let t = &*tr.tess;
        let base = frame.push_vertices(
            (0..t.num_vertexes).map(|i| StageVertex { position: [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]], tc0: [0.0; 2], tc1: [0.0; 2], color: [255; 4] }),
        );
        let indices = batch_indices(tr, frame);
        let v = frame.viewport_value();
        frame.set_depth_range(0.0, 0.0);
        frame.draw(k, t0, None, indices, base);
        frame.set_depth_range(v.min_depth, v.max_depth);
    }
}

impl WgpuTessSink {
    /// `DrawNormals` (`r_shownormals`): a white line two units long along
    /// each vertex's normal, never occluded. Each line is a sliver triangle
    /// drawn in line mode (a zero-area one may be culled), two-sided.
    fn draw_normals(&mut self, tr: &mut TrRenderer, frame: &mut Frame) {
        let t0 = bind(tr, frame, tr.tr.white_image);
        let k = key(tr, frame, GLS_POLYMODE_LINE | GLS_DEPTHMASK_TRUE, CullType::TwoSided, false, TexEnv::None);
        let t = &*tr.tess;
        let n = t.num_vertexes;
        let vertex = |p: [f32; 3]| StageVertex { position: p, tc0: [0.0; 2], tc1: [0.0; 2], color: [255; 4] };
        let base = frame.push_vertices((0..n).flat_map(|i| {
            let p = [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]];
            let nv = t.normal[i];
            let q = [p[0] + 2.0 * nv[0], p[1] + 2.0 * nv[1], p[2] + 2.0 * nv[2]];
            // the sliver's third corner, a hair off the tip
            let side = if nv[0].abs() < 0.9 { [0.01, 0.0, 0.0] } else { [0.0, 0.01, 0.0] };
            [vertex(p), vertex(q), vertex([q[0] + side[0], q[1] + side[1], q[2] + side[2]])]
        }));
        let idx: Vec<u32> = (0..3 * n as u32).collect();
        let indices = frame.push_indices(&idx);
        let v = frame.viewport_value();
        frame.set_depth_range(0.0, 0.0);
        frame.draw(k, t0, None, indices, base);
        frame.set_depth_range(v.min_depth, v.max_depth);
    }
}

impl TessSink for WgpuTessSink {
    /// `RB_EndSurface` from the call of the stage iterator on (the checks
    /// and counters are done by the front end).
    fn flush(&mut self, tr: &mut TrRenderer) -> Q3Result<()> {
        let frame = self.frame.clone();
        let mut frame = frame.borrow_mut();
        if tr.tess.shader == tr.tr.shadow_shader {
            // RB_ShadowTessEnd (r_shadows 2); RB_ShadowFinish is at the
            // end of WgpuBackend::rb_render_draw_surf_list
            return self.shadow_tess_end(tr, &mut frame);
        }
        frame.batch_indices = None;
        self.lit = lighting::settings();
        record_motion(tr, &mut frame);
        let r = match tr.tess.current_stage_iterator {
            StageIterator::Generic => self.stage_iterator_generic(tr, &mut frame),
            StageIterator::Sky => self.stage_iterator_sky(tr, &mut frame),
            StageIterator::VertexLitTexture => self.stage_iterator_vertex_lit_texture(tr, &mut frame),
            StageIterator::LightmappedMultitexture => self.stage_iterator_lightmapped_multitexture(tr, &mut frame),
        };
        // draw debugging stuff
        if r.is_ok() && tr.cvars.r_showtris.integer() != 0 && tr.tess.current_stage_iterator != StageIterator::Sky {
            self.draw_tris(tr, &mut frame);
        }
        if r.is_ok() && tr.cvars.r_shownormals.integer() != 0 {
            self.draw_normals(tr, &mut frame);
        }
        frame.batch_indices = None;
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_light_weight_grows_with_the_light() {
        assert_eq!(surface_light_weight(0.0), 0.5);
        assert_eq!(surface_light_weight(10.0), 0.5);
        let lava = surface_light_weight(150.0);
        let lamp = surface_light_weight(10_000.0);
        assert!(lava > 0.5 && lava < lamp, "{lava} {lamp}");
        assert!((lamp - 1.0).abs() < 1e-6);
        assert_eq!(surface_light_weight(500_000.0), 1.25);
    }

}
