//! Port of `common/mathlib.c` (the map tools' math, `vec_t = float`).
//!
//! Vectors are [`Vec3`] (`Add`, `Sub`, `Mul<f32>`, `Neg`, indexing, `dot`,
//! `cross` come from q3-shared and round like the C macros `VectorAdd`,
//! `DotProduct`, `CrossProduct`). This module adds the functions whose C
//! version differs in rounding (it widens to `double`) or which q3-shared
//! lacks. Where C passes or returns `double`, so do these.

pub use q3_shared::math::Vec3;

/// `vec4_t` used as a plane: `[nx, ny, nz, dist]`.
pub type Vec4 = [f32; 4];

pub const SIDE_FRONT: i32 = 0;
pub const SIDE_BACK: i32 = 1;
pub const SIDE_ON: i32 = 2;
pub const SIDE_CROSS: i32 = -2;

pub const Q_PI: f64 = std::f64::consts::PI;
/// `EQUAL_EPSILON`.
pub const EQUAL_EPSILON: f64 = 0.001;

pub const PLANE_X: i32 = 0;
pub const PLANE_Y: i32 = 1;
pub const PLANE_Z: i32 = 2;
pub const PLANE_NON_AXIAL: i32 = 3;

/// `vec3_origin`.
pub const VEC3_ORIGIN: Vec3 = Vec3([0.0; 3]);

/// `DotProduct` (float multiply and add, left to right).
#[inline]
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `CrossProduct`.
#[inline]
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3([
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ])
}

/// `VectorLength`: returns `double`. Each square is a float product, the sum
/// and the square root are in double (as in C).
#[inline]
pub fn vector_length(v: Vec3) -> f64 {
    let mut length = 0.0f64;
    for i in 0..3 {
        length += f64::from(v[i] * v[i]);
    }
    length.sqrt()
}

/// `VectorNormalize( in, out )`: returns `(out, length)`. A zero vector
/// gives `(0,0,0)` and length 0. The length is the float sum of squares'
/// square root, the scale `1.0/length` rounded to float (as C stores it in a
/// `vec_t`).
#[inline]
pub fn vector_normalize(v: Vec3) -> (Vec3, f32) {
    let length = (f64::from(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])).sqrt() as f32;
    if length == 0.0 {
        return (Vec3::ZERO, 0.0);
    }
    let ilength = (1.0f64 / f64::from(length)) as f32;
    (
        Vec3([v[0] * ilength, v[1] * ilength, v[2] * ilength]),
        length,
    )
}

/// `VectorNormalize( v, v )` in place; returns the length.
#[inline]
pub fn vector_normalize_in_place(v: &mut Vec3) -> f32 {
    let (n, l) = vector_normalize(*v);
    *v = n;
    l
}

/// `VectorMA` of common/mathlib.c: `va + scale*vb` with a `double` scale;
/// each component is computed in double and rounded once to float.
///
/// (bspc's `VectorMA` is a float macro; use [`vector_ma_f32`] for it.)
#[inline]
pub fn vector_ma(va: Vec3, scale: f64, vb: Vec3) -> Vec3 {
    Vec3(std::array::from_fn(|i| {
        (f64::from(va[i]) + scale * f64::from(vb[i])) as f32
    }))
}

/// The float `VectorMA` macro of bspc's l_math.h: `v + b*s` in float.
#[inline]
pub fn vector_ma_f32(v: Vec3, s: f32, b: Vec3) -> Vec3 {
    Vec3(std::array::from_fn(|i| v[i] + b[i] * s))
}

/// `VectorScale( v, s, out )`: float multiply.
#[inline]
pub fn vector_scale(v: Vec3, s: f32) -> Vec3 {
    Vec3([s * v[0], s * v[1], s * v[2]])
}

/// `VectorCompare`: every component within `EQUAL_EPSILON`.
pub fn vector_compare(a: Vec3, b: Vec3) -> bool {
    (0..3).all(|i| f64::from((a[i] - b[i]).abs()) <= EQUAL_EPSILON)
}

/// `Q_rint`: `floor(in + 0.5)` (in double, rounded to float).
pub fn q_rint(v: f32) -> f32 {
    (f64::from(v) + 0.5).floor() as f32
}

/// `ColorNormalize`: scales so the largest component is 1; returns
/// `(out, max)`. All-zero input gives `(1,1,1)` and 0.
pub fn color_normalize(v: Vec3) -> (Vec3, f32) {
    let mut max = v[0];
    if v[1] > max {
        max = v[1];
    }
    if v[2] > max {
        max = v[2];
    }
    if max == 0.0 {
        return (Vec3([1.0; 3]), 0.0);
    }
    let scale = (1.0f64 / f64::from(max)) as f32;
    (vector_scale(v, scale), max)
}

/// `ClearBounds`: returns `(mins, maxs)` = `(99999, -99999)`.
pub fn clear_bounds() -> (Vec3, Vec3) {
    (Vec3([99999.0; 3]), Vec3([-99999.0; 3]))
}

/// `AddPointToBounds`.
pub fn add_point_to_bounds(v: Vec3, mins: &mut Vec3, maxs: &mut Vec3) {
    for i in 0..3 {
        let val = v[i];
        if val < mins[i] {
            mins[i] = val;
        }
        if val > maxs[i] {
            maxs[i] = val;
        }
    }
}

/// `PlaneFromPoints`: the plane through `a, b, c` (normal from
/// `(c-a) x (b-a)`, so clockwise points face the viewer). `None` for a
/// degenerate triangle.
pub fn plane_from_points(a: Vec3, b: Vec3, c: Vec3) -> Option<Vec4> {
    let d1 = b - a;
    let d2 = c - a;
    let (n, len) = vector_normalize(cross(d2, d1));
    if len == 0.0 {
        return None;
    }
    Some([n[0], n[1], n[2], dot(a, n)])
}

/// `PlaneTypeForNormal`: `PLANE_X/Y/Z` for an exactly axial normal.
pub fn plane_type_for_normal(normal: Vec3) -> i32 {
    if normal[0] == 1.0 || normal[0] == -1.0 {
        return PLANE_X;
    }
    if normal[1] == 1.0 || normal[1] == -1.0 {
        return PLANE_Y;
    }
    if normal[2] == 1.0 || normal[2] == -1.0 {
        return PLANE_Z;
    }
    PLANE_NON_AXIAL
}

/// `NormalToLatLong`: two-byte encoded normal `[longitude, latitude]`.
pub fn normal_to_lat_long(normal: Vec3) -> [u8; 2] {
    if normal[0] == 0.0 && normal[1] == 0.0 {
        return if normal[2] > 0.0 { [0, 0] } else { [128, 0] };
    }
    // RAD2DEG(x) * (255.0f / 360.0f), in double, truncated to int
    let k = f64::from(255.0f32 / 360.0f32);
    let rad2deg = |x: f64| (x * f64::from(180.0f32)) / Q_PI;
    let a = (rad2deg(f64::from(normal[1]).atan2(f64::from(normal[0]))) * k) as i32 & 0xff;
    let b = (rad2deg(f64::from(normal[2]).acos()) * k) as i32 & 0xff;
    [b as u8, a as u8]
}

/// `MakeNormalVectors`: two vectors perpendicular to the normalised
/// `forward`; returns `(right, up)`.
pub fn make_normal_vectors(forward: Vec3) -> (Vec3, Vec3) {
    let mut right = Vec3([forward[2], -forward[0], forward[1]]);
    let d = dot(right, forward);
    right = vector_ma(right, f64::from(-d), forward);
    let (right, _) = vector_normalize(right);
    let up = cross(right, forward);
    (right, up)
}

/// `ProjectPointOnPlane`.
pub fn project_point_on_plane(p: Vec3, normal: Vec3) -> Vec3 {
    let inv_denom = 1.0f32 / dot(normal, normal);
    let d = dot(normal, p) * inv_denom;
    let n = vector_scale(normal, inv_denom);
    Vec3([p[0] - d * n[0], p[1] - d * n[1], p[2] - d * n[2]])
}

/// `PerpendicularVector`: `src` must be normalised.
pub fn perpendicular_vector(src: Vec3) -> Vec3 {
    let mut pos = 0;
    let mut minelem = 1.0f32;
    for i in 0..3 {
        if src[i].abs() < minelem {
            pos = i;
            minelem = src[i].abs();
        }
    }
    let mut temp = Vec3::ZERO;
    temp[pos] = 1.0;
    vector_normalize(project_point_on_plane(temp, src)).0
}

/// `MatrixMultiply` (3x3 float).
pub fn matrix_multiply(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

/// `RotatePointAroundVector`.
pub fn rotate_point_around_vector(dir: Vec3, point: Vec3, degrees: f32) -> Vec3 {
    let vf = dir;
    let vr = perpendicular_vector(dir);
    let vup = cross(vr, vf);
    let m = [
        [vr[0], vup[0], vf[0]],
        [vr[1], vup[1], vf[1]],
        [vr[2], vup[2], vf[2]],
    ];
    let mut im = m;
    im[0][1] = m[1][0];
    im[0][2] = m[2][0];
    im[1][0] = m[0][1];
    im[1][2] = m[2][1];
    im[2][0] = m[0][2];
    im[2][1] = m[1][2];
    // DEG2RAD: (a * Q_PI) / 180.0F in double, stored in a float
    let rad = ((f64::from(degrees) * Q_PI) / 180.0) as f32;
    let (s, c) = (f64::from(rad).sin() as f32, f64::from(rad).cos() as f32);
    let zrot = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
    let rot = matrix_multiply(&matrix_multiply(&m, &zrot), &im);
    Vec3(std::array::from_fn(|i| {
        rot[i][0] * point[0] + rot[i][1] * point[1] + rot[i][2] * point[2]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plane_and_types() {
        let p = plane_from_points(
            Vec3([0.0, 0.0, 8.0]),
            Vec3([0.0, 64.0, 8.0]),
            Vec3([64.0, 0.0, 8.0]),
        )
        .unwrap();
        assert_eq!(p, [0.0, 0.0, 1.0, 8.0]);
        assert!(plane_from_points(Vec3::ZERO, Vec3::ZERO, Vec3([1.0, 0.0, 0.0])).is_none());
        assert_eq!(plane_type_for_normal(Vec3([0.0, -1.0, 0.0])), PLANE_Y);
        assert_eq!(
            plane_type_for_normal(Vec3([0.6, 0.8, 0.0])),
            PLANE_NON_AXIAL
        );
    }

    #[test]
    fn normalize_and_color() {
        let (n, l) = vector_normalize(Vec3([3.0, 0.0, 4.0]));
        assert_eq!(l, 5.0);
        assert_eq!(n, Vec3([0.6, 0.0, 0.8]));
        assert_eq!(vector_normalize(Vec3::ZERO), (Vec3::ZERO, 0.0));
        assert_eq!(
            color_normalize(Vec3([0.5, 0.25, 0.0])),
            (Vec3([1.0, 0.5, 0.0]), 0.5)
        );
        assert_eq!(color_normalize(Vec3::ZERO), (Vec3([1.0; 3]), 0.0));
        let (mut mins, mut maxs) = clear_bounds();
        add_point_to_bounds(Vec3([1.0, -2.0, 3.0]), &mut mins, &mut maxs);
        add_point_to_bounds(Vec3([-1.0, 2.0, 0.0]), &mut mins, &mut maxs);
        assert_eq!(
            (mins, maxs),
            (Vec3([-1.0, -2.0, 0.0]), Vec3([1.0, 2.0, 3.0]))
        );
        assert_eq!(normal_to_lat_long(Vec3([0.0, 0.0, -1.0])), [128, 0]);
    }
}
