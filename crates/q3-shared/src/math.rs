//! Vector math (`q_math.c`).

use std::ops::{Add, AddAssign, Index, IndexMut, Mul, MulAssign, Neg, Sub, SubAssign};

pub const PITCH: usize = 0;
pub const YAW: usize = 1;
pub const ROLL: usize = 2;

pub const PLANE_X: u8 = 0;
pub const PLANE_Y: u8 = 1;
pub const PLANE_Z: u8 = 2;
pub const PLANE_NON_AXIAL: u8 = 3;

/// A 3-component vector, layout-compatible with C `vec3_t`.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec3(pub [f32; 3]);

pub type Vec4 = [f32; 4];
/// Orientation as three axis vectors (forward, left, up).
pub type Axis = [Vec3; 3];

pub const VEC3_ORIGIN: Vec3 = Vec3([0.0; 3]);
pub const AXIS_DEFAULT: Axis = [Vec3([1.0, 0.0, 0.0]), Vec3([0.0, 1.0, 0.0]), Vec3([0.0, 0.0, 1.0])];

pub const COLOR_BLACK: Vec4 = [0.0, 0.0, 0.0, 1.0];
pub const COLOR_RED: Vec4 = [1.0, 0.0, 0.0, 1.0];
pub const COLOR_GREEN: Vec4 = [0.0, 1.0, 0.0, 1.0];
pub const COLOR_BLUE: Vec4 = [0.0, 0.0, 1.0, 1.0];
pub const COLOR_YELLOW: Vec4 = [1.0, 1.0, 0.0, 1.0];
pub const COLOR_MAGENTA: Vec4 = [1.0, 0.0, 1.0, 1.0];
pub const COLOR_CYAN: Vec4 = [0.0, 1.0, 1.0, 1.0];
pub const COLOR_WHITE: Vec4 = [1.0, 1.0, 1.0, 1.0];
pub const COLOR_LT_GREY: Vec4 = [0.75, 0.75, 0.75, 1.0];
pub const COLOR_MD_GREY: Vec4 = [0.5, 0.5, 0.5, 1.0];
pub const COLOR_DK_GREY: Vec4 = [0.25, 0.25, 0.25, 1.0];

/// Colours selected by `^0`..`^7`.
pub const G_COLOR_TABLE: [Vec4; 8] = [
    COLOR_BLACK,
    COLOR_RED,
    COLOR_GREEN,
    COLOR_YELLOW,
    COLOR_BLUE,
    COLOR_CYAN,
    COLOR_MAGENTA,
    COLOR_WHITE,
];

impl Vec3 {
    pub const ZERO: Vec3 = Vec3([0.0; 3]);

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Vec3([x, y, z])
    }

    #[inline]
    pub const fn splat(v: f32) -> Self {
        Vec3([v; 3])
    }

    #[inline]
    pub fn dot(self, o: Vec3) -> f32 {
        self.0[0] * o.0[0] + self.0[1] * o.0[1] + self.0[2] * o.0[2]
    }

    #[inline]
    pub fn cross(self, o: Vec3) -> Vec3 {
        let (a, b) = (self.0, o.0);
        Vec3([a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]])
    }

    #[inline]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    pub fn distance(self, o: Vec3) -> f32 {
        (o - self).length()
    }

    pub fn distance_squared(self, o: Vec3) -> f32 {
        (o - self).length_squared()
    }

    /// `VectorNormalize`: normalises in place, returns the old length.
    /// A zero vector is left unchanged.
    pub fn normalize(&mut self) -> f32 {
        let len = self.length();
        if len != 0.0 {
            *self *= 1.0 / len;
        }
        len
    }

    /// `VectorNormalize2`: returns the normalised copy and the length.
    pub fn normalized(self) -> (Vec3, f32) {
        let mut v = self;
        let len = v.normalize();
        if len == 0.0 { (Vec3::ZERO, 0.0) } else { (v, len) }
    }

    /// `VectorNormalizeFast`.
    pub fn normalize_fast(&mut self) {
        *self *= q_rsqrt(self.length_squared());
    }

    /// `VectorMA`: `self + b * s`.
    #[inline]
    pub fn ma(self, s: f32, b: Vec3) -> Vec3 {
        Vec3([self.0[0] + b.0[0] * s, self.0[1] + b.0[1] * s, self.0[2] + b.0[2] * s])
    }

    /// `VectorRotate`: multiplies by the rows of `m`.
    pub fn rotate(self, m: &Axis) -> Vec3 {
        Vec3([self.dot(m[0]), self.dot(m[1]), self.dot(m[2])])
    }

    pub fn scale(self, s: f32) -> Vec3 {
        self * s
    }
}

impl From<[f32; 3]> for Vec3 {
    fn from(a: [f32; 3]) -> Self {
        Vec3(a)
    }
}

impl Index<usize> for Vec3 {
    type Output = f32;
    #[inline]
    fn index(&self, i: usize) -> &f32 {
        &self.0[i]
    }
}

impl IndexMut<usize> for Vec3 {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut f32 {
        &mut self.0[i]
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    #[inline]
    fn add(self, o: Vec3) -> Vec3 {
        Vec3([self.0[0] + o.0[0], self.0[1] + o.0[1], self.0[2] + o.0[2]])
    }
}

impl Sub for Vec3 {
    type Output = Vec3;
    #[inline]
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3([self.0[0] - o.0[0], self.0[1] - o.0[1], self.0[2] - o.0[2]])
    }
}

impl Mul<f32> for Vec3 {
    type Output = Vec3;
    #[inline]
    fn mul(self, s: f32) -> Vec3 {
        Vec3([self.0[0] * s, self.0[1] * s, self.0[2] * s])
    }
}

impl Neg for Vec3 {
    type Output = Vec3;
    #[inline]
    fn neg(self) -> Vec3 {
        Vec3([-self.0[0], -self.0[1], -self.0[2]])
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Vec3) {
        *self = *self + o;
    }
}

impl SubAssign for Vec3 {
    fn sub_assign(&mut self, o: Vec3) {
        *self = *self - o;
    }
}

impl MulAssign<f32> for Vec3 {
    fn mul_assign(&mut self, s: f32) {
        *self = *self * s;
    }
}

/// `Q_rand`: linear congruential generator used by the game code.
pub fn q_rand(seed: &mut i32) -> i32 {
    *seed = seed.wrapping_mul(69069).wrapping_add(1);
    *seed
}

/// `Q_random`: `[0, 1)`.
pub fn q_random(seed: &mut i32) -> f32 {
    (q_rand(seed) & 0xffff) as f32 / 65536.0
}

/// `Q_crandom`: `[-1, 1)`.
pub fn q_crandom(seed: &mut i32) -> f32 {
    2.0 * (q_random(seed) - 0.5)
}

/// Initial bit estimate used by both the native and QVM forms of `Q_rsqrt`.
#[inline]
pub fn q_rsqrt_estimate(number: f32) -> f32 {
    let i = 0x5f37_59df_i32.wrapping_sub((number.to_bits() as i32) >> 1);
    f32::from_bits(i as u32)
}

/// `Q_rsqrt`: the famous fast inverse square root (one Newton step).
pub fn q_rsqrt(number: f32) -> f32 {
    let x2 = number * 0.5;
    let y = q_rsqrt_estimate(number);
    y * (1.5 - x2 * y * y)
}

pub fn clamp_char(i: i32) -> i8 {
    i.clamp(-128, 127) as i8
}

pub fn clamp_short(i: i32) -> i16 {
    i.clamp(-32768, 32767) as i16
}

/// `DirToByte`: index of the closest quantised normal.
pub fn dir_to_byte(dir: Vec3) -> i32 {
    let mut best = 0;
    let mut bestd = 0.0;
    for (i, d) in BYTEDIRS.iter().enumerate() {
        let v = dir.dot(*d);
        if v > bestd {
            bestd = v;
            best = i;
        }
    }
    best as i32
}

/// `ByteToDir`.
pub fn byte_to_dir(b: i32) -> Vec3 {
    usize::try_from(b).ok().and_then(|i| BYTEDIRS.get(i)).copied().unwrap_or(Vec3::ZERO)
}

/// `ColorBytes3`: packs as little-endian RGBx.
pub fn color_bytes3(r: f32, g: f32, b: f32) -> u32 {
    u32::from_le_bytes([(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, 0])
}

/// `ColorBytes4`: packs as little-endian RGBA.
pub fn color_bytes4(r: f32, g: f32, b: f32, a: f32) -> u32 {
    u32::from_le_bytes([(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, (a * 255.0) as u8])
}

/// `NormalizeColor`: scales so the largest component is 1.
pub fn normalize_color(v: Vec3) -> (Vec3, f32) {
    let max = v[0].max(v[1]).max(v[2]);
    if max == 0.0 { (Vec3::ZERO, 0.0) } else { (v * (1.0 / max), max) }
}

/// `PlaneFromPoints`: `None` if the triangle is degenerate.
pub fn plane_from_points(a: Vec3, b: Vec3, c: Vec3) -> Option<Vec4> {
    let d1 = b - a;
    let d2 = c - a;
    let mut n = d2.cross(d1);
    if n.normalize() == 0.0 {
        return None;
    }
    Some([n[0], n[1], n[2], a.dot(n)])
}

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
    let vup = vr.cross(vf);
    let m = [[vr[0], vup[0], vf[0]], [vr[1], vup[1], vf[1]], [vr[2], vup[2], vf[2]]];
    let mut im = m;
    im[0][1] = m[1][0];
    im[0][2] = m[2][0];
    im[1][0] = m[0][1];
    im[1][2] = m[2][1];
    im[2][0] = m[0][2];
    im[2][1] = m[1][2];
    let rad = degrees.to_radians();
    let (s, c) = (rad.sin(), rad.cos());
    let zrot = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
    let rot = matrix_multiply(&matrix_multiply(&m, &zrot), &im);
    Vec3(std::array::from_fn(|i| rot[i][0] * point[0] + rot[i][1] * point[1] + rot[i][2] * point[2]))
}

/// `RotateAroundDirection`: builds axis 1 and 2 from axis 0 and a yaw.
pub fn rotate_around_direction(axis: &mut Axis, yaw: f32) {
    axis[1] = perpendicular_vector(axis[0]);
    if yaw != 0.0 {
        axis[1] = rotate_point_around_vector(axis[0], axis[1], yaw);
    }
    axis[2] = axis[0].cross(axis[1]);
}

/// `vectoangles`.
pub fn vec_to_angles(v: Vec3) -> Vec3 {
    let (yaw, pitch);
    if v[1] == 0.0 && v[0] == 0.0 {
        yaw = 0.0;
        pitch = if v[2] > 0.0 { 90.0 } else { 270.0 };
    } else {
        let mut y = if v[0] != 0.0 {
            v[1].atan2(v[0]) * 180.0 / std::f32::consts::PI
        } else if v[1] > 0.0 {
            90.0
        } else {
            270.0
        };
        if y < 0.0 {
            y += 360.0;
        }
        yaw = y;
        let forward = (v[0] * v[0] + v[1] * v[1]).sqrt();
        let mut p = v[2].atan2(forward) * 180.0 / std::f32::consts::PI;
        if p < 0.0 {
            p += 360.0;
        }
        pitch = p;
    }
    Vec3([-pitch, yaw, 0.0])
}

/// `vectoangles` as the retail QVMs compute it (q_math.c). The QVM atan2
/// trap computes in double precision and returns a float. On macOS arm64,
/// atan2f(0, -1) rounds one ULP lower, changing the network damageYaw for
/// hits from directly behind.
pub fn vec_to_angles_vm(v: Vec3) -> Vec3 {
    let [x, y, z] = v.0;
    if x == 0.0 && y == 0.0 {
        return Vec3([if z > 0.0 { -90.0 } else { -270.0 }, 0.0, 0.0]);
    }

    let degrees = |y: f32, x: f32| {
        let radians = f64::from(y).atan2(f64::from(x)) as f32;
        let angle = radians * 180.0 / std::f32::consts::PI;
        if angle < 0.0 { angle + 360.0 } else { angle }
    };
    let yaw = if x != 0.0 {
        degrees(y, x)
    } else if y > 0.0 {
        90.0
    } else {
        270.0
    };
    let forward = (x * x + y * y).sqrt();
    Vec3([-degrees(z, forward), yaw, 0.0])
}

/// `AngleVectors` as the retail game, cgame and ui QVMs compute it: q_math.c
/// is compiled into each QVM, where lcc folds `M_PI*2 / 360` into a float
/// constant and multiplies in float; only `sin` and `cos` are engine calls,
/// which work in double and return a float. About one angle in ten gets a
/// different radian value than the engine's [`angle_vectors`], which keeps
/// the native C double product (collision, botlib, renderer).
pub fn angle_vectors_vm(angles: Vec3) -> (Vec3, Vec3, Vec3) {
    const DEG2RAD: f32 = (std::f64::consts::PI * 2.0 / 360.0) as f32;
    let sc = |a: f32| {
        let angle = f64::from(a * DEG2RAD);
        (angle.sin() as f32, angle.cos() as f32)
    };
    let (sy, cy) = sc(angles[YAW]);
    let (sp, cp) = sc(angles[PITCH]);
    let (sr, cr) = sc(angles[ROLL]);
    let forward = Vec3([cp * cy, cp * sy, -sp]);
    let right = Vec3([-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp]);
    let up = Vec3([cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp]);
    (forward, right, up)
}

/// `AngleVectors`: returns (forward, right, up).
pub fn angle_vectors(angles: Vec3) -> (Vec3, Vec3, Vec3) {
    // C: `angle = angles[i] * (M_PI*2 / 360)` with a double M_PI, stored in
    // a float, then the double sin()/cos() stored in floats
    let sc = |a: f32| {
        let angle = (a as f64 * (std::f64::consts::PI * 2.0 / 360.0)) as f32;
        let (s, c) = (angle as f64).sin_cos();
        (s as f32, c as f32)
    };
    let (sy, cy) = sc(angles[YAW]);
    let (sp, cp) = sc(angles[PITCH]);
    let (sr, cr) = sc(angles[ROLL]);
    let forward = Vec3([cp * cy, cp * sy, -sp]);
    let right = Vec3([-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp]);
    let up = Vec3([cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp]);
    (forward, right, up)
}

/// `AnglesToAxis`.
pub fn angles_to_axis(angles: Vec3) -> Axis {
    let (f, r, u) = angle_vectors(angles);
    [f, -r, u]
}

/// `ProjectPointOnPlane`.
pub fn project_point_on_plane(p: Vec3, normal: Vec3) -> Vec3 {
    let inv_denom = 1.0 / normal.dot(normal);
    let d = normal.dot(p) * inv_denom;
    let n = normal * inv_denom;
    p - n * d
}

/// `MakeNormalVectors`: (right, up) for a normalised `forward`.
pub fn make_normal_vectors(forward: Vec3) -> (Vec3, Vec3) {
    // this rotate and negate guarantees a vector not colinear with the original
    let mut right = Vec3([forward[2], -forward[0], forward[1]]);
    let d = right.dot(forward);
    right = right.ma(-d, forward);
    right.normalize();
    let up = right.cross(forward);
    (right, up)
}

/// `PerpendicularVector`: assumes `src` is normalised.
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
    let mut dst = project_point_on_plane(temp, src);
    dst.normalize();
    dst
}

/// `LerpAngle`.
pub fn lerp_angle(from: f32, mut to: f32, frac: f32) -> f32 {
    if to - from > 180.0 {
        to -= 360.0;
    }
    if to - from < -180.0 {
        to += 360.0;
    }
    from + frac * (to - from)
}

/// `AngleSubtract`: result in `[-180, 180]`.
pub fn angle_subtract(a1: f32, a2: f32) -> f32 {
    let mut a = a1 - a2;
    while a > 180.0 {
        a -= 360.0;
    }
    while a < -180.0 {
        a += 360.0;
    }
    a
}

pub fn angles_subtract(a: Vec3, b: Vec3) -> Vec3 {
    Vec3(std::array::from_fn(|i| angle_subtract(a[i], b[i])))
}

/// `AngleMod` / `AngleNormalize360`: `[0, 360)` in 16-bit steps.
pub fn angle_mod(a: f32) -> f32 {
    (360.0 / 65536.0) * (((a as f64 * (65536.0 / 360.0)) as i32 & 65535) as f32)
}

/// `AngleMod` as the retail QVMs compute it: lcc folds `65536/360.0` into a
/// float constant and multiplies in float, where the engine's [`angle_mod`]
/// keeps the native C double product.
pub fn angle_mod_vm(a: f32) -> f32 {
    const SCALE: f32 = (65536.0f64 / 360.0) as f32;
    (360.0 / 65536.0) * (((a * SCALE) as i32 & 65535) as f32)
}

/// `AngleNormalize180` as the retail QVMs compute it (see [`angle_mod_vm`]).
pub fn angle_normalize_180_vm(a: f32) -> f32 {
    let a = angle_mod_vm(a);
    if a > 180.0 { a - 360.0 } else { a }
}

pub fn angle_normalize_360(a: f32) -> f32 {
    angle_mod(a)
}

/// `AngleNormalize180`: `(-180, 180]`.
pub fn angle_normalize_180(a: f32) -> f32 {
    let a = angle_normalize_360(a);
    if a > 180.0 { a - 360.0 } else { a }
}

/// `AngleDelta`.
pub fn angle_delta(a1: f32, a2: f32) -> f32 {
    angle_normalize_180(a1 - a2)
}

/// `ANGLE2SHORT`.
pub fn angle_to_short(x: f32) -> i32 {
    ((x * 65536.0 / 360.0) as i32) & 65535
}

/// `SHORT2ANGLE`.
pub fn short_to_angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}

/// `RadiusFromBounds`.
pub fn radius_from_bounds(mins: Vec3, maxs: Vec3) -> f32 {
    Vec3(std::array::from_fn(|i| mins[i].abs().max(maxs[i].abs()))).length()
}

/// `ClearBounds`.
pub fn clear_bounds() -> (Vec3, Vec3) {
    (Vec3([99999.0; 3]), Vec3([-99999.0; 3]))
}

/// `AddPointToBounds`.
pub fn add_point_to_bounds(v: Vec3, mins: &mut Vec3, maxs: &mut Vec3) {
    for i in 0..3 {
        if v[i] < mins[i] {
            mins[i] = v[i];
        }
        if v[i] > maxs[i] {
            maxs[i] = v[i];
        }
    }
}

/// `Q_log2`.
pub fn q_log2(mut val: i32) -> i32 {
    let mut answer = 0;
    loop {
        val >>= 1;
        if val == 0 {
            break;
        }
        answer += 1;
    }
    answer
}

/// A plane, layout-compatible with C `cplane_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub dist: f32,
    /// For fast side tests: 0, 1, 2 = axial, 3 = non-axial.
    pub kind: u8,
    /// `signx + (signy << 1) + (signz << 2)`, used during collision.
    pub signbits: u8,
    pub pad: [u8; 2],
}

/// `PlaneTypeForNormal`.
pub fn plane_type_for_normal(n: Vec3) -> u8 {
    if n[0] == 1.0 {
        PLANE_X
    } else if n[1] == 1.0 {
        PLANE_Y
    } else if n[2] == 1.0 {
        PLANE_Z
    } else {
        PLANE_NON_AXIAL
    }
}

/// `SetPlaneSignbits`.
pub fn plane_signbits(normal: Vec3) -> u8 {
    (0..3).filter(|&j| normal[j] < 0.0).fold(0, |b, j| b | (1 << j))
}

impl Plane {
    pub fn new(normal: Vec3, dist: f32) -> Self {
        Plane {
            normal,
            dist,
            kind: plane_type_for_normal(normal),
            signbits: plane_signbits(normal),
            pad: [0; 2],
        }
    }

    pub fn set_signbits(&mut self) {
        self.signbits = plane_signbits(self.normal);
    }

    /// `BoxOnPlaneSide`: 1 = front, 2 = back, 3 = crossing.
    pub fn box_on_side(&self, emins: Vec3, emaxs: Vec3) -> i32 {
        let p = self;
        // fast axial cases
        if p.kind < 3 {
            let k = p.kind as usize;
            if p.dist <= emins[k] {
                return 1;
            }
            if p.dist >= emaxs[k] {
                return 2;
            }
            return 3;
        }
        let n = p.normal;
        // general case: pick the corners nearest and farthest along the normal
        let mut near = Vec3::ZERO;
        let mut far = Vec3::ZERO;
        for i in 0..3 {
            if p.signbits & (1 << i) != 0 {
                far[i] = emins[i];
                near[i] = emaxs[i];
            } else {
                far[i] = emaxs[i];
                near[i] = emins[i];
            }
        }
        let dist1 = n.dot(far);
        let dist2 = n.dot(near);
        let mut sides = 0;
        if dist1 >= p.dist {
            sides = 1;
        }
        if dist2 < p.dist {
            sides |= 2;
        }
        sides
    }
}

pub const NUMVERTEXNORMALS: usize = 162;

/// Quantised directions used by `DirToByte` / `ByteToDir`.
#[rustfmt::skip]
pub static BYTEDIRS: [Vec3; NUMVERTEXNORMALS] = [
    Vec3([-0.525731, 0.000000, 0.850651]),
    Vec3([-0.442863, 0.238856, 0.864188]),
    Vec3([-0.295242, 0.000000, 0.955423]),
    Vec3([-0.309017, 0.500000, 0.809017]),
    Vec3([-0.162460, 0.262866, 0.951056]),
    Vec3([0.000000, 0.000000, 1.000000]),
    Vec3([0.000000, 0.850651, 0.525731]),
    Vec3([-0.147621, 0.716567, 0.681718]),
    Vec3([0.147621, 0.716567, 0.681718]),
    Vec3([0.000000, 0.525731, 0.850651]),
    Vec3([0.309017, 0.500000, 0.809017]),
    Vec3([0.525731, 0.000000, 0.850651]),
    Vec3([0.295242, 0.000000, 0.955423]),
    Vec3([0.442863, 0.238856, 0.864188]),
    Vec3([0.162460, 0.262866, 0.951056]),
    Vec3([-0.681718, 0.147621, 0.716567]),
    Vec3([-0.809017, 0.309017, 0.500000]),
    Vec3([-0.587785, 0.425325, 0.688191]),
    Vec3([-0.850651, 0.525731, 0.000000]),
    Vec3([-0.864188, 0.442863, 0.238856]),
    Vec3([-0.716567, 0.681718, 0.147621]),
    Vec3([-0.688191, 0.587785, 0.425325]),
    Vec3([-0.500000, 0.809017, 0.309017]),
    Vec3([-0.238856, 0.864188, 0.442863]),
    Vec3([-0.425325, 0.688191, 0.587785]),
    Vec3([-0.716567, 0.681718, -0.147621]),
    Vec3([-0.500000, 0.809017, -0.309017]),
    Vec3([-0.525731, 0.850651, 0.000000]),
    Vec3([0.000000, 0.850651, -0.525731]),
    Vec3([-0.238856, 0.864188, -0.442863]),
    Vec3([0.000000, 0.955423, -0.295242]),
    Vec3([-0.262866, 0.951056, -0.162460]),
    Vec3([0.000000, 1.000000, 0.000000]),
    Vec3([0.000000, 0.955423, 0.295242]),
    Vec3([-0.262866, 0.951056, 0.162460]),
    Vec3([0.238856, 0.864188, 0.442863]),
    Vec3([0.262866, 0.951056, 0.162460]),
    Vec3([0.500000, 0.809017, 0.309017]),
    Vec3([0.238856, 0.864188, -0.442863]),
    Vec3([0.262866, 0.951056, -0.162460]),
    Vec3([0.500000, 0.809017, -0.309017]),
    Vec3([0.850651, 0.525731, 0.000000]),
    Vec3([0.716567, 0.681718, 0.147621]),
    Vec3([0.716567, 0.681718, -0.147621]),
    Vec3([0.525731, 0.850651, 0.000000]),
    Vec3([0.425325, 0.688191, 0.587785]),
    Vec3([0.864188, 0.442863, 0.238856]),
    Vec3([0.688191, 0.587785, 0.425325]),
    Vec3([0.809017, 0.309017, 0.500000]),
    Vec3([0.681718, 0.147621, 0.716567]),
    Vec3([0.587785, 0.425325, 0.688191]),
    Vec3([0.955423, 0.295242, 0.000000]),
    Vec3([1.000000, 0.000000, 0.000000]),
    Vec3([0.951056, 0.162460, 0.262866]),
    Vec3([0.850651, -0.525731, 0.000000]),
    Vec3([0.955423, -0.295242, 0.000000]),
    Vec3([0.864188, -0.442863, 0.238856]),
    Vec3([0.951056, -0.162460, 0.262866]),
    Vec3([0.809017, -0.309017, 0.500000]),
    Vec3([0.681718, -0.147621, 0.716567]),
    Vec3([0.850651, 0.000000, 0.525731]),
    Vec3([0.864188, 0.442863, -0.238856]),
    Vec3([0.809017, 0.309017, -0.500000]),
    Vec3([0.951056, 0.162460, -0.262866]),
    Vec3([0.525731, 0.000000, -0.850651]),
    Vec3([0.681718, 0.147621, -0.716567]),
    Vec3([0.681718, -0.147621, -0.716567]),
    Vec3([0.850651, 0.000000, -0.525731]),
    Vec3([0.809017, -0.309017, -0.500000]),
    Vec3([0.864188, -0.442863, -0.238856]),
    Vec3([0.951056, -0.162460, -0.262866]),
    Vec3([0.147621, 0.716567, -0.681718]),
    Vec3([0.309017, 0.500000, -0.809017]),
    Vec3([0.425325, 0.688191, -0.587785]),
    Vec3([0.442863, 0.238856, -0.864188]),
    Vec3([0.587785, 0.425325, -0.688191]),
    Vec3([0.688191, 0.587785, -0.425325]),
    Vec3([-0.147621, 0.716567, -0.681718]),
    Vec3([-0.309017, 0.500000, -0.809017]),
    Vec3([0.000000, 0.525731, -0.850651]),
    Vec3([-0.525731, 0.000000, -0.850651]),
    Vec3([-0.442863, 0.238856, -0.864188]),
    Vec3([-0.295242, 0.000000, -0.955423]),
    Vec3([-0.162460, 0.262866, -0.951056]),
    Vec3([0.000000, 0.000000, -1.000000]),
    Vec3([0.295242, 0.000000, -0.955423]),
    Vec3([0.162460, 0.262866, -0.951056]),
    Vec3([-0.442863, -0.238856, -0.864188]),
    Vec3([-0.309017, -0.500000, -0.809017]),
    Vec3([-0.162460, -0.262866, -0.951056]),
    Vec3([0.000000, -0.850651, -0.525731]),
    Vec3([-0.147621, -0.716567, -0.681718]),
    Vec3([0.147621, -0.716567, -0.681718]),
    Vec3([0.000000, -0.525731, -0.850651]),
    Vec3([0.309017, -0.500000, -0.809017]),
    Vec3([0.442863, -0.238856, -0.864188]),
    Vec3([0.162460, -0.262866, -0.951056]),
    Vec3([0.238856, -0.864188, -0.442863]),
    Vec3([0.500000, -0.809017, -0.309017]),
    Vec3([0.425325, -0.688191, -0.587785]),
    Vec3([0.716567, -0.681718, -0.147621]),
    Vec3([0.688191, -0.587785, -0.425325]),
    Vec3([0.587785, -0.425325, -0.688191]),
    Vec3([0.000000, -0.955423, -0.295242]),
    Vec3([0.000000, -1.000000, 0.000000]),
    Vec3([0.262866, -0.951056, -0.162460]),
    Vec3([0.000000, -0.850651, 0.525731]),
    Vec3([0.000000, -0.955423, 0.295242]),
    Vec3([0.238856, -0.864188, 0.442863]),
    Vec3([0.262866, -0.951056, 0.162460]),
    Vec3([0.500000, -0.809017, 0.309017]),
    Vec3([0.716567, -0.681718, 0.147621]),
    Vec3([0.525731, -0.850651, 0.000000]),
    Vec3([-0.238856, -0.864188, -0.442863]),
    Vec3([-0.500000, -0.809017, -0.309017]),
    Vec3([-0.262866, -0.951056, -0.162460]),
    Vec3([-0.850651, -0.525731, 0.000000]),
    Vec3([-0.716567, -0.681718, -0.147621]),
    Vec3([-0.716567, -0.681718, 0.147621]),
    Vec3([-0.525731, -0.850651, 0.000000]),
    Vec3([-0.500000, -0.809017, 0.309017]),
    Vec3([-0.238856, -0.864188, 0.442863]),
    Vec3([-0.262866, -0.951056, 0.162460]),
    Vec3([-0.864188, -0.442863, 0.238856]),
    Vec3([-0.809017, -0.309017, 0.500000]),
    Vec3([-0.688191, -0.587785, 0.425325]),
    Vec3([-0.681718, -0.147621, 0.716567]),
    Vec3([-0.442863, -0.238856, 0.864188]),
    Vec3([-0.587785, -0.425325, 0.688191]),
    Vec3([-0.309017, -0.500000, 0.809017]),
    Vec3([-0.147621, -0.716567, 0.681718]),
    Vec3([-0.425325, -0.688191, 0.587785]),
    Vec3([-0.162460, -0.262866, 0.951056]),
    Vec3([0.442863, -0.238856, 0.864188]),
    Vec3([0.162460, -0.262866, 0.951056]),
    Vec3([0.309017, -0.500000, 0.809017]),
    Vec3([0.147621, -0.716567, 0.681718]),
    Vec3([0.000000, -0.525731, 0.850651]),
    Vec3([0.425325, -0.688191, 0.587785]),
    Vec3([0.587785, -0.425325, 0.688191]),
    Vec3([0.688191, -0.587785, 0.425325]),
    Vec3([-0.955423, 0.295242, 0.000000]),
    Vec3([-0.951056, 0.162460, 0.262866]),
    Vec3([-1.000000, 0.000000, 0.000000]),
    Vec3([-0.850651, 0.000000, 0.525731]),
    Vec3([-0.955423, -0.295242, 0.000000]),
    Vec3([-0.951056, -0.162460, 0.262866]),
    Vec3([-0.864188, 0.442863, -0.238856]),
    Vec3([-0.951056, 0.162460, -0.262866]),
    Vec3([-0.809017, 0.309017, -0.500000]),
    Vec3([-0.864188, -0.442863, -0.238856]),
    Vec3([-0.951056, -0.162460, -0.262866]),
    Vec3([-0.809017, -0.309017, -0.500000]),
    Vec3([-0.681718, 0.147621, -0.716567]),
    Vec3([-0.681718, -0.147621, -0.716567]),
    Vec3([-0.850651, 0.000000, -0.525731]),
    Vec3([-0.688191, 0.587785, -0.425325]),
    Vec3([-0.587785, 0.425325, -0.688191]),
    Vec3([-0.425325, 0.688191, -0.587785]),
    Vec3([-0.425325, -0.688191, -0.587785]),
    Vec3([-0.587785, -0.425325, -0.688191]),
    Vec3([-0.688191, -0.587785, -0.425325]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles() {
        let (f, r, u) = angle_vectors(Vec3::new(0.0, 90.0, 0.0));
        assert!((f[1] - 1.0).abs() < 1e-6);
        assert!((r[0] - 1.0).abs() < 1e-6);
        assert!((u[2] - 1.0).abs() < 1e-6);
        let a = vec_to_angles(Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(a, Vec3::new(-0.0, 90.0, 0.0));
        assert_eq!(angle_normalize_180(270.0), -90.0);
    }

    #[test]
    fn dirs() {
        for i in 0..NUMVERTEXNORMALS as i32 {
            assert_eq!(dir_to_byte(byte_to_dir(i)), i);
        }
    }

    #[test]
    fn box_side() {
        let p = Plane::new(Vec3::new(1.0, 0.0, 0.0), 10.0);
        assert_eq!(p.box_on_side(Vec3([11.0; 3]), Vec3([12.0; 3])), 1);
        assert_eq!(p.box_on_side(Vec3([0.0; 3]), Vec3([5.0; 3])), 2);
        assert_eq!(p.box_on_side(Vec3([0.0; 3]), Vec3([15.0; 3])), 3);
        let mut n = Vec3::new(1.0, 1.0, 0.0);
        n.normalize();
        let p = Plane::new(n, 0.0);
        assert_eq!(p.box_on_side(Vec3([-1.0; 3]), Vec3([1.0; 3])), 3);
    }

    /// The QVM forms multiply by a float constant where the engine keeps
    /// the C double product; a bot yaw and pitch from the retail replay
    /// where the two disagree.
    #[test]
    fn vm_angles_round_like_the_qvm() {
        let yaw = Vec3::new(0.0, 119.54773, 0.0);
        assert_ne!(angle_vectors_vm(yaw).0, angle_vectors(yaw).0);
        let square = Vec3::new(0.0, 90.0, 0.0);
        assert_eq!(angle_vectors_vm(square).0, angle_vectors(square).0);
        assert_eq!(angle_mod(-254.718), 360.0 / 65536.0 * 19167.0);
        assert_eq!(angle_mod_vm(-254.718), 360.0 / 65536.0 * 19166.0);
        assert_eq!(angle_normalize_180_vm(270.0), -90.0);
    }

    #[test]
    fn rsqrt() {
        assert!((q_rsqrt(4.0) - 0.5).abs() < 0.002);
    }
}
