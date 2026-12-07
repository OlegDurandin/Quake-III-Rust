//! Convex polygon windings, used to validate patch facets.
//!
//! Port of the parts of `code/qcommon/cm_polylib.c` that collision needs.

use q3_shared::math::Vec3;

use crate::error::Q3Result;

pub const MAX_POINTS_ON_WINDING: usize = 64;
pub const MAX_MAP_BOUNDS: f32 = 65535.0;

const SIDE_FRONT: usize = 0;
const SIDE_BACK: usize = 1;
const SIDE_ON: usize = 2;

/// `winding_t`: a convex polygon.
#[derive(Debug, Clone, PartialEq)]
pub struct Winding {
    pub p: Vec<Vec3>,
}

impl Winding {
    /// `BaseWindingForPlane`: a huge square on the plane.
    pub fn base_for_plane(normal: Vec3, dist: f32) -> Q3Result<Winding> {
        // find the major axis
        let mut max = -MAX_MAP_BOUNDS;
        let mut x = None;
        for i in 0..3 {
            let v = normal[i].abs();
            if v > max {
                x = Some(i);
                max = v;
            }
        }
        let Some(x) = x else {
            crate::drop_error!("BaseWindingForPlane: no axis found");
        };

        let mut vup = Vec3::ZERO;
        match x {
            0 | 1 => vup[2] = 1.0,
            _ => vup[0] = 1.0,
        }
        let v = vup.dot(normal);
        vup = vup.ma(-v, normal);
        let (vup, _) = vup.normalized();
        let org = normal * dist;
        let vright = vup.cross(normal);
        let vup = vup * MAX_MAP_BOUNDS;
        let vright = vright * MAX_MAP_BOUNDS;

        // project a really big axis aligned box onto the plane
        Ok(Winding {
            p: vec![org - vright + vup, org + vright + vup, org + vright - vup, org - vright - vup],
        })
    }

    /// `WindingBounds`.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut mins = Vec3::splat(MAX_MAP_BOUNDS);
        let mut maxs = Vec3::splat(-MAX_MAP_BOUNDS);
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

    /// `ChopWindingInPlace`: keeps the part in front of the plane. Returns
    /// `None` when the winding is clipped away completely.
    pub fn chop(self, normal: Vec3, dist: f32, epsilon: f32) -> Q3Result<Option<Winding>> {
        let n = self.p.len();
        if n > MAX_POINTS_ON_WINDING {
            crate::drop_error!("ClipWinding: MAX_POINTS_ON_WINDING");
        }
        let mut dists = [0.0; MAX_POINTS_ON_WINDING + 1];
        let mut sides = [0; MAX_POINTS_ON_WINDING + 1];
        let mut counts = [0; 3];

        // determine sides for each point
        for (i, p) in self.p.iter().enumerate() {
            let dot = p.dot(normal) - dist;
            dists[i] = dot;
            let side = if dot > epsilon {
                SIDE_FRONT
            } else if dot < -epsilon {
                SIDE_BACK
            } else {
                SIDE_ON
            };
            sides[i] = side;
            counts[side] += 1;
        }
        sides[n] = sides[0];
        dists[n] = dists[0];

        if counts[SIDE_FRONT] == 0 {
            return Ok(None);
        }
        if counts[SIDE_BACK] == 0 {
            return Ok(Some(self)); // stays the same
        }

        // can't use counts[0]+2 because of fp grouping errors
        let maxpts = n + 4;
        let mut f = Vec::with_capacity(maxpts);
        for i in 0..n {
            let p1 = self.p[i];
            if sides[i] == SIDE_ON {
                f.push(p1);
                continue;
            }
            if sides[i] == SIDE_FRONT {
                f.push(p1);
            }
            if sides[i + 1] == SIDE_ON || sides[i + 1] == sides[i] {
                continue;
            }

            // generate a split point
            let p2 = self.p[(i + 1) % n];
            let dot = dists[i] / (dists[i] - dists[i + 1]);
            let mut mid = Vec3::ZERO;
            for j in 0..3 {
                // avoid round off error when possible
                mid[j] = if normal[j] == 1.0 {
                    dist
                } else if normal[j] == -1.0 {
                    -dist
                } else {
                    p1[j] + dot * (p2[j] - p1[j])
                };
            }
            f.push(mid);
        }

        if f.len() > maxpts {
            crate::drop_error!("ClipWinding: points exceeded estimate");
        }
        if f.len() > MAX_POINTS_ON_WINDING {
            crate::drop_error!("ClipWinding: MAX_POINTS_ON_WINDING");
        }
        Ok(Some(Winding { p: f }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chop_square() {
        let w = Winding::base_for_plane(Vec3::new(0.0, 0.0, 1.0), 10.0).unwrap();
        assert_eq!(w.p.len(), 4);
        assert!(w.p.iter().all(|p| p[2] == 10.0));
        // keep x >= 5
        let w = w.chop(Vec3::new(1.0, 0.0, 0.0), 5.0, 0.1).unwrap().unwrap();
        let (mins, maxs) = w.bounds();
        assert_eq!(mins[0], 5.0);
        assert_eq!(maxs[0], MAX_MAP_BOUNDS);
        // keep x <= 7
        let w = w.chop(Vec3::new(-1.0, 0.0, 0.0), -7.0, 0.1).unwrap().unwrap();
        let (mins, maxs) = w.bounds();
        assert_eq!((mins[0], maxs[0]), (5.0, 7.0));
        // clip everything away
        assert!(w.chop(Vec3::new(1.0, 0.0, 0.0), 100.0, 0.1).unwrap().is_none());
    }
}
