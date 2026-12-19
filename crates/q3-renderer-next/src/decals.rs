//! Projected decals (stage 4): stains, scorch marks and painted stripes
//! laid over whatever surface is inside a box, by the scene's depth. The
//! shader is `shaders/decals.wgsl`; it runs first of `next`'s passes over
//! the view, so the fog, the GI and the particles go over the decals.
//!
//! A map places them with `fx_decal` entities (ours; the game ignores
//! them): `origin`, `size` (the box's length, width and depth, default
//! "64 64 32"), `angles` or `angle` (the box's frame: it projects along
//! its own up axis, so a floor decal needs none and a wall decal pitches
//! 90), `kind` (`grime`, `scorch` or `stripes`), `_color` (grime's and
//! the stripes' paint) and `strength` (0..1, default 1).
//!
//! A decal multiplies the lit scene: it darkens the surface and tints it,
//! and fades on surfaces turned away from its axis and towards the ends of
//! its depth. It changes neither the lighting nor the material (no normal
//! or roughness of its own). The patterns are computed in the shader, so
//! decals need no images. Retail maps have none; `r_decals 0` hides them.
//! The cgame's marks (bullet holes, scorch from explosions) are a
//! different system and stay as they were.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use q3_renderer::tr_props::{entity_value, entity_vec3, parse_entities};
use q3_renderer_wgpu::view_stage::{ViewFrame, ViewStage};
use q3_shared::math::{Vec3, angles_to_axis};
use wgpu::util::DeviceExt;

use crate::fog::invert;

/// Decals at most (the shader's `MAX_DECALS`).
pub const MAX_DECALS: usize = 32;

/// A decal: its box, as the shader takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decal {
    /// World from box coordinates (-1..1), three rows of `[x y z 1]`.
    pub world_from_box: [[f32; 4]; 3],
    /// Box coordinates from world, three rows.
    pub box_from_world: [[f32; 4]; 3],
    /// 0 grime, 1 scorch, 2 stripes.
    pub kind: f32,
    pub seed: f32,
    pub color: [f32; 3],
    pub strength: f32,
}

/// The box of a decal at `origin` with frame `angles` (degrees) and full
/// `size`.
pub fn decal_box(origin: [f32; 3], angles: [f32; 3], size: [f32; 3]) -> ([[f32; 4]; 3], [[f32; 4]; 3]) {
    let axis = angles_to_axis(Vec3::new(angles[0], angles[1], angles[2]));
    let half = size.map(|s| (s * 0.5).max(0.5));
    let mut wfb = [[0.0; 4]; 3];
    let mut bfw = [[0.0; 4]; 3];
    for r in 0..3 {
        wfb[r] = [axis[0][r] * half[0], axis[1][r] * half[1], axis[2][r] * half[2], origin[r]];
        let a = axis[r];
        let d = a[0] * origin[0] + a[1] * origin[1] + a[2] * origin[2];
        bfw[r] = [a[0] / half[r], a[1] / half[r], a[2] / half[r], -d / half[r]];
    }
    (wfb, bfw)
}

/// The `fx_decal`s of an entity string, at most [`MAX_DECALS`].
pub fn parse_decals(entities: &str) -> Vec<Decal> {
    let mut out = Vec::new();
    for keys in parse_entities(entities) {
        if !entity_value(&keys, "classname").is_some_and(|c| c.eq_ignore_ascii_case("fx_decal")) || out.len() >= MAX_DECALS {
            continue;
        }
        let kind = match entity_value(&keys, "kind").unwrap_or("grime") {
            k if k.eq_ignore_ascii_case("scorch") => 1.0,
            k if k.eq_ignore_ascii_case("stripes") => 2.0,
            _ => 0.0,
        };
        let size = entity_value(&keys, "size").map_or([64.0, 64.0, 32.0], |v| entity_vec3(Some(v)));
        let mut angles = entity_vec3(entity_value(&keys, "angles"));
        if entity_value(&keys, "angles").is_none() {
            angles[1] = entity_value(&keys, "angle").and_then(|a| a.parse().ok()).unwrap_or(0.0);
        }
        let (world_from_box, box_from_world) = decal_box(entity_vec3(entity_value(&keys, "origin")), angles, size);
        let color = entity_value(&keys, "_color").map_or(if kind == 2.0 { [0.85, 0.62, 0.08] } else { [0.45, 0.42, 0.38] }, |v| entity_vec3(Some(v)));
        let strength = entity_value(&keys, "strength").and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
        out.push(Decal { world_from_box, box_from_world, kind, seed: out.len() as f32 * 0.618, color, strength });
    }
    out
}

/// The settings, from the cvars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecalSettings {
    pub enabled: bool,
}

impl Default for DecalSettings {
    fn default() -> Self {
        DecalSettings { enabled: true }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    inv_view_proj: [f32; 16],
    vp: [f32; 4],
    decals: [[f32; 4]; 8 * MAX_DECALS],
}

/// The pass.
pub struct Decals {
    settings: Rc<Cell<DecalSettings>>,
    decals: Rc<RefCell<Rc<Vec<Decal>>>>,
    gpu: Option<(wgpu::BindGroupLayout, wgpu::RenderPipeline)>,
}

fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| {
        let (col, row) = (i / 4, i % 4);
        (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum()
    })
}

impl Decals {
    pub fn new(settings: Rc<Cell<DecalSettings>>, decals: Rc<RefCell<Rc<Vec<Decal>>>>) -> Decals {
        Decals { settings, decals, gpu: None }
    }

    fn pipeline(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("next decals"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/decals.wgsl").into()) });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next decals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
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
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("next decals"), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        // the scene times the decal
        let multiply = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Dst, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("next decals"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            // the box's back faces: one fragment a pixel, the eye inside or not
            primitive: wgpu::PrimitiveState { cull_mode: Some(wgpu::Face::Front), ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: q3_renderer_wgpu::post::SCENE_FORMAT,
                    blend: Some(wgpu::BlendState { color: multiply, alpha: wgpu::BlendComponent::REPLACE }),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        (bgl, pipeline)
    }
}

impl ViewStage for Decals {
    fn apply(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, f: &ViewFrame) {
        let decals = self.decals.borrow().clone();
        if !self.settings.get().enabled || decals.is_empty() {
            return;
        }
        let (bgl, pipeline) = self.gpu.get_or_insert_with(|| Self::pipeline(device));
        let vp = mul(&f.projection.map(f64::from), &f.view.map(f64::from));
        let Some(inv) = invert(&vp) else { return };
        let mut u = Uniforms { view_proj: vp.map(|v| v as f32), inv_view_proj: inv.map(|v| v as f32), vp: f.viewport.map(|v| v as f32), decals: [[0.0; 4]; 8 * MAX_DECALS] };
        for (i, d) in decals.iter().take(MAX_DECALS).enumerate() {
            u.decals[8 * i..8 * i + 3].copy_from_slice(&d.world_from_box);
            u.decals[8 * i + 3..8 * i + 6].copy_from_slice(&d.box_from_world);
            u.decals[8 * i + 6] = [d.kind, d.seed, 0.0, 0.0];
            u.decals[8 * i + 7] = [d.color[0], d.color[1], d.color[2], d.strength];
        }
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("next decals"), contents: bytemuck::bytes_of(&u), usage: wgpu::BufferUsages::UNIFORM });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next decals"),
            layout: bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(f.depth) }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("next decals"),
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
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..36, 0..decals.len().min(MAX_DECALS) as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(m: &[[f32; 4]; 3], p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }

    #[test]
    fn boxes_invert() {
        let (wfb, bfw) = decal_box([100.0, -20.0, 8.0], [90.0, 30.0, 0.0], [64.0, 32.0, 16.0]);
        for b in [[0.0, 0.0, 0.0], [1.0, -1.0, 0.5], [-0.3, 0.7, -1.0]] {
            let back = apply(&bfw, apply(&wfb, b));
            for k in 0..3 {
                assert!((back[k] - b[k]).abs() < 1e-4, "{b:?} -> {back:?}");
            }
        }
        // no turn: the box's up is the world's up, its extent half the size
        let (wfb, _) = decal_box([0.0; 3], [0.0; 3], [64.0, 32.0, 16.0]);
        assert_eq!(apply(&wfb, [0.0, 0.0, 1.0]), [0.0, 0.0, 8.0]);
        assert_eq!(apply(&wfb, [1.0, 1.0, 0.0]), [32.0, 16.0, 0.0]);
    }

    #[test]
    fn parses_decals() {
        let text = "{ \"classname\" \"fx_decal\" \"origin\" \"1 2 3\" \"kind\" \"scorch\" }\n{ \"classname\" \"fx_decal\" \"kind\" \"stripes\" \"size\" \"128 32 16\" \"strength\" \"0.5\" }\n{ \"classname\" \"light\" }";
        let d = parse_decals(text);
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].kind, d[1].kind, d[1].strength), (1.0, 2.0, 0.5));
        assert_eq!(apply(&d[0].world_from_box, [0.0; 3]), [1.0, 2.0, 3.0]);
    }

    /// The shader's cube faces outwards (counter-clockwise seen from
    /// outside), so culling front faces keeps exactly the back ones.
    #[test]
    fn cube_faces_out() {
        let src = include_str!("shaders/decals.wgsl");
        let list = src.split("array<u32, 36>(").nth(1).unwrap().split(')').next().unwrap();
        let idx: Vec<u32> = list.split(',').map(|s| s.trim().trim_end_matches('u').parse().unwrap()).collect();
        assert_eq!(idx.len(), 36);
        let corner = |c: u32| [if c & 1 != 0 { 1.0f32 } else { -1.0 }, if c & 2 != 0 { 1.0 } else { -1.0 }, if c & 4 != 0 { 1.0 } else { -1.0 }];
        for t in idx.chunks_exact(3) {
            let [a, b, c] = [corner(t[0]), corner(t[1]), corner(t[2])];
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            let centre = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0, (a[2] + b[2] + c[2]) / 3.0];
            assert!(n[0] * centre[0] + n[1] * centre[1] + n[2] * centre[2] > 0.0, "{t:?}");
        }
    }

    #[test]
    fn shader_validates_and_matches() {
        let src = include_str!("shaders/decals.wgsl");
        assert!(src.contains(&format!("const MAX_DECALS: u32 = {MAX_DECALS}u;")));
        assert!(src.contains(&format!("array<vec4<f32>, {}>", 8 * MAX_DECALS)));
        let module = naga::front::wgsl::parse_str(src).expect("parse");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("valid");
    }
}
