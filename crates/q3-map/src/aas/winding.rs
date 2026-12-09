//! The BSPC winding operations whose arithmetic contracts on arm64.
pub(super) use crate::polylib::bspc::{
    BOGUS_RANGE, MAX_POINTS_ON_WINDING, WE_NOTENOUGHPOINTS, WE_POINTBOGUSRANGE, WE_SMALLAREA,
    add_winding_point, find_plane_seperating_windings, merge_windings, point_on_winding,
    remove_colinear_points, try_merge_winding, winding_error,
};
use crate::{
    Error, Result, Vec3,
    bsp::fp::{cross, dot, fmadd, vector_normalize},
    mathlib::{SIDE_BACK, SIDE_FRONT, SIDE_ON},
    polylib::Winding,
};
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
    let vup = Vec3(std::array::from_fn(|i| (-v).mul_add(normal[i], vup[i])));
    let (vup, _) = vector_normalize(vup);
    let org = Vec3([dist * normal[0], dist * normal[1], dist * normal[2]]);
    let vright = cross(vup, normal);
    let s = BOGUS_RANGE as f32;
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
fn classify(
    w: &Winding,
    normal: Vec3,
    dist: f32,
    epsilon: f32,
) -> (Vec<f32>, Vec<i32>, [usize; 3]) {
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
pub fn chop_winding_in_place(
    w: Winding,
    normal: Vec3,
    dist: f32,
    epsilon: f32,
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
    if f.p.len() > MAX_POINTS_ON_WINDING {
        return Err(Error::new("ClipWinding: MAX_POINTS_ON_WINDING"));
    }
    Ok(Some(f))
}

/// `WindingArea`. In particular a near-collinear clipped surface can
/// yield a small nonzero area. Q3_FaceOnWinding tests that exact value.
pub(super) fn winding_area(w: &Winding) -> f32 {
    let mut total = 0f32;
    for i in 2..w.p.len() {
        let n = cross(w.p[i - 1] - w.p[0], w.p[i] - w.p[0]);
        total = (f64::from(total) + 0.5 * crate::mathlib::vector_length(n)) as f32;
    }
    total
}
