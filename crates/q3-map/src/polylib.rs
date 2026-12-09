//! Port of `common/polylib.c`: convex polygons ("windings") and plane
//! clipping, as q3map uses them. bspc's variant (code/bspc/l_poly.c) is in
//! the [`bspc`] submodule.
//!
//! A [`Winding`] owns its points (`numpoints` is `p.len()`). C frees the
//! input of the "chop" functions; here they take the winding by value.
//!
//! Rounding follows C with `vec_t = float`: point/plane distances are float,
//! but comparisons against the `ON_EPSILON` macro (a `double` literal) are
//! done in double, whereas an epsilon passed as a `vec_t` parameter (e.g.
//! `ChopWinding` passing `ON_EPSILON` to `ClipWindingEpsilon`) is float.

use crate::cmdlib::{Error, Result};
use crate::mathlib::{
    SIDE_BACK, SIDE_CROSS, SIDE_FRONT, SIDE_ON, Vec3, cross, dot, vector_length, vector_ma,
    vector_normalize,
};

/// `MAX_POINTS_ON_WINDING` of common/polylib.h.
pub const MAX_POINTS_ON_WINDING: usize = 64;
/// `ON_EPSILON` (a `double` literal in C).
pub const ON_EPSILON: f64 = 0.1;
/// `MAX_WORLD_COORD` (qfiles.h).
pub const MAX_WORLD_COORD: i32 = 128 * 1024;
/// `MIN_WORLD_COORD`.
pub const MIN_WORLD_COORD: i32 = -128 * 1024;
/// `WORLD_SIZE`.
pub const WORLD_SIZE: i32 = MAX_WORLD_COORD - MIN_WORLD_COORD;
/// `BOGUS_RANGE` of polylib.c.
const BOGUS_RANGE: i32 = WORLD_SIZE;

/// `winding_t`: a convex polygon.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Winding {
    pub p: Vec<Vec3>,
}

impl Winding {
    /// A winding with the given points.
    pub fn new(p: Vec<Vec3>) -> Self {
        Winding { p }
    }

    /// `AllocWinding`: an empty winding with room for `points`.
    pub fn with_capacity(points: usize) -> Self {
        Winding {
            p: Vec::with_capacity(points),
        }
    }

    /// `numpoints`.
    #[inline]
    pub fn numpoints(&self) -> usize {
        self.p.len()
    }

    /// `pw`: prints the points like C (`(%5.1f, %5.1f, %5.1f)`).
    pub fn print(&self) {
        for p in &self.p {
            println!("({:5.1}, {:5.1}, {:5.1})", p[0], p[1], p[2]);
        }
    }

    /// `BaseWindingForPlane`: a quad of half-size `MAX_WORLD_COORD` on the
    /// plane.
    pub fn base_for_plane(normal: Vec3, dist: f32) -> Result<Winding> {
        base_for_plane_impl(
            normal,
            dist,
            MAX_WORLD_COORD as f32,
            false,
            "BaseWindingForPlane: no axis found",
        )
    }

    /// `CopyWinding`.
    pub fn copy(&self) -> Winding {
        self.clone()
    }

    /// `ReverseWinding`.
    pub fn reverse(&self) -> Winding {
        Winding {
            p: self.p.iter().rev().copied().collect(),
        }
    }

    /// `RemoveColinearPoints`: drops points whose neighbouring edges have
    /// direction dot product `>= 0.999`.
    pub fn remove_colinear_points(&mut self) {
        let _ = remove_colinear_points_impl(self, None);
    }

    /// `WindingPlane`: normal from `(p2-p0) x (p1-p0)` and distance.
    pub fn plane(&self) -> (Vec3, f32) {
        let v1 = self.p[1] - self.p[0];
        let v2 = self.p[2] - self.p[0];
        let (normal, _) = vector_normalize(cross(v2, v1));
        (normal, dot(self.p[0], normal))
    }

    /// `WindingArea`.
    pub fn area(&self) -> f32 {
        let mut total = 0.0f32;
        for i in 2..self.p.len() {
            let d1 = self.p[i - 1] - self.p[0];
            let d2 = self.p[i] - self.p[0];
            total = (f64::from(total) + 0.5 * vector_length(cross(d1, d2))) as f32;
        }
        total
    }

    /// `WindingBounds`: `(mins, maxs)`, starting from `(99999, -99999)`.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut mins = Vec3([99999.0; 3]);
        let mut maxs = Vec3([-99999.0; 3]);
        for p in &self.p {
            for j in 0..3 {
                let v = p[j];
                if v < mins[j] {
                    mins[j] = v;
                }
                if v > maxs[j] {
                    maxs[j] = v;
                }
            }
        }
        (mins, maxs)
    }

    /// `WindingCenter`: average of the points (float sum, float scale).
    pub fn center(&self) -> Vec3 {
        let mut center = Vec3::ZERO;
        for p in &self.p {
            center = *p + center;
        }
        let scale = (1.0f64 / self.p.len() as f64) as f32;
        Vec3([scale * center[0], scale * center[1], scale * center[2]])
    }

    /// `ClipWindingEpsilon`: splits by the plane into `(front, back)`.
    /// As in C: with no point in front, `back` is a copy (this includes a
    /// winding lying on the plane); otherwise with no point behind, `front`
    /// is a copy.
    pub fn clip_epsilon(
        &self,
        normal: Vec3,
        dist: f32,
        epsilon: f32,
    ) -> Result<(Option<Winding>, Option<Winding>)> {
        clip_impl(self, normal, dist, epsilon, MAX_POINTS_ON_WINDING)
    }

    /// `ChopWindingInPlace`: keeps the front part; `None` if nothing is in
    /// front. The winding is returned unchanged if nothing is behind.
    pub fn chop_in_place(self, normal: Vec3, dist: f32, epsilon: f32) -> Result<Option<Winding>> {
        chop_in_place_impl(self, normal, dist, epsilon, MAX_POINTS_ON_WINDING)
    }

    /// `ChopWinding`: the front part with `ON_EPSILON`.
    pub fn chop(self, normal: Vec3, dist: f32) -> Result<Option<Winding>> {
        Ok(self.clip_epsilon(normal, dist, ON_EPSILON as f32)?.0)
    }

    /// `CheckWinding`: errors for fewer than 3 points, area < 1, points
    /// out of the world, off the plane, degenerate edges or non-convexity.
    pub fn check(&self) -> Result<()> {
        if let Some((_, msg)) = winding_error_impl(self, false) {
            return Err(Error(msg));
        }
        Ok(())
    }

    /// `WindingOnPlaneSide`: `SIDE_FRONT`, `SIDE_BACK`, `SIDE_ON` or
    /// `SIDE_CROSS` with `ON_EPSILON`.
    pub fn on_plane_side(&self, normal: Vec3, dist: f32) -> i32 {
        let mut front = false;
        let mut back = false;
        for p in &self.p {
            let d = f64::from(dot(*p, normal) - dist);
            if d < -ON_EPSILON {
                if front {
                    return SIDE_CROSS;
                }
                back = true;
                continue;
            }
            if d > ON_EPSILON {
                if back {
                    return SIDE_CROSS;
                }
                front = true;
                continue;
            }
        }
        if back {
            SIDE_BACK
        } else if front {
            SIDE_FRONT
        } else {
            SIDE_ON
        }
    }
}

/// `AddWindingToConvexHull`: grows `hull` (on the same plane as `w`, with
/// plane normal `normal`) to also enclose `w`. An empty hull becomes a copy
/// of `w`.
pub fn add_winding_to_convex_hull(w: &Winding, hull: &mut Option<Winding>, normal: Vec3) {
    let Some(h) = hull.as_ref() else {
        *hull = Some(w.clone());
        return;
    };
    let mut hull_points: Vec<Vec3> = h.p.clone();
    let mut hull_dirs: Vec<Vec3> = Vec::new();
    let mut hull_side: Vec<bool> = Vec::new();
    for &p in &w.p {
        let n = hull_points.len();
        // calculate hull side vectors
        hull_dirs.clear();
        for j in 0..n {
            let k = (j + 1) % n;
            let (dir, _) = vector_normalize(hull_points[k] - hull_points[j]);
            hull_dirs.push(cross(normal, dir));
        }
        let mut outside = false;
        hull_side.clear();
        for j in 0..n {
            let dir = p - hull_points[j];
            let d = f64::from(dot(dir, hull_dirs[j]));
            if d >= ON_EPSILON {
                outside = true;
            }
            hull_side.push(d >= -ON_EPSILON);
        }
        // if the point is effectively inside, do nothing
        if !outside {
            continue;
        }
        // find the back side to front side transition
        let Some(j) = (0..n).find(|&j| !hull_side[j % n] && hull_side[(j + 1) % n]) else {
            continue;
        };
        // insert the point here
        let mut new_points = vec![p];
        // copy over all points that aren't double fronts
        let j = (j + 1) % n;
        for k in 0..n {
            if hull_side[(j + k) % n] && hull_side[(j + k + 1) % n] {
                continue;
            }
            new_points.push(hull_points[(j + k + 1) % n]);
        }
        hull_points = new_points;
    }
    *hull = Some(Winding { p: hull_points });
}

// ---------------------------------------------------------------------------
// shared implementations (q3map and bspc differ only in constants)

fn base_for_plane_impl(
    normal: Vec3,
    dist: f32,
    extent: f32,
    float_ma: bool,
    err: &str,
) -> Result<Winding> {
    // find the major axis
    let mut max = -(BOGUS_RANGE as f32);
    let mut x: i32 = -1;
    for i in 0..3 {
        let v = normal[i].abs();
        if v > max {
            x = i as i32;
            max = v;
        }
    }
    if x == -1 {
        return Err(Error::new(err));
    }
    let mut vup = Vec3::ZERO;
    match x {
        0 | 1 => vup[2] = 1.0,
        _ => vup[0] = 1.0,
    }
    let v = dot(vup, normal);
    vup = if float_ma {
        crate::mathlib::vector_ma_f32(vup, -v, normal)
    } else {
        vector_ma(vup, f64::from(-v), normal)
    };
    let (vup, _) = vector_normalize(vup);
    let org = normal * dist;
    let vright = cross(vup, normal);
    let vup = vup * extent;
    let vright = vright * extent;
    // project a really big axis aligned box onto the plane
    Ok(Winding {
        p: vec![
            (org - vright) + vup,
            (org + vright) + vup,
            (org + vright) - vup,
            (org - vright) - vup,
        ],
    })
}

fn remove_colinear_points_impl(w: &mut Winding, max_points: Option<usize>) -> Result<()> {
    let n = w.p.len();
    let mut p = Vec::with_capacity(n);
    for i in 0..n {
        let j = (i + 1) % n;
        let k = (i + n - 1) % n;
        let (v1, _) = vector_normalize(w.p[j] - w.p[i]);
        let (v2, _) = vector_normalize(w.p[i] - w.p[k]);
        if f64::from(dot(v1, v2)) < 0.999 {
            if let Some(m) = max_points
                && p.len() >= m
            {
                return Err(Error::new("RemoveColinearPoints: MAX_POINTS_ON_WINDING"));
            }
            p.push(w.p[i]);
        }
    }
    if p.len() != n {
        w.p = p;
    }
    Ok(())
}

/// Side classification shared by `ClipWindingEpsilon` and
/// `ChopWindingInPlace`; `dists`/`sides` get the wrap-around entry.
fn classify(
    w: &Winding,
    normal: Vec3,
    dist: f32,
    epsilon: f32,
) -> (Vec<f32>, Vec<i32>, [usize; 3]) {
    let mut dists = Vec::with_capacity(w.p.len() + 1);
    let mut sides = Vec::with_capacity(w.p.len() + 1);
    let mut counts = [0usize; 3];
    for p in &w.p {
        let mut d = dot(*p, normal);
        d -= dist;
        dists.push(d);
        let s = if d > epsilon {
            SIDE_FRONT
        } else if d < -epsilon {
            SIDE_BACK
        } else {
            SIDE_ON
        };
        sides.push(s);
        counts[s as usize] += 1;
    }
    // C reads sides[0]/dists[0] even for an empty winding (garbage); use 0
    dists.push(dists.first().copied().unwrap_or(0.0));
    sides.push(sides.first().copied().unwrap_or(SIDE_ON));
    (dists, sides, counts)
}

fn split_point(p1: Vec3, p2: Vec3, d1: f32, d2: f32, normal: Vec3, dist: f32) -> Vec3 {
    let t = d1 / (d1 - d2);
    let mut mid = Vec3::ZERO;
    for j in 0..3 {
        // avoid round off error when possible
        mid[j] = if normal[j] == 1.0 {
            dist
        } else if normal[j] == -1.0 {
            -dist
        } else {
            p1[j] + t * (p2[j] - p1[j])
        };
    }
    mid
}

fn clip_impl(
    w: &Winding,
    normal: Vec3,
    dist: f32,
    epsilon: f32,
    max_points: usize,
) -> Result<(Option<Winding>, Option<Winding>)> {
    let (dists, sides, counts) = classify(w, normal, dist, epsilon);
    if counts[0] == 0 {
        return Ok((None, Some(w.clone())));
    }
    if counts[1] == 0 {
        return Ok((Some(w.clone()), None));
    }
    let n = w.p.len();
    let maxpts = n + 4; // cant use counts[0]+2 because of fp grouping errors
    let mut f = Winding::with_capacity(maxpts);
    let mut b = Winding::with_capacity(maxpts);
    for i in 0..n {
        let p1 = w.p[i];
        if sides[i] == SIDE_ON {
            f.p.push(p1);
            b.p.push(p1);
            continue;
        }
        if sides[i] == SIDE_FRONT {
            f.p.push(p1);
        }
        if sides[i] == SIDE_BACK {
            b.p.push(p1);
        }
        if sides[i + 1] == SIDE_ON || sides[i + 1] == sides[i] {
            continue;
        }
        // generate a split point
        let mid = split_point(p1, w.p[(i + 1) % n], dists[i], dists[i + 1], normal, dist);
        f.p.push(mid);
        b.p.push(mid);
    }
    if f.p.len() > maxpts || b.p.len() > maxpts {
        return Err(Error::new("ClipWinding: points exceeded estimate"));
    }
    if f.p.len() > max_points || b.p.len() > max_points {
        return Err(Error::new("ClipWinding: MAX_POINTS_ON_WINDING"));
    }
    Ok((Some(f), Some(b)))
}

fn chop_in_place_impl(
    w: Winding,
    normal: Vec3,
    dist: f32,
    epsilon: f32,
    max_points: usize,
) -> Result<Option<Winding>> {
    let (dists, sides, counts) = classify(&w, normal, dist, epsilon);
    if counts[0] == 0 {
        return Ok(None);
    }
    if counts[1] == 0 {
        return Ok(Some(w)); // inout stays the same
    }
    let n = w.p.len();
    let maxpts = n + 4;
    let mut f = Winding::with_capacity(maxpts);
    for i in 0..n {
        let p1 = w.p[i];
        if sides[i] == SIDE_ON {
            f.p.push(p1);
            continue;
        }
        if sides[i] == SIDE_FRONT {
            f.p.push(p1);
        }
        if sides[i + 1] == SIDE_ON || sides[i + 1] == sides[i] {
            continue;
        }
        f.p.push(split_point(
            p1,
            w.p[(i + 1) % n],
            dists[i],
            dists[i + 1],
            normal,
            dist,
        ));
    }
    if f.p.len() > maxpts {
        return Err(Error::new("ClipWinding: points exceeded estimate"));
    }
    if f.p.len() > max_points {
        return Err(Error::new("ClipWinding: MAX_POINTS_ON_WINDING"));
    }
    Ok(Some(f))
}

/// `CheckWinding` (q3map, `bspc == false`) and bspc's `WindingError`
/// (`bspc == true`, which also uses bspc's `WindingPlane` and
/// `BOGUS_RANGE`): `None` if the winding is fine, else the error code
/// (`WE_*`) and message.
fn winding_error_impl(w: &Winding, bspc_variant: bool) -> Option<(i32, String)> {
    use bspc::*;
    let n = w.p.len();
    if n < 3 {
        let msg = if bspc_variant {
            format!("winding {n} points")
        } else {
            format!("CheckWinding: {n} points")
        };
        return Some((WE_NOTENOUGHPOINTS, msg));
    }
    let area = w.area();
    if area < 1.0 {
        let msg = if bspc_variant {
            format!("winding {area:.6} area")
        } else {
            format!("CheckWinding: {area:.6} area")
        };
        return Some((WE_SMALLAREA, msg));
    }
    let (facenormal, facedist) = if bspc_variant {
        winding_plane(w)
    } else {
        w.plane()
    };
    for i in 0..n {
        let p1 = w.p[i];
        for j in 0..3 {
            let out = if bspc_variant {
                p1[j] > BOGUS_RANGE as f32 || p1[j] < -(BOGUS_RANGE as f32)
            } else {
                p1[j] > MAX_WORLD_COORD as f32 || p1[j] < MIN_WORLD_COORD as f32
            };
            if out {
                let msg = if bspc_variant {
                    format!(
                        "winding point {j} BUGUS_RANGE '{:.6} {:.6} {:.6}'",
                        p1[0], p1[1], p1[2]
                    )
                } else {
                    format!("CheckFace: BUGUS_RANGE: {:.6}", p1[j])
                };
                return Some((WE_POINTBOGUSRANGE, msg));
            }
        }
        let j = if i + 1 == n { 0 } else { i + 1 };
        // check the point is on the face plane
        let d = f64::from(dot(p1, facenormal) - facedist);
        if d < -ON_EPSILON || d > ON_EPSILON {
            let msg = if bspc_variant {
                format!("winding point {i} off plane")
            } else {
                "CheckWinding: point off plane".into()
            };
            return Some((WE_POINTOFFPLANE, msg));
        }
        // check the edge isnt degenerate
        let p2 = w.p[j];
        let dir = p2 - p1;
        if vector_length(dir) < ON_EPSILON {
            let msg = if bspc_variant {
                format!("winding degenerate edge {i}-{j}")
            } else {
                "CheckWinding: degenerate edge".into()
            };
            return Some((WE_DEGENERATEEDGE, msg));
        }
        let (edgenormal, _) = vector_normalize(cross(facenormal, dir));
        let mut edgedist = dot(p1, edgenormal);
        edgedist = (f64::from(edgedist) + ON_EPSILON) as f32;
        // all other points must be on front side
        for (k, p) in w.p.iter().enumerate() {
            if k == i {
                continue;
            }
            if dot(*p, edgenormal) > edgedist {
                let msg = if bspc_variant {
                    "winding non-convex".into()
                } else {
                    "CheckWinding: non-convex".into()
                };
                return Some((WE_NONCONVEX, msg));
            }
        }
    }
    None
}

/// bspc's polygon library (code/bspc/l_poly.c).
///
/// Differences from q3map's polylib, which agent code for bspc must use:
///
/// - `MAX_POINTS_ON_WINDING` is 96 (q3map: 64).
/// - `BaseWindingForPlane` uses `BOGUS_RANGE` 65535 for the quad size
///   (q3map: `MAX_WORLD_COORD` 131072) and bspc's float `VectorMA` macro
///   (q3map's mathlib `VectorMA` computes in double).
/// - `WindingPlane` picks the first point whose two following edges are
///   longer than 0.5 (q3map always uses points 0, 1, 2).
/// - `RemoveColinearPoints` errors past 96 points; `CheckWinding` uses
///   `BOGUS_RANGE` 65535 and bspc's `WindingPlane`.
/// - Extra functions: `TryMergeWinding`, `MergeWindings`, `WindingError`,
///   `RemoveEqualPoints`, `AddWindingPoint`, `PointOnWinding`,
///   `FindPlaneSeperatingWindings`, `WindingsNonConvex`.
///   (`AAS_MergeWindings` is commented out in C and not ported.)
/// - bspc has no `AddWindingToConvexHull`.
///
/// Area, center, bounds, copy, reverse, `ChopWinding` and
/// `WindingOnPlaneSide` are identical; use the [`Winding`] methods.
pub mod bspc {
    use super::*;
    use crate::bsp::fp::{cross, dot, vector_normalize};

    /// `MAX_POINTS_ON_WINDING` of code/bspc/l_poly.h.
    pub const MAX_POINTS_ON_WINDING: usize = 96;
    /// `BOGUS_RANGE` of l_poly.c.
    pub const BOGUS_RANGE: i32 = 65535;

    pub const WE_NONE: i32 = 0;
    pub const WE_NOTENOUGHPOINTS: i32 = 1;
    pub const WE_SMALLAREA: i32 = 2;
    pub const WE_POINTBOGUSRANGE: i32 = 3;
    pub const WE_POINTOFFPLANE: i32 = 4;
    pub const WE_DEGENERATEEDGE: i32 = 5;
    pub const WE_NONCONVEX: i32 = 6;

    /// `CONTINUOUS_EPSILON` of l_poly.c's `TryMergeWinding` (the `ME` value).
    const CONTINUOUS_EPSILON: f64 = 0.005;
    /// `MELT_ON_EPSILON`.
    const MELT_ON_EPSILON: f64 = 0.2;
    /// `WCONVEX_EPSILON`.
    const WCONVEX_EPSILON: f64 = 0.2;

    /// `BaseWindingForPlane` (bspc).
    pub fn base_winding_for_plane(normal: Vec3, dist: f32) -> Result<Winding> {
        base_for_plane_impl(
            normal,
            dist,
            BOGUS_RANGE as f32,
            true,
            "BaseWindingForPlane: no axis found",
        )
    }

    /// `WindingPlane` (bspc): uses the first point `i` whose edges to
    /// `i+1` and `i+2` are both longer than 0.5 (the last tried pair if
    /// none is).
    pub fn winding_plane(w: &Winding) -> (Vec3, f32) {
        let n = w.p.len();
        let mut v1 = Vec3::ZERO;
        let mut v2 = Vec3::ZERO;
        for i in 0..n {
            v1 = w.p[(i + 1) % n] - w.p[i];
            v2 = w.p[(i + 2) % n] - w.p[i];
            if vector_length(v1) > 0.5 && vector_length(v2) > 0.5 {
                break;
            }
        }
        let (normal, _) = vector_normalize(cross(v2, v1));
        (normal, dot(w.p[0], normal))
    }

    /// `RemoveColinearPoints` (bspc): errors past 96 points.
    pub fn remove_colinear_points(w: &mut Winding) -> Result<()> {
        remove_colinear_points_impl(w, Some(MAX_POINTS_ON_WINDING))
    }

    /// `ClipWindingEpsilon` (bspc limit of 96 points).
    pub fn clip_winding_epsilon(
        w: &Winding,
        normal: Vec3,
        dist: f32,
        epsilon: f32,
    ) -> Result<(Option<Winding>, Option<Winding>)> {
        clip_impl(w, normal, dist, epsilon, MAX_POINTS_ON_WINDING)
    }

    /// `ChopWindingInPlace` (bspc limit of 96 points).
    pub fn chop_winding_in_place(
        w: Winding,
        normal: Vec3,
        dist: f32,
        epsilon: f32,
    ) -> Result<Option<Winding>> {
        chop_in_place_impl(w, normal, dist, epsilon, MAX_POINTS_ON_WINDING)
    }

    /// `ChopWinding` (bspc limit of 96 points).
    pub fn chop_winding(w: Winding, normal: Vec3, dist: f32) -> Result<Option<Winding>> {
        Ok(clip_winding_epsilon(&w, normal, dist, ON_EPSILON as f32)?.0)
    }

    /// `CheckWinding` (bspc).
    pub fn check_winding(w: &Winding) -> Result<()> {
        match winding_error_impl(w, true) {
            None => Ok(()),
            Some((_, msg)) => {
                // bspc's CheckWinding messages carry the C prefixes
                Err(Error(format!("CheckWinding: {msg}")))
            }
        }
    }

    /// `WindingError`: `WE_NONE` and `""`, or the `WE_*` code and the text
    /// C stores for `WindingErrorString`.
    pub fn winding_error(w: &Winding) -> (i32, String) {
        winding_error_impl(w, true).unwrap_or((WE_NONE, String::new()))
    }

    /// `TryMergeWinding`: merges two windings on the plane `planenormal`
    /// that share an edge, if the result is convex. The inputs are kept.
    pub fn try_merge_winding(f1: &Winding, f2: &Winding, planenormal: Vec3) -> Option<Winding> {
        let (n1, n2) = (f1.p.len(), f2.p.len());
        // find a common edge
        let mut found = None;
        'outer: for i in 0..n1 {
            let p1 = f1.p[i];
            let p2 = f1.p[(i + 1) % n1];
            for j in 0..n2 {
                let p3 = f2.p[j];
                let p4 = f2.p[(j + 1) % n2];
                let mut k = 0;
                while k < 3 {
                    if f64::from((p1[k] - p4[k]).abs()) > 0.1 {
                        break;
                    }
                    if f64::from((p2[k] - p3[k]).abs()) > 0.1 {
                        break;
                    }
                    k += 1;
                }
                if k == 3 {
                    found = Some((i, j));
                    break 'outer;
                }
            }
        }
        let (i, j) = found?;
        let p1 = f1.p[i];
        let p2 = f1.p[(i + 1) % n1];

        // check slope of connected lines
        // if the slopes are colinear, the point can be removed
        let back = f1.p[(i + n1 - 1) % n1];
        let (normal, _) = vector_normalize(cross(planenormal, p1 - back));
        let back = f2.p[(j + 2) % n2];
        let d = dot(back - p1, normal);
        if f64::from(d) > CONTINUOUS_EPSILON {
            return None; // not a convex polygon
        }
        let keep1 = f64::from(d) < -CONTINUOUS_EPSILON;

        let back = f1.p[(i + 2) % n1];
        let (normal, _) = vector_normalize(cross(planenormal, back - p2));
        let back = f2.p[(j + n2 - 1) % n2];
        let d = dot(back - p2, normal);
        if f64::from(d) > CONTINUOUS_EPSILON {
            return None; // not a convex polygon
        }
        let keep2 = f64::from(d) < -CONTINUOUS_EPSILON;

        // build the new polygon
        let mut newf = Winding::with_capacity(n1 + n2);
        let mut k = (i + 1) % n1;
        while k != i {
            if !(k == (i + 1) % n1 && !keep2) {
                newf.p.push(f1.p[k]);
            }
            k = (k + 1) % n1;
        }
        let mut l = (j + 1) % n2;
        while l != j {
            if !(l == (j + 1) % n2 && !keep1) {
                newf.p.push(f2.p[l]);
            }
            l = (l + 1) % n2;
        }
        Some(newf)
    }

    /// `MergeWindings`: the convex hull-like merge of `w2`'s points into
    /// `w1`. Like C, `w1` itself is modified first by
    /// `RemoveEqualPoints(w1, 0.2)`.
    pub fn merge_windings(w1: &mut Winding, w2: &Winding, planenormal: Vec3) -> Result<Winding> {
        remove_equal_points(w1, 0.2)?;
        let cap = w1.p.len() + w2.p.len() + MAX_POINTS_ON_WINDING + 4;
        let mut newp = vec![Vec3::ZERO; cap];
        let mut sides = vec![SIDE_FRONT; cap];
        let mut numpoints = w1.p.len();
        newp[..numpoints].copy_from_slice(&w1.p);
        for &v in &w2.p {
            let mut j: isize = 0;
            while (j as usize) < numpoints {
                let ju = j as usize;
                let edgevec = newp[(ju + 1) % numpoints] - newp[ju % numpoints];
                let (sepnormal, _) = vector_normalize(cross(edgevec, planenormal));
                if vector_length(sepnormal) < 0.9 {
                    // remove the point from the new winding
                    for n in ju..numpoints - 1 {
                        newp[n] = newp[n + 1];
                        sides[n] = sides[n + 1];
                    }
                    numpoints -= 1;
                    crate::printf!(
                        "MergeWindings: degenerate edge on winding {:.6} {:.6} {:.6}\n",
                        sepnormal[0],
                        sepnormal[1],
                        sepnormal[2]
                    );
                    // C: j--; continue; (the loop's j++ revisits index j)
                    continue;
                }
                let dist = dot(newp[ju % numpoints], sepnormal);
                sides[ju] = if f64::from(dot(v, sepnormal) - dist) < -0.1 {
                    SIDE_BACK
                } else {
                    SIDE_FRONT
                };
                j += 1;
            }
            // remove all unnecesary points
            let mut j = 0;
            while j < numpoints {
                if sides[j] == SIDE_BACK && sides[(j + 1) % numpoints] == SIDE_BACK {
                    for n in (j + 1) % numpoints..numpoints - 1 {
                        newp[n] = newp[n + 1];
                        sides[n] = sides[n + 1];
                    }
                    numpoints -= 1;
                } else {
                    j += 1;
                }
            }
            let mut found = false;
            for j in 0..numpoints {
                if sides[j] == SIDE_FRONT && sides[(j + 1) % numpoints] == SIDE_BACK {
                    if found {
                        crate::printf!("Warning: MergeWindings: front to back found twice\n");
                    }
                    found = true;
                }
            }
            if let Some(j) = (0..numpoints)
                .find(|&j| sides[j] == SIDE_FRONT && sides[(j + 1) % numpoints] == SIDE_BACK)
            {
                let insertafter = (j + 1) % numpoints;
                if numpoints + 1 >= cap {
                    return Err(Error::new("MergeWindings: too many points"));
                }
                // insert the new point after j+1
                let mut n = numpoints - 1;
                while n > insertafter {
                    newp[n + 1] = newp[n];
                    n -= 1;
                }
                numpoints += 1;
                newp[(insertafter + 1) % numpoints] = v;
            }
        }
        let mut neww = Winding {
            p: newp[..numpoints].to_vec(),
        };
        remove_colinear_points(&mut neww)?;
        Ok(neww)
    }

    /// `RemoveEqualPoints`: drops points within `epsilon` of the previously
    /// kept one.
    pub fn remove_equal_points(w: &mut Winding, epsilon: f32) -> Result<()> {
        if w.p.is_empty() {
            return Ok(());
        }
        let mut p = vec![w.p[0]];
        for &q in &w.p[1..] {
            let v = q - p[p.len() - 1];
            if vector_length(v) > f64::from(epsilon) {
                if p.len() >= MAX_POINTS_ON_WINDING {
                    return Err(Error::new("RemoveColinearPoints: MAX_POINTS_ON_WINDING"));
                }
                p.push(q);
            }
        }
        if p.len() != w.p.len() {
            w.p = p;
        }
        Ok(())
    }

    /// `AddWindingPoint`: a copy of `w` with `point` inserted at index
    /// `spot` (0..=numpoints).
    pub fn add_winding_point(w: &Winding, point: Vec3, spot: usize) -> Result<Winding> {
        if spot > w.p.len() {
            return Err(Error::new("AddWindingPoint: num > w->numpoints"));
        }
        let mut p = w.p.clone();
        p.insert(spot, point);
        Ok(Winding { p })
    }

    /// `PointOnWinding`: `Some(spot)` if `point` lies on an edge of `w`
    /// (strictly between its end points), where `spot` is the insertion
    /// index for [`add_winding_point`]; `None` otherwise.
    pub fn point_on_winding(w: &Winding, normal: Vec3, dist: f32, point: Vec3) -> Option<usize> {
        // the point must be on the winding plane
        let d = f64::from(dot(point, normal) - dist);
        if !(-MELT_ON_EPSILON..=MELT_ON_EPSILON).contains(&d) {
            return None;
        }
        let n = w.p.len();
        for i in 0..n {
            let j = (i + 1) % n;
            // get a plane orthogonal to the winding plane through the edge
            let edgevec = w.p[j] - w.p[i];
            let (edgenormal, _) = vector_normalize(cross(normal, edgevec));
            let edgedist = dot(edgenormal, w.p[i]);
            // point must be not too far from the plane
            let d = f64::from(dot(point, edgenormal) - edgedist);
            if d < -MELT_ON_EPSILON || d > MELT_ON_EPSILON {
                continue;
            }
            let (v1, l1) = vector_normalize(point - w.p[i]);
            let (v2, l2) = vector_normalize(point - w.p[j]);
            // within 0.5 units of a winding point counts as that point
            if f64::from(l1) < 0.5 {
                return None;
            }
            if f64::from(l2) < 0.5 {
                return None;
            }
            // point must be between the two winding points
            if f64::from(dot(v1, v2)) < -0.99 {
                return Some(i + 1);
            }
        }
        None
    }

    /// `FindPlaneSeperatingWindings`: a plane containing `dir` and an edge
    /// shared by both windings that has them on opposite sides; returns
    /// `(normal, dist)`.
    pub fn find_plane_seperating_windings(
        w1: &Winding,
        w2: &Winding,
        dir: Vec3,
    ) -> Option<(Vec3, f32)> {
        let (c1, c2) = (w1.p.len(), w2.p.len());
        for i in 0..c1 {
            let i2 = (i + 1) % c1;
            let v1 = w1.p[i2] - w1.p[i];
            if vector_length(v1) < 0.1 {
                continue;
            }
            let (normal1, _) = vector_normalize(cross(v1, dir));
            let dist1 = dot(normal1, w1.p[i]);
            for j in 0..c2 {
                let j2 = (j + 1) % c2;
                let v2 = w2.p[j2] - w2.p[j];
                if vector_length(v2) < 0.1 {
                    continue;
                }
                let (mut normal2, _) = vector_normalize(cross(v2, dir));
                let mut dist2 = dot(normal2, w2.p[j]);
                let mut diff = dist1 - dist2;
                if f64::from(diff) < -0.1 || f64::from(diff) > 0.1 {
                    dist2 = -dist2;
                    normal2 = -normal2;
                    diff = dist1 - dist2;
                    if f64::from(diff) < -0.1 || f64::from(diff) > 0.1 {
                        continue;
                    }
                }
                // check if the normal vectors are equal
                if (0..3).any(|n| {
                    let d = f64::from(normal1[n] - normal2[n]);
                    d < -0.0001 || d > 0.0001
                }) {
                    continue;
                }
                let count = |w: &Winding| {
                    let mut s = [0; 3];
                    for p in &w.p {
                        let d = f64::from(dot(*p, normal1) - dist1);
                        if d > 0.1 {
                            s[0] += 1;
                        } else if d < -0.1 {
                            s[1] += 1;
                        } else {
                            s[2] += 1;
                        }
                    }
                    s
                };
                let sides1 = count(w1);
                let sides2 = count(w2);
                // a winding with points at both sides is non-convex
                if sides1[0] != 0 && sides1[1] != 0 {
                    continue;
                }
                if sides2[0] != 0 && sides2[1] != 0 {
                    continue;
                }
                // don't use one of the winding planes as the seperating plane
                if (sides1[0] == 0 && sides1[1] == 0) || (sides2[0] == 0 && sides2[1] == 0) {
                    continue;
                }
                // the windings must be at different sides of the seperating plane
                if (sides1[0] == 0 && sides2[1] == 0) || (sides1[1] == 0 && sides2[0] == 0) {
                    return Some((normal1, dist1));
                }
            }
        }
        None
    }

    /// `WindingsNonConvex`: true if a point of either winding is more than
    /// 0.2 in front of the other's plane. `false` if either is missing.
    pub fn windings_non_convex(
        w1: Option<&Winding>,
        w2: Option<&Winding>,
        normal1: Vec3,
        normal2: Vec3,
        dist1: f32,
        dist2: f32,
    ) -> bool {
        let (Some(w1), Some(w2)) = (w1, w2) else {
            return false;
        };
        w1.p.iter()
            .any(|p| f64::from(dot(normal2, *p) - dist2) > WCONVEX_EPSILON)
            || w2
                .p
                .iter()
                .any(|p| f64::from(dot(normal1, *p) - dist1) > WCONVEX_EPSILON)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3([x, y, z])
    }

    fn square() -> Winding {
        // 64x64 square on z = 0, facing +z (clockwise seen from above)
        Winding::new(vec![
            v(0.0, 0.0, 0.0),
            v(0.0, 64.0, 0.0),
            v(64.0, 64.0, 0.0),
            v(64.0, 0.0, 0.0),
        ])
    }

    #[test]
    fn base_winding() {
        let w = Winding::base_for_plane(v(0.0, 0.0, 1.0), 16.0).unwrap();
        let m = MAX_WORLD_COORD as f32;
        assert_eq!(
            w.p,
            vec![
                v(m, m, 16.0),
                v(m, -m, 16.0),
                v(-m, -m, 16.0),
                v(-m, m, 16.0)
            ]
        );
        let (n, d) = w.plane();
        assert_eq!((n, d), (v(0.0, 0.0, 1.0), 16.0));
        assert_eq!(w.on_plane_side(v(0.0, 0.0, 1.0), 16.0), SIDE_ON);
        w.check().unwrap();
        let b = bspc::base_winding_for_plane(v(1.0, 0.0, 0.0), -8.0).unwrap();
        assert_eq!(b.p[0], v(-8.0, -65535.0, 65535.0));
        assert_eq!(bspc::winding_plane(&b), (v(1.0, 0.0, 0.0), -8.0));
    }

    #[test]
    fn plane_area_center() {
        let w = square();
        assert_eq!(w.plane(), (v(0.0, 0.0, 1.0), 0.0));
        assert_eq!(w.area(), 4096.0);
        assert_eq!(w.center(), v(32.0, 32.0, 0.0));
        assert_eq!(w.bounds(), (v(0.0, 0.0, 0.0), v(64.0, 64.0, 0.0)));
        assert_eq!(w.reverse().p[0], v(64.0, 0.0, 0.0));
        w.check().unwrap();
        assert!(w.reverse().check().is_ok());
    }

    #[test]
    fn clip_split() {
        let w = square();
        // x = 16 plane, front is x > 16
        let (f, b) = w.clip_epsilon(v(1.0, 0.0, 0.0), 16.0, 0.1).unwrap();
        let f = f.unwrap();
        let b = b.unwrap();
        assert_eq!(
            f.p,
            vec![
                v(16.0, 64.0, 0.0),
                v(64.0, 64.0, 0.0),
                v(64.0, 0.0, 0.0),
                v(16.0, 0.0, 0.0)
            ]
        );
        assert_eq!(
            b.p,
            vec![
                v(0.0, 0.0, 0.0),
                v(0.0, 64.0, 0.0),
                v(16.0, 64.0, 0.0),
                v(16.0, 0.0, 0.0)
            ]
        );
        assert_eq!(f.area() + b.area(), 4096.0);

        // non-axial: diagonal through two corners keeps them as on-points
        let n = crate::mathlib::vector_normalize(v(1.0, -1.0, 0.0)).0;
        let (f, b) = w.clip_epsilon(n, 0.0, 0.1).unwrap();
        assert_eq!(
            f.unwrap().p,
            vec![v(0.0, 0.0, 0.0), v(64.0, 64.0, 0.0), v(64.0, 0.0, 0.0)]
        );
        assert_eq!(
            b.unwrap().p,
            vec![v(0.0, 0.0, 0.0), v(0.0, 64.0, 0.0), v(64.0, 64.0, 0.0)]
        );

        // entirely on one side
        let (f, b) = w.clip_epsilon(v(1.0, 0.0, 0.0), -10.0, 0.1).unwrap();
        assert_eq!((f.unwrap(), b), (square(), None));
        let (f, b) = w.clip_epsilon(v(1.0, 0.0, 0.0), 100.0, 0.1).unwrap();
        assert_eq!((f, b.unwrap()), (None, square()));
        // on the plane: no front and no back points -> back copy (counts[0] == 0)
        let (f, b) = w.clip_epsilon(v(0.0, 0.0, 1.0), 0.0, 0.1).unwrap();
        assert!(f.is_none() && b.is_some());
        // within epsilon of the plane counts as on
        let (f, b) = w.clip_epsilon(v(1.0, 0.0, 0.0), 64.05, 0.1).unwrap();
        assert!(f.is_none() && b.is_some());
    }

    #[test]
    fn chop() {
        let w = square();
        let c = w
            .clone()
            .chop_in_place(v(0.0, -1.0, 0.0), -48.0, 0.1)
            .unwrap()
            .unwrap();
        // front of y < 48
        assert_eq!(
            c.p,
            vec![
                v(0.0, 0.0, 0.0),
                v(0.0, 48.0, 0.0),
                v(64.0, 48.0, 0.0),
                v(64.0, 0.0, 0.0)
            ]
        );
        assert_eq!(
            w.clone()
                .chop_in_place(v(0.0, 1.0, 0.0), 100.0, 0.1)
                .unwrap(),
            None
        );
        assert_eq!(
            w.clone()
                .chop_in_place(v(0.0, 1.0, 0.0), -1.0, 0.1)
                .unwrap(),
            Some(square())
        );
        let c = w.clone().chop(v(1.0, 0.0, 0.0), 32.0).unwrap().unwrap();
        assert_eq!(c.area(), 2048.0);
        // base winding chopped by the six planes of a box gives the box face
        let mut bw = Some(Winding::base_for_plane(v(0.0, 0.0, 1.0), 64.0).unwrap());
        for (n, d) in [
            (v(1.0, 0.0, 0.0), 128.0),
            (v(-1.0, 0.0, 0.0), 0.0),
            (v(0.0, 1.0, 0.0), 32.0),
            (v(0.0, -1.0, 0.0), 0.0),
        ] {
            // keep the back side of each bounding plane
            bw = bw.unwrap().chop_in_place(-n, -d, 0.1).unwrap();
        }
        let bw = bw.unwrap();
        assert_eq!(bw.bounds(), (v(0.0, 0.0, 64.0), v(128.0, 32.0, 64.0)));
        assert_eq!(bw.area(), 4096.0);
    }

    #[test]
    fn checks_and_sides() {
        let w = square();
        assert_eq!(w.on_plane_side(v(1.0, 0.0, 0.0), 32.0), SIDE_CROSS);
        assert_eq!(w.on_plane_side(v(1.0, 0.0, 0.0), -1.0), SIDE_FRONT);
        assert_eq!(w.on_plane_side(v(0.0, 0.0, 1.0), 0.09), SIDE_ON);
        assert_eq!(w.on_plane_side(v(1.0, 0.0, 0.0), 64.09), SIDE_BACK);
        assert_eq!(w.on_plane_side(v(1.0, 0.0, 0.0), 65.0), SIDE_BACK);
        let mut bad = square();
        bad.p.swap(1, 2);
        assert!(bad.check().is_err());
        assert_eq!(bspc::winding_error(&bad).0, bspc::WE_NONCONVEX);
        assert_eq!(
            bspc::winding_error(&Winding::new(vec![v(0.0, 0.0, 0.0)])).0,
            bspc::WE_NOTENOUGHPOINTS
        );
        assert_eq!(
            bspc::winding_error(&square()),
            (bspc::WE_NONE, String::new())
        );
    }

    #[test]
    fn colinear_and_hull() {
        let mut w = Winding::new(vec![
            v(0.0, 0.0, 0.0),
            v(0.0, 32.0, 0.0),
            v(0.0, 64.0, 0.0),
            v(64.0, 64.0, 0.0),
            v(64.0, 0.0, 0.0),
        ]);
        w.remove_colinear_points();
        assert_eq!(w, square());

        let mut hull = None;
        let n = v(0.0, 0.0, 1.0);
        add_winding_to_convex_hull(&square(), &mut hull, n);
        assert_eq!(hull.as_ref().unwrap(), &square());
        let other = Winding::new(vec![
            v(64.0, 0.0, 0.0),
            v(64.0, 64.0, 0.0),
            v(128.0, 64.0, 0.0),
            v(128.0, 0.0, 0.0),
        ]);
        add_winding_to_convex_hull(&other, &mut hull, n);
        let h = hull.unwrap();
        assert_eq!(h.bounds(), (v(0.0, 0.0, 0.0), v(128.0, 64.0, 0.0)));
        assert_eq!(h.area(), 8192.0);
    }

    #[test]
    fn bspc_merge() {
        let n = v(0.0, 0.0, 1.0);
        let a = square();
        let b = Winding::new(vec![
            v(64.0, 0.0, 0.0),
            v(64.0, 64.0, 0.0),
            v(128.0, 64.0, 0.0),
            v(128.0, 0.0, 0.0),
        ]);
        let m = bspc::try_merge_winding(&a, &b, n).unwrap();
        // the shared edge's end points are colinear and dropped
        assert_eq!(
            m.p,
            vec![
                v(0.0, 0.0, 0.0),
                v(0.0, 64.0, 0.0),
                v(128.0, 64.0, 0.0),
                v(128.0, 0.0, 0.0)
            ]
        );
        assert_eq!(m.area(), 8192.0);
        // no common edge
        let far = Winding::new(vec![
            v(200.0, 0.0, 0.0),
            v(200.0, 64.0, 0.0),
            v(264.0, 64.0, 0.0),
            v(264.0, 0.0, 0.0),
        ]);
        assert!(bspc::try_merge_winding(&a, &far, n).is_none());

        let mut a2 = square();
        let mm = bspc::merge_windings(&mut a2, &b, n).unwrap();
        assert_eq!(mm.area(), 8192.0);

        // point on an edge
        assert_eq!(
            bspc::point_on_winding(&a, n, 0.0, v(0.0, 32.0, 0.0)),
            Some(1)
        );
        assert_eq!(bspc::point_on_winding(&a, n, 0.0, v(0.0, 0.2, 0.0)), None);
        let w = bspc::add_winding_point(&a, v(0.0, 32.0, 0.0), 1).unwrap();
        assert_eq!(w.p[1], v(0.0, 32.0, 0.0));

        let (sn, sd) = bspc::find_plane_seperating_windings(&a, &b, n).unwrap();
        assert_eq!(sd.abs(), 64.0);
        assert_eq!(sn[0].abs(), 1.0);
        assert!(!bspc::windings_non_convex(
            Some(&a),
            Some(&b),
            n,
            n,
            0.0,
            0.0
        ));
    }
}
