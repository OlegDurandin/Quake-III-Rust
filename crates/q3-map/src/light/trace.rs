//! Facet construction and BSP ray traversal (q3map/light_trace.c).
use super::*;
use crate::bsp::mesh::*;
#[derive(Clone, Copy, Default)]
pub(super) struct Plane {
    pub n: Vec3,
    pub d: f32,
}
impl Plane {
    fn distance(self, p: Vec3) -> f32 {
        dot(p, self.n) - self.d
    }
    fn from_points(a: Vec3, b: Vec3, c: Vec3) -> Option<Self> {
        let (n, len) = vector_normalize(cross(c - a, b - a));
        (len != 0.).then(|| Self { n, d: dot(a, n) })
    }
}
pub(super) struct Facet {
    pub points: Vec<Vec3>,
    pub plane: Plane,
    bounds: Vec<Plane>,
    uv: [Vec3; 2],
}
pub(super) struct Surface {
    pub facets: Vec<Facet>,
    center: Vec3,
    radius: f32,
    patch: bool,
    shader: usize,
}
/// `CM_GenerateBoundaryForPoints`.
fn boundary(n: Vec3, a: Vec3, b: Vec3) -> Plane {
    let n = vector_normalize(cross(n, b - a)).0;
    Plane { n, d: dot(a, n) }
}
/// `TextureMatrixFromPoints`.
fn texture_matrix(v: &[&DrawVert]) -> [Vec3; 2] {
    std::array::from_fn(|i| {
        let mut m: [[f32; 4]; 3] =
            std::array::from_fn(|r| [v[r].xyz[0], v[r].xyz[1], v[r].xyz[2], v[r].st[i]]);
        if m[1][0].abs() > m[0][0].abs() && m[1][0].abs() > m[2][0].abs() {
            m.swap(0, 1)
        } else if m[2][0].abs() > m[0][0].abs() && m[2][0].abs() > m[1][0].abs() {
            m.swap(0, 2)
        }
        for col in 0..3 {
            if col == 1 && m[2][1].abs() > m[1][1].abs() {
                m.swap(1, 2)
            }
            let s = (1. / f64::from(m[col][col])) as f32;
            for e in &mut m[col] {
                *e *= s
            }
            for row in col + 1..3 {
                let s = m[row][col];
                for j in 0..4 {
                    m[row][j] = (-m[col][j]).mul_add(s, m[row][j])
                }
            }
        }
        let z = m[2][3];
        let y = (-z).mul_add(m[1][2], m[1][3]);
        Vec3([(-y).mul_add(m[0][1], (-z).mul_add(m[0][2], m[0][3])), y, z])
    })
}
/// `CM_GenerateFacetFor3Points`.
fn triangle_facet(v: [&DrawVert; 3], alpha: bool) -> Option<Facet> {
    let p = Plane::from_points(Vec3(v[0].xyz), Vec3(v[1].xyz), Vec3(v[2].xyz))?;
    Some(facet_geometry(&v, p, alpha))
}
/// `CM_GenerateFacetFor4Points`.
fn quad_facet(v: [&DrawVert; 4], alpha: bool) -> Option<Facet> {
    let points: Vec<_> = v.iter().map(|p| Vec3(p.xyz)).collect();
    let p = Plane::from_points(points[0], points[1], points[2])?;
    {
        if f64::from(p.distance(points[3]).abs()) > 0.1 {
            return None;
        }
        for i in 1..4 {
            let q = Plane::from_points(points[i], points[(i + 1) % 4], points[(i + 2) % 4])?;
            if f64::from(dot(p.n, q.n)) < 0.9 {
                return None;
            }
        }
    }
    Some(facet_geometry(&v, p, alpha))
}
fn facet_geometry(v: &[&DrawVert], p: Plane, alpha: bool) -> Facet {
    let points: Vec<_> = v.iter().map(|p| Vec3(p.xyz)).collect();
    let bounds = (0..v.len())
        .map(|i| boundary(p.n, points[i], points[(i + 1) % v.len()]))
        .collect();
    Facet {
        points,
        plane: p,
        bounds,
        uv: if alpha {
            texture_matrix(v)
        } else {
            [Vec3::ZERO; 2]
        },
    }
}
/// `FacetsForTriangleSurface`.
fn triangles(v: &[DrawVert], inds: &[i32], alpha: bool) -> Vec<Facet> {
    let mut out = vec![];
    let mut tris = inds.chunks_exact(3).peekable();
    while let Some(t) = tris.next() {
        let [a, b, c] = [&v[t[0] as usize], &v[t[1] as usize], &v[t[2] as usize]];
        if let Some(q) = tris.peek()
            && q[0] == t[2]
            && q[1] == t[1]
            && let Some(f) = quad_facet([a, b, &v[q[2] as usize], c], alpha)
        {
            out.push(f);
            tris.next();
            continue;
        }
        out.extend(triangle_facet([a, b, c], alpha));
    }
    out
}
/// `FacetsForPatch` and the matching initial subdivision in `TraceLtm`.
pub(super) fn patch_mesh(s: &DSurface, v: &[DrawVert]) -> Mesh {
    let mut tables = MeshTables::default();
    let src = Mesh {
        width: s.patch_width as usize,
        height: s.patch_height as usize,
        verts: v.to_vec(),
    };
    let mut mesh = subdivide_mesh(&src, 8., 999., &mut tables);
    put_mesh_on_curve(&mut mesh);
    make_mesh_normals(&mut mesh);
    remove_linear_mesh_columns_rows(&mesh, &mut tables)
}
/// `FacetsForPatch`.
fn patch_facets(m: Mesh, alpha: bool) -> Vec<Facet> {
    let mut out = vec![];
    for i in 0..m.width - 1 {
        for j in 0..m.height - 1 {
            let a = j * m.width + i;
            let [a, b, c, d] = [a, a + 1, a + m.width + 1, a + m.width].map(|i| &m.verts[i]);
            if let Some(f) = quad_facet([a, d, c, b], alpha) {
                out.push(f)
            } else {
                out.extend(triangle_facet([a, d, c], alpha));
                out.extend(triangle_facet([a, c, b], alpha))
            }
        }
    }
    out
}
/// `SphereFromBounds`.
fn sphere_from_bounds(lo: Vec3, hi: Vec3) -> (Vec3, f32) {
    let center = (lo + hi) * 0.5;
    (center, vector_length(hi - center) as f32)
}
/// `InitSurfacesForTesting`.
pub(super) fn surfaces(b: &BspFile, sh: &[Material]) -> Vec<Option<Surface>> {
    b.surfaces
        .iter()
        .map(|s| {
            let shader = s.shader_num as usize;
            let si = &sh[shader].info;
            let alpha = si.surface_flags & SURF_ALPHASHADOW != 0;
            if s.num_indexes == 0 && s.patch_width == 0
                || si.contents & CONTENTS_TRANSLUCENT != 0 && !alpha
            {
                return None;
            }
            let v = verts(b, s);
            let (mut lo, mut hi) = crate::mathlib::clear_bounds();
            for p in v {
                crate::mathlib::add_point_to_bounds(Vec3(p.xyz), &mut lo, &mut hi)
            }
            let (center, radius) = sphere_from_bounds(lo, hi);
            let patch = s.surface_type == MST_PATCH;
            let facets = if patch {
                patch_facets(patch_mesh(s, v), alpha)
            } else {
                triangles(
                    v,
                    &b.draw_indexes[range(s.first_index, s.num_indexes)],
                    alpha,
                )
            };
            Some(Surface {
                facets,
                center,
                radius,
                shader,
                patch,
            })
        })
        .collect()
}
struct Node {
    plane: Plane,
    axis: usize,
    child: [i32; 2],
}
impl Node {
    fn distance(&self, p: Vec3) -> f32 {
        if self.axis < 3 {
            p[self.axis] - self.plane.d
        } else {
            self.plane.distance(p)
        }
    }
}
pub(super) struct Tracer {
    nodes: Vec<Node>,
    solid: Vec<bool>,
    leaf_surfs: Vec<Vec<usize>>,
    pub surfaces: Vec<Option<Surface>>,
}
pub(super) struct Hit {
    pub solid: bool,
    pub pos: Vec3,
    pub filter: f32,
    frac: f32,
    /// The drawsurface whose facet ended the ray, when one did (`all`
    /// traces only; an extension for `-bounce`, not in TraceLine).
    pub surface: Option<usize>,
}
#[derive(Default)]
pub(super) struct Work {
    open: Vec<usize>,
    seen: Vec<u32>,
    stamp: u32,
    pub patch: bool,
}
impl Tracer {
    /// `InitTrace`, `MakeTnode`. Disk child indices already encode leaves.
    pub fn new(b: &BspFile, materials: &[Material]) -> Self {
        let surfaces = surfaces(b, materials);
        let nodes = b
            .nodes
            .iter()
            .map(|n| {
                let p = b.planes[n.plane_num as usize];
                let normal = Vec3(p.normal);
                Node {
                    plane: Plane {
                        n: normal,
                        d: p.dist,
                    },
                    axis: crate::mathlib::plane_type_for_normal(normal) as usize,
                    child: n.children,
                }
            })
            .collect();
        let leaf_surfs = b
            .leafs
            .iter()
            .map(|l| {
                b.leaf_surfaces[range(l.first_leaf_surface, l.num_leaf_surfaces)]
                    .iter()
                    .map(|&s| s as usize)
                    .filter(|&s| surfaces[s].is_some())
                    .collect()
            })
            .collect();
        Self {
            nodes,
            solid: b.leafs.iter().map(|l| l.cluster == -1).collect(),
            leaf_surfs,
            surfaces,
        }
    }
    /// `PointInSolid_r`.
    pub fn in_solid(&self, start: Vec3, mut i: i32) -> bool {
        while i >= 0 {
            let n = &self.nodes[i as usize];
            let d = n.distance(start);
            if d == 0. && self.in_solid(start, n.child[0]) {
                return true;
            }
            i = n.child[usize::from(d <= 0.)]
        }
        self.solid[(!i) as usize]
    }
    /// `TraceLine_r`.
    fn line_r(&self, i: i32, start: Vec3, stop: Vec3, open: &mut Vec<usize>) -> Option<Vec3> {
        if i < 0 {
            let j = (!i) as usize;
            if self.solid[j] {
                return Some(start);
            }
            open.push(j);
            return None;
        }
        let n = &self.nodes[i as usize];
        let a = n.distance(start);
        let b = n.distance(stop);
        if f64::from(a) >= -0.1 && f64::from(b) >= -0.1 {
            return self.line_r(n.child[0], start, stop, open);
        }
        if f64::from(a) < 0.1 && f64::from(b) < 0.1 {
            return self.line_r(n.child[1], start, stop, open);
        }
        let side = usize::from(a < 0.);
        let mid = ma(start, a / (a - b), stop - start);
        self.line_r(n.child[side], start, mid, open)
            .or_else(|| self.line_r(n.child[1 - side], mid, stop, open))
    }
    /// `TraceLine`.
    pub fn trace(&self, ctx: &Context, start: Vec3, stop: Vec3, all: bool, w: &mut Work) -> Hit {
        w.open.clear();
        let pos = self.line_r(0, start, stop, &mut w.open);
        let mut hit = Hit {
            solid: pos.is_some(),
            pos: pos.unwrap_or(stop),
            filter: 1.,
            frac: 1.,
            surface: None,
        };
        if hit.solid && !all || ctx.o.nosurf {
            return hit;
        }
        w.seen.resize(self.surfaces.len(), 0);
        w.stamp = w.stamp.wrapping_add(1);
        if w.stamp == 0 {
            w.seen.fill(0);
            w.stamp = 1
        }
        let delta = stop - start;
        let (dir, len) = vector_normalize(delta);
        for &l in &w.open {
            for &j in &self.leaf_surfs[l] {
                if w.seen[j] == w.stamp {
                    continue;
                }
                w.seen[j] = w.stamp;
                let s = self.surfaces[j].as_ref().unwrap();
                if !w.patch && s.patch {
                    continue;
                }
                trace_against_surface(
                    &mut hit,
                    j,
                    s,
                    &ctx.materials[s.shader],
                    start,
                    stop,
                    dir,
                    len,
                );
            }
            if hit.frac < 1. {
                hit.solid = true;
                break;
            }
        }
        hit.pos = ma(start, hit.frac, delta);
        hit
    }
}
/// `TraceAgainstSurface`. All surfaces on this ray share the normalized direction.
#[allow(clippy::too_many_arguments)]
fn trace_against_surface(
    hit: &mut Hit,
    index: usize,
    surface: &Surface,
    material: &Material,
    start: Vec3,
    stop: Vec3,
    dir: Vec3,
    len: f32,
) {
    if sphere_cull(start, dir, len, surface) {
        return;
    }
    for f in &surface.facets {
        if trace_facet(hit, f, material, start, stop, stop - start) {
            hit.surface = Some(index)
        }
    }
}
/// `SphereCull`.
fn sphere_cull(start: Vec3, dir: Vec3, len: f32, s: &Surface) -> bool {
    let d = dot(s.center - start, dir);
    d > len + s.radius
        || d < -s.radius
        || (vector_length(vma(start, d, dir) - s.center) as f32) > s.radius
}
/// `TraceAgainstFacet`. True when the facet became the nearest hit.
fn trace_facet(
    hit: &mut Hit,
    f: &Facet,
    m: &Material,
    start: Vec3,
    stop: Vec3,
    delta: Vec3,
) -> bool {
    let a = f.plane.distance(start);
    let b = f.plane.distance(stop);
    if a.abs() < 1. || b.abs() < 1. {
        return false;
    }
    let t = ((f64::from(a) - 0.1) / f64::from(a - b)) as f32;
    if t <= 0. || t >= hit.frac {
        return false;
    }
    let pos = ma(start, t, delta);
    if f.bounds
        .iter()
        .any(|p| f64::from(dot(pos, p.n)) > f64::from(p.d) + 0.1)
    {
        return false;
    }
    let opaque = m.info.surface_flags & SURF_ALPHASHADOW == 0;
    if opaque {
        hit.frac = t;
    }
    set_facet_filter(hit, f, m, pos);
    opaque
}
/// `SetFacetFilter`.
fn set_facet_filter(hit: &mut Hit, f: &Facet, m: &Material, pos: Vec3) {
    if m.info.surface_flags & SURF_ALPHASHADOW == 0 {
        hit.filter = 0.;
    } else if let Some(im) = &m.image {
        let coords = [im.width, im.height].map(|x| x as f32);
        let [u, v] = std::array::from_fn(|i| {
            let t = dot(pos, f.uv[i]);
            ((t - t.floor()) * coords[i]) as usize
        });
        if im.pixel(u % im.width, v % im.height)[3] >= 128 {
            hit.filter = 0.
        }
    }
}
