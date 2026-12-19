//! Ground-truth ambient occlusion (stage 3, step 6): GTAO (Jimenez, Wu,
//! Pesce, Jarabo, "Practical Realtime Strategies for Accurate Indirect
//! Occlusion", 2016; the falloff of Intel's XeGTAO) in place of the
//! hemisphere kernel of the wgpu renderer's `r_ssao`, put in as a
//! [`ShaderPatch`] of its `fs_ao`. The blur, the radius and intensity
//! (`r_ssao_radius`, `r_ssao_intensity`) and the multiply stay.
//!
//! The kernel counts which of 16 points in a hemisphere are behind the
//! depth buffer: flat floors seen at a slant darken a little (half the
//! hemisphere's points near the plane end up behind it by rounding), and
//! a far wall behind an edge rings it with a halo that the range check
//! only softens. GTAO instead finds, in two screen slices through the
//! view vector, the highest horizon on each side of the pixel ([`slice`]
//! steps), and integrates the cosine-weighted visible arc between them in
//! closed form ([`arc`]): a flat surface is exactly 1 (unoccluded) at any
//! angle, and occlusion grows with how much of the arc a crease really
//! hides. Same 16 depth reads.
//!
//! `r_gtao 0` (latched) keeps the kernel.

use q3_renderer_wgpu::pipelines::ShaderPatch;
use q3_renderer_wgpu::post::SSAO_AO_STUB;

/// The GTAO `fs_ao`.
pub const GTAO_WGSL: &str = include_str!("shaders/gtao.wgsl");

/// The patch for the wgpu back end's SSAO pass.
pub fn patch() -> ShaderPatch {
    ShaderPatch { stub: SSAO_AO_STUB, with: GTAO_WGSL.to_owned() }
}

/// The cosine-weighted visible arc on one side of a slice: from the view
/// vector to the horizon at angle `h` (signed, radians), for the normal
/// projected into the slice at angle `n` (`(cos n + 2 h sin n - cos(2h -
/// n)) / 4`, the inner integral of GTAO).
pub fn arc(h: f32, n: f32) -> f32 {
    (n.cos() + 2.0 * h * n.sin() - (2.0 * h - n).cos()) * 0.25
}

/// A slice's visibility: both sides' arcs, horizons at `h0 < 0 < h1`.
pub fn slice(h0: f32, h1: f32, n: f32) -> f32 {
    arc(h0, n) + arc(h1, n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    /// Nothing above a plane: its horizons are the plane itself
    /// (n ± π/2); a slice facing the viewer sees exactly 1, and over all
    /// slices (weighted by the projected normal's length, as the shader)
    /// any slant averages to 1: no darkening of flat floors and walls.
    #[test]
    fn a_plane_is_unoccluded() {
        assert!((slice(-FRAC_PI_2, FRAC_PI_2, 0.0) - 1.0).abs() < 1e-6);
        for tilt in [0.3f32, 0.8, 1.2] {
            let n = [tilt.sin(), 0.0, tilt.cos()];
            let steps = 2000;
            let mut sum = 0.0;
            for i in 0..steps {
                let phi = (i as f32 + 0.5) / steps as f32 * std::f32::consts::PI;
                let dir = [phi.cos(), phi.sin()];
                // the view vector is +z; axis = cross(dir, v)
                let axis = [dir[1], -dir[0]];
                let k = n[0] * axis[0] + n[1] * axis[1];
                let pn = [n[0] - axis[0] * k, n[1] - axis[1] * k, n[2]];
                let len = (pn[0] * pn[0] + pn[1] * pn[1] + pn[2] * pn[2]).sqrt();
                let side = (pn[0] * dir[0] + pn[1] * dir[1]).signum();
                let na = side * (pn[2] / len).min(1.0).acos();
                sum += len * slice(na - FRAC_PI_2, na + FRAC_PI_2, na);
            }
            let v = sum / steps as f32;
            assert!((v - 1.0).abs() < 1e-3, "tilt {tilt}: {v}");
        }
    }

    /// A crease seen head-on: one side's horizon rises to 45 degrees
    /// and hides part of the lobe; a higher one hides more.
    #[test]
    fn a_corner_is_partly_occluded() {
        let v = slice(-FRAC_PI_2, FRAC_PI_2 / 2.0, 0.0);
        // 1/2 open side + (1 - cos(π/2)) / 4 = 3/4
        assert!((v - 0.75).abs() < 1e-5, "{v}");
        assert!(slice(-FRAC_PI_2, 0.2, 0.0) < v);
    }

    /// Monotonic in each horizon.
    #[test]
    fn monotonic() {
        let mut last = f32::INFINITY;
        for i in 0..=20 {
            let h1 = FRAC_PI_2 - i as f32 * 0.07;
            let v = slice(-FRAC_PI_2, h1, 0.0);
            assert!(v <= last + 1e-6);
            last = v;
        }
    }

    /// The patch replaces `fs_ao` and keeps the rest of the shader.
    #[test]
    fn patch_applies() {
        let src = q3_renderer_wgpu::pipelines::patch_source(q3_renderer_wgpu::post::SSAO_WGSL, &[patch()]);
        assert!(!src.contains(SSAO_AO_STUB));
        assert_eq!(src.matches("fn fs_ao(").count(), 1);
        assert!(src.contains("fn fs_blur("));
        assert!(src.contains("GTAO"));
    }
}
