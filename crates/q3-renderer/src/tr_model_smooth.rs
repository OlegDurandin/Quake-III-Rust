//! `r_smoothModels` (our extension): rounder MD3 models.
//!
//! Each surface is subdivided once at load, every triangle into four,
//! and the new vertex on each edge is bent out along the vertex normals
//! (Phong tessellation, Boubekeur and Alexa 2008, with `alpha`
//! [`ALPHA`]): curved parts (heads, armour, health spheres, barrels) get
//! rounder silhouettes, flat parts stay flat. The result is an ordinary
//! [`Md3`] of four times the triangles, so the rest of the renderer (both
//! back ends, shadows, marks) draws it unchanged.
//!
//! - **No cracks**: an edge's new position depends only on the positions
//!   and normals at its ends, so the triangles on both sides of it agree.
//!   Vertexes duplicated along a texture seam are welded by position (in
//!   every frame) for this; each side keeps its own texture coordinates.
//! - **Hard edges stay hard**: where the triangles on the two sides of an
//!   edge have different normals at its ends (a crease of the model), or
//!   meet at more than 50 degrees whatever the normals say, and
//!   on the open border of a surface (the neck of a head, the cut of a
//!   barrel, where another surface or model joins), the new vertex is the
//!   plain midpoint.
//! - **No bulges**: a new vertex moves no further off its edge than the
//!   arc of a circle through its ends at right angles to their normals
//!   ([`arc_rise`]), at most [`MAX_BEND`] of its length and
//!   [`MAX_BEND_HEIGHT`] of the height of the thinnest triangle on it. An
//!   edge along a cylinder (alike normals at its ends) stays straight
//!   however long it is; a sliver (the shotgun's sight, Orbb's antenna)
//!   stays thin.
//! - **Boxes stay boxes**: where a vertex normal leans more than 40
//!   degrees off a face at it ([`CURVED`]), it is the normals of a
//!   corner averaged (as on the weapons), not a curve; the edge stays
//!   straight.
//! - **Limits**: a surface that would pass [`SHADER_MAX_VERTEXES`] or
//!   [`SHADER_MAX_INDEXES`] (19 of the 700 retail ones, such as the
//!   shotgun's and Orbb's legs) is cut into several surfaces of the same
//!   name and shaders that fit ([`split`]); the vertexes along the cuts
//!   are copied, at the same places, so the cuts do not crack either.
//!
//! The vertexes are stored as MD3 stores them (1/64 unit positions,
//! 8-bit latitude/longitude normals), the frames' bounds and radius grown
//! to hold them.

use crate::qfiles::{MD3_XYZ_SCALE, Md3, Md3Surface, Md3XyzNormal, SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES};
use std::collections::HashMap;
use std::f32::consts::TAU;

/// How far the new vertexes move towards the curved surface: 0 is plain
/// subdivision, 1 the full Phong surface (which bulges a little).
pub const ALPHA: f32 = 0.75;

/// Two normals at one end of an edge count as the same above this cosine
/// (the 8-bit encoding moves a normal by up to ~1 degree).
const SAME_NORMAL: f32 = 0.995;

/// The faces on the two sides of an edge bending more than this (cosine
/// of 50 degrees) make it a hard edge, even if the model's normals were
/// averaged across it (as on the weapons): bent, it would bulge.
const HARD_EDGE: f32 = 0.64;

/// The most a new vertex moves off its edge, in edge lengths (a circle
/// cut into edges 45 degrees apart rises 0.1 of an edge above them).
const MAX_BEND: f32 = 0.12;

/// The most a new vertex moves off its edge, in heights of the thinnest
/// triangle on it: a sliver (a beam, a sight) stays a sliver.
const MAX_BEND_HEIGHT: f32 = 0.2;

/// A vertex normal further than this from a face at it (cosine of 40
/// degrees) is a corner's normals averaged (a box's), not a curve's: the
/// edges there stay straight. (Compared either way round: MD3 triangles
/// wind clockwise, so their cross products point in.)
const CURVED: f32 = 0.766;

/// How far the middle of the arc of a circle through the ends of an
/// edge of length `len`, at right angles to normals `angle` apart, rises
/// above the edge (its sagitta): what a new vertex may move at most, so a
/// long edge between alike normals (along a cylinder) stays straight.
pub fn arc_rise(len: f32, angle: f32) -> f32 {
    0.5 * len * (0.25 * angle).tan()
}

/// The MD3 normal `n` as a unit vector (`LerpMeshVertexes`'s decoding,
/// with exact sines).
pub fn decode_normal(n: i16) -> [f32; 3] {
    let n = n as u16;
    let lat = ((n >> 8) & 0xff) as f32 * TAU / 256.0;
    let lng = (n & 0xff) as f32 * TAU / 256.0;
    [lat.cos() * lng.sin(), lat.sin() * lng.sin(), lng.cos()]
}

/// A unit vector as an MD3 normal (as q3data encodes them: straight up
/// and down have latitude 0).
pub fn encode_normal(v: [f32; 3]) -> i16 {
    let byte = |a: f32| ((a * 256.0 / TAU).round() as i32).rem_euclid(256) as u16;
    let (lat, lng) = if v[0] == 0.0 && v[1] == 0.0 {
        (0, if v[2] > 0.0 { 0 } else { 128 })
    } else {
        (byte(v[1].atan2(v[0])), byte(v[2].clamp(-1.0, 1.0).acos()))
    };
    ((lat << 8) | lng) as i16
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { scale(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}

/// The Phong tessellation of the edge `a`–`b` with normals `na`, `nb` at
/// its middle: the midpoint projected onto the tangent planes at both
/// ends, the projections averaged, [`ALPHA`] of the way.
pub fn phong_midpoint(a: [f32; 3], b: [f32; 3], na: [f32; 3], nb: [f32; 3]) -> [f32; 3] {
    let q = scale(add(a, b), 0.5);
    let pa = sub(q, scale(na, dot(sub(q, a), na)));
    let pb = sub(q, scale(nb, dot(sub(q, b), nb)));
    add(scale(q, 1.0 - ALPHA), scale(add(pa, pb), 0.5 * ALPHA))
}

fn position(v: &Md3XyzNormal) -> [f32; 3] {
    v.xyz.map(|c| (c as f64 * MD3_XYZ_SCALE) as f32)
}

fn quantize(p: [f32; 3]) -> [i16; 3] {
    p.map(|c| (c as f64 / MD3_XYZ_SCALE).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16)
}

/// The most surfaces a model may have: the draw surfaces keep a
/// surface's index in a byte.
const MAX_SURFACES: usize = u8::MAX as usize + 1;

/// Subdivides every surface of `md3` ([`tr_model_smooth`](self)). False
/// if none was.
pub fn smooth_md3(md3: &mut Md3) -> bool {
    let mut any = false;
    let mut surfaces = Vec::with_capacity(md3.surfaces.len());
    for (i, surf) in md3.surfaces.iter().enumerate() {
        let left = md3.surfaces.len() - i - 1;
        match smooth_surface(surf) {
            Some(parts) if surfaces.len() + parts.len() + left <= MAX_SURFACES => {
                surfaces.extend(parts);
                any = true;
            }
            _ => surfaces.push(surf.clone()),
        }
    }
    md3.surfaces = surfaces;
    if any {
        // the frames' bounds and radius hold the moved vertexes
        for (f, frame) in md3.frames.iter_mut().enumerate() {
            for surf in &md3.surfaces {
                for v in &surf.xyz_normals[f * surf.num_verts..(f + 1) * surf.num_verts] {
                    let p = position(v);
                    for k in 0..3 {
                        frame.bounds[0].0[k] = frame.bounds[0].0[k].min(p[k]);
                        frame.bounds[1].0[k] = frame.bounds[1].0[k].max(p[k]);
                    }
                    let d = sub(p, frame.local_origin.0);
                    frame.radius = frame.radius.max(dot(d, d).sqrt());
                }
            }
        }
    }
    any
}

/// True if a surface of `verts` vertexes and `tris` triangles fits the
/// tessellator (`RB_CHECKOVERFLOW`).
fn fits(verts: usize, tris: usize) -> bool {
    verts < SHADER_MAX_VERTEXES && tris * 3 < SHADER_MAX_INDEXES
}

/// One surface subdivided, cut into parts that fit ([`split`]); `None`
/// if it is malformed.
pub fn smooth_surface(surf: &Md3Surface) -> Option<Vec<Md3Surface>> {
    subdivide(surf).map(split)
}

/// `surf` cut into surfaces that fit the tessellator, each with the
/// vertexes its triangles use: runs of its triangles in order, the four
/// children of one triangle together (subdivision emits them so).
pub fn split(surf: Md3Surface) -> Vec<Md3Surface> {
    if fits(surf.num_verts, surf.triangles.len()) {
        return vec![surf];
    }
    let nv = surf.num_verts;
    let surf = &surf;
    let part = |used: &[usize], triangles: Vec<[i32; 3]>| Md3Surface {
        num_verts: used.len(),
        triangles,
        st: used.iter().map(|&v| surf.st[v]).collect(),
        xyz_normals: (0..surf.num_frames).flat_map(|f| used.iter().map(move |&v| surf.xyz_normals[f * nv + v])).collect(),
        name: surf.name.clone(),
        flags: surf.flags,
        num_frames: surf.num_frames,
        shaders: surf.shaders.clone(),
    };
    let mut parts = Vec::new();
    let mut map = vec![-1i32; nv];
    let mut used: Vec<usize> = Vec::new();
    let mut triangles: Vec<[i32; 3]> = Vec::new();
    for group in surf.triangles.chunks(4) {
        let mut new: Vec<usize> = group.iter().flatten().map(|&v| v as usize).filter(|&v| map[v] < 0).collect();
        new.sort_unstable();
        new.dedup();
        if !fits(used.len() + new.len(), triangles.len() + group.len()) {
            parts.push(part(&used, std::mem::take(&mut triangles)));
            for &v in &used {
                map[v] = -1;
            }
            used.clear();
        }
        for t in group {
            triangles.push(t.map(|v| {
                let v = v as usize;
                if map[v] < 0 {
                    map[v] = used.len() as i32;
                    used.push(v);
                }
                map[v]
            }));
        }
    }
    if !triangles.is_empty() {
        parts.push(part(&used, triangles));
    }
    parts
}

/// One surface subdivided, whatever its size; `None` if it is malformed.
fn subdivide(surf: &Md3Surface) -> Option<Md3Surface> {
    let nv = surf.num_verts;
    let nf = surf.num_frames;
    if nv == 0 || nf == 0 || surf.xyz_normals.len() != nv * nf {
        return None;
    }
    // weld: vertexes at the same place in every frame
    let mut groups: HashMap<Vec<[i16; 3]>, usize> = HashMap::new();
    let group: Vec<usize> = (0..nv)
        .map(|v| {
            let key: Vec<[i16; 3]> = (0..nf).map(|f| surf.xyz_normals[f * nv + v].xyz).collect();
            let n = groups.len();
            *groups.entry(key).or_insert(n)
        })
        .collect();

    // the vertex edges (their new vertex) and the welded edges they lie on
    let mut mids: HashMap<(usize, usize), usize> = HashMap::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut welded: HashMap<(usize, usize), Vec<(usize, usize, usize)>> = HashMap::new();
    let mut triangles = Vec::with_capacity(surf.triangles.len() * 4);
    for (ti, t) in surf.triangles.iter().enumerate() {
        let t = t.map(|i| i as usize);
        let mut m = [0usize; 3];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let key = (a.min(b), a.max(b));
            m[k] = *mids.entry(key).or_insert_with(|| {
                edges.push(key);
                nv + edges.len() - 1
            });
            // oriented by the welded ends, so both sides compare end to end
            let (ga, gb) = (group[a], group[b]);
            let (wkey, ends) = if ga <= gb { ((ga, gb), (a, b)) } else { ((gb, ga), (b, a)) };
            welded.entry(wkey).or_default().push((ends.0, ends.1, ti));
        }
        let [a, b, c] = t.map(|i| i as i32);
        let [mab, mbc, mca] = m.map(|i| i as i32);
        triangles.extend([[a, mab, mca], [mab, b, mbc], [mca, mbc, c], [mab, mbc, mca]]);
    }
    let total = nv + edges.len();
    let edge_of: HashMap<(usize, usize), (usize, usize)> = welded
        .iter()
        .flat_map(|(w, list)| list.iter().map(move |&(a, b, _)| ((a.min(b), a.max(b)), *w)))
        .collect();

    let mut st = surf.st.clone();
    for &(a, b) in &edges {
        st.push([(surf.st[a][0] + surf.st[b][0]) * 0.5, (surf.st[a][1] + surf.st[b][1]) * 0.5]);
    }
    let mut xyz_normals = Vec::with_capacity(total * nf);
    for f in 0..nf {
        let frame = &surf.xyz_normals[f * nv..(f + 1) * nv];
        let normal: Vec<[f32; 3]> = frame.iter().map(|v| decode_normal(v.normal)).collect();
        let face: Vec<[f32; 3]> = surf
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| position(&frame[i as usize]));
                normalize(cross(sub(b, a), sub(c, a)))
            })
            .collect();
        // each welded edge's new position: bent if it is smooth inside the
        // surface (two or more sides, normals agreeing at both ends)
        let place: HashMap<(usize, usize), [f32; 3]> = welded
            .iter()
            .map(|(w, list)| {
                let (a0, b0, t0) = list[0];
                let smooth = list.len() >= 2
                    && list.iter().all(|&(a, b, t)| {
                        dot(normal[a], normal[a0]) > SAME_NORMAL
                            && dot(normal[b], normal[b0]) > SAME_NORMAL
                            && dot(face[t], face[t0]) > HARD_EDGE
                            && dot(face[t], normal[a]).abs() > CURVED
                            && dot(face[t], normal[b]).abs() > CURVED
                    });
                let (pa, pb) = (position(&frame[a0]), position(&frame[b0]));
                let mid = scale(add(pa, pb), 0.5);
                let p = if smooth {
                    let p = phong_midpoint(pa, pb, normal[a0], normal[b0]);
                    let edge = sub(pb, pa);
                    let len = dot(edge, edge).sqrt();
                    // the thinnest triangle's height over the edge
                    let height = list
                        .iter()
                        .map(|&(_, _, t)| {
                            let [x, y, z] = surf.triangles[t].map(|i| position(&frame[i as usize]));
                            let c = cross(sub(y, x), sub(z, x));
                            dot(c, c).sqrt() / len.max(1e-6)
                        })
                        .fold(f32::MAX, f32::min);
                    let angle = dot(normal[a0], normal[b0]).clamp(-1.0, 1.0).acos();
                    let max = arc_rise(len, angle).min(MAX_BEND * len).min(MAX_BEND_HEIGHT * height);
                    let off = sub(p, mid);
                    let len = dot(off, off).sqrt();
                    if len > max { add(mid, scale(off, max / len)) } else { p }
                } else {
                    mid
                };
                (*w, p)
            })
            .collect();
        xyz_normals.extend_from_slice(frame);
        for &(a, b) in &edges {
            let p = place[&edge_of[&(a, b)]];
            let n = normalize(add(normal[a], normal[b]));
            xyz_normals.push(Md3XyzNormal { xyz: quantize(p), normal: encode_normal(n) });
        }
    }
    Some(Md3Surface { num_verts: total, triangles, st, xyz_normals, ..surf.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qfiles::Md3Frame;

    #[test]
    fn a_circle_rises_by_its_sagitta() {
        // a quarter circle of radius 1: chord sqrt 2, rise 1 - cos 45
        let rise = arc_rise(2f32.sqrt(), std::f32::consts::FRAC_PI_2);
        assert!((rise - (1.0 - std::f32::consts::FRAC_1_SQRT_2)).abs() < 1e-5);
        assert_eq!(arc_rise(100.0, 0.0), 0.0);
    }

    #[test]
    fn normals_round_trip() {
        for lat in (0..256).step_by(7) {
            for lng in (1..128).step_by(5) {
                let n = ((lat << 8) | lng) as i16;
                let v = decode_normal(n);
                assert!(dot(decode_normal(encode_normal(v)), v) > 0.9999, "{lat} {lng}");
            }
        }
        assert!(dot(decode_normal(encode_normal([0.0, 0.0, 1.0])), [0.0, 0.0, 1.0]) > 0.9999);
        assert!(dot(decode_normal(encode_normal([0.0, 0.0, -1.0])), [0.0, 0.0, -1.0]) > 0.9999);
    }

    /// A one-frame surface of `verts` (position, normal) and `tris`.
    fn surface(verts: &[([f32; 3], [f32; 3])], tris: &[[i32; 3]]) -> Md3Surface {
        Md3Surface {
            name: "s".into(),
            num_frames: 1,
            num_verts: verts.len(),
            triangles: tris.to_vec(),
            st: verts.iter().map(|(p, _)| [p[0], p[1]]).collect(),
            xyz_normals: verts.iter().map(|&(p, n)| Md3XyzNormal { xyz: quantize(p), normal: encode_normal(n) }).collect(),
            ..Default::default()
        }
    }

    fn md3(s: Md3Surface) -> Md3 {
        Md3 { frames: vec![Md3Frame::default()], surfaces: vec![s], ..Default::default() }
    }

    const SEGS: usize = 16;
    const RINGS: usize = 8;

    /// A UV sphere of radius 32 with its true normals, [`SEGS`] around,
    /// [`RINGS`] from pole to pole. With `seam`, the column at longitude 0
    /// is a second set of vertexes at 360 (other texture coordinates), as
    /// a textured model has it.
    fn sphere(seam: bool) -> Md3Surface {
        let cols = if seam { SEGS + 1 } else { SEGS };
        let mut verts = vec![([0.0, 0.0, 32.0], [0.0, 0.0, 1.0])];
        for j in 1..RINGS {
            let th = std::f32::consts::PI * j as f32 / RINGS as f32;
            for i in 0..cols {
                let ph = TAU * i as f32 / SEGS as f32;
                let n = [th.sin() * ph.cos(), th.sin() * ph.sin(), th.cos()];
                verts.push((scale(n, 32.0), n));
            }
        }
        verts.push(([0.0, 0.0, -32.0], [0.0, 0.0, -1.0]));
        let south = verts.len() as i32 - 1;
        let v = |j: usize, i: usize| (1 + (j - 1) * cols + if seam { i } else { i % SEGS }) as i32;
        let mut tris = Vec::new();
        for i in 0..SEGS {
            tris.push([0, v(1, i), v(1, i + 1)]);
            tris.push([south, v(RINGS - 1, i + 1), v(RINGS - 1, i)]);
            for j in 1..RINGS - 1 {
                tris.push([v(j, i), v(j + 1, i), v(j + 1, i + 1)]);
                tris.push([v(j, i), v(j + 1, i + 1), v(j, i + 1)]);
            }
        }
        let mut s = surface(&verts, &tris);
        if seam {
            for (k, st) in s.st.iter_mut().enumerate() {
                *st = [k as f32, 0.0];
            }
        }
        s
    }

    /// Every new vertex of a smoothed sphere `s` (of `orig` vertexes)
    /// moved out from its edge's plain midpoint, and not past the sphere.
    fn rounded(s: &Md3Surface, orig: usize) {
        for (i, v) in s.xyz_normals.iter().enumerate() {
            let r = dot(position(v), position(v)).sqrt();
            if i < orig {
                assert!((r - 32.0).abs() < 0.03, "{i}: {r}");
            } else {
                // chords of 22.5 degrees sink to 31.4 in the middle
                assert!(r > 31.5 && r < 32.05, "{i}: {r}");
            }
        }
    }

    #[test]
    fn a_smooth_shape_rounds_out() {
        let orig = sphere(false);
        let mut m = md3(orig.clone());
        assert!(smooth_md3(&mut m));
        let s = &m.surfaces[0];
        assert_eq!(s.triangles.len(), 4 * orig.triangles.len());
        rounded(s, orig.num_verts);
        assert!(m.frames[0].radius >= 32.0 - 0.03);
    }

    #[test]
    fn clockwise_triangles_round_out_too() {
        // MD3 winds its triangles clockwise
        let mut orig = sphere(false);
        for t in &mut orig.triangles {
            t.swap(1, 2);
        }
        let mut m = md3(orig.clone());
        assert!(smooth_md3(&mut m));
        rounded(&m.surfaces[0], orig.num_verts);
    }

    /// Every new vertex of `s` (of `orig` vertexes) at its edge's plain
    /// midpoint.
    fn straight(s: &Md3Surface, orig: usize) {
        // children of one triangle: [a, mab, mca], [mab, b, mbc], [mca, mbc, c], ...
        let tris: Vec<[usize; 3]> = s.triangles.iter().map(|t| t.map(|v| v as usize)).collect();
        for t in tris.chunks(4) {
            let [a, mab, mca] = t[0];
            let [_, b, mbc] = t[1];
            let c = t[2][2];
            assert!(a < orig && b < orig && c < orig);
            for (m, x, y) in [(mab, a, b), (mbc, b, c), (mca, c, a)] {
                let mid = scale(add(position(&s.xyz_normals[x]), position(&s.xyz_normals[y])), 0.5);
                let d = sub(position(&s.xyz_normals[m]), mid);
                assert!(dot(d, d).sqrt() < 0.02, "{m}: {d:?}");
            }
        }
    }

    #[test]
    fn a_sliver_stays_thin() {
        // a beam: two long triangles a tenth of a unit wide, their normals
        // bent apart as a cylinder's
        let verts = [
            ([0.0, 0.0, 0.0], normalize([0.0, -1.0, 1.0])),
            ([32.0, 0.0, 0.0], normalize([0.0, -1.0, 1.0])),
            ([0.0, 0.1, 0.0], normalize([0.0, 1.0, 1.0])),
            ([32.0, 0.1, 0.0], normalize([0.0, 1.0, 1.0])),
        ];
        let mut m = md3(surface(&verts, &[[0, 1, 3], [0, 3, 2]]));
        assert!(smooth_md3(&mut m));
        for v in &m.surfaces[0].xyz_normals {
            assert!(v.xyz[2].abs() <= 1, "{:?}", v.xyz);
        }
    }

    #[test]
    fn a_box_with_averaged_normals_stays_a_box() {
        // a cube of side 16, its corners' normals the average of their
        // three faces (as the weapons have them)
        let corner = |i: usize| [(i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32];
        let verts: Vec<_> = (0..8).map(|i| (scale(corner(i), 16.0), normalize(sub(corner(i), [0.5; 3])))).collect();
        let quads = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
        let tris: Vec<[i32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        let mut m = md3(surface(&verts, &tris));
        assert!(smooth_md3(&mut m));
        straight(&m.surfaces[0], 8);
    }

    #[test]
    fn hard_edges_and_open_borders_stay_straight() {
        // two faces of a box meeting at a right angle, each with its own
        // vertexes and flat normal: a crease
        let up = [0.0, 0.0, 1.0];
        let side = [1.0, 0.0, 0.0];
        let verts = [
            ([0.0, 0.0, 0.0], up),
            ([0.0, 16.0, 0.0], up),
            ([-16.0, 0.0, 0.0], up),
            ([0.0, 0.0, 0.0], side),
            ([0.0, 16.0, 0.0], side),
            ([0.0, 0.0, -16.0], side),
        ];
        let mut m = md3(surface(&verts, &[[0, 1, 2], [3, 5, 4]]));
        assert!(smooth_md3(&mut m));
        let s = &m.surfaces[0];
        // every new vertex is a plain midpoint: on one of the two planes
        for v in &s.xyz_normals[6..] {
            let p = position(v);
            assert!(p[2].abs() < 0.02 || p[0].abs() < 0.02, "{p:?}");
        }
        // the shared edge's two copies sit at the same place
        let on_edge: Vec<[i16; 3]> = s.xyz_normals[6..].iter().map(|v| v.xyz).filter(|x| x[0] == 0 && x[2] == 0).collect();
        assert_eq!(on_edge.len(), 2);
        assert_eq!(on_edge[0], on_edge[1]);
    }

    #[test]
    fn a_texture_seam_does_not_crack() {
        let orig = sphere(true);
        let mut m = md3(orig.clone());
        assert!(smooth_md3(&mut m));
        let s = &m.surfaces[0];
        // the seam's edges bend like the rest (welded across it), and
        // each one's two copies sit at the same place
        rounded(s, orig.num_verts);
        let on_seam: Vec<&Md3XyzNormal> = s.xyz_normals[orig.num_verts..].iter().filter(|v| v.xyz[1] == 0 && v.xyz[0] > 0).collect();
        // the meridian at longitude 0: RINGS edges, two copies each
        assert_eq!(on_seam.len(), 2 * RINGS, "{on_seam:?}");
        for v in &on_seam {
            assert_eq!(on_seam.iter().filter(|w| w.xyz == v.xyz).count(), 2);
        }
    }

    /// The triangles of `parts` as positions, sorted: the same shape
    /// however it is cut.
    fn shape(parts: &[Md3Surface]) -> Vec<[[i16; 3]; 3]> {
        let mut out: Vec<[[i16; 3]; 3]> = parts.iter().flat_map(|s| s.triangles.iter().map(|t| t.map(|v| s.xyz_normals[v as usize].xyz))).collect();
        out.sort();
        out
    }

    #[test]
    fn a_surface_past_the_limits_is_cut_into_parts() {
        // a strip of triangles that would pass the vertex limit
        let n = SHADER_MAX_VERTEXES / 2 - 1;
        let verts: Vec<_> = (0..2 * n).map(|i| ([(i / 2) as f32, (i % 2) as f32, 0.0], [0.0, 0.0, 1.0])).collect();
        let tris: Vec<[i32; 3]> = (0..2 * n as i32 - 2).map(|i| if i % 2 == 0 { [i, i + 1, i + 2] } else { [i + 1, i, i + 2] }).collect();
        let s = surface(&verts, &tris);
        let whole = subdivide(&s).unwrap();
        assert!(!fits(whole.num_verts, whole.triangles.len()));
        let mut m = md3(s.clone());
        assert!(smooth_md3(&mut m));
        assert!(m.surfaces.len() > 1);
        for p in &m.surfaces {
            assert!(fits(p.num_verts, p.triangles.len()));
            assert_eq!((p.name.as_str(), p.st.len(), p.xyz_normals.len()), ("s", p.num_verts, p.num_verts));
            assert!(p.triangles.iter().flatten().all(|&v| (v as usize) < p.num_verts));
        }
        assert_eq!(shape(&m.surfaces), shape(std::slice::from_ref(&whole)));
    }

    #[test]
    fn a_model_keeps_to_256_surfaces() {
        let s = surface(&[([0.0; 3], [0.0, 0.0, 1.0]), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0])], &[[0, 1, 2]]);
        let mut m = Md3 { frames: vec![Md3Frame::default()], surfaces: vec![s; MAX_SURFACES], ..Default::default() };
        assert!(smooth_md3(&mut m));
        assert_eq!(m.surfaces.len(), MAX_SURFACES);
    }

    /// Every surface of the retail models smooths: corners kept, triangle
    /// counts four times, the big ones cut into parts that fit.
    #[test]
    fn retail_models_smooth() {
        let Some(mut com) = crate::tr_model::test_util::retail_common() else { return };
        let dirs = ["models/players/sarge", "models/players/orbb", "models/players/klesk", "models/powerups/health", "models/powerups/armor", "models/weapons2/railgun", "models/weapons2/shotgun", "models/weapons2/rocketl", "models/weapons2/plasma"];
        let list: Vec<String> = dirs.iter().flat_map(|d| com.fs.list_files(d, ".md3").into_iter().map(move |n| format!("{d}/{n}"))).collect();
        let (mut smoothed, mut cut) = (0, 0);
        for name in &list {
            let Some(buf) = com.fs.read_file(name) else { continue };
            let Some(orig) = crate::tr_model::r_parse_md3(&buf, name) else { continue };
            let mut m = orig.clone();
            smooth_md3(&mut m);
            let mut parts = m.surfaces.iter();
            for a in &orig.surfaces {
                // the parts of `a`: the next surfaces until four times its triangles
                let mut b: Vec<&Md3Surface> = Vec::new();
                while b.iter().map(|s| s.triangles.len()).sum::<usize>() < 4 * a.triangles.len() {
                    b.push(parts.next().expect(name));
                }
                assert_eq!(b.iter().map(|s| s.triangles.len()).sum::<usize>(), 4 * a.triangles.len(), "{name}");
                smoothed += 1;
                for s in &b {
                    assert_eq!(s.name, a.name);
                    assert!(fits(s.num_verts, s.triangles.len()), "{name}");
                }
                if b.len() > 1 {
                    cut += 1;
                    continue;
                }
                let b = b[0];
                for f in 0..a.num_frames {
                    assert_eq!(&b.xyz_normals[f * b.num_verts..f * b.num_verts + a.num_verts], &a.xyz_normals[f * a.num_verts..(f + 1) * a.num_verts]);
                }
            }
            assert!(parts.next().is_none(), "{name}");
        }
        if !list.is_empty() {
            assert!(smoothed > 20 && cut > 0, "{smoothed} {cut}");
        }
    }
}

