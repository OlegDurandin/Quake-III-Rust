//! Bounced static light (our extension): the light the map's lights put
//! on its walls, reflected once or twice more onto the other walls, and
//! baked into the lightmaps, the vertex colours and the light grid when
//! the map is loaded.
//!
//! Retail q3map lights each lightmap texel only from the lights and the
//! sky it sees directly (the radiosity of Quake 2's qrad3 was left out;
//! q3map2 brought it back as `-bounce`). A corridor next to a lit hall
//! stays as dark as its own lights leave it, whatever the hall's walls
//! throw into it. This puts that light in, the way `-bounce` does, from
//! the lightmaps the map already has:
//!
//! - every texel of a lightmapped surface (rasterised from its triangles
//!   in lightmap space) sends `rays` cosine-weighted rays into the world
//!   ([`Bvh`]: the opaque, solid surfaces of the world model);
//! - where a ray hits, the light there (the hit surface's lightmap, or
//!   its vertex colours) times the hit shader's colour (the mean of its
//!   texture, [`crate::Image::average`]) comes back along it; their mean
//!   is the texel's bounced light, smoothed within its lightmap block and
//!   added to it;
//! - a second bounce does the same with the light of the first added;
//! - the vertex-lit surfaces (misc_models) get it per vertex, and the
//!   light grid (models, players) a mean over the sphere, in its ambient
//!   part.
//!
//! The sums are in linear light: the renderer multiplies texture and
//! lightmap bytes and the picture decodes the product with a gamma of
//! about 2.2, so a byte `b` of either stands for `(b / 255)^2.2`, and a
//! lightmap byte of the map for `b * 2^mapOverBrightBits / 255` before
//! that. Rays that hit the back of a surface (texels whose centre is
//! inside a neighbouring wall) don't count; a texel with mostly those
//! takes its neighbours' light. Rays that leave the world bring nothing:
//! the sky's own light is in the lightmaps already.
//!
//! Done on every core; `r_lightBounce` of the `next` renderer asks for it
//! ([`crate::Backend::light_bounce`]).

use std::sync::atomic::{AtomicUsize, Ordering};

use q3_shared::surfaceflags::{SURF_NODRAW, SURF_SKY};

use crate::lightmap_upsample::{Block, PAGE};
use crate::{CullType, GLS_ATEST_BITS, Image, Shader, SurfaceData, TexCoordGen, World, sort};

/// The gamma the picture decodes the colours with.
const GAMMA: f32 = 2.2;
/// How far a bounce ray goes, in world units.
const REACH: f32 = 4096.0;
/// The colour of a shader without a texture of its own (mid grey).
const GREY: f32 = 0.5;
/// The radius, in texels, of the box that smooths the bounced light.
const BLUR: isize = 2;

/// What [`bake`] is asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BounceParams {
    /// How many times the light is reflected (1 or more).
    pub bounces: u32,
    /// What the bounced light is multiplied by (1 physically).
    pub scale: f32,
    /// Rays per lightmap texel and light grid point (vertices take 4
    /// times more, they are few).
    pub rays: u32,
}

impl Default for BounceParams {
    fn default() -> Self {
        BounceParams { bounces: 2, scale: 1.0, rays: 64 }
    }
}

/// The map [`bake`] reads.
pub struct BounceInput<'a> {
    pub world: &'a World,
    pub shaders: &'a [Shader],
    pub images: &'a [Image],
    /// The lightmaps lump: `PAGE` x `PAGE` RGB pages as q3map wrote them.
    pub lightmaps: &'a [u8],
    /// The lightmap blocks of the surfaces on each page.
    pub blocks: &'a [Vec<Block>],
    /// `r_mapOverBrightBits` and `tr.overbrightBits`.
    pub map_over_bright_bits: i32,
    pub overbright_bits: i32,
}

/// What [`bake`] makes.
#[derive(Debug, Default)]
pub struct BounceOutput {
    /// Each page, RGBA as `R_LoadLightmaps` makes it (shifted by the
    /// overbright bits).
    pub pages: Vec<Vec<u8>>,
    /// New vertex colours (shifted) of vertex-lit surfaces: surface
    /// index, a colour per vertex.
    pub vertex_colors: Vec<(usize, Vec<[u8; 3]>)>,
    /// The light grid with the bounce in its ambient part, if the map
    /// has one.
    pub grid: Option<Vec<u8>>,
    /// Lightmap texels, vertices and grid points traced, and rays cast.
    pub texels: usize,
    pub vertices: usize,
    pub grid_points: usize,
    pub rays: u64,
}

type Rgb = [f32; 3];

fn add(a: Rgb, b: Rgb) -> Rgb {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: Rgb, k: f32) -> Rgb {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn mul(a: Rgb, b: Rgb) -> Rgb {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { scale(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}

/// A lighting byte shifted by `bits` overbright bits, as linear light.
pub fn byte_to_linear(b: f32, bits: i32) -> f32 {
    (b * (1 << bits.clamp(0, 8)) as f32 / 255.0).powf(GAMMA)
}

/// Linear light as RGB bytes for `bits` overbright bits, normalised by
/// colour as `R_ColorShiftLightingBytes` (the brightest channel at most
/// 255, the hue kept).
pub fn linear_to_bytes(c: Rgb, bits: i32) -> [u8; 3] {
    let k = 255.0 / (1 << bits.clamp(0, 8)) as f32;
    let g = c.map(|v| v.max(0.0).powf(1.0 / GAMMA) * k);
    let max = g[0].max(g[1]).max(g[2]);
    let n = if max > 255.0 { 255.0 / max } else { 1.0 };
    g.map(|v| (v * n).round().clamp(0.0, 255.0) as u8)
}

/// The colour of a shader for the light it reflects: the mean of the
/// texture of its first stage that is not the lightmap or an environment
/// map, in linear light; grey without one.
pub fn shader_albedo(shader: &Shader, images: &[Image]) -> Rgb {
    for stage in &shader.stages {
        let b = &stage.bundle[0];
        if b.is_lightmap || b.tc_gen == TexCoordGen::EnvironmentMapped {
            continue;
        }
        if let Some(img) = b.image[0].and_then(|i| images.get(i)) {
            return img.average;
        }
    }
    [GREY.powf(GAMMA); 3]
}

// ===========================================================================
// the triangles
// ===========================================================================

/// Where a triangle's light comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Source {
    /// A lightmap page; the vertices' lightmap coordinates.
    Page(usize, [[f32; 2]; 3]),
    /// Vertex colours: the vertices' indexes in [`Scene::vertex_light`].
    Vertex([usize; 3]),
}

/// A triangle rays can hit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tri {
    p0: [f32; 3],
    e1: [f32; 3],
    e2: [f32; 3],
    /// The side it is lit on (unit), or `None` if both sides are.
    front: Option<[f32; 3]>,
    albedo: Rgb,
    source: Source,
}

/// A vertex of a surface.
#[derive(Debug, Clone, Copy, Default)]
struct Vert {
    pos: [f32; 3],
    normal: [f32; 3],
    lm: [f32; 2],
    color: [u8; 3],
}

/// The vertices and triangles of a world surface.
fn surface_geometry(data: &SurfaceData) -> Option<(Vec<Vert>, Vec<[usize; 3]>)> {
    let tris = |idx: &[i32], n: usize| -> Vec<[usize; 3]> {
        idx.as_chunks::<3>()
            .0
            .iter()
            .filter(|t| t.iter().all(|&i| i >= 0 && (i as usize) < n))
            .map(|t| [t[0] as usize, t[1] as usize, t[2] as usize])
            .collect()
    };
    match data {
        SurfaceData::Face(f) => {
            let n = [f.plane.normal[0], f.plane.normal[1], f.plane.normal[2]];
            let verts: Vec<Vert> = f.points.iter().map(|p| Vert { pos: [p[0], p[1], p[2]], normal: n, lm: [p[5], p[6]], color: p[7].to_ne_bytes()[..3].try_into().unwrap_or([0; 3]) }).collect();
            let t = tris(&f.indices, verts.len());
            Some((verts, t))
        }
        SurfaceData::Grid(g) => {
            if g.width < 2 || g.height < 2 || g.verts.len() < g.width * g.height {
                return None;
            }
            let verts: Vec<Vert> = g.verts[..g.width * g.height].iter().map(|v| Vert { pos: [v.xyz[0], v.xyz[1], v.xyz[2]], normal: [v.normal[0], v.normal[1], v.normal[2]], lm: v.lightmap, color: [v.color[0], v.color[1], v.color[2]] }).collect();
            let mut t = Vec::with_capacity((g.width - 1) * (g.height - 1) * 2);
            for y in 0..g.height - 1 {
                for x in 0..g.width - 1 {
                    let i = y * g.width + x;
                    let (r, d) = (i + 1, i + g.width);
                    t.push([i, d, r]);
                    t.push([r, d, d + 1]);
                }
            }
            Some((verts, t))
        }
        SurfaceData::Triangles(s) => {
            let verts: Vec<Vert> = s.verts.iter().map(|v| Vert { pos: [v.xyz[0], v.xyz[1], v.xyz[2]], normal: [v.normal[0], v.normal[1], v.normal[2]], lm: v.lightmap, color: [v.color[0], v.color[1], v.color[2]] }).collect();
            let t = tris(&s.indexes, verts.len());
            Some((verts, t))
        }
        _ => None,
    }
}

/// Whether a shader's surface stops and reflects light: opaque, drawn,
/// not sky, not alpha-tested (grates let it through).
fn solid(shader: &Shader) -> bool {
    !shader.is_sky
        && shader.sort <= sort::SS_OPAQUE
        && shader.surface_flags & (SURF_SKY | SURF_NODRAW) == 0
        && !shader.stages.iter().any(|s| s.state_bits & GLS_ATEST_BITS != 0)
}

// ===========================================================================
// the bounding volume hierarchy
// ===========================================================================

#[derive(Debug, Clone, Copy)]
struct Node {
    min: [f32; 3],
    max: [f32; 3],
    /// The first child (the second follows it), or the first triangle of
    /// a leaf.
    first: u32,
    /// Triangles of a leaf; 0 for an inner node.
    count: u32,
}

/// A bounding volume hierarchy over triangles (binned SAH).
pub(crate) struct Bvh {
    nodes: Vec<Node>,
    tris: Vec<Tri>,
}

/// A ray's nearest hit: the triangle, its barycentrics and distance.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hit {
    tri: usize,
    u: f32,
    v: f32,
    pub(crate) t: f32,
}

const BINS: usize = 12;
const LEAF: usize = 4;

impl Bvh {
    pub(crate) fn new(mut tris: Vec<Tri>) -> Bvh {
        let mut nodes = Vec::with_capacity(tris.len() / 2 + 1);
        if tris.is_empty() {
            return Bvh { nodes, tris };
        }
        let bounds = |t: &Tri| {
            let p1 = add(t.p0, t.e1);
            let p2 = add(t.p0, t.e2);
            let lo = std::array::from_fn(|i| t.p0[i].min(p1[i]).min(p2[i]));
            let hi = std::array::from_fn(|i| t.p0[i].max(p1[i]).max(p2[i]));
            (lo, hi)
        };
        let mut boxes: Vec<([f32; 3], [f32; 3])> = tris.iter().map(bounds).collect();
        nodes.push(Node { min: [0.0; 3], max: [0.0; 3], first: 0, count: tris.len() as u32 });
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            let (first, count) = (nodes[n].first as usize, nodes[n].count as usize);
            let range = first..first + count;
            let mut lo = [f32::MAX; 3];
            let mut hi = [f32::MIN; 3];
            let mut clo = [f32::MAX; 3];
            let mut chi = [f32::MIN; 3];
            for (bl, bh) in &boxes[range.clone()] {
                for i in 0..3 {
                    lo[i] = lo[i].min(bl[i]);
                    hi[i] = hi[i].max(bh[i]);
                    let c = (bl[i] + bh[i]) * 0.5;
                    clo[i] = clo[i].min(c);
                    chi[i] = chi[i].max(c);
                }
            }
            nodes[n].min = lo;
            nodes[n].max = hi;
            if count <= LEAF {
                continue;
            }
            let axis = (0..3).max_by(|&a, &b| (chi[a] - clo[a]).total_cmp(&(chi[b] - clo[b]))).unwrap_or(0);
            let extent = chi[axis] - clo[axis];
            if extent <= 1e-6 {
                continue;
            }
            // the cheapest split by the surface area heuristic
            let bin_of = |b: &([f32; 3], [f32; 3])| (((b.0[axis] + b.1[axis]) * 0.5 - clo[axis]) / extent * BINS as f32).clamp(0.0, BINS as f32 - 1.0) as usize;
            let mut bins = [([f32::MAX; 3], [f32::MIN; 3], 0usize); BINS];
            for b in &boxes[range.clone()] {
                let k = bin_of(b);
                for i in 0..3 {
                    bins[k].0[i] = bins[k].0[i].min(b.0[i]);
                    bins[k].1[i] = bins[k].1[i].max(b.1[i]);
                }
                bins[k].2 += 1;
            }
            let area = |lo: [f32; 3], hi: [f32; 3]| {
                let d = sub3(hi, lo);
                if d[0] < 0.0 { 0.0 } else { d[0] * d[1] + d[1] * d[2] + d[2] * d[0] }
            };
            let sweep = |iter: &mut dyn Iterator<Item = usize>| -> Vec<(f32, usize)> {
                let (mut l, mut h, mut c) = ([f32::MAX; 3], [f32::MIN; 3], 0);
                iter.map(|k| {
                    for i in 0..3 {
                        l[i] = l[i].min(bins[k].0[i]);
                        h[i] = h[i].max(bins[k].1[i]);
                    }
                    c += bins[k].2;
                    (area(l, h), c)
                })
                .collect()
            };
            let left = sweep(&mut (0..BINS - 1));
            let right = sweep(&mut (1..BINS).rev());
            let mut best = (f32::MAX, 0);
            for s in 0..BINS - 1 {
                let (la, lc) = left[s];
                let (ra, rc) = right[BINS - 2 - s];
                let cost = la * lc as f32 + ra * rc as f32;
                if lc > 0 && rc > 0 && cost < best.0 {
                    best = (cost, s);
                }
            }
            if best.0 == f32::MAX || best.0 >= area(lo, hi) * count as f32 {
                continue;
            }
            // partition: bins 0..=split to the left
            let (mut i, mut j) = (first, first + count);
            while i < j {
                if bin_of(&boxes[i]) <= best.1 {
                    i += 1;
                } else {
                    j -= 1;
                    boxes.swap(i, j);
                    tris.swap(i, j);
                }
            }
            let left_count = i - first;
            if left_count == 0 || left_count == count {
                continue;
            }
            let l = nodes.len();
            nodes.push(Node { min: [0.0; 3], max: [0.0; 3], first: first as u32, count: left_count as u32 });
            nodes.push(Node { min: [0.0; 3], max: [0.0; 3], first: i as u32, count: (count - left_count) as u32 });
            nodes[n].first = l as u32;
            nodes[n].count = 0;
            stack.push(l);
            stack.push(l + 1);
        }
        Bvh { nodes, tris }
    }

    /// Where the ray from `o` along unit `d` first hits, within `tmax`.
    pub(crate) fn intersect(&self, o: [f32; 3], d: [f32; 3], tmax: f32) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = d.map(|v| if v.abs() > 1e-12 { 1.0 / v } else { 1e12f32.copysign(v) });
        let slab = |n: &Node, best: f32| -> Option<f32> {
            let mut t0 = 0.0f32;
            let mut t1 = best;
            for i in 0..3 {
                let a = (n.min[i] - o[i]) * inv[i];
                let b = (n.max[i] - o[i]) * inv[i];
                t0 = t0.max(a.min(b));
                t1 = t1.min(a.max(b));
            }
            (t0 <= t1).then_some(t0)
        };
        let mut best = tmax;
        let mut hit = None;
        let mut stack = [0u32; 64];
        let mut sp = 0;
        slab(&self.nodes[0], best)?;
        stack[sp] = 0;
        sp += 1;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if n.count > 0 {
                for k in n.first as usize..(n.first + n.count) as usize {
                    let t = &self.tris[k];
                    let p = cross(d, t.e2);
                    let det = dot(t.e1, p);
                    if det.abs() < 1e-9 {
                        continue;
                    }
                    let id = 1.0 / det;
                    let s = sub3(o, t.p0);
                    let u = dot(s, p) * id;
                    if !(0.0..=1.0).contains(&u) {
                        continue;
                    }
                    let q = cross(s, t.e1);
                    let v = dot(d, q) * id;
                    if v < 0.0 || u + v > 1.0 {
                        continue;
                    }
                    let dist = dot(t.e2, q) * id;
                    if dist > 1e-3 && dist < best {
                        best = dist;
                        hit = Some(Hit { tri: k, u, v, t: dist });
                    }
                }
                continue;
            }
            let (a, b) = (n.first as usize, n.first as usize + 1);
            let ta = slab(&self.nodes[a], best);
            let tb = slab(&self.nodes[b], best);
            // the nearer child is taken first (pushed last)
            let order = match (ta, tb) {
                (Some(x), Some(y)) if x <= y => [Some(b), Some(a)],
                (Some(_), Some(_)) => [Some(a), Some(b)],
                (Some(_), None) => [None, Some(a)],
                (None, Some(_)) => [None, Some(b)],
                (None, None) => [None, None],
            };
            for c in order.into_iter().flatten() {
                if sp < stack.len() {
                    stack[sp] = c as u32;
                    sp += 1;
                }
            }
        }
        hit
    }
}

impl Bvh {
    /// Whether hit `h` of a ray along `d` is on the back of its surface
    /// (one-sided surfaces only).
    pub(crate) fn back(&self, h: &Hit, d: [f32; 3]) -> bool {
        self.tris[h.tri].front.is_some_and(|f| dot(f, d) > 0.0)
    }
}

/// The solid surfaces of the world model (as [`bake`] traces against),
/// for geometric queries.
pub(crate) fn solid_bvh(world: &World, shaders: &[Shader]) -> Bvh {
    let range = world.bmodels.first().map_or(0..world.surfaces.len(), |b| b.first_surface..b.first_surface + b.num_surfaces);
    let mut tris = Vec::new();
    for surf in world.surfaces.get(range).unwrap_or(&[]) {
        let Some(shader) = shaders.get(surf.shader).filter(|s| solid(s)) else { continue };
        let Some((verts, vtris)) = surface_geometry(&surf.data) else { continue };
        let two_sided = shader.cull_type == CullType::TwoSided;
        for t in &vtris {
            let v = t.map(|i| verts[i]);
            let e1 = sub3(v[1].pos, v[0].pos);
            let e2 = sub3(v[2].pos, v[0].pos);
            let wound = cross(e1, e2);
            if dot(wound, wound) < 1e-8 {
                continue;
            }
            let n = add(add(v[0].normal, v[1].normal), v[2].normal);
            let wound = normalize(wound);
            let front = (!two_sided).then(|| if dot(wound, n) < 0.0 { scale(wound, -1.0) } else { wound });
            tris.push(Tri { p0: v[0].pos, e1, e2, front, albedo: [0.0; 3], source: Source::Vertex([0; 3]) });
        }
    }
    Bvh::new(tris)
}

// ===========================================================================
// the scene and the gathering
// ===========================================================================

/// A lightmap texel to gather for.
#[derive(Debug, Clone, Copy)]
struct Texel {
    page: usize,
    /// `y * PAGE + x`.
    index: usize,
    pos: [f32; 3],
    normal: [f32; 3],
}

/// A vertex-lit vertex to gather for: surface, vertex in it.
#[derive(Debug, Clone, Copy)]
struct VertexReceiver {
    surface: usize,
    vertex: usize,
    pos: [f32; 3],
    normal: [f32; 3],
}

struct Scene {
    bvh: Bvh,
    /// The light of each page texel (linear): direct, and with the bounce
    /// so far.
    direct: Vec<Vec<Rgb>>,
    total: Vec<Vec<Rgb>>,
    /// The light of each vertex-lit vertex the same way, in the order of
    /// `vertex_receivers`.
    vertex_direct: Vec<Rgb>,
    vertex_light: Vec<Rgb>,
}

/// A low-discrepancy pair for ray `k` of `n`, turned by a per-receiver
/// offset `h` (stratified on a grid, Cranley-Patterson rotation).
fn sample(k: u32, n: u32, h: [f32; 2]) -> [f32; 2] {
    let cols = (n as f32).sqrt().ceil().max(1.0) as u32;
    let rows = n.div_ceil(cols);
    let u = ((k % cols) as f32 + 0.5) / cols as f32 + h[0];
    let v = ((k / cols) as f32 + 0.5) / rows as f32 + h[1];
    [u.fract(), v.fract()]
}

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn offsets(id: u32) -> [f32; 2] {
    let a = hash(id.wrapping_mul(2).wrapping_add(0x9e37_79b9));
    let b = hash(a ^ 0x85eb_ca6b);
    [a as f32 / u32::MAX as f32, b as f32 / u32::MAX as f32]
}

/// An orthonormal basis about unit `n`.
fn basis(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let up = if n[2].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let t = normalize(cross(up, n));
    (t, cross(n, t))
}

impl Scene {
    /// The light at a hit, before the hit surface's colour.
    fn light_at(&self, h: &Hit) -> Rgb {
        let t = &self.bvh.tris[h.tri];
        let w = 1.0 - h.u - h.v;
        match t.source {
            Source::Page(page, lm) => {
                let s = (lm[0][0] * w + lm[1][0] * h.u + lm[2][0] * h.v) * PAGE as f32 - 0.5;
                let r = (lm[0][1] * w + lm[1][1] * h.u + lm[2][1] * h.v) * PAGE as f32 - 0.5;
                bilinear(&self.total[page], s, r)
            }
            Source::Vertex(v) => add(add(scale(self.vertex_light[v[0]], w), scale(self.vertex_light[v[1]], h.u)), scale(self.vertex_light[v[2]], h.v)),
        }
    }

    /// The mean light reflected onto a point from `n` directions: about
    /// `normal` cosine-weighted, or over the whole sphere if `None`.
    /// `None` if most rays hit the back of a surface (the point is
    /// inside a wall). Also the rays cast.
    fn gather(&self, pos: [f32; 3], normal: Option<[f32; 3]>, n: u32, id: u32) -> Option<Rgb> {
        let h = offsets(id);
        let (n0, (t, b)) = match normal {
            Some(nn) => (nn, basis(nn)),
            None => ([0.0, 0.0, 1.0], ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
        };
        let origin = add(pos, scale(n0, if normal.is_some() { 1.0 } else { 0.0 }));
        let mut sum = [0.0; 3];
        let mut valid = 0u32;
        for k in 0..n {
            let [x1, x2] = sample(k, n, h);
            let phi = std::f32::consts::TAU * x2;
            let d = match normal {
                Some(nn) => {
                    let r = x1.sqrt();
                    normalize(add(add(scale(t, r * phi.cos()), scale(b, r * phi.sin())), scale(nn, (1.0 - x1).max(0.0).sqrt())))
                }
                None => {
                    let z = 1.0 - 2.0 * x1;
                    let r = (1.0 - z * z).max(0.0).sqrt();
                    [r * phi.cos(), r * phi.sin(), z]
                }
            };
            match self.bvh.intersect(origin, d, REACH) {
                None => valid += 1,
                Some(hit) => {
                    let tri = &self.bvh.tris[hit.tri];
                    if tri.front.is_some_and(|f| dot(f, d) > 0.0) {
                        continue;
                    }
                    valid += 1;
                    sum = add(sum, mul(tri.albedo, self.light_at(&hit)));
                }
            }
        }
        (valid * 2 >= n && valid > 0).then(|| scale(sum, 1.0 / valid as f32))
    }
}

/// `page` (`PAGE` x `PAGE`) at texel coordinates `s, t` (texel centres
/// at integers), bilinear, clamped.
fn bilinear(page: &[Rgb], s: f32, t: f32) -> Rgb {
    let max = (PAGE - 1) as f32;
    let (s, t) = (s.clamp(0.0, max), t.clamp(0.0, max));
    let (x0, y0) = (s.floor() as usize, t.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(PAGE - 1), (y0 + 1).min(PAGE - 1));
    let (fx, fy) = (s - x0 as f32, t - y0 as f32);
    let at = |x: usize, y: usize| page.get(y * PAGE + x).copied().unwrap_or([0.0; 3]);
    let top = add(scale(at(x0, y0), 1.0 - fx), scale(at(x1, y0), fx));
    let bottom = add(scale(at(x0, y1), 1.0 - fx), scale(at(x1, y1), fx));
    add(scale(top, 1.0 - fy), scale(bottom, fy))
}

/// Runs `f(i)` for `0..count` on every core, collecting the results.
pub(crate) fn parallel<T: Send + Default + Clone>(count: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    const CHUNK: usize = 256;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(count.div_ceil(CHUNK)).max(1);
    let next = AtomicUsize::new(0);
    let mut out = vec![T::default(); count];
    let parts: Vec<Vec<(usize, Vec<T>)>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                        if start >= count {
                            break;
                        }
                        let end = (start + CHUNK).min(count);
                        done.push((start, (start..end).map(&f).collect()));
                    }
                    done
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    for (start, chunk) in parts.into_iter().flatten() {
        for (i, v) in chunk.into_iter().enumerate() {
            out[start + i] = v;
        }
    }
    out
}

/// The lightmap texels a surface's triangles cover, by their texel
/// centres; `margin` (texels) lets in centres up to that far outside a
/// triangle (projected onto it). `taken` marks texels already given.
fn rasterize(verts: &[Vert], tris: &[[usize; 3]], page: usize, margin: f32, taken: &mut [bool], out: &mut Vec<Texel>) {
    for t in tris {
        let v = t.map(|i| verts[i]);
        let p = v.map(|v| [v.lm[0] * PAGE as f32, v.lm[1] * PAGE as f32]);
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area.abs() < 1e-6 {
            continue;
        }
        let lo = |i: usize| (p[0][i].min(p[1][i]).min(p[2][i]) - margin - 0.5).floor().max(0.0) as usize;
        let hi = |i: usize| ((p[0][i].max(p[1][i]).max(p[2][i]) + margin - 0.5).ceil().max(0.0) as usize).min(PAGE - 1);
        // the distance from each edge, positive inside
        let edge = |a: [f32; 2], b: [f32; 2], q: [f32; 2]| {
            let e = [b[0] - a[0], b[1] - a[1]];
            let len = (e[0] * e[0] + e[1] * e[1]).sqrt().max(1e-6);
            ((q[0] - a[0]) * e[1] - (q[1] - a[1]) * e[0]) / len * -area.signum()
        };
        for y in lo(1)..=hi(1) {
            for x in lo(0)..=hi(0) {
                let index = y * PAGE + x;
                if taken[index] {
                    continue;
                }
                let q = [x as f32 + 0.5, y as f32 + 0.5];
                let d = [edge(p[1], p[2], q), edge(p[2], p[0], q), edge(p[0], p[1], q)];
                if d.iter().any(|&e| e < -margin) {
                    continue;
                }
                // barycentrics, negatives clamped (the nearest point)
                let w0 = ((p[1][0] - q[0]) * (p[2][1] - q[1]) - (p[2][0] - q[0]) * (p[1][1] - q[1])) / area;
                let w1 = ((p[2][0] - q[0]) * (p[0][1] - q[1]) - (p[0][0] - q[0]) * (p[2][1] - q[1])) / area;
                let w = [w0.max(0.0), w1.max(0.0), (1.0 - w0 - w1).max(0.0)];
                let sum = w[0] + w[1] + w[2];
                if sum <= 0.0 {
                    continue;
                }
                let w = w.map(|c| c / sum);
                let pos = std::array::from_fn(|i| v[0].pos[i] * w[0] + v[1].pos[i] * w[1] + v[2].pos[i] * w[2]);
                let normal = normalize(std::array::from_fn(|i| v[0].normal[i] * w[0] + v[1].normal[i] * w[1] + v[2].normal[i] * w[2]));
                taken[index] = true;
                out.push(Texel { page, index, pos, normal });
            }
        }
    }
}

/// The block each texel of a page belongs to (`usize::MAX`: none).
fn owners(blocks: &[Block]) -> Vec<usize> {
    let mut owner = vec![usize::MAX; PAGE * PAGE];
    for (k, b) in blocks.iter().enumerate() {
        if b.w == 0 || b.h == 0 || b.x + b.w > PAGE || b.y + b.h > PAGE {
            continue;
        }
        for y in b.y..b.y + b.h {
            owner[y * PAGE + b.x..y * PAGE + b.x + b.w].fill(k);
        }
    }
    owner
}

/// A page's bounced light from the texels that have it: each texel the
/// mean of those within [`BLUR`] in its block; texels of a block left
/// without take their neighbours' in the block.
fn smooth(values: &[Option<Rgb>], owner: &[usize]) -> Vec<Rgb> {
    let mut out: Vec<Option<Rgb>> = vec![None; PAGE * PAGE];
    for y in 0..PAGE as isize {
        for x in 0..PAGE as isize {
            let i = (y * PAGE as isize + x) as usize;
            let o = owner[i];
            if o == usize::MAX && values[i].is_none() {
                continue;
            }
            let mut sum = [0.0; 3];
            let mut n = 0;
            for dy in -BLUR..=BLUR {
                for dx in -BLUR..=BLUR {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx < 0 || yy < 0 || xx >= PAGE as isize || yy >= PAGE as isize {
                        continue;
                    }
                    let j = (yy * PAGE as isize + xx) as usize;
                    if owner[j] != o {
                        continue;
                    }
                    if let Some(v) = values[j] {
                        sum = add(sum, v);
                        n += 1;
                    }
                }
            }
            if n > 0 {
                out[i] = Some(scale(sum, 1.0 / n as f32));
            }
        }
    }
    // fill the rest of each block from its neighbours, a ring at a time
    for _ in 0..PAGE {
        let mut changed = false;
        let prev = out.clone();
        for y in 0..PAGE {
            for x in 0..PAGE {
                let i = y * PAGE + x;
                if prev[i].is_some() || owner[i] == usize::MAX {
                    continue;
                }
                let mut sum = [0.0; 3];
                let mut n = 0;
                for (dx, dy) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                    let (xx, yy) = (x as isize + dx, y as isize + dy);
                    if xx < 0 || yy < 0 || xx >= PAGE as isize || yy >= PAGE as isize {
                        continue;
                    }
                    let j = yy as usize * PAGE + xx as usize;
                    if owner[j] == owner[i]
                        && let Some(v) = prev[j]
                    {
                        sum = add(sum, v);
                        n += 1;
                    }
                }
                if n > 0 {
                    out[i] = Some(scale(sum, 1.0 / n as f32));
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    out.into_iter().map(|v| v.unwrap_or([0.0; 3])).collect()
}

/// Bakes the bounced light of the map (module docs).
pub fn bake(input: &BounceInput, params: &BounceParams) -> BounceOutput {
    let w = input.world;
    let mobb = input.map_over_bright_bits;
    let obb = input.overbright_bits;
    let page_bytes = PAGE * PAGE * 3;
    let num_pages = input.lightmaps.len() / page_bytes;
    let direct: Vec<Vec<Rgb>> = (0..num_pages)
        .map(|p| input.lightmaps[p * page_bytes..(p + 1) * page_bytes].as_chunks::<3>().0.iter().map(|c| [0, 1, 2].map(|i| byte_to_linear(c[i] as f32, mobb))).collect())
        .collect();
    let world_range = w.bmodels.first().map_or(0..w.surfaces.len(), |b| b.first_surface..b.first_surface + b.num_surfaces);

    // the triangles, the receivers
    let mut tris = Vec::new();
    let mut texels = Vec::new();
    let mut vertex_receivers: Vec<VertexReceiver> = Vec::new();
    let mut vertex_direct = Vec::new();
    let mut taken = vec![vec![false; PAGE * PAGE]; num_pages];
    let mut lightmapped = Vec::new();
    for (si, surf) in w.surfaces.iter().enumerate() {
        let Some(shader) = input.shaders.get(surf.shader) else { continue };
        if !solid(shader) {
            continue;
        }
        let Some((verts, vtris)) = surface_geometry(&surf.data) else { continue };
        let page = usize::try_from(shader.lightmap_index).ok().filter(|&p| p < num_pages);
        let first_vertex = vertex_direct.len();
        if page.is_none() {
            for (vi, v) in verts.iter().enumerate() {
                vertex_direct.push(v.color.map(|c| byte_to_linear(c as f32, obb)));
                vertex_receivers.push(VertexReceiver { surface: si, vertex: vi, pos: v.pos, normal: normalize(v.normal) });
            }
        } else {
            lightmapped.push((page.unwrap_or(0), verts.clone(), vtris.clone()));
        }
        if !world_range.contains(&si) {
            continue;
        }
        let albedo = shader_albedo(shader, input.images);
        let two_sided = shader.cull_type == CullType::TwoSided;
        for t in &vtris {
            let v = t.map(|i| verts[i]);
            let e1 = sub3(v[1].pos, v[0].pos);
            let e2 = sub3(v[2].pos, v[0].pos);
            let wound = cross(e1, e2);
            if dot(wound, wound) < 1e-8 {
                continue;
            }
            let n = add(add(v[0].normal, v[1].normal), v[2].normal);
            let wound = normalize(wound);
            let front = (!two_sided).then(|| if dot(wound, n) < 0.0 { scale(wound, -1.0) } else { wound });
            let source = match page {
                Some(p) => Source::Page(p, v.map(|v| v.lm)),
                None => Source::Vertex(t.map(|i| first_vertex + i)),
            };
            tris.push(Tri { p0: v[0].pos, e1, e2, front, albedo, source });
        }
    }
    // texel centres in their triangles first, then the ones near them
    for margin in [0.0, 0.75] {
        for (page, verts, vtris) in &lightmapped {
            rasterize(verts, vtris, *page, margin, &mut taken[*page], &mut texels);
        }
    }

    let mut scene = Scene { bvh: Bvh::new(tris), total: direct.clone(), direct, vertex_light: vertex_direct.clone(), vertex_direct };
    let owner: Vec<Vec<usize>> = (0..num_pages).map(|p| owners(input.blocks.get(p).map_or(&[][..], Vec::as_slice))).collect();
    let mut out = BounceOutput { texels: texels.len(), vertices: vertex_receivers.len(), ..Default::default() };
    let k = params.scale.max(0.0);
    let rays = params.rays.max(1);
    for pass in 0..params.bounces.max(1) {
        let salt = pass.wrapping_mul(0x632b_e5ab);
        let gathered = parallel(texels.len(), |i| {
            let t = &texels[i];
            scene.gather(t.pos, Some(t.normal), rays, (i as u32).wrapping_add(salt))
        });
        let vertex_bounce = parallel(vertex_receivers.len(), |i| {
            let v = &vertex_receivers[i];
            scene.gather(v.pos, Some(v.normal), rays * 4, (i as u32 ^ 0x5bd1_e995).wrapping_add(salt))
        });
        out.rays += texels.len() as u64 * rays as u64 + vertex_receivers.len() as u64 * rays as u64 * 4;
        let mut values = vec![vec![None; PAGE * PAGE]; num_pages];
        for (t, g) in texels.iter().zip(&gathered) {
            values[t.page][t.index] = *g;
        }
        let total: Vec<Vec<Rgb>> = (0..num_pages)
            .map(|p| {
                let b = smooth(&values[p], &owner[p]);
                scene.direct[p].iter().zip(b).map(|(&d, b)| add(d, scale(b, k))).collect()
            })
            .collect();
        scene.total = total;
        scene.vertex_light = scene.vertex_direct.iter().zip(&vertex_bounce).map(|(&d, b)| add(d, scale(b.unwrap_or([0.0; 3]), k))).collect();
    }

    // the light grid: the mean over the sphere into the ambient part
    if !w.light_grid_data.is_empty() {
        let b = w.light_grid_bounds.map(|v| v.max(0) as usize);
        let count = b[0] * b[1] * b[2];
        if w.light_grid_data.len() == count * 8 {
            let bounce = parallel(count, |i| {
                let (x, y, z) = (i % b[0], (i / b[0]) % b[1], i / (b[0] * b[1]));
                let pos = std::array::from_fn(|a| w.light_grid_origin[a] + [x, y, z][a] as f32 * w.light_grid_size[a]);
                scene.gather(pos, None, rays, (i as u32) ^ 0x27d4_eb2f)
            });
            out.rays += count as u64 * rays as u64;
            out.grid_points = count;
            let mut grid = w.light_grid_data.clone();
            for (i, g) in bounce.iter().enumerate() {
                let Some(g) = g else { continue };
                let a = &mut grid[i * 8..i * 8 + 3];
                let lin: Rgb = [0, 1, 2].map(|c| byte_to_linear(a[c] as f32, obb));
                a.copy_from_slice(&linear_to_bytes(add(lin, scale(*g, k)), obb));
            }
            out.grid = Some(grid);
        }
    }

    out.pages = scene
        .total
        .iter()
        .map(|page| {
            let mut rgba = Vec::with_capacity(PAGE * PAGE * 4);
            for c in page {
                rgba.extend_from_slice(&linear_to_bytes(*c, obb));
                rgba.push(255);
            }
            rgba
        })
        .collect();
    let mut by_surface: Vec<(usize, Vec<[u8; 3]>)> = Vec::new();
    for (r, light) in vertex_receivers.iter().zip(&scene.vertex_light) {
        if by_surface.last().is_none_or(|(s, _)| *s != r.surface) {
            by_surface.push((r.surface, Vec::new()));
        }
        if let Some((_, colors)) = by_surface.last_mut() {
            debug_assert_eq!(colors.len(), r.vertex);
            colors.push(linear_to_bytes(*light, obb));
        }
    }
    out.vertex_colors = by_surface;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BModel, MSurface, ShaderStage, SrfSurfaceFace, TextureBundle};
    use q3_shared::math::{Plane, Vec3};

    #[test]
    fn bytes_round_trip() {
        for b in [0u8, 1, 17, 64, 128, 200, 255] {
            let lin = byte_to_linear(b as f32, 0);
            assert_eq!(linear_to_bytes([lin; 3], 0), [b; 3]);
        }
        // overbright: a map byte of 64 shifted by 2 bits is 256 -> 255
        let lin = byte_to_linear(64.0, 2);
        assert_eq!(linear_to_bytes([lin; 3], 0), [255; 3]);
        assert_eq!(linear_to_bytes([lin; 3], 1), [128; 3]);
        // too bright: the hue stays
        let c = linear_to_bytes([byte_to_linear(255.0, 1), byte_to_linear(64.0, 1), 0.0], 0);
        assert_eq!(c[0], 255);
        assert!((c[1] as i32 - 64).abs() <= 1, "{c:?}");
    }

    #[test]
    fn samples_cover_the_square() {
        let n = 64;
        let mut cells = [0; 64];
        for k in 0..n {
            let [u, v] = sample(k, n, [0.3, 0.7]);
            cells[(u * 8.0) as usize + (v * 8.0) as usize * 8] += 1;
        }
        assert!(cells.iter().all(|&c| c == 1));
    }

    fn tri(p: [[f32; 3]; 3], front: Option<[f32; 3]>) -> Tri {
        Tri { p0: p[0], e1: sub3(p[1], p[0]), e2: sub3(p[2], p[0]), front, albedo: [1.0; 3], source: Source::Vertex([0, 0, 0]) }
    }

    #[test]
    fn bvh_finds_the_nearest() {
        // a stack of squares along z at 10, 20, ..., 500
        let mut tris = Vec::new();
        for i in (1..=50).rev() {
            let z = i as f32 * 10.0;
            tris.push(tri([[-5.0, -5.0, z], [5.0, -5.0, z], [5.0, 5.0, z]], None));
            tris.push(tri([[-5.0, -5.0, z], [5.0, 5.0, z], [-5.0, 5.0, z]], None));
        }
        let bvh = Bvh::new(tris);
        assert!(bvh.nodes.len() > 1);
        let hit = bvh.intersect([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], 1000.0).unwrap();
        let t = &bvh.tris[hit.tri];
        assert_eq!(t.p0[2], 10.0);
        assert!(bvh.intersect([1.0, 2.0, 0.0], [0.0, 0.0, -1.0], 1000.0).is_none());
        assert!(bvh.intersect([1.0, 2.0, 0.0], [0.0, 0.0, 1.0], 5.0).is_none());
        assert!(bvh.intersect([6.0, 2.0, 0.0], [0.0, 0.0, 1.0], 1000.0).is_none());
        let hit = bvh.intersect([0.0, 0.0, 255.0], [0.0, 0.0, 1.0], 1000.0).unwrap();
        assert_eq!(bvh.tris[hit.tri].p0[2], 260.0);
    }

    /// A face: a square of side `size` at `origin` spanned by `u`, `v`,
    /// facing `u x v`, on lightmap page 0 at texels `lm` (x, y, side).
    fn face(origin: [f32; 3], u: [f32; 3], v: [f32; 3], size: f32, lm: [f32; 3]) -> SurfaceData {
        let n = normalize(cross(u, v));
        let corner = |a: f32, b: f32| {
            let p = add(origin, add(scale(u, a * size), scale(v, b * size)));
            [p[0], p[1], p[2], 0.0, 0.0, (lm[0] + a * lm[2]) / PAGE as f32, (lm[1] + b * lm[2]) / PAGE as f32, 0.0]
        };
        SurfaceData::Face(Box::new(SrfSurfaceFace {
            plane: Plane { normal: Vec3::new(n[0], n[1], n[2]), dist: dot(n, origin), ..Default::default() },
            points: vec![corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        }))
    }

    /// Two walls facing each other 64 units apart, the floor lit, the
    /// ceiling dark: the ceiling gets the floor's light times its colour.
    #[test]
    fn a_dark_ceiling_gets_the_floors_light() {
        let lit = Shader {
            lightmap_index: 0,
            sort: sort::SS_OPAQUE,
            stages: vec![ShaderStage { active: true, bundle: [TextureBundle { image: [Some(0), None, None, None, None, None, None, None], ..Default::default() }, TextureBundle::default()], ..Default::default() }],
            ..Default::default()
        };
        let images = vec![Image { average: [0.5; 3], ..Default::default() }];
        // floor at z=0 facing up on texels 0..16, ceiling at z=64 facing
        // down on texels 32..48
        let floor = face([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 256.0, [0.0, 0.0, 16.0]);
        let ceiling = face([0.0, 0.0, 64.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 256.0, [32.0, 32.0, 16.0]);
        let world = World {
            surfaces: vec![MSurface { data: floor, ..Default::default() }, MSurface { data: ceiling, ..Default::default() }],
            bmodels: vec![BModel { first_surface: 0, num_surfaces: 2, ..Default::default() }],
            ..Default::default()
        };
        let mut lightmaps = vec![0u8; PAGE * PAGE * 3];
        for y in 0..16 {
            for x in 0..16 {
                lightmaps[(y * PAGE + x) * 3..(y * PAGE + x) * 3 + 3].fill(128);
            }
        }
        let blocks = vec![vec![Block { x: 0, y: 0, w: 16, h: 16 }, Block { x: 32, y: 32, w: 16, h: 16 }]];
        let input = BounceInput { world: &world, shaders: &[lit], images: &images, lightmaps: &lightmaps, blocks: &blocks, map_over_bright_bits: 0, overbright_bits: 0 };
        let out = bake(&input, &BounceParams { bounces: 1, scale: 1.0, rays: 64 });
        assert!(out.texels >= 2 * 16 * 16, "{}", out.texels);
        let at = |x: usize, y: usize| out.pages[0][(y * PAGE + x) * 4];
        // the middle of the ceiling sees mostly floor: about
        // (0.5 * (128/255)^2.2)^(1/2.2) = 0.73 * 128
        let mid = at(40, 40);
        assert!((85..=100).contains(&mid), "{mid}");
        // the floor gets nothing back (the ceiling is dark) and keeps its
        // own light; the rest of the page stays black
        assert_eq!(at(8, 8), 128);
        assert_eq!(at(100, 100), 0);
        // the corners see less floor
        assert!(at(32, 32) < mid, "{} {mid}", at(32, 32));
    }
}
