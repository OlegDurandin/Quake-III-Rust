//! Volumetric fog (stage 3, step 5): the air scatters the light of the
//! dynamic lights (rockets, plasma, explosions, muzzle flashes) towards
//! the eye, so they glow in the air around them, strongly inside the
//! map's fog volumes and faintly in clear air.
//!
//! Retail's dlights only light surfaces, and its fog volumes are a colour
//! blended over the surfaces inside them by distance; neither lights the
//! air. The wgpu renderer's `r_volumetric` adds sun shafts in clear air.
//! This step is the dynamic lights' part, a [`ViewStage`] of the wgpu back
//! end: one fullscreen pass over the main view, added to the scene before
//! bloom and TAA (so the glow blooms and is antialiased).
//!
//! # The integral
//!
//! A point light of radius `R` seen through a uniform medium of density
//! `σ` adds along a view ray `σ · ∫ L(s) ds`, where `L` falls off with the
//! distance to the light. With `L = R0² / (D² + s²)` (an inverse square
//! softened by a core `R0 = CORE · R`, `D` the ray's nearest distance to
//! the light, `s` the distance along the ray from that point) the
//! integral has a closed form, [`in_scatter`]: `R0² / D' · (atan(sb / D') -
//! atan(sa / D'))` with `D' = sqrt(D² + R0²)`. It is taken over the part of
//! the ray inside the light's sphere and in front of the scene's depth,
//! so a wall cuts the glow where it stands. No shadows: light behind a
//! pillar still glows in the air in front of it.
//!
//! # The medium
//!
//! `σ` is `r_fogHaze` (default 0.0005 per unit: a faint glow in clear air)
//! plus, for each fog volume of the map (`fogParms`, density
//! `1 / distanceToOpaque` times [`FOG_SCALE`]), the share of that part of
//! the ray inside its box ([`segment_in_box`]). A rocket flying through a
//! fogged corridor leaves a lit trail in the fog.
//!
//! `r_fogScatter` scales it all (default 1, 0 off).

use std::cell::Cell;
use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use q3_renderer_wgpu::view_stage::{ViewFrame, ViewStage};
use wgpu::util::DeviceExt;

/// The lights and fog volumes a pass takes (the most the uniforms hold).
pub const MAX_LIGHTS: usize = 32;
pub const MAX_FOGS: usize = 16;
/// The core of a light's falloff, as a fraction of its radius.
pub const CORE: f32 = 0.1;
/// A fog volume's scattering density per `1 / distanceToOpaque`.
pub const FOG_SCALE: f32 = 1.0;

/// What the cvars set, read every frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogSettings {
    /// `r_fogScatter`.
    pub strength: f32,
    /// `r_fogHaze`, per world unit.
    pub haze: f32,
}

impl Default for FogSettings {
    fn default() -> Self {
        FogSettings { strength: 1.0, haze: 0.0005 }
    }
}

/// `R0² / D' · (atan((tb - t0) / D') - atan((ta - t0) / D'))`, `D' =
/// sqrt(d² + r0²)`: the integral of `r0² / (d² + r0² + (t - t0)²)` over
/// `t` from `ta` to `tb`.
pub fn in_scatter(ta: f32, tb: f32, t0: f32, d: f32, r0: f32) -> f32 {
    let dd = (d * d + r0 * r0).sqrt();
    r0 * r0 / dd * (((tb - t0) / dd).atan() - ((ta - t0) / dd).atan())
}

/// `[t0, t1]` of the ray `o + t·d` inside the box `lo..hi` (`t1 < t0`:
/// it misses).
pub fn segment_in_box(o: [f32; 3], d: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> [f32; 2] {
    let (mut t0, mut t1) = (f32::NEG_INFINITY, f32::INFINITY);
    for i in 0..3 {
        let inv = 1.0 / if d[i].abs() < 1e-6 { 1e-6 } else { d[i] };
        let (a, b) = ((lo[i] - o[i]) * inv, (hi[i] - o[i]) * inv);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    [t0, t1]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ScatterUniforms {
    inv_view_proj: [f32; 16],
    eye: [f32; 4],
    vp: [f32; 4],
    params: [f32; 4],
    lights: [[f32; 4]; 2 * MAX_LIGHTS],
    fogs: [[f32; 4]; 2 * MAX_FOGS],
}

/// The pass.
pub struct FogScatter {
    settings: Rc<Cell<FogSettings>>,
    gpu: Option<(wgpu::BindGroupLayout, wgpu::RenderPipeline)>,
}

impl FogScatter {
    pub fn new(settings: Rc<Cell<FogSettings>>) -> FogScatter {
        FogScatter { settings, gpu: None }
    }

    fn pipeline(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("next fog scatter"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/fog_scatter.wgsl").into()) });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next fog scatter"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("next fog scatter"), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("next fog scatter"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: q3_renderer_wgpu::post::SCENE_FORMAT,
                    blend: Some(wgpu::BlendState { color: add, alpha: add }),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        (bgl, pipeline)
    }
}

fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| {
        let (col, row) = (i / 4, i % 4);
        (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum()
    })
}

/// The inverse of a column-major 4x4 matrix (cofactors), `None` if
/// singular.
pub fn invert(m: &[f64; 16]) -> Option<[f64; 16]> {
    let mut inv = [0.0f64; 16];
    let a = m;
    inv[0] = a[5] * a[10] * a[15] - a[5] * a[11] * a[14] - a[9] * a[6] * a[15] + a[9] * a[7] * a[14] + a[13] * a[6] * a[11] - a[13] * a[7] * a[10];
    inv[4] = -a[4] * a[10] * a[15] + a[4] * a[11] * a[14] + a[8] * a[6] * a[15] - a[8] * a[7] * a[14] - a[12] * a[6] * a[11] + a[12] * a[7] * a[10];
    inv[8] = a[4] * a[9] * a[15] - a[4] * a[11] * a[13] - a[8] * a[5] * a[15] + a[8] * a[7] * a[13] + a[12] * a[5] * a[11] - a[12] * a[7] * a[9];
    inv[12] = -a[4] * a[9] * a[14] + a[4] * a[10] * a[13] + a[8] * a[5] * a[14] - a[8] * a[6] * a[13] - a[12] * a[5] * a[10] + a[12] * a[6] * a[9];
    inv[1] = -a[1] * a[10] * a[15] + a[1] * a[11] * a[14] + a[9] * a[2] * a[15] - a[9] * a[3] * a[14] - a[13] * a[2] * a[11] + a[13] * a[3] * a[10];
    inv[5] = a[0] * a[10] * a[15] - a[0] * a[11] * a[14] - a[8] * a[2] * a[15] + a[8] * a[3] * a[14] + a[12] * a[2] * a[11] - a[12] * a[3] * a[10];
    inv[9] = -a[0] * a[9] * a[15] + a[0] * a[11] * a[13] + a[8] * a[1] * a[15] - a[8] * a[3] * a[13] - a[12] * a[1] * a[11] + a[12] * a[3] * a[9];
    inv[13] = a[0] * a[9] * a[14] - a[0] * a[10] * a[13] - a[8] * a[1] * a[14] + a[8] * a[2] * a[13] + a[12] * a[1] * a[10] - a[12] * a[2] * a[9];
    inv[2] = a[1] * a[6] * a[15] - a[1] * a[7] * a[14] - a[5] * a[2] * a[15] + a[5] * a[3] * a[14] + a[13] * a[2] * a[7] - a[13] * a[3] * a[6];
    inv[6] = -a[0] * a[6] * a[15] + a[0] * a[7] * a[14] + a[4] * a[2] * a[15] - a[4] * a[3] * a[14] - a[12] * a[2] * a[7] + a[12] * a[3] * a[6];
    inv[10] = a[0] * a[5] * a[15] - a[0] * a[7] * a[13] - a[4] * a[1] * a[15] + a[4] * a[3] * a[13] + a[12] * a[1] * a[7] - a[12] * a[3] * a[5];
    inv[14] = -a[0] * a[5] * a[14] + a[0] * a[6] * a[13] + a[4] * a[1] * a[14] - a[4] * a[2] * a[13] - a[12] * a[1] * a[6] + a[12] * a[2] * a[5];
    inv[3] = -a[1] * a[6] * a[11] + a[1] * a[7] * a[10] + a[5] * a[2] * a[11] - a[5] * a[3] * a[10] - a[9] * a[2] * a[7] + a[9] * a[3] * a[6];
    inv[7] = a[0] * a[6] * a[11] - a[0] * a[7] * a[10] - a[4] * a[2] * a[11] + a[4] * a[3] * a[10] + a[8] * a[2] * a[7] - a[8] * a[3] * a[6];
    inv[11] = -a[0] * a[5] * a[11] + a[0] * a[7] * a[9] + a[4] * a[1] * a[11] - a[4] * a[3] * a[9] - a[8] * a[1] * a[7] + a[8] * a[3] * a[5];
    inv[15] = a[0] * a[5] * a[10] - a[0] * a[6] * a[9] - a[4] * a[1] * a[10] + a[4] * a[2] * a[9] + a[8] * a[1] * a[6] - a[8] * a[2] * a[5];
    let det = a[0] * inv[0] + a[1] * inv[4] + a[2] * inv[8] + a[3] * inv[12];
    (det.abs() > 1e-300).then(|| inv.map(|v| v / det))
}

impl ViewStage for FogScatter {
    fn apply(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, f: &ViewFrame) {
        let s = self.settings.get();
        if s.strength <= 0.0 || f.lights.is_empty() {
            return;
        }
        let (bgl, pipeline) = self.gpu.get_or_insert_with(|| Self::pipeline(device));
        let vp = mul(&f.projection.map(f64::from), &f.view.map(f64::from));
        let Some(inv) = invert(&vp) else { return };
        let Some(inv_view) = invert(&f.view.map(f64::from)) else { return };
        let mut u = ScatterUniforms {
            inv_view_proj: inv.map(|v| v as f32),
            eye: [inv_view[12] as f32, inv_view[13] as f32, inv_view[14] as f32, s.strength],
            vp: f.viewport.map(|v| v as f32),
            params: [s.haze.max(0.0), FOG_SCALE, f.lights.len().min(MAX_LIGHTS) as f32, f.fogs.len().min(MAX_FOGS) as f32],
            lights: [[0.0; 4]; 2 * MAX_LIGHTS],
            fogs: [[0.0; 4]; 2 * MAX_FOGS],
        };
        for (i, l) in f.lights.iter().take(MAX_LIGHTS).enumerate() {
            u.lights[2 * i] = [l.origin[0], l.origin[1], l.origin[2], l.radius.max(0.0)];
            u.lights[2 * i + 1] = [l.color[0], l.color[1], l.color[2], 0.0];
        }
        for (i, g) in f.fogs.iter().take(MAX_FOGS).enumerate() {
            u.fogs[2 * i] = [g.mins[0], g.mins[1], g.mins[2], 1.0 / g.depth_for_opaque.max(1.0)];
            u.fogs[2 * i + 1] = [g.maxs[0], g.maxs[1], g.maxs[2], 0.0];
        }
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("next fog scatter"), contents: bytemuck::bytes_of(&u), usage: wgpu::BufferUsages::UNIFORM });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next fog scatter"),
            layout: bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(f.depth) }],
        });
        let [x, y, w, h] = f.viewport;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("next fog scatter"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: f.scene,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The closed form is the integral (midpoint rule).
    #[test]
    fn in_scatter_is_the_integral() {
        for (ta, tb, t0, d, r0) in [(0.0f32, 300.0, 120.0, 30.0, 50.0), (50.0, 90.0, 200.0, 5.0, 10.0), (0.0, 10.0, 5.0, 0.0, 2.0)] {
            let n = 20000;
            let h = (tb - ta) / n as f32;
            let num: f64 = (0..n)
                .map(|i| {
                    let t = ta + (i as f32 + 0.5) * h;
                    (r0 * r0 / (d * d + r0 * r0 + (t - t0) * (t - t0))) as f64 * h as f64
                })
                .sum();
            let c = in_scatter(ta, tb, t0, d, r0) as f64;
            assert!((c - num).abs() < 1e-3 * num.max(1.0), "{c} vs {num}");
        }
    }

    /// Bounded: never more than π·R0 however close the ray passes, so a
    /// light at the eye does not blow up.
    #[test]
    fn in_scatter_is_bounded() {
        let r0 = 50.0;
        let v = in_scatter(-1e6, 1e6, 0.0, 0.0, r0);
        assert!((v - std::f32::consts::PI * r0).abs() < 1e-2);
        assert!(in_scatter(0.0, 100.0, 50.0, 300.0, r0) < in_scatter(0.0, 100.0, 50.0, 30.0, r0));
    }

    #[test]
    fn box_segments() {
        let s = segment_in_box([0.0; 3], [1.0, 0.0, 0.0], [10.0, -5.0, -5.0], [20.0, 5.0, 5.0]);
        assert_eq!(s, [10.0, 20.0]);
        let miss = segment_in_box([0.0; 3], [1.0, 0.0, 0.0], [10.0, 6.0, -5.0], [20.0, 9.0, 5.0]);
        assert!(miss[1] < miss[0]);
        // the eye inside: starts behind it
        let inside = segment_in_box([15.0, 0.0, 0.0], [1.0, 0.0, 0.0], [10.0, -5.0, -5.0], [20.0, 5.0, 5.0]);
        assert_eq!(inside, [-5.0, 5.0]);
    }

    #[test]
    fn inverse() {
        let m: [f64; 16] = [2.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 1.0, 2.0, 3.0, 1.0];
        let i = invert(&m).unwrap();
        let p = mul(&m, &i);
        for (k, v) in p.iter().enumerate() {
            assert!((v - if k % 5 == 0 { 1.0 } else { 0.0 }).abs() < 1e-12);
        }
    }

    /// The shader's constants are these.
    #[test]
    fn shader_constants_match() {
        let src = include_str!("shaders/fog_scatter.wgsl");
        assert!(src.contains(&format!("const MAX_LIGHTS: u32 = {MAX_LIGHTS}u;")));
        assert!(src.contains(&format!("const MAX_FOGS: u32 = {MAX_FOGS}u;")));
        assert!(src.contains(&format!("const CORE: f32 = {CORE:?};")));
        assert!(src.contains(&format!("array<vec4<f32>, {}>", 2 * MAX_LIGHTS)));
        assert!(src.contains(&format!("array<vec4<f32>, {}>", 2 * MAX_FOGS)));
    }
}
