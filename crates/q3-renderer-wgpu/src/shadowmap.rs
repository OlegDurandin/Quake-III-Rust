//! Sun shadows cast by models (our extension, wgpu only, `r_sunShadows 1`;
//! nothing like it in the C renderer or ioq3).
//!
//! Retail bakes the world's sun shadows into the lightmaps; players, items
//! and other moving models cast none (only `cg_shadows`' blobs or stencil
//! volumes). Here the entity models cast a shadow along the map's sun onto
//! the world and onto models.
//!
//! # The sun
//!
//! The direction and colour come from the `q3map_sun` of the map's sky
//! shader ([`q3_renderer::Sun`], parsed with the shader; q3map lit the map
//! with the same values). The first world surface whose shader has one
//! decides ([`find_sun`]). A map without `q3map_sun` gets no sun shadows:
//! a direction guessed from the light grid could disagree with the baked
//! shadows, which is worse than none.
//!
//! # The shadow map
//!
//! One cascade: an orthographic `Depth32Float` map of
//! [`SHADOW_MAP_SIZE`]² looking along the sun, fitted to the bounding
//! sphere of the view frustum's first [`SHADOW_RANGE`] units
//! ([`ShadowFit`]) and reaching [`CASTER_REACH`] units further towards the
//! sun for casters outside the view. The light's axes are fixed in the
//! world and the sphere's centre is snapped to whole texels, so a camera
//! that moves or turns slides the map by whole texels and the shadows don't
//! shimmer; the sphere's radius depends only on the field of view.
//!
//! [`begin_view`] (called by the back end at `RB_BeginDrawingView`) fits
//! the map to the view, records [`Op::ShadowMap`] ahead of the view's
//! draws, and lists the [`Footprint`]s of the view's casters: the scene's
//! MD3 entities (`RT_MODEL`, not `RF_FIRST_PERSON`, `RF_DEPTHHACK` or
//! `RF_NOSHADOW`, nor `RF_THIRD_PERSON` outside portals), as bounding
//! spheres inside the view frustum. A view without a caster draws no map.
//!
//! The casters are the batches the front end tessellates for those
//! entities: `WgpuTessSink::shadow_caster` records, for the first stage
//! of each opaque or alpha-tested entity batch, a depth-only draw of the
//! vertexes that stage was drawn with (so deforms and animation are the
//! front end's), under the light's matrix times the entity's. The back end
//! draws the map from those at [`Op::ShadowMap`], before the view's first
//! pass ([`ShadowTarget::encode`]); the recording is complete by then.
//!
//! # Receiving
//!
//! A modulating pass after the lit stage, like the static bump pass:
//!
//! - **World** (`WgpuTessSink::shadow_receive_world`): after an opaque
//!   lightmap stage (collapsed or not), `dst *= 1 - (1 - lit) · amount`,
//!   under `GLS_DEPTHFUNC_EQUAL`, on the triangles that overlap a caster's
//!   footprint and lie below it.
//! - **Models** (`WgpuTessSink::shadow_receive_model`): after an opaque
//!   `rgbGen lightingDiffuse` stage of an entity. Models shadow themselves
//!   too (the receiver's position is pushed out along its normal, by
//!   [`MODEL_NORMAL_OFFSET`] texels, against acne).
//!
//! `lit` is a 3×3 tent of bilinear comparisons ([`PCF_WEIGHTS`]). The
//! receiver's shadow map coordinates are computed per vertex on the CPU
//! (exact: the projection is orthographic), pushed along the normal by
//! [`NORMAL_OFFSET`] texels and towards the sun by [`DEPTH_BIAS`] units.
//!
//! # How much to darken: the sun's share
//!
//! A model's shadow should only take away the sunlight, and only where the
//! baked light has it. For the world ([`world_sun_amount`]), per pixel:
//!
//! - `s`: the sun's expected contribution to the lightmap if the point
//!   sees the sun: q3map adds `sunLight · N·L` to the lightmap
//!   (`SunToPlane`), so `s = lum(sunLight) · 2^shift / 255 · max(N·sun, 0)`
//!   in lightmap texture units (`shift` is `R_ColorShiftLightingBytes`').
//! - `lit_in_bake = smoothstep(0.5, 0.85, lm / s)`: the lightmap holds
//!   (most of) that much light. Where the world already shadows the sun,
//!   the lightmap is darker than `s` and the model's shadow fades out, so
//!   baked shadows are not darkened twice.
//! - `share = min(s / lm, 1)`: the sun's share of the light. Taking it away
//!   leaves `lm - s`, the baked shadow's own brightness: dynamic and baked
//!   shadows match.
//! - `g`, per vertex, whether the sun reaches it at all ([`sees_sun`],
//!   cached by [`sun_visibility`]): the ray from the vertex towards the sun
//!   must leave the render BSP's open leaves through a sky face, as q3map's
//!   `SunToPoint` asks of the brushes. Indoors and under roofs `g` is 0:
//!   there bright lamps can make `lm` exceed `s` without any sun. (The
//!   light grid can't tell: under a ceiling of lamps its directed light
//!   points up, often within 20° of the sun.)
//!
//! `amount = g · lit_in_bake · share`, at most [`MAX_SHADOW`]. For models
//! ([`model_sun_amount`]) the entity's own lighting (`R_SetupEntityLighting`:
//! ambient, directed, direction, all from the grid) takes the place of the
//! lightmap: where the sun reaches the entity's lighting origin, up to the
//! sun's intensity of its directed light, in proportion to the direction's
//! alignment with the sun, over the vertex's ambient plus directed light.
//!
//! # Limits
//!
//! Only entities the front end draws in the view cast: a model outside the
//! view casts no shadow into it (its shadow appears with it), nor does the
//! player's own body in first person (cgame adds it as `RF_THIRD_PERSON`).
//! Brush entities (doors, platforms), sprites, beams and the world don't
//! cast; vertex-lit world surfaces don't receive. One cascade: no shadows
//! beyond [`SHADOW_RANGE`] units (they fade out at the map's edge).
//! `cg_shadows` blobs or stencil volumes still draw; `cg_shadows 0` is
//! recommended with it.

use q3_renderer::{CONTENTS_NODE, CullType, EntityRef, GLS_DEPTHFUNC_EQUAL, ModelData, Sun, SurfaceData, TrRenderer, World, sort};
use q3_shared::math::Vec3;
use q3_shared::surfaceflags::SURF_SKY;
use q3_shared::tr_types::{RF_DEPTHHACK, RF_FIRST_PERSON, RF_LIGHTING_ORIGIN, RF_NOSHADOW, RF_THIRD_PERSON, RT_MODEL};

use crate::WgpuTessSink;
use crate::frame::{Frame, IDENTITY, Op, TexBinding};
use crate::lighting;
use crate::pipelines::{AlphaTest, DrawUniforms, LitKey, LitPass, LitVertex, PipelineCache, TexEnv};
use crate::stage::{bind, key, push_lit_vertices, snorm_normal};

/// The shadow map's size in texels.
pub const SHADOW_MAP_SIZE: u32 = 2048;
/// Its format.
pub const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// How far from the eye shadows are drawn (the part of the frustum the map
/// is fitted to).
pub const SHADOW_RANGE: f32 = 1500.0;
/// How far beyond the fitted sphere, towards the sun, casters are caught.
pub const CASTER_REACH: f32 = 2048.0;
/// The fitted sphere's radius is rounded up to this many units (a zoom
/// changes it in steps, not every frame).
pub const RADIUS_STEP: f32 = 16.0;
/// World receivers' shadow map position, pushed along the normal (texels).
pub const NORMAL_OFFSET: f32 = 1.5;
/// Models' (self-shadowing needs more).
pub const MODEL_NORMAL_OFFSET: f32 = 2.5;
/// Receivers' depth, pushed towards the sun (world units).
pub const DEPTH_BIAS: f32 = 2.0;
/// The most a shadow darkens: `1 - MAX_SHADOW` of the light is left.
pub const MAX_SHADOW: f32 = 0.85;
/// `lit_in_bake`'s ramp over `lm / s` ([`world_sun_amount`]).
pub const LIT_LOW: f32 = 0.5;
pub const LIT_HIGH: f32 = 0.85;
/// The shadow fades out over this much of the map's border (uv).
pub const EDGE_FADE: f32 = 0.05;

/// The PCF kernel: a 3×3 tent, each tap a bilinear 2×2 comparison one
/// texel from the next (`pcf` in shadow.wgsl).
pub const PCF_WEIGHTS: [[f32; 3]; 3] = [[1.0 / 16.0, 2.0 / 16.0, 1.0 / 16.0], [2.0 / 16.0, 4.0 / 16.0, 2.0 / 16.0], [1.0 / 16.0, 2.0 / 16.0, 1.0 / 16.0]];

/// The casters' slope-scaled depth bias (in the shadow map's depth units:
/// for `Depth32Float` the constant term is too small to matter, the
/// receivers' [`DEPTH_BIAS`] does that part).
pub fn caster_depth_bias() -> wgpu::DepthBiasState {
    wgpu::DepthBiasState { constant: 0, slope_scale: 1.5, clamp: 0.0 }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rec. 601 luminance, as the lit shaders use.
pub fn luminance(c: Vec3) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Where the sun visibility trace starts: this far off the surface along
/// its normal (models: above the lighting origin).
pub const VIS_OFFSET: f32 = 4.0;
/// The sun visibility is cached on a lattice this fine (world units).
pub const VIS_CELL: f32 = 4.0;

/// The first point where the segment `p1`..`p2` enters a solid leaf of the
/// render BSP below `node` (an opaque leaf: cluster -1), and in
/// `last_empty` the leaf it came from. The near side of each split is
/// walked first, so the leaves are visited in the segment's order.
fn first_solid(world: &World, node: usize, p1: Vec3, p2: Vec3, last_empty: &mut Option<usize>) -> Option<Vec3> {
    let n = world.nodes.get(node)?;
    if n.contents != CONTENTS_NODE {
        if n.cluster < 0 {
            return Some(p1);
        }
        *last_empty = Some(node);
        return None;
    }
    let pl = world.planes.get(n.plane)?;
    let (d1, d2) = (p1.dot(pl.normal) - pl.dist, p2.dot(pl.normal) - pl.dist);
    // the sides as r_point_in_leaf takes them: > 0 is the front
    match (d1 > 0.0, d2 > 0.0) {
        (true, true) => first_solid(world, n.children[0], p1, p2, last_empty),
        (false, false) => first_solid(world, n.children[1], p1, p2, last_empty),
        (front, _) => {
            let mid = p1 + (p2 - p1) * (d1 / (d1 - d2));
            let (near, far) = if front { (n.children[0], n.children[1]) } else { (n.children[1], n.children[0]) };
            first_solid(world, near, p1, mid, last_empty).or_else(|| first_solid(world, far, mid, p2, last_empty))
        }
    }
}

/// Whether the sun reaches world point `p`: what q3map's `SunToPoint`
/// asks of the brushes, asked of the render BSP. The ray towards the sun
/// must leave the open leaves through a sky face: the first solid leaf
/// along it is entered on the plane of a `SURF_SKY` face of the last open
/// leaf, inside that face's bounds. `None` if `p` is itself in a solid leaf.
pub fn sees_sun(tr: &TrRenderer, world: &World, p: Vec3, sun: Vec3) -> Option<bool> {
    let leaf = world.nodes.get(q3_renderer::tr_world::r_point_in_leaf(world, p))?;
    if leaf.cluster < 0 {
        return None;
    }
    let mut last = None;
    let Some(hit) = first_solid(world, 0, p, p + sun * 65536.0, &mut last) else { return Some(true) };
    let Some(leaf) = last.and_then(|l| world.nodes.get(l)) else { return Some(false) };
    let marks = world.mark_surfaces.get(leaf.first_mark_surface..leaf.first_mark_surface + leaf.num_mark_surfaces).unwrap_or(&[]);
    let eps = 2.0;
    Some(marks.iter().filter_map(|&m| world.surfaces.get(m)).any(|surf| {
        let SurfaceData::Face(f) = &surf.data else { return false };
        if tr.tr.shaders.get(surf.shader).is_none_or(|sh| sh.surface_flags & SURF_SKY == 0) {
            return false;
        }
        if (hit.dot(f.plane.normal) - f.plane.dist).abs() > eps {
            return false;
        }
        (0..3).all(|a| {
            let (lo, hi) = f.points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v[a]), hi.max(v[a])));
            hit[a] >= lo - eps && hit[a] <= hi + eps
        })
    }))
}

/// [`sees_sun`] from `p` as 0 or 1, cached per world on a [`VIS_CELL`]
/// lattice (world surfaces don't move, so each frame asks again what the
/// last one did). A start inside a solid leaf tries a little towards the
/// sun, then counts as no sun.
pub fn sun_visibility(tr: &TrRenderer, world: &World, p: Vec3, sun: Vec3) -> f32 {
    let key = [(p[0] / VIS_CELL).round() as i32, (p[1] / VIS_CELL).round() as i32, (p[2] / VIS_CELL).round() as i32];
    SUN_VIS.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != world.name {
            c.0.clone_from(&world.name);
            c.1.clear();
        }
        *c.1.entry(key).or_insert_with(|| {
            let seen = sees_sun(tr, world, p, sun).or_else(|| sees_sun(tr, world, p + sun * VIS_OFFSET * 2.0, sun)).unwrap_or(false);
            if seen { 1.0 } else { 0.0 }
        })
    })
}

thread_local! {
    /// The [`sun_visibility`] cache: the world's name and the lattice.
    static SUN_VIS: std::cell::RefCell<(String, std::collections::HashMap<[i32; 3], f32>)> = std::cell::RefCell::new((String::new(), std::collections::HashMap::new()));
}

/// The sun's share of a world pixel's light to take away under a full
/// shadow (`world_sun_amount` in shadow.wgsl, before [`MAX_SHADOW`]): `lm`
/// the lightmap's luminance, `s` the sun's expected contribution to it,
/// `g` whether the sun reaches the vertex ([`sun_visibility`],
/// interpolated). See the module docs.
pub fn world_sun_amount(lm: f32, s: f32, g: f32) -> f32 {
    if s <= 0.0 {
        return 0.0;
    }
    let lit_in_bake = smoothstep(LIT_LOW, LIT_HIGH, lm / s);
    let share = (s / lm.max(1e-4)).min(1.0);
    g.clamp(0.0, 1.0) * lit_in_bake * share
}

/// A model vertex's sun share: `ambient` and `directed` the luminances of
/// the entity's light (`R_SetupEntityLighting`), `n_l` the vertex's
/// `N · lightDir`, `align` `lightDir · sun`, `n_sun` `N · sun`, `vis`
/// whether the sun reaches the entity, `sun_grid` the sun's luminance in
/// the light grid's units. Where the sun is seen, the grid's directed light
/// holds it (q3map adds the sun to the grid's directed light along the
/// sun): up to `sun_grid` of the directed light, in proportion to its
/// alignment with the sun, counts as sun. Faces turning away from the sun
/// fade out (no acne at the terminator).
pub fn model_sun_amount(ambient: f32, directed: f32, n_l: f32, align: f32, n_sun: f32, vis: f32, sun_grid: f32) -> f32 {
    let incoming = n_l.max(0.0);
    let total = ambient.max(0.0) + directed.max(0.0) * incoming;
    if total <= 0.0 {
        return 0.0;
    }
    let sun = directed.clamp(0.0, sun_grid.max(0.0)) * align.max(0.0) * vis.clamp(0.0, 1.0) * incoming;
    (sun / total).clamp(0.0, 1.0) * smoothstep(0.0, 0.2, n_sun)
}

/// `a * b`, column-major 4×4.
pub fn mat4_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut r = [0.0f32; 16];
    for c in 0..4 {
        for row in 0..4 {
            r[c * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[c * 4 + k]).sum();
        }
    }
    r
}

/// The local-to-world matrix of an orientation (`origin`, `axis`),
/// column-major.
pub fn entity_matrix(origin: Vec3, axis: &[Vec3; 3]) -> [f32; 16] {
    let a = axis;
    [
        a[0][0], a[0][1], a[0][2], 0.0, a[1][0], a[1][1], a[1][2], 0.0, a[2][0], a[2][1], a[2][2], 0.0, origin[0], origin[1], origin[2], 1.0,
    ]
}

/// The sun shadow map's projection for one view. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowFit {
    /// World to shadow clip space (column-major): x and y in -1..1 over the
    /// map, z 0 at the sun's end to 1.
    pub view_proj: [f32; 16],
    /// Half the map's width, in world units.
    pub radius: f32,
    /// The depth range, in world units.
    pub depth: f32,
    /// World units per texel.
    pub texel: f32,
}

impl ShadowFit {
    /// The map for an eye at `origin` looking along `forward` with
    /// `tan_x`, `tan_y` the tangents of half its fields of view, covering
    /// `range` units, the sun towards `sun`, `size` texels wide.
    pub fn new(origin: Vec3, forward: Vec3, tan_x: f32, tan_y: f32, range: f32, sun: Vec3, size: u32) -> ShadowFit {
        // the bounding sphere of the frustum from the eye to `range`: the
        // centre on the axis where the eye and the far corners are equally
        // far, at most at the far plane
        let k = tan_x * tan_x + tan_y * tan_y;
        let c = (range * (1.0 + k) / 2.0).min(range);
        let r = c.max(((range - c) * (range - c) + range * range * k).sqrt());
        let r = (r / RADIUS_STEP).ceil() * RADIUS_STEP;
        let center = origin + forward.normalized().0 * c;

        // the light's axes, fixed in the world
        let z = sun.normalized().0;
        let up = if z[2].abs() < 0.99 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(1.0, 0.0, 0.0) };
        let x = up.cross(z).normalized().0;
        let y = z.cross(x);

        // the centre snapped to whole texels
        let texel = 2.0 * r / size as f32;
        let cx = (center.dot(x) / texel).floor() * texel;
        let cy = (center.dot(y) / texel).floor() * texel;
        let top = center.dot(z) + r + CASTER_REACH;
        let depth = 2.0 * r + CASTER_REACH;

        let view_proj = [
            x[0] / r, y[0] / r, -z[0] / depth, 0.0,
            x[1] / r, y[1] / r, -z[1] / depth, 0.0,
            x[2] / r, y[2] / r, -z[2] / depth, 0.0,
            -cx / r, -cy / r, top / depth, 1.0,
        ];
        ShadowFit { view_proj, radius: r, depth, texel }
    }

    /// The map coordinates of world point `p`: `(u, v, depth)`, u and v
    /// 0..1 over the map with v down (texture space), depth 0..1 from the
    /// sun's end.
    pub fn coord(&self, p: Vec3) -> [f32; 3] {
        let m = &self.view_proj;
        let x = m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12];
        let y = m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13];
        let z = m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14];
        [0.5 + 0.5 * x, 0.5 - 0.5 * y, z]
    }
}

/// Where a caster's shadow can fall: its bounding sphere's square in the
/// map (uv, with a margin for the filter) and its top (the depth of the
/// sphere's sun side). A receiver below the top inside the square may be
/// shadowed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Footprint {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub top: f32,
}

impl Footprint {
    /// Whether a receiver over `min`..`max` (uv) reaching down to depth
    /// `bottom` may be in this shadow.
    pub fn overlaps(&self, min: [f32; 2], max: [f32; 2], bottom: f32) -> bool {
        min[0] <= self.max[0] && max[0] >= self.min[0] && min[1] <= self.max[1] && max[1] >= self.min[1] && bottom >= self.top
    }
}

/// One depth-only draw into the shadow map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CasterDraw {
    /// Slot of [`Frame::uniforms`]: the light's matrix times the entity's.
    pub uniform: u32,
    pub tex: TexBinding,
    pub atest: AlphaTest,
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
}

/// The sun shadow of one recorded view.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowView {
    pub fit: ShadowFit,
    /// Unit vector towards the sun.
    pub sun: Vec3,
    /// The sun's luminance in lightmap texture units (before `N·L`).
    pub sun_tex: f32,
    /// The sun's luminance in light grid units.
    pub sun_grid: f32,
    pub footprints: Vec<Footprint>,
    pub casters: Vec<CasterDraw>,
    /// `r_sunShadows 2`: every receiver in range is drawn fully shadowed,
    /// showing the amount (the sun's share) instead of the shadows.
    pub debug: bool,
}

/// The sun shadows of a frame's recording ([`Frame::shadow`]).
#[derive(Debug, Default)]
pub struct ShadowRecording {
    pub views: Vec<ShadowView>,
    /// The view being recorded, if it has sun shadows.
    pub current: Option<usize>,
    /// The sun of the last world looked at, by its name (kept across
    /// recordings).
    sun_cache: Option<(String, Option<Sun>)>,
}

impl ShadowRecording {
    /// Empties the recording (the sun stays known).
    pub fn clear(&mut self) {
        self.views.clear();
        self.current = None;
    }

    fn sun(&mut self, tr: &TrRenderer, world: &World) -> Option<Sun> {
        if let Some((name, sun)) = &self.sun_cache
            && *name == world.name
        {
            return *sun;
        }
        let sun = find_sun(tr, world);
        self.sun_cache = Some((world.name.clone(), sun));
        sun
    }
}

/// The `q3map_sun` of the world's sky: of the first surface whose shader
/// has one.
pub fn find_sun(tr: &TrRenderer, world: &World) -> Option<Sun> {
    world.surfaces.iter().find_map(|s| tr.tr.shaders.get(s.shader).and_then(|sh| sh.sun)).filter(|s| s.direction.length() > 0.5)
}

/// Whether entity `e` casts a sun shadow in a view (`portal`: a portal or
/// mirror view, which draws `RF_THIRD_PERSON` entities); its bounding
/// sphere if so.
fn caster_sphere(tr: &TrRenderer, e: EntityRef, portal: bool) -> Option<(Vec3, f32)> {
    let EntityRef::Scene(_) = e else { return None };
    let ent = tr.entity(e);
    let fx = ent.e.renderfx;
    if ent.e.re_type != RT_MODEL || fx & (RF_FIRST_PERSON | RF_DEPTHHACK | RF_NOSHADOW) != 0 || (!portal && fx & RF_THIRD_PERSON != 0) {
        return None;
    }
    let ModelData::Mesh(lods) = &tr.r_get_model_by_handle(ent.e.h_model).data else { return None };
    let md3 = lods.first()?;
    let last = md3.frames.len().checked_sub(1)?;
    let (f, of) = (&md3.frames[(ent.e.frame.max(0) as usize).min(last)], &md3.frames[(ent.e.oldframe.max(0) as usize).min(last)]);
    let a = &ent.e.axis;
    let scale = a[0].length().max(a[1].length()).max(a[2].length()).max(1e-3);
    let lo = f.local_origin;
    let center = ent.e.origin + a[0] * lo[0] + a[1] * lo[1] + a[2] * lo[2];
    Some((center, f.radius.max(of.radius) * scale))
}

/// `RB_BeginDrawingView`'s hook (our extension): whether the view gets sun
/// shadows, its [`ShadowFit`] and caster footprints, and its
/// [`Op::ShadowMap`]. See the module docs.
pub fn begin_view(tr: &TrRenderer, frame: &mut Frame) {
    use q3_client::refapi::{RDF_HYPERSPACE, RDF_NOWORLDMODEL};
    frame.shadow.current = None;
    let level = lighting::settings().sun_shadows;
    if level == 0 || tr.back_end.refdef.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) != 0 {
        return;
    }
    let Some(world) = tr.tr.world.as_deref() else { return };
    let Some(sun) = frame.shadow.sun(tr, world) else { return };
    let vp = &tr.back_end.view_parms;
    let half = |fov: f32| (fov.to_radians() * 0.5).tan();
    let fit = ShadowFit::new(vp.ori.origin, vp.ori.axis[0], half(vp.fov_x), half(vp.fov_y), SHADOW_RANGE, sun.direction, SHADOW_MAP_SIZE);

    // the casters' footprints
    let rd = &tr.back_end.refdef;
    let margin = 4.0 / SHADOW_MAP_SIZE as f32;
    let mut footprints = Vec::new();
    for i in rd.first_entity..rd.first_entity + rd.num_entities {
        let Some((center, radius)) = caster_sphere(tr, EntityRef::Scene(i), vp.is_portal) else { continue };
        if vp.frustum.iter().any(|p| p.normal.dot(center) - p.dist < -radius) {
            continue; // not in the view: not drawn
        }
        let [u, v, z] = fit.coord(center);
        let ru = radius / (2.0 * fit.radius) + margin;
        let fp = Footprint { min: [u - ru, v - ru], max: [u + ru, v + ru], top: z - radius / fit.depth };
        if fp.overlaps([0.0; 2], [1.0; 2], 1.0) {
            footprints.push(fp);
        }
    }
    let debug = level == 2;
    if debug {
        // every receiver in the map
        footprints = vec![Footprint { min: [0.0; 2], max: [1.0; 2], top: f32::NEG_INFINITY }];
    }
    if footprints.is_empty() {
        return;
    }

    // the sun in the lightmaps' and the grid's units
    // (R_ColorShiftLightingBytes)
    let shift = tr.cvars.r_map_over_bright_bits.integer() - tr.tr.overbright_bits;
    let scale = 2f32.powi(shift.clamp(-8, 8));
    let lum = luminance(sun.light);
    let s = &mut frame.shadow;
    s.views.push(ShadowView {
        fit,
        sun: sun.direction.normalized().0,
        sun_tex: lum * scale / 255.0,
        sun_grid: lum * scale * tr.cvars.r_directed_scale.value(),
        footprints,
        casters: Vec::new(),
        debug,
    });
    s.current = Some(s.views.len() - 1);
    frame.ops.push(Op::ShadowMap(s.views.len() as u32 - 1));
}

/// The receiver geometry of a batch: per vertex its world position and
/// normal, its map coordinates and `N · sun`; the triangles that may be in
/// a caster's shadow into `hits`.
struct Receiver {
    world: Vec<Vec3>,
    normal: Vec<Vec3>,
    coords: Vec<[f32; 3]>,
    n_sun: Vec<f32>,
}

impl Receiver {
    fn new() -> Receiver {
        Receiver { world: Vec::new(), normal: Vec::new(), coords: Vec::new(), n_sun: Vec::new() }
    }

    /// Fills the per-vertex data of `tr.tess` (local to `tr.back_end.ori`)
    /// for `view`, with the normal offset `offset` (texels), and the
    /// triangles that face the sun somewhere and overlap a footprint into
    /// `hits`.
    fn build(&mut self, tr: &TrRenderer, view: &ShadowView, offset: f32, hits: &mut Vec<u32>) {
        let ori = tr.back_end.ori;
        let t = &*tr.tess;
        let nv = t.num_vertexes;
        let bias = DEPTH_BIAS / view.fit.depth;
        self.world.clear();
        self.normal.clear();
        self.coords.clear();
        self.n_sun.clear();
        for i in 0..nv {
            let p = t.xyz[i];
            let n = t.normal[i];
            let world = ori.origin + ori.axis[0] * p[0] + ori.axis[1] * p[1] + ori.axis[2] * p[2];
            let nw = (ori.axis[0] * n[0] + ori.axis[1] * n[1] + ori.axis[2] * n[2]).normalized().0;
            let [u, v, z] = view.fit.coord(world + nw * (offset * view.fit.texel));
            self.world.push(world);
            self.normal.push(nw);
            self.coords.push([u, v, z - bias]);
            self.n_sun.push(nw.dot(view.sun));
        }
        hits.clear();
        let ni = t.num_indexes.min(q3_renderer::SHADER_MAX_INDEXES);
        for tri in t.indexes[..ni].as_chunks::<3>().0 {
            let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if a >= nv || b >= nv || c >= nv {
                continue;
            }
            if self.n_sun[a] <= 0.0 && self.n_sun[b] <= 0.0 && self.n_sun[c] <= 0.0 {
                continue; // facing away from the sun: lit by none of it
            }
            let (pa, pb, pc) = (self.coords[a], self.coords[b], self.coords[c]);
            let min = [pa[0].min(pb[0]).min(pc[0]), pa[1].min(pb[1]).min(pc[1])];
            let max = [pa[0].max(pb[0]).max(pc[0]), pa[1].max(pb[1]).max(pc[1])];
            let bottom = pa[2].max(pb[2]).max(pc[2]);
            if view.footprints.iter().any(|f| f.overlaps(min, max, bottom)) {
                hits.extend_from_slice(tri);
            }
        }
    }
}

/// A receiver's map coordinates, or under `r_sunShadows 2` a depth of 2,
/// which shadow.wgsl takes as fully shadowed.
fn debug_coord(c: [f32; 3], debug: bool) -> [f32; 3] {
    if debug { [c[0], c[1], 2.0] } else { c }
}

thread_local! {
    static RECEIVER: std::cell::RefCell<Receiver> = std::cell::RefCell::new(Receiver::new());
}

impl WgpuTessSink {
    /// Records the batch's first stage, drawn with the vertexes at `base`
    /// and `indices` and texture `tex` under `state_bits`, as a sun shadow
    /// caster of the current view if its entity casts one (see the module
    /// docs).
    pub(crate) fn shadow_caster(&mut self, tr: &TrRenderer, frame: &mut Frame, base: i32, indices: (u32, u32), tex: TexBinding, state_bits: u32) {
        let Some(v) = frame.shadow.current else { return };
        if indices.1 == 0 || tr.tr.shaders[tr.tess.shader].sort > sort::SS_OPAQUE || !crate::stage::opaque_stage(state_bits) {
            return;
        }
        if caster_sphere(tr, tr.back_end.current_entity, tr.back_end.view_parms.is_portal).is_none() {
            return;
        }
        let ori = tr.back_end.ori;
        let m = mat4_mul(&frame.shadow.views[v].fit.view_proj, &entity_matrix(ori.origin, &ori.axis));
        let uniform = frame.push_uniform(DrawUniforms { modelview: m, projection: IDENTITY, clip_plane: [0.0; 4] });
        let atest = AlphaTest::from_state_bits(state_bits);
        frame.shadow.views[v].casters.push(CasterDraw { uniform, tex, atest, first_index: indices.0, index_count: indices.1, base_vertex: base });
    }

    /// The world receiver pass after an opaque lightmap stage, with
    /// `lightmap` sampled at `lm_tc(i)` for vertex `i`. See the module
    /// docs.
    pub(crate) fn shadow_receive_world(&mut self, tr: &mut TrRenderer, frame: &mut Frame, lightmap: TexBinding, lm_tc: &dyn Fn(&TrRenderer, usize) -> [f32; 2], cull: CullType, polygon_offset: bool) {
        let Some(v) = frame.shadow.current else { return };
        let view = &frame.shadow.views[v];
        let (sun, sun_tex, debug) = (view.sun, view.sun_tex, view.debug);
        RECEIVER.with(|r| {
            let mut r = r.borrow_mut();
            r.build(tr, view, NORMAL_OFFSET, &mut self.dlight_hit_indexes);
            if self.dlight_hit_indexes.is_empty() {
                return;
            }
            // whether the sun reaches the vertexes of those triangles
            let nv = tr.tess.num_vertexes;
            self.grid.clear();
            self.grid.resize(nv, ([0.0; 3], -1.0));
            let world = tr.tr.world.as_deref();
            for &i in &self.dlight_hit_indexes {
                let i = i as usize;
                if self.grid[i].1 < 0.0 {
                    let start = r.world[i] + r.normal[i] * VIS_OFFSET;
                    self.grid[i].1 = world.map_or(1.0, |w| sun_visibility(tr, w, start, sun));
                }
            }
            self.lit_vertices.clear();
            for i in 0..nv {
                let p = tr.tess.xyz[i];
                let s = sun_tex * r.n_sun[i].max(0.0);
                self.lit_vertices.push(LitVertex {
                    position: [p[0], p[1], p[2]],
                    tc0: lm_tc(tr, i),
                    tc1: [s, self.grid[i].1.max(0.0)],
                    normal: [0; 4],
                    light: debug_coord(r.coords[i], debug),
                    light_param: 0.0,
                    color: [0; 4],
                    view: [0.0; 3],
                });
            }
        });
        if self.dlight_hit_indexes.is_empty() {
            return;
        }
        let base = push_lit_vertices(frame, &self.lit_vertices);
        let indices = frame.push_indices(&self.dlight_hit_indexes);
        let k = key(tr, frame, GLS_DEPTHFUNC_EQUAL, cull, polygon_offset, TexEnv::None).with_lit(LitKey { pass: LitPass::ShadowWorld, ..LitKey::default() });
        frame.draw(k, lightmap, None, indices, base);
    }

    /// The model receiver pass after an opaque `rgbGen lightingDiffuse`
    /// stage of an entity. See the module docs.
    pub(crate) fn shadow_receive_model(&mut self, tr: &mut TrRenderer, frame: &mut Frame, cull: CullType, polygon_offset: bool) {
        let Some(v) = frame.shadow.current else { return };
        let view = &frame.shadow.views[v];
        let (sun, sun_grid, debug) = (view.sun, view.sun_grid, view.debug);
        let ent = *tr.entity(tr.back_end.current_entity);
        let (ambient, directed) = (luminance(ent.ambient_light), luminance(ent.directed_light));
        // lightDir is local (R_SetupEntityLighting); so is the sun here
        let a = &ent.e.axis;
        let sun_local = Vec3::new(sun.dot(a[0]), sun.dot(a[1]), sun.dot(a[2])).normalized().0;
        let ld = ent.light_dir;
        let align = ld.dot(sun_local);
        // does the sun reach the model (from its lighting origin)
        let origin = if ent.e.renderfx & RF_LIGHTING_ORIGIN != 0 { ent.e.lighting_origin } else { ent.e.origin };
        let vis = tr.tr.world.as_deref().map_or(1.0, |w| sun_visibility(tr, w, origin + Vec3::new(0.0, 0.0, VIS_OFFSET), sun));
        RECEIVER.with(|r| {
            let mut r = r.borrow_mut();
            r.build(tr, view, MODEL_NORMAL_OFFSET, &mut self.dlight_hit_indexes);
            if self.dlight_hit_indexes.is_empty() {
                return;
            }
            let t = &*tr.tess;
            self.lit_vertices.clear();
            for i in 0..t.num_vertexes {
                let p = t.xyz[i];
                let n = t.normal[i];
                let n_l = n[0] * ld[0] + n[1] * ld[1] + n[2] * ld[2];
                self.lit_vertices.push(LitVertex {
                    position: [p[0], p[1], p[2]],
                    tc0: [0.0; 2],
                    tc1: [0.0; 2],
                    normal: snorm_normal(n),
                    light: debug_coord(r.coords[i], debug),
                    light_param: model_sun_amount(ambient, directed, n_l, align, r.n_sun[i], vis, sun_grid),
                    color: [0; 4],
                    view: [0.0; 3],
                });
            }
        });
        if self.dlight_hit_indexes.is_empty() {
            return;
        }
        let white = bind(tr, frame, tr.tr.white_image);
        let base = push_lit_vertices(frame, &self.lit_vertices);
        let indices = frame.push_indices(&self.dlight_hit_indexes);
        let k = key(tr, frame, GLS_DEPTHFUNC_EQUAL, cull, polygon_offset, TexEnv::None).with_lit(LitKey { pass: LitPass::ShadowModel, ..LitKey::default() });
        frame.draw(k, white, None, indices, base);
    }
}

/// The shadow map on the GPU: the depth texture and the receivers' group 2
/// (it and a comparison sampler, `LessEqual`: lit where the receiver is no
/// deeper than the nearest caster).
pub struct ShadowTarget {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

impl ShadowTarget {
    pub fn new(device: &wgpu::Device, pipelines: &PipelineCache) -> ShadowTarget {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("q3 sun shadow map"),
            size: wgpu::Extent3d { width: SHADOW_MAP_SIZE, height: SHADOW_MAP_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("q3 sun shadow"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("q3 sun shadow map"),
            layout: pipelines.shadow_bind_group_layout(),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        ShadowTarget { _texture: texture, view, group }
    }

    /// Group 2 of the receivers.
    pub fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }

    /// Draws a view's shadow map: cleared to the far end, then `draws`
    /// (each caster with its pipeline and texture group) from the frame's
    /// buffers and uniform slots.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        draws: &[(CasterDraw, wgpu::RenderPipeline, wgpu::BindGroup)],
        uniform_group: &wgpu::BindGroup,
        uniform_stride: u64,
        vertices: &wgpu::Buffer,
        indices: &wgpu::Buffer,
    ) {
        let mut p = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("q3 sun shadow map"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if draws.is_empty() {
            return;
        }
        p.set_vertex_buffer(0, vertices.slice(..));
        p.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        let mut cur_atest = None;
        let mut cur_uniform = None;
        for (d, pipeline, group) in draws {
            if cur_atest != Some(d.atest) {
                cur_atest = Some(d.atest);
                p.set_pipeline(pipeline);
            }
            if cur_uniform != Some(d.uniform) {
                cur_uniform = Some(d.uniform);
                p.set_bind_group(0, uniform_group, &[(d.uniform as u64 * uniform_stride) as u32]);
            }
            p.set_bind_group(1, group, &[]);
            p.draw_indexed(d.first_index..d.first_index + d.index_count, d.base_vertex, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forward(yaw: f32, pitch: f32) -> Vec3 {
        let (y, p) = (yaw.to_radians(), pitch.to_radians());
        Vec3::new(y.cos() * p.cos(), y.sin() * p.cos(), -p.sin())
    }

    fn sun() -> Vec3 {
        // q3dm7's toxicskytim_dm8: 220 degrees, 40 up
        let (a, b) = (220f32.to_radians(), 40f32.to_radians());
        Vec3::new(a.cos() * b.cos(), a.sin() * b.cos(), b.sin())
    }

    /// The map covers the view frustum's first SHADOW_RANGE units (the
    /// eye and the far corners inside, with depth inside 0..1) for any
    /// view direction, and the sun side is depth 0.
    #[test]
    fn fit_covers_the_frustum() {
        let (tx, ty) = ((45f32).to_radians().tan(), (36.87f32).to_radians().tan());
        let origin = Vec3::new(-700.0, 1300.0, 200.0);
        for (yaw, pitch) in [(0.0, 0.0), (90.0, 30.0), (217.0, -60.0), (300.0, 89.0)] {
            let f = forward(yaw, pitch);
            let fit = ShadowFit::new(origin, f, tx, ty, SHADOW_RANGE, sun(), SHADOW_MAP_SIZE);
            let up = if f[2].abs() < 0.99 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(1.0, 0.0, 0.0) };
            let right = f.cross(up).normalized().0;
            let up = right.cross(f);
            let mut corners = vec![origin];
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    let d = SHADOW_RANGE;
                    corners.push(origin + f * d + right * (sx * tx * d) + up * (sy * ty * d));
                }
            }
            for c in corners {
                let [u, v, z] = fit.coord(c);
                assert!((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v), "yaw {yaw} pitch {pitch}: {c:?} at {u} {v}");
                assert!(z > 0.0 && z < 1.0, "depth {z}");
            }
            // towards the sun is nearer
            let [_, _, z0] = fit.coord(origin);
            let [_, _, z1] = fit.coord(origin + sun() * 100.0);
            assert!((z0 - z1 - 100.0 / fit.depth).abs() < 1e-4);
            // the size depends only on the field of view
            assert_eq!(fit.radius, ShadowFit::new(origin, forward(0.0, 0.0), tx, ty, SHADOW_RANGE, sun(), SHADOW_MAP_SIZE).radius);
            assert!((fit.texel - 2.0 * fit.radius / SHADOW_MAP_SIZE as f32).abs() < 1e-5);
        }
    }

    /// Texel snapping: as the eye moves or turns, a fixed world point
    /// moves across the map by whole texels only.
    #[test]
    fn fit_snaps_to_texels() {
        let (tx, ty) = (1.0, 0.75);
        let point = Vec3::new(130.0, -250.0, 40.0);
        let n = SHADOW_MAP_SIZE as f64;
        let base = ShadowFit::new(Vec3::new(0.0, 0.0, 64.0), forward(10.0, 0.0), tx, ty, SHADOW_RANGE, sun(), SHADOW_MAP_SIZE);
        let [u0, v0, _] = base.coord(point);
        let mut moved = 0;
        for i in 1..40 {
            let origin = Vec3::new(i as f32 * 3.7, i as f32 * -1.3, 64.0 + i as f32 * 0.5);
            let fit = ShadowFit::new(origin, forward(10.0 + i as f32 * 4.0, i as f32 - 20.0), tx, ty, SHADOW_RANGE, sun(), SHADOW_MAP_SIZE);
            let [u, v, _] = fit.coord(point);
            for d in [(u - u0) as f64 * n, (v - v0) as f64 * n] {
                assert!((d - d.round()).abs() < 0.02, "moved by {d} texels");
                moved += (d.round() != 0.0) as i32;
            }
        }
        assert!(moved > 0);
    }

    #[test]
    fn pcf_weights() {
        let sum: f32 = PCF_WEIGHTS.iter().flatten().sum();
        assert!((sum - 1.0).abs() < 1e-6);
        for y in 0..3 {
            for x in 0..3 {
                // symmetric, separable tent (1 2 1) x (1 2 1), as shadow.wgsl
                assert_eq!(PCF_WEIGHTS[y][x], PCF_WEIGHTS[x][y]);
                assert_eq!(PCF_WEIGHTS[y][x], PCF_WEIGHTS[2 - y][2 - x]);
                let w = |i: i32| (2 - (i - 1).abs()) as f32;
                assert_eq!(PCF_WEIGHTS[y][x], w(x as i32) * w(y as i32) / 16.0);
            }
        }
        assert!(PCF_WEIGHTS[1][1] > PCF_WEIGHTS[0][1] && PCF_WEIGHTS[0][1] > PCF_WEIGHTS[0][0]);
    }

    #[test]
    fn sun_amounts() {
        // sun-lit outdoors: the sun's share of the lightmap
        assert!((world_sun_amount(0.5, 0.4, 1.0) - 0.8).abs() < 1e-6);
        // the lightmap is all sun: everything goes (MAX_SHADOW caps it later)
        assert_eq!(world_sun_amount(0.4, 0.4, 1.0), 1.0);
        // in a baked shadow (darker than the sun alone): nothing more
        assert_eq!(world_sun_amount(0.15, 0.4, 1.0), 0.0);
        // indoors, the grid sees no sun: nothing, however bright
        assert_eq!(world_sun_amount(0.9, 0.4, 0.0), 0.0);
        // facing away from the sun
        assert_eq!(world_sun_amount(0.5, 0.0, 1.0), 0.0);
        // models: aligned directed sun light, lit and facing the sun
        let lit = model_sun_amount(40.0, 100.0, 1.0, 1.0, 1.0, 1.0, 100.0);
        assert!((lit - 100.0 / 140.0).abs() < 1e-5);
        // no more than the sun's intensity counts as sun
        assert!((model_sun_amount(40.0, 100.0, 1.0, 1.0, 1.0, 1.0, 50.0) - 50.0 / 140.0).abs() < 1e-5);
        assert_eq!(model_sun_amount(40.0, 100.0, 1.0, -0.5, 1.0, 1.0, 100.0), 0.0);
        assert_eq!(model_sun_amount(40.0, 100.0, 1.0, 1.0, -0.1, 1.0, 100.0), 0.0);
        // in the shade of the world
        assert_eq!(model_sun_amount(40.0, 100.0, 1.0, 1.0, 1.0, 0.0, 100.0), 0.0);
    }

    /// The pipelines on a headless device (skipped without one): a caster
    /// over the left half of the map shadows the left half of a model
    /// receiver by its amount, and leaves the right half alone.
    mod gpu {
        use std::sync::Arc;

        use q3_renderer::{CullType, GLS_DEPTHMASK_TRUE};
        use wgpu::util::DeviceExt;

        use super::super::*;
        use crate::pipelines::*;

        const W: u32 = 32;

        fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
            device.on_uncaptured_error(Arc::new(|e| panic!("wgpu: {e}")));
            Some((device, queue))
        }

        #[test]
        fn caster_shadows_receiver() {
            let Some((device, queue)) = device() else { return };
            let targets = TargetFormats { color: wgpu::TextureFormat::Rgba8Unorm, sample_count: 1, depth: Some(wgpu::TextureFormat::Depth24PlusStencil8) };
            let mut cache = PipelineCache::new(&device, PolygonOffset::default());
            let shadow = ShadowTarget::new(&device, &cache);
            for atest in [AlphaTest::None, AlphaTest::Gt0, AlphaTest::Lt80, AlphaTest::Ge80] {
                cache.caster(&device, atest);
            }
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

            // vertexes: the caster (left half of the map at depth 0.3),
            // the scene quad, then the receiver's lit vertexes (from slot 8)
            let q = |x0: f32, x1: f32, z: f32| [[x0, -1.0, z], [x1, -1.0, z], [x1, 1.0, z], [x0, 1.0, z]];
            let mut verts: Vec<StageVertex> = q(-1.0, 0.0, 0.3).iter().chain(&q(-1.0, 1.0, 0.5)).map(|&p| StageVertex { position: p, color: [255; 4], ..Default::default() }).collect();
            let uv = [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
            let lit: Vec<LitVertex> =
                (0..4).map(|i| LitVertex { position: q(-1.0, 1.0, 0.5)[i], light: [uv[i][0], uv[i][1], 0.5], light_param: 0.8, ..Default::default() }).collect();
            verts.extend_from_slice(bytemuck::cast_slice(&lit));
            let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&verts), usage: wgpu::BufferUsages::VERTEX });
            let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&[0u32, 1, 2, 0, 2, 3]),
                usage: wgpu::BufferUsages::INDEX,
            });
            let u = DrawUniforms { modelview: IDENTITY, projection: IDENTITY, clip_plane: [0.0; 4] };
            let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::bytes_of(&u), usage: wgpu::BufferUsages::UNIFORM });
            let ugroup = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: cache.view_bind_group_layout(),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ubuf, offset: 0, size: std::num::NonZeroU64::new(DRAW_UNIFORMS_SIZE) }),
                }],
            });

            let mut e = device.create_command_encoder(&Default::default());
            let tex = TexBinding { image: 0, sampler: SamplerKey::default() };
            let caster = CasterDraw { uniform: 0, tex, atest: AlphaTest::Gt0, first_index: 0, index_count: 6, base_vertex: 0 };
            shadow.encode(&mut e, &[(caster, cache.caster(&device, AlphaTest::Gt0).clone(), tex_group.clone())], &ugroup, 0, &vbuf, &ibuf);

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
            let stage = cache.get(&device, PipelineKey::new(GLS_DEPTHMASK_TRUE, CullType::TwoSided, false, false, TexEnv::None, false, targets)).clone();
            let receive_key = PipelineKey::new(q3_renderer::GLS_DEPTHFUNC_EQUAL, CullType::TwoSided, false, false, TexEnv::None, false, targets)
                .with_lit(LitKey { pass: LitPass::ShadowModel, ..LitKey::default() });
            let receive = cache.get(&device, receive_key).clone();
            // the world variant compiles too
            cache.get(&device, receive_key.with_lit(LitKey { pass: LitPass::ShadowWorld, ..LitKey::default() }));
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
                p.set_bind_group(0, &ugroup, &[0]);
                p.set_bind_group(1, &tex_group, &[]);
                p.set_pipeline(&stage);
                p.draw_indexed(0..6, 4, 0..1);
                p.set_pipeline(&receive);
                p.set_bind_group(2, shadow.group(), &[]);
                // lit vertex 4 = stage slot 8
                p.draw_indexed(0..6, 4, 0..1);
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
            let (y, shaded, lit) = (W / 2, red(W / 4, W / 2), red(3 * W / 4, W / 2));
            // 1 - 0.8: about 51 (the receiver's depth 0.5 is below the caster's 0.3)
            assert!((40..=62).contains(&shaded), "shadowed: {shaded} (row {y})");
            assert_eq!(lit, 255);
        }
    }

    #[test]
    fn footprints_and_matrices() {
        let f = Footprint { min: [0.4, 0.4], max: [0.6, 0.6], top: 0.3 };
        assert!(f.overlaps([0.5, 0.5], [0.7, 0.7], 0.5));
        assert!(!f.overlaps([0.5, 0.5], [0.7, 0.7], 0.2), "above the caster");
        assert!(!f.overlaps([0.61, 0.0], [0.9, 1.0], 0.9));
        let e = entity_matrix(Vec3::new(1.0, 2.0, 3.0), &[Vec3::new(0.0, 1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)]);
        assert_eq!(mat4_mul(&IDENTITY, &e), e);
        let fit = ShadowFit::new(Vec3::ZERO, forward(0.0, 0.0), 1.0, 1.0, 1000.0, sun(), 1024);
        let m = mat4_mul(&fit.view_proj, &e);
        // local (1, 0, 0) is world (1, 3, 3)
        let x = m[0] + m[12];
        let y = m[1] + m[13];
        let [u, v, _] = fit.coord(Vec3::new(1.0, 3.0, 3.0));
        assert!((0.5 + 0.5 * x - u).abs() < 1e-5 && (0.5 - 0.5 * y - v).abs() < 1e-5);
    }
}
