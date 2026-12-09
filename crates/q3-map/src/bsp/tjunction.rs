//! Port of q3map/tjunction.c: inserts vertexes where an edge of one surface
//! passes through a vertex of another, so the triangulated faces do not
//! crack.
//!
//! The C `drawVert_t *` saved in `originalEdge_t` become
//! `(draw surface, vertex)` indices; the edge number is still kept in the
//! vertex's `lightmap[0]` as a float, as C does. The edge sort uses
//! [`qsort`] with C's `EdgeCompare`, which never returns a positive value,
//! so the order matches the reference binary only with the macOS libc
//! algorithm reproduced there.

use super::Bsp;
use super::fp::{dot, fmadd, make_normal_vectors, vector_length, vector_normalize};
use super::qsort::qsort;
use crate::bspfile::DrawVert;
use crate::cmdlib::Result;
use crate::mathlib::Vec3;
use crate::{bail, polylib::ON_EPSILON, qprintf};

/// `MAX_ORIGINAL_EDGES` (0x10000 in id's source; the reference build uses
/// 0x40000).
const MAX_ORIGINAL_EDGES: usize = 0x40000;
/// `MAX_EDGE_LINES` (0x10000 in id's source; the reference build uses
/// 0x40000).
const MAX_EDGE_LINES: usize = 0x40000;
/// `MAX_SURFACE_VERTS`.
const MAX_SURFACE_VERTS: usize = 256;

// these should be whatever epsilon we actually expect,
// plus SNAP_INT_TO_FLOAT
const LINE_POSITION_EPSILON: f64 = 0.25;
const POINT_ON_LINE_EPSILON: f64 = 0.25;

/// `edgePoint_t` (the doubly linked chain is a vector kept in chain order).
#[derive(Debug, Clone, Copy)]
struct EdgePoint {
    intercept: f32,
    xyz: Vec3,
}

/// `edgeLine_t`.
#[derive(Debug, Clone)]
struct EdgeLine {
    normal1: Vec3,
    dist1: f32,
    normal2: Vec3,
    dist2: f32,
    origin: Vec3,
    dir: Vec3,
    /// `chain`, from `chain.next` to `chain.prev`.
    chain: Vec<EdgePoint>,
}

/// A `drawVert_t *`: `(draw surface, vertex)`.
type VertRef = (usize, usize);

/// `originalEdge_t`.
#[derive(Debug, Clone, Copy)]
struct OriginalEdge {
    length: f32,
    dv: [VertRef; 2],
}

/// The globals of tjunction.c.
#[derive(Debug, Clone)]
pub struct TjState {
    original_edges: Vec<OriginalEdge>,
    edge_lines: Vec<EdgeLine>,
    /// `(normal1, dist1, normal2, dist2)` of each of `edge_lines`, packed
    /// apart from the rest so `AddEdge`'s linear search (most of the BSP
    /// stage's time on big maps) reads 32 bytes per line instead of the
    /// whole line. Not in C; same values, same order.
    line_planes: Vec<[f32; 8]>,
    pub c_degenerate_edges: i32,
    pub c_added_verts: i32,
    pub c_total_verts: i32,
    pub c_natural: i32,
    pub c_rotate: i32,
    pub c_cant: i32,
    /// `FixSurfaceJunctions`' local `verts[MAX_SURFACE_VERTS]`. C fills only
    /// `xyz`, `normal` and `st` of an inserted vertex and leaves the rest
    /// as the stack holds it, which is what the previous call left in that
    /// slot (the frame sits at the same address every call); keeping the
    /// buffer across calls reproduces that, except for whatever the stack
    /// held before the first call (zeros here).
    verts: Vec<DrawVert>,
}

impl Default for TjState {
    fn default() -> Self {
        TjState {
            original_edges: Vec::new(),
            edge_lines: Vec::new(),
            line_planes: Vec::new(),
            c_degenerate_edges: 0,
            c_added_verts: 0,
            c_total_verts: 0,
            c_natural: 0,
            c_rotate: 0,
            c_cant: 0,
            verts: vec![DrawVert::default(); MAX_SURFACE_VERTS],
        }
    }
}

/// `InsertPointOnEdge`.
fn insert_point_on_edge(v: Vec3, e: &mut EdgeLine) {
    let delta = v - e.origin;
    let d = dot(delta, e.dir);

    let p = EdgePoint { intercept: d, xyz: v };

    if e.chain.is_empty() {
        e.chain.push(p);
        return;
    }

    for scan in 0..e.chain.len() {
        let d = p.intercept - e.chain[scan].intercept;
        if f64::from(d) > -LINE_POSITION_EPSILON && f64::from(d) < LINE_POSITION_EPSILON {
            return; // the point is already set
        }

        if p.intercept < e.chain[scan].intercept {
            // insert here
            e.chain.insert(scan, p);
            return;
        }
    }

    // add at the end
    e.chain.push(p);
}

/// `fabs( d ) > POINT_ON_LINE_EPSILON` as AddEdge tests it.
fn off_line(d: f32) -> bool {
    f64::from(d) < -POINT_ON_LINE_EPSILON || f64::from(d) > POINT_ON_LINE_EPSILON
}

/// `AddEdge`. `refs` are the vertexes `v1` and `v2` belong to (saved for
/// non-axial edges when `create_non_axial` is false).
fn add_edge(tj: &mut TjState, v1: Vec3, v2: Vec3, refs: [VertRef; 2], create_non_axial: bool) -> Result<i32> {
    let (dir, d) = vector_normalize(v2 - v1);
    if f64::from(d) < 0.1 {
        // if we added a 0 length vector, it would make degenerate planes
        tj.c_degenerate_edges += 1;
        return Ok(-1);
    }

    if !create_non_axial && f64::from((dir[0] + dir[1] + dir[2]).abs()) != 1.0 {
        if tj.original_edges.len() == MAX_ORIGINAL_EDGES {
            bail!("MAX_ORIGINAL_EDGES");
        }
        tj.original_edges.push(OriginalEdge { length: d, dv: refs });
        return Ok(-1);
    }

    for (i, p) in tj.line_planes.iter().enumerate() {
        let normal1 = Vec3([p[0], p[1], p[2]]);
        let normal2 = Vec3([p[4], p[5], p[6]]);
        if off_line(dot(v1, normal1) - p[3]) {
            continue;
        }
        if off_line(dot(v1, normal2) - p[7]) {
            continue;
        }
        if off_line(dot(v2, normal1) - p[3]) {
            continue;
        }
        if off_line(dot(v2, normal2) - p[7]) {
            continue;
        }

        // this is the edge
        let e = &mut tj.edge_lines[i];
        insert_point_on_edge(v1, e);
        insert_point_on_edge(v2, e);
        return Ok(i as i32);
    }

    // create a new edge
    if tj.edge_lines.len() >= MAX_EDGE_LINES {
        bail!("MAX_EDGE_LINES");
    }

    let (normal1, normal2) = make_normal_vectors(dir);
    let mut e = EdgeLine {
        normal1,
        dist1: dot(v1, normal1),
        normal2,
        dist2: dot(v1, normal2),
        origin: v1,
        dir,
        chain: Vec::new(),
    };
    insert_point_on_edge(v1, &mut e);
    insert_point_on_edge(v2, &mut e);
    let (n1, n2) = (e.normal1.0, e.normal2.0);
    tj.line_planes.push([n1[0], n1[1], n1[2], e.dist1, n2[0], n2[1], n2[2], e.dist2]);
    tj.edge_lines.push(e);

    Ok(tj.edge_lines.len() as i32 - 1)
}

/// `ColinearEdge`.
fn colinear_edge(v1: Vec3, v2: Vec3, v3: Vec3) -> bool {
    let midpoint = v2 - v1;
    let (dir, d) = vector_normalize(v3 - v1);
    if d == 0.0 {
        return false; // degenerate
    }

    let d = dot(midpoint, dir);
    let on = Vec3([dir[0] * d, dir[1] * d, dir[2] * d]);
    let offset = midpoint - on;
    let d = vector_length(offset) as f32;

    f64::from(d) < 0.1
}

impl Bsp {
    /// `AddSurfaceEdges`.
    fn add_surface_edges(&mut self, s: usize) -> Result<()> {
        let n = self.draw_surfs[s].verts.len();
        for i in 0..n {
            let v1 = Vec3(self.draw_surfs[s].verts[i].xyz);
            let v2 = Vec3(self.draw_surfs[s].verts[(i + 1) % n].xyz);
            // save the edge number in the lightmap field
            // so we don't need to look it up again
            let edge = add_edge(&mut self.tj, v1, v2, [(s, i), (s, (i + 1) % n)], false)?;
            self.draw_surfs[s].verts[i].lightmap[0] = edge as f32;
        }
        Ok(())
    }

    /// `AddPatchEdges`: adds colinear border edges, which will fix some
    /// classes of patch to brush tjunctions.
    fn add_patch_edges(&mut self, s: usize) -> Result<()> {
        let ds = &self.draw_surfs[s];
        let pw = ds.patch_width as usize;
        let ph = ds.patch_height as usize;
        let xyz = |k: usize| Vec3(self.draw_surfs[s].verts[k].xyz);

        let mut tries: Vec<[usize; 3]> = Vec::new();
        let mut i = 0i32;
        while i < ds.patch_width - 2 {
            let iu = i as usize;
            // if v2 is the midpoint of v1 to v3, add an edge from v1 to v3
            tries.push([iu, iu + 1, iu + 2]);
            // if v2 is on the v1 to v3 line, add an edge from v1 to v3
            let row = (ph - 1) * pw;
            tries.push([row + iu, row + iu + 1, row + iu + 2]);
            i += 2;
        }
        let mut i = 0i32;
        while i < ds.patch_height - 2 {
            let iu = i as usize;
            // if v2 is the midpoint of v1 to v3, add an edge from v1 to v3
            tries.push([iu * pw, (iu + 1) * pw, (iu + 2) * pw]);
            tries.push([(pw - 1) + iu * pw, (pw - 1) + (iu + 1) * pw, (pw - 1) + (iu + 2) * pw]);
            i += 2;
        }

        for [a, b, c] in tries {
            if colinear_edge(xyz(a), xyz(b), xyz(c)) {
                add_edge(&mut self.tj, xyz(a), xyz(c), [(s, a), (s, c)], false)?;
            }
        }
        Ok(())
    }

    /// `FixSurfaceJunctions`.
    fn fix_surface_junctions(&mut self, s: usize) -> Result<()> {
        let tj = &mut self.tj;
        let ds = &mut self.draw_surfs[s];
        let ds_num_verts = ds.verts.len();
        let mut counts = [0i32; MAX_SURFACE_VERTS];
        let mut originals = [0usize; MAX_SURFACE_VERTS];
        let verts = &mut tj.verts;

        let mut num_verts = 0usize;
        for i in 0..ds_num_verts {
            counts[i] = 0;

            // copy first vert
            if num_verts == MAX_SURFACE_VERTS {
                bail!("MAX_SURFACE_VERTS");
            }
            verts[num_verts] = ds.verts[i];
            originals[num_verts] = i;
            num_verts += 1;

            // check to see if there are any t junctions before the next vert
            let v1 = &ds.verts[i];
            let v2 = &ds.verts[(i + 1) % ds_num_verts];

            let j = ds.verts[i].lightmap[0] as i32;
            if j == -1 {
                continue; // degenerate edge
            }
            let e = &tj.edge_lines[j as usize];

            let start = dot(Vec3(v1.xyz) - e.origin, e.dir);
            let end = dot(Vec3(v2.xyz) - e.origin, e.dir);

            let forward = start < end;
            let mut p: isize = if forward { 0 } else { e.chain.len() as isize - 1 };

            while p >= 0 && (p as usize) < e.chain.len() {
                let pt = e.chain[p as usize];
                let intercept = f64::from(pt.intercept);
                if forward {
                    if intercept > f64::from(end) - ON_EPSILON {
                        break;
                    }
                } else if intercept < f64::from(end) + ON_EPSILON {
                    break;
                }

                if (start < end && intercept > f64::from(start) + ON_EPSILON)
                    || (start > end && intercept < f64::from(start) - ON_EPSILON)
                {
                    // insert this point
                    if num_verts == MAX_SURFACE_VERTS {
                        bail!("MAX_SURFACE_VERTS");
                    }

                    // take the exact intercept point
                    verts[num_verts].xyz = pt.xyz.0;

                    // copy the normal
                    verts[num_verts].normal = v1.normal;

                    // interpolate the texture coordinates
                    let frac = (pt.intercept - start) / (end - start);
                    for j in 0..2 {
                        verts[num_verts].st[j] = fmadd(frac, v2.st[j] - v1.st[j], v1.st[j]);
                    }
                    originals[num_verts] = i;
                    num_verts += 1;
                    counts[i] += 1;
                }

                p += if forward { 1 } else { -1 };
            }
        }

        tj.c_added_verts += (num_verts - ds_num_verts) as i32;
        tj.c_total_verts += num_verts as i32;

        // FIXME: check to see if the entire surface degenerated
        // after snapping

        // rotate the points so that the initial vertex is between
        // two non-subdivided edges
        let mut i = 0;
        while i < num_verts {
            if originals[(i + 1) % num_verts] == originals[i] {
                i += 1;
                continue;
            }
            let j = (i + num_verts - 1) % num_verts;
            let k = (i + num_verts - 2) % num_verts;
            if originals[j] == originals[k] {
                i += 1;
                continue;
            }
            break;
        }

        if i == 0 {
            // fine the way it is
            tj.c_natural += 1;
            ds.verts = verts[..num_verts].to_vec();
            return Ok(());
        }
        if i == num_verts {
            // create a vertex in the middle to start the fan
            // (disabled in the C source: the vertexes are left rotated by
            // numVerts, i.e. unchanged)
            tj.c_cant += 1;
        } else {
            // just rotate the vertexes
            tj.c_rotate += 1;
        }

        ds.verts = (0..num_verts).map(|j| verts[(j + i) % num_verts]).collect();
        Ok(())
    }

    /// `FixTJunctions`: call after the surface list has been pruned, but
    /// before lightmap allocation.
    pub fn fix_t_junctions(&mut self, e: usize) -> Result<()> {
        qprintf!("----- FixTJunctions -----\n");

        self.tj.edge_lines.clear();
        self.tj.line_planes.clear();
        self.tj.original_edges.clear();

        let first = self.entities[e].first_draw_surf;
        let skip = |b: &Bsp, i: usize| {
            let ds = &b.draw_surfs[i];
            let si = &b.shaders[ds.shader];
            si.autosprite || si.notjunc || ds.misc_model
        };

        // add all the edges
        // this actually creates axial edges, but it
        // only creates originalEdge_t structures
        // for non-axial edges
        for i in first..self.draw_surfs.len() {
            if self.draw_surfs[i].patch {
                self.add_patch_edges(i)?;
            } else if skip(self, i) {
                // miscModels don't add tjunctions
            } else {
                self.add_surface_edges(i)?;
            }
        }

        let axial_edge_lines = self.tj.edge_lines.len();

        // sort the non-axial edges by length (`EdgeCompare`: its second
        // test repeats the first, so it never returns 1)
        let mut original_edges = std::mem::take(&mut self.tj.original_edges);
        qsort(&mut original_edges, |a, b| {
            let (d1, d2) = (a.length, b.length);
            if d1 < d2 {
                return -1;
            }
            if d2 > d1 {
                return 1;
            }
            0
        });

        // add the non-axial edges, longest first
        // this gives the most accurate edge description
        for oe in &original_edges {
            let [(s0, v0), (s1, v1)] = oe.dv;
            let p0 = Vec3(self.draw_surfs[s0].verts[v0].xyz);
            let p1 = Vec3(self.draw_surfs[s1].verts[v1].xyz);
            let edge = add_edge(&mut self.tj, p0, p1, oe.dv, true)?;
            self.draw_surfs[s0].verts[v0].lightmap[0] = edge as f32;
        }
        self.tj.original_edges = original_edges;

        qprintf!("{:6} axial edge lines\n", axial_edge_lines);
        qprintf!("{:6} non-axial edge lines\n", self.tj.edge_lines.len() - axial_edge_lines);
        qprintf!("{:6} degenerate edges\n", self.tj.c_degenerate_edges);

        // insert any needed vertexes
        for i in first..self.draw_surfs.len() {
            if self.draw_surfs[i].patch {
                continue;
            }
            if skip(self, i) {
                continue;
            }
            self.fix_surface_junctions(i)?;
        }

        qprintf!("{:6} verts added for tjunctions\n", self.tj.c_added_verts);
        qprintf!("{:6} total verts\n", self.tj.c_total_verts);
        qprintf!("{:6} naturally ordered\n", self.tj.c_natural);
        qprintf!("{:6} rotated orders\n", self.tj.c_rotate);
        qprintf!("{:6} can't order\n", self.tj.c_cant);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> EdgeLine {
        EdgeLine {
            normal1: Vec3([0.0, 1.0, 0.0]),
            dist1: 0.0,
            normal2: Vec3([0.0, 0.0, 1.0]),
            dist2: 0.0,
            origin: Vec3([0.0, 0.0, 0.0]),
            dir: Vec3([1.0, 0.0, 0.0]),
            chain: Vec::new(),
        }
    }

    #[test]
    fn insert_point_keeps_order_and_merges() {
        let mut e = line();
        for x in [10.0, 0.0, 5.0, 5.2, 20.0, 9.9] {
            insert_point_on_edge(Vec3([x, 0.0, 0.0]), &mut e);
        }
        let got: Vec<f32> = e.chain.iter().map(|p| p.intercept).collect();
        assert_eq!(got, [0.0, 5.0, 10.0, 20.0]);
        // only the points before the insertion spot are checked for
        // duplicates: 12 goes before 20 without looking further
        insert_point_on_edge(Vec3([12.0, 0.0, 0.0]), &mut e);
        assert_eq!(e.chain[3].intercept, 12.0);
    }

    #[test]
    fn colinear() {
        let a = Vec3([0.0, 0.0, 0.0]);
        let c = Vec3([64.0, 64.0, 0.0]);
        assert!(colinear_edge(a, Vec3([32.0, 32.05, 0.0]), c));
        assert!(!colinear_edge(a, Vec3([32.0, 33.0, 0.0]), c));
        assert!(!colinear_edge(a, a, a));
    }

    #[test]
    fn edges_share_lines() {
        let mut tj = TjState::default();
        let r = [(0, 0), (0, 1)];
        let e0 = add_edge(&mut tj, Vec3([0.0, 0.0, 0.0]), Vec3([64.0, 0.0, 0.0]), r, false).unwrap();
        let e1 = add_edge(&mut tj, Vec3([128.0, 0.0, 0.0]), Vec3([32.0, 0.0, 0.0]), r, false).unwrap();
        assert_eq!((e0, e1), (0, 0));
        assert_eq!(tj.edge_lines[0].chain.len(), 4);
        // non-axial edges are deferred
        assert_eq!(add_edge(&mut tj, Vec3([0.0, 0.0, 0.0]), Vec3([64.0, 64.0, 0.0]), r, false).unwrap(), -1);
        assert_eq!(tj.original_edges.len(), 1);
        // degenerate
        assert_eq!(add_edge(&mut tj, Vec3([0.0, 0.0, 0.0]), Vec3([0.05, 0.0, 0.0]), r, false).unwrap(), -1);
        assert_eq!(tj.c_degenerate_edges, 1);
    }
}
