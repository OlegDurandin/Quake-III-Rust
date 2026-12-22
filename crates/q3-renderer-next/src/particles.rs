//! GPU particles (stage 4): simulated by a compute pass and drawn into the
//! HDR scene, after the view and before the post-processing, so bloom and
//! TAA take them. The shader is `shaders/particles.wgsl`.
//!
//! A map places emitters with `fx_particles` entities (ours; the game
//! ignores them):
//! - `kind` `dust`: motes drifting in a sphere of `radius` around
//!   `origin`, each living [`LIFE_DUST`] seconds and born again where it
//!   died: dust in a beam of light;
//! - `kind` `sparks`: every `period` seconds (default 2) `count`
//!   particles thrown from `origin`, falling under Quake's gravity (800)
//!   and bouncing off whatever the depth buffer shows: the surface's
//!   normal is rebuilt from the depth around the hit, so sparks bounce off
//!   floors, walls and models alike, as far as they are on screen.
//!
//! `count` is the particles of the emitter (default 256 dust, 96 sparks),
//! `_color` and `intensity` their light (linear, HDR: sparks are brighter
//! than white so bloom catches them). The particles add light: nothing is
//! lit or shadowed by them, and dust glows everywhere the emitter is, so
//! it belongs where light is (the reference room puts it in the sun under
//! the skylight).
//!
//! `r_particles` 0 turns them off. Time comes from the wall clock, a frame
//! step at most 50 ms.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use q3_renderer::tr_props::{entity_value, entity_vec3, parse_entities};
use q3_renderer_wgpu::view_stage::{ViewFrame, ViewStage};
use wgpu::util::DeviceExt;

use crate::fog::invert;

/// Emitters at most (the shader's `MAX_EMITTERS`).
pub const MAX_EMITTERS: usize = 16;
/// Particles at most, over all emitters.
pub const MAX_PARTICLES: usize = 16384;
/// A dust mote's life, seconds.
pub const LIFE_DUST: f32 = 8.0;

/// An emitter's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dust,
    Sparks,
}

/// An `fx_particles` entity.
#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    pub kind: Kind,
    pub origin: [f32; 3],
    pub radius: f32,
    pub count: u32,
    /// Seconds between bursts (sparks).
    pub period: f32,
    /// Linear colour times intensity.
    pub color: [f32; 3],
}

/// The `fx_particles` of an entity string, with their slices of the
/// buffer: at most [`MAX_EMITTERS`], [`MAX_PARTICLES`] in all.
pub fn parse_emitters(entities: &str) -> Vec<Emitter> {
    let mut out = Vec::new();
    let mut total = 0u32;
    for keys in parse_entities(entities) {
        if !entity_value(&keys, "classname").is_some_and(|c| c.eq_ignore_ascii_case("fx_particles")) || out.len() >= MAX_EMITTERS {
            continue;
        }
        let kind = match entity_value(&keys, "kind").unwrap_or("dust") {
            k if k.eq_ignore_ascii_case("sparks") => Kind::Sparks,
            _ => Kind::Dust,
        };
        let num = |k: &str, d: f32| entity_value(&keys, k).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        let count = (num("count", if kind == Kind::Dust { 256.0 } else { 96.0 }).max(1.0) as u32).min(MAX_PARTICLES as u32 - total);
        if count == 0 {
            break;
        }
        total += count;
        let c = entity_value(&keys, "_color").map_or(if kind == Kind::Dust { [1.0, 0.95, 0.85] } else { [1.0, 0.5, 0.15] }, |v| entity_vec3(Some(v)));
        let i = num("intensity", if kind == Kind::Dust { 0.35 } else { 6.0 }).max(0.0);
        out.push(Emitter {
            kind,
            origin: entity_vec3(entity_value(&keys, "origin")),
            radius: num("radius", 64.0).max(1.0),
            count,
            period: num("period", 2.0).max(0.1),
            color: c.map(|v| v.max(0.0) * i),
        });
    }
    out
}

/// The settings, from the cvars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleSettings {
    pub enabled: bool,
}

impl Default for ParticleSettings {
    fn default() -> Self {
        ParticleSettings { enabled: true }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    inv_view_proj: [f32; 16],
    view: [f32; 16],
    proj: [f32; 16],
    eye: [f32; 4],
    vp: [f32; 4],
    params: [f32; 4],
    emitters: [[f32; 4]; 3 * MAX_EMITTERS],
}

struct Gpu {
    compute_bgl: wgpu::BindGroupLayout,
    draw_bgl: wgpu::BindGroupLayout,
    compute: wgpu::ComputePipeline,
    draw: wgpu::RenderPipeline,
}

/// The pass: the emitters of the world (shared with the back end, which
/// reads them at a map change) and the particles' buffer.
pub struct Particles {
    settings: Rc<Cell<ParticleSettings>>,
    emitters: Rc<RefCell<Rc<Vec<Emitter>>>>,
    gpu: Option<Gpu>,
    /// The particles of `for_emitters`.
    buffer: Option<(Rc<Vec<Emitter>>, wgpu::Buffer)>,
    start: Instant,
    last: Option<Instant>,
}

fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| {
        let (col, row) = (i / 4, i % 4);
        (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum()
    })
}

impl Particles {
    pub fn new(settings: Rc<Cell<ParticleSettings>>, emitters: Rc<RefCell<Rc<Vec<Emitter>>>>) -> Particles {
        Particles { settings, emitters, gpu: None, buffer: None, start: Instant::now(), last: None }
    }

    fn pipelines(device: &wgpu::Device) -> Gpu {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("next particles"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/particles.wgsl").into()) });
        let uniform = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let depth = |visibility| wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let storage = |binding, visibility, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let cs = wgpu::ShaderStages::COMPUTE;
        let compute_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("next particles simulate"), entries: &[uniform(0, cs), depth(cs), storage(2, cs, false)] });
        let vf = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let draw_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next particles draw"),
            entries: &[uniform(0, vf), depth(wgpu::ShaderStages::FRAGMENT), storage(3, wgpu::ShaderStages::VERTEX, true)],
        });
        let cl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("next particles simulate"), bind_group_layouts: &[Some(&compute_bgl)], immediate_size: 0 });
        let compute = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("next particles simulate"),
            layout: Some(&cl),
            module: &module,
            entry_point: Some("cs_simulate"),
            compilation_options: Default::default(),
            cache: None,
        });
        let dl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("next particles draw"), bind_group_layouts: &[Some(&draw_bgl)], immediate_size: 0 });
        let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let draw = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("next particles draw"),
            layout: Some(&dl),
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
        Gpu { compute_bgl, draw_bgl, compute, draw }
    }
}

impl ViewStage for Particles {
    fn apply(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, f: &ViewFrame) {
        let emitters = self.emitters.borrow().clone();
        if !self.settings.get().enabled || emitters.is_empty() {
            self.last = None;
            return;
        }
        let now = Instant::now();
        let dt = self.last.map_or(0.0, |l| (now - l).as_secs_f32().min(0.05));
        self.last = Some(now);
        let total: u32 = emitters.iter().map(|e| e.count).sum();
        // a new buffer (all particles dead) when the world's emitters change
        if !self.buffer.as_ref().is_some_and(|(e, _)| Rc::ptr_eq(e, &emitters)) {
            let zero = vec![0u8; total as usize * 32];
            let b = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("next particles"), contents: &zero, usage: wgpu::BufferUsages::STORAGE });
            self.buffer = Some((emitters.clone(), b));
        }
        let gpu = self.gpu.get_or_insert_with(|| Self::pipelines(device));
        let vp = mul(&f.projection.map(f64::from), &f.view.map(f64::from));
        let Some(inv) = invert(&vp) else { return };
        let Some(inv_view) = invert(&f.view.map(f64::from)) else { return };
        let mut u = Uniforms {
            view_proj: vp.map(|v| v as f32),
            inv_view_proj: inv.map(|v| v as f32),
            view: f.view,
            proj: f.projection,
            eye: [inv_view[12] as f32, inv_view[13] as f32, inv_view[14] as f32, (now - self.start).as_secs_f32() % 4096.0],
            vp: f.viewport.map(|v| v as f32),
            params: [dt, f.projection[10], f.projection[14], emitters.len() as f32],
            emitters: [[0.0; 4]; 3 * MAX_EMITTERS],
        };
        let mut first = 0u32;
        for (i, e) in emitters.iter().enumerate() {
            u.emitters[3 * i] = [e.origin[0], e.origin[1], e.origin[2], e.radius];
            u.emitters[3 * i + 1] = [if e.kind == Kind::Dust { 0.0 } else { 1.0 }, first as f32, e.count as f32, e.period];
            u.emitters[3 * i + 2] = [e.color[0], e.color[1], e.color[2], 1.0];
            first += e.count;
        }
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("next particles"), contents: bytemuck::bytes_of(&u), usage: wgpu::BufferUsages::UNIFORM });
        let particles = &self.buffer.as_ref().unwrap().1;
        let cbg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next particles simulate"),
            layout: &gpu.compute_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(f.depth) },
                wgpu::BindGroupEntry { binding: 2, resource: particles.as_entire_binding() },
            ],
        });
        let dbg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next particles draw"),
            layout: &gpu.draw_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(f.depth) },
                wgpu::BindGroupEntry { binding: 3, resource: particles.as_entire_binding() },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("next particles simulate"), timestamp_writes: None });
            pass.set_pipeline(&gpu.compute);
            pass.set_bind_group(0, &cbg, &[]);
            pass.dispatch_workgroups(total.div_ceil(64), 1, 1);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("next particles draw"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: f.scene,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let [x, y, w, h] = f.viewport.map(|v| v as f32);
        pass.set_viewport(x, y, w, h, 0.0, 1.0);
        pass.set_pipeline(&gpu.draw);
        pass.set_bind_group(0, &dbg, &[]);
        pass.draw(0..6, 0..total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_emitters() {
        let text = r#"{ "classname" "worldspawn" }
{ "classname" "fx_particles" "origin" "1 2 3" "radius" "40" }
{ "classname" "fx_particles" "kind" "sparks" "origin" "0 0 100" "count" "50" "period" "3" "_color" "1 1 1" "intensity" "2" }
{ "classname" "light" "origin" "0 0 0" }"#;
        let e = parse_emitters(text);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].kind, Kind::Dust);
        assert_eq!((e[0].origin, e[0].radius, e[0].count), ([1.0, 2.0, 3.0], 40.0, 256));
        assert_eq!(e[1].kind, Kind::Sparks);
        assert_eq!((e[1].count, e[1].period, e[1].color), (50, 3.0, [2.0, 2.0, 2.0]));
    }

    #[test]
    fn the_buffer_is_bounded() {
        let text: String = (0..40).map(|_| "{ \"classname\" \"fx_particles\" \"count\" \"5000\" }\n").collect();
        let e = parse_emitters(&text);
        assert!(e.len() <= MAX_EMITTERS);
        assert_eq!(e.iter().map(|e| e.count as usize).sum::<usize>(), MAX_PARTICLES);
    }

    #[test]
    fn shader_constants_match() {
        let src = include_str!("shaders/particles.wgsl");
        assert!(src.contains(&format!("const MAX_EMITTERS: u32 = {MAX_EMITTERS}u;")));
        assert!(src.contains(&format!("const LIFE_DUST: f32 = {LIFE_DUST:?};")));
        assert!(src.contains(&format!("array<vec4<f32>, {}>", 3 * MAX_EMITTERS)));
        assert_eq!(std::mem::size_of::<Uniforms>(), 4 * 16 * 4 + 3 * 16 + 3 * MAX_EMITTERS * 16);
    }

    #[test]
    fn shader_validates() {
        let module = naga::front::wgsl::parse_str(include_str!("shaders/particles.wgsl")).expect("parse");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("valid");
    }
}
