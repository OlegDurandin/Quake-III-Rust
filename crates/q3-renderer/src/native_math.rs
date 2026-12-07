//! Rounding in the native renderer. The Apple Silicon C compiler contracts
//! these specific operations; game VMs perform separate multiplies and adds.

use q3_shared::math::Vec3;

/// The arm64 macOS C renderer contracts these products and sums into FMADD.
/// Game and QVM arithmetic have their own rounding requirements.
#[inline]
pub(crate) fn render_mul_add(x: f32, y: f32, z: f32) -> f32 {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        x.mul_add(y, z)
    } else {
        x * y + z
    }
}

/// `DotProduct`. The C compiler rounds the middle product before accumulating.
#[inline]
pub(crate) fn render_dot(a: Vec3, b: Vec3) -> f32 {
    let xy = render_mul_add(a[0], b[0], a[1] * b[1]);
    render_mul_add(a[2], b[2], xy)
}

/// `VectorNormalizeFast` with the native renderer's `Q_rsqrt` Newton step.
#[inline]
pub(crate) fn render_normalize_fast(v: &mut Vec3) {
    let squared = render_dot(*v, *v);
    let y = q3_shared::math::q_rsqrt_estimate(squared);
    *v *= y * render_mul_add(-0.5 * squared * y, y, 1.5);
}

/// `CrossProduct` as compiled for the native renderer.
#[inline]
pub(crate) fn render_cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(
        render_mul_add(a[1], b[2], -a[2] * b[1]),
        render_mul_add(a[2], b[0], -a[0] * b[2]),
        render_mul_add(a[0], b[1], -a[1] * b[0]),
    )
}
