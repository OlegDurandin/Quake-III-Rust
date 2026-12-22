//! Motion vectors of moving models for TAA (our extension; off unless a
//! back end turns it on with [`crate::WgpuBackend::set_motion_vectors`]:
//! `q3-renderer-next`'s `r_taaMotion`, DECISIONS.md D3).
//!
//! `r_taa` reprojects every pixel as a static point moved by the camera
//! alone ([`crate::post::taa`]). Players, rockets and rotating items move
//! on their own, so their history is looked up in the wrong place and only
//! the neighbourhood clamp keeps them from smearing: fast ones trail,
//! rotating ones blur. Here each opaque batch of a model in the main view
//! is drawn a second time into a motion texture that holds, per pixel,
//! where that point of the model was on screen last frame, and TAA takes
//! its history from there.
//!
//! # Recording
//!
//! While the main world view is recorded ([`MotionRecording::recording`]),
//! the sink pushes each depth-writing batch of a scene entity (not the
//! world, not the first-person weapon) as positions in the entity's
//! space ([`MotionBatch`]) and the entity's model matrix and identity
//! ([`MotionEntity`]) once per view.
//!
//! # Last frame's transform
//!
//! Entities have no identity across frames in the renderer's API: the
//! cgame rebuilds the list every frame. An entity is matched
//! ([`match_previous`]) to the entity of last frame's main view with the
//! same type, model, skin and shader whose origin is nearest, within
//! [`MATCH_DISTANCE`] (a rocket moves 15 units a frame at 60 fps). The
//! separate legs, torso and head of a player have different models, so
//! they match their own. Without a match (a new entity, a respawn) the
//! entity is taken as still: the camera's reprojection, as before.
//!
//! Rigid motion only: an MD3's vertex animation between frames is not in
//! the vectors, the clamp handles it as before.
//!
//! # Drawing and use
//!
//! [`MotionPass::draw`], after the view and before TAA, draws the batches
//! with the current unjittered view-projection times the entity's matrix
//! and last frame's times its match's, into [`MOTION_FORMAT`] (last NDC x,
//! y; window depth; 1) over its own depth buffer. TAA uses a pixel's vector
//! only where its depth is the scene's within [`DEPTH_TOLERANCE`] of the
//! distance, so a model hidden behind a wall, or seen through a
//! translucent effect, gives no vector there.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use q3_shared::tr_types::RefEntity;

use crate::post::TaaView;

/// The motion texture's format (32-bit: the window depth is compared).
pub const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// Entities of the same kind further apart than this between two frames
/// are not the same one.
pub const MATCH_DISTANCE: f32 = 128.0;

/// A motion vector belongs to a pixel when its depth is the scene's within
/// this fraction of the distance (taa.wgsl's `MOTION_DEPTH_TOLERANCE`).
pub const DEPTH_TOLERANCE: f32 = 0.01;

/// What an entity is, for matching across frames: type, model, skin,
/// shader.
pub type EntityKey = [i32; 4];

/// An entity of the recorded main view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionEntity {
    pub key: EntityKey,
    pub origin: [f32; 3],
    /// Column-major, entity space to world.
    pub model: [f32; 16],
}

/// A batch of a scene entity: its indexes in the frame's index buffer and
/// its vertexes (positions in the entity's space) in the vertex buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBatch {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    /// Index into [`MotionRecording::entities`].
    pub entity: u32,
}

/// The frame's recording (part of [`crate::frame::Frame`]).
#[derive(Debug, Clone, Default)]
pub struct MotionRecording {
    /// Motion vectors are on.
    pub enabled: bool,
    /// The main world view is being recorded.
    pub recording: bool,
    /// Its TAA jitter in NDC: the motion pass is rasterized with it, so
    /// its depths are the scene's.
    pub jitter: [f32; 2],
    pub entities: Vec<MotionEntity>,
    pub batches: Vec<MotionBatch>,
    /// Scene entity index to its slot in `entities`.
    slots: HashMap<usize, u32>,
}

impl MotionRecording {
    /// Empties the recording (keeps `enabled`).
    pub fn clear(&mut self) {
        self.recording = false;
        self.jitter = [0.0; 2];
        self.entities.clear();
        self.batches.clear();
        self.slots.clear();
    }

    /// The slot of scene entity `index`, added on first use.
    pub fn entity_slot(&mut self, index: usize, e: &RefEntity) -> u32 {
        if let Some(&s) = self.slots.get(&index) {
            return s;
        }
        let s = self.entities.len() as u32;
        self.entities.push(MotionEntity { key: entity_key(e), origin: e.origin.0, model: model_matrix(e) });
        self.slots.insert(index, s);
        s
    }
}

/// [`EntityKey`] of `e`.
pub fn entity_key(e: &RefEntity) -> EntityKey {
    [e.re_type, e.h_model, e.custom_skin, e.custom_shader]
}

/// `e`'s entity space to world, column-major (`R_RotateForEntity`: the
/// axes as columns, the origin as translation).
pub fn model_matrix(e: &RefEntity) -> [f32; 16] {
    let [a, b, c] = e.axis;
    let o = e.origin;
    [a.0[0], a.0[1], a.0[2], 0.0, b.0[0], b.0[1], b.0[2], 0.0, c.0[0], c.0[1], c.0[2], 0.0, o.0[0], o.0[1], o.0[2], 1.0]
}

/// The entity of `prev` that `cur` was last frame: same key, nearest
/// origin within [`MATCH_DISTANCE`].
pub fn match_previous(cur: &MotionEntity, prev: &[MotionEntity]) -> Option<usize> {
    let d2 = |p: &MotionEntity| (0..3).map(|i| (p.origin[i] - cur.origin[i]).powi(2)).sum::<f32>();
    prev.iter()
        .enumerate()
        .filter(|(_, p)| p.key == cur.key && d2(p) <= MATCH_DISTANCE * MATCH_DISTANCE)
        .min_by(|a, b| d2(a.1).total_cmp(&d2(b.1)))
        .map(|(i, _)| i)
}

fn mul(a: &[f64; 16], b: &[f32; 16]) -> [f32; 16] {
    std::array::from_fn(|i| {
        let (col, row) = (i / 4, i % 4);
        (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k] as f64).sum::<f64>() as f32
    })
}

/// Per entity: this frame's and last frame's clip matrices.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct MotionPair {
    pub cur: [f32; 16],
    pub prev: [f32; 16],
}

/// The pairs of `entities`, seen by `view` now (rasterized with `jitter`,
/// NDC, as the scene was) and by `prev_view_proj` (with the matched
/// entities of `prev`) last frame, unjittered.
pub fn pairs(entities: &[MotionEntity], view_proj: &[f64; 16], jitter: [f32; 2], prev: &[MotionEntity], prev_view_proj: &[f64; 16]) -> Vec<MotionPair> {
    entities
        .iter()
        .map(|e| {
            let last = match_previous(e, prev).map_or(&e.model, |i| &prev[i].model);
            MotionPair { cur: crate::post::taa::jitter_projection(&mul(view_proj, &e.model), jitter), prev: mul(prev_view_proj, last) }
        })
        .collect()
}

/// Last frame's main view, for the next.
struct Previous {
    view_proj: [f64; 16],
    entities: Vec<MotionEntity>,
    frame: u64,
}

/// The pass and its targets.
pub struct MotionPass {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    target: Option<((u32, u32), wgpu::TextureView, wgpu::TextureView)>,
    prev: Option<Previous>,
}

impl MotionPass {
    pub fn new(device: &wgpu::Device) -> MotionPass {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("q3 motion"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/motion.wgsl").into()) });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("q3 motion"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("q3 motion"), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let vertex = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<crate::pipelines::StageVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 }],
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("q3 motion"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[Some(vertex)] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: MOTION_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        MotionPass { bgl, pipeline, target: None, prev: None }
    }

    /// Forgets last frame (map change, `vid_restart`).
    pub fn reset(&mut self) {
        self.prev = None;
    }

    fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.target.as_ref().is_some_and(|t| t.0 == size) {
            return;
        }
        let tex = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        self.target = Some((size, tex("q3 motion", MOTION_FORMAT), tex("q3 motion depth", wgpu::TextureFormat::Depth32Float)));
    }

    /// Draws the motion of `rec`'s batches in `view` (the main world view,
    /// unjittered) over `viewport` of a `size` scene; `None` if there is
    /// nothing to draw or no last frame to move from.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        rec: &MotionRecording,
        view: &TaaView,
        viewport: [u32; 4],
        size: (u32, u32),
        vertices: &wgpu::Buffer,
        indices: &wgpu::Buffer,
    ) -> Option<&wgpu::TextureView> {
        let prev = self.prev.replace(Previous { view_proj: view.view_proj, entities: rec.entities.clone(), frame: view.frame });
        let prev = prev.filter(|p| p.frame + 1 == view.frame)?;
        if rec.batches.is_empty() {
            return None;
        }
        use wgpu::util::DeviceExt;
        let pairs = pairs(&rec.entities, &view.view_proj, rec.jitter, &prev.entities, &prev.view_proj);
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("q3 motion"), contents: bytemuck::cast_slice(&pairs), usage: wgpu::BufferUsages::STORAGE });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("q3 motion"),
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }],
        });
        self.resize(device, size);
        let (_, color, depth) = self.target.as_ref()?;
        let [x, y, w, h] = viewport;
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("q3 motion"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(x, y, w, h);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            for b in &rec.batches {
                pass.draw_indexed(b.first_index..b.first_index + b.index_count, b.base_vertex, b.entity..b.entity + 1);
            }
        }
        Some(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ent(key: i32, origin: [f32; 3]) -> MotionEntity {
        let mut model = crate::frame::IDENTITY;
        model[12..15].copy_from_slice(&origin);
        MotionEntity { key: [0, key, 0, 0], origin, model }
    }

    /// Same kind, nearest, within reach.
    #[test]
    fn matching() {
        let prev = [ent(1, [0.0; 3]), ent(1, [100.0, 0.0, 0.0]), ent(2, [10.0, 0.0, 0.0])];
        assert_eq!(match_previous(&ent(1, [90.0, 0.0, 0.0]), &prev), Some(1));
        assert_eq!(match_previous(&ent(1, [20.0, 0.0, 0.0]), &prev), Some(0));
        assert_eq!(match_previous(&ent(2, [0.0; 3]), &prev), Some(2));
        assert_eq!(match_previous(&ent(1, [500.0, 0.0, 0.0]), &prev), None);
        assert_eq!(match_previous(&ent(3, [0.0; 3]), &prev), None);
    }

    /// A model that moved: its last-frame matrix is its match's; a new one
    /// keeps its own (no motion of its own).
    #[test]
    fn pairs_use_the_match() {
        let id: [f64; 16] = crate::frame::IDENTITY.map(f64::from);
        let now = [ent(1, [10.0, 0.0, 0.0]), ent(5, [0.0, 3.0, 0.0])];
        let prev = [ent(1, [0.0; 3])];
        let p = pairs(&now, &id, [0.0; 2], &prev, &id);
        assert_eq!(p[0].cur[12], 10.0);
        assert_eq!(p[0].prev[12], 0.0);
        assert_eq!(p[1].prev, p[1].cur);
    }

    /// `R_RotateForEntity`'s layout: axes as columns, origin last.
    #[test]
    fn model_matrix_layout() {
        use q3_shared::math::Vec3;
        let e = RefEntity { axis: [Vec3([0.0, 1.0, 0.0]), Vec3([-1.0, 0.0, 0.0]), Vec3([0.0, 0.0, 1.0])], origin: Vec3([5.0, 6.0, 7.0]), ..Default::default() };
        let m = model_matrix(&e);
        // the entity's x axis goes to world y
        assert_eq!(&m[0..4], &[0.0, 1.0, 0.0, 0.0]);
        assert_eq!(&m[12..16], &[5.0, 6.0, 7.0, 1.0]);
    }
}
