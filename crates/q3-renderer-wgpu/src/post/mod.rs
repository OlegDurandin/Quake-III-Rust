//! The post-processing chain of the wgpu renderer.
//!
//! Not in Quake III 1.32: ports of the GL renderer's extensions in
//! `q3-platform` (`scene.rs` `r_fbo`, `bloom.rs` `r_bloom`, `ssao.rs`
//! `r_ssao`) plus temporal antialiasing, FXAA, contrast-adaptive
//! sharpening and colour grading, written against plain wgpu.
//!
//! # Frame
//!
//! The renderer draws the frame into a single-sampled [`SCENE_FORMAT`]
//! texture (resolve multisampling first) with a depth buffer of the same
//! size. Then, per frame:
//!
//! 1. [`PostChain::apply_view`] after the world view is drawn and before
//!    the 2D: screen-space reflections ([`ssr`], `r_ssr`, ours), SSAO,
//!    the light in the air ([`volumetric`], `r_volumetric`, ours), then
//!    bloom, in place on the view's rectangle of the scene texture
//!    (as the GL version does, so the HUD neither glows nor darkens).
//! 2. [`PostChain::apply_taa`] after that, for the frame's main world view
//!    alone (`r_taa`, see [`taa`]): the view, drawn with a sub-pixel
//!    jitter, blended with its reprojected history, in place. Last among
//!    the view passes, so it also smooths the SSAO pattern and bloom's
//!    flicker on aliased highlights; before the 2D, so the HUD is never
//!    blended.
//! 3. [`PostChain::present`] at the end: the scene into the output
//!    (swapchain) texture, through
//!    - **present**: overbright `2^bits`, gamma `pow(c, 1/gamma)`, the
//!      `r_tonemap` shoulder above [`TONEMAP_KNEE`] (else the clamp), then
//!      grading (saturation about the luma, contrast about 0.5). This turns
//!      the linear, unbounded scene into display-referred 0..1 values;
//!      grading is per pixel, so it rides along instead of costing a pass
//!      (a 3D LUT would go here too).
//!    - **FXAA**: (redundant after TAA) its thresholds are perceptual and assume gamma-space
//!      0..1 input; on the HDR scene, overbright highlights would swamp
//!      the edge detection and blends would be wrong after the shoulder.
//!    - **sharpen** (CAS): last, so FXAA sees the edges unsharpened (a
//!      sharpened staircase is harder to find and smooth), and the
//!      sharpening restores texture detail FXAA's sub-pixel blend softened.
//!
//!    Whichever of these is enabled last writes the output directly, so
//!    there is no final copy: one pass with FXAA and sharpening off, three
//!    with both on. Intermediates are [`INTERMEDIATE_FORMAT`] (the values
//!    are display bytes by then).
//!
//! # Conventions (the renderer must conform)
//!
//! - Pixel rectangles (`viewport`) are `[x, y, w, h]` in framebuffer pixels
//!   with the origin at the **top left** (wgpu's), inside the scene texture.
//! - NDC +y is up and the projection does not flip y: row 0 of the
//!   framebuffer is NDC y = +1.
//! - Projection matrices are column-major `[f32; 16]` (OpenGL order,
//!   element `m[col * 4 + row]`), mapping eye space (looking down -z) to
//!   clip space.
//! - [`PostChain::apply_view`] takes the matrix the wgpu renderer draws
//!   with, whose clip z is in wgpu's 0..w: the GL projection of
//!   `R_SetupProjection` with z remapped as `z' = 0.5 z + 0.5 w`
//!   ([`gl_to_wgpu_projection`]). With the viewport depth range 0..1 the
//!   window depth is then exactly GL's, so the weapon's depth hack
//!   (viewport depth range 0..0.3, `RF_DEPTHHACK`) and the sky (depth 1,
//!   cleared to 1.0) are recognised by the same thresholds. Any perspective
//!   matrix with `m[11] == -1` and clip z in 0..w works; others skip SSAO.
//! - Scene and depth have the same size, passed to [`PostChain::resize`];
//!   the output of [`PostChain::present`] may be another size: the scene
//!   is sampled bilinearly into it (`r_supersample 2` presents a scene
//!   twice the output's size, a 2x2 box), and FXAA and sharpening run at
//!   the output's size.
//!
//! Uniforms go into a small buffer made per draw, so several views or
//! frames may be encoded before a submit without overwriting each other.

mod bloom;
pub mod camera;
mod fxaa;
mod present;
mod sharpen;
mod ssao;
pub mod ssr;
pub mod volumetric;
pub mod taa;
#[cfg(test)]
mod tests;

pub use bloom::{LEVELS, gaussian_taps, level_sizes};
pub use present::{TONEMAP_KNEE, present_curve};
pub use ssao::{DepthReconstruction, SAMPLES, SSAO_AO_STUB, SSAO_WGSL, gl_to_wgpu_projection, kernel};
pub use ssr::{SSR_DIR_STUB, SSR_WGSL};
pub use taa::TaaView;

use wgpu::util::DeviceExt;

/// The format of the scene texture the chain reads and writes in place.
pub const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The format of the present chain's intermediates (display values).
pub const INTERMEDIATE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The intermediates' format for an `output`: half float for an extended
/// range (HDR) one, whose values go past 1.
pub fn intermediate_format(output: wgpu::TextureFormat) -> wgpu::TextureFormat {
    if output == wgpu::TextureFormat::Rgba16Float { wgpu::TextureFormat::Rgba16Float } else { INTERMEDIATE_FORMAT }
}

/// `r_ssao`: the reach and strength of the occlusion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SsaoSettings {
    /// The reach of the occlusion in world units.
    pub radius: f32,
    /// 1 darkens a fully occluded point to black.
    pub intensity: f32,
    /// Replace the view with the occlusion (`r_ssao 2`, for tuning).
    pub show: bool,
}

/// `r_ssr`: screen-space reflections ([`ssr`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SsrSettings {
    /// Replace the view with the reflections (`r_ssr 2`, for tuning):
    /// their colour times their weight, dark red where a reflective pixel
    /// found nothing.
    pub show: bool,
}

/// `r_volumetric`: the light in the air ([`volumetric`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumetricSettings {
    /// Scales the sun's light in the air (`r_volumetricIntensity`).
    pub intensity: f32,
    /// Replace the view with the light in the air (`r_volumetric 2`).
    pub show: bool,
}

/// The camera's effects on the main world view ([`camera`]); all off is
/// [`CameraSettings::default`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraSettings {
    /// `r_dof`: depth of field, the blur's strength (1: up to
    /// [`camera::DOF_MAX_RADIUS`] pixels at 1080 lines).
    pub dof: f32,
    /// `r_motionBlur`: the shutter in 1/60 s of game time.
    pub motion_blur: f32,
    /// `r_vignette`: how much the corners darken, 0..1.
    pub vignette: f32,
    /// `r_filmGrain`: the noise's amplitude, a fraction of the colour.
    pub grain: f32,
    /// `r_chromaticAberration`: red and blue apart at the edges, in
    /// pixels at 1080 lines.
    pub chromatic: f32,
}

impl CameraSettings {
    /// Any of the effects is on.
    pub fn any(&self) -> bool {
        self.dof > 0.0 || self.motion_blur > 0.0 || self.lens()
    }

    /// The lens pass has work.
    pub fn lens(&self) -> bool {
        self.vignette > 0.0 || self.grain > 0.0 || self.chromatic > 0.0
    }
}

/// What [`PostChain::apply_view`] gets of a view besides its targets.
#[derive(Clone, Copy, Default)]
pub struct ViewInputs<'a> {
    /// [`PostChain::ssr_mask`] holds the view's reflective surfaces (else
    /// there are none to trace).
    pub reflections: bool,
    /// The map's sun, for the volumetric light (none: the map has no
    /// sun, or no sun map is made).
    pub sun: Option<volumetric::SunShafts<'a>>,
    /// The map's reflection probes, once captured: the reflections take
    /// what their rays miss from them ([`crate::probes`]).
    pub probes: Option<&'a crate::probes::ProbeMaps>,
    /// The view's world modelview (GL, column-major).
    pub view: [f32; 16],
}

/// The post effects of a frame (the cvars).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostSettings {
    /// `r_overBrightBits` as applied to the frame: the scene is scaled by
    /// `2^bits` (clamped to 0..4).
    pub overbright_bits: i32,
    /// `r_gamma` (clamped to 0.5..3).
    pub gamma: f32,
    /// `r_tonemap`: roll off above [`TONEMAP_KNEE`] instead of clipping.
    pub tonemap: bool,
    /// `r_bloom`: `(threshold, intensity)` in scene units (before the
    /// overbright): the brightest channel above `threshold` glows, the glow
    /// scaled by `intensity`.
    pub bloom: Option<(f32, f32)>,
    /// `r_ssao`.
    pub ssao: Option<SsaoSettings>,
    /// `r_ssr`: the back end records the reflective surfaces and passes
    /// their mask ([`PostChain::ssr_mask`]) to [`PostChain::apply_view`].
    pub ssr: Option<SsrSettings>,
    /// `r_volumetric`: the back end makes the world's sun map
    /// ([`crate::volumetric`]) and passes it in [`ViewInputs::sun`].
    pub volumetric: Option<VolumetricSettings>,
    /// `r_taa`: the back end jitters the main world view and calls
    /// [`PostChain::apply_taa`] on it.
    pub taa: bool,
    /// The camera's effects: the back end calls [`PostChain::apply_camera`]
    /// on the main world view.
    pub camera: CameraSettings,
    /// FXAA on the presented image.
    pub fxaa: bool,
    /// Contrast-adaptive sharpening, 0 (off) to 1.
    pub sharpen: f32,
    /// 1 is neutral, 0 grey.
    pub saturation: f32,
    /// 1 is neutral; scales the distance from mid grey.
    pub contrast: f32,
    /// `r_hdr`: the brightest value the output may hold, 1 for SDR; on an
    /// extended range (HDR) surface the display's current headroom, capped
    /// by `r_hdrPeak`. The present shoulder rolls off to it.
    pub hdr_peak: f32,
}

impl Default for PostSettings {
    /// Everything off and neutral.
    fn default() -> PostSettings {
        PostSettings {
            overbright_bits: 0,
            gamma: 1.0,
            tonemap: false,
            bloom: None,
            ssao: None,
            ssr: None,
            volumetric: None,
            taa: false,
            camera: CameraSettings::default(),
            fxaa: false,
            sharpen: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            hdr_peak: 1.0,
        }
    }
}

/// Where a [`PresentStage`] writes: an intermediate of the present chain
/// (FXAA or sharpening follow) or the output.
pub struct PresentTarget<'a> {
    pub view: &'a wgpu::TextureView,
    /// The view's format: [`intermediate_format`] of the output, or the
    /// output format itself.
    pub format: wgpu::TextureFormat,
    /// The format is sRGB: hand it decoded values (as `finish` in
    /// common.wgsl does), so it stores the display value.
    pub srgb_out: bool,
}

/// A replacement for the present pass (scene to display values), our
/// extension point for `q3-renderer-next` (DECISIONS.md, D2). Without one
/// the chain uses its own pass, unchanged.
pub trait PresentStage {
    /// Draws `scene` (sampled through `sampler`, bilinear and clamped)
    /// into `target`, covering it.
    fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        scene: &wgpu::TextureView,
        target: PresentTarget<'_>,
        s: &PostSettings,
    );
}

/// Makes a [`PresentStage`] for a chain whose output has `output_format`
/// (the surface's, or the readback copy's for screenshots).
pub trait PresentStageFactory {
    fn create(&self, device: &wgpu::Device, output_format: wgpu::TextureFormat) -> Box<dyn PresentStage>;
}

/// The compiled passes and the targets sized for the frame.
pub struct PostChain {
    /// Replaces `present` when set ([`PostChain::set_present_stage`]).
    present_stage: Option<Box<dyn PresentStage>>,
    present: present::PresentPass,
    bloom: bloom::BloomPass,
    ssao: ssao::SsaoPass,
    ssr: ssr::SsrPass,
    volumetric: volumetric::VolumetricPass,
    taa: taa::TaaPass,
    camera: camera::CameraPass,
    fxaa: fxaa::FxaaPass,
    sharpen: sharpen::SharpenPass,
    /// Bilinear, edge-clamped.
    sampler: wgpu::Sampler,
    /// The scene size the SSAO and SSR targets are made for.
    size: (u32, u32),
    /// The present chain's two ping-pong targets, the size of the output
    /// (`inter_size`).
    inter: Option<[(wgpu::Texture, wgpu::TextureView); 2]>,
    inter_size: (u32, u32),
    /// The format [`PostChain::present`] writes.
    output_format: wgpu::TextureFormat,
}

impl PostChain {
    /// Compiles the passes. `output_format` is the format of the target of
    /// [`PostChain::present`]; an sRGB one gets the same bytes as a plain
    /// one (the values are already gamma encoded, as in retail).
    pub fn new(device: &wgpu::Device, output_format: wgpu::TextureFormat) -> PostChain {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        PostChain {
            present_stage: None,
            present: present::PresentPass::new(device, output_format),
            bloom: bloom::BloomPass::new(device),
            ssao: ssao::SsaoPass::new(device, &[]),
            ssr: ssr::SsrPass::new(device, &[]),
            volumetric: volumetric::VolumetricPass::new(device),
            taa: taa::TaaPass::new(device),
            camera: camera::CameraPass::new(device),
            fxaa: fxaa::FxaaPass::new(device, output_format),
            sharpen: sharpen::SharpenPass::new(device, output_format),
            sampler,
            size: (0, 0),
            inter: None,
            inter_size: (0, 0),
            output_format,
        }
    }

    /// Draws the present step with `stage` in place of the built-in pass
    /// (`None`: the built-in pass again).
    pub fn set_present_stage(&mut self, stage: Option<Box<dyn PresentStage>>) {
        self.present_stage = stage;
    }

    /// The output format the chain was made for.
    pub fn output_format(&self) -> wgpu::TextureFormat {
        self.output_format
    }

    /// The present step into `dest`: the installed [`PresentStage`] or the
    /// built-in pass.
    fn apply_present(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, scene: &wgpu::TextureView, dest: Dest, s: &PostSettings) {
        let Some(stage) = &self.present_stage else {
            self.present.apply(device, encoder, &self.sampler, scene, dest, s);
            return;
        };
        let target = match dest {
            Dest::Inter(view) => PresentTarget { view, format: intermediate_format(self.output_format), srgb_out: false },
            Dest::Output(view) => PresentTarget { view, format: self.output_format, srgb_out: self.output_format.is_srgb() },
        };
        stage.apply(device, encoder, &self.sampler, scene, target, s);
    }

    /// Rebuilds the passes whose shaders `patches` change (the SSAO's
    /// `fs_ao`, [`SSAO_AO_STUB`]; the reflections' `ssr_dir`,
    /// [`SSR_DIR_STUB`]) with them applied; an empty list puts the
    /// built-in ones back.
    pub fn set_patches(&mut self, device: &wgpu::Device, patches: &[crate::pipelines::ShaderPatch]) {
        self.ssao = ssao::SsaoPass::new(device, patches);
        self.ssr = ssr::SsrPass::new(device, patches);
        if self.size.0 > 0 && self.size.1 > 0 {
            self.ssao.resize(device, self.size.0, self.size.1);
            self.ssr.resize(device, self.size.0, self.size.1);
        }
    }

    /// (Re)creates the scene-sized targets for a `width` x `height` scene.
    /// A no-op if the size is unchanged. (The present chain's are made in
    /// [`PostChain::present`] for its output.)
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if self.size == (width, height) {
            return;
        }
        self.size = (width, height);
        self.ssao.resize(device, width, height);
        self.ssr.resize(device, width, height);
        self.volumetric.resize(device, width, height);
        self.camera.resize(device, width, height);
    }

    /// The reflectance mask of the screen-space reflections for a scene of
    /// `width` x `height` ([`crate::reflect`]): an `R8Unorm` view the back
    /// end draws the view's reflective surfaces into before
    /// [`PostChain::apply_view`].
    pub fn ssr_mask(&mut self, device: &wgpu::Device, width: u32, height: u32) -> &wgpu::TextureView {
        self.resize(device, width, height);
        self.ssr.mask().expect("sized by resize")
    }

    /// (Re)creates the present chain's intermediates for an output of
    /// `size`.
    fn resize_inter(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.inter_size == size && self.inter.is_some() {
            return;
        }
        self.inter_size = size;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        self.inter = Some(std::array::from_fn(|i| {
            target(device, if i == 0 { "post intermediate 0" } else { "post intermediate 1" }, size, intermediate_format(self.output_format), usage)
        }));
    }

    /// Screen-space reflections, SSAO, volumetric light, then bloom, on the
    /// 3D view at
    /// `viewport` (`[x, y, w, h]`, top left origin) of `scene`, in place:
    /// call it once the world view is drawn and before the 2D.
    ///
    /// `scene` is a [`SCENE_FORMAT`] view of the frame, usable as a texture
    /// and a render attachment. `depth` is the frame's depth (`Depth32Float`,
    /// or `Depth24PlusStencil8` viewed with `TextureAspect::DepthOnly`),
    /// usable as a texture. `projection` is the view's projection as drawn
    /// (see the module docs); a non-perspective one skips SSAO and the
    /// reflections and the volumetric light. `inputs`: the view's
    /// reflective surfaces and sun.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_view(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        viewport: [u32; 4],
        projection: &[f32; 16],
        inputs: &ViewInputs,
        s: &PostSettings,
    ) {
        let size = scene.texture().size();
        let Some(vp) = clip_viewport(viewport, (size.width, size.height)) else { return };
        if let Some(r) = s.ssr
            && inputs.reflections
            && let Some(proj) = DepthReconstruction::from_projection(projection)
        {
            if self.size != (size.width, size.height) {
                self.resize(device, size.width, size.height);
            }
            self.ssr.apply(device, encoder, &self.sampler, scene, depth, vp, &proj, &r, inputs.probes, &inputs.view);
        }
        if let Some(ao) = s.ssao
            && let Some(proj) = DepthReconstruction::from_projection(projection)
        {
            if self.size != (size.width, size.height) {
                self.resize(device, size.width, size.height);
            }
            self.ssao.apply(device, encoder, scene, depth, vp, &proj, &ao);
        }
        if let Some(v) = s.volumetric
            && let Some(sun) = &inputs.sun
            && let Some(proj) = DepthReconstruction::from_projection(projection)
        {
            if self.size != (size.width, size.height) {
                self.resize(device, size.width, size.height);
            }
            self.volumetric.apply(device, encoder, scene, depth, vp, &proj, sun, &v);
        }
        if let Some((threshold, intensity)) = s.bloom {
            self.bloom.apply(device, encoder, &self.sampler, scene, (size.width, size.height), vp, threshold, intensity);
        }
    }

    /// Temporal antialiasing of the main world view at `viewport` of
    /// `scene` (as for [`PostChain::apply_view`], and after it): blends it
    /// with the history of earlier frames and keeps the result as the next
    /// history. `view` is its unjittered camera. The history is reset by a
    /// new scene size, a gap in [`TaaView::frame`], a moved viewport or a
    /// camera cut (see [`taa`]).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_taa(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        viewport: [u32; 4],
        view: &TaaView,
        motion: Option<&wgpu::TextureView>,
    ) {
        let size = scene.texture().size();
        let Some(vp) = clip_viewport(viewport, (size.width, size.height)) else { return };
        self.taa.apply(device, encoder, &self.sampler, scene, depth, vp, view, motion);
    }

    /// The camera's effects ([`camera`]) on the main world view at
    /// `viewport` of `scene` (as for [`PostChain::apply_view`]), after
    /// [`PostChain::apply_taa`] if that runs and before the 2D. `view`: its
    /// unjittered camera and game time in milliseconds (`refdef.time`),
    /// kept for the next frame's motion blur. `projection` as drawn.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_camera(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        viewport: [u32; 4],
        projection: &[f32; 16],
        view: (&TaaView, i32),
        s: &PostSettings,
    ) {
        let size = scene.texture().size();
        let Some(vp) = clip_viewport(viewport, (size.width, size.height)) else { return };
        let Some(proj) = DepthReconstruction::from_projection(projection) else { return };
        if self.size != (size.width, size.height) {
            self.resize(device, size.width, size.height);
        }
        self.camera.apply(device, encoder, &self.sampler, scene, depth, vp, &proj, view, &s.camera);
    }

    /// Forgets the TAA history and the motion blur's last view (a map
    /// change).
    pub fn reset_taa(&mut self) {
        self.taa.reset();
        self.camera.reset();
    }

    /// The frame into `target` (an [`PostChain::new`] `output_format`
    /// view), through overbright, gamma, tonemap and grading, then FXAA and
    /// sharpening if enabled. `scene` is as for [`PostChain::apply_view`].
    /// `target` may be another size: the present pass samples the scene
    /// bilinearly (at half the scene's size, a 2x2 box: `r_supersample`),
    /// and FXAA and sharpening work at the output's size.
    pub fn present(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        target: &wgpu::TextureView,
        s: &PostSettings,
    ) {
        let sharpen = s.sharpen > 0.0;
        if !s.fxaa && !sharpen {
            self.apply_present(device, encoder, scene, Dest::Output(target), s);
            return;
        }
        let size = target.texture().size();
        self.resize_inter(device, (size.width.max(1), size.height.max(1)));
        let [(_, i0), (_, i1)] = self.inter.as_ref().expect("resized");
        let i0: &wgpu::TextureView = i0;
        self.apply_present(device, encoder, scene, Dest::Inter(i0), s);
        match (s.fxaa, sharpen) {
            (true, true) => {
                self.fxaa.apply(device, encoder, &self.sampler, i0, self.inter_size, Dest::Inter(i1), s.hdr_peak);
                self.sharpen.apply(device, encoder, i1, target, s.sharpen, s.hdr_peak);
            }
            (true, false) => self.fxaa.apply(device, encoder, &self.sampler, i0, self.inter_size, Dest::Output(target), s.hdr_peak),
            _ => self.sharpen.apply(device, encoder, i0, target, s.sharpen, s.hdr_peak),
        }
    }
}

/// Where a present-chain pass writes: an intermediate, or the output (the
/// pipeline of the output format, sRGB-aware).
#[derive(Clone, Copy)]
enum Dest<'a> {
    Inter(&'a wgpu::TextureView),
    Output(&'a wgpu::TextureView),
}

impl<'a> Dest<'a> {
    fn view(self) -> &'a wgpu::TextureView {
        match self {
            Dest::Inter(v) | Dest::Output(v) => v,
        }
    }
}

/// A pipeline for an intermediate and one for the output format.
struct Variants {
    inter: wgpu::RenderPipeline,
    output: wgpu::RenderPipeline,
    /// The output format is sRGB: the shader hands it decoded values.
    srgb: bool,
}

impl Variants {
    fn new(device: &wgpu::Device, label: &str, module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, output: wgpu::TextureFormat) -> Variants {
        Variants {
            inter: pipeline(device, label, module, "fs_main", layout, intermediate_format(output), None),
            output: pipeline(device, label, module, "fs_main", layout, output, None),
            srgb: output.is_srgb(),
        }
    }

    /// The pipeline for `dest` and the value of the shader's `srgb_out`.
    fn pick(&self, dest: Dest) -> (&wgpu::RenderPipeline, f32) {
        match dest {
            Dest::Inter(_) => (&self.inter, 0.0),
            Dest::Output(_) => (&self.output, if self.srgb { 1.0 } else { 0.0 }),
        }
    }
}

/// `viewport` cut to a `size` texture; `None` if nothing is left.
fn clip_viewport([x, y, w, h]: [u32; 4], size: (u32, u32)) -> Option<[u32; 4]> {
    let (x, y) = (x.min(size.0), y.min(size.1));
    let (w, h) = (w.min(size.0 - x), h.min(size.1 - y));
    (w > 0 && h > 0).then_some([x, y, w, h])
}

/// The vertex stage and helpers every post pass shares (`VsOut`,
/// `vs_main`, `luma`, `finish`); public for the passes of
/// `q3-renderer-next`.
pub const COMMON_WGSL: &str = include_str!("../shaders/post/common.wgsl");

/// A pass's shader: [`COMMON_WGSL`] (vertex stage and helpers) and `src`.
fn module(device: &wgpu::Device, label: &str, src: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(format!("{COMMON_WGSL}\n{src}").into()),
    })
}

/// A bind group layout of `entries` (fragment stage) and a pipeline
/// layout of it alone.
fn layout(device: &wgpu::Device, label: &str, entries: &[wgpu::BindGroupLayoutEntry]) -> (wgpu::BindGroupLayout, wgpu::PipelineLayout) {
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
    (bgl, pl)
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

fn float_texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    texture_entry(binding, wgpu::TextureSampleType::Float { filterable: true })
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

/// A full-viewport triangle pipeline of `entry` in `module` writing
/// `format`.
fn pipeline(
    device: &wgpu::Device,
    label: &str,
    module: &wgpu::ShaderModule,
    entry: &str,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A uniform buffer holding `value`.
fn uniforms<T: bytemuck::Pod>(device: &wgpu::Device, label: &str, value: &T) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::bytes_of(value),
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

/// The uniforms of several draws in one buffer, each at an offset
/// aligned for binding: a buffer per call rather than per draw (buffer
/// creation goes through a staging copy, which costs far more than the
/// small passes themselves).
struct UniformBlock {
    data: Vec<u8>,
    align: usize,
}

/// Where [`UniformBlock::push`] put a value.
#[derive(Clone, Copy)]
struct UniformSlot {
    offset: u64,
    size: u64,
}

impl UniformBlock {
    fn new(device: &wgpu::Device) -> UniformBlock {
        UniformBlock { data: Vec::new(), align: device.limits().min_uniform_buffer_offset_alignment.max(16) as usize }
    }

    fn push<T: bytemuck::Pod>(&mut self, value: &T) -> UniformSlot {
        let offset = self.data.len().next_multiple_of(self.align);
        let bytes = bytemuck::bytes_of(value);
        self.data.resize(offset, 0);
        self.data.extend_from_slice(bytes);
        UniformSlot { offset: offset as u64, size: bytes.len() as u64 }
    }

    fn finish(&self, device: &wgpu::Device, label: &str) -> wgpu::Buffer {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &self.data, usage: wgpu::BufferUsages::UNIFORM })
    }
}

/// The binding of `slot` in `buffer`.
fn slot(buffer: &wgpu::Buffer, slot: UniformSlot) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: slot.offset, size: wgpu::BufferSize::new(slot.size) })
}

/// A bind group of `resources` at bindings 0, 1, ...
fn bind_group(device: &wgpu::Device, label: &str, layout: &wgpu::BindGroupLayout, resources: &[wgpu::BindingResource]) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> =
        resources.iter().enumerate().map(|(i, r)| wgpu::BindGroupEntry { binding: i as u32, resource: r.clone() }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries: &entries })
}

/// One triangle into `target`: over all of it (cleared first), or with
/// `viewport` (`[x, y, w, h]`) over that part of it, the rest kept.
fn draw(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    viewport: Option<[u32; 4]>,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
) {
    let load = if viewport.is_some() { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(wgpu::Color::BLACK) };
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    });
    if let Some([x, y, w, h]) = viewport {
        pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, w, h);
    }
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[]);
    pass.draw(0..3, 0..1);
}

/// A 2D texture of `size` and its view.
fn target(device: &wgpu::Device, label: &str, size: (u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}
