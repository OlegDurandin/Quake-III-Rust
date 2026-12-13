//! Contrast-adaptive sharpening (not in Quake III; our extension), in the
//! manner of AMD's CAS (see `shaders/post/sharpen.wgsl`). The last pass of
//! the present chain: it always writes the output.
//!
//! `strength` 0..1: 0 is the identity, 1 CAS's strongest setting.

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SharpenUniforms {
    strength: f32,
    srgb_out: f32,
    peak: f32,
    pad: f32,
}

pub(super) struct SharpenPass {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    srgb: bool,
}

impl SharpenPass {
    pub(super) fn new(device: &wgpu::Device, output: wgpu::TextureFormat) -> SharpenPass {
        let module = super::module(device, "post sharpen", include_str!("../shaders/post/sharpen.wgsl"));
        let unfiltered = super::texture_entry(1, wgpu::TextureSampleType::Float { filterable: false });
        let (bgl, layout) = super::layout(device, "post sharpen", &[super::uniform_entry(0), unfiltered]);
        SharpenPass { pipeline: super::pipeline(device, "post sharpen", &module, "fs_main", &layout, output, None), bgl, srgb: output.is_srgb() }
    }

    /// `src` into `target` (the output), which must be the same size.
    pub(super) fn apply(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, src: &wgpu::TextureView, target: &wgpu::TextureView, strength: f32, peak: f32) {
        let u = SharpenUniforms { strength: strength.clamp(0.0, 1.0), srgb_out: if self.srgb { 1.0 } else { 0.0 }, peak, pad: 0.0 };
        let buf = super::uniforms(device, "post sharpen", &u);
        let bg = super::bind_group(device, "post sharpen", &self.bgl, &[buf.as_entire_binding(), wgpu::BindingResource::TextureView(src)]);
        super::draw(encoder, "post sharpen", target, None, &self.pipeline, &bg);
    }
}
