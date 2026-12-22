//! Writing MD3 models (the engine's animated model format: vertex frames
//! and tags), and a small mesh builder for the shapes Ferrovane's models
//! are made of. The format is read by the renderer (`tr_model.rs`); tags
//! (`tag_weapon`, `tag_torso`, `tag_head`, `tag_flash`) are what glTF can't
//! carry, which is why the game's models are MD3.

use std::f32::consts::TAU;

/// A vertex of one frame: position and unit normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
}

/// A surface: one shader, the same triangles in every frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Surface {
    pub name: String,
    pub shader: String,
    /// Triangles, counter-clockwise seen from outside (they are written
    /// clockwise, the MD3 front face).
    pub triangles: Vec<[u32; 3]>,
    pub st: Vec<[f32; 2]>,
    /// `frames[f][v]`.
    pub frames: Vec<Vec<Vertex>>,
}

/// A tag: a named frame of reference (origin and three axes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tag {
    pub origin: [f32; 3],
    pub axis: [[f32; 3]; 3],
}

impl Tag {
    /// A tag at `origin` with the model's own axes.
    pub fn at(origin: [f32; 3]) -> Tag {
        Tag { origin, axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }
    }

    /// A tag at `origin` turned by `pitch` (about y, nose down positive)
    /// and then `yaw` (about z), in radians.
    pub fn turned(origin: [f32; 3], pitch: f32, yaw: f32) -> Tag {
        let (sp, cp) = pitch.sin_cos();
        let (sy, cy) = yaw.sin_cos();
        let forward = [cp * cy, cp * sy, -sp];
        let left = [-sy, cy, 0.0];
        let up = [sp * cy, sp * sy, cp];
        Tag { origin, axis: [forward, left, up] }
    }
}

/// An MD3 model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub name: String,
    pub frames: usize,
    /// Tag names, and `tags[f][t]` per frame.
    pub tag_names: Vec<String>,
    pub tags: Vec<Vec<Tag>>,
    pub surfaces: Vec<Surface>,
}

/// The MD3 normal encoding (`latitude << 8 | longitude`, as the renderer
/// decodes it in `decode_md3_normal`).
pub fn encode_normal(n: [f32; 3]) -> i16 {
    let lng = n[2].clamp(-1.0, 1.0).acos();
    let lat = n[1].atan2(n[0]);
    let byte = |a: f32| ((a / TAU * 256.0).round() as i32).rem_euclid(256);
    ((byte(lat) << 8) | byte(lng)) as u16 as i16
}

fn put_str(out: &mut Vec<u8>, s: &str, len: usize) {
    let mut b = s.as_bytes().to_vec();
    b.truncate(len - 1);
    b.resize(len, 0);
    out.extend_from_slice(&b);
}

fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

impl Model {
    /// The bounds of frame `f` over all surfaces.
    fn bounds(&self, f: usize) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for s in &self.surfaces {
            for v in &s.frames[f] {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.pos[k]);
                    hi[k] = hi[k].max(v.pos[k]);
                }
            }
        }
        if lo[0] > hi[0] {
            return ([0.0; 3], [0.0; 3]);
        }
        (lo, hi)
    }

    /// The model as an MD3 file.
    ///
    /// Panics if a surface's frame count, vertex count or indices don't
    /// match, or if it exceeds the engine's limits (1000 vertices, 64
    /// surfaces).
    pub fn to_md3(&self) -> Vec<u8> {
        assert!(self.frames > 0 && self.surfaces.len() <= 32, "{}: frames or surfaces", self.name);
        assert_eq!(self.tags.len(), if self.tag_names.is_empty() { self.tags.len() } else { self.frames });
        let mut out = Vec::new();
        let header = 108;
        let frames_size = 56 * self.frames;
        let tags_size = 112 * self.tag_names.len() * self.frames;
        // header
        out.extend_from_slice(b"IDP3");
        put_i32(&mut out, 15);
        put_str(&mut out, &self.name, 64);
        put_i32(&mut out, 0);
        put_i32(&mut out, self.frames as i32);
        put_i32(&mut out, self.tag_names.len() as i32);
        put_i32(&mut out, self.surfaces.len() as i32);
        put_i32(&mut out, 0);
        let ofs_frames = header;
        let ofs_tags = ofs_frames + frames_size;
        let ofs_surfaces = ofs_tags + tags_size;
        put_i32(&mut out, ofs_frames as i32);
        put_i32(&mut out, ofs_tags as i32);
        put_i32(&mut out, ofs_surfaces as i32);
        let end_pos = out.len();
        put_i32(&mut out, 0); // ofsEnd, patched below
        // frames
        for f in 0..self.frames {
            let (lo, hi) = self.bounds(f);
            for v in lo.iter().chain(hi.iter()) {
                put_f32(&mut out, *v);
            }
            for _ in 0..3 {
                put_f32(&mut out, 0.0);
            }
            let r = (0..3).map(|k| lo[k].abs().max(hi[k].abs()).powi(2)).sum::<f32>().sqrt();
            put_f32(&mut out, r);
            put_str(&mut out, &format!("frame{f}"), 16);
        }
        // tags, frame by frame
        for f in 0..self.frames {
            for (t, name) in self.tag_names.iter().enumerate() {
                let tag = self.tags[f][t];
                put_str(&mut out, name, 64);
                for v in tag.origin {
                    put_f32(&mut out, v);
                }
                for a in tag.axis {
                    for v in a {
                        put_f32(&mut out, v);
                    }
                }
            }
        }
        // surfaces
        for s in &self.surfaces {
            let nv = s.st.len();
            assert!(nv > 0 && nv < 1000, "{}/{}: {nv} vertices", self.name, s.name);
            assert_eq!(s.frames.len(), self.frames, "{}/{}: frames", self.name, s.name);
            assert!(s.frames.iter().all(|f| f.len() == nv), "{}/{}: vertices per frame", self.name, s.name);
            assert!(s.triangles.iter().flatten().all(|&i| (i as usize) < nv), "{}/{}: index", self.name, s.name);
            let start = out.len();
            let shaders = 108;
            let tris = shaders + 68;
            let st = tris + 12 * s.triangles.len();
            let xyz = st + 8 * nv;
            let end = xyz + 8 * nv * self.frames;
            out.extend_from_slice(b"IDP3");
            put_str(&mut out, &s.name, 64);
            put_i32(&mut out, 0);
            put_i32(&mut out, self.frames as i32);
            put_i32(&mut out, 1);
            put_i32(&mut out, nv as i32);
            put_i32(&mut out, s.triangles.len() as i32);
            put_i32(&mut out, tris as i32);
            put_i32(&mut out, shaders as i32);
            put_i32(&mut out, st as i32);
            put_i32(&mut out, xyz as i32);
            put_i32(&mut out, end as i32);
            put_str(&mut out, &s.shader, 64);
            put_i32(&mut out, 0);
            for t in &s.triangles {
                // MD3 front faces are clockwise
                for i in [t[0], t[2], t[1]] {
                    put_i32(&mut out, i as i32);
                }
            }
            for uv in &s.st {
                put_f32(&mut out, uv[0]);
                put_f32(&mut out, uv[1]);
            }
            for frame in &s.frames {
                for v in frame {
                    for k in 0..3 {
                        let q = (v.pos[k] * 64.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                        out.extend_from_slice(&q.to_le_bytes());
                    }
                    out.extend_from_slice(&encode_normal(v.normal).to_le_bytes());
                }
            }
            assert_eq!(out.len() - start, end);
        }
        let total = out.len() as i32;
        out[end_pos..end_pos + 4].copy_from_slice(&total.to_le_bytes());
        out
    }
}

/// A placement: a linear map (rotations, scales) then a move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xf {
    /// Columns: where x, y and z go.
    pub m: [[f32; 3]; 3],
    pub t: [f32; 3],
}

impl Xf {
    pub const ID: Xf = Xf { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] };

    /// A move by `t`.
    pub fn at(t: [f32; 3]) -> Xf {
        Xf { t, ..Xf::ID }
    }

    /// A turn by `a` radians about axis `k` (0 x, 1 y, 2 z), right-handed.
    pub fn turn(k: usize, a: f32) -> Xf {
        let (s, c) = a.sin_cos();
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        let mut m = Xf::ID.m;
        m[u][u] = c;
        m[u][v] = s;
        m[v][u] = -s;
        m[v][v] = c;
        Xf { m, t: [0.0; 3] }
    }

    /// The lathe's x axis turned onto axis `k`: x → k (y for 1, z for 2).
    pub fn axis(k: usize) -> Xf {
        match k {
            0 => Xf::ID,
            1 => Xf { m: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] },
            _ => Xf { m: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]], t: [0.0; 3] },
        }
    }

    /// A scale per axis.
    pub fn scale(s: [f32; 3]) -> Xf {
        Xf { m: [[s[0], 0.0, 0.0], [0.0, s[1], 0.0], [0.0, 0.0, s[2]]], t: [0.0; 3] }
    }

    pub fn vector(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        [
            m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
            m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
            m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
        ]
    }

    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let v = self.vector(p);
        [v[0] + self.t[0], v[1] + self.t[1], v[2] + self.t[2]]
    }

    /// `self`, then `next`.
    pub fn then(&self, next: &Xf) -> Xf {
        Xf { m: self.m.map(|c| next.vector(c)), t: next.point(self.t) }
    }
}

/// A mesh being built in one frame: vertices, texture coordinates and
/// counter-clockwise triangles.
#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub verts: Vec<Vertex>,
    pub st: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt().max(1e-6);
    [a[0] / l, a[1] / l, a[2] / l]
}

impl Mesh {
    /// A flat quad `a b c d` (counter-clockwise from outside), mapped with
    /// `uv` (one corner each).
    pub fn quad(&mut self, p: [[f32; 3]; 4], uv: [[f32; 2]; 4]) {
        let n = normalize(cross(sub(p[1], p[0]), sub(p[3], p[0])));
        let base = self.verts.len() as u32;
        for i in 0..4 {
            self.verts.push(Vertex { pos: p[i], normal: n });
            self.st.push(uv[i]);
        }
        self.triangles.push([base, base + 1, base + 2]);
        self.triangles.push([base, base + 2, base + 3]);
    }

    /// An axis-aligned box from `lo` to `hi`, texture repeating every
    /// `tile` units.
    pub fn cuboid(&mut self, lo: [f32; 3], hi: [f32; 3], tile: f32) {
        let [x0, y0, z0] = lo;
        let [x1, y1, z1] = hi;
        let t = |a: f32, b: f32| [a / tile, b / tile];
        // +x, -x, +y, -y, +z, -z
        self.quad([[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]], [t(y0, z0), t(y1, z0), t(y1, z1), t(y0, z1)]);
        self.quad([[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]], [t(y1, z0), t(y0, z0), t(y0, z1), t(y1, z1)]);
        self.quad([[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]], [t(x1, z0), t(x0, z0), t(x0, z1), t(x1, z1)]);
        self.quad([[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [t(x0, z0), t(x1, z0), t(x1, z1), t(x0, z1)]);
        self.quad([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], [t(x0, y0), t(x1, y0), t(x1, y1), t(x0, y1)]);
        self.quad([[x0, y1, z0], [x1, y1, z0], [x1, y0, z0], [x0, y0, z0]], [t(x0, y1), t(x1, y1), t(x1, y0), t(x0, y0)]);
    }

    /// A cylinder along `axis` (0 x, 1 y, 2 z) from `a` to `b` on it, at
    /// (`c0`, `c1`) on the other two axes, `radius`, `sides` facets, with
    /// caps.
    pub fn cylinder(&mut self, axis: usize, a: f32, b: f32, centre: [f32; 2], radius: f32, sides: usize) {
        let (u, v) = match axis {
            0 => (1, 2),
            1 => (2, 0),
            _ => (0, 1),
        };
        let point = |t: f32, ang: f32| {
            let mut p = [0.0; 3];
            p[axis] = t;
            p[u] = centre[0] + radius * ang.cos();
            p[v] = centre[1] + radius * ang.sin();
            p
        };
        for i in 0..sides {
            let (a0, a1) = (i as f32 / sides as f32 * TAU, (i + 1) as f32 / sides as f32 * TAU);
            let (s0, s1) = (i as f32 / sides as f32, (i + 1) as f32 / sides as f32);
            let base = self.verts.len() as u32;
            for (t, ang, uv) in [(a, a0, [s0, 0.0]), (a, a1, [s1, 0.0]), (b, a1, [s1, 1.0]), (b, a0, [s0, 1.0])] {
                let mut n = [0.0; 3];
                n[u] = ang.cos();
                n[v] = ang.sin();
                self.verts.push(Vertex { pos: point(t, ang), normal: n });
                self.st.push(uv);
            }
            self.triangles.push([base, base + 1, base + 2]);
            self.triangles.push([base, base + 2, base + 3]);
        }
        for (t, sign) in [(a, -1.0f32), (b, 1.0)] {
            let mut n = [0.0; 3];
            n[axis] = sign;
            let base = self.verts.len() as u32;
            let mut c = [0.0; 3];
            c[axis] = t;
            c[u] = centre[0];
            c[v] = centre[1];
            self.verts.push(Vertex { pos: c, normal: n });
            self.st.push([0.5, 0.5]);
            for i in 0..sides {
                let ang = i as f32 / sides as f32 * TAU;
                self.verts.push(Vertex { pos: point(t, ang), normal: n });
                self.st.push([0.5 + 0.5 * ang.cos(), 0.5 + 0.5 * ang.sin()]);
            }
            for i in 0..sides as u32 {
                let (p, q) = (base + 1 + i, base + 1 + (i + 1) % sides as u32);
                // (u, v, axis) is right-handed, so p → q turns about
                // +axis: counter-clockwise seen from the far cap's outside
                self.triangles.push(if sign > 0.0 { [base, p, q] } else { [base, q, p] });
            }
        }
    }

    /// A UV sphere at `centre`.
    pub fn sphere(&mut self, centre: [f32; 3], radius: f32, rings: usize, sides: usize) {
        let base = self.verts.len() as u32;
        for r in 0..=rings {
            let phi = r as f32 / rings as f32 * std::f32::consts::PI;
            for s in 0..=sides {
                let th = s as f32 / sides as f32 * TAU;
                let n = [phi.sin() * th.cos(), phi.sin() * th.sin(), phi.cos()];
                self.verts.push(Vertex { pos: [centre[0] + radius * n[0], centre[1] + radius * n[1], centre[2] + radius * n[2]], normal: n });
                self.st.push([s as f32 / sides as f32, r as f32 / rings as f32]);
            }
        }
        let row = sides as u32 + 1;
        for r in 0..rings as u32 {
            for s in 0..sides as u32 {
                let (a, b) = (base + r * row + s, base + (r + 1) * row + s);
                self.triangles.push([a, b, b + 1]);
                self.triangles.push([a, b + 1, a + 1]);
            }
        }
    }

    /// Moves the mesh by `d`.
    pub fn translate(&mut self, d: [f32; 3]) {
        for v in &mut self.verts {
            for (p, d) in v.pos.iter_mut().zip(d) {
                *p += d;
            }
        }
    }

    /// Rotates the mesh about the z axis through the origin by `yaw`, then
    /// about the y axis by `pitch` (radians).
    pub fn rotate(&mut self, pitch: f32, yaw: f32) {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let r = |p: [f32; 3]| {
            let q = [p[0] * cy - p[1] * sy, p[0] * sy + p[1] * cy, p[2]];
            [q[0] * cp + q[2] * sp, q[1], -q[0] * sp + q[2] * cp]
        };
        for v in &mut self.verts {
            v.pos = r(v.pos);
            v.normal = r(v.normal);
        }
    }

    /// Applies `xf` to the positions and normals.
    pub fn transform(&mut self, xf: &Xf) {
        for v in &mut self.verts {
            v.pos = xf.point(v.pos);
            v.normal = normalize(xf.vector(v.normal));
        }
    }

    /// A flat polygon (3 or 4 corners) whose front faces `n`, whatever
    /// order `p` is in; mapped by projecting onto the plane most facing `n`
    /// at `tile` units a repeat.
    pub fn facet(&mut self, p: &[[f32; 3]], n: [f32; 3], tile: f32) {
        let face = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        let flip = face[0] * n[0] + face[1] * n[1] + face[2] * n[2] < 0.0;
        let a = [n[0].abs(), n[1].abs(), n[2].abs()];
        let (u, v) = if a[0] >= a[1] && a[0] >= a[2] {
            (1, 2)
        } else if a[1] >= a[2] {
            (0, 2)
        } else {
            (0, 1)
        };
        let base = self.verts.len() as u32;
        for q in p {
            self.verts.push(Vertex { pos: *q, normal: n });
            self.st.push([q[u] / tile, -q[v] / tile]);
        }
        let k = p.len() as u32;
        for i in 1..k - 1 {
            self.triangles.push(if flip { [base, base + i + 1, base + i] } else { [base, base + i, base + i + 1] });
        }
    }

    /// A box from `lo` to `hi` with its edges cut at 45° by `bevel`: the
    /// six faces go into `self`, the twelve edge strips and eight corners
    /// into `edges` (drawn in another material: the worn metal a painted
    /// part shows at its edges). Texture repeating every `tile` units.
    pub fn bevel_box(&mut self, edges: &mut Mesh, lo: [f32; 3], hi: [f32; 3], bevel: f32, tile: f32) {
        let c = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
        let h = [(hi[0] - lo[0]) * 0.5, (hi[1] - lo[1]) * 0.5, (hi[2] - lo[2]) * 0.5];
        let b = bevel.min(h[0]).min(h[1]).min(h[2]) * 0.999;
        // a point given per axis as (sign, inset)
        let at = |s: [f32; 3], inset: [bool; 3]| {
            let mut p = [0.0; 3];
            for k in 0..3 {
                p[k] = c[k] + s[k] * (h[k] - if inset[k] { b } else { 0.0 });
            }
            p
        };
        for a in 0..3 {
            let (u, v) = ((a + 1) % 3, (a + 2) % 3);
            for sa in [-1.0f32, 1.0] {
                let mut n = [0.0; 3];
                n[a] = sa;
                let corner = |su: f32, sv: f32| {
                    let mut s = [0.0; 3];
                    s[a] = sa;
                    s[u] = su;
                    s[v] = sv;
                    let mut inset = [true; 3];
                    inset[a] = false;
                    at(s, inset)
                };
                self.facet(&[corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)], n, tile);
            }
        }
        for a in 0..3 {
            let c2 = (a + 1) % 3;
            let t = (a + 2) % 3;
            for sa in [-1.0f32, 1.0] {
                for sc in [-1.0f32, 1.0] {
                    let mut n = [0.0; 3];
                    n[a] = sa;
                    n[c2] = sc;
                    let p = |on_a: bool, st: f32| {
                        let mut s = [0.0; 3];
                        s[a] = sa;
                        s[c2] = sc;
                        s[t] = st;
                        let mut inset = [true; 3];
                        if on_a {
                            inset[a] = false;
                        } else {
                            inset[c2] = false;
                        }
                        at(s, inset)
                    };
                    edges.facet(&[p(true, -1.0), p(true, 1.0), p(false, 1.0), p(false, -1.0)], normalize(n), tile);
                }
            }
        }
        for sx in [-1.0f32, 1.0] {
            for sy in [-1.0f32, 1.0] {
                for sz in [-1.0f32, 1.0] {
                    let s = [sx, sy, sz];
                    edges.facet(&[at(s, [false, true, true]), at(s, [true, false, true]), at(s, [true, true, false])], normalize(s), tile);
                }
            }
        }
    }

    /// A solid of revolution about the x axis: `profile` is (x, radius)
    /// points, in order; `sides` facets around. Neighbouring segments
    /// share their normal where they meet at less than 35° (curved), a
    /// crease otherwise (machined). An end with a radius above zero is
    /// left open: start and end the profile on the axis to close it.
    /// Texture: u around (`round(2π r_max / tile)` repeats), v along the
    /// profile's length at `tile` units a repeat.
    pub fn lathe(&mut self, profile: &[[f32; 2]], sides: usize, tile: f32) {
        let segs: Vec<([f32; 2], f32)> = profile
            .windows(2)
            .map(|w| {
                let (dx, dr) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
                let l = (dx * dx + dr * dr).sqrt().max(1e-6);
                ([-dr / l, dx / l], l)
            })
            .collect();
        let rmax = profile.iter().fold(0.0f32, |m, p| m.max(p[1]));
        let urep = ((TAU * rmax / tile).round()).max(1.0);
        let smooth = |a: [f32; 2], b: [f32; 2]| {
            if a[0] * b[0] + a[1] * b[1] > 0.82 {
                let s = [a[0] + b[0], a[1] + b[1]];
                let l = (s[0] * s[0] + s[1] * s[1]).sqrt();
                [s[0] / l, s[1] / l]
            } else {
                a
            }
        };
        let mut along = 0.0;
        for (i, (n, l)) in segs.iter().enumerate() {
            let n0 = if i > 0 { smooth(*n, segs[i - 1].0) } else { *n };
            let n1 = if i + 1 < segs.len() { smooth(*n, segs[i + 1].0) } else { *n };
            let (p0, p1) = (profile[i], profile[i + 1]);
            let (v0, v1) = (along / tile, (along + l) / tile);
            along += l;
            if p0[1] <= 0.0 && p1[1] <= 0.0 {
                continue;
            }
            let base = self.verts.len() as u32;
            for k in 0..=sides {
                let ang = k as f32 / sides as f32 * TAU;
                let (s, c) = ang.sin_cos();
                for (p, nn, v) in [(p0, n0, v0), (p1, n1, v1)] {
                    self.verts.push(Vertex { pos: [p[0], p[1] * c, p[1] * s], normal: normalize([nn[0], nn[1] * c, nn[1] * s]) });
                    self.st.push([k as f32 / sides as f32 * urep, v]);
                }
            }
            for k in 0..sides as u32 {
                let (a, b) = (base + 2 * k, base + 2 * k + 2);
                // (x, y, z) right-handed, the angle turning y to z: going
                // up the profile and round is counter-clockwise from out
                self.triangles.push([a, b, b + 1]);
                self.triangles.push([a, b + 1, a + 1]);
            }
        }
    }

    /// A round tube of `radius` along the polyline `path` (a cable or a
    /// hose), `sides` facets, open ends; u around, v along at `tile`.
    pub fn tube(&mut self, path: &[[f32; 3]], radius: f32, sides: usize, tile: f32) {
        let dir = |i: usize| {
            let (a, b) = (path[i.saturating_sub(1)], path[(i + 1).min(path.len() - 1)]);
            normalize(sub(b, a))
        };
        // a frame carried along the path without twisting
        let t0 = dir(0);
        let up = if t0[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let mut side = normalize(cross(t0, up));
        let mut along = 0.0;
        let base = self.verts.len() as u32;
        for i in 0..path.len() {
            let t = dir(i);
            let d = side[0] * t[0] + side[1] * t[1] + side[2] * t[2];
            side = normalize([side[0] - d * t[0], side[1] - d * t[1], side[2] - d * t[2]]);
            let other = cross(t, side);
            if i > 0 {
                let s = sub(path[i], path[i - 1]);
                along += (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
            }
            for k in 0..=sides {
                let ang = k as f32 / sides as f32 * TAU;
                let (s, c) = ang.sin_cos();
                let n = [side[0] * c + other[0] * s, side[1] * c + other[1] * s, side[2] * c + other[2] * s];
                let p = path[i];
                self.verts.push(Vertex { pos: [p[0] + n[0] * radius, p[1] + n[1] * radius, p[2] + n[2] * radius], normal: n });
                self.st.push([k as f32 / sides as f32, along / tile]);
            }
        }
        let row = sides as u32 + 1;
        for i in 0..path.len() as u32 - 1 {
            for k in 0..sides as u32 {
                let (a, b) = (base + i * row + k, base + (i + 1) * row + k);
                self.triangles.push([a, a + 1, b + 1]);
                self.triangles.push([a, b + 1, b]);
            }
        }
    }

    /// Appends `other`.
    pub fn append(&mut self, other: &Mesh) {
        let base = self.verts.len() as u32;
        self.verts.extend_from_slice(&other.verts);
        self.st.extend_from_slice(&other.st);
        self.triangles.extend(other.triangles.iter().map(|t| t.map(|i| i + base)));
    }

    /// The mesh cut into pieces of at most `max_verts` vertices and
    /// `max_tris` triangles (MD3's surfaces hold under 1000 vertices,
    /// `SHADER_MAX_VERTEXES`), whole triangles each.
    pub fn split(&self, max_verts: usize, max_tris: usize) -> Vec<Mesh> {
        let mut out = vec![Mesh::default()];
        let mut map: Vec<u32> = vec![u32::MAX; self.verts.len()];
        for t in &self.triangles {
            let cur = out.last().unwrap();
            let new = t.iter().filter(|&&i| map[i as usize] == u32::MAX).count();
            if cur.verts.len() + new > max_verts || cur.triangles.len() >= max_tris {
                out.push(Mesh::default());
                map.fill(u32::MAX);
            }
            let cur = out.last_mut().unwrap();
            let tri = t.map(|i| {
                if map[i as usize] == u32::MAX {
                    map[i as usize] = cur.verts.len() as u32;
                    cur.verts.push(self.verts[i as usize]);
                    cur.st.push(self.st[i as usize]);
                }
                map[i as usize]
            });
            cur.triangles.push(tri);
        }
        out.retain(|m| !m.triangles.is_empty());
        out
    }

    /// A one-frame surface of this mesh.
    pub fn surface(&self, name: &str, shader: &str) -> Surface {
        Surface {
            name: name.to_owned(),
            shader: shader.to_owned(),
            triangles: self.triangles.clone(),
            st: self.st.clone(),
            frames: vec![self.verts.clone()],
        }
    }
}

/// A one-frame model of `surfaces` with `tags`.
pub fn static_model(name: &str, surfaces: Vec<Surface>, tags: &[(&str, Tag)]) -> Model {
    Model {
        name: name.to_owned(),
        frames: 1,
        tag_names: tags.iter().map(|(n, _)| n.to_string()).collect(),
        tags: if tags.is_empty() { vec![] } else { vec![tags.iter().map(|(_, t)| *t).collect()] },
        surfaces,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_i32(b: &[u8], at: usize) -> i32 {
        i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn a_box_writes_a_consistent_md3() {
        let mut m = Mesh::default();
        m.cuboid([-4.0, -4.0, 0.0], [4.0, 4.0, 8.0], 16.0);
        let model = static_model("box", vec![m.surface("box", "fv/box")], &[("tag_flash", Tag::at([4.0, 0.0, 4.0]))]);
        let b = model.to_md3();
        assert_eq!(&b[0..4], b"IDP3");
        assert_eq!(read_i32(&b, 4), 15);
        assert_eq!(read_i32(&b, 76), 1); // frames
        assert_eq!(read_i32(&b, 80), 1); // tags
        assert_eq!(read_i32(&b, 84), 1); // surfaces
        assert_eq!(read_i32(&b, 104) as usize, b.len()); // ofsEnd
        let surf = read_i32(&b, 100) as usize;
        assert_eq!(&b[surf..surf + 4], b"IDP3");
        // ident, name[64], flags, then frames, shaders, vertices, triangles
        assert_eq!(read_i32(&b, surf + 72), 1); // frames
        assert_eq!(read_i32(&b, surf + 76), 1); // shaders
        assert_eq!(read_i32(&b, surf + 80), 24); // vertices
        assert_eq!(read_i32(&b, surf + 84), 12); // triangles
    }

    #[test]
    fn normals_encode_like_the_renderer_decodes() {
        // straight up: longitude 0; along +x: latitude 0, longitude 64
        assert_eq!(encode_normal([0.0, 0.0, 1.0]) & 0xff, 0);
        assert_eq!(encode_normal([1.0, 0.0, 0.0]), 64);
        assert_eq!((encode_normal([0.0, 1.0, 0.0]) >> 8) & 0xff, 64);
    }

    #[test]
    fn faces_point_outwards() {
        let mut m = Mesh::default();
        m.cuboid([-1.0; 3], [1.0; 3], 1.0);
        for axis in 0..3 {
            m.cylinder(axis, -1.0, 1.0, [0.0, 0.0], 0.5, 8);
        }
        m.sphere([0.0; 3], 0.7, 6, 8);
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.verts[i as usize].pos);
            let n = cross(sub(b, a), sub(c, a));
            let centre = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0, (a[2] + b[2] + c[2]) / 3.0];
            // degenerate triangles at the sphere's poles have no direction
            let area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!(area < 1e-6 || n[0] * centre[0] + n[1] * centre[1] + n[2] * centre[2] > 0.0, "{t:?}");
        }
    }
}
