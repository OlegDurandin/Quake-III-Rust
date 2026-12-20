//! Volumetric light: shafts of sunlight in the air (our extension,
//! `r_volumetric`).
//!
//! The world's sun map ([`crate::volumetric`]) tells, for any point of the
//! map, whether the sun reaches it. For each pixel of the view, at half
//! resolution:
//!
//! 1. The eye-space position is rebuilt from the depth
//!    ([`DepthReconstruction`]); the ray from the eye to it is marched in
//!    [`STEPS`] steps (the start dithered per pixel), up to [`MAX_DISTANCE`]
//!    units ([`SKY_DISTANCE`] for the sky). The map's coordinates are
//!    linear along the ray (the map is orthographic), so each step is a
//!    lerp and one filtered comparison. Points off the map are in the sun.
//! 2. The result is the length of the ray in sunlight, in world units.
//!
//! A full-resolution pass then makes the view `view · T + colour · phase ·
//! (1 - T)` with `T = e^(-density · length)`: the sunlit air scatters the
//! sun towards the eye and dims what lies behind it as much (air in
//! shadow changes nothing, so shaded walls keep their contrast), the length taken from a 4×4 neighbourhood of the
//! half-resolution result weighted by closeness in depth (no halos around
//! silhouettes, and the dither smoothed out). `phase` is Henyey-Greenstein
//! ([`ANISOTROPY`]): the air glows most looking towards the sun. Runs after
//! SSAO (the light in the air isn't occluded by corners) and before bloom.
//! The weapon (depth below 0.3) gets nothing in front of it.

use super::{DepthReconstruction, VolumetricSettings};
use bytemuck::{Pod, Zeroable};

/// Steps of the march.
pub const STEPS: u32 = 32;
/// How far into the view the air is lit, in world units.
pub const MAX_DISTANCE: f32 = 3000.0;
/// The same through the sky.
pub const SKY_DISTANCE: f32 = 600.0;
/// Scattering per world unit at `r_volumetric 1`.
pub const DENSITY: f32 = 1.0 / 4000.0;
/// Henyey-Greenstein's `g`: forward scattering. 0.35: towards the sun the
/// air glows 3.2 times its mean (0.6 gave 10, which washed out views
/// against a bright sky, as q3dm7's courtyard).
pub const ANISOTROPY: f32 = 0.35;
/// The sun map's comparison bias, in world units along the sun.
pub const BIAS: f32 = 4.0;

/// What the pass needs of the view's sun.
#[derive(Clone, Copy)]
pub struct SunShafts<'a> {
    /// The world's sun map (`Depth32Float`).
    pub map: &'a wgpu::TextureView,
    /// GL eye space to the map's clip space (x, y in -1..1, depth 0..1),
    /// column-major.
    pub eye_to_light: [f32; 16],
    /// Unit vector towards the sun, in eye space.
    pub sun_eye: [f32; 3],
    /// Depth units of the map per world unit along the sun.
    pub depth_scale: f32,
    /// The sun's light in scene units.
    pub color: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VolumetricUniforms {
    eye_to_light: [[f32; 4]; 4],
    vp: [f32; 4],
    half: [f32; 4],
    proj: [f32; 4],
    /// Off-centre terms, steps, bias in depth units.
    off: [f32; 4],
    /// Towards the sun (eye space), anisotropy.
    sun: [f32; 4],
    /// Colour, density.
    color: [f32; 4],
    /// Reach, reach through the sky, show, unused.
    misc: [f32; 4],
}

pub(super) struct VolumetricPass {
    trace_bgl: wgpu::BindGroupLayout,
    blend_bgl: wgpu::BindGroupLayout,
    trace: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    compare: wgpu::Sampler,
    /// The length in sunlight and the eye distance, half-sized.
    target: Option<(wgpu::TextureView, (u32, u32))>,
}

impl VolumetricPass {
    pub(super) fn new(device: &wgpu::Device) -> VolumetricPass {
        let module = super::module(device, "post volumetric", include_str!("../shaders/post/volumetric.wgsl"));
        let depth = super::texture_entry(1, wgpu::TextureSampleType::Depth);
        let (trace_bgl, trace_layout) = super::layout(
            device,
            "post volumetric",
            &[
                super::uniform_entry(0),
                depth,
                super::texture_entry(2, wgpu::TextureSampleType::Depth),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        );
        // the trace's first two bindings, then the half-size result (at 4:
        // the trace's bindings 2 and 3 are not of its kind)
        let (blend_bgl, blend_layout) = super::layout(
            device,
            "post volumetric blend",
            &[super::uniform_entry(0), depth, super::texture_entry(4, wgpu::TextureSampleType::Float { filterable: false })],
        );
        let add = wgpu::BlendState {
            // view · T + light, T in the source alpha
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let compare = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post volumetric sun map"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        VolumetricPass {
            trace: super::pipeline(device, "post volumetric", &module, "fs_trace", &trace_layout, wgpu::TextureFormat::Rg16Float, None),
            blend: super::pipeline(device, "post volumetric blend", &module, "fs_blend", &blend_layout, super::SCENE_FORMAT, Some(add)),
            show: super::pipeline(device, "post volumetric show", &module, "fs_blend", &blend_layout, super::SCENE_FORMAT, None),
            trace_bgl,
            blend_bgl,
            compare,
            target: None,
        }
    }

    pub(super) fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let size = (w.div_ceil(2).max(1), h.div_ceil(2).max(1));
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        self.target = Some((super::target(device, "post volumetric", size, wgpu::TextureFormat::Rg16Float, usage).1, size));
    }

    /// Adds the light in the air to the view at `vp` of `scene`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        vp: [u32; 4],
        proj: &DepthReconstruction,
        sun: &SunShafts,
        s: &VolumetricSettings,
    ) {
        let [x, y, w, h] = vp;
        let Some((target, size)) = &self.target else { return };
        if w < 8 || h < 8 || s.intensity <= 0.0 {
            return;
        }
        let half = [x / 2, y / 2, w.div_ceil(2).min(size.0 - x / 2), h.div_ceil(2).min(size.1 - y / 2)];
        let m = sun.eye_to_light;
        let c = sun.color.map(|v| v * s.intensity);
        let u = VolumetricUniforms {
            eye_to_light: std::array::from_fn(|col| std::array::from_fn(|row| m[col * 4 + row])),
            vp: [x as f32, y as f32, w as f32, h as f32],
            half: half.map(|v| v as f32),
            proj: [proj.scale[0], proj.scale[1], proj.a, proj.b],
            off: [proj.offset[0], proj.offset[1], STEPS as f32, BIAS * sun.depth_scale],
            sun: [sun.sun_eye[0], sun.sun_eye[1], sun.sun_eye[2], ANISOTROPY],
            color: [c[0], c[1], c[2], DENSITY],
            misc: [MAX_DISTANCE, SKY_DISTANCE, if s.show { 1.0 } else { 0.0 }, 0.0],
        };
        let ub = super::uniforms(device, "post volumetric", &u);
        let tv = wgpu::BindingResource::TextureView;
        let bg = super::bind_group(
            device,
            "post volumetric",
            &self.trace_bgl,
            &[ub.as_entire_binding(), tv(depth), tv(sun.map), wgpu::BindingResource::Sampler(&self.compare)],
        );
        super::draw(encoder, "post volumetric", target, Some(half), &self.trace, &bg);
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post volumetric blend"),
            layout: &self.blend_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: tv(depth) },
                wgpu::BindGroupEntry { binding: 4, resource: tv(target) },
            ],
        });
        super::draw(encoder, "post volumetric blend", scene, Some(vp), if s.show { &self.show } else { &self.blend }, &bg);
    }
}

/// Henyey-Greenstein's phase times 4π (1 for isotropic scattering) for
/// the cosine `c` between the view ray and the sun.
pub fn phase(c: f32, g: f32) -> f32 {
    (1.0 - g * g) / (1.0 + g * g - 2.0 * g * c).powf(1.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_peaks_towards_the_sun() {
        assert!((phase(0.3, 0.0) - 1.0).abs() < 1e-6);
        let g = ANISOTROPY;
        assert!(phase(1.0, g) > phase(0.0, g) && phase(0.0, g) > phase(-1.0, g));
        // towards the sun at most 3.5 times the mean
        assert!(phase(1.0, g) < 3.5);
        // it integrates to 4π over the sphere: the mean over c in -1..1 is 1
        let n = 10000;
        let mean = (0..n).map(|i| phase(-1.0 + 2.0 * (i as f32 + 0.5) / n as f32, g)).sum::<f32>() / n as f32;
        assert!((mean - 1.0).abs() < 1e-3, "{mean}");
    }
}
