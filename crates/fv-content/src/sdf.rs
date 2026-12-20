//! Sculpting with signed distance fields: shapes blended into one another
//! (a smooth union leaves a fillet where two parts meet, as on a casting
//! or a forging), cut into (a smooth subtraction for a groove or a bore)
//! and painted by region, then meshed by surface nets with normals from
//! the field's gradient: rounded, solid forms, no hard facets. Convex
//! ridges can wear to bare metal, found by the field's curvature.
//!
//! Original: written for Ferrovane's weapons.

use std::collections::BTreeMap;

use crate::md3::{Mesh, Vertex, Xf};

/// A primitive's shape, in its own frame.
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// A box of half-size `h` about the origin, its edges rounded by `r`.
    RoundBox { h: [f32; 3], r: f32 },
    /// A capsule: the segment `a`-`b` grown by `r`.
    Capsule { a: [f32; 3], b: [f32; 3], r: f32 },
    /// A cylinder along x from `x0` to `x1` of radius `r`, its rims
    /// rounded by `e`.
    Cyl { x0: f32, x1: f32, r: f32, e: f32 },
    /// A frustum along x, radius `r0` at `x0` to `r1` at `x1`.
    Cone { x0: f32, x1: f32, r0: f32, r1: f32 },
    /// A ring about the x axis at `x`: radius `big`, thickness `r`.
    Torus { x: f32, big: f32, r: f32 },
    /// An ellipsoid of radii `r` about the origin.
    Ellipsoid { r: [f32; 3] },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Add,
    Cut,
    Paint,
}

#[derive(Debug, Clone)]
struct Prim {
    kind: Kind,
    place: Xf,
    op: Op,
    k: f32,
    mat: usize,
    lo: [f32; 3],
    hi: [f32; 3],
}

fn len(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Kind {
    /// The signed distance from `p` (in the primitive's frame).
    fn dist(&self, p: [f32; 3]) -> f32 {
        match *self {
            Kind::RoundBox { h, r } => {
                let q = [p[0].abs() - h[0] + r, p[1].abs() - h[1] + r, p[2].abs() - h[2] + r];
                len([q[0].max(0.0), q[1].max(0.0), q[2].max(0.0)]) + q[0].max(q[1]).max(q[2]).min(0.0) - r
            }
            Kind::Capsule { a, b, r } => {
                let (pa, ba) = (sub(p, a), sub(b, a));
                let t = (dot(pa, ba) / dot(ba, ba).max(1e-9)).clamp(0.0, 1.0);
                len(sub(pa, [ba[0] * t, ba[1] * t, ba[2] * t])) - r
            }
            Kind::Cyl { x0, x1, r, e } => {
                let d = [(p[0] - (x0 + x1) * 0.5).abs() - (x1 - x0) * 0.5 + e, (p[1] * p[1] + p[2] * p[2]).sqrt() - r + e];
                d[0].max(d[1]).min(0.0) + (d[0].max(0.0).powi(2) + d[1].max(0.0).powi(2)).sqrt() - e
            }
            Kind::Cone { x0, x1, r0, r1 } => {
                let t = ((p[0] - x0) / (x1 - x0)).clamp(0.0, 1.0);
                let slope = (r1 - r0) / (x1 - x0);
                let radial = ((p[1] * p[1] + p[2] * p[2]).sqrt() - (r0 + (r1 - r0) * t)) / (1.0 + slope * slope).sqrt();
                let cap = (p[0] - (x0 + x1) * 0.5).abs() - (x1 - x0) * 0.5;
                let d = [cap, radial];
                d[0].max(d[1]).min(0.0) + (d[0].max(0.0).powi(2) + d[1].max(0.0).powi(2)).sqrt()
            }
            Kind::Torus { x, big, r } => {
                let q = [(p[1] * p[1] + p[2] * p[2]).sqrt() - big, p[0] - x];
                (q[0] * q[0] + q[1] * q[1]).sqrt() - r
            }
            Kind::Ellipsoid { r } => {
                let k0 = len([p[0] / r[0], p[1] / r[1], p[2] / r[2]]);
                let k1 = len([p[0] / (r[0] * r[0]), p[1] / (r[1] * r[1]), p[2] / (r[2] * r[2])]);
                if k1 < 1e-9 { -r[0].min(r[1]).min(r[2]) } else { k0 * (k0 - 1.0) / k1 }
            }
        }
    }

    /// Its bounds in its own frame.
    fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        match *self {
            Kind::RoundBox { h, .. } => ([-h[0], -h[1], -h[2]], h),
            Kind::Capsule { a, b, r } => ([0, 1, 2].map(|i| a[i].min(b[i]) - r), [0, 1, 2].map(|i| a[i].max(b[i]) + r)),
            Kind::Cyl { x0, x1, r, .. } => ([x0, -r, -r], [x1, r, r]),
            Kind::Cone { x0, x1, r0, r1 } => {
                let r = r0.max(r1);
                ([x0, -r, -r], [x1, r, r])
            }
            Kind::Torus { x, big, r } => ([x - r, -big - r, -big - r], [x + r, big + r, big + r]),
            Kind::Ellipsoid { r } => ([-r[0], -r[1], -r[2]], r),
        }
    }
}

/// A sculpture: primitives applied in order, each in a material.
#[derive(Default)]
pub struct Sculpt {
    prims: Vec<Prim>,
    mats: Vec<String>,
}

/// The polynomial smooth minimum: `min` with a fillet `k` wide.
fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

impl Sculpt {
    fn mat(&mut self, name: &str) -> usize {
        match self.mats.iter().position(|m| m == name) {
            Some(i) => i,
            None => {
                self.mats.push(name.to_owned());
                self.mats.len() - 1
            }
        }
    }

    fn push(&mut self, op: Op, mat: &str, kind: Kind, place: &Xf, k: f32) {
        let mat = self.mat(mat);
        let (a, b) = kind.bounds();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for c in 0..8 {
            let corner = [if c & 1 == 0 { a[0] } else { b[0] }, if c & 2 == 0 { a[1] } else { b[1] }, if c & 4 == 0 { a[2] } else { b[2] }];
            let w = place.point(corner);
            for i in 0..3 {
                lo[i] = lo[i].min(w[i] - k);
                hi[i] = hi[i].max(w[i] + k);
            }
        }
        self.prims.push(Prim { kind, place: *place, op, k, mat, lo, hi });
    }

    /// Adds `kind` placed by `place` in material `mat`, blended into what
    /// is there with a fillet `k` wide (0: a sharp join).
    pub fn add(&mut self, mat: &str, kind: Kind, place: &Xf, k: f32) {
        self.push(Op::Add, mat, kind, place, k);
    }

    /// Cuts `kind` away, its edges rounded by `k`.
    pub fn cut(&mut self, kind: Kind, place: &Xf, k: f32) {
        self.push(Op::Cut, "", kind, place, k);
    }

    /// Paints the surface inside `kind` in `mat`.
    pub fn paint(&mut self, mat: &str, kind: Kind, place: &Xf) {
        self.push(Op::Paint, mat, kind, place, 0.0);
    }

    /// The field at `p`: distance and material.
    pub fn eval(&self, p: [f32; 3]) -> (f32, usize) {
        let (mut d, mut m) = (f32::MAX, 0usize);
        for pr in &self.prims {
            let out = [0, 1, 2].map(|i| (pr.lo[i] - p[i]).max(p[i] - pr.hi[i]).max(0.0));
            let gap = len(out);
            match pr.op {
                Op::Add => {
                    if gap > d.max(0.0) + pr.k && d < f32::MAX {
                        continue;
                    }
                    let local = local(&pr.place, p);
                    let di = pr.kind.dist(local);
                    if di < d {
                        m = pr.mat;
                    }
                    d = if d == f32::MAX { di } else { smin(d, di, pr.k) };
                }
                Op::Cut => {
                    if gap > pr.k || d == f32::MAX {
                        continue;
                    }
                    let di = pr.kind.dist(local(&pr.place, p));
                    d = -smin(-d, di, pr.k);
                }
                Op::Paint => {
                    if gap > 0.0 {
                        continue;
                    }
                    if pr.kind.dist(local(&pr.place, p)) < 0.0 {
                        m = pr.mat;
                    }
                }
            }
        }
        (d, m)
    }

    fn dist(&self, p: [f32; 3]) -> f32 {
        self.eval(p).0
    }

    fn gradient(&self, p: [f32; 3], e: f32) -> [f32; 3] {
        let g = [0, 1, 2].map(|i| {
            let (mut a, mut b) = (p, p);
            a[i] += e;
            b[i] -= e;
            self.dist(a) - self.dist(b)
        });
        let l = len(g).max(1e-9);
        [g[0] / l, g[1] / l, g[2] / l]
    }

    /// The bounds of what has been added.
    fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for pr in self.prims.iter().filter(|p| p.op == Op::Add) {
            for i in 0..3 {
                lo[i] = lo[i].min(pr.lo[i]);
                hi[i] = hi[i].max(pr.hi[i]);
            }
        }
        (lo, hi)
    }

    /// Meshes the surface on a grid of `h` units, by material, the
    /// texture repeating every `tile` units (projected on the plane most
    /// facing each vertex). Where `wear` is given, a vertex of one of its
    /// materials on a ridge of radius under `wear.2` turns to `wear.1`:
    /// bare metal on the edges.
    pub fn mesh(&self, h: f32, tile: f32, wear: Option<(&[&str], &str, f32)>) -> BTreeMap<String, Mesh> {
        let (lo, hi) = self.bounds();
        let lo = [lo[0] - 2.0 * h, lo[1] - 2.0 * h, lo[2] - 2.0 * h];
        let n = [0, 1, 2].map(|i| ((hi[i] + 2.0 * h - lo[i]) / h).ceil() as usize + 1);
        let at = |i: usize, j: usize, k: usize| [lo[0] + i as f32 * h, lo[1] + j as f32 * h, lo[2] + k as f32 * h];
        let idx = |i: usize, j: usize, k: usize| (k * n[1] + j) * n[0] + i;
        let mut f = vec![0.0f32; n[0] * n[1] * n[2]];
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    f[idx(i, j, k)] = self.dist(at(i, j, k));
                }
            }
        }
        // a vertex in each cell the surface crosses
        let cells = [n[0] - 1, n[1] - 1, n[2] - 1];
        let cidx = |i: usize, j: usize, k: usize| (k * cells[1] + j) * cells[0] + i;
        let mut vid = vec![u32::MAX; cells[0] * cells[1] * cells[2]];
        let mut pos: Vec<[f32; 3]> = Vec::new();
        const EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
        for k in 0..cells[2] {
            for j in 0..cells[1] {
                for i in 0..cells[0] {
                    let corner = |c: usize| (i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1));
                    let v: [f32; 8] = std::array::from_fn(|c| {
                        let (a, b, cc) = corner(c);
                        f[idx(a, b, cc)]
                    });
                    let inside = v.iter().filter(|&&x| x < 0.0).count();
                    if inside == 0 || inside == 8 {
                        continue;
                    }
                    let (mut sum, mut cnt) = ([0.0f32; 3], 0.0f32);
                    for &(a, b) in &EDGES {
                        if (v[a] < 0.0) != (v[b] < 0.0) {
                            let t = v[a] / (v[a] - v[b]);
                            let (pa, pb) = {
                                let (x, y, z) = corner(a);
                                let (x2, y2, z2) = corner(b);
                                (at(x, y, z), at(x2, y2, z2))
                            };
                            for d in 0..3 {
                                sum[d] += pa[d] + (pb[d] - pa[d]) * t;
                            }
                            cnt += 1.0;
                        }
                    }
                    let mut p = [sum[0] / cnt, sum[1] / cnt, sum[2] / cnt];
                    // pull onto the surface, staying in the cell
                    for _ in 0..2 {
                        let d = self.dist(p);
                        let g = self.gradient(p, h * 0.25);
                        p = [0, 1, 2].map(|c| {
                            let c0 = lo[c] + [i, j, k][c] as f32 * h;
                            (p[c] - g[c] * d).clamp(c0, c0 + h)
                        });
                    }
                    vid[cidx(i, j, k)] = pos.len() as u32;
                    pos.push(p);
                }
            }
        }
        // vertex normals, materials, wear
        let wear_mats: Vec<usize> = wear.map(|(ms, _, _)| ms.iter().filter_map(|m| self.mats.iter().position(|x| x == m)).collect()).unwrap_or_default();
        let mut names = self.mats.clone();
        let edge_mat = wear.map(|(_, e, _)| {
            names.push(e.to_owned());
            names.len() - 1
        });
        let verts: Vec<(Vertex, usize)> = pos
            .iter()
            .map(|&p| {
                let normal = self.gradient(p, h * 0.3);
                let mut m = self.eval(p).1;
                if let (Some(em), Some((_, _, radius))) = (edge_mat, wear)
                    && wear_mats.contains(&m)
                {
                    let e = (h * 0.6).max(radius * 0.5);
                    let lap: f32 = (0..3)
                        .map(|i| {
                            let (mut a, mut b) = (p, p);
                            a[i] += e;
                            b[i] -= e;
                            self.dist(a) + self.dist(b) - 2.0 * self.dist(p)
                        })
                        .sum::<f32>()
                        / (e * e);
                    if lap > 2.0 / radius {
                        m = em;
                    }
                }
                (Vertex { pos: p, normal }, m)
            })
            .collect();
        // a quad across each grid edge the surface crosses
        let mut tris: Vec<[u32; 3]> = Vec::new();
        for k in 1..n[2] - 1 {
            for j in 1..n[1] - 1 {
                for i in 1..n[0] - 1 {
                    let a = f[idx(i, j, k)];
                    for axis in 0..3 {
                        let (i2, j2, k2) = match axis {
                            0 => (i + 1, j, k),
                            1 => (i, j + 1, k),
                            _ => (i, j, k + 1),
                        };
                        if i2 >= n[0] || j2 >= n[1] || k2 >= n[2] {
                            continue;
                        }
                        let b = f[idx(i2, j2, k2)];
                        if (a < 0.0) == (b < 0.0) || i2 > cells[0] || j2 > cells[1] || k2 > cells[2] {
                            continue;
                        }
                        // the four cells round this edge
                        let quad: [(usize, usize, usize); 4] = match axis {
                            0 => [(i, j - 1, k - 1), (i, j, k - 1), (i, j, k), (i, j - 1, k)],
                            1 => [(i - 1, j, k - 1), (i - 1, j, k), (i, j, k), (i, j, k - 1)],
                            _ => [(i - 1, j - 1, k), (i, j - 1, k), (i, j, k), (i - 1, j, k)],
                        };
                        if quad.iter().any(|&(x, y, z)| x >= cells[0] || y >= cells[1] || z >= cells[2]) {
                            continue;
                        }
                        let q = quad.map(|(x, y, z)| vid[cidx(x, y, z)]);
                        if q.contains(&u32::MAX) {
                            continue;
                        }
                        for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                            let (p0, p1, p2) = (verts[t[0] as usize].0.pos, verts[t[1] as usize].0.pos, verts[t[2] as usize].0.pos);
                            let c = cross(sub(p1, p0), sub(p2, p0));
                            let nn = verts[t[0] as usize].0.normal;
                            let nsum = [0, 1, 2].map(|d| nn[d] + verts[t[1] as usize].0.normal[d] + verts[t[2] as usize].0.normal[d]);
                            if len(c) < 1e-9 {
                                continue;
                            }
                            tris.push(if dot(c, nsum) >= 0.0 { t } else { [t[0], t[2], t[1]] });
                        }
                    }
                }
            }
        }
        // split by material: a triangle whose corners differ is cut
        // through its edges' midpoints (and its centre, if all three
        // differ), so a boundary runs smoothly across the surface instead
        // of following whole triangles
        let mut out: BTreeMap<String, Mesh> = BTreeMap::new();
        let mut maps: BTreeMap<(usize, Corner), u32> = BTreeMap::new();
        let mut made: BTreeMap<Corner, Vertex> = BTreeMap::new();
        let mut vertex = |c: Corner| -> Vertex {
            if let Corner::V(i) = c {
                return verts[i as usize].0;
            }
            *made.entry(c).or_insert_with(|| {
                let ids: Vec<u32> = match c {
                    Corner::E(a, b) => vec![a, b],
                    Corner::C(a, b, c) => vec![a, b, c],
                    Corner::V(_) => unreachable!(),
                };
                let n = ids.len() as f32;
                let mut p = [0.0f32; 3];
                for &i in &ids {
                    for (pd, vd) in p.iter_mut().zip(verts[i as usize].0.pos) {
                        *pd += vd / n;
                    }
                }
                let g = self.gradient(p, h * 0.3);
                let dd = self.dist(p);
                let p = [0, 1, 2].map(|d| p[d] - g[d] * dd);
                Vertex { pos: p, normal: self.gradient(p, h * 0.3) }
            })
        };
        let mut emit = |m: usize, tri: [Corner; 3], vertex: &mut dyn FnMut(Corner) -> Vertex| {
            let name = &names[m];
            if name.is_empty() {
                return;
            }
            let mesh = out.entry(name.clone()).or_default();
            let t = tri.map(|c| {
                *maps.entry((m, c)).or_insert_with(|| {
                    let vx = vertex(c);
                    let a = vx.normal.map(f32::abs);
                    let (u, w) = if a[0] >= a[1] && a[0] >= a[2] {
                        (1, 2)
                    } else if a[1] >= a[2] {
                        (0, 2)
                    } else {
                        (0, 1)
                    };
                    mesh.verts.push(vx);
                    mesh.st.push([vx.pos[u] / tile, -vx.pos[w] / tile]);
                    mesh.verts.len() as u32 - 1
                })
            });
            mesh.triangles.push(t);
        };
        let edge = |a: u32, b: u32| Corner::E(a.min(b), a.max(b));
        for t in tris {
            let ms = t.map(|v| verts[v as usize].1);
            let v = t.map(Corner::V);
            if ms[0] == ms[1] && ms[1] == ms[2] {
                emit(ms[0], v, &mut vertex);
            } else if ms[0] != ms[1] && ms[1] != ms[2] && ms[0] != ms[2] {
                let mut c = t;
                c.sort_unstable();
                let g = Corner::C(c[0], c[1], c[2]);
                for k in 0..3 {
                    let (a, b, z) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    emit(ms[k], [Corner::V(a), edge(a, b), g], &mut vertex);
                    emit(ms[k], [Corner::V(a), g, edge(z, a)], &mut vertex);
                }
            } else {
                // the odd corner first, keeping the winding
                let k = if ms[1] == ms[2] { 0 } else if ms[0] == ms[2] { 1 } else { 2 };
                let (c, a, b) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let (ca, cb) = (edge(c, a), edge(c, b));
                emit(ms[k], [Corner::V(c), ca, cb], &mut vertex);
                let other = ms[(k + 1) % 3];
                emit(other, [ca, Corner::V(a), Corner::V(b)], &mut vertex);
                emit(other, [ca, Corner::V(b), cb], &mut vertex);
            }
        }
        out
    }
}

/// A corner of an output triangle: a mesh vertex, the middle of an edge,
/// or a triangle's centre (by the vertices').
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Corner {
    V(u32),
    E(u32, u32),
    C(u32, u32, u32),
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// `p` in the frame `place` puts a primitive in (`place` is a rotation
/// and a move).
fn local(place: &Xf, p: [f32; 3]) -> [f32; 3] {
    let d = sub(p, place.t);
    [dot(place.m[0], d), dot(place.m[1], d), dot(place.m[2], d)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sphere_meshes_closed_with_outward_normals_on_its_surface() {
        let mut s = Sculpt::default();
        s.add("m", Kind::Ellipsoid { r: [2.0; 3] }, &Xf::ID, 0.0);
        let meshes = s.mesh(0.25, 8.0, None);
        let m = &meshes["m"];
        assert!(m.triangles.len() > 200);
        for v in &m.verts {
            assert!((len(v.pos) - 2.0).abs() < 0.05, "{:?}", v.pos);
            assert!(dot(v.normal, v.pos) / len(v.pos) > 0.95);
        }
        for t in &m.triangles {
            let p = t.map(|i| m.verts[i as usize].pos);
            let c = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            assert!(dot(c, p[0]) > 0.0, "a triangle faces in");
        }
    }

    #[test]
    fn a_cut_makes_a_bore_and_paint_and_wear_change_materials() {
        let mut s = Sculpt::default();
        s.add("body", Kind::RoundBox { h: [3.0, 1.0, 1.0], r: 0.05 }, &Xf::ID, 0.0);
        s.cut(Kind::Cyl { x0: 1.0, x1: 4.0, r: 0.4, e: 0.0 }, &Xf::ID, 0.0);
        s.paint("band", Kind::RoundBox { h: [0.5, 2.0, 2.0], r: 0.0 }, &Xf::at([-1.0, 0.0, 0.0]));
        assert!(s.eval([2.0, 0.0, 0.0]).0 > 0.0, "the bore is empty");
        assert!(s.eval([-2.0, 0.0, 0.0]).0 < 0.0);
        let meshes = s.mesh(0.1, 8.0, Some((&["body"], "edge", 0.2)));
        assert!(meshes.contains_key("band") && meshes.contains_key("edge") && meshes.contains_key("body"));
    }

    #[test]
    fn a_smooth_union_fills_the_join() {
        let mut s = Sculpt::default();
        s.add("m", Kind::Ellipsoid { r: [1.0; 3] }, &Xf::ID, 0.0);
        s.add("m", Kind::Ellipsoid { r: [1.0; 3] }, &Xf::at([1.8, 0.0, 0.0]), 0.8);
        assert!(s.eval([0.9, 0.0, 0.5]).0 < 0.0, "the waist is filled");
    }
}
