//! Screen-space reflections (our extension, `r_ssr`).
//!
//! The reflective surfaces of the view are in a mask of their reflectance
//! at normal incidence ([`crate::reflect`], drawn by the back end into
//! [`SsrPass::mask`]). For each pixel of the mask:
//!
//! 1. The eye-space position is rebuilt from the depth
//!    ([`DepthReconstruction`]) and the normal from the neighbours' (on
//!    each axis the side nearer in depth, so silhouettes don't bend it).
//! 2. The view ray, mirrored about the normal, is marched in eye space
//!    against the depth buffer: [`STEPS`] steps growing by [`STEP_GROWTH`]
//!    up to [`MAX_DISTANCE`] units, the start dithered per pixel. The
//!    first sample behind the depth buffer by less than its thickness is a
//!    hit, refined by bisection.
//! 3. The scene colour at the hit is blended over the pixel by the
//!    Fresnel term (Schlick, from the mask's reflectance), faded out near
//!    the view's edges, at the end of the ray and for rays turning back
//!    towards the eye (both leave the screen with nothing to show).
//!
//! The trace writes colour and weight into a half float target; a second
//! pass blends it over the scene. Runs before SSAO and bloom, so the
//! reflections are lit like the rest. The weapon (depth below 0.3) is
//! neither a reflector nor reflected; the sky is never hit (its depth is
//! the far plane), so where a ray only finds sky the shader's own
//! environment map remains.

use super::{DepthReconstruction, SsrSettings};
use bytemuck::{Pod, Zeroable};
use std::cell::Cell;

/// The pass's shader.
pub const SSR_WGSL: &str = include_str!("../shaders/post/ssr.wgsl");

/// The direction of the reflection ray, the mirror direction: a
/// [`crate::pipelines::ShaderPatch`] stub (exact text). Its uniforms'
/// `misc.w` is a frame counter, 0..63, for a stochastic replacement.
pub const SSR_DIR_STUB: &str = r#"fn ssr_dir(v: vec3<f32>, n: vec3<f32>, fc: vec2<f32>, f0: f32) -> vec3<f32> {
	return reflect(v, n);
}"#;

/// Steps of the march, before the bisection.
pub const STEPS: u32 = 40;
/// Each step this much longer than the one before.
pub const STEP_GROWTH: f32 = 1.1;
/// The reach of a reflection ray in world units.
pub const MAX_DISTANCE: f32 = 1500.0;

/// The first step of a march of [`STEPS`] steps growing by
/// [`STEP_GROWTH`] that ends at [`MAX_DISTANCE`].
pub fn first_step() -> f32 {
    MAX_DISTANCE * (STEP_GROWTH - 1.0) / (STEP_GROWTH.powi(STEPS as i32) - 1.0)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SsrUniforms {
    vp: [f32; 4],
    proj: [f32; 4],
    /// Off-centre terms, first step, growth.
    off: [f32; 4],
    /// Reach, steps, show, the frame (0..63).
    misc: [f32; 4],
}

pub(super) struct SsrPass {
    trace_bgl: wgpu::BindGroupLayout,
    blend_bgl: wgpu::BindGroupLayout,
    trace: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    /// The reflectance mask, frame-sized.
    mask: Option<wgpu::TextureView>,
    /// The reflections: colour and weight.
    target: Option<wgpu::TextureView>,
    /// Counts the applications, for `misc.w`.
    frame: Cell<u32>,
}

impl SsrPass {
    /// The pass, its shader with `patches` applied (see [`SSR_DIR_STUB`]).
    pub(super) fn new(device: &wgpu::Device, patches: &[crate::pipelines::ShaderPatch]) -> SsrPass {
        let module = super::module(device, "post ssr", &crate::pipelines::patch_source(SSR_WGSL, patches));
        let (trace_bgl, trace_layout) = super::layout(
            device,
            "post ssr",
            &[
                super::uniform_entry(0),
                super::texture_entry(1, wgpu::TextureSampleType::Depth),
                super::float_texture_entry(2),
                super::sampler_entry(3),
                super::texture_entry(4, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        );
        // the trace's first three bindings, the reflections in place of the
        // scene
        let (blend_bgl, blend_layout) = super::layout(
            device,
            "post ssr blend",
            &[super::uniform_entry(0), super::texture_entry(1, wgpu::TextureSampleType::Depth), super::float_texture_entry(2)],
        );
        // over the view by the weight, keeping its alpha
        let over = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        SsrPass {
            trace: super::pipeline(device, "post ssr", &module, "fs_trace", &trace_layout, super::SCENE_FORMAT, None),
            blend: super::pipeline(device, "post ssr blend", &module, "fs_blend", &blend_layout, super::SCENE_FORMAT, Some(over)),
            trace_bgl,
            blend_bgl,
            mask: None,
            target: None,
            frame: Cell::new(0),
        }
    }

    pub(super) fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        // (copied into by the tests)
        let mask_usage = usage | wgpu::TextureUsages::COPY_DST;
        self.mask = Some(super::target(device, "post ssr mask", (w, h), crate::reflect::MASK_FORMAT, mask_usage).1);
        self.target = Some(super::target(device, "post ssr", (w, h), super::SCENE_FORMAT, usage).1);
    }

    /// The reflectance mask (see the module docs), once sized.
    pub(super) fn mask(&self) -> Option<&wgpu::TextureView> {
        self.mask.as_ref()
    }

    /// Blends the reflections into the view at `vp` of `scene`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        vp: [u32; 4],
        proj: &DepthReconstruction,
        s: &SsrSettings,
    ) {
        let [x, y, w, h] = vp;
        let (Some(mask), Some(target)) = (&self.mask, &self.target) else { return };
        if w < 8 || h < 8 {
            return;
        }
        let u = SsrUniforms {
            vp: [x as f32, y as f32, w as f32, h as f32],
            proj: [proj.scale[0], proj.scale[1], proj.a, proj.b],
            off: [proj.offset[0], proj.offset[1], first_step(), STEP_GROWTH],
            misc: [MAX_DISTANCE, STEPS as f32, if s.show { 1.0 } else { 0.0 }, self.frame.get() as f32],
        };
        self.frame.set((self.frame.get() + 1) % 64);
        let ub = super::uniforms(device, "post ssr", &u);
        let tv = wgpu::BindingResource::TextureView;
        let bg = super::bind_group(
            device,
            "post ssr",
            &self.trace_bgl,
            &[ub.as_entire_binding(), tv(depth), tv(scene), wgpu::BindingResource::Sampler(sampler), tv(mask)],
        );
        super::draw(encoder, "post ssr", target, Some(vp), &self.trace, &bg);
        let bg = super::bind_group(device, "post ssr blend", &self.blend_bgl, &[ub.as_entire_binding(), tv(depth), tv(target)]);
        super::draw(encoder, "post ssr blend", scene, Some(vp), &self.blend, &bg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_march_ends_at_the_reach() {
        let (mut t, mut step) = (0.0, first_step());
        for _ in 0..STEPS {
            t += step;
            step *= STEP_GROWTH;
        }
        assert!((t - MAX_DISTANCE).abs() < 1e-2 * MAX_DISTANCE, "{t}");
        // fine enough near the surface for contact reflections
        assert!(first_step() < 4.0, "{}", first_step());
    }
}
