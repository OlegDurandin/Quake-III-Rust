//! The common/polylib.c functions the BSP stage uses, rounding like the
//! reference binary (see [`super::fp`]). They operate on the shared
//! [`Winding`] type.

use super::fp::{cross, dot, fmadd, vector_length, vector_ma, vector_normalize};
use crate::cmdlib::{Error, Result};
use crate::mathlib::{SIDE_BACK, SIDE_CROSS, SIDE_FRONT, SIDE_ON, Vec3};
use crate::polylib::{MAX_POINTS_ON_WINDING, MAX_WORLD_COORD, ON_EPSILON, WORLD_SIZE, Winding};

/// `BOGUS_RANGE` of polylib.c.
const BOGUS_RANGE: i32 = WORLD_SIZE;

/// `BaseWindingForPlane`.
pub fn base_winding_for_plane(normal: Vec3, dist: f32) -> Result<Winding> {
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
        return Err(Error::new("BaseWindingForPlane: no axis found"));
    }
    let mut vup = Vec3::ZERO;
    match x {
        0 | 1 => vup[2] = 1.0,
        _ => vup[0] = 1.0,
    }
    let v = dot(vup, normal);
    let vup = vector_ma(vup, f64::from(-v), normal);
    let (vup, _) = vector_normalize(vup);
    let org = Vec3([dist * normal[0], dist * normal[1], dist * normal[2]]);
    let vright = cross(vup, normal);
    let s = MAX_WORLD_COORD as f32;
    let vup = Vec3([s * vup[0], s * vup[1], s * vup[2]]);
    let vright = Vec3([s * vright[0], s * vright[1], s * vright[2]]);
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

/// Side classification of `ClipWindingEpsilon` / `ChopWindingInPlace`
/// (`dists`/`sides` get the wrap-around entry).
fn classify(w: &Winding, normal: Vec3, dist: f32, epsilon: f32) -> (Vec<f32>, Vec<i32>, [usize; 3]) {
    let n = w.p.len();
    let mut dists = Vec::with_capacity(n + 1);
    let mut sides = Vec::with_capacity(n + 1);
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
    dists.push(dists.first().copied().unwrap_or(0.0));
    sides.push(sides.first().copied().unwrap_or(SIDE_ON));
    (dists, sides, counts)
}

/// The split point of polylib.c: `p1 + dot*(p2-p1)` (fused), with the
/// axial shortcut.
#[inline]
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
            fmadd(t, p2[j] - p1[j], p1[j])
        };
    }
    mid
}

/// `ClipWindingEpsilon`: `(front, back)`. With no point in front, `back`
/// is a copy; otherwise with no point behind, `front` is a copy.
pub fn clip_winding_epsilon(
    w: &Winding,
    normal: Vec3,
    dist: f32,
    epsilon: f32,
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
    if f.p.len() > MAX_POINTS_ON_WINDING || b.p.len() > MAX_POINTS_ON_WINDING {
        return Err(Error::new("ClipWinding: MAX_POINTS_ON_WINDING"));
    }
    Ok((Some(f), Some(b)))
}

/// `ChopWindingInPlace`: the front part, `None` if nothing is in front.
pub fn chop_winding_in_place(w: Winding, normal: Vec3, dist: f32, epsilon: f32) -> Result<Option<Winding>> {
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
        f.p.push(split_point(p1, w.p[(i + 1) % n], dists[i], dists[i + 1], normal, dist));
    }
    if f.p.len() > maxpts {
        return Err(Error::new("ClipWinding: points exceeded estimate"));
    }
    if f.p.len() > MAX_POINTS_ON_WINDING {
        return Err(Error::new("ClipWinding: MAX_POINTS_ON_WINDING"));
    }
    Ok(Some(f))
}

/// `ChopWindingInPlace` on an optional winding (C passes `&w` and leaves a
/// NULL winding alone in its loops, which test `w` first).
pub fn chop_opt(w: Option<Winding>, normal: Vec3, dist: f32, epsilon: f32) -> Result<Option<Winding>> {
    match w {
        Some(w) => chop_winding_in_place(w, normal, dist, epsilon),
        None => Ok(None),
    }
}

/// `WindingOnPlaneSide` with `ON_EPSILON`.
pub fn winding_on_plane_side(w: &Winding, normal: Vec3, dist: f32) -> i32 {
    let mut front = false;
    let mut back = false;
    for p in &w.p {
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

/// `WindingArea`.
pub fn winding_area(w: &Winding) -> f32 {
    let mut total = 0.0f32;
    for i in 2..w.p.len() {
        let d1 = w.p[i - 1] - w.p[0];
        let d2 = w.p[i] - w.p[0];
        let c = cross(d1, d2);
        // total += 0.5 * VectorLength(cross): exact halving, so fusing
        // cannot change it
        total = (f64::from(total) + 0.5 * vector_length(c)) as f32;
    }
    total
}

/// `WindingPlane`: `(normal, dist)`.
pub fn winding_plane(w: &Winding) -> (Vec3, f32) {
    let v1 = w.p[1] - w.p[0];
    let v2 = w.p[2] - w.p[0];
    let (normal, _) = vector_normalize(cross(v2, v1));
    (normal, dot(w.p[0], normal))
}

/// `WindingCenter`.
pub fn winding_center(w: &Winding) -> Vec3 {
    w.center()
}

/// `AddWindingToConvexHull`: both `w` and the hull are on the plane with
/// `normal`.
pub fn add_winding_to_convex_hull(w: &Winding, hull: &mut Option<Winding>, normal: Vec3) {
    let Some(h) = hull.as_ref() else {
        *hull = Some(w.clone());
        return;
    };
    let mut hull_points: Vec<Vec3> = h.p.clone();
    let mut hull_dirs: Vec<Vec3> = Vec::new();
    let mut hull_side: Vec<bool> = Vec::new();
    let mut new_points: Vec<Vec3> = Vec::new();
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
        new_points.clear();
        new_points.push(p);
        // copy over all points that aren't double fronts
        let j = (j + 1) % n;
        for k in 0..n {
            if hull_side[(j + k) % n] && hull_side[(j + k + 1) % n] {
                continue;
            }
            new_points.push(hull_points[(j + k + 1) % n]);
        }
        std::mem::swap(&mut hull_points, &mut new_points);
    }
    *hull = Some(Winding { p: hull_points });
}
