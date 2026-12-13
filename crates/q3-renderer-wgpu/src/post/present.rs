//! Present: overbright, gamma, the `r_tonemap` shoulder and colour grading
//! (q3-platform `scene.rs` `SceneTarget::present`).
//!
//! Retail draws into an 8-bit framebuffer and applies
//! `clamp(2^bits * pow(c, 1/gamma))` through the hardware gamma ramp
//! (`R_SetColorMappings`); here the same curve runs in a shader on the
//! floating-point scene, with the exponential shoulder of `tonemap_table`
//! (q3-renderer `tr_image.rs`) in place of the clamp when `r_tonemap` is on.

use super::{Dest, PostSettings, Variants};
use bytemuck::{Pod, Zeroable};

/// Where the shoulder leaves the straight line, as a fraction of full
/// output: `TONEMAP_KNEE` of `tr_image.rs`.
pub const TONEMAP_KNEE: f32 = 0.75;

/// The present curve of one channel without grading, as the shader
/// evaluates it: the scene value `c` to the output value in 0..1 (0..peak
/// on an HDR output, [`PostSettings::hdr_peak`]).
pub fn present_curve(c: f32, s: &PostSettings) -> f32 {
    let (scale, inv_gamma) = scale_and_inv_gamma(s);
    let y = c.max(0.0).powf(inv_gamma) * scale;
    let peak = s.hdr_peak.max(1.0);
    if s.tonemap {
        let (k, r) = (TONEMAP_KNEE, peak - TONEMAP_KNEE);
        if y < k { y } else { k + r * (1.0 - (-(y - k) / r).exp()) }
    } else {
        y.min(peak)
    }
}

/// `2^bits` and `1 / gamma`, clamped as the GL version does.
fn scale_and_inv_gamma(s: &PostSettings) -> (f32, f32) {
    ((1 << s.overbright_bits.clamp(0, 4)) as f32, 1.0 / s.gamma.clamp(0.5, 3.0))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PresentUniforms {
    scale: f32,
    inv_gamma: f32,
    tonemap: f32,
    knee: f32,
    saturation: f32,
    contrast: f32,
    srgb_out: f32,
    peak: f32,
}

pub(super) struct PresentPass {
    bgl: wgpu::BindGroupLayout,
    pipelines: Variants,
}

impl PresentPass {
    pub(super) fn new(device: &wgpu::Device, output: wgpu::TextureFormat) -> PresentPass {
        let module = super::module(device, "post present", include_str!("../shaders/post/present.wgsl"));
        let (bgl, layout) = super::layout(device, "post present", &[super::uniform_entry(0), super::float_texture_entry(1), super::sampler_entry(2)]);
        PresentPass { pipelines: Variants::new(device, "post present", &module, &layout, output), bgl }
    }

    pub(super) fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        scene: &wgpu::TextureView,
        dest: Dest,
        s: &PostSettings,
    ) {
        let (pipeline, srgb_out) = self.pipelines.pick(dest);
        let (scale, inv_gamma) = scale_and_inv_gamma(s);
        let u = PresentUniforms {
            scale,
            inv_gamma,
            tonemap: if s.tonemap { 1.0 } else { 0.0 },
            knee: TONEMAP_KNEE,
            saturation: s.saturation,
            contrast: s.contrast,
            srgb_out,
            peak: s.hdr_peak.max(1.0),
        };
        let buf = super::uniforms(device, "post present", &u);
        let bg = super::bind_group(
            device,
            "post present",
            &self.bgl,
            &[buf.as_entire_binding(), wgpu::BindingResource::TextureView(scene), wgpu::BindingResource::Sampler(sampler)],
        );
        super::draw(encoder, "post present", dest.view(), None, pipeline, &bg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `gamma_table` / `tonemap_table` of tr_image.rs, in bytes.
    fn retail_ramp(gamma: f32, bits: i32, tonemap: bool) -> [u8; 256] {
        std::array::from_fn(|i| {
            if tonemap && bits > 0 {
                let k = TONEMAP_KNEE as f64;
                let x = (i as f64 / 255.0).powf(if gamma == 1.0 { 1.0 } else { (1.0 / gamma) as f64 });
                let y = x * f64::from(1 << bits);
                let y = if y <= k { y } else { k + (1.0 - k) * (1.0 - (-(y - k) / (1.0 - k)).exp()) };
                (255.0 * y + 0.5).clamp(0.0, 255.0) as u8
            } else {
                let inf = if gamma == 1.0 {
                    i as i32
                } else {
                    (255.0 * ((i as f32 / 255.0) as f64).powf((1.0 / gamma) as f64) + 0.5) as i32
                };
                (inf << bits).clamp(0, 255) as u8
            }
        })
    }

    #[test]
    fn present_curve_matches_the_renderer_ramps() {
        for (gamma, bits, tonemap) in [(1.0, 1, false), (1.8, 1, false), (1.3, 0, false), (1.0, 1, true), (1.6, 2, true)] {
            let s = PostSettings { gamma, overbright_bits: bits, tonemap, ..Default::default() };
            let ramp = retail_ramp(gamma, bits, tonemap);
            for (i, &r) in ramp.iter().enumerate() {
                let ours = (present_curve(i as f32 / 255.0, &s) * 255.0).round() as i32;
                assert!((ours - r as i32).abs() <= 2, "{gamma} {bits} {tonemap} {i}: {ours} vs {r}");
            }
        }
    }

    #[test]
    fn shoulder_is_continuous_and_bounded() {
        let s = PostSettings { overbright_bits: 2, tonemap: true, ..Default::default() };
        let k = TONEMAP_KNEE;
        // at the knee (scene value k/4) both branches meet, with slope 1
        let below = present_curve(k / 4.0 - 1e-4, &s);
        let above = present_curve(k / 4.0 + 1e-4, &s);
        assert!((above - below - 8e-4).abs() < 1e-4, "{below} {above}");
        assert!(present_curve(1.0, &s) < 1.0 && present_curve(100.0, &s) <= 1.0);
    }

    #[test]
    fn hdr_peak_lifts_only_the_shoulder() {
        let sdr = PostSettings { overbright_bits: 1, tonemap: true, ..Default::default() };
        let hdr = PostSettings { hdr_peak: 4.0, ..sdr };
        // below the knee (scene k/2 at one overbright bit) nothing changes
        for i in 0..=(TONEMAP_KNEE * 100.0) as i32 {
            let c = i as f32 / 200.0;
            assert_eq!(present_curve(c, &sdr), present_curve(c, &hdr), "{c}");
        }
        // above it the curve rises past 1, towards 4 and never over
        assert!(present_curve(1.0, &hdr) > 1.0 && present_curve(1000.0, &hdr) <= 4.0);
        let clip = PostSettings { tonemap: false, ..hdr };
        assert_eq!(present_curve(1.0, &clip), 2.0);
        assert_eq!(present_curve(10.0, &clip), 4.0);
    }
}
