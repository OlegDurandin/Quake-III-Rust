//! The reflection probes on the GPU (our extension, asked for through
//! [`crate::WgpuBackend::set_probe_face_size`]; the probes are placed and
//! their faces rendered by the front end, `q3_renderer::probes`).
//!
//! Each probe face is a world view of its own; when it ends, the back end
//! copies its pixels from the scene into a layer of a cube map array
//! ([`ProbeMaps::capture`]). Once every face is in, the screen-space
//! reflections take what their rays miss from the probe of the reflecting
//! point's cell, along the ray corrected for the probe's box
//! (`probe_env` in ssr.wgsl).
//!
//! The lit shader's static pass reflects them too (`env_light` in
//! env.wgsl, [`crate::pipelines::LitKey::env`]): once every face is in,
//! each mip level of the cube maps is made a blur of the level above
//! (probe_mips.wgsl, nine taps around each texel's direction, so the faces'
//! edges blend), and a surface samples the level of its roughness.

use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use q3_renderer::probes::ProbeSet;
use wgpu::util::DeviceExt;

use crate::post::SCENE_FORMAT;

/// WGSL of the mip levels' blur.
const PROBE_MIPS_WGSL: &str = include_str!("shaders/probe_mips.wgsl");

/// The smallest mip level's side.
const MIN_MIP: u32 = 4;

/// The mip levels of faces of side `size`: down to [`MIN_MIP`].
pub fn mip_levels(size: u32) -> u32 {
    let mut n = 1;
    while size >> n >= MIN_MIP {
        n += 1;
    }
    n
}

/// `MipUniforms` of probe_mips.wgsl, one per face drawn (256 bytes apart
/// for the dynamic offset).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MipUniforms {
    face: f32,
    cube: f32,
    size: f32,
    spread: f32,
}

/// The distance between the dynamic offsets of [`MipUniforms`].
const MIP_STRIDE: u64 = 256;

/// `EnvUniforms` of env.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct EnvUniforms {
    grid: [f32; 4],
    dims: [f32; 4],
}

/// A probe as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GpuProbe {
    pub origin: [f32; 4],
    pub mins: [f32; 4],
    pub maxs: [f32; 4],
}

/// A map's probe cube maps and lookup data.
pub struct ProbeMaps {
    pub set: Rc<ProbeSet>,
    pub cubes: wgpu::Texture,
    /// `cubes` as a cube map array.
    pub cube_view: wgpu::TextureView,
    /// The probes ([`GpuProbe`]).
    pub data: wgpu::Buffer,
    /// The cell grid's probe numbers (`R8Uint`, 3D).
    pub cells: wgpu::TextureView,
    captured: Vec<bool>,
    left: usize,
    /// The mip levels are made, and group 3 of the static pass with
    /// reflections (env.wgsl), once every face is in.
    env: Option<wgpu::BindGroup>,
}

impl ProbeMaps {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, set: Rc<ProbeSet>) -> ProbeMaps {
        let layers = (set.probes.len() * 6).max(6) as u32;
        let cubes = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("q3 probes"),
            size: wgpu::Extent3d { width: set.size.max(1), height: set.size.max(1), depth_or_array_layers: layers },
            mip_level_count: mip_levels(set.size.max(1)),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let cube_view = cubes.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::CubeArray), ..Default::default() });
        let mut probes: Vec<GpuProbe> = set
            .probes
            .iter()
            .map(|p| GpuProbe { origin: [p.origin[0], p.origin[1], p.origin[2], 0.0], mins: [p.mins[0], p.mins[1], p.mins[2], 0.0], maxs: [p.maxs[0], p.maxs[1], p.maxs[2], 0.0] })
            .collect();
        if probes.is_empty() {
            probes.push(GpuProbe::zeroed());
        }
        let data = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("q3 probes"), contents: bytemuck::cast_slice(&probes), usage: wgpu::BufferUsages::STORAGE });
        let cells = cell_texture(device, queue, set.dims, &set.cells);
        let left = set.probes.len() * 6;
        ProbeMaps { captured: vec![false; left], left, set, cubes, cube_view, data, cells, env: None }
    }

    /// Copies face `layer` (`probe * 6 + face`) from `scene` at `rect`
    /// (x, y, w, h in pixels; the face's size).
    pub fn capture(&mut self, encoder: &mut wgpu::CommandEncoder, scene: &wgpu::Texture, rect: [u32; 4], layer: usize) {
        let size = self.set.size;
        if layer >= self.captured.len() || rect[2] < size || rect[3] < size {
            return;
        }
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo { texture: scene, mip_level: 0, origin: wgpu::Origin3d { x: rect[0], y: rect[1], z: 0 }, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyTextureInfo { texture: &self.cubes, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: 0, z: layer as u32 }, aspect: wgpu::TextureAspect::All },
            wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        );
        if !self.captured[layer] {
            self.captured[layer] = true;
            self.left -= 1;
            // a face changed under made mip levels: made again
            self.env = None;
        }
    }

    /// Group 3 of the static pass with reflections (`layout`, the
    /// pipelines' [`env_bind_group_layout`](crate::pipelines::PipelineCache::env_bind_group_layout)),
    /// making the cube maps' mip levels first if they are not yet; none
    /// until every face is in.
    pub fn env_group(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, layout: &wgpu::BindGroupLayout) -> Option<&wgpu::BindGroup> {
        if !self.ready() {
            return None;
        }
        if self.env.is_none() {
            self.make_mips(device, encoder);
            let (grid, mut dims) = self.grid();
            dims[3] = self.cubes.mip_level_count() as f32;
            let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("q3 probe env"),
                contents: bytemuck::bytes_of(&EnvUniforms { grid, dims }),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("q3 probe env"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            });
            self.env = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("q3 probe env"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&self.cube_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: self.data.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.cells) },
                    wgpu::BindGroupEntry { binding: 4, resource: uniforms.as_entire_binding() },
                ],
            }));
        }
        self.env.as_ref()
    }

    /// Makes each mip level below the first a blur of the one above
    /// (probe_mips.wgsl), every face of every probe.
    fn make_mips(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) {
        let levels = self.cubes.mip_level_count();
        let layers = self.cubes.depth_or_array_layers();
        if levels < 2 {
            return;
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("q3 probe mips"), source: wgpu::ShaderSource::Wgsl(PROBE_MIPS_WGSL.into()) });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("q3 probe mips"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::CubeArray,
                        multisampled: false,
                    },
                ),
                entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<MipUniforms>() as u64),
                    },
                ),
            ],
        });
        let pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("q3 probe mips"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("q3 probe mips"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: SCENE_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("q3 probe mips"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // the uniforms of every face of every level below the first
        let mut uniforms = vec![0u8; ((levels - 1) * layers) as usize * MIP_STRIDE as usize];
        for level in 1..levels {
            let size = (self.set.size >> level).max(1);
            for layer in 0..layers {
                let u = MipUniforms { face: (layer % 6) as f32, cube: (layer / 6) as f32, size: size as f32, spread: 2.0 / size as f32 };
                let at = (((level - 1) * layers + layer) as u64 * MIP_STRIDE) as usize;
                uniforms[at..at + std::mem::size_of::<MipUniforms>()].copy_from_slice(bytemuck::bytes_of(&u));
            }
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("q3 probe mips"), contents: &uniforms, usage: wgpu::BufferUsages::UNIFORM });
        for level in 1..levels {
            let src = self.cubes.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::CubeArray),
                base_mip_level: level - 1,
                mip_level_count: Some(1),
                ..Default::default()
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("q3 probe mips"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &buffer,
                            offset: 0,
                            size: std::num::NonZeroU64::new(std::mem::size_of::<MipUniforms>() as u64),
                        }),
                    },
                ],
            });
            for layer in 0..layers {
                let dst = self.cubes.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    base_array_layer: layer,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("q3 probe mips"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dst,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[(((level - 1) * layers + layer) as u64 * MIP_STRIDE) as u32]);
                pass.draw(0..3, 0..1);
            }
        }
    }

    /// Whether every face is in.
    pub fn ready(&self) -> bool {
        self.left == 0 && !self.set.probes.is_empty()
    }

    /// The grid uniforms of ssr.wgsl: origin and cell size, then the
    /// cells along each axis.
    pub fn grid(&self) -> ([f32; 4], [f32; 4]) {
        let s = &self.set;
        ([s.grid_origin[0], s.grid_origin[1], s.grid_origin[2], s.cell], [s.dims[0] as f32, s.dims[1] as f32, s.dims[2] as f32, 1.0])
    }
}

/// An `R8Uint` 3D texture of `dims` holding `cells` (one if empty).
pub fn cell_texture(device: &wgpu::Device, queue: &wgpu::Queue, dims: [u32; 3], cells: &[u8]) -> wgpu::TextureView {
    let ok = dims.iter().all(|&d| d > 0) && cells.len() == (dims[0] * dims[1] * dims[2]) as usize;
    let (dims, cells) = if ok { (dims, cells) } else { ([1, 1, 1], &[0u8][..]) };
    // rows are padded to 256 bytes for the upload
    let row = dims[0] as usize;
    let padded = row.div_ceil(256) * 256;
    let mut bytes = vec![0u8; padded * (dims[1] * dims[2]) as usize];
    for (r, chunk) in cells.chunks(row).enumerate() {
        bytes[r * padded..r * padded + row].copy_from_slice(chunk);
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("q3 probe cells"),
        size: wgpu::Extent3d { width: dims[0], height: dims[1], depth_or_array_layers: dims[2] },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::R8Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: Some(dims[1]) },
        wgpu::Extent3d { width: dims[0], height: dims[1], depth_or_array_layers: dims[2] },
    );
    texture.create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mips_stop_at_the_smallest() {
        assert_eq!(mip_levels(128), 6);
        assert_eq!(mip_levels(4), 1);
        assert_eq!(mip_levels(1), 1);
        assert_eq!(128 >> (mip_levels(128) - 1), MIN_MIP);
    }
}
