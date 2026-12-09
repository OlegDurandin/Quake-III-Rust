//! bspc/map.c plane interning. Opposite orientations have adjacent indices.
use crate::{
    Error, Result, Vec3,
    mathlib::{q_rint, vector_length},
};
use q3_botlib::aasfile::AasPlane;
pub(super) struct Planes {
    pub data: Vec<AasPlane>,
    bins: Vec<Vec<usize>>,
}
impl Default for Planes {
    fn default() -> Self {
        Self {
            data: vec![],
            bins: vec![vec![]; 1024],
        }
    }
}
/// `SnapVector`.
pub(super) fn snap_vector(n: &mut Vec3) {
    for k in 0..3 {
        for sign in [1., -1.] {
            if f64::from((n[k] - sign).abs()) < 0.0001 {
                *n = Vec3::ZERO;
                n[k] = sign;
                return;
            }
        }
    }
}
/// `SnapPlane`.
fn snap_plane(n: &mut Vec3, d: &mut f32) {
    snap_vector(n);
    let r = q_rint(*d);
    if f64::from((*d - r).abs()) < 0.02 {
        *d = r
    }
}
/// `PlaneTypeForNormal`.
pub(super) fn plane_type(n: Vec3) -> i32 {
    for i in 0..3 {
        if n[i].abs() == 1. {
            return i as i32;
        }
    }
    let [a, b, c] = n.0.map(f32::abs);
    if a >= b && a >= c {
        3
    } else if b >= a && b >= c {
        4
    } else {
        5
    }
}
/// `PlaneEqual`.
pub(super) fn plane_equal(p: AasPlane, n: Vec3, d: f32) -> bool {
    (0..3).all(|i| f64::from((n[i] - p.normal[i]).abs()) < 0.0001)
        && f64::from((d - p.dist).abs()) < 0.02
}
impl Planes {
    /// `AddPlaneToHash`.
    fn add(&mut self, p: AasPlane) {
        let hash = (p.dist.abs() as usize / 8) & 1023;
        self.bins[hash].push(self.data.len());
        self.data.push(p);
    }
    /// `CreateNewFloatPlane`.
    fn create(&mut self, n: Vec3, d: f32) -> Result<usize> {
        if vector_length(n) < 0.5 || !d.is_finite() || n.0.iter().any(|v| !v.is_finite()) {
            return Err(Error("FloatPlane: bad plane".into()));
        }
        let kind = plane_type(n);
        let p = AasPlane {
            normal: n,
            dist: d,
            kind,
        };
        let inv = AasPlane {
            normal: Vec3::ZERO - n,
            dist: -d,
            kind,
        };
        let i = self.data.len();
        if kind < 3 && n.0.iter().any(|&v| v < 0.) {
            self.add(inv);
            self.add(p);
            Ok(i + 1)
        } else {
            self.add(p);
            self.add(inv);
            Ok(i)
        }
    }
    /// `FindFloatPlane`.
    pub fn find(&mut self, mut n: Vec3, mut d: f32) -> Result<usize> {
        snap_plane(&mut n, &mut d);
        let hash = (d.abs() as usize / 8) & 1023;
        for offset in [1023, 0, 1] {
            for &i in self.bins[(hash + offset) & 1023].iter().rev() {
                if plane_equal(self.data[i], n, d) {
                    return Ok(i);
                }
            }
        }
        self.create(n, d)
    }
}
