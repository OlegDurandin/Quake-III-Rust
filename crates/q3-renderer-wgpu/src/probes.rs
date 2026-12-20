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

use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use q3_renderer::probes::ProbeSet;
use wgpu::util::DeviceExt;

use crate::post::SCENE_FORMAT;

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
}

impl ProbeMaps {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, set: Rc<ProbeSet>) -> ProbeMaps {
        let layers = (set.probes.len() * 6).max(6) as u32;
        let cubes = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("q3 probes"),
            size: wgpu::Extent3d { width: set.size.max(1), height: set.size.max(1), depth_or_array_layers: layers },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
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
        ProbeMaps { captured: vec![false; left], left, set, cubes, cube_view, data, cells }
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
