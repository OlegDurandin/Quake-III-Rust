//! Port of q3map/mesh.c: patch mesh subdivision and normals.
//!
//! `originalWidths` / `originalHeights` are the [`MeshTables`] the caller
//! passes (`Bsp::mesh_tables`). The `expand[MAX_EXPANDED_AXIS][...]` work
//! arrays are a row-major `Vec` of the same size.
//!
//! C quirk noted: `LerpDrawVert` does not set the normal of its output (a
//! stack local), so the subdivided points of `SubdivideMesh` carry garbage
//! normals in C; here they are zero. Nothing reads them: the callers only
//! use positions, or recompute (and then ignore) normals.

use super::fp::{dot, fmadd, vector_length, vector_ma, vector_normalize};
use super::{MAX_EXPANDED_AXIS, Mesh, MeshTables};
use crate::bspfile::DrawVert;
use crate::cmdlib::Result;
use crate::mathlib::Vec3;
use crate::{bail, printf};

const MAX: usize = MAX_EXPANDED_AXIS;

/// `neighbors` of mesh.c.
const NEIGHBORS: [[i32; 2]; 8] = [[0, 1], [1, 1], [1, 0], [1, -1], [0, -1], [-1, -1], [-1, 0], [-1, 1]];

#[inline]
fn v3(a: [f32; 3]) -> Vec3 {
    Vec3(a)
}

/// `LerpDrawVert`: the midpoint (the normal is left unset, see the module
/// docs).
fn lerp_draw_vert(a: &DrawVert, b: &DrawVert) -> DrawVert {
    let h = |x: f32, y: f32| (0.5 * f64::from(x + y)) as f32;
    let mut out = DrawVert::default();
    for i in 0..3 {
        out.xyz[i] = h(a.xyz[i], b.xyz[i]);
    }
    for i in 0..2 {
        out.st[i] = h(a.st[i], b.st[i]);
        out.lightmap[i] = h(a.lightmap[i], b.lightmap[i]);
    }
    for i in 0..4 {
        out.color[i] = ((u32::from(a.color[i]) + u32::from(b.color[i])) >> 1) as u8;
    }
    out
}

/// `PrintMesh`.
pub fn print_mesh(m: &Mesh) {
    for i in 0..m.height {
        for j in 0..m.width {
            let v = &m.verts[i * m.width + j].xyz;
            printf!("({:5.2} {:5.2} {:5.2}) ", v[0], v[1], v[2]);
        }
        printf!("\n");
    }
}

/// `TransposeMesh`: returns a transposed copy, consuming the original.
pub fn transpose_mesh(m: Mesh) -> Mesh {
    let mut verts = vec![DrawVert::default(); m.width * m.height];
    for h in 0..m.height {
        for w in 0..m.width {
            verts[w * m.height + h] = m.verts[h * m.width + w];
        }
    }
    Mesh {
        width: m.height,
        height: m.width,
        verts,
    }
}

/// `InvertMesh`: mirrors each row.
pub fn invert_mesh(m: &mut Mesh) {
    for h in 0..m.height {
        for w in 0..m.width / 2 {
            m.verts.swap(h * m.width + w, h * m.width + m.width - 1 - w);
        }
    }
}

/// `MakeMeshNormals`.
pub fn make_mesh_normals(m: &mut Mesh) {
    let (width, height) = (m.width as i32, m.height as i32);
    let xyz = |m: &Mesh, x: i32, y: i32| v3(m.verts[(y * width + x) as usize].xyz);

    let mut wrap_width = true;
    for i in 0..height {
        let delta = xyz(m, 0, i) - xyz(m, width - 1, i);
        let len = vector_length(delta) as f32;
        if f64::from(len) > 1.0 {
            wrap_width = false;
            break;
        }
    }
    let mut wrap_height = true;
    for i in 0..width {
        let delta = xyz(m, i, 0) - xyz(m, i, height - 1);
        let len = vector_length(delta) as f32;
        if f64::from(len) > 1.0 {
            wrap_height = false;
            break;
        }
    }

    for i in 0..width {
        for j in 0..height {
            let base = xyz(m, i, j);
            let mut around = [Vec3::ZERO; 8];
            let mut good = [false; 8];
            for k in 0..8 {
                for dist in 1..=3 {
                    let mut x = i + NEIGHBORS[k][0] * dist;
                    let mut y = j + NEIGHBORS[k][1] * dist;
                    if wrap_width {
                        if x < 0 {
                            x += width - 1;
                        } else if x >= width {
                            x = 1 + x - width;
                        }
                    }
                    if wrap_height {
                        if y < 0 {
                            y += height - 1;
                        } else if y >= height {
                            y = 1 + y - height;
                        }
                    }
                    if x < 0 || x >= width || y < 0 || y >= height {
                        break; // edge of patch
                    }
                    let (temp, len) = vector_normalize(xyz(m, x, y) - base);
                    if len == 0.0 {
                        continue; // degenerate edge, get more dist
                    }
                    good[k] = true;
                    around[k] = temp;
                    break; // good edge
                }
            }
            let mut sum = Vec3::ZERO;
            for k in 0..8 {
                if !good[k] || !good[(k + 1) & 7] {
                    continue; // didn't get two points
                }
                let (normal, len) = vector_normalize(super::fp::cross(around[(k + 1) & 7], around[k]));
                if len == 0.0 {
                    continue;
                }
                sum = normal + sum;
            }
            let (n, _) = vector_normalize(sum);
            m.verts[(j * width + i) as usize].normal = n.0;
        }
    }
}

/// `PutMeshOnCurve`: drops the aproximating points onto the curve.
pub fn put_mesh_on_curve(m: &mut Mesh) {
    let w = m.width;
    let half = |a: f32, b: f32| (f64::from(a + b) * 0.5) as f32;
    // put all the aproximating points on the curve
    for i in 0..m.width {
        let mut j = 1;
        while j < m.height {
            for l in 0..3 {
                let prev = half(m.verts[j * w + i].xyz[l], m.verts[(j + 1) * w + i].xyz[l]);
                let next = half(m.verts[j * w + i].xyz[l], m.verts[(j - 1) * w + i].xyz[l]);
                m.verts[j * w + i].xyz[l] = half(prev, next);
            }
            j += 2;
        }
    }
    for j in 0..m.height {
        let mut i = 1;
        while i < m.width {
            for l in 0..3 {
                let prev = half(m.verts[j * w + i].xyz[l], m.verts[j * w + i + 1].xyz[l]);
                let next = half(m.verts[j * w + i].xyz[l], m.verts[j * w + i - 1].xyz[l]);
                m.verts[j * w + i].xyz[l] = half(prev, next);
            }
            i += 2;
        }
    }
}

/// The `expand[MAX_EXPANDED_AXIS][MAX_EXPANDED_AXIS]` array.
struct Expand(Vec<DrawVert>);

impl Expand {
    fn from_mesh(m: &Mesh) -> Expand {
        let mut e = vec![DrawVert::default(); MAX * MAX];
        for i in 0..m.width {
            for j in 0..m.height {
                e[j * MAX + i] = m.verts[j * m.width + i];
            }
        }
        Expand(e)
    }
    #[inline]
    fn at(&self, row: usize, col: usize) -> &DrawVert {
        &self.0[row * MAX + col]
    }
    #[inline]
    fn set(&mut self, row: usize, col: usize, v: DrawVert) {
        self.0[row * MAX + col] = v;
    }
    /// "collapse the verts" + `CopyMesh`.
    fn to_mesh(&self, width: usize, height: usize) -> Mesh {
        let mut verts = Vec::with_capacity(width * height);
        for row in 0..height {
            verts.extend_from_slice(&self.0[row * MAX..row * MAX + width]);
        }
        Mesh { width, height, verts }
    }
}

/// The span/midpoint test of `SubdivideMesh` for three consecutive control
/// points: `true` if they need subdividing.
fn needs_subdivision(a: &DrawVert, b: &DrawVert, c: &DrawVert, max_error: f32, min_length: f32) -> bool {
    let mut prevxyz = Vec3::ZERO;
    let mut nextxyz = Vec3::ZERO;
    let mut midxyz = Vec3::ZERO;
    for l in 0..3 {
        prevxyz[l] = b.xyz[l] - a.xyz[l];
        nextxyz[l] = c.xyz[l] - b.xyz[l];
        midxyz[l] = (f64::from(fmadd(b.xyz[l], 2.0, a.xyz[l]) + c.xyz[l]) * 0.25) as f32;
    }
    // if the span length is too long, force a subdivision
    if vector_length(prevxyz) > f64::from(min_length) || vector_length(nextxyz) > f64::from(min_length) {
        return true;
    }
    // see if this midpoint is off far enough to subdivide
    let delta = v3(b.xyz) - midxyz;
    let len = vector_length(delta) as f32;
    len > max_error
}

/// `SubdivideMesh`.
pub fn subdivide_mesh(m: &Mesh, max_error: f32, min_length: f32, t: &mut MeshTables) -> Mesh {
    let mut out_w = m.width;
    let mut out_h = m.height;
    let mut e = Expand::from_mesh(m);
    for i in 0..m.height {
        t.heights[i] = i as i32;
    }
    for i in 0..m.width {
        t.widths[i] = i as i32;
    }

    // horizontal subdivisions
    let mut j: isize = 0;
    while (j + 2) < out_w as isize {
        let ju = j as usize;
        // check subdivided midpoints against control points
        let mut i = 0;
        while i < out_h {
            if needs_subdivision(e.at(i, ju), e.at(i, ju + 1), e.at(i, ju + 2), max_error, min_length) {
                break;
            }
            i += 1;
        }
        if out_w + 2 >= MAX {
            break; // can't subdivide any more
        }
        if i == out_h {
            j += 2;
            continue; // didn't need subdivision
        }
        // insert two columns and replace the peak
        out_w += 2;
        let mut k = out_w - 1;
        while k > ju + 3 {
            t.widths[k] = t.widths[k - 2];
            k -= 1;
        }
        t.widths[ju + 3] = t.widths[ju + 1];
        t.widths[ju + 2] = t.widths[ju + 1];
        t.widths[ju + 1] = t.widths[ju];
        for i in 0..out_h {
            let prev = lerp_draw_vert(e.at(i, ju), e.at(i, ju + 1));
            let next = lerp_draw_vert(e.at(i, ju + 1), e.at(i, ju + 2));
            let mid = lerp_draw_vert(&prev, &next);
            let mut k = out_w - 1;
            while k > ju + 3 {
                let v = *e.at(i, k - 2);
                e.set(i, k, v);
                k -= 1;
            }
            e.set(i, ju + 1, prev);
            e.set(i, ju + 2, mid);
            e.set(i, ju + 3, next);
        }
        // back up and recheck this set again, it may need more subdivision
        // (j -= 2; j += 2)
    }

    // vertical subdivisions
    let mut j: isize = 0;
    while (j + 2) < out_h as isize {
        let ju = j as usize;
        let mut i = 0;
        while i < out_w {
            if needs_subdivision(e.at(ju, i), e.at(ju + 1, i), e.at(ju + 2, i), max_error, min_length) {
                break;
            }
            i += 1;
        }
        if out_h + 2 >= MAX {
            break; // can't subdivide any more
        }
        if i == out_w {
            j += 2;
            continue; // didn't need subdivision
        }
        // insert two columns and replace the peak
        out_h += 2;
        let mut k = out_h - 1;
        while k > ju + 3 {
            t.heights[k] = t.heights[k - 2];
            k -= 1;
        }
        t.heights[ju + 3] = t.heights[ju + 1];
        t.heights[ju + 2] = t.heights[ju + 1];
        t.heights[ju + 1] = t.heights[ju];
        for i in 0..out_w {
            let prev = lerp_draw_vert(e.at(ju, i), e.at(ju + 1, i));
            let next = lerp_draw_vert(e.at(ju + 1, i), e.at(ju + 2, i));
            let mid = lerp_draw_vert(&prev, &next);
            let mut k = out_h - 1;
            while k > ju + 3 {
                let v = *e.at(k - 2, i);
                e.set(k, i, v);
                k -= 1;
            }
            e.set(ju + 1, i, prev);
            e.set(ju + 2, i, mid);
            e.set(ju + 3, i, next);
        }
    }

    e.to_mesh(out_w, out_h)
}

/// `ProjectPointOntoVector`.
fn project_point_onto_vector(point: Vec3, v_start: Vec3, v_end: Vec3) -> Vec3 {
    let p_vec = point - v_start;
    let (vec, _) = vector_normalize(v_end - v_start);
    // project onto the directional vector for this segment
    vector_ma(v_start, f64::from(dot(p_vec, vec)), vec)
}

/// `RemoveLinearMeshColumnsRows`.
pub fn remove_linear_mesh_columns_rows(m: &Mesh, t: &mut MeshTables) -> Mesh {
    let mut out_w = m.width;
    let mut out_h = m.height;
    let mut e = Expand::from_mesh(m);

    let mut j = 1usize;
    while j + 1 < out_w {
        let mut max_length = 0.0f32;
        for i in 0..out_h {
            let p = v3(e.at(i, j).xyz);
            let proj = project_point_onto_vector(p, v3(e.at(i, j - 1).xyz), v3(e.at(i, j + 1).xyz));
            let len = vector_length(p - proj) as f32;
            if len > max_length {
                max_length = len;
            }
        }
        if f64::from(max_length) < 0.1 {
            out_w -= 1;
            for i in 0..out_h {
                for k in j..out_w {
                    let v = *e.at(i, k + 1);
                    e.set(i, k, v);
                }
            }
            for k in j..out_w {
                t.widths[k] = t.widths[k + 1];
            }
            // j--; j++
            continue;
        }
        j += 1;
    }
    let mut j = 1usize;
    while j + 1 < out_h {
        let mut max_length = 0.0f32;
        for i in 0..out_w {
            let p = v3(e.at(j, i).xyz);
            let proj = project_point_onto_vector(p, v3(e.at(j - 1, i).xyz), v3(e.at(j + 1, i).xyz));
            let len = vector_length(p - proj) as f32;
            if len > max_length {
                max_length = len;
            }
        }
        if f64::from(max_length) < 0.1 {
            out_h -= 1;
            for i in 0..out_w {
                for k in j..out_h {
                    let v = *e.at(k + 1, i);
                    e.set(k, i, v);
                }
            }
            for k in j..out_h {
                t.heights[k] = t.heights[k + 1];
            }
            continue;
        }
        j += 1;
    }
    e.to_mesh(out_w, out_h)
}

/// `LerpDrawVertAmount`.
fn lerp_draw_vert_amount(a: &DrawVert, b: &DrawVert, amount: f32) -> DrawVert {
    let l = |x: f32, y: f32| fmadd(amount, y - x, x);
    let mut out = DrawVert::default();
    for i in 0..3 {
        out.xyz[i] = l(a.xyz[i], b.xyz[i]);
    }
    for i in 0..2 {
        out.st[i] = l(a.st[i], b.st[i]);
        out.lightmap[i] = l(a.lightmap[i], b.lightmap[i]);
    }
    for i in 0..4 {
        let (ca, cb) = (i32::from(a.color[i]), i32::from(b.color[i]));
        out.color[i] = fmadd(amount, (cb - ca) as f32, ca as f32) as u8;
    }
    let mut n = Vec3::ZERO;
    for i in 0..3 {
        n[i] = l(a.normal[i], b.normal[i]);
    }
    out.normal = vector_normalize(n).0 .0;
    out
}

/// `SubdivideMeshQuads`.
pub fn subdivide_mesh_quads(
    m: &Mesh,
    min_length: f32,
    maxsize: usize,
    widthtable: &mut [i32],
    heighttable: &mut [i32],
    t: &mut MeshTables,
) -> Result<Mesh> {
    let mut out_w = m.width;
    let mut out_h = m.height;
    let mut e = Expand::from_mesh(m);
    if maxsize > MAX {
        bail!("SubdivideMeshQuads: maxsize > MAX_EXPANDED_AXIS");
    }

    // horizontal subdivisions
    let maxsubdivisions = (maxsize as i32 - m.width as i32) / (m.width as i32 - 1);
    let mut j = 0usize;
    for w in 0..m.width - 1 {
        let mut max_length = 0.0f32;
        for i in 0..out_h {
            let length = vector_length(v3(e.at(i, j + 1).xyz) - v3(e.at(i, j).xyz)) as f32;
            if length > max_length {
                max_length = length;
            }
        }
        let mut subdivisions = (max_length / min_length) as i32;
        if subdivisions > maxsubdivisions {
            subdivisions = maxsubdivisions;
        }
        widthtable[w] = subdivisions + 1;
        if subdivisions > 0 {
            let s = subdivisions as usize;
            out_w += s;
            let mut k = out_w - 1;
            while k >= j + s {
                t.widths[k] = t.widths[k - s];
                if k == 0 {
                    break;
                }
                k -= 1;
            }
            for k in 1..=s {
                t.widths[j + k] = t.widths[j];
            }
            for i in 0..out_h {
                let mut k = out_w - 1;
                while k > j + s {
                    let v = *e.at(i, k - s);
                    e.set(i, k, v);
                    k -= 1;
                }
                for k in 1..=s {
                    let amount = k as f32 / (subdivisions + 1) as f32;
                    let v = lerp_draw_vert_amount(e.at(i, j), e.at(i, j + s + 1), amount);
                    e.set(i, j + k, v);
                }
            }
        }
        j = (j as i32 + subdivisions + 1) as usize;
    }

    let maxsubdivisions = (maxsize as i32 - m.height as i32) / (m.height as i32 - 1);
    let mut j = 0usize;
    for h in 0..m.height - 1 {
        let mut max_length = 0.0f32;
        for i in 0..out_w {
            let length = vector_length(v3(e.at(j + 1, i).xyz) - v3(e.at(j, i).xyz)) as f32;
            if length > max_length {
                max_length = length;
            }
        }
        let mut subdivisions = (max_length / min_length) as i32;
        if subdivisions > maxsubdivisions {
            subdivisions = maxsubdivisions;
        }
        heighttable[h] = subdivisions + 1;
        if subdivisions > 0 {
            let s = subdivisions as usize;
            out_h += s;
            let mut k = out_h - 1;
            while k >= j + s {
                t.heights[k] = t.heights[k - s];
                if k == 0 {
                    break;
                }
                k -= 1;
            }
            for k in 1..=s {
                t.heights[j + k] = t.heights[j];
            }
            for i in 0..out_w {
                let mut k = out_h - 1;
                while k > j + s {
                    let v = *e.at(k - s, i);
                    e.set(k, i, v);
                    k -= 1;
                }
                for k in 1..=s {
                    let amount = k as f32 / (subdivisions + 1) as f32;
                    let v = lerp_draw_vert_amount(e.at(j, i), e.at(j + s + 1, i), amount);
                    e.set(j + k, i, v);
                }
            }
        }
        j = (j as i32 + subdivisions + 1) as usize;
    }

    Ok(e.to_mesh(out_w, out_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Mesh {
        let mut verts = Vec::new();
        for j in 0..h {
            for i in 0..w {
                verts.push(DrawVert { xyz: f(i, j), ..Default::default() });
            }
        }
        Mesh { width: w, height: h, verts }
    }

    #[test]
    fn flat_patch_needs_no_subdivision() {
        let m = grid(3, 3, |i, j| [i as f32 * 8.0, j as f32 * 8.0, 0.0]);
        let mut t = MeshTables::default();
        let s = subdivide_mesh(&m, 8.0, 32.0, &mut t);
        assert_eq!((s.width, s.height), (3, 3));
        let r = remove_linear_mesh_columns_rows(&s, &mut t);
        assert_eq!((r.width, r.height), (2, 2));
        assert_eq!(&t.widths[..2], &[0, 2]);
    }

    #[test]
    fn curved_patch_subdivides_and_keeps_ends() {
        let m = grid(3, 3, |i, j| [i as f32 * 64.0, j as f32 * 64.0, if i == 1 { 64.0 } else { 0.0 }]);
        let mut t = MeshTables::default();
        let s = subdivide_mesh(&m, 4.0, 1000.0, &mut t);
        assert!(s.width > 3 && s.width % 2 == 1);
        assert_eq!(s.height, 3);
        assert_eq!(s.verts[0].xyz, m.verts[0].xyz);
        assert_eq!(s.verts[s.width - 1].xyz, m.verts[2].xyz);
        let mut c = s.clone();
        put_mesh_on_curve(&mut c);
        make_mesh_normals(&mut c);
        for v in &c.verts {
            let n = v.normal;
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((l - 1.0).abs() < 1e-4);
        }
        let mut wt = [0; 128];
        let mut ht = [0; 128];
        let q = subdivide_mesh_quads(&m, 16.0, 128, &mut wt, &mut ht, &mut t).unwrap();
        assert_eq!(q.width as i32, 1 + wt[0] + wt[1]);
        assert_eq!(q.height as i32, 1 + ht[0] + ht[1]);
        let tr = transpose_mesh(q.clone());
        assert_eq!((tr.width, tr.height), (q.height, q.width));
    }
}
