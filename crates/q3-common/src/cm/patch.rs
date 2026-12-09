//! Collision against curved surfaces (bezier patch meshes).
//!
//! Port of `code/qcommon/cm_patch.c`. A patch is subdivided into a grid of
//! points on the curve; each grid cell becomes one or two "facets", convex
//! volumes bounded by the surface plane, border planes and bevels.
//!
//! The C code mixes `float` math with `double` literals (`0.1`, `0.125`);
//! where that changes rounding the expressions are evaluated in `f64` so the
//! results match the original bit for bit. The `r_debugSurfaceUpdate` debug
//! visualisation is not ported.

use q3_shared::math::{Vec3, add_point_to_bounds, clear_bounds};

use super::polylib::{MAX_MAP_BOUNDS, Winding};
use super::{SURFACE_CLIP_EPSILON, TraceWork};
use crate::error::Q3Result;

pub const MAX_FACETS: usize = 1024;
pub const MAX_PATCH_PLANES: usize = 2048;
pub const MAX_GRID_SIZE: usize = 129;
/// 3 or 4 borders + 6 axial bevels + 4 or 3 * 4 edge bevels.
pub const MAX_BORDERS: usize = 4 + 6 + 16;

/// Never more than this many units away from the curve.
const SUBDIVIDE_DISTANCE: f32 = 16.0;
const PLANE_TRI_EPSILON: f64 = 0.1;
const WRAP_POINT_EPSILON: f64 = 0.1;
const POINT_EPSILON: f64 = 0.1;
const NORMAL_EPSILON: f64 = 0.0001;
const DIST_EPSILON: f64 = 0.02;

const SIDE_FRONT: i32 = 0;
const SIDE_BACK: i32 = 1;
const SIDE_ON: i32 = 2;

/// `patchPlane_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PatchPlane {
    pub plane: [f32; 4],
    /// `signx + (signy << 1) + (signz << 2)`, used as lookup during collision.
    pub signbits: usize,
}

/// `facet_t`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Facet {
    pub surface_plane: i32,
    pub num_borders: usize,
    pub border_planes: [i32; MAX_BORDERS],
    pub border_inward: [bool; MAX_BORDERS],
    pub border_no_adjust: [bool; MAX_BORDERS],
}

impl Default for Facet {
    fn default() -> Self {
        Facet {
            surface_plane: 0,
            num_borders: 0,
            border_planes: [0; MAX_BORDERS],
            border_inward: [false; MAX_BORDERS],
            border_no_adjust: [false; MAX_BORDERS],
        }
    }
}

impl Facet {
    /// Appends a border, refusing to overflow the fixed arrays (the C code
    /// only prints "too many bevels" and writes past the end).
    fn push_border(&mut self, plane: i32, inward: bool) -> bool {
        if self.num_borders >= MAX_BORDERS {
            q3_shared::com_printf!("ERROR: too many bevels\n");
            return false;
        }
        let n = self.num_borders;
        self.border_planes[n] = plane;
        self.border_no_adjust[n] = false;
        self.border_inward[n] = inward;
        self.num_borders += 1;
        true
    }
}

/// `patchCollide_t`.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchCollide {
    pub bounds: [Vec3; 2],
    /// Surface planes plus edge planes.
    pub planes: Vec<PatchPlane>,
    pub facets: Vec<Facet>,
}

#[inline]
fn pdot(p: Vec3, plane: &[f32; 4]) -> f32 {
    p[0] * plane[0] + p[1] * plane[1] + p[2] * plane[2]
}

#[inline]
fn pnormal(plane: &[f32; 4]) -> Vec3 {
    Vec3::new(plane[0], plane[1], plane[2])
}

/// `-plane` the way the C code writes it (`VectorNegate`, `-plane[3]`).
#[inline]
fn negate(plane: &[f32; 4]) -> [f32; 4] {
    [-plane[0], -plane[1], -plane[2], -plane[3]]
}

/// `CM_SignbitsForNormal`.
fn signbits_for_normal(n: &[f32; 4]) -> usize {
    (0..3).filter(|&j| n[j] < 0.0).fold(0, |b, j| b | (1 << j))
}

/// Math and winding operations linked by `CM_GeneratePatchCollide`.
/// The game links cm_polylib; bspc links its own l_poly and l_math.
pub trait PatchGeometry {
    fn dot(a: Vec3, b: Vec3) -> f32 {
        a.dot(b)
    }
    fn cross(a: Vec3, b: Vec3) -> Vec3 {
        a.cross(b)
    }
    fn normalize(v: &mut Vec3) -> f32 {
        v.normalize()
    }
    fn base(n: Vec3, d: f32) -> Q3Result<Winding> {
        Winding::base_for_plane(n, d)
    }
    fn chop(w: Winding, n: Vec3, d: f32) -> Q3Result<Option<Winding>> {
        w.chop(n, d, 0.1)
    }
    const BACK_PLANE: bool = true;
}

struct GameGeometry;
impl PatchGeometry for GameGeometry {}

/// `CM_PlaneFromPoints`: `None` if the triangle is degenerate. The normal
/// points out of the clock for clockwise ordered points.
fn plane_from_points<G: PatchGeometry>(a: Vec3, b: Vec3, c: Vec3) -> Option<[f32; 4]> {
    let d1 = b - a;
    let d2 = c - a;
    let mut n = G::cross(d2, d1);
    if G::normalize(&mut n) == 0.0 {
        return None;
    }
    Some([n[0], n[1], n[2], G::dot(a, n)])
}

// ===========================================================================
// grid subdivision
// ===========================================================================

/// `CM_NeedsSubdivision`: true if the quadratic curve is not flat enough for
/// collision detection.
fn needs_subdivision(a: Vec3, b: Vec3, c: Vec3) -> bool {
    let mut cmid = Vec3::ZERO;
    let mut lmid = Vec3::ZERO;
    for i in 0..3 {
        // linear midpoint
        lmid[i] = (0.5 * (a[i] + c[i]) as f64) as f32;
        // exact curve midpoint
        cmid[i] = (0.5 * (0.5 * (a[i] + b[i]) as f64 + 0.5 * (b[i] + c[i]) as f64)) as f32;
    }
    (cmid - lmid).length() >= SUBDIVIDE_DISTANCE
}

/// `CM_Subdivide`: control points a, b, c become a, out1, out2, out3, c.
fn subdivide(a: Vec3, b: Vec3, c: Vec3) -> (Vec3, Vec3, Vec3) {
    let mut o1 = Vec3::ZERO;
    let mut o2 = Vec3::ZERO;
    let mut o3 = Vec3::ZERO;
    for i in 0..3 {
        o1[i] = 0.5 * (a[i] + b[i]);
        o3[i] = 0.5 * (b[i] + c[i]);
        o2[i] = 0.5 * (o1[i] + o3[i]);
    }
    (o1, o2, o3)
}

/// `CM_ComparePoints`.
fn compare_points(a: Vec3, b: Vec3) -> bool {
    (0..3).all(|i| {
        let d = (a[i] - b[i]) as f64;
        (-POINT_EPSILON..=POINT_EPSILON).contains(&d)
    })
}

/// `cGrid_t`: `points[i][j]` with i along the width.
struct Grid {
    width: usize,
    height: usize,
    wrap_width: bool,
    wrap_height: bool,
    points: Vec<Vec3>,
}

impl Grid {
    #[inline]
    fn p(&self, i: usize, j: usize) -> Vec3 {
        self.points[i * MAX_GRID_SIZE + j]
    }

    #[inline]
    fn set(&mut self, i: usize, j: usize, v: Vec3) {
        self.points[i * MAX_GRID_SIZE + j] = v;
    }

    /// `CM_TransposeGrid`: swaps the rows and columns in place.
    fn transpose(&mut self) {
        self.points.resize(self.width.max(self.height) * MAX_GRID_SIZE, Vec3::ZERO);
        if self.width > self.height {
            for i in 0..self.height {
                for j in i + 1..self.width {
                    if j < self.height {
                        let t = self.p(i, j);
                        self.set(i, j, self.p(j, i));
                        self.set(j, i, t);
                    } else {
                        self.set(i, j, self.p(j, i));
                    }
                }
            }
        } else {
            for i in 0..self.width {
                for j in i + 1..self.height {
                    if j < self.width {
                        let t = self.p(j, i);
                        self.set(j, i, self.p(i, j));
                        self.set(i, j, t);
                    } else {
                        self.set(j, i, self.p(i, j));
                    }
                }
            }
        }
        std::mem::swap(&mut self.width, &mut self.height);
        std::mem::swap(&mut self.wrap_width, &mut self.wrap_height);
    }

    /// `CM_SetGridWrapWidth`: wraps if the left and right columns are equal.
    fn set_wrap_width(&mut self) {
        self.wrap_width = (0..self.height).all(|i| {
            (0..3).all(|j| {
                let d = (self.p(0, i)[j] - self.p(self.width - 1, i)[j]) as f64;
                (-WRAP_POINT_EPSILON..=WRAP_POINT_EPSILON).contains(&d)
            })
        });
    }

    /// `CM_SubdivideGridColumns`: adds columns until all the approximating
    /// points are within `SUBDIVIDE_DISTANCE` of the true curve.
    fn subdivide_columns(&mut self) -> Q3Result<()> {
        let mut i = 0;
        while i + 2 < self.width {
            // points[i] and points[i+2] are interpolating control points,
            // points[i+1] an approximating one.
            // First see if the approximating column can be collapsed away.
            let flat = (0..self.height).all(|j| !needs_subdivision(self.p(i, j), self.p(i + 1, j), self.p(i + 2, j)));
            if flat {
                for j in 0..self.height {
                    for k in i + 2..self.width {
                        self.set(k - 1, j, self.p(k, j));
                    }
                }
                self.width -= 1;
                // go to the next curve segment
                i += 1;
                continue;
            }

            // subdivide the curve
            if self.width + 2 > MAX_GRID_SIZE {
                crate::drop_error!("CM_SubdivideGridColumns: grid exceeds MAX_GRID_SIZE");
            }
            self.points.resize((self.width + 2) * MAX_GRID_SIZE, Vec3::ZERO);
            for j in 0..self.height {
                let (prev, mid, next) = (self.p(i, j), self.p(i + 1, j), self.p(i + 2, j));
                // make room for two additional columns: i+1 is replaced,
                // i+2 becomes i+4, and i+1..=i+3 are generated
                let mut k = self.width - 1;
                while k > i + 1 {
                    self.set(k + 2, j, self.p(k, j));
                    k -= 1;
                }
                let (o1, o2, o3) = subdivide(prev, mid, next);
                self.set(i + 1, j, o1);
                self.set(i + 2, j, o2);
                self.set(i + 3, j, o3);
            }
            self.width += 2;
            // the new approximating point at i+1 may need to be removed or
            // subdivided further, so don't advance i
        }
        Ok(())
    }

    /// `CM_RemoveDegenerateColumns`: removes identical neighbouring columns.
    fn remove_degenerate_columns(&mut self) {
        let mut i = 0;
        while i + 1 < self.width {
            let degenerate = (0..self.height).all(|j| compare_points(self.p(i, j), self.p(i + 1, j)));
            if !degenerate {
                i += 1;
                continue;
            }
            for j in 0..self.height {
                for k in i + 2..self.width {
                    self.set(k - 1, j, self.p(k, j));
                }
            }
            self.width -= 1;
            // check against the next column (stay at i)
        }
    }
}

// ===========================================================================
// patch collide generation
// ===========================================================================

/// `CM_PlaneEqual`: `Some(flipped)` if the planes match.
fn plane_equal(p: &PatchPlane, plane: &[f32; 4]) -> Option<bool> {
    let close = |a: &[f32; 4], b: &[f32; 4]| {
        ((a[0] - b[0]).abs() as f64) < NORMAL_EPSILON
            && ((a[1] - b[1]).abs() as f64) < NORMAL_EPSILON
            && ((a[2] - b[2]).abs() as f64) < NORMAL_EPSILON
            && ((a[3] - b[3]).abs() as f64) < DIST_EPSILON
    };
    if close(&p.plane, plane) {
        return Some(false);
    }
    if close(&p.plane, &negate(plane)) {
        return Some(true);
    }
    None
}

/// `CM_SnapVector`.
fn snap_vector(normal: &mut Vec3) {
    for i in 0..3 {
        if ((normal[i] - 1.0).abs() as f64) < NORMAL_EPSILON {
            *normal = Vec3::ZERO;
            normal[i] = 1.0;
            break;
        }
        if ((normal[i] - -1.0).abs() as f64) < NORMAL_EPSILON {
            *normal = Vec3::ZERO;
            normal[i] = -1.0;
            break;
        }
    }
}

/// Grid of plane numbers for the two triangles of each grid cell.
struct GridPlanes {
    cells: Vec<[i32; 2]>,
    height: usize,
}

impl GridPlanes {
    #[inline]
    fn get(&self, i: usize, j: usize) -> [i32; 2] {
        self.cells[i * self.height + j]
    }
}

/// The `planes`/`facets` work arrays of `CM_PatchCollideFromGrid`.
struct Generator<G> {
    geometry: std::marker::PhantomData<G>,
    planes: Vec<PatchPlane>,
    facets: Vec<Facet>,
}

impl<G: PatchGeometry> Generator<G> {
    fn add_plane(&mut self, plane: [f32; 4]) -> Q3Result<i32> {
        if self.planes.len() == MAX_PATCH_PLANES {
            crate::drop_error!("MAX_PATCH_PLANES");
        }
        self.planes.push(PatchPlane { plane, signbits: signbits_for_normal(&plane) });
        Ok(self.planes.len() as i32 - 1)
    }

    /// `CM_FindPlane2`: returns the plane number and whether it is flipped.
    fn find_plane2(&mut self, plane: [f32; 4]) -> Q3Result<(i32, bool)> {
        // see if the points are close enough to an existing plane
        for (i, p) in self.planes.iter().enumerate() {
            if let Some(flipped) = plane_equal(p, &plane) {
                return Ok((i as i32, flipped));
            }
        }
        Ok((self.add_plane(plane)?, false))
    }

    /// `CM_FindPlane`.
    fn find_plane(&mut self, p1: Vec3, p2: Vec3, p3: Vec3) -> Q3Result<i32> {
        let Some(plane) = plane_from_points::<G>(p1, p2, p3) else {
            return Ok(-1);
        };
        let off = |p: Vec3, pl: &[f32; 4]| {
            let d = (G::dot(p, pnormal(pl)) - pl[3]) as f64;
            !(-PLANE_TRI_EPSILON..=PLANE_TRI_EPSILON).contains(&d)
        };
        // see if the points are close enough to an existing plane
        for (i, pp) in self.planes.iter().enumerate() {
            if G::dot(pnormal(&plane), pnormal(&pp.plane)) < 0.0 {
                continue; // allow backwards planes?
            }
            if off(p1, &pp.plane) || off(p2, &pp.plane) || off(p3, &pp.plane) {
                continue;
            }
            return Ok(i as i32);
        }
        self.add_plane(plane)
    }

    /// `CM_PointOnPlaneSide`.
    fn point_on_plane_side(&self, p: Vec3, plane_num: i32) -> i32 {
        if plane_num == -1 {
            return SIDE_ON;
        }
        let plane = &self.planes[plane_num as usize].plane;
        let d = (G::dot(p, pnormal(plane)) - plane[3]) as f64;
        if d > PLANE_TRI_EPSILON {
            SIDE_FRONT
        } else if d < -PLANE_TRI_EPSILON {
            SIDE_BACK
        } else {
            SIDE_ON
        }
    }

    /// `CM_GridPlane`.
    fn grid_plane(gp: &GridPlanes, i: usize, j: usize, tri: usize) -> i32 {
        let p = gp.get(i, j);
        if p[tri] != -1 {
            return p[tri];
        }
        if p[tri ^ 1] != -1 {
            return p[tri ^ 1];
        }
        // should never happen
        q3_shared::com_printf!("WARNING: CM_GridPlane unresolvable\n");
        -1
    }

    /// `CM_EdgePlaneNum`.
    fn edge_plane_num(&mut self, grid: &Grid, gp: &GridPlanes, i: usize, j: usize, k: usize) -> Q3Result<i32> {
        // (first point, second point, triangle, swap the points)
        let (p1, p2, tri, swap) = match k {
            0 => (grid.p(i, j), grid.p(i + 1, j), 0, false),             // top border
            2 => (grid.p(i, j + 1), grid.p(i + 1, j + 1), 1, true),      // bottom border
            3 => (grid.p(i, j), grid.p(i, j + 1), 1, true),              // left border
            1 => (grid.p(i + 1, j), grid.p(i + 1, j + 1), 0, false),     // right border
            4 => (grid.p(i + 1, j + 1), grid.p(i, j), 0, false),         // diagonal out of triangle 0
            5 => (grid.p(i, j), grid.p(i + 1, j + 1), 1, false),         // diagonal out of triangle 1
            _ => crate::drop_error!("CM_EdgePlaneNum: bad k"),
        };
        let p = Self::grid_plane(gp, i, j, tri);
        if p == -1 {
            return Ok(-1);
        }
        let up = p1.ma(4.0, pnormal(&self.planes[p as usize].plane));
        if swap { self.find_plane(p2, p1, up) } else { self.find_plane(p1, p2, up) }
    }

    /// `CM_SetBorderInward`.
    fn set_border_inward(&self, facet: &mut Facet, grid: &Grid, i: usize, j: usize, which: i32) {
        let points: &[Vec3] = &match which {
            -1 => vec![grid.p(i, j), grid.p(i + 1, j), grid.p(i + 1, j + 1), grid.p(i, j + 1)],
            0 => vec![grid.p(i, j), grid.p(i + 1, j), grid.p(i + 1, j + 1)],
            _ => vec![grid.p(i + 1, j + 1), grid.p(i, j + 1), grid.p(i, j)],
        };

        for k in 0..facet.num_borders {
            let mut front = 0;
            let mut back = 0;
            for &p in points {
                match self.point_on_plane_side(p, facet.border_planes[k]) {
                    SIDE_FRONT => front += 1,
                    SIDE_BACK => back += 1,
                    _ => {}
                }
            }
            if front > 0 && back == 0 {
                facet.border_inward[k] = true;
            } else if back > 0 && front == 0 {
                facet.border_inward[k] = false;
            } else if front == 0 && back == 0 {
                // flat side border
                facet.border_planes[k] = -1;
            } else {
                // bisecting side border
                q3_shared::com_dprintf!("WARNING: CM_SetBorderInward: mixed plane sides\n");
                facet.border_inward[k] = false;
            }
        }
    }

    /// The facet's surface winding chopped by its (inward facing) borders.
    fn facet_winding(&self, facet: &Facet, skip_surface: bool) -> Q3Result<Option<Winding>> {
        let plane = self.planes[facet.surface_plane as usize].plane;
        let mut w = Some(G::base(pnormal(&plane), plane[3])?);
        for j in 0..facet.num_borders {
            let Some(cur) = w else { break };
            let bp = facet.border_planes[j];
            if skip_surface && bp == facet.surface_plane {
                w = Some(cur);
                continue;
            }
            let mut plane = self.planes[bp as usize].plane;
            if !facet.border_inward[j] {
                // VectorSubtract( vec3_origin, plane, plane )
                plane = [0.0 - plane[0], 0.0 - plane[1], 0.0 - plane[2], -plane[3]];
            }
            w = G::chop(cur, pnormal(&plane), plane[3])?;
        }
        Ok(w)
    }

    /// `CM_ValidateFacet`: false if the facet isn't bounded by its borders.
    fn validate_facet(&self, facet: &Facet) -> Q3Result<bool> {
        if facet.surface_plane == -1 {
            return Ok(false);
        }
        if facet.border_planes[..facet.num_borders].contains(&-1) {
            // the C loop stops at the first missing border, unless the
            // winding was already chopped away (which also fails)
            return Ok(false);
        }
        let Some(w) = self.facet_winding(facet, false)? else {
            return Ok(false); // winding was completely chopped away
        };
        // see if the facet is unreasonably large
        let (mins, maxs) = w.bounds();
        for j in 0..3 {
            if maxs[j] - mins[j] > MAX_MAP_BOUNDS {
                return Ok(false); // we must be missing a plane
            }
            if mins[j] >= MAX_MAP_BOUNDS || maxs[j] <= -MAX_MAP_BOUNDS {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `CM_AddFacetBevels`.
    fn add_facet_bevels(&mut self, facet: &mut Facet) -> Q3Result<()> {
        let Some(w) = self.facet_winding(facet, true)? else {
            return Ok(());
        };
        let (mins, maxs) = w.bounds();
        let surface = self.planes[facet.surface_plane as usize];

        let present = |g: &Self, facet: &Facet, plane: &[f32; 4]| {
            facet.border_planes[..facet.num_borders]
                .iter()
                .any(|&b| plane_equal(&g.planes[b as usize], plane).is_some())
        };

        // add the axial planes
        for axis in 0..3 {
            for dir in [-1.0f32, 1.0] {
                let mut plane = [0.0f32; 4];
                plane[axis] = dir;
                plane[3] = if dir == 1.0 { maxs[axis] } else { -mins[axis] };
                // if it's the surface plane
                if plane_equal(&surface, &plane).is_some() {
                    continue;
                }
                // see if the plane is already present
                if !present(self, facet, &plane) {
                    let (num, flipped) = self.find_plane2(plane)?;
                    facet.push_border(num, flipped);
                }
            }
        }

        // add the edge bevels: test the non-axial plane edges
        let n = w.p.len();
        for j in 0..n {
            let k = (j + 1) % n;
            let mut vec = w.p[j] - w.p[k];
            // if it's a degenerate edge
            if G::normalize(&mut vec) < 0.5 {
                continue;
            }
            snap_vector(&mut vec);
            if (0..3).any(|k| vec[k] == -1.0 || vec[k] == 1.0) {
                continue; // only test non-axial edges
            }

            // try the six possible slanted axials from this edge
            for axis in 0..3 {
                for dir in [-1.0f32, 1.0] {
                    // construct a plane
                    let mut vec2 = Vec3::ZERO;
                    vec2[axis] = dir;
                    let mut normal = G::cross(vec, vec2);
                    if G::normalize(&mut normal) < 0.5 {
                        continue;
                    }
                    let plane = [normal[0], normal[1], normal[2], G::dot(w.p[j], normal)];

                    // if all the points of the facet winding are behind
                    // this plane, it is a proper edge bevel
                    if w.p.iter().any(|&p| ((G::dot(p, pnormal(&plane)) - plane[3]) as f64) > 0.1) {
                        continue; // point in front
                    }
                    // if it's the surface plane
                    if plane_equal(&surface, &plane).is_some() {
                        continue;
                    }
                    // see if the plane is already present
                    if present(self, facet, &plane) {
                        continue;
                    }
                    if facet.num_borders >= MAX_BORDERS {
                        q3_shared::com_printf!("ERROR: too many bevels\n");
                        continue;
                    }
                    let (num, flipped) = self.find_plane2(plane)?;
                    if facet.border_planes[..facet.num_borders].contains(&num) {
                        q3_shared::com_printf!("WARNING: bevel plane already used\n");
                    }
                    let mut newplane = self.planes[num as usize].plane;
                    if !flipped {
                        newplane = negate(&newplane);
                    }
                    if G::chop(w.clone(), pnormal(&newplane), newplane[3])?.is_none() {
                        q3_shared::com_dprintf!("WARNING: CM_AddFacetBevels... invalid bevel\n");
                        continue;
                    }
                    facet.push_border(num, flipped);
                }
            }
        }

        // add opposite plane
        if G::BACK_PLANE {
            facet.push_border(facet.surface_plane, true);
        }
        Ok(())
    }

    /// Validates and stores a facet.
    fn finish_facet(&mut self, mut facet: Facet) -> Q3Result<()> {
        if self.validate_facet(&facet)? {
            self.add_facet_bevels(&mut facet)?;
            self.facets.push(facet);
        }
        Ok(())
    }

    /// `CM_PatchCollideFromGrid`.
    #[allow(clippy::wrong_self_convention)] // keeps the C name; fills `self`
    fn from_grid(&mut self, grid: &Grid) -> Q3Result<()> {
        const EN_TOP: usize = 0;
        const EN_RIGHT: usize = 1;
        const EN_BOTTOM: usize = 2;
        const EN_LEFT: usize = 3;

        // find the planes for each triangle of the grid
        let mut gp = GridPlanes {
            cells: Vec::with_capacity((grid.width - 1) * (grid.height - 1)),
            height: grid.height - 1,
        };
        for i in 0..grid.width - 1 {
            for j in 0..grid.height - 1 {
                let t0 = self.find_plane(grid.p(i, j), grid.p(i + 1, j), grid.p(i + 1, j + 1))?;
                let t1 = self.find_plane(grid.p(i + 1, j + 1), grid.p(i, j + 1), grid.p(i, j))?;
                gp.cells.push([t0, t1]);
            }
        }

        // create the borders for each facet
        for i in 0..grid.width - 1 {
            for j in 0..grid.height - 1 {
                let here = gp.get(i, j);
                let mut borders = [-1i32; 4];
                let mut no_adjust = [false; 4];

                if j > 0 {
                    borders[EN_TOP] = gp.get(i, j - 1)[1];
                } else if grid.wrap_height {
                    borders[EN_TOP] = gp.get(i, grid.height - 2)[1];
                }
                no_adjust[EN_TOP] = borders[EN_TOP] == here[0];
                if borders[EN_TOP] == -1 || no_adjust[EN_TOP] {
                    borders[EN_TOP] = self.edge_plane_num(grid, &gp, i, j, 0)?;
                }

                if j < grid.height - 2 {
                    borders[EN_BOTTOM] = gp.get(i, j + 1)[0];
                } else if grid.wrap_height {
                    borders[EN_BOTTOM] = gp.get(i, 0)[0];
                }
                no_adjust[EN_BOTTOM] = borders[EN_BOTTOM] == here[1];
                if borders[EN_BOTTOM] == -1 || no_adjust[EN_BOTTOM] {
                    borders[EN_BOTTOM] = self.edge_plane_num(grid, &gp, i, j, 2)?;
                }

                if i > 0 {
                    borders[EN_LEFT] = gp.get(i - 1, j)[0];
                } else if grid.wrap_width {
                    borders[EN_LEFT] = gp.get(grid.width - 2, j)[0];
                }
                no_adjust[EN_LEFT] = borders[EN_LEFT] == here[1];
                if borders[EN_LEFT] == -1 || no_adjust[EN_LEFT] {
                    borders[EN_LEFT] = self.edge_plane_num(grid, &gp, i, j, 3)?;
                }

                if i < grid.width - 2 {
                    borders[EN_RIGHT] = gp.get(i + 1, j)[1];
                } else if grid.wrap_width {
                    borders[EN_RIGHT] = gp.get(0, j)[1];
                }
                no_adjust[EN_RIGHT] = borders[EN_RIGHT] == here[0];
                if borders[EN_RIGHT] == -1 || no_adjust[EN_RIGHT] {
                    borders[EN_RIGHT] = self.edge_plane_num(grid, &gp, i, j, 1)?;
                }

                if self.facets.len() == MAX_FACETS {
                    crate::drop_error!("MAX_FACETS");
                }

                let mut facet = Facet::default();
                if here[0] == here[1] {
                    if here[0] == -1 {
                        continue; // degenerate
                    }
                    facet.surface_plane = here[0];
                    facet.num_borders = 4;
                    for (n, e) in [EN_TOP, EN_RIGHT, EN_BOTTOM, EN_LEFT].into_iter().enumerate() {
                        facet.border_planes[n] = borders[e];
                        facet.border_no_adjust[n] = no_adjust[e];
                    }
                    self.set_border_inward(&mut facet, grid, i, j, -1);
                    self.finish_facet(facet)?;
                } else {
                    // two separate triangles
                    facet.surface_plane = here[0];
                    facet.num_borders = 3;
                    facet.border_planes[0] = borders[EN_TOP];
                    facet.border_no_adjust[0] = no_adjust[EN_TOP];
                    facet.border_planes[1] = borders[EN_RIGHT];
                    facet.border_no_adjust[1] = no_adjust[EN_RIGHT];
                    facet.border_planes[2] = here[1];
                    if facet.border_planes[2] == -1 {
                        facet.border_planes[2] = borders[EN_BOTTOM];
                        if facet.border_planes[2] == -1 {
                            facet.border_planes[2] = self.edge_plane_num(grid, &gp, i, j, 4)?;
                        }
                    }
                    self.set_border_inward(&mut facet, grid, i, j, 0);
                    self.finish_facet(facet)?;

                    if self.facets.len() == MAX_FACETS {
                        crate::drop_error!("MAX_FACETS");
                    }
                    let mut facet = Facet { surface_plane: here[1], num_borders: 3, ..Default::default() };
                    facet.border_planes[0] = borders[EN_BOTTOM];
                    facet.border_no_adjust[0] = no_adjust[EN_BOTTOM];
                    facet.border_planes[1] = borders[EN_LEFT];
                    facet.border_no_adjust[1] = no_adjust[EN_LEFT];
                    facet.border_planes[2] = here[0];
                    if facet.border_planes[2] == -1 {
                        facet.border_planes[2] = borders[EN_TOP];
                        if facet.border_planes[2] == -1 {
                            facet.border_planes[2] = self.edge_plane_num(grid, &gp, i, j, 5)?;
                        }
                    }
                    self.set_border_inward(&mut facet, grid, i, j, 1);
                    self.finish_facet(facet)?;
                }
            }
        }
        Ok(())
    }
}

impl PatchCollide {
    /// `CM_GeneratePatchCollide`: builds the facet structure for a patch
    /// mesh. `points` is packed as concatenated rows.
    pub fn generate(width: usize, height: usize, points: &[Vec3]) -> Q3Result<PatchCollide> {
        Self::generate_with::<GameGeometry>(width, height, points)
    }

    /// `CM_GeneratePatchCollide` with the geometry routines of the calling tool.
    pub fn generate_with<G: PatchGeometry>(width: usize, height: usize, points: &[Vec3]) -> Q3Result<Self> {
        if width <= 2 || height <= 2 || points.len() < width * height {
            crate::drop_error!("CM_GeneratePatchFacets: bad parameters: ({width}, {height})");
        }
        if width & 1 == 0 || height & 1 == 0 {
            crate::drop_error!("CM_GeneratePatchFacets: even sizes are invalid for quadratic meshes");
        }
        if width > MAX_GRID_SIZE || height > MAX_GRID_SIZE {
            crate::drop_error!("CM_GeneratePatchFacets: source is > MAX_GRID_SIZE");
        }

        // build a grid
        let mut grid = Grid {
            width,
            height,
            wrap_width: false,
            wrap_height: false,
            points: vec![Vec3::ZERO; width * MAX_GRID_SIZE],
        };
        for i in 0..width {
            for j in 0..height {
                grid.set(i, j, points[j * width + i]);
            }
        }

        // subdivide the grid
        grid.set_wrap_width();
        grid.subdivide_columns()?;
        grid.remove_degenerate_columns();
        grid.transpose();
        grid.set_wrap_width();
        grid.subdivide_columns()?;
        grid.remove_degenerate_columns();

        // we now have a grid of points exactly on the curve; the
        // approximate surface defined by these points is collided against
        let (mut mins, mut maxs) = clear_bounds();
        for i in 0..grid.width {
            for j in 0..grid.height {
                add_point_to_bounds(grid.p(i, j), &mut mins, &mut maxs);
            }
        }

        let mut generator = Generator::<G> { planes: Vec::new(), facets: Vec::new(), geometry: std::marker::PhantomData };
        generator.from_grid(&grid)?;

        // expand by one unit for epsilon purposes
        Ok(PatchCollide {
            bounds: [mins - Vec3::splat(1.0), maxs + Vec3::splat(1.0)],
            planes: generator.planes,
            facets: generator.facets,
        })
    }

    /// `CM_TracePointThroughPatchCollide`: special case for point traces
    /// because the patch collide "brushes" have no volume.
    fn trace_point_through(&self, tw: &mut TraceWork, player_curve_clip: bool) {
        if !player_curve_clip || !tw.is_point {
            return;
        }

        // determine the trace's relationship to all planes
        let n = self.planes.len();
        let mut front_facing = [false; MAX_PATCH_PLANES];
        let mut intersection = [0f32; MAX_PATCH_PLANES];
        for (i, p) in self.planes.iter().enumerate() {
            let offset = pdot(tw.offsets[p.signbits], &p.plane);
            let d1 = pdot(tw.start, &p.plane) - p.plane[3] + offset;
            let d2 = pdot(tw.end, &p.plane) - p.plane[3] + offset;
            front_facing[i] = d1 > 0.0;
            intersection[i] = if d1 == d2 {
                99999.0
            } else {
                let f = d1 / (d1 - d2);
                if f <= 0.0 { 99999.0 } else { f }
            };
        }
        let _ = n;

        // see if any of the surface planes are intersected
        for facet in &self.facets {
            let sp = facet.surface_plane as usize;
            if !front_facing[sp] {
                continue;
            }
            let intersect = intersection[sp];
            if intersect < 0.0 {
                continue; // surface is behind the starting point
            }
            if intersect > tw.trace.fraction {
                continue; // already hit something closer
            }
            let blocked = (0..facet.num_borders).any(|j| {
                let k = facet.border_planes[j] as usize;
                if front_facing[k] ^ facet.border_inward[j] {
                    intersection[k] > intersect
                } else {
                    intersection[k] < intersect
                }
            });
            if blocked {
                continue;
            }

            // we hit this facet: calculate the intersection with a slight
            // pushoff
            let p = &self.planes[sp];
            let offset = pdot(tw.offsets[p.signbits], &p.plane);
            let d1 = pdot(tw.start, &p.plane) - p.plane[3] + offset;
            let d2 = pdot(tw.end, &p.plane) - p.plane[3] + offset;
            tw.trace.fraction = ((d1 as f64 - SURFACE_CLIP_EPSILON) / (d1 - d2) as f64) as f32;
            if tw.trace.fraction < 0.0 {
                tw.trace.fraction = 0.0;
            }
            tw.trace.plane.normal = pnormal(&p.plane);
            tw.trace.plane.dist = p.plane[3];
        }
    }

    /// The plane (adjusted for the trace volume) and the start/end points to
    /// test against it, as used by tracing and position testing.
    fn adjusted(tw: &TraceWork, raw: &PatchPlane, plane: [f32; 4], border: bool) -> ([f32; 4], Vec3, Vec3) {
        let mut plane = plane;
        if tw.sphere.use_ {
            // adjust the plane distance appropriately for radius
            plane[3] += tw.sphere.radius;
            // find the closest point on the capsule to the plane
            let t = pdot(tw.sphere.offset, &plane);
            if t > 0.0 {
                (plane, tw.start - tw.sphere.offset, tw.end - tw.sphere.offset)
            } else {
                (plane, tw.start + tw.sphere.offset, tw.end + tw.sphere.offset)
            }
        } else {
            let offset = pdot(tw.offsets[raw.signbits], &plane);
            if border {
                // this works even though the plane might be flipped because
                // the bbox is centered
                plane[3] += offset.abs();
            } else {
                plane[3] -= offset;
            }
            (plane, tw.start, tw.end)
        }
    }

    /// `CM_TraceThroughPatchCollide`.
    pub(crate) fn trace_through(&self, tw: &mut TraceWork, player_curve_clip: bool) {
        if tw.is_point {
            self.trace_point_through(tw, player_curve_clip);
            return;
        }

        for facet in &self.facets {
            let mut enter_frac = -1.0f32;
            let mut leave_frac = 1.0f32;
            let mut hitnum: i32 = -1;
            let mut bestplane = [0f32; 4];

            let raw = &self.planes[facet.surface_plane as usize];
            let (plane, startp, endp) = Self::adjusted(tw, raw, raw.plane, false);
            let Some(hit) = check_facet_plane(&plane, startp, endp, &mut enter_frac, &mut leave_frac) else {
                continue;
            };
            if hit {
                bestplane = plane;
            }

            let mut j = 0;
            while j < facet.num_borders {
                let raw = &self.planes[facet.border_planes[j] as usize];
                let plane = if facet.border_inward[j] { negate(&raw.plane) } else { raw.plane };
                let (plane, startp, endp) = Self::adjusted(tw, raw, plane, true);
                let Some(hit) = check_facet_plane(&plane, startp, endp, &mut enter_frac, &mut leave_frac) else {
                    break;
                };
                if hit {
                    hitnum = j as i32;
                    bestplane = plane;
                }
                j += 1;
            }
            if j < facet.num_borders {
                continue;
            }
            // never clip against the back side
            if hitnum == facet.num_borders as i32 - 1 {
                continue;
            }

            if enter_frac < leave_frac && enter_frac >= 0.0 && enter_frac < tw.trace.fraction {
                tw.trace.fraction = enter_frac.max(0.0);
                tw.trace.plane.normal = pnormal(&bestplane);
                tw.trace.plane.dist = bestplane[3];
            }
        }
    }

    /// `CM_PositionTestInPatchCollide`.
    pub(crate) fn position_test(&self, tw: &TraceWork) -> bool {
        if tw.is_point {
            return false;
        }
        'facets: for facet in &self.facets {
            let raw = &self.planes[facet.surface_plane as usize];
            let (plane, startp, _) = Self::adjusted(tw, raw, raw.plane, false);
            if pdot(startp, &plane) - plane[3] > 0.0 {
                continue;
            }
            for j in 0..facet.num_borders {
                let raw = &self.planes[facet.border_planes[j] as usize];
                let plane = if facet.border_inward[j] { negate(&raw.plane) } else { raw.plane };
                let (plane, startp, _) = Self::adjusted(tw, raw, plane, true);
                if pdot(startp, &plane) - plane[3] > 0.0 {
                    continue 'facets;
                }
            }
            // inside this patch facet
            return true;
        }
        false
    }
}

/// `CM_CheckFacetPlane`: `None` if the trace is completely in front of the
/// plane (no intersection with the facet), otherwise whether this plane
/// became the entering plane.
fn check_facet_plane(plane: &[f32; 4], start: Vec3, end: Vec3, enter_frac: &mut f32, leave_frac: &mut f32) -> Option<bool> {
    let d1 = pdot(start, plane) - plane[3];
    let d2 = pdot(end, plane) - plane[3];

    // if completely in front of face, no intersection with the entire facet
    if d1 > 0.0 && (d2 as f64 >= SURFACE_CLIP_EPSILON || d2 >= d1) {
        return None;
    }
    // if it doesn't cross the plane, the plane isn't relevant
    if d1 <= 0.0 && d2 <= 0.0 {
        return Some(false);
    }

    // crosses face
    if d1 > d2 {
        // enter
        let f = (((d1 as f64 - SURFACE_CLIP_EPSILON) / (d1 - d2) as f64) as f32).max(0.0);
        // always favor previous plane hits and thus also the surface plane hit
        if f > *enter_frac {
            *enter_frac = f;
            return Some(true);
        }
    } else {
        // leave
        let f = (((d1 as f64 + SURFACE_CLIP_EPSILON) / (d1 - d2) as f64) as f32).min(1.0);
        if f < *leave_frac {
            *leave_frac = f;
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat 3x3 patch is a single quad: one facet whose borders are the
    /// four edges, axial bevels and the back plane.
    #[test]
    fn flat_patch() {
        let mut pts = Vec::new();
        for y in 0..3 {
            for x in 0..3 {
                pts.push(Vec3::new(x as f32 * 64.0, y as f32 * 64.0, 0.0));
            }
        }
        let pc = PatchCollide::generate(3, 3, &pts).unwrap();
        assert_eq!(pc.facets.len(), 1);
        assert_eq!(pc.bounds, [Vec3::new(-1.0, -1.0, -1.0), Vec3::new(129.0, 129.0, 1.0)]);
        let f = &pc.facets[0];
        assert_eq!(f.surface_plane, 0);
        // the grid ends up transposed, so the first triangle winds towards +z
        assert_eq!(pc.planes[0].plane, [0.0, 0.0, 1.0, 0.0]);
        // 4 edges + back plane: the x/y axial bevels coincide with the edges
        // and +-z with the surface (front and back)
        assert_eq!(f.num_borders, 4 + 1);
    }

    #[test]
    fn curved_patch_subdivides() {
        // a 3x3 arch bulging 64 units up in the middle row
        let mut pts = Vec::new();
        for y in 0..3 {
            for x in 0..3 {
                let z = if x == 1 { 128.0 } else { 0.0 };
                pts.push(Vec3::new(x as f32 * 128.0, y as f32 * 64.0, z));
            }
        }
        let pc = PatchCollide::generate(3, 3, &pts).unwrap();
        assert!(pc.facets.len() > 2, "{} facets", pc.facets.len());
        // the curve peaks at z = 64
        assert_eq!(pc.bounds[1][2], 65.0);
    }
}
