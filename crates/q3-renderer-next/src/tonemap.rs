//! Tone mapping (stage 3, step 1): the present step of the new renderer,
//! installed into the wgpu back end's post chains through
//! [`PresentStageFactory`].
//!
//! The scene is the floating-point frame retail would have put into its
//! 8-bit framebuffer; overbright light is above 1. Retail cuts it at 1
//! (or rolls it off with `r_tonemap`) in display values, per channel, so
//! bright coloured light turns white or changes hue at the cut. Here the
//! display value is decoded to linear light and mapped by luminance:
//!
//! - `r_toneMap 0`: retail's curve (as `cl_renderer wgpu`);
//! - `r_toneMap 1` (default): [`neutral`]. Below `NEUTRAL_KNEE` of linear
//!   luminance nothing changes, so the game's mid tones and darks look as
//!   in retail; above it luminance rolls off towards the peak, the hue is
//!   kept, and a channel that would pass the peak is pulled towards the
//!   grey of equal luminance;
//! - `r_toneMap 2`: the ACES fit of Krzysztof Narkowicz, scaled so that
//!   mid grey (0.18) stays 0.18 ([`aces_norm`]): more contrast, darker
//!   shadows.
//!
//! `r_exposure` (EV, default 0) scales the light before the curve.
//! On an HDR output the curves roll off to the display's peak instead of
//! to white, as `r_tonemap` does in the wgpu renderer.

use std::cell::Cell;
use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use q3_renderer_wgpu::post::{COMMON_WGSL, PostSettings, PresentStage, PresentStageFactory, PresentTarget, TONEMAP_KNEE, intermediate_format};
use wgpu::util::DeviceExt;

/// The fraction of the (linear) peak below which the neutral operator
/// changes nothing: Khronos' 0.76, about 0.89 in display values.
pub const NEUTRAL_KNEE: f32 = 0.76;

/// How much the neutral operator desaturates what it compresses
/// (Khronos' value).
pub const NEUTRAL_DESATURATION: f32 = 0.15;

/// The operators of `r_toneMap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Retail,
    Neutral,
    Aces,
}

impl Operator {
    /// `r_toneMap`'s value; anything unknown is the default.
    pub fn from_cvar(v: i32) -> Operator {
        match v {
            0 => Operator::Retail,
            2 => Operator::Aces,
            _ => Operator::Neutral,
        }
    }
}

/// What the renderer reads from its cvars each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToneSettings {
    pub op: Operator,
    /// `r_exposure`, in stops.
    pub exposure_ev: f32,
}

impl Default for ToneSettings {
    fn default() -> Self {
        ToneSettings { op: Operator::Neutral, exposure_ev: 0.0 }
    }
}

/// sRGB decoding, extended past 1 (overbright light).
pub fn decode(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// sRGB encoding, extended past 1.
pub fn encode(l: f32) -> f32 {
    if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

/// The neutral operator on linear `rgb`, rolling off to `peak` (linear).
pub fn neutral(rgb: [f32; 3], peak: f32) -> [f32; 3] {
    let m = rgb[0].max(rgb[1]).max(rgb[2]);
    let k = NEUTRAL_KNEE * peak;
    if m <= k {
        return rgb;
    }
    let d = peak - k;
    let m2 = peak - d * d / (m + d - k);
    let g = 1.0 - 1.0 / (NEUTRAL_DESATURATION * (m - m2) + 1.0);
    rgb.map(|c| c * (m2 / m) * (1.0 - g) + m2 * g)
}

/// Narkowicz's ACES fit on one channel of linear light, rolling off to
/// `peak`.
pub fn aces(l: f32, peak: f32) -> f32 {
    let x = l / peak;
    ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0) * peak
}

/// The factor that keeps mid grey: `aces(0.18 * norm, peak) == 0.18`.
pub fn aces_norm(peak: f32) -> f32 {
    let (mut lo, mut hi) = (0.01f32, 100.0f32);
    for _ in 0..60 {
        let mid = (lo * hi).sqrt();
        if aces(0.18 * mid, peak) < 0.18 { lo = mid } else { hi = mid }
    }
    (lo * hi).sqrt()
}

/// The whole curve for a grey scene value `c`, without grading: what the
/// shader computes per channel for a grey pixel.
pub fn curve(c: f32, s: &PostSettings, t: &ToneSettings) -> f32 {
    let (scale, inv_gamma) = scale_and_inv_gamma(s);
    let d = c.max(0.0).powf(inv_gamma) * scale;
    let peak = s.hdr_peak.max(1.0);
    let exposure = t.exposure_ev.exp2();
    match t.op {
        Operator::Retail => {
            let d = d * exposure;
            if s.tonemap {
                let (k, r) = (TONEMAP_KNEE, peak - TONEMAP_KNEE);
                if d < k { d } else { k + r * (1.0 - (-(d - k) / r).exp()) }
            } else {
                d.min(peak)
            }
        }
        Operator::Neutral => encode(neutral([decode(d) * exposure; 3], decode(peak))[0]),
        Operator::Aces => {
            let lpeak = decode(peak);
            encode(aces(decode(d) * exposure * aces_norm(lpeak), lpeak))
        }
    }
}

fn scale_and_inv_gamma(s: &PostSettings) -> (f32, f32) {
    ((1 << s.overbright_bits.clamp(0, 4)) as f32, 1.0 / s.gamma.clamp(0.5, 3.0))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ToneUniforms {
    scale: f32,
    inv_gamma: f32,
    retail_shoulder: f32,
    retail_knee: f32,
    saturation: f32,
    contrast: f32,
    srgb_out: f32,
    peak: f32,
    op: u32,
    exposure: f32,
    knee: f32,
    norm: f32,
}

/// Makes the tone mapping stage for each post chain; the settings are
/// shared with [`crate::NextBackend`], which updates them from the cvars
/// every frame.
pub struct ToneFactory {
    pub settings: Rc<Cell<ToneSettings>>,
}

impl PresentStageFactory for ToneFactory {
    fn create(&self, device: &wgpu::Device, output_format: wgpu::TextureFormat) -> Box<dyn PresentStage> {
        Box::new(TonePass::new(device, output_format, self.settings.clone()))
    }
}

/// The pass: one pipeline for the present chain's intermediate and one
/// for the output.
pub struct TonePass {
    bgl: wgpu::BindGroupLayout,
    inter: (wgpu::TextureFormat, wgpu::RenderPipeline),
    output: (wgpu::TextureFormat, wgpu::RenderPipeline),
    settings: Rc<Cell<ToneSettings>>,
}

impl TonePass {
    fn new(device: &wgpu::Device, output_format: wgpu::TextureFormat, settings: Rc<Cell<ToneSettings>>) -> TonePass {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("next tonemap"),
            source: wgpu::ShaderSource::Wgsl(format!("{COMMON_WGSL}\n{}", include_str!("shaders/tonemap.wgsl")).into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next tonemap"),
            entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("next tonemap"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = |format| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("next tonemap"),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let inter_format = intermediate_format(output_format);
        TonePass {
            inter: (inter_format, pipeline(inter_format)),
            output: (output_format, pipeline(output_format)),
            bgl,
            settings,
        }
    }
}

impl PresentStage for TonePass {
    fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        scene: &wgpu::TextureView,
        target: PresentTarget<'_>,
        s: &PostSettings,
    ) {
        let pipeline = if target.format == self.output.0 {
            &self.output.1
        } else {
            debug_assert_eq!(target.format, self.inter.0);
            &self.inter.1
        };
        let t = self.settings.get();
        let (scale, inv_gamma) = scale_and_inv_gamma(s);
        let peak = s.hdr_peak.max(1.0);
        let u = ToneUniforms {
            scale,
            inv_gamma,
            retail_shoulder: if s.tonemap { 1.0 } else { 0.0 },
            retail_knee: TONEMAP_KNEE,
            saturation: s.saturation,
            contrast: s.contrast,
            srgb_out: if target.srgb_out { 1.0 } else { 0.0 },
            peak,
            op: match t.op {
                Operator::Retail => 0,
                Operator::Neutral => 1,
                Operator::Aces => 2,
            },
            exposure: t.exposure_ev.exp2(),
            knee: NEUTRAL_KNEE,
            norm: if t.op == Operator::Aces { aces_norm(decode(peak)) } else { 1.0 },
        };
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("next tonemap"),
            contents: bytemuck::bytes_of(&u),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next tonemap"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(scene) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("next tonemap"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_renderer_wgpu::post::present_curve;

    fn settings(bits: i32, tonemap: bool) -> PostSettings {
        PostSettings { overbright_bits: bits, tonemap, ..Default::default() }
    }

    /// `r_toneMap 0` is the wgpu renderer's curve.
    #[test]
    fn retail_operator_is_the_wgpu_curve() {
        let t = ToneSettings { op: Operator::Retail, exposure_ev: 0.0 };
        for (bits, tm) in [(0, false), (1, false), (1, true), (2, true)] {
            let s = settings(bits, tm);
            for i in 0..=400 {
                let c = i as f32 / 200.0;
                assert!((curve(c, &s, &t) - present_curve(c, &s)).abs() < 1e-5, "{bits} {tm} {c}");
            }
        }
    }

    /// The neutral operator leaves everything below its knee as retail
    /// shows it (the feel of the game: its darks and mid tones), and is
    /// continuous, rising and bounded above it.
    #[test]
    fn neutral_keeps_the_mid_tones() {
        let t = ToneSettings::default();
        let s = settings(1, false);
        let knee_display = encode(NEUTRAL_KNEE);
        let mut last = 0.0;
        for i in 0..=2000 {
            let c = i as f32 / 500.0;
            let ours = curve(c, &s, &t);
            let retail = present_curve(c, &s);
            if retail <= knee_display - 1e-3 {
                assert!((ours - retail).abs() < 1e-4, "{c}: {ours} vs {retail}");
            }
            assert!(ours >= last - 1e-6 && ours <= 1.0 + 1e-6, "{c}: {ours}");
            last = ours;
        }
        assert!(curve(4.0, &s, &t) > 0.99, "white is reached");
    }

    /// Overbright coloured light keeps its colour: hue order and most of
    /// its saturation (retail's clip would turn this orange yellow).
    #[test]
    fn neutral_keeps_colour() {
        let out = neutral([3.0, 1.2, 0.1], 1.0);
        assert!(out[0] <= 1.0 && out[0] > out[1] && out[1] > out[2], "{out:?}");
        let sat = |c: [f32; 3]| 1.0 - c[2] / c[0];
        assert!(sat(out) > 0.7, "{out:?}");
        assert!((out[1] / out[0] - 0.4).abs() < 0.15, "hue kept: {out:?}");
        // below the knee nothing moves
        assert_eq!(neutral([0.7, 0.3, 0.1], 1.0), [0.7, 0.3, 0.1]);
    }

    /// ACES keeps mid grey where it was, at SDR and with an HDR peak.
    #[test]
    fn aces_keeps_mid_grey() {
        for peak in [1.0, decode(2.0), decode(4.0)] {
            let n = aces_norm(peak);
            assert!((aces(0.18 * n, peak) - 0.18).abs() < 1e-4, "peak {peak}");
        }
    }

    /// Exposure is a factor on linear light: +1 EV doubles it.
    #[test]
    fn exposure_doubles_linear_light() {
        let s = settings(0, false);
        let t0 = ToneSettings::default();
        let t1 = ToneSettings { exposure_ev: 1.0, ..t0 };
        let c = 0.3;
        let (a, b) = (decode(curve(c, &s, &t0)), decode(curve(c, &s, &t1)));
        assert!((b / a - 2.0).abs() < 1e-3, "{a} {b}");
    }

    /// With an HDR peak the curves roll off to it, not to 1.
    #[test]
    fn hdr_peak_is_the_limit() {
        let s = PostSettings { hdr_peak: 4.0, ..settings(1, false) };
        for op in [Operator::Neutral, Operator::Aces] {
            let t = ToneSettings { op, exposure_ev: 0.0 };
            let top = curve(100.0, &s, &t);
            assert!(top > 1.5 && top <= 4.0 + 1e-3, "{op:?}: {top}");
        }
    }
}
