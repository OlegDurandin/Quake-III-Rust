//! Global illumination of the dynamic lights (stage 3, step 7): one
//! bounce of the light of rockets, plasma, explosions and muzzle flashes
//! off the walls around them, so a rocket going down a corridor lights the
//! far wall and the ceiling with what the near wall reflects.
//!
//! The static light's bounces are baked into the lightmaps and the light
//! grid when the map is loaded (`r_lightBounce`,
//! `q3_renderer::light_bounce`; retail q3map has no radiosity), and
//! tracing them here again would count them twice. The dynamic lights
//! have none in retail (they light the surfaces in their radius
//! directly). This adds their first bounce.
//!
//! # The pass
//!
//! A [`ViewStage`] over the main view, added to the scene before bloom and
//! TAA, like [`crate::fog`]. Per pixel near a light, one cosine-weighted
//! ray from the surface (rebuilt from the depth); where it hits a wall,
//! the light the dynamic lights put there (linear falloff to the radius,
//! Lambert, a shadow ray to each) times [`ALBEDO`] comes back along it,
//! and [`RECEIVER`] of it is reflected to the eye. The rays are traced at
//! half resolution, each half-resolution texel for one of the four pixels
//! of its 2x2 block in turn, a different ray each frame; a second pass
//! adds them to the scene at full resolution from the texels at about the
//! same depth, and TAA averages the frames (as [`crate::gloss`]).
//!
//! # Two ways to trace
//!
//! With `EXPERIMENTAL_RAY_QUERY` (asked for by [`FEATURES`]; Apple M-series
//! and recent desktop GPUs have it under wgpu 30), the rays are ray queries
//! against an acceleration structure of the world's opaque surfaces
//! ([`world_mesh`], built once a map): walls off screen and behind the
//! camera reflect light too, and the lights cast shadows. Without it the
//! rays are marched through the depth buffer (only what is on screen
//! reflects, no shadows). `r_gi 1` picks ray queries where the device has
//! them, `2` forces the march; `r_giStrength` scales the bounce (default
//! 1). Doors, platforms and models are not in the acceleration structure:
//! they neither block nor reflect the traced light.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use q3_renderer::{SurfaceData, TrRenderer, sort};
use q3_renderer_wgpu::view_stage::{ViewFrame, ViewStage};
use q3_shared::surfaceflags::{SURF_NODRAW, SURF_SKY};
use wgpu::util::DeviceExt;

use crate::fog::invert;

/// Device features the ray-traced path uses (if the adapter has them).
pub const FEATURES: wgpu::Features = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
/// The lights the pass takes (the first ones of the view).
pub const MAX_LIGHTS: usize = 32;
/// How far a bounce ray goes, in world units.
pub const REACH: f32 = 512.0;
/// The reflectance of the surfaces a ray hits.
pub const ALBEDO: f32 = 0.5;
/// The reflectance of the surface the bounce lands on (the pass has no
/// albedo: a typical wall's).
pub const RECEIVER: f32 = 0.3;

/// How to trace (`r_gi`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiMode {
    Off,
    /// Ray queries where the device has them, else the march.
    Auto,
    /// The march through the depth buffer.
    ScreenSpace,
}

impl GiMode {
    pub fn from_cvar(v: i32) -> GiMode {
        match v {
            0 => GiMode::Off,
            2 => GiMode::ScreenSpace,
            _ => GiMode::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GiSettings {
    pub mode: GiMode,
    pub strength: f32,
}

impl Default for GiSettings {
    fn default() -> Self {
        GiSettings { mode: GiMode::Auto, strength: 1.0 }
    }
}

/// The world's opaque triangles.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct WorldMesh {
    /// The map (`world.name`).
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

/// The opaque, drawn surfaces of the world model (`bmodels[0]`: not doors
/// or platforms), as triangles: planar faces by their indexes, curves as
/// their tessellated grids, misc_models as their triangles. Sky, nodraw
/// and translucent shaders are left out. `None` without a world.
pub fn world_mesh(tr: &TrRenderer) -> Option<WorldMesh> {
    let w = tr.tr.world.as_ref()?;
    let range = w.bmodels.first().map(|b| b.first_surface..b.first_surface + b.num_surfaces).unwrap_or(0..w.surfaces.len());
    let mut m = WorldMesh { name: w.name.clone(), ..Default::default() };
    for surf in w.surfaces.get(range)? {
        let Some(shader) = tr.tr.shaders.get(surf.shader) else { continue };
        if shader.is_sky || shader.sort > sort::SS_OPAQUE || shader.surface_flags & (SURF_SKY | SURF_NODRAW) != 0 {
            continue;
        }
        let base = m.positions.len() as u32;
        match &surf.data {
            SurfaceData::Face(f) => {
                m.positions.extend(f.points.iter().map(|p| [p[0], p[1], p[2]]));
                push_indices(&mut m.indices, base, f.indices.iter().copied(), f.points.len());
            }
            SurfaceData::Triangles(t) => {
                m.positions.extend(t.verts.iter().map(|v| [v.xyz[0], v.xyz[1], v.xyz[2]]));
                push_indices(&mut m.indices, base, t.indexes.iter().copied(), t.verts.len());
            }
            SurfaceData::Grid(g) => {
                if g.width < 2 || g.height < 2 || g.verts.len() < g.width * g.height {
                    continue;
                }
                m.positions.extend(g.verts[..g.width * g.height].iter().map(|v| [v.xyz[0], v.xyz[1], v.xyz[2]]));
                m.indices.extend(grid_indices(g.width, g.height).into_iter().map(|i| base + i));
            }
            _ => {}
        }
    }
    Some(m)
}

/// Whole triangles of `indices` that are inside a surface of `count`
/// vertices, offset by `base`.
fn push_indices(out: &mut Vec<u32>, base: u32, indices: impl Iterator<Item = i32>, count: usize) {
    let tri: Vec<i32> = indices.collect();
    for t in tri.as_chunks::<3>().0 {
        if t.iter().all(|&i| i >= 0 && (i as usize) < count) {
            out.extend(t.iter().map(|&i| base + i as u32));
        }
    }
}

/// Two triangles for each cell of a `width` x `height` row-major grid.
pub fn grid_indices(width: usize, height: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity((width - 1) * (height - 1) * 6);
    for y in 0..height - 1 {
        for x in 0..width - 1 {
            let i = (y * width + x) as u32;
            let (r, d) = (i + 1, i + width as u32);
            out.extend([i, d, r, r, d, d + 1]);
        }
    }
    out
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GiUniforms {
    inv_view_proj: [f32; 16],
    view_proj: [f32; 16],
    eye: [f32; 4],
    vp: [f32; 4],
    params: [f32; 4],
    lights: [[f32; 4]; 2 * MAX_LIGHTS],
}

/// The world's acceleration structure and the buffers it was built from.
struct Accel {
    name: String,
    positions: wgpu::Buffer,
    indices: wgpu::Buffer,
    tlas: wgpu::Tlas,
}

/// The half-resolution bounce (rgb) and depth (a).
pub const TRACE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The passes of one tracing method: the trace at half resolution and
/// the full-resolution apply.
struct Pass {
    bgl: wgpu::BindGroupLayout,
    trace: wgpu::RenderPipeline,
    apply_bgl: wgpu::BindGroupLayout,
    apply: wgpu::RenderPipeline,
}

/// The [`ViewStage`]; `world` is the mesh of the map loaded, set by the
/// back end when the map changes.
pub struct GiStage {
    settings: Rc<Cell<GiSettings>>,
    world: Rc<RefCell<Option<Rc<WorldMesh>>>>,
    rt: Option<Pass>,
    ss: Option<Pass>,
    accel: Option<Accel>,
    /// The half-resolution target and its size.
    target: Option<((u32, u32), wgpu::TextureView)>,
    frame: u32,
}

impl GiStage {
    pub fn new(settings: Rc<Cell<GiSettings>>, world: Rc<RefCell<Option<Rc<WorldMesh>>>>) -> GiStage {
        GiStage { settings, world, rt: None, ss: None, accel: None, target: None, frame: 0 }
    }

    fn pass(device: &wgpu::Device, rt: bool) -> Pass {
        let common = include_str!("shaders/gi_common.wgsl");
        // `enable` has to come first
        let source = if rt { format!("{}\n{common}", include_str!("shaders/gi_rt.wgsl")) } else { format!("{common}\n{}", include_str!("shaders/gi_ss.wgsl")) };
        let label = if rt { "next gi (ray query)" } else { "next gi (screen space)" };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let mut entries = vec![
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: fragment, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: fragment,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
        ];
        if rt {
            let storage = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None };
            entries.push(wgpu::BindGroupLayoutEntry { binding: 2, visibility: fragment, ty: wgpu::BindingType::AccelerationStructure { vertex_return: false }, count: None });
            entries.push(wgpu::BindGroupLayoutEntry { binding: 3, visibility: fragment, ty: storage, count: None });
            entries.push(wgpu::BindGroupLayoutEntry { binding: 4, visibility: fragment, ty: storage, count: None });
        }
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: &entries });
        let apply_entries = [
            entries[0],
            entries[1],
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: fragment,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
        ];
        let apply_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("next gi apply"), entries: &apply_entries });
        let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let make = |bgl: &wgpu::BindGroupLayout, entry: &str, target: wgpu::ColorTargetState| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(bgl)], immediate_size: 0 });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(entry), compilation_options: Default::default(), targets: &[Some(target)] }),
                multiview_mask: None,
                cache: None,
            })
        };
        let trace = make(&bgl, "fs_trace", wgpu::ColorTargetState { format: TRACE_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL });
        let apply = make(
            &apply_bgl,
            "fs_apply",
            wgpu::ColorTargetState { format: q3_renderer_wgpu::post::SCENE_FORMAT, blend: Some(wgpu::BlendState { color: add, alpha: add }), write_mask: wgpu::ColorWrites::COLOR },
        );
        Pass { bgl, trace, apply_bgl, apply }
    }

    /// Builds the acceleration structure of `mesh` into `encoder`.
    fn build(device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, mesh: &WorldMesh) -> Accel {
        let usage = wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::STORAGE;
        let positions = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("next gi positions"), contents: bytemuck::cast_slice(&mesh.positions), usage });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("next gi indices"), contents: bytemuck::cast_slice(&mesh.indices), usage });
        let size = wgpu::BlasTriangleGeometrySizeDescriptor {
            vertex_format: wgpu::VertexFormat::Float32x3,
            vertex_count: mesh.positions.len() as u32,
            index_format: Some(wgpu::IndexFormat::Uint32),
            index_count: Some(mesh.indices.len() as u32),
            flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
        };
        let blas = device.create_blas(
            &wgpu::CreateBlasDescriptor { label: Some("next gi world"), flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE, update_mode: wgpu::AccelerationStructureUpdateMode::Build },
            wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![size.clone()] },
        );
        let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("next gi world"),
            max_instances: 1,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        });
        let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        if let Some(slot) = tlas.get_mut_single(0) {
            *slot = Some(wgpu::TlasInstance::new(&blas, identity, 0, 0xff));
        }
        let geometry = wgpu::BlasTriangleGeometry {
            size: &size,
            vertex_buffer: &positions,
            first_vertex: 0,
            vertex_stride: 12,
            index_buffer: Some(&indices),
            first_index: Some(0),
            transform_buffer: None,
            transform_buffer_offset: None,
        };
        let entry = wgpu::BlasBuildEntry { blas: &blas, geometry: wgpu::BlasGeometries::TriangleGeometries(vec![geometry]) };
        encoder.build_acceleration_structures(std::iter::once(&entry), std::iter::once(&tlas));
        Accel { name: mesh.name.clone(), positions, indices, tlas }
    }
}

fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| {
        let (col, row) = (i / 4, i % 4);
        (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum()
    })
}

impl ViewStage for GiStage {
    fn apply(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, f: &ViewFrame) {
        let s = self.settings.get();
        if s.mode == GiMode::Off || s.strength <= 0.0 || f.lights.is_empty() {
            return;
        }
        // the ray-traced path needs the device feature and a world
        let mesh = self.world.borrow().clone().filter(|m| !m.indices.is_empty());
        let rt = s.mode == GiMode::Auto && device.features().contains(FEATURES) && mesh.is_some();
        if rt && let Some(mesh) = &mesh
            && self.accel.as_ref().is_none_or(|a| a.name != mesh.name)
        {
            self.accel = Some(Self::build(device, encoder, mesh));
        }
        let vp = mul(&f.projection.map(f64::from), &f.view.map(f64::from));
        let Some(inv) = invert(&vp) else { return };
        let Some(inv_view) = invert(&f.view.map(f64::from)) else { return };
        self.frame = (self.frame + 1) % 64;
        let mut u = GiUniforms {
            inv_view_proj: inv.map(|v| v as f32),
            view_proj: vp.map(|v| v as f32),
            eye: [inv_view[12] as f32, inv_view[13] as f32, inv_view[14] as f32, self.frame as f32],
            vp: f.viewport.map(|v| v as f32),
            params: [f.lights.len().min(MAX_LIGHTS) as f32, s.strength, REACH, 0.0],
            lights: [[0.0; 4]; 2 * MAX_LIGHTS],
        };
        for (i, l) in f.lights.iter().take(MAX_LIGHTS).enumerate() {
            u.lights[2 * i] = [l.origin[0], l.origin[1], l.origin[2], l.radius.max(0.0)];
            u.lights[2 * i + 1] = [l.color[0], l.color[1], l.color[2], 0.0];
        }
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("next gi"), contents: bytemuck::bytes_of(&u), usage: wgpu::BufferUsages::UNIFORM });
        let pass = if rt { self.rt.get_or_insert_with(|| Self::pass(device, true)) } else { self.ss.get_or_insert_with(|| Self::pass(device, false)) };
        let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(f.depth) }];
        if rt {
            let Some(a) = &self.accel else { return };
            entries.push(wgpu::BindGroupEntry { binding: 2, resource: a.tlas.as_binding() });
            entries.push(wgpu::BindGroupEntry { binding: 3, resource: a.positions.as_entire_binding() });
            entries.push(wgpu::BindGroupEntry { binding: 4, resource: a.indices.as_entire_binding() });
        }
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("next gi"), layout: &pass.bgl, entries: &entries });
        let [x, y, w, h] = f.viewport;
        let half = (w.div_ceil(2).max(1), h.div_ceil(2).max(1));
        if self.target.as_ref().is_none_or(|(size, _)| *size != half) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("next gi"),
                size: wgpu::Extent3d { width: half.0, height: half.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TRACE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.target = Some((half, tex.create_view(&Default::default())));
        }
        let Some((_, target)) = &self.target else { return };
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("next gi trace"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: target, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default()
            });
            rp.set_pipeline(&pass.trace);
            rp.set_bind_group(0, &bg, &[]);
            rp.draw(0..3, 0..1);
        }
        let apply_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next gi apply"),
            layout: &pass.apply_bgl,
            entries: &[entries[0].clone(), entries[1].clone(), wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(target) }],
        });
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("next gi apply"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: f.scene, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })],
            ..Default::default()
        });
        rp.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        rp.set_scissor_rect(x, y, w, h);
        rp.set_pipeline(&pass.apply);
        rp.set_bind_group(0, &apply_bg, &[]);
        rp.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_cells() {
        let i = grid_indices(3, 2);
        assert_eq!(i, vec![0, 3, 1, 1, 3, 4, 1, 4, 2, 2, 4, 5]);
    }

    #[test]
    fn bad_indexes_are_dropped() {
        let mut out = Vec::new();
        push_indices(&mut out, 10, [0, 1, 2, 0, 2, 9, 1].into_iter(), 3);
        assert_eq!(out, vec![10, 11, 12]);
    }

    #[test]
    fn shader_constants_match() {
        let s = include_str!("shaders/gi_common.wgsl");
        assert!(s.contains(&format!("const ALBEDO: f32 = {ALBEDO:?};")));
        assert!(s.contains(&format!("const RECEIVER: f32 = {RECEIVER:?};")));
        assert!(s.contains(&format!("const MAX_LIGHTS: u32 = {MAX_LIGHTS}u;")));
    }

    #[test]
    fn modes() {
        assert_eq!(GiMode::from_cvar(0), GiMode::Off);
        assert_eq!(GiMode::from_cvar(1), GiMode::Auto);
        assert_eq!(GiMode::from_cvar(2), GiMode::ScreenSpace);
    }

    /// Both shader variants parse and validate (naga, no device).
    #[test]
    fn shaders_validate() {
        let common = include_str!("shaders/gi_common.wgsl");
        for (src, label) in [(format!("{}\n{common}", include_str!("shaders/gi_rt.wgsl")), "rt"), (format!("{common}\n{}", include_str!("shaders/gi_ss.wgsl")), "ss")] {
            let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(&src)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        }
    }
}
