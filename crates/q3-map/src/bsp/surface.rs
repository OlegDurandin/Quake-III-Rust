//! Port of q3map/surface.c: draw surfaces for brush sides, their
//! subdivision, filtering draw surface references into the tree's leafs,
//! triangle strips/fans and emitting the surfaces to the BSP arrays.

use super::fp::{cross, dot, dot3, fmadd, vector_ma};
use super::map::compute_axis_base;
use super::mesh::subdivide_mesh;
use super::winding::{add_winding_to_convex_hull, clip_winding_epsilon};
use super::{BPRIMIT_OLDBRUSHES, Bsp, DsSide, MapDrawSurface, Mesh, PLANENUM_LEAF, Tree};
use crate::bail;
use crate::bspfile::surfaceflags::{CONTENTS_FOG, SURF_NODRAW};
use crate::bspfile::{
    DSurface, DrawVert, MAX_MAP_DRAW_INDEXES, MAX_MAP_DRAW_SURFS, MAX_MAP_DRAW_VERTS, MST_FLARE, MST_PATCH,
    MST_PLANAR, MST_TRIANGLE_SOUP,
};
use crate::cmdlib::Result;
use crate::mathlib::{Vec3, add_point_to_bounds, clear_bounds};
use crate::polylib::{ON_EPSILON, Winding};
use crate::qprintf;

/// `SNAP_FLOAT_TO_INT`.
const SNAP_FLOAT_TO_INT: i32 = 8;
/// `SNAP_INT_TO_FLOAT`.
const SNAP_INT_TO_FLOAT: f64 = 1.0 / SNAP_FLOAT_TO_INT as f64;
/// `SUBDIVISION_LIMIT` of `FilterPatchSurfIntoTree`.
const SUBDIVISION_LIMIT: f32 = 8.0;
/// `COLINEAR_AREA` of `IsTriangleDegenerate`.
const COLINEAR_AREA: f32 = 10.0;
/// `MAX_INDICES` of `SurfaceAsTristrip`.
const MAX_INDICES: usize = 1024;

/// The counters of surface.c.
#[derive(Debug, Clone, Default)]
pub struct SurfaceStats {
    pub c_strip_surfaces: i32,
    pub c_fan_surfaces: i32,
    /// `numSideRefs` (`AddSideRef` is never called in 1.0s).
    pub num_side_refs: i32,
}

/// `WindingFromDrawSurf` (fog.c): the surface's vertex positions.
pub fn winding_from_draw_surf(ds: &MapDrawSurface) -> Winding {
    Winding {
        p: ds.verts.iter().map(|v| Vec3(v.xyz)).collect(),
    }
}

/// The ON_EPSILON a `vec_t` parameter receives.
const ON_EPS_F: f32 = ON_EPSILON as f32;

/// A triangle winding.
fn tri(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Winding {
    Winding {
        p: vec![Vec3(a), Vec3(b), Vec3(c)],
    }
}

/// `IsTriangleDegenerate`: all three points (nearly) collinear, or the
/// triangle backwards.
fn is_triangle_degenerate(points: &[DrawVert], a: usize, b: usize, c: usize) -> bool {
    let v1 = Vec3(points[b].xyz) - Vec3(points[a].xyz);
    let v2 = Vec3(points[c].xyz) - Vec3(points[a].xyz);
    let v3 = cross(v1, v2);
    let d = super::fp::vector_length(v3) as f32;
    // assume all very small or backwards triangles will cause problems
    d < COLINEAR_AREA
}

impl Bsp {
    /// `AllocDrawSurf`: appends a zeroed draw surface (C's array is static,
    /// so unset fields are 0) and returns its index.
    pub fn alloc_draw_surf(&mut self) -> Result<usize> {
        if self.draw_surfs.len() >= MAX_MAP_DRAW_SURFS {
            bail!("MAX_MAP_DRAW_SURFS");
        }
        self.draw_surfs.push(MapDrawSurface::default());
        Ok(self.draw_surfs.len() - 1)
    }

    /// `DrawSurfaceForSide`: a planar draw surface for winding `w` of side
    /// `s` of map brush `b`.
    pub fn draw_surface_for_side(&mut self, b: Option<usize>, s: &DsSide, w: &Winding) -> Result<usize> {
        if w.p.len() > 64 {
            bail!("DrawSurfaceForSide: w->numpoints = {}", w.p.len());
        }
        let Some(si) = s.shader else {
            bail!("DrawSurfaceForSide: side without a shader");
        };
        let (width, height, global_texture) = {
            let s = &self.shaders[si];
            (s.width as f32, s.height as f32, s.global_texture)
        };
        let mut verts = vec![DrawVert::default(); w.p.len()];
        let mut mins = [99999.0f32; 2];
        let mut maxs = [-99999.0f32; 2];

        // compute s/t coordinates from brush primitive texture matrix
        // compute axis base
        let pn = s.planenum as usize;
        let (tex_x, tex_y) = compute_axis_base(&mut self.planes[pn].normal);
        let normal = self.planes[pn].normal;

        for (dv, p) in verts.iter_mut().zip(&w.p) {
            // round the xyz to a given precision
            for i in 0..3 {
                let scaled = p[i] * SNAP_FLOAT_TO_INT as f32;
                dv.xyz[i] = (SNAP_INT_TO_FLOAT * (f64::from(scaled) + 0.5).floor()) as f32;
            }
            if self.brush_primit == BPRIMIT_OLDBRUSHES {
                // calculate texture s/t
                let v0 = [s.vecs[0][0], s.vecs[0][1], s.vecs[0][2]];
                let v1 = [s.vecs[1][0], s.vecs[1][1], s.vecs[1][2]];
                dv.st[0] = s.vecs[0][3] + dot3(&v0, &dv.xyz);
                dv.st[1] = s.vecs[1][3] + dot3(&v1, &dv.xyz);
                dv.st[0] /= width;
                dv.st[1] /= height;
            } else {
                // calculate texture s/t from brush primitive texture matrix
                let x = dot(Vec3(dv.xyz), tex_x);
                let y = dot(Vec3(dv.xyz), tex_y);
                let m = &s.tex_mat;
                dv.st[0] = fmadd(m[0][0], x, m[0][1] * y) + m[0][2];
                dv.st[1] = fmadd(m[1][0], x, m[1][1] * y) + m[1][2];
            }
            for i in 0..2 {
                if dv.st[i] < mins[i] {
                    mins[i] = dv.st[i];
                }
                if dv.st[i] > maxs[i] {
                    maxs[i] = dv.st[i];
                }
            }
            // copy normal
            dv.normal = normal.0;
        }

        // adjust the texture coordinates to be as close to 0 as possible
        if !global_texture {
            let m0 = f64::from(mins[0]).floor() as f32;
            let m1 = f64::from(mins[1]).floor() as f32;
            for dv in verts.iter_mut() {
                dv.st[0] -= m0;
                dv.st[1] -= m1;
            }
        }

        let idx = self.alloc_draw_surf()?;
        let ds = &mut self.draw_surfs[idx];
        ds.shader = si;
        ds.map_brush = b;
        ds.side = Some(s.clone());
        ds.fog_num = -1;
        ds.verts = verts;
        Ok(idx)
    }

    /// The [`DsSide`] for side `i` of map brush `b`.
    pub fn ds_side(&self, b: usize, i: usize) -> DsSide {
        let s = &self.brushes[b].sides[i];
        DsSide {
            index: Some(i),
            planenum: s.planenum,
            shader: s.shader,
            vecs: s.vecs,
            tex_mat: s.tex_mat,
        }
    }

    /// `MergeSides`: in 1.0s only prints the (always zero) side reference
    /// count.
    pub fn merge_sides(&mut self, _e: usize) {
        qprintf!("----- MergeSides -----\n");
        qprintf!("{:5} siderefs\n", self.surf_stats.num_side_refs);
    }

    /// `SubdivideDrawSurf`.
    fn subdivide_draw_surf(&mut self, ds: usize, w: Option<Winding>, subdivisions: f32) -> Result<()> {
        let Some(mut w) = w else { return Ok(()) };
        if w.p.len() < 3 {
            bail!("SubdivideDrawSurf: Bad w->numpoints");
        }
        let (mut b0, mut b1) = clear_bounds();
        for p in &w.p {
            add_point_to_bounds(*p, &mut b0, &mut b1);
        }
        let epsilon = 0.1f32;
        for axis in 0..3 {
            let mut plane_point = Vec3::ZERO;
            let mut plane_normal = Vec3::ZERO;
            let sub = f64::from(subdivisions);
            let sub_floor = (f64::from(b0[axis] / subdivisions).floor() * sub) as i32;
            let sub_ceil = (f64::from(b1[axis] / subdivisions).ceil() * sub) as i32;
            plane_point[axis] = sub_floor as f32 + subdivisions;
            plane_normal[axis] = -1.0;
            let d = dot(plane_point, plane_normal);
            // subdivide if necessary
            if (sub_ceil - sub_floor) as f32 > subdivisions {
                // gotta clip polygon into two polygons
                let (front, back) = clip_winding_epsilon(&w, plane_normal, d, epsilon)?;
                // the clip may not produce two polygons if it was epsilon close
                match (front, back) {
                    (None, Some(bk)) => w = bk,
                    (Some(f), None) => w = f,
                    (Some(f), Some(bk)) => {
                        self.subdivide_draw_surf(ds, Some(f), subdivisions)?;
                        self.subdivide_draw_surf(ds, Some(bk), subdivisions)?;
                        return Ok(());
                    }
                    (None, None) => return Ok(()),
                }
            }
        }
        // emit this polygon
        let (b, side, fog) = {
            let d = &self.draw_surfs[ds];
            (d.map_brush, d.side.clone().unwrap(), d.fog_num)
        };
        let newds = self.draw_surface_for_side(b, &side, &w)?;
        self.draw_surfs[newds].fog_num = fog;
        Ok(())
    }

    /// `SubdivideDrawSurfs`: chops up surfaces that have subdivision
    /// attributes.
    pub fn subdivide_draw_surfs(&mut self, e: usize) -> Result<()> {
        qprintf!("----- SubdivideDrawSurfs -----\n");
        let num_base = self.draw_surfs.len();
        for i in self.entities[e].first_draw_surf..num_base {
            let ds = &self.draw_surfs[i];
            // only subdivide brush sides, not patches or misc_models
            let Some(side) = &ds.side else { continue };
            // check subdivision for shader
            let Some(si) = side.shader else { continue };
            if self.shaders[ds.shader].autosprite || self.shaders[si].autosprite {
                continue;
            }
            let subdivision = self.shaders[si].subdivisions;
            if subdivision == 0.0 {
                continue;
            }
            let w = winding_from_draw_surf(ds);
            // remove this reference
            self.draw_surfs[i].verts.clear();
            self.subdivide_draw_surf(i, Some(w), subdivision)?;
        }
        Ok(())
    }

    /// `ClipSideIntoTree_r`: adds the non-opaque leaf fragments to the
    /// convex hull `hull`.
    fn clip_side_into_tree_r(
        &self,
        w: Option<Winding>,
        side_plane: i32,
        hull: &mut Option<Winding>,
        tree: &Tree,
        node: usize,
    ) -> Result<()> {
        let Some(w) = w else { return Ok(()) };
        let n = &tree.nodes[node];
        if n.planenum != PLANENUM_LEAF {
            if side_plane == n.planenum {
                return self.clip_side_into_tree_r(Some(w), side_plane, hull, tree, n.children[0]);
            }
            if side_plane == (n.planenum ^ 1) {
                return self.clip_side_into_tree_r(Some(w), side_plane, hull, tree, n.children[1]);
            }
            let plane = &self.planes[n.planenum as usize];
            let (front, back) = clip_winding_epsilon(&w, plane.normal, plane.dist, ON_EPS_F)?;
            drop(w);
            self.clip_side_into_tree_r(front, side_plane, hull, tree, n.children[0])?;
            return self.clip_side_into_tree_r(back, side_plane, hull, tree, n.children[1]);
        }
        // if opaque leaf, don't add
        if !n.opaque {
            add_winding_to_convex_hull(&w, hull, self.planes[side_plane as usize].normal);
        }
        Ok(())
    }

    /// `ClipSidesIntoTree`: creates `visibleHull` for all visible sides and
    /// a draw surface for each (the convex hull of all fragments in
    /// non-opaque leafs, which trims overlaps automatically).
    pub fn clip_sides_into_tree(&mut self, e: usize, tree: &Tree) -> Result<()> {
        qprintf!("----- ClipSidesIntoTree -----\n");
        let list: Vec<usize> = self.entities[e].brushes.iter().copied().collect();
        for b in list {
            for i in 0..self.brushes[b].sides.len() {
                let side = &self.brushes[b].sides[i];
                let Some(w) = side.winding.clone() else { continue };
                let side_plane = side.planenum;
                let mut hull = None;
                self.clip_side_into_tree_r(Some(w), side_plane, &mut hull, tree, tree.headnode)?;
                self.brushes[b].sides[i].visible_hull = hull.clone();

                let Some(mut w) = hull else { continue };
                let side = &self.brushes[b].sides[i];
                let Some(si) = side.shader else { continue };
                // don't create faces for non-visible sides
                if (self.shaders[si].surface_flags & SURF_NODRAW) != 0 {
                    continue;
                }
                // always use the original quad winding for auto sprites
                if self.shaders[si].autosprite {
                    w = side.winding.clone().unwrap();
                }
                if side.bevel {
                    bail!("monkey tried to create draw surface for brush bevel");
                }
                // save this winding as a visible surface
                let dss = self.ds_side(b, i);
                self.draw_surface_for_side(Some(b), &dss, &w)?;

                // make a back side for it if needed
                if (self.shaders[si].contents & CONTENTS_FOG) == 0 {
                    continue;
                }
                // duplicate the up-facing side
                let w = w.reverse();
                let mut new_side = dss;
                new_side.index = None;
                new_side.planenum ^= 1;
                // save this winding as a visible surface
                self.draw_surface_for_side(Some(b), &new_side, &w)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // FILTER REFERENCES DOWN THE TREE

    /// Adds draw surface `out` (the next output number) to leaf `node`
    /// unless already there.
    fn add_ref_unique(tree: &mut Tree, node: usize, out: i32) -> i32 {
        let n = &mut tree.nodes[node];
        if n.draw_surf_refs.iter().any(|&r| r == out) {
            return 0; // already referenced
        }
        n.draw_surf_refs.push_front(out);
        1
    }

    /// `FilterMapDrawSurfIntoTree`: references the surface in every leaf
    /// the point contacts.
    fn filter_map_draw_surf_into_tree(&self, point: Vec3, tree: &mut Tree, node: usize) -> i32 {
        let n = &tree.nodes[node];
        if n.planenum != PLANENUM_LEAF {
            let plane = &self.planes[n.planenum as usize];
            let d = f64::from(dot(point, plane.normal) - plane.dist);
            let [c0, c1] = n.children;
            let mut c = 0;
            if d >= -ON_EPSILON {
                c += self.filter_map_draw_surf_into_tree(point, tree, c0);
            }
            if d <= ON_EPSILON {
                c += self.filter_map_draw_surf_into_tree(point, tree, c1);
            }
            return c;
        }
        // if opaque leaf, don't add
        if n.opaque {
            return 0;
        }
        Self::add_ref_unique(tree, node, self.out.surfaces.len() as i32)
    }

    /// `FilterMapDrawSurfIntoTree_r`: references the surface in every leaf
    /// the winding is in.
    fn filter_map_draw_surf_into_tree_r(&self, w: Winding, tree: &mut Tree, node: usize) -> Result<i32> {
        let n = &tree.nodes[node];
        if n.planenum != PLANENUM_LEAF {
            let plane = &self.planes[n.planenum as usize];
            let (front, back) = clip_winding_epsilon(&w, plane.normal, plane.dist, ON_EPS_F)?;
            let [c0, c1] = n.children;
            let mut total = 0;
            if let Some(f) = front {
                total += self.filter_map_draw_surf_into_tree_r(f, tree, c0)?;
            }
            if let Some(b) = back {
                total += self.filter_map_draw_surf_into_tree_r(b, tree, c1)?;
            }
            return Ok(total);
        }
        // if opaque leaf, don't add
        if n.opaque {
            return Ok(0);
        }
        Ok(Self::add_ref_unique(tree, node, self.out.surfaces.len() as i32))
    }

    /// `FilterSideIntoTree_r`: references the surface in every leaf the
    /// side's winding contacts (no duplicate check, as in C).
    fn filter_side_into_tree_r(&self, w: Option<Winding>, side_plane: i32, tree: &mut Tree, node: usize) -> Result<i32> {
        let Some(w) = w else { return Ok(0) };
        let n = &tree.nodes[node];
        if n.planenum != PLANENUM_LEAF {
            if side_plane == n.planenum {
                return self.filter_side_into_tree_r(Some(w), side_plane, tree, n.children[0]);
            }
            if side_plane == (n.planenum ^ 1) {
                return self.filter_side_into_tree_r(Some(w), side_plane, tree, n.children[1]);
            }
            let plane = &self.planes[n.planenum as usize];
            let (front, back) = clip_winding_epsilon(&w, plane.normal, plane.dist, ON_EPS_F)?;
            let [c0, c1] = n.children;
            let mut total = self.filter_side_into_tree_r(front, side_plane, tree, c0)?;
            total += self.filter_side_into_tree_r(back, side_plane, tree, c1)?;
            return Ok(total);
        }
        // if opaque leaf, don't add
        if n.opaque {
            return Ok(0);
        }
        let out = self.out.surfaces.len() as i32;
        tree.nodes[node].draw_surf_refs.push_front(out);
        Ok(1)
    }

    /// `FilterFaceIntoTree`.
    fn filter_face_into_tree(&self, ds: usize, tree: &mut Tree) -> Result<i32> {
        let d = &self.draw_surfs[ds];
        let w = winding_from_draw_surf(d);
        let side_plane = d.side.as_ref().map_or(-1, |s| s.planenum);
        self.filter_side_into_tree_r(Some(w), side_plane, tree, tree.headnode)
    }

    /// `FilterPatchSurfIntoTree`.
    fn filter_patch_surf_into_tree(&mut self, ds: usize, tree: &mut Tree) -> Result<i32> {
        let d = &self.draw_surfs[ds];
        let base = Mesh {
            width: d.patch_width as usize,
            height: d.patch_height as usize,
            verts: d.verts.clone(),
        };
        let m = subdivide_mesh(&base, SUBDIVISION_LIMIT, 32.0, &mut self.mesh_tables);
        let mw = m.width;
        let v = |x: usize, y: usize| m.verts[y * mw + x].xyz;
        let mut l = 0;
        for i in 0..m.width.saturating_sub(1) {
            for j in 0..m.height.saturating_sub(1) {
                let w = tri(v(i, j), v(i + 1, j), v(i, j + 1));
                l += self.filter_map_draw_surf_into_tree_r(w, tree, tree.headnode)?;
                let w = tri(v(i + 1, j), v(i + 1, j + 1), v(i, j + 1));
                l += self.filter_map_draw_surf_into_tree_r(w, tree, tree.headnode)?;
            }
        }
        // also use the old point filtering into the tree
        for vert in &m.verts {
            l += self.filter_map_draw_surf_into_tree(Vec3(vert.xyz), tree, tree.headnode);
        }
        Ok(l)
    }

    /// `FilterMiscModelSurfIntoTree`.
    fn filter_misc_model_surf_into_tree(&self, ds: usize, tree: &mut Tree) -> Result<i32> {
        let d = &self.draw_surfs[ds];
        let mut l = 0;
        let n = d.indexes.len();
        for i in 0..n.saturating_sub(2) {
            let w = tri(
                d.verts[d.indexes[i] as usize].xyz,
                d.verts[d.indexes[i + 1] as usize].xyz,
                d.verts[d.indexes[i + 2] as usize].xyz,
            );
            l += self.filter_map_draw_surf_into_tree_r(w, tree, tree.headnode)?;
        }
        // also use the old point filtering into the tree
        for v in &d.verts {
            l += self.filter_map_draw_surf_into_tree(Vec3(v.xyz), tree, tree.headnode);
        }
        Ok(l)
    }

    /// `FilterFlareSurfIntoTree`.
    fn filter_flare_surf_into_tree(&self, ds: usize, tree: &mut Tree) -> i32 {
        let origin = self.draw_surfs[ds].lightmap_origin;
        self.filter_map_draw_surf_into_tree(origin, tree, tree.headnode)
    }

    /// `SurfaceAsTriFan`: a vertex in the middle and `numVerts` triangles in
    /// fan order (for surfaces that can't be a single non-degenerate
    /// strip).
    fn surface_as_tri_fan(&mut self, out: usize) -> Result<()> {
        if self.out.draw_verts.len() == MAX_MAP_DRAW_VERTS {
            bail!("MAX_MAP_DRAW_VERTS");
        }
        let s = self.out.surfaces[out];
        let first = s.first_vert as usize;
        let nv = s.num_verts as usize;
        let mut mid = DrawVert::default();
        let mut color_sum = [0i32; 4];
        for v in &self.out.draw_verts[first..first + nv] {
            for k in 0..3 {
                mid.xyz[k] += v.xyz[k];
            }
            mid.st[0] += v.st[0];
            mid.st[1] += v.st[1];
            mid.lightmap[0] += v.lightmap[0];
            mid.lightmap[1] += v.lightmap[1];
            for k in 0..4 {
                color_sum[k] += i32::from(v.color[k]);
            }
        }
        let n = nv as f32;
        for k in 0..3 {
            mid.xyz[k] /= n;
        }
        mid.st[0] /= n;
        mid.st[1] /= n;
        mid.lightmap[0] /= n;
        mid.lightmap[1] /= n;
        for k in 0..4 {
            mid.color[k] = (color_sum[k] / nv as i32) as u8;
        }
        mid.normal = self.out.draw_verts[first].normal;
        self.out.draw_verts.push(mid);

        // fill in indices in trifan order
        if self.out.draw_indexes.len() + nv * 3 > MAX_MAP_DRAW_INDEXES {
            bail!("MAX_MAP_DRAWINDEXES");
        }
        let o = &mut self.out.surfaces[out];
        o.first_index = self.out.draw_indexes.len() as i32;
        o.num_indexes = (nv * 3) as i32;
        for i in 0..nv {
            self.out.draw_indexes.push(nv as i32);
            self.out.draw_indexes.push(i as i32);
            self.out.draw_indexes.push(((i + 1) % nv) as i32);
        }
        self.out.surfaces[out].num_verts += 1;
        Ok(())
    }

    /// `SurfaceAsTristrip`: `numVerts-2` triangles in tristrip order if a
    /// rotation of the points gives no degenerate triangle, else a fan.
    fn surface_as_tristrip(&mut self, out: usize) -> Result<()> {
        let s = self.out.surfaces[out];
        let nv = s.num_verts;
        let first = s.first_vert as usize;
        // determine the triangle strip order
        let num_indices = (nv - 2) * 3;
        if num_indices > MAX_INDICES as i32 {
            bail!("MAX_INDICES exceeded for surface");
        }
        let points = &self.out.draw_verts[first..];
        let mut indices: Vec<i32> = Vec::with_capacity(MAX_INDICES);
        // try all possible orderings of the points looking
        // for a strip order that isn't degenerate
        let mut ni = 0i32;
        for rotate in 0..nv {
            indices.clear();
            ni = 0;
            let mut i = 0;
            while i < nv - 2 - i {
                let a = (nv - 1 - i + rotate) % nv;
                let b = (i + rotate) % nv;
                let c = (nv - 2 - i + rotate) % nv;
                if is_triangle_degenerate(points, a as usize, b as usize, c as usize) {
                    break;
                }
                indices.extend([a, b, c]);
                ni += 3;
                if i + 1 != nv - 1 - i {
                    let a = (nv - 2 - i + rotate) % nv;
                    let b = (i + rotate) % nv;
                    let c = (i + 1 + rotate) % nv;
                    if is_triangle_degenerate(points, a as usize, b as usize, c as usize) {
                        break;
                    }
                    indices.extend([a, b, c]);
                    ni += 3;
                }
                i += 1;
            }
            if ni == num_indices {
                break; // got it done without degenerate triangles
            }
        }
        // if any triangle in the strip is degenerate,
        // render from a centered fan point instead
        if ni < num_indices {
            self.surf_stats.c_fan_surfaces += 1;
            return self.surface_as_tri_fan(out);
        }
        // a normal tristrip
        self.surf_stats.c_strip_surfaces += 1;
        if self.out.draw_indexes.len() + ni as usize > MAX_MAP_DRAW_INDEXES {
            bail!("MAX_MAP_DRAW_INDEXES");
        }
        let o = &mut self.out.surfaces[out];
        o.first_index = self.out.draw_indexes.len() as i32;
        o.num_indexes = ni;
        self.out.draw_indexes.extend_from_slice(&indices[..ni as usize]);
        Ok(())
    }

    /// The output surface fields every `Emit*Surf` copies.
    fn base_dsurface(&mut self, ds: usize, surface_type: i32) -> Result<DSurface> {
        if self.out.surfaces.len() == MAX_MAP_DRAW_SURFS {
            bail!("MAX_MAP_DRAW_SURFS");
        }
        let name = self.shaders[self.draw_surfs[ds].shader].shader.clone();
        let shader_num = self.emit_shader(Some(&name))?;
        let d = &self.draw_surfs[ds];
        Ok(DSurface {
            surface_type,
            shader_num,
            fog_num: d.fog_num,
            lightmap_num: d.lightmap_num,
            lightmap_x: d.lightmap_x,
            lightmap_y: d.lightmap_y,
            lightmap_width: d.lightmap_width,
            lightmap_height: d.lightmap_height,
            lightmap_origin: d.lightmap_origin.0,
            lightmap_vecs: [d.lightmap_vecs[0].0, d.lightmap_vecs[1].0, d.lightmap_vecs[2].0],
            ..Default::default()
        })
    }

    /// Appends the surface's vertexes with the colour set to 255 (`alpha`
    /// too unless `keep_alpha`).
    fn emit_verts(&mut self, ds: usize, keep_alpha: bool) -> Result<()> {
        for v in &self.draw_surfs[ds].verts {
            if self.out.draw_verts.len() == MAX_MAP_DRAW_VERTS {
                bail!("MAX_MAP_DRAW_VERTS");
            }
            let mut o = *v;
            o.color[0] = 255;
            o.color[1] = 255;
            o.color[2] = 255;
            if !keep_alpha {
                o.color[3] = 255;
            }
            self.out.draw_verts.push(o);
        }
        Ok(())
    }

    fn emit_indexes(&mut self, ds: usize) -> Result<()> {
        for &i in &self.draw_surfs[ds].indexes {
            if self.out.draw_indexes.len() == MAX_MAP_DRAW_INDEXES {
                bail!("MAX_MAP_DRAW_INDEXES");
            }
            self.out.draw_indexes.push(i);
        }
        Ok(())
    }

    /// `EmitPlanarSurf`.
    fn emit_planar_surf(&mut self, ds: usize) -> Result<()> {
        let mut out = self.base_dsurface(ds, MST_PLANAR)?;
        out.first_vert = self.out.draw_verts.len() as i32;
        out.num_verts = self.draw_surfs[ds].verts.len() as i32;
        self.out.surfaces.push(out);
        let o = self.out.surfaces.len() - 1;
        self.emit_verts(ds, false)?;
        // create the indexes
        self.surface_as_tristrip(o)
    }

    /// `EmitPatchSurf`.
    fn emit_patch_surf(&mut self, ds: usize) -> Result<()> {
        let mut out = self.base_dsurface(ds, MST_PATCH)?;
        let d = &self.draw_surfs[ds];
        out.first_vert = self.out.draw_verts.len() as i32;
        out.num_verts = d.verts.len() as i32;
        out.first_index = self.out.draw_indexes.len() as i32;
        out.num_indexes = d.indexes.len() as i32;
        out.patch_width = d.patch_width;
        out.patch_height = d.patch_height;
        self.out.surfaces.push(out);
        self.emit_verts(ds, false)?;
        self.emit_indexes(ds)
    }

    /// `EmitFlareSurf`.
    fn emit_flare_surf(&mut self, ds: usize) -> Result<()> {
        let b = self.base_dsurface(ds, MST_FLARE)?;
        // only these fields are set in C (the rest of the static array is 0)
        let out = DSurface {
            surface_type: MST_FLARE,
            shader_num: b.shader_num,
            fog_num: b.fog_num,
            lightmap_origin: b.lightmap_origin,
            lightmap_vecs: [b.lightmap_vecs[0], [0.0; 3], b.lightmap_vecs[2]],
            ..Default::default()
        };
        self.out.surfaces.push(out);
        Ok(())
    }

    /// `EmitModelSurf`.
    fn emit_model_surf(&mut self, ds: usize) -> Result<()> {
        let mut out = self.base_dsurface(ds, MST_TRIANGLE_SOUP)?;
        let d = &self.draw_surfs[ds];
        out.first_vert = self.out.draw_verts.len() as i32;
        out.num_verts = d.verts.len() as i32;
        out.first_index = self.out.draw_indexes.len() as i32;
        out.num_indexes = d.indexes.len() as i32;
        out.patch_width = d.patch_width;
        out.patch_height = d.patch_height;
        self.out.surfaces.push(out);
        self.emit_verts(ds, true)?;
        self.emit_indexes(ds)
    }

    /// `CreateFlareSurface`: a flare at the middle of a surface-light face.
    fn create_flare_surface(&mut self, face: usize) -> Result<()> {
        let flare = self.shaders[self.draw_surfs[face].shader].flare_shader.clone();
        let si = if !flare.is_empty() {
            self.shader_info_for_shader(&flare)?
        } else {
            self.shader_info_for_shader("flareshader")?
        };
        let ds = self.alloc_draw_surf()?;
        let f = &self.draw_surfs[face];
        let vec2 = f.lightmap_vecs[2];
        // find midpoint
        let mut origin = Vec3::ZERO;
        for v in &f.verts {
            origin += Vec3(v.xyz);
        }
        let scale = 1.0f64 / f.verts.len() as f64;
        origin = Vec3(std::array::from_fn(|i| (scale * f64::from(origin[i])) as f32));
        origin = vector_ma(origin, 2.0, vec2);
        let color = self.shaders[f.shader].color;
        let d = &mut self.draw_surfs[ds];
        d.shader = si;
        d.flare_surface = true;
        d.lightmap_vecs[2] = vec2;
        d.lightmap_origin = origin;
        d.lightmap_vecs[0] = color;
        // FIXME: fog
        Ok(())
    }

    /// `FilterDrawsurfsIntoTree`: emits every draw surface of the entity
    /// that has vertexes (or is a flare) and references it in the leafs.
    pub fn filter_drawsurfs_into_tree(&mut self, e: usize, tree: &mut Tree) -> Result<()> {
        qprintf!("----- FilterDrawsurfsIntoTree -----\n");
        let mut c_surfs = 0;
        let mut c_refs = 0;
        let mut i = self.entities[e].first_draw_surf;
        // flares created on the way are appended and processed too
        while i < self.draw_surfs.len() {
            let ds = &self.draw_surfs[i];
            if ds.verts.is_empty() && !ds.flare_surface {
                i += 1;
                continue;
            }
            let refs;
            if ds.misc_model {
                refs = self.filter_misc_model_surf_into_tree(i, tree)?;
                self.emit_model_surf(i)?;
            } else if ds.patch {
                refs = self.filter_patch_surf_into_tree(i, tree)?;
                self.emit_patch_surf(i)?;
            } else if ds.flare_surface {
                refs = self.filter_flare_surf_into_tree(i, tree);
                self.emit_flare_surf(i)?;
            } else {
                refs = self.filter_face_into_tree(i, tree)?;
                if !self.shaders[self.draw_surfs[i].shader].flare_shader.is_empty() {
                    self.create_flare_surface(i)?;
                }
                self.emit_planar_surf(i)?;
            }
            if refs > 0 {
                c_surfs += 1;
                c_refs += refs;
            }
            i += 1;
        }
        qprintf!("{:5} emited drawsurfs\n", c_surfs);
        qprintf!("{:5} references\n", c_refs);
        qprintf!("{:5} stripfaces\n", self.surf_stats.c_strip_surfaces);
        qprintf!("{:5} fanfaces\n", self.surf_stats.c_fan_surfaces);
        Ok(())
    }
}
