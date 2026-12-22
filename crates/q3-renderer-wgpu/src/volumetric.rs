//! The world's sun map, for the volumetric light (our extension,
//! `r_volumetric`; the pass is [`crate::post`]'s `volumetric`).
//!
//! The sun shadow maps of [`crate::shadowmap`] hold only models: the
//! world's own sun shadows are baked into the lightmaps. Shafts of light
//! in the air need to know where the sun reaches anywhere in the view, so
//! the world gets a map of its own. It is static, so it is drawn once per
//! map, at the first world view with `r_volumetric` on ([`begin_view`]):
//!
//! - **Geometry** ([`SunMapGeometry::from_world`]): the surfaces of the
//!   world model (planar faces, patches as their tessellated grid,
//!   triangle soups) whose shader sorts as opaque and is neither sky nor
//!   `nodraw`. Glass, water and other translucent surfaces let the light
//!   through; alpha-tested ones (grates, fences, foliage) are drawn with
//!   their stage 0 texture and alpha test, so the light falls through
//!   their holes.
//! - **Projection**: orthographic along the map's sun (`q3map_sun`, as
//!   for the sun shadows: [`crate::shadowmap::find_sun`]), over the light
//!   space bounds of that geometry ([`light_matrix`]), into a
//!   [`SUN_MAP_SIZE`]² `Depth32Float` map. A map without `q3map_sun` gets
//!   none, and no volumetric light.
//!
//! The back end draws it with the sun shadows' caster pipelines
//! ([`SunMap::new`]) and keeps it until the map changes.

use q3_renderer::{ImageIndex, SurfaceData, TrRenderer, World, sort};
use q3_shared::math::Vec3;
use q3_shared::surfaceflags::{SURF_NODRAW, SURF_SKY};

use crate::frame::{Frame, IDENTITY, TexBinding};
use crate::pipelines::{AlphaTest, DRAW_UNIFORMS_SIZE, DrawUniforms, PipelineCache, StageVertex};

/// Texels on a side of the sun map.
pub const SUN_MAP_SIZE: u32 = 2048;

/// What the back end needs to draw a sun map.
#[derive(Debug, Clone, PartialEq)]
pub struct SunMapGeometry {
    pub vertices: Vec<StageVertex>,
    pub indices: Vec<u32>,
    /// Draws of `indices`: texture and alpha test of each run.
    pub draws: Vec<SunMapDraw>,
    /// World to the map's clip space ([`light_matrix`]), column-major.
    pub world_to_clip: [f32; 16],
    /// Unit vector towards the sun.
    pub direction: Vec3,
    /// `q3map_sun`'s light: the colour times the intensity, in lightmap
    /// byte units.
    pub light: Vec3,
}

/// One draw of a [`SunMapGeometry`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunMapDraw {
    pub tex: TexBinding,
    pub atest: AlphaTest,
    pub first_index: u32,
    pub index_count: u32,
}

/// The light's axes for a sun `direction` (unit, towards the sun): two
/// across it and the direction itself.
pub fn sun_axes(direction: Vec3) -> [Vec3; 3] {
    let z = direction;
    let helper = if z[2].abs() < 0.9 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(1.0, 0.0, 0.0) };
    let (x, _) = helper.cross(z).normalized();
    let y = z.cross(x);
    [x, y, z]
}

/// World to clip space of an orthographic map along `axes` covering the
/// light-space box `lo`..`hi` (coordinates along each axis): x and y to
/// -1..1, depth 0 at `hi[2]` (nearest the sun) to 1 at `lo[2]`.
/// Column-major.
pub fn light_matrix(axes: &[Vec3; 3], lo: [f32; 3], hi: [f32; 3]) -> [f32; 16] {
    let mut m = [0.0f32; 16];
    for row in 0..2 {
        let (c, h) = (0.5 * (lo[row] + hi[row]), (0.5 * (hi[row] - lo[row])).max(1.0));
        for col in 0..3 {
            m[col * 4 + row] = axes[row][col] / h;
        }
        m[12 + row] = -c / h;
    }
    let d = (hi[2] - lo[2]).max(1.0);
    for col in 0..3 {
        m[col * 4 + 2] = -axes[2][col] / d;
    }
    m[14] = hi[2] / d;
    m[15] = 1.0;
    m
}

impl SunMapGeometry {
    /// The sun map's geometry for the loaded world (see the module docs),
    /// `None` without a world, a sun or anything to draw.
    pub fn from_world(tr: &mut TrRenderer, frame: &Frame) -> Option<SunMapGeometry> {
        let (mut g, runs) = Self::collect(tr, tr.tr.world.as_deref()?)?;
        g.draws = runs
            .into_iter()
            .map(|(image, atest, first_index, index_count)| {
                // the texture only matters to an alpha test
                let tex = if atest != AlphaTest::None { crate::stage::bind_opt(tr, frame, image) } else { crate::stage::bind(tr, frame, tr.tr.white_image) };
                SunMapDraw { tex, atest, first_index, index_count }
            })
            .collect();
        Some(g)
    }

    /// The geometry, and the runs of indexes with their stage 0 image and
    /// alpha test.
    #[allow(clippy::type_complexity)]
    fn collect(tr: &TrRenderer, world: &World) -> Option<(SunMapGeometry, Vec<(Option<ImageIndex>, AlphaTest, u32, u32)>)> {
        let sun = crate::shadowmap::find_sun(tr, world)?;
        let mut runs: Vec<(Option<ImageIndex>, AlphaTest, u32, u32)> = Vec::new();
        let axes = sun_axes(sun.direction);
        let mut g = SunMapGeometry { vertices: Vec::new(), indices: Vec::new(), draws: Vec::new(), world_to_clip: IDENTITY, direction: sun.direction, light: sun.light };
        let range = world.bmodels.first().map_or(0..0, |b| b.first_surface..b.first_surface + b.num_surfaces);
        for s in &world.surfaces[range] {
            let Some(sh) = tr.tr.shaders.get(s.shader) else { continue };
            if sh.sort > sort::SS_OPAQUE || sh.surface_flags & (SURF_SKY | SURF_NODRAW) != 0 {
                continue;
            }
            let Some(stage) = sh.stages.first() else { continue };
            let atest = AlphaTest::from_state_bits(stage.state_bits);
            let image = stage.bundle[0].image[0];
            let base = g.vertices.len() as u32;
            let first = g.indices.len() as u32;
            let vert = |p: [f32; 3], st: [f32; 2]| StageVertex { position: p, tc0: st, tc1: [0.0; 2], color: [255; 4] };
            match &s.data {
                SurfaceData::Face(f) => {
                    g.vertices.extend(f.points.iter().map(|p| vert([p[0], p[1], p[2]], [p[3], p[4]])));
                    g.indices.extend(f.indices.iter().map(|&i| base + i as u32));
                }
                SurfaceData::Triangles(t) => {
                    g.vertices.extend(t.verts.iter().map(|v| vert(v.xyz.0, v.st)));
                    g.indices.extend(t.indexes.iter().map(|&i| base + i as u32));
                }
                SurfaceData::Grid(m) => {
                    g.vertices.extend(m.verts.iter().map(|v| vert(v.xyz.0, v.st)));
                    let w = m.width as u32;
                    for r in 0..m.height.saturating_sub(1) as u32 {
                        for c in 0..w.saturating_sub(1) {
                            let i = base + r * w + c;
                            g.indices.extend_from_slice(&[i, i + w, i + 1, i + 1, i + w, i + w + 1]);
                        }
                    }
                }
                _ => continue,
            }
            let count = g.indices.len() as u32 - first;
            if count == 0 {
                continue;
            }
            // one run for all the opaque surfaces in a row
            let image = if atest == AlphaTest::None { None } else { image };
            match runs.last_mut() {
                Some(r) if r.0 == image && r.1 == atest && r.2 + r.3 == first => r.3 += count,
                _ => runs.push((image, atest, first, count)),
            }
        }
        if runs.is_empty() {
            return None;
        }
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in &g.vertices {
            let p = Vec3(v.position);
            for (i, a) in axes.iter().enumerate() {
                let d = p.dot(*a);
                lo[i] = lo[i].min(d);
                hi[i] = hi[i].max(d);
            }
        }
        // a margin, so the outer walls aren't on the map's edge
        for i in 0..3 {
            lo[i] -= 16.0;
            hi[i] += 16.0;
        }
        g.world_to_clip = light_matrix(&axes, lo, hi);
        Some((g, runs))
    }
}

/// `RB_BeginDrawingView`'s hook (our extension): with `r_volumetric` on,
/// a world view of a map whose sun map isn't made yet asks the back end
/// to make it ([`Frame::sun_map_build`]).
pub fn begin_view(tr: &mut TrRenderer, frame: &mut Frame) {
    use q3_client::refapi::{RDF_HYPERSPACE, RDF_NOWORLDMODEL};
    if !frame.volumetric || tr.back_end.refdef.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) != 0 {
        return;
    }
    let Some(name) = tr.tr.world.as_deref().map(|w| w.name.clone()) else { return };
    if frame.sun_map_name.as_deref() == Some(name.as_str()) {
        return;
    }
    frame.sun_map_name = Some(name);
    frame.sun_map_build = Some(SunMapGeometry::from_world(tr, frame).map(Box::new));
}

/// A drawn sun map.
pub struct SunMap {
    pub view: wgpu::TextureView,
    pub world_to_clip: [f32; 16],
    pub direction: Vec3,
    pub light: Vec3,
}

impl SunMap {
    /// Draws the map of `g` with `encoder`; `groups[i]` is the texture
    /// bind group of `g.draws[i]`.
    pub fn new(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &mut PipelineCache,
        g: &SunMapGeometry,
        groups: &[wgpu::BindGroup],
    ) -> SunMap {
        use wgpu::util::DeviceExt;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("q3 sun map"),
            size: wgpu::Extent3d { width: SUN_MAP_SIZE, height: SUN_MAP_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::shadowmap::SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("q3 sun map vertexes"),
            contents: bytemuck::cast_slice(&g.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("q3 sun map indexes"),
            contents: bytemuck::cast_slice(&g.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let u = DrawUniforms { modelview: g.world_to_clip, projection: IDENTITY, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES };
        let ub = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("q3 sun map uniforms"),
            contents: bytemuck::bytes_of(&u),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let ug = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("q3 sun map uniforms"),
            layout: pipelines.view_bind_group_layout(),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ub, offset: 0, size: wgpu::BufferSize::new(DRAW_UNIFORMS_SIZE) }),
            }],
        });
        let draws: Vec<_> = g.draws.iter().map(|d| pipelines.caster(device, d.atest).clone()).collect();
        let mut p = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("q3 sun map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        p.set_vertex_buffer(0, vb.slice(..));
        p.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        p.set_bind_group(0, &ug, &[0]);
        for ((d, pipeline), group) in g.draws.iter().zip(&draws).zip(groups) {
            p.set_pipeline(pipeline);
            p.set_bind_group(1, group, &[]);
            p.draw_indexed(d.first_index..d.first_index + d.index_count, 0, 0..1);
        }
        drop(p);
        SunMap { view, world_to_clip: g.world_to_clip, direction: g.direction, light: g.light }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(m: &[f32; 16], p: Vec3) -> [f32; 4] {
        std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
    }

    #[test]
    fn axes_are_orthonormal() {
        for d in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.3, -0.5, 0.81), Vec3::new(1.0, 0.0, 0.0)] {
            let (d, _) = d.normalized();
            let a = sun_axes(d);
            for i in 0..3 {
                assert!((a[i].length() - 1.0).abs() < 1e-5);
                for j in 0..i {
                    assert!(a[i].dot(a[j]).abs() < 1e-5);
                }
            }
            assert!((a[2].dot(d) - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn the_box_maps_to_clip_space() {
        let (d, _) = Vec3::new(0.4, 0.2, 0.8).normalized();
        let a = sun_axes(d);
        let (lo, hi) = ([-100.0, -50.0, -300.0], [300.0, 150.0, 200.0]);
        let m = light_matrix(&a, lo, hi);
        let at = |u: [f32; 3]| a[0] * u[0] + a[1] * u[1] + a[2] * u[2];
        let c = apply(&m, at([lo[0], lo[1], hi[2]]));
        assert!((c[0] + 1.0).abs() < 1e-4 && (c[1] + 1.0).abs() < 1e-4 && c[2].abs() < 1e-5 && c[3] == 1.0, "{c:?}");
        let c = apply(&m, at([hi[0], hi[1], lo[2]]));
        assert!((c[0] - 1.0).abs() < 1e-4 && (c[1] - 1.0).abs() < 1e-4 && (c[2] - 1.0).abs() < 1e-5, "{c:?}");
        // towards the sun is nearer
        let p = at([100.0, 0.0, 0.0]);
        assert!(apply(&m, p + d * 10.0)[2] < apply(&m, p)[2]);
    }
}
