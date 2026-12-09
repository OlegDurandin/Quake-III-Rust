//! Floating point as the reference C q3map computes it.
//!
//! The reference binaries (maps/tools/build-tools.sh) are built with
//! `clang -O2` for arm64, whose default `-ffp-contract=on` makes the front
//! end fuse a multiply into the add or subtract that consumes it *within one
//! source expression* (`llvm.fmuladd`, one rounding). Which multiply is
//! fused follows clang's `tryEmitFMulAdd`: the left operand of `+`/`-` when
//! it is a multiply, else the right one. So
//!
//! - `DotProduct(a,b)` = `a0*b0 + a1*b1 + a2*b2` is
//!   `fma(a2, b2, fma(a0, b0, a1*b1))`,
//! - `CrossProduct`'s `a1*b2 - a2*b1` is `fma(a1, b2, -(a2*b1))`,
//! - `p1 + t*(p2-p1)` is `fma(t, p2-p1, p1)`, `x -= a*b` is `fma(-a, b, x)`,
//!
//! while a product that is stored first, or converted to `double` before the
//! add (`float*float + 0.5`), is not fused. The BSP stage writes every such
//! expression through [`fmadd`] so that, with [`CONTRACT`] set, it rounds
//! exactly like the reference binary; with [`CONTRACT`] cleared it rounds
//! like a C build with `-ffp-contract=off` (useful to tell rounding
//! differences from logic differences).
//!
//! The shared [`crate::polylib`] and [`crate::mathlib`] are plain IEEE
//! (no fusion), so the BSP stage uses its own copies of the few functions
//! whose rounding feeds its output (see [`super::winding`]).

use crate::mathlib::Vec3;

/// Fuse multiply-adds the way clang `-ffp-contract=on` does for the C tools.
pub const CONTRACT: bool = true;

/// `a*b + c` as one C expression (fused when [`CONTRACT`]).
#[inline(always)]
pub fn fmadd(a: f32, b: f32, c: f32) -> f32 {
    if CONTRACT { a.mul_add(b, c) } else { a * b + c }
}

/// `a*b + c` in `double` (fused when [`CONTRACT`]).
#[inline(always)]
pub fn fmadd64(a: f64, b: f64, c: f64) -> f64 {
    if CONTRACT { a.mul_add(b, c) } else { a * b + c }
}

/// `DotProduct` macro.
#[inline(always)]
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    fmadd(a[2], b[2], fmadd(a[0], b[0], a[1] * b[1]))
}

/// `DotProduct` of raw arrays.
#[inline(always)]
pub fn dot3(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    fmadd(a[2], b[2], fmadd(a[0], b[0], a[1] * b[1]))
}

/// `CrossProduct` (common/mathlib.c).
#[inline(always)]
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3([
        fmadd(a[1], b[2], -(a[2] * b[1])),
        fmadd(a[2], b[0], -(a[0] * b[2])),
        fmadd(a[0], b[1], -(a[1] * b[0])),
    ])
}

/// `VectorNormalize( in, out )`: returns `(out, length)`; the length is the
/// fused float sum of squares, square-rooted in double.
#[inline]
pub fn vector_normalize(v: Vec3) -> (Vec3, f32) {
    let sum = fmadd(v[2], v[2], fmadd(v[0], v[0], v[1] * v[1]));
    let length = f64::from(sum).sqrt() as f32;
    if length == 0.0 {
        return (Vec3::ZERO, 0.0);
    }
    let ilength = (1.0f64 / f64::from(length)) as f32;
    (Vec3([v[0] * ilength, v[1] * ilength, v[2] * ilength]), length)
}

/// `VectorLength` (returns double; each square is a float product added in
/// double, so nothing is fused).
#[inline]
pub fn vector_length(v: Vec3) -> f64 {
    crate::mathlib::vector_length(v)
}

/// `VectorMA( va, scale, vb, vc )` of common/mathlib.c: double scale,
/// `va + scale*vb` fused in double, rounded to float.
#[inline]
pub fn vector_ma(va: Vec3, scale: f64, vb: Vec3) -> Vec3 {
    Vec3(std::array::from_fn(|i| {
        fmadd64(scale, f64::from(vb[i]), f64::from(va[i])) as f32
    }))
}

/// `MakeNormalVectors` (common/mathlib.c): returns `(right, up)`.
pub fn make_normal_vectors(forward: Vec3) -> (Vec3, Vec3) {
    // this rotate and negate guarantees a vector
    // not colinear with the original
    let mut right = Vec3([forward[2], -forward[0], forward[1]]);
    let d = dot(right, forward);
    right = vector_ma(right, f64::from(-d), forward);
    let (right, _) = vector_normalize(right);
    let up = cross(right, forward);
    (right, up)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fused_dot() {
        // 1 + 2^-24 squared differs fused and unfused
        let a = Vec3([1.0 + f32::EPSILON / 2.0, 0.0, 0.0]);
        let b = Vec3([1.0 + f32::EPSILON / 2.0, 0.0, 0.0]);
        assert_eq!(dot(a, b), a[0].mul_add(b[0], 0.0));
        let (n, l) = vector_normalize(Vec3([3.0, 0.0, 4.0]));
        assert_eq!((n, l), (Vec3([0.6, 0.0, 0.8]), 5.0));
    }
}
