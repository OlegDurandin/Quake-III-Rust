//! The new renderer, `cl_renderer next` (our extension).
//!
//! It is a [`Backend`] and [`TessSink`] for the `q3-renderer` front end,
//! like `q3-renderer-wgpu`, and is grown by replacement (DECISIONS.md, D2):
//! it starts by handing every call to the current wgpu back end, so its
//! picture is the same, and takes the frame over one step at a time
//! (stage 3: tonemapping, PBR, lights and shadows, TAA, fog, SSAO and
//! reflections, GI). The `gl` and `wgpu` renderers stay unchanged for
//! comparison.
//!
//! Steps taken:
//! 1. HDR and tone mapping ([`tonemap`]): the present step, by luminance in
//!    linear light (`r_toneMap`, `r_exposure`).
//! 2. PBR ([`pbr`]): Cook-Torrance (GGX, Smith, Schlick) in place of the
//!    Blinn-Phong highlights of `r_specular` (`r_pbr`).
//! 3. Soft shadows ([`shadows`]): PCSS for the sun and dynamic light
//!    shadows of `r_sunShadows` and `r_dlightShadows` (`r_softShadows`).
//! 4. TAA with motion vectors (`r_taaMotion`): moving models take their
//!    history from where they were, not from where a static point would
//!    have been (q3-renderer-wgpu's `motion`, turned on here).
//! 5. Volumetric fog ([`fog`]): dynamic lights scatter in the air and in
//!    the map's fog volumes (`r_fogScatter`, `r_fogHaze`).
//! 6. GTAO ([`ao`]) in place of the hemisphere kernel of `r_ssao`
//!    (`r_gtao`), and glossy reflections ([`gloss`]) for `r_ssr`
//!    (`r_ssrGloss`).
//!
//! After the switch to `next` as Quake's renderer:
//! - smooth lightmaps: the loader enlarges the lightmap pages 4 times
//!   with a cubic B-spline (`q3_renderer::lightmap_upsample`,
//!   `r_lightmapCubic`).
//! - bounced static light: the loader reflects the map's light off its
//!   walls twice more and bakes it into the lightmaps, vertex colours and
//!   light grid (`q3_renderer::light_bounce`, `r_lightBounce`).
//! - reflection probes: cube maps of the world captured at a map's first
//!   frames, where `r_ssr`'s rays miss (`r_probes`); metals of the
//!   material maps reflect (`r_ssrMetals`); the lit shader reflects
//!   them on lightmapped walls and floors, blurred by roughness, and
//!   lights the models' ambient and reflections from them
//!   (`r_envReflect`).

pub mod ao;
pub mod decals;
pub mod fog;
pub mod gi;
pub mod gloss;
pub mod particles;
pub mod pbr;
pub mod shadows;
pub mod tonemap;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use q3_common::common::Common;
use q3_common::cvar::{CvarRef, flags};
use q3_common::error::Q3Result;
use q3_renderer::backend::{Backend, TessSink};
use q3_renderer::glimp::{PresentParams, SurfaceWindow};
use q3_renderer::tr_image::UploadPlan;
use q3_renderer::{Image, ImageIndex, RenderCommand, TrRenderer};
use q3_renderer_wgpu::frame::Frame;
use q3_renderer_wgpu::pipelines::{SPECULAR_STUB, ShaderPatch};
use q3_renderer_wgpu::{WgpuBackend, WgpuTessSink};
use fog::{FogScatter, FogSettings};
use gi::{GiMode, GiSettings, GiStage, WorldMesh};
use decals::{Decal, DecalSettings, Decals};
use particles::{Emitter, ParticleSettings, Particles};
use q3_renderer_wgpu::view_stage::{ViewFrame, ViewStage};
use tonemap::{Operator, ToneFactory, ToneSettings};

/// The new renderer drawing into `window`, not yet started (the client's
/// `BeginRegistration` runs `R_Init`, which opens the window and makes the
/// device), as [`q3_renderer_wgpu::create`].
pub fn create(window: Box<dyn SurfaceWindow>) -> TrRenderer {
    let frame = Rc::new(RefCell::new(Frame::new(q3_renderer_wgpu::backend::initial_targets())));
    let base = WgpuBackend::new(window, frame.clone());
    let backend = NextBackend {
        base,
        tone: Rc::new(Cell::new(ToneSettings::default())),
        fog: Rc::new(Cell::new(FogSettings::default())),
        gi: Rc::new(Cell::new(GiSettings::default())),
        world: Rc::new(RefCell::new(None)),
        particles: Rc::new(Cell::new(ParticleSettings::default())),
        emitters: Rc::new(RefCell::new(Rc::new(Vec::new()))),
        decal_settings: Rc::new(Cell::new(DecalSettings::default())),
        decals: Rc::new(RefCell::new(Rc::new(Vec::new()))),
        world_name: None,
        cvars: None,
        cubic_lightmaps: false,
        occlusion: 0.0,
        bounce: None,
    };
    TrRenderer::with_backend(Box::new(backend), Box::new(NextTessSink { base: WgpuTessSink::new(frame) }))
}

/// The back end of `cl_renderer next`: the wgpu back end it is taking
/// over from, plus (from stage 3) the steps it draws itself.
pub struct NextBackend {
    /// The current wgpu back end, which still draws what no step has taken.
    base: WgpuBackend,
    /// The tone mapping settings, shared with the passes of [`ToneFactory`].
    tone: Rc<Cell<ToneSettings>>,
    /// The volumetric fog's settings, shared with its pass.
    fog: Rc<Cell<FogSettings>>,
    /// The dynamic lights' GI settings and the world's triangles, shared
    /// with its pass.
    gi: Rc<Cell<GiSettings>>,
    world: Rc<RefCell<Option<Rc<WorldMesh>>>>,
    /// The particles' settings and the world's emitters, shared with
    /// their pass (stage 4).
    particles: Rc<Cell<ParticleSettings>>,
    emitters: Rc<RefCell<Rc<Vec<Emitter>>>>,
    /// The decals' settings and the world's decals (stage 4).
    decal_settings: Rc<Cell<DecalSettings>>,
    decals: Rc<RefCell<Rc<Vec<Decal>>>>,
    /// The world the emitters and decals were read from.
    world_name: Option<String>,
    /// The renderer's own cvars, registered by `init`.
    cvars: Option<NextCvars>,
    /// `r_lightmapCubic` as latched at `init`: the lightmap pages are
    /// enlarged and smoothed at map load.
    cubic_lightmaps: bool,
    /// `r_occlusion` as read at `init`: how much the material maps'
    /// occlusion darkens their textures when they load.
    occlusion: f32,
    /// `r_lightBounce` and `r_lightBounceScale` as read at `init`: the
    /// bounced static light baked at map load.
    bounce: Option<q3_renderer::light_bounce::BounceParams>,
}

/// The cvars of `cl_renderer next` (archived; read every frame).
struct NextCvars {
    /// `r_gi`: the dynamic lights' bounce: 0 off, 1 ray queries where the
    /// device has them (default), 2 the depth-buffer march.
    gi: CvarRef,
    /// `r_giStrength`: its strength.
    gi_strength: CvarRef,
    /// `r_toneMap`: 0 retail's curve, 1 neutral (default), 2 ACES.
    tone_map: CvarRef,
    /// `r_exposure`: stops of exposure before the curve.
    exposure: CvarRef,
    /// `r_taaMotion`: motion vectors of moving models for `r_taa`.
    taa_motion: CvarRef,
    /// `r_fogScatter`, `r_fogHaze`: the volumetric fog's strength and the
    /// clear air's density.
    fog_scatter: CvarRef,
    fog_haze: CvarRef,
    /// `r_particles`: the GPU particles of the map's `fx_particles`.
    particles: CvarRef,
    /// `r_decals`: the projected decals of the map's `fx_decal`.
    decals: CvarRef,
    /// `r_emissive`: how much brighter than white the self-lit stages of
    /// lamps and lava go (`q3_renderer_wgpu::WgpuBackend::set_emissive`);
    /// 0 as retail.
    emissive: CvarRef,
}

/// `r_pbr` (archived, latched: the lit pipelines are made in `R_Init`):
/// 1 (default) the physically based specular of [`pbr`], 0 the wgpu
/// renderer's Blinn-Phong.
fn pbr_enabled(com: &mut Common) -> bool {
    com.cvars.get("r_pbr", "1", flags::ARCHIVE | flags::LATCH).integer() != 0
}

/// `r_softShadows` (archived, latched): 1 (default) the PCSS of
/// [`shadows`], 0 the wgpu renderer's 3x3 tent.
fn soft_shadows_enabled(com: &mut Common) -> bool {
    com.cvars.get("r_softShadows", "1", flags::ARCHIVE | flags::LATCH).integer() != 0
}

/// How many times larger `r_lightmapCubic` makes the lightmaps: 4 leaves
/// creases a quarter of a retail texel apart, too small to see.
const LIGHTMAP_SCALE: usize = 4;

/// `r_lightmapCubic` (archived, latched: the map is loaded again after
/// `vid_restart`): 1 (default) lightmaps enlarged 4 times with a cubic
/// B-spline at map load, 0 retail's.
fn cubic_lightmaps_enabled(com: &mut Common) -> bool {
    com.cvars.get("r_lightmapCubic", "1", flags::ARCHIVE | flags::LATCH).integer() != 0
}

/// `r_lightBounce` (archived, latched: the map is loaded again after
/// `vid_restart`): how many times the static light is reflected into the
/// lightmaps at map load (`q3_renderer::light_bounce`), 0 to 4, default
/// 2; `r_lightBounceScale` (archived, latched) multiplies the bounced
/// light, default 1.
fn light_bounce(com: &mut Common) -> Option<q3_renderer::light_bounce::BounceParams> {
    let bounces = com.cvars.get("r_lightBounce", "2", flags::ARCHIVE | flags::LATCH).integer().clamp(0, 4) as u32;
    let scale = com.cvars.get("r_lightBounceScale", "1", flags::ARCHIVE | flags::LATCH).value();
    let scale = if scale.is_finite() { scale.clamp(0.0, 4.0) } else { 1.0 };
    (bounces > 0 && scale > 0.0).then(|| q3_renderer::light_bounce::BounceParams { bounces, scale, ..Default::default() })
}

/// `r_occlusion` (archived, latched: the textures are loaded again after
/// `vid_restart`): how much the occlusion of the material maps (the
/// ORM's red) darkens the crevices and joints of their textures, 0 to 1,
/// default 1 (`q3_renderer::tr_image::apply_occlusion`).
fn occlusion(com: &mut Common) -> f32 {
    let v = com.cvars.get("r_occlusion", "1", flags::ARCHIVE | flags::LATCH).value();
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// The side of a reflection probe's cube face, in pixels.
const PROBE_SIZE: u32 = 128;

/// `r_probes` (archived, latched: read at `init`, used from the next
/// map): 1 (default) reflection probes for `r_ssr`, captured at each map's
/// first frames (`q3_renderer::probes`, `q3_renderer_wgpu::probes`); 0
/// none (what the rays miss stays unreflected).
fn probes_enabled(com: &mut Common) -> bool {
    com.cvars.get("r_probes", "1", flags::ARCHIVE | flags::LATCH).integer() != 0
}

/// The functions `next` puts into the wgpu renderer's lit and shadow
/// shaders, by its latched cvars.
fn shader_patches(com: &mut Common) -> Vec<ShaderPatch> {
    let mut p = Vec::new();
    if pbr_enabled(com) {
        p.push(ShaderPatch { stub: SPECULAR_STUB, with: pbr::SPECULAR_WGSL.to_owned() });
    }
    if soft_shadows_enabled(com) {
        p.extend(shadows::patches());
    }
    // r_gtao (archived, latched): 1 (default) GTAO, 0 the wgpu kernel
    if com.cvars.get("r_gtao", "1", flags::ARCHIVE | flags::LATCH).integer() != 0 {
        p.push(ao::patch());
    }
    // r_ssrGloss (archived, latched): 1 (default) glossy, 0 mirror
    if com.cvars.get("r_ssrGloss", "1", flags::ARCHIVE | flags::LATCH).integer() != 0 {
        p.push(gloss::patch());
    }
    p
}

/// Several passes over the main view, in order.
struct Stages(Vec<Box<dyn ViewStage>>);

impl ViewStage for Stages {
    fn apply(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, frame: &ViewFrame) {
        for s in &mut self.0 {
            s.apply(device, encoder, frame);
        }
    }
}

impl NextBackend {
    /// Takes the world's triangles for the GI when the map changes (only
    /// while `r_gi` is on).
    fn update_world(&mut self, tr: &TrRenderer) {
        let name = tr.tr.world.as_ref().map(|w| w.name.as_str());
        if name != self.world_name.as_deref() {
            self.world_name = name.map(str::to_owned);
            let e = tr.tr.world.as_ref().map(|w| particles::parse_emitters(&w.entity_string)).unwrap_or_default();
            *self.emitters.borrow_mut() = Rc::new(e);
            let d = tr.tr.world.as_ref().map(|w| decals::parse_decals(&w.entity_string)).unwrap_or_default();
            *self.decals.borrow_mut() = Rc::new(d);
        }
        if self.gi.get().mode == GiMode::Off {
            return;
        }
        let current = self.world.borrow().as_ref().map(|m| m.name.clone());
        if name != current.as_deref() {
            *self.world.borrow_mut() = gi::world_mesh(tr).map(Rc::new);
        }
    }

    /// The settings of this frame, from the cvars.
    fn read_cvars(&mut self) {
        if let Some(c) = &self.cvars {
            let ev = c.exposure.value();
            self.tone.set(ToneSettings {
                op: Operator::from_cvar(c.tone_map.integer()),
                exposure_ev: if ev.is_finite() { ev.clamp(-8.0, 8.0) } else { 0.0 },
            });
            self.base.set_motion_vectors(c.taa_motion.integer() != 0);
            let finite = |v: f32, max: f32| if v.is_finite() { v.clamp(0.0, max) } else { 0.0 };
            self.fog.set(FogSettings { strength: finite(c.fog_scatter.value(), 16.0), haze: finite(c.fog_haze.value(), 0.1) });
            self.gi.set(GiSettings { mode: GiMode::from_cvar(c.gi.integer()), strength: finite(c.gi_strength.value(), 16.0) });
            self.particles.set(ParticleSettings { enabled: c.particles.integer() != 0 });
            self.decal_settings.set(DecalSettings { enabled: c.decals.integer() != 0 });
            self.base.set_emissive(finite(c.emissive.value(), 8.0));
        }
    }
}

impl Backend for NextBackend {
    fn init(&mut self, tr: &mut TrRenderer, com: &mut Common) -> Q3Result<()> {
        self.cvars = Some(NextCvars {
            tone_map: com.cvars.get("r_toneMap", "1", flags::ARCHIVE),
            exposure: com.cvars.get("r_exposure", "0", flags::ARCHIVE),
            taa_motion: com.cvars.get("r_taaMotion", "1", flags::ARCHIVE),
            fog_scatter: com.cvars.get("r_fogScatter", "1", flags::ARCHIVE),
            fog_haze: com.cvars.get("r_fogHaze", "0.0005", flags::ARCHIVE),
            gi: com.cvars.get("r_gi", "1", flags::ARCHIVE),
            gi_strength: com.cvars.get("r_giStrength", "1", flags::ARCHIVE),
            particles: com.cvars.get("r_particles", "1", flags::ARCHIVE),
            decals: com.cvars.get("r_decals", "1", flags::ARCHIVE),
            emissive: com.cvars.get("r_emissive", "2", flags::ARCHIVE),
        });
        self.read_cvars();
        self.cubic_lightmaps = cubic_lightmaps_enabled(com);
        self.occlusion = occlusion(com);
        self.bounce = light_bounce(com);
        self.base.set_probe_face_size(if probes_enabled(com) { PROBE_SIZE } else { 0 });
        // r_ssrMetals (archived, latched): 1 (default) the material maps'
        // metals reflect in r_ssr too, 0 only retail's chrome and metal
        // floors
        self.base.set_metal_reflectors(com.cvars.get("r_ssrMetals", "1", flags::ARCHIVE | flags::LATCH).integer() != 0);
        // r_envReflect (archived, latched): 1 (default) the static pass
        // reflects the reflection probes (needs r_probes), 0 not
        self.base.set_env_reflections(com.cvars.get("r_envReflect", "1", flags::ARCHIVE | flags::LATCH).integer() != 0);
        self.base.set_shader_patches(shader_patches(com));
        self.base.request_features(gi::FEATURES);
        let stages: Vec<Box<dyn ViewStage>> = vec![
            Box::new(Decals::new(self.decal_settings.clone(), self.decals.clone())),
            Box::new(GiStage::new(self.gi.clone(), self.world.clone())),
            Box::new(FogScatter::new(self.fog.clone())),
            Box::new(Particles::new(self.particles.clone(), self.emitters.clone())),
        ];
        self.base.set_view_stage(Some(Box::new(Stages(stages))));
        self.base.set_present_stage(Rc::new(ToneFactory { settings: self.tone.clone() }));
        self.base.init(tr, com)?;
        q3_shared::com_printf!("...renderer: next (tone mapping, PBR, soft shadows, TAA motion, volumetric fog, GTAO, glossy reflections, dynamic light GI, GPU particles, decals, cubic lightmaps, bounced light, reflection probes; the rest drawn by the wgpu back end)\n");
        Ok(())
    }
    fn wants_material_maps(&self) -> bool {
        self.base.wants_material_maps()
    }
    fn material_occlusion(&self) -> f32 {
        self.occlusion
    }
    fn lightmap_scale(&self) -> usize {
        if self.cubic_lightmaps { LIGHTMAP_SCALE } else { 1 }
    }
    fn light_bounce(&self) -> Option<q3_renderer::light_bounce::BounceParams> {
        self.bounce
    }
    fn probe_face_size(&self) -> u32 {
        self.base.probe_face_size()
    }
    fn upload_image(&mut self, index: ImageIndex, image: &Image, plan: &UploadPlan) {
        self.base.upload_image(index, image, plan);
    }
    fn update_image(&mut self, index: ImageIndex, width: i32, height: i32, rgba: &[u8]) {
        self.base.update_image(index, width, height, rgba);
    }
    fn execute(&mut self, tr: &mut TrRenderer, com: &mut Common, cmds: &[RenderCommand]) -> Q3Result<()> {
        self.read_cvars();
        self.update_world(tr);
        self.base.execute(tr, com, cmds)
    }
    fn set_present(&mut self, params: PresentParams) {
        self.base.set_present(params);
    }
    fn stretch_raw(&mut self, tr: &mut TrRenderer, x: i32, y: i32, w: i32, h: i32, cols: i32, rows: i32, image: ImageIndex) {
        self.base.stretch_raw(tr, x, y, w, h, cols, rows, image);
    }
    fn read_pixels(&mut self, tr: &mut TrRenderer) -> Option<Vec<u8>> {
        self.base.read_pixels(tr)
    }
    fn shutdown(&mut self, destroy_window: bool) {
        self.base.shutdown(destroy_window);
    }
}

/// The batches of the front end's tessellator, recorded into the frame
/// the back end draws.
pub struct NextTessSink {
    base: WgpuTessSink,
}

impl TessSink for NextTessSink {
    fn flush(&mut self, tr: &mut TrRenderer) -> Q3Result<()> {
        self.base.flush(tr)
    }
}
