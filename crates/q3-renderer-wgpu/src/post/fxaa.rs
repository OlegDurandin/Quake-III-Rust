//! FXAA on the presented image (not in Quake III; our extension).
//!
//! In the manner of FXAA 3.11's quality variant, written from the
//! algorithm (see `shaders/post/fxaa.wgsl`): luma is computed in the pass,
//! so the input needs no luma in alpha. It runs on the tonemapped,
//! gamma-space image, after the present pass and before sharpening.

use super::{Dest, Variants};
use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FxaaUniforms {
    rcp_frame: [f32; 2],
    srgb_out: f32,
    peak: f32,
}

pub(super) struct FxaaPass {
    bgl: wgpu::BindGroupLayout,
    pipelines: Variants,
}

impl FxaaPass {
    pub(super) fn new(device: &wgpu::Device, output: wgpu::TextureFormat) -> FxaaPass {
        let module = super::module(device, "post fxaa", include_str!("../shaders/post/fxaa.wgsl"));
        let (bgl, layout) = super::layout(device, "post fxaa", &[super::uniform_entry(0), super::float_texture_entry(1), super::sampler_entry(2)]);
        FxaaPass { pipelines: Variants::new(device, "post fxaa", &module, &layout, output), bgl }
    }

    /// `src` (`size` pixels) into `dest`.
    pub(super) fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        src: &wgpu::TextureView,
        size: (u32, u32),
        dest: Dest,
        peak: f32,
    ) {
        let (pipeline, srgb_out) = self.pipelines.pick(dest);
        let u = FxaaUniforms { rcp_frame: [1.0 / size.0 as f32, 1.0 / size.1 as f32], srgb_out, peak };
        let buf = super::uniforms(device, "post fxaa", &u);
        let bg = super::bind_group(
            device,
            "post fxaa",
            &self.bgl,
            &[buf.as_entire_binding(), wgpu::BindingResource::TextureView(src), wgpu::BindingResource::Sampler(sampler)],
        );
        super::draw(encoder, "post fxaa", dest.view(), None, pipeline, &bg);
    }
}
