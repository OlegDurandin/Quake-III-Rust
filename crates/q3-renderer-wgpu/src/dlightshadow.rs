//! Shadows of the per-pixel dynamic lights (our extension, wgpu only,
//! `r_dlightShadows 1` with `r_dlightMode 1`; nothing like it in the C
//! renderer or ioq3).
//!
//! Retail's dlights ignore occlusion: a rocket lights the far side of a
//! wall, and nothing casts a dlight shadow. Here up to
//! [`MAX_SHADOWED_DLIGHTS`] dlights of each view get a cube shadow map, and
//! the per-pixel dlight pass of the world stops where it is occluded.
//!
//! # The lights
//!
//! [`begin_view`] (at `RB_BeginDrawingView`, after the sun's) takes the
//! view's dlights whose sphere reaches into the view frustum and keeps the
//! [`MAX_SHADOWED_DLIGHTS`] with the most `radius² / distance²` to the eye
//! (the ones that light the most of the screen). The others are drawn as
//! before, unshadowed.
//!
//! # The maps
//!
//! Each shadowed light has six faces of 90° perspective ([`face_matrix`]),
//! [`DLIGHT_SHADOW_SIZE`]² texels each, in one `Depth32Float` array of
//! `MAX_SHADOWED_DLIGHTS * 6` layers (`slot * 6 + face`), from [`NEAR`] to
//! the light's reach ([`reach`]: retail's footprint is a box,
//! [`lighting::DLIGHT_OUTER`] of the radius across and the radius along z,
//! and the map covers its corners). Face `2a + (s < 0)` looks along axis
//! `a` with sign `s`; its clip x and y are the other two axes in order
//! (the CPU mirror of the shader's lookup is [`cube_coord`]).
//!
//! The casters are what the front end draws in the view, as for the sun
//! ([`crate::shadowmap`]): the first stage of each opaque or alpha-tested
//! batch (`WgpuTessSink::dlight_caster`) is drawn again depth-only, with
//! the vertexes it was drawn with, into each face of each shadowed light
//! its bounds touch ([`faces_touched`]). World surfaces and brush entities
//! (doors, platforms) take their vertexes' bounds; MD3 models their
//! bounding sphere, by the sun's rules ([`crate::shadowmap`]'s
//! `caster_sphere`), and no model casts for a light inside its sphere (a
//! rocket for its own light, a player for the flash of its own gun). Faces without
//! casters are neither drawn nor sampled ([`DlightShadowUniforms`]'s masks:
//! fully lit).
//!
//! # Receiving
//!
//! The per-pixel dlight pass of world surfaces (`per_pixel_dlights`, where
//! the entity's space is the world's) of a shadowed light is drawn by the
//! lit pipeline's shadowed variant (`LitKey::dlight_shadow`: lit.wgsl with
//! `dlight_shadow` of dlight_shadow.wgsl and group 2 bound as the sun's,
//! [`crate::shadowmap::ShadowTarget`]). The vertex carries the light's
//! slot in `tc1.x` (unused by the dlight pass). Per pixel the shader takes
//! the face of the vector from the light, pushes the point towards the
//! light's side of the surface by [`NORMAL_OFFSET`] texels of that face at
//! that distance, and filters a 3×3 tent of bilinear comparisons, as the
//! sun's `pcf`. The light's contribution is multiplied by the result.
//! `r_dlightShadows 2` draws the shadowed lights as fully shadowed (they
//! add nothing), to show which they are.
//!
//! # Limits
//!
//! Only surfaces drawn in the view cast: a wall outside the view frustum
//! casts nothing, so some light can still leak in at the screen's edges.
//! Models keep retail's per-vertex dlight lighting (`R_SetupEntityLighting`)
//! and receive no dlight shadow; brush entities receive none either (their
//! dlight pass is in their own axes).

use q3_renderer::{EntityRef, ModelData, TrRenderer, sort};
use q3_shared::math::Vec3;
use q3_shared::tr_types::{RF_DEPTHHACK, RF_FIRST_PERSON, RT_MODEL};

use crate::WgpuTessSink;
use crate::frame::{Frame, IDENTITY, Op, TexBinding};
use crate::lighting;
use crate::pipelines::{AlphaTest, DrawUniforms};
use crate::shadowmap::{CasterDraw, caster_sphere, entity_matrix, mat4_mul};

/// The most dlights of a view with a shadow map.
pub const MAX_SHADOWED_DLIGHTS: usize = 4;
/// A cube face's size in texels.
pub const DLIGHT_SHADOW_SIZE: u32 = 512;
/// The faces' near plane (world units).
pub const NEAR: f32 = 2.0;
/// The receiver's push towards the light's side of the surface (texels of
/// its face at its distance).
pub const NORMAL_OFFSET: f32 = 1.5;
/// The layers of the maps.
pub const LAYERS: u32 = MAX_SHADOWED_DLIGHTS as u32 * 6;

/// How far a dlight of `radius` reaches: the corner of retail's footprint
/// ([`lighting::DLIGHT_OUTER`] of the radius across, the radius along z),
/// the far plane of its faces.
pub fn reach(radius: f32) -> f32 {
    let o = lighting::DLIGHT_OUTER;
    radius * (2.0 * o * o + 1.0).sqrt()
}

/// Face `face`'s axis, its sign, and the axes of its clip x and y.
fn face_axes(face: usize) -> (usize, f32, usize, usize) {
    let a = face / 2;
    let s = if face % 2 == 0 { 1.0 } else { -1.0 };
    let (b, c) = match a {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    (a, s, b, c)
}

/// World to the clip space of face `face` of a light at `origin` with
/// far plane `far` (column-major): `w` the distance along the face's axis,
/// x and y the other axes over it, z 0 at [`NEAR`] to 1 at `far`.
pub fn face_matrix(origin: Vec3, far: f32, face: usize) -> [f32; 16] {
    let (a, s, b, c) = face_axes(face);
    let k = far / (far - NEAR);
    let mut m = [0.0f32; 16];
    for j in 0..3 {
        m[j * 4] = if j == b { 1.0 } else { 0.0 };
        m[j * 4 + 1] = if j == c { 1.0 } else { 0.0 };
        m[j * 4 + 2] = if j == a { k * s } else { 0.0 };
        m[j * 4 + 3] = if j == a { s } else { 0.0 };
    }
    m[12] = -origin[b];
    m[13] = -origin[c];
    m[14] = -k * s * origin[a] - k * NEAR;
    m[15] = -s * origin[a];
    m
}

/// The face, map coordinates (u, v, v down) and depth of the point at `d`
/// from the light (far plane `far`): `dlight_cube` in dlight_shadow.wgsl.
pub fn cube_coord(d: Vec3, far: f32) -> (usize, [f32; 2], f32) {
    let ad = [d[0].abs(), d[1].abs(), d[2].abs()];
    let a = if ad[0] >= ad[1] && ad[0] >= ad[2] {
        0
    } else if ad[1] >= ad[2] {
        1
    } else {
        2
    };
    let face = 2 * a + (d[a] < 0.0) as usize;
    let (_, _, b, c) = face_axes(face);
    let ma = ad[a].max(1e-6);
    let depth = far / (far - NEAR) * (1.0 - NEAR / ma);
    (face, [0.5 + 0.5 * d[b] / ma, 0.5 - 0.5 * d[c] / ma], depth)
}

/// The faces (bit `face`) of a light at `origin` that a box `lo`..`hi`
/// may show in: those whose pyramid, `s · d[a] >= max(|d[b]|, |d[c]|)`,
/// the box reaches.
pub fn faces_touched(origin: Vec3, lo: Vec3, hi: Vec3) -> u8 {
    let (lo, hi) = (lo - origin, hi - origin);
    // the least |d| over each of the box's intervals
    let near = |i: usize| if lo[i] > 0.0 { lo[i] } else if hi[i] < 0.0 { -hi[i] } else { 0.0 };
    let mut mask = 0;
    for face in 0..6 {
        let (a, s, b, c) = face_axes(face);
        let reach = if s > 0.0 { hi[a] } else { -lo[a] };
        if reach >= near(b).max(near(c)) && reach > 0.0 {
            mask |= 1 << face;
        }
    }
    mask
}

/// A shadowed dlight of a view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowedLight {
    /// Its index in the view's dlights (`refdef.dlights`).
    pub index: usize,
    pub origin: Vec3,
    /// [`reach`] of its radius.
    pub far: f32,
}

/// The dlight shadows of one recorded view.
#[derive(Debug, Clone, PartialEq)]
pub struct DlightView {
    /// Slot `i` is `lights[i]` (layers `6i..6i + 6`).
    pub lights: Vec<ShadowedLight>,
    pub casters: Vec<CasterDraw>,
    /// `r_dlightShadows 2`.
    pub debug: bool,
}

/// A view's lights for dlight_shadow.wgsl (`DlightShadows`, group 2
/// binding 2).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DlightShadowUniforms {
    /// Per slot: the far plane, `far / (far - NEAR)`, the faces drawn (a
    /// bit mask, as a float), 0.
    pub lights: [[f32; 4]; 4],
    /// 1 under `r_dlightShadows 2`, `1 / DLIGHT_SHADOW_SIZE`, 0, 0.
    pub misc: [f32; 4],
    pub pad: [f32; 4],
}

impl DlightView {
    /// The slot of the view's dlight `index`, if it is shadowed.
    pub fn slot(&self, index: usize) -> Option<usize> {
        self.lights.iter().position(|l| l.index == index)
    }

    /// This view's [`DlightShadowUniforms`].
    pub fn uniforms(&self) -> DlightShadowUniforms {
        let mut lights = [[0.0; 4]; 4];
        for (slot, (d, l)) in lights.iter_mut().zip(&self.lights).enumerate() {
            let drawn = self.casters.iter().filter(|c| c.layer as usize / 6 == slot).fold(0u32, |m, c| m | 1 << (c.layer % 6));
            *d = [l.far, l.far / (l.far - NEAR), drawn as f32, 0.0];
        }
        let debug = if self.debug { 1.0 } else { 0.0 };
        DlightShadowUniforms { lights, misc: [debug, 1.0 / DLIGHT_SHADOW_SIZE as f32, 0.0, 0.0], pad: [0.0; 4] }
    }
}

/// The dlight shadows of a frame's recording ([`Frame::dlight`]).
#[derive(Debug, Default)]
pub struct DlightRecording {
    pub views: Vec<DlightView>,
    /// The view being recorded, if it has shadowed dlights.
    pub current: Option<usize>,
}

impl DlightRecording {
    /// Empties the recording.
    pub fn clear(&mut self) {
        self.views.clear();
        self.current = None;
    }
}

/// The dlights of a view to shadow: of `(origin, far)`, those whose
/// sphere is in front of every frustum plane `(normal, dist)`, the
/// [`MAX_SHADOWED_DLIGHTS`] with the most `far² / distance²` from `eye`,
/// as indexes.
pub fn select_lights(lights: &[(Vec3, f32)], eye: Vec3, frustum: &[(Vec3, f32)]) -> Vec<usize> {
    let mut v: Vec<(f32, usize)> = lights
        .iter()
        .enumerate()
        .filter(|(_, (o, far))| frustum.iter().all(|(n, d)| n.dot(*o) - d >= -far))
        .map(|(i, (o, far))| (far * far / (*o - eye).dot(*o - eye).max(1.0), i))
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    v.into_iter().take(MAX_SHADOWED_DLIGHTS).map(|(_, i)| i).collect()
}

/// `RB_BeginDrawingView`'s hook (our extension): the view's shadowed
/// dlights and their [`Op::DlightShadowMap`]. See the module docs.
pub fn begin_view(tr: &TrRenderer, frame: &mut Frame) {
    use q3_client::refapi::{RDF_HYPERSPACE, RDF_NOWORLDMODEL};
    frame.dlight.current = None;
    let level = lighting::settings().dlight_shadows;
    let rd = &tr.back_end.refdef;
    if level == 0 || rd.num_dlights == 0 || rd.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) != 0 || tr.tr.world.is_none() {
        return;
    }
    let dlights = tr.back_end_data.dlights.get(rd.first_dlight..rd.first_dlight + rd.num_dlights).unwrap_or(&[]);
    let lights: Vec<(Vec3, f32)> = dlights.iter().map(|d| (d.origin, reach(d.radius))).collect();
    let vp = &tr.back_end.view_parms;
    let frustum: Vec<(Vec3, f32)> = vp.frustum.iter().map(|p| (p.normal, p.dist)).collect();
    let chosen = select_lights(&lights, vp.ori.origin, &frustum);
    if chosen.is_empty() {
        return;
    }
    let lights = chosen.into_iter().map(|i| ShadowedLight { index: i, origin: lights[i].0, far: lights[i].1 }).collect();
    let d = &mut frame.dlight;
    d.views.push(DlightView { lights, casters: Vec::new(), debug: level == 2 });
    d.current = Some(d.views.len() - 1);
    frame.ops.push(Op::DlightShadowMap(d.views.len() as u32 - 1));
}

impl WgpuTessSink {
    /// Records the batch's first stage, drawn with the vertexes at `base`
    /// and `indices` and texture `tex` under `state_bits`, as a caster of
    /// the current view's shadowed dlights (see the module docs).
    pub(crate) fn dlight_caster(&mut self, tr: &TrRenderer, frame: &mut Frame, base: i32, indices: (u32, u32), tex: TexBinding, state_bits: u32) {
        let Some(v) = frame.dlight.current else { return };
        if indices.1 == 0 || tr.tr.shaders[tr.tess.shader].sort > sort::SS_OPAQUE || !crate::stage::opaque_stage(state_bits) {
            return;
        }
        let e = tr.back_end.current_entity;
        let ori = tr.back_end.ori;
        // the batch's world bounds, and for a model its sphere
        let mut sphere = None;
        let (lo, hi) = match e {
            EntityRef::World => vertex_bounds(tr, None),
            _ => {
                let ent = tr.entity(e);
                if ent.e.re_type != RT_MODEL || ent.e.renderfx & (RF_FIRST_PERSON | RF_DEPTHHACK) != 0 {
                    return;
                }
                if let ModelData::Brush(_) = &tr.r_get_model_by_handle(ent.e.h_model).data {
                    vertex_bounds(tr, Some(&ori))
                } else {
                    let Some((c, r)) = caster_sphere(tr, e, tr.back_end.view_parms.is_portal) else { return };
                    sphere = Some((c, r));
                    (c - Vec3::new(r, r, r), c + Vec3::new(r, r, r))
                }
            }
        };
        if lo[0] > hi[0] {
            return;
        }
        let entity = if e == EntityRef::World { IDENTITY } else { entity_matrix(ori.origin, &ori.axis) };
        let atest = AlphaTest::from_state_bits(state_bits);
        let lights = frame.dlight.views[v].lights.clone();
        for (slot, l) in lights.iter().enumerate() {
            // out of the light's reach
            let nearest = Vec3::new(l.origin[0].clamp(lo[0], hi[0]), l.origin[1].clamp(lo[1], hi[1]), l.origin[2].clamp(lo[2], hi[2]));
            if (nearest - l.origin).length() > l.far {
                continue;
            }
            // a model holding the light casts none for it
            if sphere.is_some_and(|(c, r)| (l.origin - c).length() < r) {
                continue;
            }
            let faces = faces_touched(l.origin, lo, hi);
            for face in (0..6).filter(|f| faces & (1 << f) != 0) {
                let m = mat4_mul(&face_matrix(l.origin, l.far, face), &entity);
                let uniform = frame.push_uniform(DrawUniforms { modelview: m, projection: IDENTITY, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES });
                let layer = (slot * 6 + face) as u32;
                frame.dlight.views[v].casters.push(CasterDraw { layer, uniform, tex, atest, first_index: indices.0, index_count: indices.1, base_vertex: base });
            }
        }
    }
}

/// The world bounds of `tess.xyz`, moved by `ori` if given (else in world
/// space already); empty (`lo > hi`) without vertexes.
fn vertex_bounds(tr: &TrRenderer, ori: Option<&q3_renderer::OrientationR>) -> (Vec3, Vec3) {
    let t = &*tr.tess;
    let mut lo = Vec3::new(f32::MAX, f32::MAX, f32::MAX);
    let mut hi = Vec3::new(f32::MIN, f32::MIN, f32::MIN);
    for p in &t.xyz[..t.num_vertexes] {
        let w = match ori {
            Some(o) => o.origin + o.axis[0] * p[0] + o.axis[1] * p[1] + o.axis[2] * p[2],
            None => Vec3::new(p[0], p[1], p[2]),
        };
        for a in 0..3 {
            lo[a] = lo[a].min(w[a]);
            hi[a] = hi[a].max(w[a]);
        }
    }
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `m · (p, 1)`, divided by w.
    fn project(m: &[f32; 16], p: Vec3) -> [f32; 4] {
        let r = |row: usize| m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row];
        let w = r(3);
        [r(0) / w, r(1) / w, r(2) / w, w]
    }

    #[test]
    fn faces_match_their_matrices() {
        let o = Vec3::new(100.0, -40.0, 30.0);
        let far = 300.0;
        let dirs = [
            Vec3::new(1.0, 0.1, -0.2),
            Vec3::new(-1.0, 0.3, 0.2),
            Vec3::new(0.2, 1.0, 0.5),
            Vec3::new(-0.4, -1.0, 0.1),
            Vec3::new(0.3, -0.2, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
        ];
        for (want, d) in dirs.iter().enumerate() {
            for dist in [10.0, 80.0, 250.0] {
                let d = d.normalized().0 * dist;
                let (face, uv, depth) = cube_coord(d, far);
                assert_eq!(face, want);
                // the face's matrix puts the point at the same place
                let [x, y, z, w] = project(&face_matrix(o, far, face), o + d);
                assert!(w > 0.0);
                assert!((0.5 + 0.5 * x - uv[0]).abs() < 1e-4 && (0.5 - 0.5 * y - uv[1]).abs() < 1e-4, "face {face}");
                assert!((z - depth).abs() < 1e-4, "depth {z} {depth}");
                assert!((0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]));
            }
            // the axis lands in the face's centre
            let (_, uv, _) = cube_coord([Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)][want / 2] * if want % 2 == 0 { 50.0 } else { -50.0 }, far);
            assert_eq!(uv, [0.5, 0.5]);
        }
        // depth: 0 at the near plane, 1 at the far, growing
        assert!(cube_coord(Vec3::new(NEAR, 0.0, 0.0), far).2.abs() < 1e-6);
        assert!((cube_coord(Vec3::new(0.0, far, 0.0), far).2 - 1.0).abs() < 1e-6);
        assert!(cube_coord(Vec3::new(0.0, 0.0, 50.0), far).2 < cube_coord(Vec3::new(0.0, 0.0, 51.0), far).2);
    }

    #[test]
    fn every_direction_has_a_face() {
        // a sphere of directions: each lands inside its face's map
        for i in 0..40 {
            for j in 0..80 {
                let (t, p) = (std::f32::consts::PI * (i as f32 + 0.5) / 40.0, std::f32::consts::TAU * j as f32 / 80.0);
                let d = Vec3::new(t.sin() * p.cos(), t.sin() * p.sin(), t.cos()) * 100.0;
                let (face, uv, depth) = cube_coord(d, 300.0);
                assert!(face < 6 && uv.iter().all(|c| (0.0..=1.0).contains(c)) && depth > 0.0 && depth < 1.0);
                // the box of the point touches that face
                assert!(faces_touched(Vec3::ZERO, d, d) & (1 << face) != 0, "{d:?} face {face}");
            }
        }
    }

    #[test]
    fn touched_faces() {
        let o = Vec3::ZERO;
        // a wall in front along +x: only +x
        assert_eq!(faces_touched(o, Vec3::new(50.0, -10.0, -10.0), Vec3::new(60.0, 10.0, 10.0)), 1);
        // a floor below, wide: -z and the four sides
        assert_eq!(faces_touched(o, Vec3::new(-500.0, -500.0, -40.0), Vec3::new(500.0, 500.0, -30.0)), 0b101111);
        // a box around the light: all
        assert_eq!(faces_touched(o, Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 1.0)), 0b111111);
    }

    #[test]
    fn light_selection() {
        let eye = Vec3::ZERO;
        // looking along +x: the plane x >= 0
        let frustum = [(Vec3::new(1.0, 0.0, 0.0), 0.0)];
        let lights = [
            (Vec3::new(100.0, 0.0, 0.0), 200.0), // near and big
            (Vec3::new(-500.0, 0.0, 0.0), 200.0), // behind, out of reach
            (Vec3::new(-100.0, 0.0, 0.0), 200.0), // behind, reaching in
            (Vec3::new(2000.0, 0.0, 0.0), 100.0), // far and small
            (Vec3::new(300.0, 0.0, 0.0), 300.0),
            (Vec3::new(600.0, 0.0, 0.0), 300.0),
        ];
        assert_eq!(select_lights(&lights, eye, &frustum), vec![0, 2, 4, 5]);
        assert_eq!(select_lights(&lights[..2], eye, &frustum), vec![0]);
    }

    /// The pipelines on a headless device (skipped without one): a light
    /// above a floor, a caster over the left half between them; the
    /// shadowed dlight pass lights the right half only.
    mod gpu {
        use std::sync::Arc;

        use q3_renderer::{CullType, GLS_DSTBLEND_ONE, GLS_SRCBLEND_ONE};
        use wgpu::util::DeviceExt;

        use super::super::*;
        use crate::pipelines::*;
        use crate::shadowmap::ShadowTarget;

        const W: u32 = 32;

        #[test]
        fn caster_shadows_the_dlight() {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
            let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else { return };
            device.on_uncaptured_error(Arc::new(|e| panic!("wgpu: {e}")));
            let targets = TargetFormats { color: wgpu::TextureFormat::Rgba8Unorm, sample_count: 1, depth: Some(wgpu::TextureFormat::Depth24PlusStencil8) };
            let mut cache = PipelineCache::new(&device, PolygonOffset::default());
            let maps = ShadowTarget::with_layers(&device, &cache, "test", 64, LAYERS);
            let white_tex = device.create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                Default::default(),
                &[255; 4],
            );
            let white = white_tex.create_view(&Default::default());
            let sampler = device.create_sampler(&SamplerKey::default().descriptor());
            let tex_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: cache.texture_bind_group_layout(),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&white) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&white) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&sampler) },
                ],
            });

            // the light at the origin, radius and far plane 100; the floor
            // at z = -50, the caster at z = -20 over x < 0 (face -z)
            let (o, far) = (Vec3::ZERO, 100.0);
            let quad = |x0: f32, x1: f32, z: f32| [[x0, -40.0, z], [x1, -40.0, z], [x1, 40.0, z], [x0, 40.0, z]];
            let mut verts: Vec<StageVertex> = quad(-40.0, 0.0, -20.0).iter().map(|&p| StageVertex { position: p, color: [255; 4], ..Default::default() }).collect();
            let floor: Vec<LitVertex> = quad(-40.0, 40.0, -50.0)
                .iter()
                .map(|&p| LitVertex {
                    position: p,
                    tc1: [0.0, 0.0],
                    normal: [0, 0, 127, 0],
                    light: [o[0] - p[0], o[1] - p[1], o[2] - p[2]],
                    light_param: 100.0,
                    color: [255; 4],
                    ..Default::default()
                })
                .collect();
            // a LitVertex is two StageVertex slots
            verts.extend_from_slice(bytemuck::cast_slice(&floor));
            let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
            let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&[0u32, 1, 2, 0, 2, 3]),
                usage: wgpu::BufferUsages::INDEX,
            });
            // uniform slot 0: the caster under face 5; slot 1: the camera
            // looking down on the floor (x, y over -40..40, depth 0.5)
            let mut ortho = [0.0f32; 16];
            ortho[0] = 1.0 / 40.0;
            ortho[5] = 1.0 / 40.0;
            ortho[14] = 0.5;
            ortho[15] = 1.0;
            let slots = [
                DrawUniforms { modelview: face_matrix(o, far, 5), projection: IDENTITY, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES },
                DrawUniforms { modelview: IDENTITY, projection: ortho, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES },
            ];
            let mut bytes = vec![0u8; 512];
            for (i, u) in slots.iter().enumerate() {
                bytes[i * 256..i * 256 + DRAW_UNIFORMS_SIZE as usize].copy_from_slice(bytemuck::bytes_of(u));
            }
            let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &bytes, usage: wgpu::BufferUsages::UNIFORM });
            let ugroup = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: cache.view_bind_group_layout(),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ubuf, offset: 0, size: std::num::NonZeroU64::new(DRAW_UNIFORMS_SIZE) }),
                }],
            });
            let mut lights = [[0.0; 4]; 4];
            lights[0] = [far, far / (far - NEAR), (1 << 5) as f32, 0.0];
            let u = DlightShadowUniforms { lights, misc: [0.0, 1.0 / 64.0, 0.0, 0.0], pad: [0.0; 4] };
            maps.write_bytes(&queue, 0, bytemuck::bytes_of(&u));

            let mut e = device.create_command_encoder(&Default::default());
            let tex = TexBinding { image: 0, sampler: SamplerKey::default() };
            let caster = CasterDraw { layer: 5, uniform: 0, tex, atest: AlphaTest::None, first_index: 0, index_count: 6, base_vertex: 0 };
            maps.encode(&mut e, &[(caster, cache.caster(&device, AlphaTest::None).clone(), tex_group.clone())], &ugroup, 256, &vbuf, &ibuf);

            let target = |format, usage| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d { width: W, height: W, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
            };
            let color = target(wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let depth = target(wgpu::TextureFormat::Depth24PlusStencil8, wgpu::TextureUsages::RENDER_ATTACHMENT);
            let (cv, dv) = (color.create_view(&Default::default()), depth.create_view(&Default::default()));
            let lit = LitKey { pass: LitPass::Dlight, specular_scale: 250, dlight_shadow: true, ..LitKey::default() };
            let key = PipelineKey::new(GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE, CullType::TwoSided, false, false, TexEnv::None, false, targets).with_lit(lit);
            let receive = cache.get(&device, key).clone();
            {
                let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &cv,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &dv,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                p.set_vertex_buffer(0, vbuf.slice(..));
                p.set_index_buffer(ibuf.slice(..), wgpu::IndexFormat::Uint32);
                p.set_pipeline(&receive);
                p.set_bind_group(0, &ugroup, &[256]);
                p.set_bind_group(1, &tex_group, &[]);
                p.set_bind_group(2, maps.group(), &[ShadowTarget::offset(0)]);
                // the floor: lit vertex 4 = stage slot 8, as LitVertex::LAYOUT reads it
                let lit_base = (4 * std::mem::size_of::<StageVertex>() / std::mem::size_of::<LitVertex>()) as i32;
                p.draw_indexed(0..6, lit_base, 0..1);
            }
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (256 * W) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            e.copy_texture_to_buffer(
                color.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(W) } },
                color.size(),
            );
            queue.submit([e.finish()]);
            buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let data = buf.slice(..).get_mapped_range().unwrap().to_vec();
            let red = |x: u32, y: u32| data[(y * 256 + x * 4) as usize];
            let (shaded, lit) = (red(W / 4, W / 2), red(3 * W / 4, W / 2));
            assert!(shaded < 20, "shadowed: {shaded}");
            assert!(lit > 200, "lit: {lit}");
        }
    }

    #[test]
    fn uniforms() {
        assert_eq!(std::mem::size_of::<DlightShadowUniforms>() as u64, crate::shadowmap::SHADOW_UNIFORMS_SIZE);
        let tex = TexBinding { image: 0, sampler: Default::default() };
        let c = |layer| CasterDraw { layer, uniform: 0, tex, atest: AlphaTest::None, first_index: 0, index_count: 3, base_vertex: 0 };
        let l = ShadowedLight { index: 3, origin: Vec3::ZERO, far: 100.0 };
        let v = DlightView { lights: vec![l, ShadowedLight { index: 1, ..l }], casters: vec![c(0), c(4), c(4), c(6 + 5)], debug: false };
        let u = v.uniforms();
        assert_eq!(u.lights[0][2], 0b10001 as f32);
        assert_eq!(u.lights[1][2], 0b100000 as f32);
        assert_eq!(u.lights[2], [0.0; 4]);
        assert_eq!(v.slot(1), Some(1));
        assert_eq!(v.slot(0), None);
    }
}
