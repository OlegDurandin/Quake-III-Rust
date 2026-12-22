//! [`WgpuBackend`]: the [`Backend`] of the wgpu renderer, running the
//! render commands (`RB_ExecuteRenderCommands`, `tr_backend.c`).
//!
//! # Frame
//!
//! The commands drive the front end as the GL back end does
//! (`RB_RenderDrawSurfList`: `rb_begin_surface`, the surface table
//! `rb_surface`, `rb_end_surface`), and the [`WgpuTessSink`](crate::WgpuTessSink) records each
//! batch's stage draws into the shared [`Frame`]. This back end records the
//! view state around them (matrices, viewport and depth range, clip plane,
//! view starts and ends). At the end of each run of the queue the
//! recording is submitted:
//!
//! 1. One `queue.write_buffer` each for the frame's vertexes
//!    ([`StageVertex`]), indexes and [`DrawUniforms`] (one slot per view /
//!    entity / 2D setup, bound with a dynamic offset). The buffers only
//!    grow.
//! 2. Render passes into the offscreen [`SceneTargets`] (HDR colour,
//!    depth/stencil, MSAA resolved at the end of each pass): a pass starts
//!    at the first draw, at each 3D view (its depth cleared by the pass's
//!    load op) and after each world view, where post-processing hooks in
//!    ([`PostChain::apply_view`] at [`Op::EndWorldView`]; under
//!    multisampling with [`MsaaPost`]'s depth resolve before it and colour
//!    restore after it; then [`PostChain::apply_taa`] on the frame's main
//!    world view under `r_taa`, which [`WgpuBackend::rb_draw_surfs`]
//!    draws with a sub-pixel jitter). Pipelines come
//!    from the [`PipelineCache`], texture bind groups from a cache keyed by
//!    the two (image, sampler) pairs.
//! 3. At `SwapBuffers`, [`WgpuBackend::present_frame`]: the present pass
//!    ([`PostChain::present`]: overbright, gamma, tonemap, grading, FXAA,
//!    sharpening) from the scene into the surface texture, which is half
//!    its size under `r_supersample 2`, if the window has one (an occluded window,
//!    e.g. on a locked screen, has none: the frame is still drawn, and
//!    screenshots don't need the surface).
//!
//! Screenshots and `levelshot` run the present pass into an offscreen
//! `Rgba8Unorm` copy and read it back.

use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::rc::Rc;
use std::time::{Duration, Instant};

use q3_client::refapi::{RDF_HYPERSPACE, RDF_NOWORLDMODEL, RF_DEPTHHACK};
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_common::fatal_error;
use q3_renderer::glimp::{ContextInfo, PresentParams, SurfaceWindow};
use q3_renderer::tr_backend::{portal_clip_plane, stretch_pic_quad};
use q3_renderer::tr_image::UploadPlan;
use q3_renderer::tr_light::r_transform_dlights;
use q3_renderer::tr_main::r_rotate_for_entity;
use q3_renderer::cvars::RendererCvars;
use q3_renderer::{
    Backend, CullType, EntityRef, GLS_DEPTHTEST_DISABLE, GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, GLS_SRCBLEND_SRC_ALPHA, Image, ImageIndex, RenderCommand,
    ShaderIndex, TrRefdef, TrRenderer, ViewParms,
};
use q3_shared::{ENTITYNUM_WORLD, com_printf};

use crate::device::{Acquire, Gpu};
use crate::flares::{FlarePoint, FlareTest, flare_test_depth};
use crate::frame::{Frame, IDENTITY, Op, TexBinding, Viewport};
use crate::pipelines::{
    DRAW_UNIFORMS_SIZE, DrawUniforms, PipelineCache, to_world_axes, PipelineKey, PolygonOffset, SamplerCache, SamplerKey, ShaderPatch, StageVertex, TargetFormats, TexEnv,
    TextureMode, draw_uniforms_stride, gl_projection_to_wgpu, portal_plane_to_eye,
};
use crate::motion::MotionPass;
use crate::view_stage::{ViewFog, ViewFrame, ViewLight, ViewStage};
use crate::post::volumetric::SunShafts;
use crate::post::{CameraSettings, PostChain, PostSettings, PresentStageFactory, SCENE_FORMAT, SsaoSettings, SsrSettings, TaaView, ViewInputs, VolumetricSettings, taa};
use crate::volumetric::SunMap;
use crate::reflect::{MaskDraw, ReflectMask};
use crate::shadowmap::ShadowTarget;
use crate::targets::{self, MsaaPost, READBACK_FORMAT, SceneTargets};
use crate::textures::Textures;

/// How long to leave the surface alone after it had no drawable
/// (occluded window): asking blocks for up to a second each time.
const SURFACE_RETRY: Duration = Duration::from_secs(2);

/// Copies `s` into a NUL-terminated `glConfig` string.
fn copy_config_string(dst: &mut [u8], s: &str) {
    let n = s.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&s.as_bytes()[..n]);
    dst[n..].fill(0);
}

/// `glOrtho( 0, w, h, 0, 0, 1 )` (`RB_SetGL2D`), column-major.
pub fn ortho_2d(w: f32, h: f32) -> [f32; 16] {
    let mut m = [0.0f32; 16];
    m[0] = 2.0 / w;
    m[5] = -2.0 / h;
    m[10] = -2.0;
    m[12] = -1.0;
    m[13] = 1.0;
    m[14] = -1.0;
    m[15] = 1.0;
    m
}

/// A GL window rectangle (`y` from the bottom) as a wgpu one (`y` from the
/// top) inside a `w` x `h` target; `None` if nothing is left.
fn wgpu_rect(x: i32, y: i32, width: i32, height: i32, w: u32, h: u32) -> Option<[u32; 4]> {
    let (w, h) = (w as i64, h as i64);
    let x0 = (x as i64).clamp(0, w);
    let x1 = (x as i64 + width as i64).clamp(0, w);
    let top = h - (y as i64 + height as i64);
    let y0 = top.clamp(0, h);
    let y1 = (h - y as i64).clamp(0, h);
    (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
}

/// A buffer that only grows (`queue.write_buffer` targets).
struct GrowBuffer {
    buffer: wgpu::Buffer,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowBuffer {
    fn new(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages, size: u64) -> GrowBuffer {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        GrowBuffer { buffer: device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false }), usage, label }
    }

    /// Makes room for `size` bytes; true if the buffer is new.
    fn reserve(&mut self, device: &wgpu::Device, size: u64) -> bool {
        if self.buffer.size() >= size {
            return false;
        }
        let size = size.next_power_of_two().max(1 << 16);
        self.buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(self.label), size, usage: self.usage, mapped_at_creation: false });
        true
    }
}

/// The GPU objects of a running renderer (made by [`Backend::init`]).
struct Gfx {
    scene: SceneTargets,
    vertices: GrowBuffer,
    indices: GrowBuffer,
    uniforms: GrowBuffer,
    /// Group 0: the uniform buffer, bound with a dynamic offset.
    uniform_group: wgpu::BindGroup,
    uniform_stride: u64,
    /// Group 1 by (unit 0, unit 1) texture.
    texture_groups: HashMap<(TexBinding, Option<TexBinding>), wgpu::BindGroup>,
    /// Bound for images with no texture.
    white: wgpu::TextureView,
    /// The present chain into the surface and into the readback copy.
    post_surface: PostChain,
    post_readback: PostChain,
    /// The depth resolve and colour restore around the view's
    /// post-processing under multisampling.
    msaa_post: Option<MsaaPost>,
    /// The depth test of the flares, made on first use.
    flare_test: Option<FlareTest>,
    /// The sun shadow map (`r_sunShadows`), made on first use.
    shadow: Option<ShadowTarget>,
    /// The dlights' cube shadow maps (`r_dlightShadows`), made on first
    /// use.
    dlight_shadow: Option<ShadowTarget>,
    /// The reflectance mask's pipelines (`r_ssr`), made on first use.
    reflect_mask: Option<ReflectMask>,
    /// The world's sun map (`r_volumetric`), made once per map.
    sun_map: Option<SunMap>,
}

/// A `screenshot` waiting for the end of the frame.
struct PendingShot {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    file_name: String,
    jpeg: bool,
}

/// The wgpu back end.
pub struct WgpuBackend {
    window: Box<dyn SurfaceWindow>,
    /// The device, between [`Backend::init`] and a shutdown that destroys
    /// the window.
    gpu: Option<Gpu>,
    pipelines: Option<PipelineCache>,
    samplers: SamplerCache,
    textures: Textures,
    gfx: Option<Gfx>,
    present: PresentParams,
    /// The post-processing cvars as of the last run of the queue
    /// ([`post_cvars`]); [`WgpuBackend::post_settings`] adds `present`.
    post: PostSettings,
    /// Shared with the [`WgpuTessSink`](crate::WgpuTessSink).
    frame: Rc<RefCell<Frame>>,
    /// The next pass is the frame's first: its colour is cleared.
    frame_start: bool,
    /// The next pass clears the depth (a 3D view started).
    depth_clear: bool,
    /// A world view drawn and not post-processed yet (`pending_post` of
    /// the GL back end: done before the next command that isn't a view).
    pending_post: Option<([i32; 4], [f32; 16], [f32; 16], bool, Option<u32>)>,
    /// `r_taa` (our extension): the frames swapped, the jitter's clock.
    taa_frame: u64,
    /// The frame's main world view has been drawn (only it is jittered).
    taa_main_drawn: bool,
    /// The NDC jitter of the view being drawn (the main world view).
    view_jitter: Option<[f32; 2]>,
    /// The main world view's unjittered camera and game time, for
    /// [`PostChain::apply_taa`] and [`PostChain::apply_camera`].
    taa_view: Option<(TaaView, i32)>,
    /// The frame's `screenshot`s (several may be queued in one frame).
    screenshots: Vec<PendingShot>,
    /// No surface texture until then (the window is occluded).
    surface_retry: Option<Instant>,
    /// `r_hdr`: the display's headroom, polled about once a second
    /// ([`Gpu::headroom`]), and when.
    headroom: (f32, Option<Instant>),
    /// Replaces the present pass of both post chains (our extension point
    /// for `q3-renderer-next`; `None` in the wgpu renderer).
    present_stage: Option<Rc<dyn PresentStageFactory>>,
    /// Replaced functions of the lit and shadow shaders, from another back
    /// end ([`crate::pipelines::ShaderPatch`]).
    shader_patches: Vec<ShaderPatch>,
    /// Motion vectors for TAA ([`crate::motion`]), turned on by another
    /// back end; the pass is made on first use.
    motion_enabled: bool,
    motion: Option<MotionPass>,
    /// Another back end's pass over the main view ([`ViewStage`]).
    view_stage: Option<Box<dyn ViewStage>>,
    /// Device features another back end would use if the adapter has
    /// them (`EXPERIMENTAL_RAY_QUERY` for next's `r_gi`).
    optional_features: wgpu::Features,
    /// The side of the reflection probes' faces another back end asks the
    /// front end for (0: none), the probes of the map as the front end
    /// placed them, and their cube maps ([`crate::probes`]).
    probe_face_size: u32,
    /// Where the list of built pipelines is kept between runs
    /// ([`PIPELINE_LIST`]), once `init` knows the home path.
    pipeline_list: Option<std::path::PathBuf>,
    probe_set: Option<Rc<q3_renderer::probes::ProbeSet>>,
    probes: Option<crate::probes::ProbeMaps>,
    /// The static pass reflects the probes (another back end's choice).
    env_reflect: bool,
}

/// The list of the pipelines built in earlier runs, below
/// `fs_homepath/<gamedir>` (our extension, [`PipelineCache::prewarm`]).
pub const PIPELINE_LIST: &str = "pipelines.cache";
/// How long no new pipeline must come before the list is written.
const PIPELINE_LIST_QUIET: std::time::Duration = std::time::Duration::from_secs(3);

impl WgpuBackend {
    /// A back end for `window`, which [`Backend::init`] opens, recording
    /// into `frame` (shared with the sink).
    pub fn new(window: Box<dyn SurfaceWindow>, frame: Rc<RefCell<Frame>>) -> WgpuBackend {
        WgpuBackend {
            window,
            gpu: None,
            pipelines: None,
            samplers: SamplerCache::new(),
            textures: Textures::default(),
            gfx: None,
            present: PresentParams::default(),
            post: PostSettings::default(),
            frame,
            frame_start: true,
            depth_clear: true,
            pending_post: None,
            taa_frame: 0,
            taa_main_drawn: false,
            view_jitter: None,
            taa_view: None,
            screenshots: Vec::new(),
            surface_retry: None,
            headroom: (1.0, None),
            present_stage: None,
            shader_patches: Vec::new(),
            motion_enabled: false,
            motion: None,
            view_stage: None,
            optional_features: wgpu::Features::empty(),
            probe_face_size: 0,
            pipeline_list: None,
            probe_set: None,
            probes: None,
            env_reflect: false,
        }
    }

    /// Has the front end render reflection probes with faces of `size`
    /// pixels (0: none, the default), used by the screen-space reflections
    /// for what their rays miss ([`crate::probes`]). Takes effect at the
    /// next map's first view.
    pub fn set_probe_face_size(&mut self, size: u32) {
        self.probe_face_size = size;
    }

    /// Has the static pass reflect the reflection probes (`LitKey::env`);
    /// off by default.
    pub fn set_env_reflections(&mut self, on: bool) {
        self.env_reflect = on;
    }

    /// Makes the shaders whose material maps are mostly metal reflect in
    /// `r_ssr` ([`crate::reflect::MATERIAL_REFLECT`]); off by default.
    pub fn set_metal_reflectors(&mut self, on: bool) {
        self.frame.borrow_mut().metal_reflect = on;
    }

    /// Makes the self-lit stages of the shaders with
    /// `q3map_surfacelight` brighter than white by `gain`
    /// ([`crate::stage::emissive_scale`]); 0, the default, for none.
    pub fn set_emissive(&mut self, gain: f32) {
        self.frame.borrow_mut().emissive = gain;
    }

    /// Draws the present step of every frame (and of screenshots) with
    /// stages made by `factory` in place of the built-in pass, from now and
    /// after each restart of the device. The wgpu renderer never calls
    /// this; `q3-renderer-next` does.
    pub fn set_present_stage(&mut self, factory: Rc<dyn PresentStageFactory>) {
        self.present_stage = Some(factory);
        self.install_present_stage();
    }

    /// Replaces functions of the lit and sun shadow shaders (a BRDF,
    /// shadow filters; [`ShaderPatch`]). Takes effect when the pipelines
    /// are next made (`R_Init`, `vid_restart`): call it before `init`.
    pub fn set_shader_patches(&mut self, patches: Vec<ShaderPatch>) {
        self.shader_patches = patches;
    }

    /// Writes the list of built pipelines ([`PIPELINE_LIST`]) if it lacks
    /// some (our extension; [`PipelineCache::prewarm`] reads it at the next
    /// `init`).
    fn save_pipeline_list(&mut self) {
        let (Some(p), Some(path)) = (self.pipelines.as_mut(), self.pipeline_list.as_ref()) else { return };
        if p.unsaved_since().is_none() {
            return;
        }
        p.mark_saved();
        let ok = path.parent().is_none_or(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(path, p.listing()).is_ok();
        if !ok {
            com_printf!("Failed to write {}\n", PIPELINE_LIST);
        }
    }

    /// Turns the motion vectors of moving models for `r_taa` on or off
    /// ([`crate::motion`]); off by default.
    pub fn set_motion_vectors(&mut self, on: bool) {
        self.motion_enabled = on;
        if !on {
            self.motion = None;
        }
    }

    /// Asks for `features` on the device where the adapter has them; call
    /// before [`Backend::init`]. A [`ViewStage`] sees what it got in
    /// `device.features()`.
    pub fn request_features(&mut self, features: wgpu::Features) {
        self.optional_features = features;
    }

    /// Installs (or with `None` removes) a pass over the main world view,
    /// drawn after the view and before the post-processing.
    pub fn set_view_stage(&mut self, stage: Option<Box<dyn ViewStage>>) {
        self.view_stage = stage;
    }

    /// Puts the factory's stages into the post chains, if both exist.
    /// Also applies the shader patches to the post chains' passes.
    fn install_present_stage(&mut self) {
        let (Some(gpu), Some(gfx)) = (&self.gpu, &mut self.gfx) else { return };
        for chain in [&mut gfx.post_surface, &mut gfx.post_readback] {
            if !self.shader_patches.is_empty() {
                chain.set_patches(&gpu.device, &self.shader_patches);
            }
            if let Some(factory) = &self.present_stage {
                chain.set_present_stage(Some(factory.create(&gpu.device, chain.output_format())));
            }
        }
    }

    /// `R_SetColorMappings`' presentation settings, for the present pass.
    pub fn present_params(&self) -> PresentParams {
        self.present
    }

    /// The post-processing settings of the frame: the present ramp of
    /// [`PresentParams`] and the cvars of [`post_cvars`].
    ///
    /// The bloom threshold is in displayed brightness, as in the GL back
    /// end's `rb_post_view`: the present pass scales the frame by
    /// `2^overbright` again, so it is compared in the scene's units.
    fn post_settings(&self) -> PostSettings {
        let p = self.present;
        let bloom = self.post.bloom.map(|(threshold, intensity)| (threshold / (1 << p.overbright_bits.clamp(0, 4)) as f32, intensity));
        let hdr_peak = self.post.hdr_peak.min(self.headroom.0).max(1.0);
        PostSettings { overbright_bits: p.overbright_bits, gamma: p.gamma, tonemap: p.tonemap, bloom, hdr_peak, ..self.post }
    }

    /// Makes the frame targets and buffers for a `width` x `height` frame.
    fn create_gfx(&mut self, tr: &TrRenderer) {
        let (Some(gpu), Some(pipelines)) = (&self.gpu, &self.pipelines) else { return };
        let device = &gpu.device;
        let samples = targets::sample_count(&gpu.adapter, tr.cvars.r_ext_multisample.integer());
        let scene = SceneTargets::new(device, tr.gl_config.vid_width.max(1) as u32, tr.gl_config.vid_height.max(1) as u32, samples);
        let uniform_stride = draw_uniforms_stride(&device.limits());
        let uniforms = GrowBuffer::new(device, "q3 uniforms", wgpu::BufferUsages::UNIFORM, uniform_stride * 256);
        let uniform_group = uniform_group(device, pipelines, &uniforms.buffer);
        let white_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("q3 white"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &white_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &[255; 4],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let mut post_surface = PostChain::new(device, gpu.config.format);
        let mut post_readback = PostChain::new(device, READBACK_FORMAT);
        post_surface.resize(device, scene.width, scene.height);
        post_readback.resize(device, scene.width, scene.height);
        com_printf!("...scene {}x{}, {} samples\n", scene.width, scene.height, samples);
        *self.frame.borrow_mut() = Frame::new(scene.formats());
        self.gfx = Some(Gfx {
            scene,
            vertices: GrowBuffer::new(device, "q3 vertexes", wgpu::BufferUsages::VERTEX, 1 << 20),
            indices: GrowBuffer::new(device, "q3 indexes", wgpu::BufferUsages::INDEX, 1 << 20),
            uniforms,
            uniform_group,
            uniform_stride,
            texture_groups: HashMap::new(),
            white: white_tex.create_view(&Default::default()),
            post_surface,
            post_readback,
            msaa_post: (samples > 1).then(|| MsaaPost::new(device, samples)),
            flare_test: None,
            shadow: None,
            dlight_shadow: None,
            reflect_mask: None,
            sun_map: None,
        });
        self.frame_start = true;
        self.depth_clear = true;
        self.install_present_stage();
    }

    /// The settings read at each run of the queue: `r_textureMode`,
    /// anisotropy, `r_offsetFactor` / `r_offsetUnits`, the post-processing
    /// cvars. (How anisotropy combines with `r_textureMode` is in
    /// [`SamplerKey::descriptor`].)
    fn begin_execute(&mut self, tr: &TrRenderer) {
        let cv = &tr.cvars;
        let mut f = self.frame.borrow_mut();
        f.texture_mode = TextureMode::from_name(&cv.r_texture_mode.string()).unwrap_or_default();
        f.anisotropy = if cv.r_ext_texture_filter_anisotropic.integer() != 0 { cv.r_ext_max_anisotropy.integer().clamp(1, 16) as u16 } else { 1 };
        if let Some(p) = &mut self.pipelines {
            p.set_polygon_offset(PolygonOffset { factor: cv.r_offset_factor.value(), units: cv.r_offset_units.value() });
        }
        self.post = post_cvars(cv);
        f.ssr = self.post.ssr.is_some();
        f.volumetric = self.post.volumetric.is_some();
        f.env = self.env_reflect && self.probes.as_ref().is_some_and(|m| m.ready() && self.probe_set.as_ref().is_some_and(|s| Rc::ptr_eq(s, &m.set)));
        drop(f);
    }

    // -----------------------------------------------------------------------
    // the commands (tr_backend.c)
    // -----------------------------------------------------------------------

    /// `RB_SetGL2D`: the 640x480-style virtual screen over the window,
    /// no depth test, no clip plane; the time for 2D shaders.
    fn rb_set_gl_2d(&mut self, tr: &mut TrRenderer) {
        tr.back_end.projection_2d = true;
        let (w, h) = (tr.gl_config.vid_width, tr.gl_config.vid_height);
        {
            let mut f = self.frame.borrow_mut();
            f.set_viewport(Viewport { x: 0, y: 0, width: w, height: h, min_depth: 0.0, max_depth: 1.0 });
            f.set_uniforms(DrawUniforms { modelview: IDENTITY, projection: gl_projection_to_wgpu(&ortho_2d(w as f32, h as f32)), clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES });
            f.clip_plane = false;
        }
        // set time for 2D shaders
        tr.back_end.refdef.time = tr.milliseconds();
        tr.back_end.refdef.float_time = tr.back_end.refdef.time as f64 * 0.001;
    }

    /// `RB_SetColor`.
    fn rb_set_color(tr: &mut TrRenderer, color: [f32; 4]) {
        for (d, c) in tr.back_end.color_2d.iter_mut().zip(color) {
            *d = (c * 255.0) as u8;
        }
    }

    /// `RB_StretchPic`.
    #[allow(clippy::too_many_arguments)]
    fn rb_stretch_pic(&mut self, tr: &mut TrRenderer, shader: ShaderIndex, x: f32, y: f32, w: f32, h: f32, s1: f32, t1: f32, s2: f32, t2: f32) -> Q3Result<()> {
        if !tr.back_end.projection_2d {
            self.rb_set_gl_2d(tr);
        }
        if shader != tr.tess.shader || !tr.shade.has_shader {
            if tr.tess.num_indexes != 0 {
                tr.rb_end_surface()?;
            }
            tr.back_end.current_entity = EntityRef::TwoD;
            tr.rb_begin_surface(shader, 0);
        }

        tr.rb_checkoverflow(4, 6)?;
        let num_verts = tr.tess.num_vertexes;
        let num_indexes = tr.tess.num_indexes;
        tr.tess.num_vertexes += 4;
        tr.tess.num_indexes += 6;

        let nv = num_verts as u32;
        tr.tess.indexes[num_indexes..num_indexes + 6].copy_from_slice(&[nv + 3, nv, nv + 2, nv + 2, nv, nv + 1]);

        let color = tr.back_end.color_2d;
        for (k, (xyz, st)) in stretch_pic_quad(x, y, w, h, s1, t1, s2, t2).into_iter().enumerate() {
            tr.tess.vertex_colors[num_verts + k] = color;
            tr.tess.xyz[num_verts + k][..3].copy_from_slice(&xyz);
            tr.tess.tex_coords[num_verts + k][0] = st;
        }
        Ok(())
    }

    /// `RB_ShowImages` (`r_showImages`): every image in a 20 x 15 grid
    /// over a cleared screen, `2` in proportion to its size (512 filling
    /// its cell). The time printed is that of recording the draws (the GPU
    /// draws them with the frame).
    fn rb_show_images(&mut self, tr: &mut TrRenderer) {
        if !tr.back_end.projection_2d {
            self.rb_set_gl_2d(tr);
        }
        let (vw, vh) = (tr.gl_config.vid_width, tr.gl_config.vid_height);
        self.clear_color(tr, [0, 0, vw, vh], [0, 0, 0, 255]);
        let start = tr.milliseconds();
        let show = tr.cvars.r_show_images.integer();
        let mut f = self.frame.borrow_mut();
        let key = PipelineKey::new(GLS_DEPTHTEST_DISABLE, CullType::TwoSided, false, false, TexEnv::None, false, f.targets);
        let sampler = SamplerKey { clamp: false, mipmap: true, mode: f.texture_mode, anisotropy: 1 };
        for (i, image) in tr.tr.images.iter().enumerate() {
            // (integer divisions, as in C)
            let (mut w, mut h) = ((vw / 20) as f32, (vh / 15) as f32);
            let (x, y) = ((i % 20) as f32 * w, (i / 20) as f32 * h);
            if show == 2 {
                w *= image.upload_width as f32 / 512.0;
                h *= image.upload_height as f32 / 512.0;
            }
            let corners = [([x, y], [0.0, 0.0]), ([x + w, y], [1.0, 0.0]), ([x + w, y + h], [1.0, 1.0]), ([x, y + h], [0.0, 1.0])];
            let base = f.push_vertices(corners.into_iter().map(|([px, py], tc)| StageVertex { position: [px, py, 0.0], tc0: tc, tc1: tc, color: [255; 4] }));
            let indices = f.push_indices(&[0, 1, 2, 0, 2, 3]);
            f.draw(key, TexBinding { image: i, sampler }, None, indices, base);
        }
        drop(f);
        com_printf!("{} msec to draw all images\n", tr.milliseconds() - start);
    }

    /// A `glClear` of the colour inside the GL window rectangle `rect`
    /// (scissored, as GL clears are): a quad of `color` over it.
    fn clear_color(&mut self, tr: &TrRenderer, rect: [i32; 4], color: [u8; 4]) {
        let mut f = self.frame.borrow_mut();
        let (u, v, clip) = (f.uniforms_value(), f.viewport_value(), f.clip_plane);
        f.set_uniforms(DrawUniforms { modelview: IDENTITY, projection: IDENTITY, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES });
        f.set_viewport(Viewport { x: rect[0], y: rect[1], width: rect[2], height: rect[3], min_depth: 0.0, max_depth: 1.0 });
        f.clip_plane = false;
        let quad = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let base = f.push_vertices(quad.into_iter().map(|[x, y]| StageVertex { position: [x, y, 0.0], tc0: [0.5; 2], tc1: [0.5; 2], color }));
        let indices = f.push_indices(&[0, 1, 2, 0, 2, 3]);
        let key = PipelineKey::new(GLS_DEPTHTEST_DISABLE, CullType::TwoSided, false, false, TexEnv::None, false, f.targets);
        let white = TexBinding { image: tr.tr.white_image, sampler: SamplerKey::default() };
        f.draw(key, white, None, indices, base);
        f.set_uniforms(u);
        f.set_viewport(v);
        f.clip_plane = clip;
    }

    /// The projection the view is drawn with: `viewParms.projectionMatrix`
    /// with wgpu's clip z, jittered for the main world view under `r_taa`
    /// unless `unjittered` (the depth-hacked weapon, which takes no TAA
    /// history and would otherwise shake).
    fn view_projection(&self, vp: &ViewParms, unjittered: bool) -> [f32; 16] {
        let p = gl_projection_to_wgpu(&vp.projection_matrix);
        match self.view_jitter {
            Some(j) if !unjittered => taa::jitter_projection(&p, j),
            _ => p,
        }
    }

    /// `RB_BeginDrawingView`: any mirrored or portaled views have already
    /// been drawn, so prepare to actually render the visible surfaces for
    /// this view: its viewport, a depth clear, the projection, and the
    /// portal clip plane.
    fn rb_begin_drawing_view(&mut self, tr: &mut TrRenderer) {
        // we will need to change the projection matrix before drawing
        // 2D images again
        tr.back_end.projection_2d = false;
        let vp = tr.back_end.view_parms;
        let rect = [vp.viewport_x, vp.viewport_y, vp.viewport_width, vp.viewport_height];
        {
            let mut f = self.frame.borrow_mut();
            // clear the depth (and stencil) at the start of the next pass
            f.ops.push(Op::BeginView);
            f.set_viewport(Viewport { x: rect[0], y: rect[1], width: rect[2], height: rect[3], min_depth: 0.0, max_depth: 1.0 });
            // clip to the plane of the portal
            let clip_plane = if vp.is_portal { portal_plane_to_eye(portal_clip_plane(&vp)) } else { [0.0; 4] };
            f.set_uniforms(DrawUniforms { modelview: vp.world.model_matrix, projection: self.view_projection(&vp, false), clip_plane, emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES });
            f.clip_plane = vp.is_portal;
            // our extension: the view's sun shadow map (r_sunShadows)
            crate::shadowmap::begin_view(tr, &mut f);
            // and of its dlights (r_dlightShadows)
            crate::dlightshadow::begin_view(tr, &mut f);
            // and the world's sun map, once per map (r_volumetric)
            crate::volumetric::begin_view(tr, &mut f);
        }

        if tr.cvars.r_fastsky.integer() != 0 && tr.back_end.refdef.rdflags & RDF_NOWORLDMODEL == 0 {
            // FIXME: only if sky shaders have been used; get color of sky
            self.clear_color(tr, rect, [0, 0, 0, 255]);
        }

        if tr.back_end.refdef.rdflags & RDF_HYPERSPACE != 0 {
            // RB_Hyperspace: a player has predicted a teleport, but hasn't
            // arrived yet
            let c = (tr.back_end.refdef.time & 255) as u8;
            self.clear_color(tr, rect, [c, c, c, 255]);
            tr.back_end.is_hyperspace = true;
            return;
        }
        tr.back_end.is_hyperspace = false;

        // we will only draw a sun if there was sky rendered in this view
        tr.back_end.sky_rendered_this_view = false;
    }

    /// `R_TransformDlights( backEnd.refdef.num_dlights,
    /// backEnd.refdef.dlights, &backEnd.or )`.
    fn transform_back_end_dlights(tr: &mut TrRenderer) {
        let first = tr.back_end.refdef.first_dlight;
        let len = tr.back_end_data.dlights.len();
        let start = first.min(len);
        let end = (first + tr.back_end.refdef.num_dlights).min(len);
        r_transform_dlights(&mut tr.back_end_data.dlights[start..end], &tr.back_end.ori);
    }

    /// `RB_RenderDrawSurfList`: draws
    /// `back_end_data.draw_surfs[first..][..num]`.
    ///
    /// ioq3: the original time is kept as a double (`refdef.float_time`).
    fn rb_render_draw_surf_list(&mut self, tr: &mut TrRenderer, first: usize, num: usize) -> Q3Result<()> {
        // save original time for entity shader offsets
        let original_time = tr.back_end.refdef.float_time;

        // clear the z buffer, set the modelview, etc
        self.rb_begin_drawing_view(tr);

        // draw everything
        let mut old_entity_num = -1;
        tr.back_end.current_entity = EntityRef::World;
        let mut old_shader: Option<ShaderIndex> = None;
        let mut old_fog_num = -1;
        let mut old_depth_range = false;
        let mut old_dlighted = 0;
        let mut old_sort: Option<u32> = None;
        let mut depth_range = false;

        tr.back_end.pc.c_surfaces += num as i32;

        let end = (first + num).min(tr.back_end_data.draw_surfs.len());
        let mut result = Ok(());
        for i in first.min(end)..end {
            let draw_surf = tr.back_end_data.draw_surfs[i];
            if Some(draw_surf.sort) == old_sort {
                // fast path, same as previous sort
                if let Err(e) = tr.rb_surface(draw_surf.surface) {
                    result = Err(e);
                    break;
                }
                continue;
            }
            old_sort = Some(draw_surf.sort);
            let (entity_num, shader, fog_num, dlighted) = tr.r_decompose_sort(draw_surf.sort);

            // change the tess parameters if needed
            // a "entityMergable" shader is a shader that can have surfaces from seperate
            // entities merged into a single batch, like smoke and blood puff sprites
            if Some(shader) != old_shader
                || fog_num != old_fog_num
                || dlighted != old_dlighted
                || (entity_num != old_entity_num && !tr.tr.shaders[shader].entity_mergable)
            {
                if old_shader.is_some()
                    && let Err(e) = tr.rb_end_surface()
                {
                    result = Err(e);
                    break;
                }
                tr.rb_begin_surface(shader, fog_num);
                old_shader = Some(shader);
                old_fog_num = fog_num;
                old_dlighted = dlighted;
            }

            // change the modelview matrix if needed
            if entity_num != old_entity_num {
                depth_range = false;
                let time_offset = tr.tr.shaders[tr.tess.shader].time_offset as f64;

                if entity_num != ENTITYNUM_WORLD {
                    let ent_ref = EntityRef::Scene(tr.back_end.refdef.first_entity + entity_num as usize);
                    tr.back_end.current_entity = ent_ref;
                    let ent = *tr.entity(ent_ref);
                    tr.back_end.refdef.float_time = original_time - ent.e.shader_time as f64;
                    // we have to reset the shaderTime as well otherwise image animations start
                    // from the wrong frame
                    tr.tess.shader_time = tr.back_end.refdef.float_time - time_offset;

                    // set up the transformation matrix
                    tr.back_end.ori = r_rotate_for_entity(&ent, &tr.back_end.view_parms);

                    // set up the dynamic lighting if needed
                    if ent.need_dlights {
                        Self::transform_back_end_dlights(tr);
                    }

                    if ent.e.renderfx & RF_DEPTHHACK != 0 {
                        // hack the depth range to prevent view model from poking into walls
                        depth_range = true;
                    }
                } else {
                    tr.back_end.current_entity = EntityRef::World;
                    tr.back_end.refdef.float_time = original_time;
                    tr.back_end.ori = tr.back_end.view_parms.world;
                    // we have to reset the shaderTime as well otherwise image animations on
                    // the world (like water) continue with the wrong frame
                    tr.tess.shader_time = tr.back_end.refdef.float_time - time_offset;
                    Self::transform_back_end_dlights(tr);
                }

                let mut f = self.frame.borrow_mut();
                f.set_modelview(tr.back_end.ori.model_matrix);
                let ori = tr.back_end.ori;
                f.set_to_world(to_world_axes(ori.axis.map(|a| a.0), ori.origin.0));

                // change depthrange if needed
                if old_depth_range != depth_range {
                    f.set_depth_range(0.0, if depth_range { 0.3 } else { 1.0 });
                    if self.view_jitter.is_some() {
                        let u = DrawUniforms { projection: self.view_projection(&tr.back_end.view_parms, depth_range), ..f.uniforms_value() };
                        f.set_uniforms(u);
                    }
                    old_depth_range = depth_range;
                }
                old_entity_num = entity_num;
            }

            // add the triangles for this surface
            if let Err(e) = tr.rb_surface(draw_surf.surface) {
                result = Err(e);
                break;
            }
        }

        tr.back_end.refdef.float_time = original_time;
        result?;

        // draw the contents of the last shader batch
        if old_shader.is_some() {
            tr.rb_end_surface()?;
        }

        // go back to the world modelview matrix
        {
            let mut f = self.frame.borrow_mut();
            f.set_modelview(tr.back_end.view_parms.world.model_matrix);
            let world = tr.back_end.view_parms.world;
            f.set_to_world(to_world_axes(world.axis.map(|a| a.0), world.origin.0));
            if depth_range {
                f.set_depth_range(0.0, 1.0);
                let u = DrawUniforms { projection: self.view_projection(&tr.back_end.view_parms, false), ..f.uniforms_value() };
                f.set_uniforms(u);
            }
        }

        // (RB_DrawSun is `#if 0` in 1.32)

        // darken down any stencil shadows
        crate::shadows::shadow_finish(tr, &mut self.frame.borrow_mut());

        // add light flares on lights that aren't obscured
        self.rb_render_flares(tr)
    }

    /// `RB_RenderFlares`: the depth test of the view's flares on the GPU
    /// (see [`crate::flares`]: what is recorded so far is submitted and
    /// the answer waited for, as `glReadPixels` does), the fade, and the
    /// flare quads in the 2D projection of the view.
    fn rb_render_flares(&mut self, tr: &mut TrRenderer) -> Q3Result<()> {
        if tr.cvars.r_flares.integer() == 0 {
            return Ok(());
        }
        let to_test = tr.rb_flares_to_test();
        let mut results = None;
        if !to_test.is_empty() {
            // the depth so far
            self.submit_recording();
        }
        // (a depth clear still pending: nothing is drawn, all visible)
        if !to_test.is_empty() && !self.depth_clear {
            if let (Some(gpu), Some(gfx)) = (&self.gpu, &mut self.gfx) {
                let s = &gfx.scene;
                let pm = tr.back_end.view_parms.projection_matrix;
                let points: Vec<FlarePoint> = to_test
                    .iter()
                    .map(|&fi| {
                        let f = &tr.flares.flares[fi];
                        FlarePoint { x: f.window_x, y: f.window_y, depth: flare_test_depth(&pm, f.eye_z) }
                    })
                    .collect();
                if gfx.flare_test.as_ref().is_none_or(|t| t.samples() != s.samples) {
                    gfx.flare_test = Some(FlareTest::new(&gpu.device, s.samples));
                }
                let test = gfx.flare_test.as_ref().expect("flare test");
                results = test.run(&gpu.device, &gpu.queue, &s.depth_view, s.width, s.height, &points);
            }
        }
        let visible = |fi: usize| match &results {
            Some(r) => to_test.iter().position(|&t| t == fi).and_then(|i| r.get(i).copied()).unwrap_or(true),
            None => true,
        };
        if !tr.rb_test_flares(|_, fi| visible(fi)) {
            return Ok(()); // none visible
        }
        let saved = crate::flares::begin_flares_2d(tr, &mut self.frame.borrow_mut());
        let r = tr.rb_draw_flares();
        crate::flares::end_flares_2d(&mut self.frame.borrow_mut(), saved);
        r
    }

    /// `RB_DrawSurfs`.
    fn rb_draw_surfs(&mut self, tr: &mut TrRenderer, refdef: &TrRefdef, view_parms: &ViewParms, first: usize, num: usize) -> Q3Result<()> {
        // our extension: a probe face is copied out before the next view
        // draws over it, and a view before a probe face is finished first
        // (world views otherwise run on until something else comes)
        if refdef.probe_layer.is_some() || self.pending_post.as_ref().is_some_and(|p| p.4.is_some()) {
            self.rb_post_view(tr)?;
        }
        // finish any 2D drawing if needed
        if tr.tess.num_indexes != 0 {
            tr.rb_end_surface()?;
        }
        tr.back_end.refdef = *refdef;
        tr.back_end.view_parms = *view_parms;

        // the frame's first world view that isn't a portal or mirror is
        // the main one: r_taa draws it jittered, and it alone gets TAA and
        // the camera's effects (2D, RDF_NOWORLDMODEL views and sub-views
        // don't)
        let world = refdef.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) == 0;
        let v = view_parms;
        let probe = refdef.probe_layer;
        let main = world && !v.is_portal && probe.is_none() && !self.taa_main_drawn;
        if main {
            self.taa_main_drawn = true;
            if self.post.taa {
                let px = taa::jitter(self.taa_frame);
                self.view_jitter = Some(taa::jitter_ndc(px, v.viewport_width.max(1) as u32, v.viewport_height.max(1) as u32));
            }
            let projection = gl_projection_to_wgpu(&v.projection_matrix);
            self.taa_view = Some((TaaView::new(&projection, &v.world.model_matrix, v.ori.origin.0, self.taa_frame), refdef.time));
            let mut f = self.frame.borrow_mut();
            f.motion.recording = self.motion_enabled && self.post.taa;
            f.motion.jitter = self.view_jitter.unwrap_or([0.0; 2]);
        }
        let r = self.rb_render_draw_surf_list(tr, first, num);
        if main {
            if tr.tess.num_indexes != 0 {
                tr.rb_end_surface()?;
            }
            self.frame.borrow_mut().motion.recording = false;
        }
        self.view_jitter = None;
        r?;
        if world {
            self.pending_post = Some(([v.viewport_x, v.viewport_y, v.viewport_width, v.viewport_height], v.projection_matrix, v.world.model_matrix, main, probe));
        }
        Ok(())
    }

    /// The post-processing point after the world view(s) just drawn,
    /// before anything else lands on them (`rb_post_view` of the GL back
    /// end): records [`Op::EndWorldView`].
    fn rb_post_view(&mut self, tr: &mut TrRenderer) -> Q3Result<()> {
        let Some((viewport, projection, view, taa, probe)) = self.pending_post.take() else { return Ok(()) };
        if tr.tess.num_indexes != 0 {
            tr.rb_end_surface()?;
        }
        // the map's probes, as placed by the front end
        let set = &tr.tr.probes.set;
        if set.as_ref().map(Rc::as_ptr) != self.probe_set.as_ref().map(Rc::as_ptr) {
            self.probe_set = set.clone();
        }
        let mut f = self.frame.borrow_mut();
        if let Some(layer) = probe {
            f.reflect_start = f.reflect.len() as u32;
            f.ops.push(Op::CaptureProbe { viewport, layer });
            return Ok(());
        }
        if taa && self.view_stage.is_some() {
            let rd = &tr.back_end.refdef;
            let all = &tr.back_end_data.dlights;
            let (start, end) = (rd.first_dlight.min(all.len()), (rd.first_dlight + rd.num_dlights).min(all.len()));
            f.main_lights = all[start..end].iter().map(|d| ViewLight { origin: d.origin.0, radius: d.radius, color: d.color.0, additive: d.additive }).collect();
            f.main_fogs = tr.tr.world.as_ref().map_or_else(Vec::new, |w| {
                w.fogs.iter().skip(1).filter(|g| g.parms.depth_for_opaque > 0.0).map(|g| ViewFog { mins: g.bounds[0].0, maxs: g.bounds[1].0, color: g.parms.color.0, depth_for_opaque: g.parms.depth_for_opaque }).collect()
            });
        }
        let reflect = (f.reflect_start, f.reflect.len() as u32 - f.reflect_start);
        f.reflect_start = f.reflect.len() as u32;
        f.ops.push(Op::EndWorldView { viewport, projection, view, taa, reflect });
        Ok(())
    }

    /// `RB_DrawBuffer`: `r_clear` clears the screen for debugging.
    fn rb_draw_buffer(&mut self, tr: &TrRenderer) {
        if tr.cvars.r_clear.integer() != 0 {
            let (w, h) = (tr.gl_config.vid_width, tr.gl_config.vid_height);
            self.clear_color(tr, [0, 0, w, h], [255, 0, 127, 255]);
            self.frame.borrow_mut().ops.push(Op::BeginView);
        }
    }

    /// `RB_SwapBuffers`: finishes the frame and presents it
    /// (`GLimp_EndFrame`).
    fn rb_swap_buffers(&mut self, tr: &mut TrRenderer, com: &mut Common) -> Q3Result<()> {
        // our extension: the pipeline list, once no new pipeline came for a
        // while (a write per room, not per pipeline)
        if self.pipelines.as_ref().and_then(PipelineCache::unsaved_since).is_some_and(|t| t.elapsed() >= PIPELINE_LIST_QUIET) {
            self.save_pipeline_list();
        }
        // finish any 2D drawing if needed
        if tr.tess.num_indexes != 0 {
            tr.rb_end_surface()?;
        }
        // texture swapping test (r_measureOverdraw is not drawn)
        if tr.cvars.r_show_images.integer() != 0 {
            self.rb_show_images(tr);
        }
        self.present_frame(tr, com);
        tr.back_end.projection_2d = false;
        self.taa_frame += 1;
        self.taa_main_drawn = false;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // submitting
    // -----------------------------------------------------------------------

    /// Encodes the recording into `encoder` (see the module docs) and
    /// empties it.
    fn encode_recording(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let settings = self.post_settings();
        let (Some(gpu), Some(pipelines), Some(gfx)) = (&self.gpu, &mut self.pipelines, &mut self.gfx) else { return };
        let device = &gpu.device;
        let frame_rc = self.frame.clone();
        let mut frame = frame_rc.borrow_mut();
        if frame.is_empty() {
            return;
        }

        // a new map's sun map (r_volumetric), drawn once
        if let Some(build) = frame.sun_map_build.take() {
            gfx.sun_map = build.map(|g| {
                let groups: Vec<_> = g
                    .draws
                    .iter()
                    .map(|d| texture_group(device, pipelines, &self.textures, &mut self.samplers, &mut gfx.texture_groups, &gfx.white, d.tex, None))
                    .collect();
                SunMap::new(device, encoder, pipelines, &g, &groups)
            });
        }

        // the frame's buffers, one write each
        let vbytes: &[u8] = bytemuck::cast_slice(&frame.vertices);
        let ibytes: &[u8] = bytemuck::cast_slice(&frame.indices);
        let stride = gfx.uniform_stride as usize;
        let mut ubytes = vec![0u8; frame.uniforms.len() * stride];
        for (i, u) in frame.uniforms.iter().enumerate() {
            ubytes[i * stride..i * stride + DRAW_UNIFORMS_SIZE as usize].copy_from_slice(bytemuck::bytes_of(u));
        }
        gfx.vertices.reserve(device, vbytes.len() as u64);
        gfx.indices.reserve(device, ibytes.len() as u64);
        if gfx.uniforms.reserve(device, ubytes.len() as u64) {
            gfx.uniform_group = uniform_group(device, pipelines, &gfx.uniforms.buffer);
        }
        if !vbytes.is_empty() {
            gpu.queue.write_buffer(&gfx.vertices.buffer, 0, vbytes);
        }
        if !ibytes.is_empty() {
            gpu.queue.write_buffer(&gfx.indices.buffer, 0, ibytes);
        }
        if !ubytes.is_empty() {
            gpu.queue.write_buffer(&gfx.uniforms.buffer, 0, &ubytes);
        }

        // the probes for the static pass's reflections (their mip levels
        // made on first use, before the passes reading them)
        let env_group = if frame.ops.iter().any(|op| matches!(op, Op::Draw(d) if d.key.lit.env)) {
            self.probes.as_mut().and_then(|m| m.env_group(device, encoder, pipelines.env_bind_group_layout())).cloned()
        } else {
            None
        };

        // pipelines and texture bind groups of the draws
        let mut resolved = Vec::with_capacity(frame.ops.len());
        for op in &frame.ops {
            let Op::Draw(d) = op else {
                resolved.push(None);
                continue;
            };
            let pipeline = pipelines.get(device, d.key).clone();
            let group = texture_group(device, pipelines, &self.textures, &mut self.samplers, &mut gfx.texture_groups, &gfx.white, d.tex0, d.tex1);
            resolved.push(Some((pipeline, group)));
        }

        let (tw, th) = (gfx.scene.width, gfx.scene.height);
        let mut pass: Option<wgpu::RenderPass<'static>> = None;
        let mut cur_pipeline = None;
        let mut cur_viewport = None;
        let mut cur_uniform = None;
        let mut cur_group = None;
        let mut visible = true;
        // the sun shadows: the current view's map has casters; group 2 is
        // bound in the current pass
        let mut shadow_casters = false;
        let mut shadow_view = 0;
        // the dlights' maps: the current view's, if it has any
        let mut dlight_view = None;
        // what group 2 of the current pass holds: 1 the sun's maps, 2 the
        // dlights'
        let mut group2 = 0u8;
        // group 3 of the current pass holds the probes (LitKey::env)
        let mut group3 = false;
        for (op, res) in frame.ops.iter().zip(&resolved) {
            match op {
                Op::ShadowMap(i) => {
                    pass = None;
                    let Some(view) = frame.shadow.views.get(*i as usize) else { continue };
                    shadow_casters = (!view.casters.is_empty() || view.debug || view.tint) && (*i as usize) < crate::shadowmap::MAX_SHADOW_VIEWS;
                    if !shadow_casters {
                        continue;
                    }
                    shadow_view = *i as usize;
                    let draws: Vec<_> = view
                        .casters
                        .iter()
                        .map(|c| {
                            let p = pipelines.caster(device, c.atest).clone();
                            (*c, p, texture_group(device, pipelines, &self.textures, &mut self.samplers, &mut gfx.texture_groups, &gfx.white, c.tex, None))
                        })
                        .collect();
                    let target = gfx.shadow.get_or_insert_with(|| ShadowTarget::new(device, pipelines));
                    target.write(&gpu.queue, shadow_view, view);
                    target.encode(encoder, &draws, &gfx.uniform_group, gfx.uniform_stride, &gfx.vertices.buffer, &gfx.indices.buffer);
                }
                Op::DlightShadowMap(i) => {
                    pass = None;
                    let i = *i as usize;
                    dlight_view = None;
                    let Some(view) = frame.dlight.views.get(i).filter(|_| i < crate::shadowmap::MAX_SHADOW_VIEWS) else { continue };
                    let draws: Vec<_> = view
                        .casters
                        .iter()
                        .map(|c| {
                            let p = pipelines.caster(device, c.atest).clone();
                            (*c, p, texture_group(device, pipelines, &self.textures, &mut self.samplers, &mut gfx.texture_groups, &gfx.white, c.tex, None))
                        })
                        .collect();
                    let target = gfx.dlight_shadow.get_or_insert_with(|| {
                        let size = crate::dlightshadow::DLIGHT_SHADOW_SIZE;
                        ShadowTarget::with_layers(device, pipelines, "q3 dlight shadow maps", size, crate::dlightshadow::LAYERS)
                    });
                    target.write_bytes(&gpu.queue, i, bytemuck::bytes_of(&view.uniforms()));
                    target.encode(encoder, &draws, &gfx.uniform_group, gfx.uniform_stride, &gfx.vertices.buffer, &gfx.indices.buffer);
                    dlight_view = Some(i);
                }
                Op::BeginView => {
                    pass = None;
                    self.depth_clear = true;
                }
                Op::CaptureProbe { viewport, layer } => {
                    pass = None;
                    let Some(set) = &self.probe_set else { continue };
                    if self.probes.as_ref().is_none_or(|m| !Rc::ptr_eq(&m.set, set)) {
                        self.probes = Some(crate::probes::ProbeMaps::new(device, &gpu.queue, set.clone()));
                    }
                    if let (Some(m), Some(rect)) = (&mut self.probes, wgpu_rect(viewport[0], viewport[1], viewport[2], viewport[3], tw, th)) {
                        m.capture(encoder, &gfx.scene.color, rect, *layer as usize);
                    }
                }
                Op::EndWorldView { viewport, projection, view, taa, reflect } => {
                    pass = None;
                    let main_view = if *taa { self.taa_view.take() } else { None };
                    let taa_view = main_view.filter(|_| settings.taa);
                    let camera_view = main_view.filter(|_| settings.camera.any());
                    // post-processing of the world view (SSR, SSAO, bloom,
                    // TAA, the camera's effects)
                    if let Some(vp) = wgpu_rect(viewport[0], viewport[1], viewport[2], viewport[3], tw, th) {
                        let projection = gl_projection_to_wgpu(projection);
                        let s = &gfx.scene;
                        let reflectors = &frame.reflect[reflect.0 as usize..(reflect.0 + reflect.1) as usize];
                        let ssr = settings.ssr.is_some() && !reflectors.is_empty();
                        let needs_depth = settings.ssao.is_some() || taa_view.is_some() || camera_view.is_some() || ssr || (settings.volumetric.is_some() && gfx.sun_map.is_some());
                        let msaa = gfx.msaa_post.as_ref().filter(|_| needs_depth || settings.bloom.is_some());
                        if let Some(m) = msaa
                            && needs_depth
                        {
                            m.resolve_depth(device, encoder, s, vp);
                        }
                        if ssr {
                            // the view's reflective surfaces into the mask
                            let draws: Vec<MaskDraw> = reflectors
                                .iter()
                                .filter_map(|d| {
                                    let v = frame.viewports[d.viewport as usize];
                                    let rect = wgpu_rect(v.x, v.y, v.width, v.height, tw, th)?;
                                    Some(MaskDraw { draw: *d, rect, depth: (v.min_depth, v.max_depth) })
                                })
                                .collect();
                            let mask = gfx.post_surface.ssr_mask(device, tw, th);
                            let rm = gfx.reflect_mask.get_or_insert_with(|| ReflectMask::new(device, pipelines));
                            rm.encode(device, encoder, mask, &s.depth_sample_view, &draws, &gfx.uniform_group, gfx.uniform_stride, &gfx.vertices.buffer, &gfx.indices.buffer);
                        }
                        if *taa
                            && let Some(stage) = &mut self.view_stage
                        {
                            let f = ViewFrame { scene: &s.color_view, depth: &s.depth_sample_view, viewport: vp, projection, view: *view, lights: &frame.main_lights, fogs: &frame.main_fogs };
                            stage.apply(device, encoder, &f);
                        }
                        let sun = gfx.sun_map.as_ref().filter(|_| settings.volumetric.is_some()).map(|m| sun_shafts(m, view));
                        let probes = self.probes.as_ref().filter(|m| m.ready() && self.probe_set.as_ref().is_some_and(|s| Rc::ptr_eq(s, &m.set)));
                        let inputs = ViewInputs { reflections: ssr, sun, probes, view: *view };
                        gfx.post_surface.apply_view(device, encoder, &s.color_view, &s.depth_sample_view, vp, &projection, &inputs, &settings);
                        if let Some((v, _)) = &taa_view {
                            let motion = if self.motion_enabled {
                                let m = self.motion.get_or_insert_with(|| MotionPass::new(device));
                                m.draw(device, encoder, &frame.motion, v, vp, (tw, th), &gfx.vertices.buffer, &gfx.indices.buffer)
                            } else {
                                None
                            };
                            gfx.post_surface.apply_taa(device, encoder, &s.color_view, &s.depth_sample_view, vp, v, motion);
                        }
                        if let Some((v, time)) = &camera_view {
                            gfx.post_surface.apply_camera(device, encoder, &s.color_view, &s.depth_sample_view, vp, &projection, (v, *time), &settings);
                        }
                        if let Some(m) = msaa {
                            m.restore_color(device, encoder, s, vp);
                        }
                    }
                }
                Op::Draw(d) => {
                    let Some((pipeline, group)) = res else { continue };
                    let p = match &mut pass {
                        Some(p) => p,
                        None => {
                            let load = if self.frame_start { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load };
                            let clear = self.frame_start || self.depth_clear;
                            let s = &gfx.scene;
                            let mut p = encoder
                                .begin_render_pass(&wgpu::RenderPassDescriptor {
                                    label: Some("q3 scene"),
                                    color_attachments: &[Some(s.color_attachment(load))],
                                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                                        view: &s.depth_view,
                                        depth_ops: Some(wgpu::Operations {
                                            load: if clear { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                                            store: wgpu::StoreOp::Store,
                                        }),
                                        stencil_ops: Some(wgpu::Operations {
                                            load: if clear { wgpu::LoadOp::Clear(0) } else { wgpu::LoadOp::Load },
                                            store: wgpu::StoreOp::Store,
                                        }),
                                    }),
                                    timestamp_writes: None,
                                    occlusion_query_set: None,
                                    multiview_mask: None,
                                })
                                .forget_lifetime();
                            self.frame_start = false;
                            self.depth_clear = false;
                            p.set_vertex_buffer(0, gfx.vertices.buffer.slice(..));
                            p.set_index_buffer(gfx.indices.buffer.slice(..), wgpu::IndexFormat::Uint32);
                            group2 = 0;
                            group3 = false;
                            cur_pipeline = None;
                            cur_viewport = None;
                            cur_uniform = None;
                            cur_group = None;
                            pass.insert(p)
                        }
                    };
                    if cur_viewport != Some(d.viewport) {
                        cur_viewport = Some(d.viewport);
                        let v = frame.viewports[d.viewport as usize];
                        visible = match wgpu_rect(v.x, v.y, v.width, v.height, tw, th) {
                            Some([x, y, w, h]) => {
                                p.set_viewport(x as f32, y as f32, w as f32, h as f32, v.min_depth, v.max_depth);
                                p.set_scissor_rect(x, y, w, h);
                                true
                            }
                            None => false,
                        };
                    }
                    if !visible {
                        continue;
                    }
                    if d.key.lit.pass.is_shadow() {
                        // a sun shadow receiver: nothing to do without a
                        // caster; else the shadow map in group 2
                        let Some(shadow) = gfx.shadow.as_ref().filter(|_| shadow_casters) else { continue };
                        if group2 != 1 {
                            group2 = 1;
                            p.set_bind_group(2, shadow.group(), &[ShadowTarget::offset(shadow_view)]);
                        }
                    } else if d.key.lit.dlight_shadow {
                        // a shadowed dlight: its view's cube maps in group 2
                        let (Some(shadow), Some(v)) = (gfx.dlight_shadow.as_ref(), dlight_view) else { continue };
                        if group2 != 2 {
                            group2 = 2;
                            p.set_bind_group(2, shadow.group(), &[ShadowTarget::offset(v)]);
                        }
                    } else if d.key.lit.env {
                        // the static pass with reflections: the probes in
                        // group 3 (none since the map changed: not drawn)
                        let Some(env) = &env_group else { continue };
                        if !group3 {
                            group3 = true;
                            p.set_bind_group(3, env, &[]);
                        }
                    }
                    if cur_pipeline != Some(d.key) {
                        cur_pipeline = Some(d.key);
                        p.set_pipeline(pipeline);
                    }
                    if cur_uniform != Some(d.uniform) {
                        cur_uniform = Some(d.uniform);
                        p.set_bind_group(0, &gfx.uniform_group, &[(d.uniform as u64 * gfx.uniform_stride) as u32]);
                    }
                    if cur_group != Some((d.tex0, d.tex1)) {
                        cur_group = Some((d.tex0, d.tex1));
                        p.set_bind_group(1, group, &[]);
                    }
                    p.draw_indexed(d.first_index..d.first_index + d.index_count, d.base_vertex, 0..1);
                }
            }
        }
        drop(pass);
        frame.clear();
    }

    /// Submits what was recorded (at the end of a run of the queue that
    /// doesn't end the frame).
    fn submit_recording(&mut self) {
        let Some(gpu) = &self.gpu else { return };
        if self.frame.borrow().is_empty() {
            return;
        }
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("q3 scene") });
        self.encode_recording(&mut encoder);
        let gpu = self.gpu.as_ref().expect("gpu");
        gpu.queue.submit([encoder.finish()]);
    }

    /// The surface texture for this frame, unless the window has none:
    /// after an occluded or timed out request, none is asked for again for
    /// [`SURFACE_RETRY`] (each request blocks).
    fn acquire(&mut self) -> Option<wgpu::SurfaceTexture> {
        if self.surface_retry.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        let gpu = self.gpu.as_mut()?;
        match gpu.acquire() {
            Acquire::Frame(t) => {
                self.surface_retry = None;
                Some(t)
            }
            Acquire::Skip => None,
            Acquire::Unavailable => {
                self.surface_retry = Some(Instant::now() + SURFACE_RETRY);
                None
            }
        }
    }

    /// `RB_SwapBuffers` / `GLimp_EndFrame`: the rest of the frame, the
    /// present pass into the surface (if there is one), the pending
    /// screenshot, and the present. Follows drawable resizes and
    /// `r_swapInterval`.
    ///
    /// The present pass is [`PostChain::present`] (overbright `2^bits`,
    /// `pow(c, 1/gamma)`, the `r_tonemap` shoulder, grading, FXAA,
    /// sharpening as configured).
    fn present_frame(&mut self, tr: &mut TrRenderer, com: &mut Common) {
        let (w, h) = self.window.drawable_size();
        if let Some(gpu) = &mut self.gpu {
            gpu.update(w, h, tr.cvars.r_swap_interval.integer());
            if gpu.hdr && self.headroom.1.is_none_or(|t| t.elapsed().as_secs_f32() >= 1.0) {
                self.headroom = (gpu.headroom(), Some(Instant::now()));
            }
        }
        let surface = self.acquire();
        let settings = self.post_settings();
        let Some(gpu) = &self.gpu else { return };
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("q3 frame") });
        self.encode_recording(&mut encoder);
        let (Some(gpu), Some(gfx)) = (&self.gpu, &mut self.gfx) else { return };
        let view = surface.as_ref().map(|s| s.texture.create_view(&wgpu::TextureViewDescriptor::default()));
        if let Some(view) = &view {
            gfx.post_surface.present(&gpu.device, &mut encoder, &gfx.scene.color_view, view, &settings);
        }
        gpu.queue.submit([encoder.finish()]);

        let shots = std::mem::take(&mut self.screenshots);
        if !shots.is_empty() {
            match self.read_frame() {
                Some((rgba, fw, fh)) => {
                    for shot in shots {
                        let pixels = targets::rgb_bottom_up(&rgba, fw, fh, shot.x, shot.y, shot.width, shot.height);
                        // the present pass applied the gamma already
                        tr.r_write_screenshot(com, shot.width, shot.height, pixels, &shot.file_name, shot.jpeg, false);
                    }
                }
                None => com_printf!("WARNING: screenshot: the frame could not be read back\n"),
            }
        }
        if let (Some(gpu), Some(s)) = (&self.gpu, surface) {
            gpu.present(s);
        }
        self.frame_start = true;
        self.depth_clear = true;
    }

    /// The last finished frame through the present pass, read back:
    /// `(rgba, width, height)`, top row first.
    fn read_frame(&mut self) -> Option<(Vec<u8>, u32, u32)> {
        // an 8-bit SDR image, as without r_hdr
        let settings = PostSettings { hdr_peak: 1.0, ..self.post_settings() };
        let (gpu, gfx) = (self.gpu.as_ref()?, self.gfx.as_mut()?);
        let device = &gpu.device;
        let (w, h) = (gfx.scene.width, gfx.scene.height);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("q3 readback") });
        let (texture, view) = gfx.scene.readback(device);
        let (texture, view) = (texture.clone(), view.clone());
        gfx.post_readback.present(device, &mut encoder, &gfx.scene.color_view, &view, &settings);
        let row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("q3 readback"),
            size: row as u64 * h as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        rx.recv().ok()?.ok()?;
        let data = buffer.get_mapped_range(..).ok()?;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            let o = y * row as usize;
            rgba.extend_from_slice(&data[o..o + w as usize * 4]);
        }
        drop(data);
        buffer.unmap();
        Some((rgba, w, h))
    }

    /// Drops the cached bind groups that use image `index`.
    fn forget_image(&mut self, index: ImageIndex) {
        if let Some(gfx) = &mut self.gfx {
            gfx.texture_groups.retain(|k, _| k.0.image != index && k.1.is_none_or(|t| t.image != index));
        }
    }
}

/// The post-processing cvars (our extensions): `r_ssao` (2 shows the
/// occlusion), `r_ssao_radius`, `r_ssao_intensity` and `r_bloom`,
/// `r_bloom_threshold`, `r_bloom_intensity` as the GL back end reads them
/// (`rb_post_view`; the bloom threshold still in displayed units), and the
/// wgpu-only `r_taa`, `r_fxaa`, `r_sharpen` (0..1), `r_saturation`,
/// `r_contrast`, and the camera's `r_dof`, `r_motionBlur`, `r_vignette`,
/// `r_filmGrain`, `r_chromaticAberration`.
/// The present ramp is left neutral.
fn post_cvars(cv: &RendererCvars) -> PostSettings {
    let ssao = cv.r_ssao.integer();
    PostSettings {
        bloom: (cv.r_bloom.integer() != 0).then(|| (cv.r_bloom_threshold.value().max(0.0), cv.r_bloom_intensity.value().max(0.0))),
        ssao: (ssao != 0).then(|| SsaoSettings { radius: cv.r_ssao_radius.value().max(1.0), intensity: cv.r_ssao_intensity.value().max(0.0), show: ssao == 2 }),
        ssr: (cv.r_ssr.integer() != 0).then(|| SsrSettings { show: cv.r_ssr.integer() == 2 }),
        volumetric: (cv.r_volumetric.integer() != 0)
            .then(|| VolumetricSettings { intensity: cv.r_volumetric_intensity.value().clamp(0.0, 16.0), show: cv.r_volumetric.integer() == 2 }),
        taa: cv.r_taa.integer() != 0,
        camera: CameraSettings {
            dof: cv.r_dof.value().clamp(0.0, 4.0),
            motion_blur: cv.r_motion_blur.value().clamp(0.0, 4.0),
            vignette: cv.r_vignette.value().clamp(0.0, 1.0),
            grain: cv.r_film_grain.value().clamp(0.0, 1.0),
            chromatic: cv.r_chromatic_aberration.value().clamp(0.0, 16.0),
        },
        fxaa: cv.r_fxaa.integer() != 0,
        sharpen: cv.r_sharpen.value().clamp(0.0, 1.0),
        saturation: cv.r_saturation.value().clamp(0.0, 4.0),
        contrast: cv.r_contrast.value().clamp(0.0, 4.0),
        hdr_peak: cv.r_hdr_peak.value().clamp(1.0, 64.0),
        ..PostSettings::default()
    }
}

/// What the volumetric light needs of the sun map `m` for a view whose
/// world modelview is `view` (rigid: GL eye space from the world).
fn sun_shafts<'a>(m: &'a SunMap, view: &[f32; 16]) -> SunShafts<'a> {
    // the inverse of the view: the rotation transposed, the origin
    let r = |row: usize, col: usize| view[col * 4 + row];
    let t = [view[12], view[13], view[14]];
    let mut inv = crate::frame::IDENTITY;
    for row in 0..3 {
        for col in 0..3 {
            inv[col * 4 + row] = r(col, row);
        }
        inv[12 + row] = -(0..3).map(|k| r(k, row) * t[k]).sum::<f32>();
    }
    let w = &m.world_to_clip;
    let d = m.direction;
    let sun_eye = std::array::from_fn(|row| (0..3).map(|k| r(row, k) * d[k]).sum::<f32>());
    SunShafts {
        map: &m.view,
        eye_to_light: crate::shadowmap::mat4_mul(w, &inv),
        sun_eye,
        depth_scale: (w[2] * w[2] + w[6] * w[6] + w[10] * w[10]).sqrt(),
        color: [m.light[0] / 255.0, m.light[1] / 255.0, m.light[2] / 255.0],
    }
}

/// Group 1 of a draw: textures `tex0` and `tex1` (`None`: `tex0` again)
/// with their samplers, from `groups` or made and kept there.
#[allow(clippy::too_many_arguments)]
fn texture_group(
    device: &wgpu::Device,
    pipelines: &PipelineCache,
    textures: &Textures,
    samplers: &mut SamplerCache,
    groups: &mut HashMap<(TexBinding, Option<TexBinding>), wgpu::BindGroup>,
    white: &wgpu::TextureView,
    tex0: TexBinding,
    tex1: Option<TexBinding>,
) -> wgpu::BindGroup {
    if let Some(g) = groups.get(&(tex0, tex1)) {
        return g.clone();
    }
    let view = |t: TexBinding| textures.view(t.image).unwrap_or(white);
    let t1 = tex1.unwrap_or(tex0);
    let s0 = samplers.get(device, tex0.sampler).clone();
    let s1 = samplers.get(device, t1.sampler).clone();
    let g = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("q3 stage textures"),
        layout: pipelines.texture_bind_group_layout(),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view(tex0)) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&s0) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(view(t1)) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&s1) },
        ],
    });
    groups.insert((tex0, tex1), g.clone());
    g
}

/// Group 0 over the uniform buffer `buffer`.
fn uniform_group(device: &wgpu::Device, pipelines: &PipelineCache, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("q3 draw uniforms"),
        layout: pipelines.view_bind_group_layout(),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: NonZeroU64::new(DRAW_UNIFORMS_SIZE) }),
        }],
    })
}

impl Backend for WgpuBackend {
    /// `GLimp_Init` / `InitOpenGL`: the window for `r_mode` (falling back
    /// to mode 3 windowed), the device, `glConfig`, and the frame targets.
    fn init(&mut self, tr: &mut TrRenderer, com: &mut Common) -> Q3Result<()> {
        com_printf!("Initializing wgpu subsystem\n");
        let mut started = None;
        for (m, fullscreen) in tr.glimp_mode_attempts() {
            let Some((vm, aspect)) = tr.glimp_video_mode(com, m, fullscreen) else { continue };
            let supersample = vm.supersample.clamp(1, 2);
            if let Some((ctx, handle)) = self.window.set_mode(vm) {
                started = Some((m, ctx, handle, aspect, supersample));
                break;
            }
            com_printf!("...failed to set mode {}\n", m);
        }
        let Some((mode, ctx, handle, mode_aspect, supersample)) = started else {
            fatal_error!("GLimp_Init() - could not open the window");
        };
        // r_supersample (with r_fbo in the GL version, always here): the
        // scene and glConfig are that many times the drawable, and the
        // present pass samples them down bilinearly (2x: a 2x2 box)
        let scene_ctx = ContextInfo { width: ctx.width * supersample, height: ctx.height * supersample, ..ctx };
        tr.glimp_fill_config(com, mode, &scene_ctx, mode_aspect);
        if supersample > 1 {
            com_printf!("...supersampling: scene {}x{} for a {}x{} drawable\n", scene_ctx.width, scene_ctx.height, ctx.width, ctx.height);
        }

        let interval = tr.cvars.r_swap_interval.integer();
        tr.cvars.r_swap_interval.set_modified(false);
        let gpu = match Gpu::new(handle, ctx.width.max(1) as u32, ctx.height.max(1) as u32, interval, tr.cvars.r_hdr.integer() != 0, self.optional_features) {
            Ok(gpu) => gpu,
            Err(e) => fatal_error!("GLimp_Init() - wgpu: {}", e),
        };
        let info = gpu.adapter.get_info();
        let c = &mut tr.gl_config;
        copy_config_string(&mut c.vendor_string, &format!("wgpu ({:?})", info.backend));
        copy_config_string(&mut c.renderer_string, &info.name);
        copy_config_string(&mut c.version_string, format!("wgpu 30 {} {}", info.driver, info.driver_info).trim_end());
        copy_config_string(&mut c.extensions_string, "");
        c.max_texture_size = gpu.device.limits().max_texture_dimension_2d.min(i32::MAX as u32) as i32;
        // two texture units: lightmaps go to the second (multitexture
        // collapse), the stage iterators blend them in a shader
        c.max_active_textures = 2;
        c.texture_env_add_available = (tr.cvars.r_ext_texture_env_add.integer() != 0) as i32;
        // the present pass applies gamma and overbright to the drawable
        c.device_supports_gamma = 1;
        com_printf!("...using {} ({:?})\n", info.name, info.backend);
        if gpu.hdr {
            com_printf!("...extended range output (r_hdr), headroom {:.1}\n", gpu.headroom());
        }

        // our extension: the modern lighting's cvars (latched ones apply here)
        crate::lighting::register(&mut com.cvars);
        let offset = PolygonOffset { factor: tr.cvars.r_offset_factor.value(), units: tr.cvars.r_offset_units.value() };
        let mut pipelines = PipelineCache::with_patches(&gpu.device, offset, &self.shader_patches);
        // our extension: build the pipelines of earlier runs now, behind
        // the loading screen, not at their first sight in the game
        let list = com.fs.home_os_path(PIPELINE_LIST);
        if let Ok(text) = std::fs::read_to_string(&list) {
            let t = std::time::Instant::now();
            let n = pipelines.prewarm(&gpu.device, &text);
            com_printf!("...prewarmed {} pipelines in {} ms\n", n, t.elapsed().as_millis());
        }
        self.pipeline_list = Some(list);
        self.pipelines = Some(pipelines);
        self.gpu = Some(gpu);
        self.create_gfx(tr);
        // our extension: every shader variant of these settings, so that
        // none compiles at its first sight in the game (the portal of a
        // teleporter), even on a first run with no list
        let targets = self.frame.borrow().targets;
        if let (Some(gpu), Some(pipelines)) = (&self.gpu, &mut self.pipelines) {
            let t = std::time::Instant::now();
            let before = pipelines.len();
            for key in crate::stage::shader_variant_keys(&crate::lighting::settings(), self.env_reflect, targets) {
                pipelines.get(&gpu.device, key);
            }
            let n = pipelines.len() - before;
            com_printf!("...built {} shader variants in {} ms\n", n, t.elapsed().as_millis());
        }
        Ok(())
    }

    /// Material maps are drawn through the normal maps, so only under
    /// `r_normalMapping`.
    fn probe_face_size(&self) -> u32 {
        self.probe_face_size
    }
    fn wants_material_maps(&self) -> bool {
        crate::lighting::settings().normal_mapping
    }

    fn upload_image(&mut self, index: ImageIndex, image: &Image, plan: &UploadPlan) {
        let Some(gpu) = &self.gpu else { return };
        self.textures.upload(&gpu.device, &gpu.queue, index, image, plan);
        self.forget_image(index);
    }

    fn update_image(&mut self, index: ImageIndex, width: i32, height: i32, rgba: &[u8]) {
        let Some(gpu) = &self.gpu else { return };
        if self.textures.update(&gpu.device, &gpu.queue, index, width, height, rgba) {
            self.forget_image(index);
        }
    }

    /// `RB_ExecuteRenderCommands`; the recording is submitted at the end.
    fn execute(&mut self, tr: &mut TrRenderer, com: &mut Common, cmds: &[RenderCommand]) -> Q3Result<()> {
        if self.gfx.is_none() {
            return Ok(());
        }
        self.begin_execute(tr);
        let mut result = Ok(());
        for cmd in cmds {
            // before anything else lands on the world view: 2D, or another
            // view (the HUD's 3D models clear the depth); a world view
            // after it is its main view after a portal's, which waits
            if !matches!(cmd, RenderCommand::DrawSurfs { refdef, .. } if refdef.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) == 0) {
                result = self.rb_post_view(tr);
                if result.is_err() {
                    break;
                }
            }
            result = match cmd {
                RenderCommand::SetColor { color } => {
                    Self::rb_set_color(tr, *color);
                    Ok(())
                }
                &RenderCommand::StretchPic { shader, x, y, w, h, s1, t1, s2, t2 } => self.rb_stretch_pic(tr, shader, x, y, w, h, s1, t1, s2, t2),
                RenderCommand::DrawSurfs { refdef, view_parms, first_draw_surf, num_draw_surfs } => {
                    self.rb_draw_surfs(tr, refdef, view_parms, *first_draw_surf, *num_draw_surfs)
                }
                RenderCommand::DrawBuffer { .. } => {
                    self.rb_draw_buffer(tr);
                    Ok(())
                }
                RenderCommand::SwapBuffers => self.rb_swap_buffers(tr, com),
                // RB_TakeScreenshotCmd: read at the end of the frame, after
                // its 2D (as the GL back end does with the shader gamma)
                RenderCommand::Screenshot { x, y, width, height, file_name, jpeg } => {
                    self.screenshots.push(PendingShot { x: *x, y: *y, width: *width, height: *height, file_name: file_name.clone(), jpeg: *jpeg });
                    Ok(())
                }
            };
            if result.is_err() {
                break;
            }
        }
        if result.is_ok() {
            result = self.rb_post_view(tr);
        }
        self.submit_recording();
        result
    }

    fn set_present(&mut self, params: PresentParams) {
        self.present = params;
    }

    /// `RE_StretchRaw`'s quad (`RB_SetGL2D`, `glColor3f( tr.identityLight
    /// )`, `GL_QUADS` with half-texel insets).
    fn stretch_raw(&mut self, tr: &mut TrRenderer, x: i32, y: i32, w: i32, h: i32, cols: i32, rows: i32, image: ImageIndex) {
        if self.gfx.is_none() {
            return;
        }
        self.begin_execute(tr);
        self.rb_set_gl_2d(tr);
        let il = (tr.tr.identity_light * 255.0).round().clamp(0.0, 255.0) as u8;
        let (cf, rf) = (cols as f32, rows as f32);
        let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
        let (s0, s1, t0, t1) = (0.5 / cf, (cf - 0.5) / cf, 0.5 / rf, (rf - 0.5) / rf);
        let corners = [([x, y], [s0, t0]), ([x + w, y], [s1, t0]), ([x + w, y + h], [s1, t1]), ([x, y + h], [s0, t1])];
        let mut f = self.frame.borrow_mut();
        let base = f.push_vertices(corners.into_iter().map(|([px, py], tc)| StageVertex { position: [px, py, 0.0], tc0: tc, tc1: tc, color: [il, il, il, 255] }));
        let indices = f.push_indices(&[0, 1, 2, 0, 2, 3]);
        let bits = GLS_DEPTHTEST_DISABLE | GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA;
        let key = PipelineKey::new(bits, CullType::TwoSided, false, false, TexEnv::None, false, f.targets);
        let sampler = SamplerKey { clamp: true, mipmap: false, mode: f.texture_mode, anisotropy: 1 };
        f.draw(key, TexBinding { image, sampler }, None, indices, base);
    }

    fn read_pixels(&mut self, tr: &mut TrRenderer) -> Option<Vec<u8>> {
        let (rgba, w, h) = self.read_frame()?;
        Some(targets::rgb_bottom_up(&rgba, w, h, 0, 0, tr.gl_config.vid_width, tr.gl_config.vid_height))
    }

    /// `RE_Shutdown`: the textures go (`R_DeleteTextures`); with
    /// `destroy_window` the device and the window too (`GLimp_Shutdown`).
    fn shutdown(&mut self, destroy_window: bool) {
        self.save_pipeline_list();
        self.textures.clear();
        self.frame.borrow_mut().clear();
        self.pending_post = None;
        self.taa_view = None;
        self.probes = None;
        self.probe_set = None;
        self.screenshots.clear();
        if let Some(gfx) = &mut self.gfx {
            gfx.texture_groups.clear();
            // a map change: no history carries over
            gfx.post_surface.reset_taa();
        }
        if destroy_window {
            self.gfx = None;
            // made on the device at the first moving model; a vid_restart
            // makes a new device, and the old one's layout panicked in
            // `MotionPass::draw` (wgpu's "non-existent resource")
            self.motion = None;
            self.pipelines = None;
            self.samplers.clear();
            self.gpu = None;
            self.window.shutdown(true);
        }
    }
}

/// The target formats a [`Frame`] starts with, before the device exists
/// (`create_gfx` replaces the frame with the real ones).
pub fn initial_targets() -> TargetFormats {
    TargetFormats { color: SCENE_FORMAT, sample_count: 1, depth: Some(targets::DEPTH_FORMAT) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ortho_maps_the_virtual_screen() {
        let m = gl_projection_to_wgpu(&ortho_2d(640.0, 480.0));
        let p = |x: f32, y: f32| [m[0] * x + m[4] * y + m[12], m[1] * x + m[5] * y + m[13], m[14]];
        assert_eq!(p(0.0, 0.0), [-1.0, 1.0, 0.0]);
        assert_eq!(p(640.0, 480.0), [1.0, -1.0, 0.0]);
    }

    #[test]
    fn gl_rects_flip_and_clip() {
        assert_eq!(wgpu_rect(0, 0, 640, 480, 640, 480), Some([0, 0, 640, 480]));
        // the lower left quarter
        assert_eq!(wgpu_rect(0, 0, 320, 240, 640, 480), Some([0, 240, 320, 240]));
        assert_eq!(wgpu_rect(600, 0, 100, 10, 640, 480), Some([600, 470, 40, 10]));
        assert_eq!(wgpu_rect(0, 0, 0, 10, 640, 480), None);
    }
}
