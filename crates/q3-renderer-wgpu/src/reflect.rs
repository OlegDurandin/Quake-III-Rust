//! The reflective surfaces of a view, for the screen-space reflections
//! (our extension, `r_ssr`; the pass is [`crate::post`]'s `ssr`).
//!
//! Quake III has no material data beyond its shader scripts. The surfaces
//! its artists made shiny are the ones with a `tcGen environment` stage
//! (chrome trim, polished metal walls and floors: a fake reflection of a
//! fixed environment texture), and those under `surfaceparm metalsteps`
//! (metal floors, flagged for the footstep sound). Both reflect: the
//! first [`ENV_REFLECT`] at normal incidence, the second [`METAL_REFLECT`].
//!
//! Stage 0 of such a shader, when it is opaque and the shader sorts as
//! opaque, is recorded as a [`ReflectDraw`] over the batch's vertexes
//! (`WgpuTessSink::reflector`). When the world view ends, the back end
//! draws them into an `R8Unorm` mask with [`ReflectMask::encode`]: each
//! writes its reflectance where it is the visible surface. The depth test
//! is done in the shader against the view's depth texture, so the mask
//! needs no depth attachment of its own (and multisampling needs only the
//! depth resolve the other passes already use). Portal views record none.

use std::collections::HashMap;

use q3_renderer::{TexCoordGen, TrRenderer, sort};
use q3_shared::surfaceflags::SURF_METALSTEPS;

use crate::WgpuTessSink;
use crate::frame::Frame;
use crate::pipelines::{PipelineCache, StageVertex};

/// Reflectance at normal incidence of a `tcGen environment` shader.
pub const ENV_REFLECT: f32 = 0.25;
/// Reflectance at normal incidence of a `surfaceparm metalsteps` one.
pub const METAL_REFLECT: f32 = 0.15;
/// Reflectance at normal incidence of a shader whose texture's material
/// map is mostly metal ([`q3_renderer::Image::metallic`] at least a
/// half), when asked for ([`crate::WgpuBackend::set_metal_reflectors`]).
pub const MATERIAL_REFLECT: f32 = 0.2;

/// Whether the shader's first textured stage (not the lightmap or an
/// environment map) has a mostly metal material map.
fn metal_material(tr: &TrRenderer, shader: usize) -> bool {
    let sh = &tr.tr.shaders[shader];
    let stage = sh.stages.iter().map(|s| &s.bundle[0]).find(|b| !b.is_lightmap && b.tc_gen != TexCoordGen::EnvironmentMapped);
    stage.and_then(|b| b.image[0]).and_then(|i| tr.tr.images.get(i)).is_some_and(|img| img.metallic >= 0.5)
}

/// The format of the mask.
pub const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// A recorded reflector: stage 0 of a batch, under its view state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReflectDraw {
    /// Slot of [`Frame::uniforms`].
    pub uniform: u32,
    /// Index of [`Frame::viewports`].
    pub viewport: u32,
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    /// The reflectance in 1/255.
    pub level: u8,
}

/// The reflectance at normal incidence of the surfaces of shader number
/// `shader`, 0 for none. See the module docs.
pub fn reflectance(tr: &TrRenderer, shader: usize) -> f32 {
    let sh = &tr.tr.shaders[shader];
    if sh.sort > sort::SS_OPAQUE {
        0.0
    } else if sh.stages.iter().any(|s| s.bundle.iter().any(|b| b.tc_gen == TexCoordGen::EnvironmentMapped)) {
        ENV_REFLECT
    } else if sh.surface_flags & SURF_METALSTEPS != 0 {
        METAL_REFLECT
    } else {
        0.0
    }
}

impl WgpuTessSink {
    /// Records stage 0 of the batch (vertexes at `base`, `indices`, drawn
    /// under `state_bits`) as a reflector if `r_ssr` is on and its shader
    /// reflects. See the module docs.
    pub(crate) fn reflector(&mut self, tr: &TrRenderer, frame: &mut Frame, base: i32, indices: (u32, u32), state_bits: u32) {
        if !frame.ssr || indices.1 == 0 || tr.back_end.view_parms.is_portal || !crate::stage::opaque_stage(state_bits) {
            return;
        }
        let mut r = reflectance(tr, tr.tess.shader);
        if r <= 0.0 && frame.metal_reflect && tr.tr.shaders[tr.tess.shader].sort <= sort::SS_OPAQUE && metal_material(tr, tr.tess.shader) {
            r = MATERIAL_REFLECT;
        }
        if r <= 0.0 {
            return;
        }
        let (uniform, viewport) = (frame.uniform_slot(), frame.viewport_slot());
        let level = (r * 255.0).round() as u8;
        frame.reflect.push(ReflectDraw { uniform, viewport, first_index: indices.0, index_count: indices.1, base_vertex: base, level });
    }
}

/// A [`ReflectDraw`] with its viewport resolved by the back end: the
/// pixel rectangle (`[x, y, w, h]`, top left origin) and depth range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskDraw {
    pub draw: ReflectDraw,
    pub rect: [u32; 4],
    pub depth: (f32, f32),
}

/// The pipelines drawing the mask.
pub struct ReflectMask {
    module: wgpu::ShaderModule,
    depth_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipelines: HashMap<u8, wgpu::RenderPipeline>,
}

impl ReflectMask {
    pub fn new(device: &wgpu::Device, pipelines: &PipelineCache) -> ReflectMask {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("q3 reflect mask"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/reflect_mask.wgsl").into()),
        });
        let depth_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("q3 reflect mask depth"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("q3 reflect mask"),
            bind_group_layouts: &[Some(pipelines.view_bind_group_layout()), Some(&depth_layout)],
            immediate_size: 0,
        });
        ReflectMask { module, depth_layout, layout, pipelines: HashMap::new() }
    }

    /// The pipeline writing reflectance `level` (1/255): the brightest
    /// wins where reflectors overlap.
    fn pipeline(&mut self, device: &wgpu::Device, level: u8) -> &wgpu::RenderPipeline {
        let (module, layout) = (&self.module, &self.layout);
        self.pipelines.entry(level).or_insert_with(|| {
            let constants = [("LEVEL", level as f64 / 255.0)];
            let max = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Max };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("q3 reflect mask"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_mask"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[Some(StageVertex::LAYOUT)],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_mask"),
                    compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: MASK_FORMAT,
                        blend: Some(wgpu::BlendState { color: max, alpha: max }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// Clears `mask` and draws `draws` into it, each where its depth
    /// matches `depth` (the view's single-sampled depth).
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        mask: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        draws: &[MaskDraw],
        uniform_group: &wgpu::BindGroup,
        uniform_stride: u64,
        vertices: &wgpu::Buffer,
        indices: &wgpu::Buffer,
    ) {
        for d in draws {
            self.pipeline(device, d.draw.level);
        }
        let depth_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("q3 reflect mask depth"),
            layout: &self.depth_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) }],
        });
        let mut p = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("q3 reflect mask"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: mask,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        p.set_vertex_buffer(0, vertices.slice(..));
        p.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        p.set_bind_group(1, &depth_group, &[]);
        let (mut cur_level, mut cur_uniform, mut cur_rect) = (None, None, None);
        for d in draws {
            if cur_level != Some(d.draw.level) {
                cur_level = Some(d.draw.level);
                p.set_pipeline(&self.pipelines[&d.draw.level]);
            }
            if cur_uniform != Some(d.draw.uniform) {
                cur_uniform = Some(d.draw.uniform);
                p.set_bind_group(0, uniform_group, &[(d.draw.uniform as u64 * uniform_stride) as u32]);
            }
            if cur_rect != Some((d.rect, d.depth)) {
                cur_rect = Some((d.rect, d.depth));
                let [x, y, w, h] = d.rect;
                p.set_viewport(x as f32, y as f32, w as f32, h as f32, d.depth.0, d.depth.1);
                p.set_scissor_rect(x, y, w, h);
            }
            p.draw_indexed(d.draw.first_index..d.draw.first_index + d.draw.index_count, d.draw.base_vertex, 0..1);
        }
    }
}
