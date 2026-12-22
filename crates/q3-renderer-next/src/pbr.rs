//! Physically based specular (stage 3, step 2): the BRDF that replaces the
//! Blinn-Phong of the wgpu renderer's lit passes (`r_specular`) through
//! [`q3_renderer_wgpu::WgpuBackend::set_shader_patches`].
//!
//! Cook-Torrance: `F · D · V · N·L` with
//! - `D`, the GGX (Trowbridge-Reitz) distribution of the microfacets;
//! - `V`, the height-correlated Smith visibility (Heitz 2014), which
//!   includes the `1 / (4 N·L N·V)` of the microfacet model;
//! - `F`, Schlick's Fresnel.
//!
//! Retail's textures carry no material. Without material maps (stage 4)
//! the material is derived from the texel's luminance as the wgpu
//! renderer does, and matched to it so the game keeps its look:
//! - the roughness `α² = 2 / (s + 2)` gives the GGX lobe the width of the
//!   Blinn-Phong lobe of exponent `s = 8 + 40 · lum` (the usual
//!   correspondence of the two);
//! - the reflectance at normal incidence `F0` is the Blinn-Phong gloss
//!   (`r_specularScale · lum`), so a highlight seen head-on has nearly the
//!   strength it had (`(s + 2) / (s + 8)` of it, see the tests).
//!
//! With material maps ([`specular_material`]) the material is the
//! authored one: GGX's `α` is the roughness squared (glTF), at least
//! [`MIN_ALPHA`], and `F0` is 0.04 for a dielectric, 1 for a metal, whose
//! colour the lit pass multiplies in.
//!
//! What changes: GGX has long tails (highlights fade out softly instead
//! of being cut), the Smith term darkens rough surfaces at grazing angles,
//! and the Fresnel term makes every surface more reflective towards
//! grazing angles, as real ones are. The CPU functions below mirror the
//! shader (`shaders/pbr_specular.wgsl`) for the tests.

use std::f32::consts::PI;

/// The WGSL `specular` that replaces lit.wgsl's.
pub const SPECULAR_WGSL: &str = include_str!("shaders/pbr_specular.wgsl");

/// `α²` (GGX) for a texel of luminance `lum`: the width of the wgpu
/// renderer's Blinn-Phong highlight (`lighting::specular_exponent`).
pub fn alpha2(lum: f32) -> f32 {
    let s = q3_renderer_wgpu::lighting::specular_exponent(lum);
    2.0 / (s + 2.0)
}

/// GGX: the density of microfacets facing `n_h`.
pub fn ggx(n_h: f32, a2: f32) -> f32 {
    let d = n_h * n_h * (a2 - 1.0) + 1.0;
    a2 / (PI * d * d)
}

/// The height-correlated Smith visibility, `G / (4 N·L N·V)`.
pub fn smith_visibility(n_l: f32, n_v: f32, a2: f32) -> f32 {
    let gv = n_l * (n_v * n_v * (1.0 - a2) + a2).sqrt();
    let gl = n_v * (n_l * n_l * (1.0 - a2) + a2).sqrt();
    0.5 / (gv + gl)
}

/// Schlick's Fresnel.
pub fn fresnel(f0: f32, v_h: f32) -> f32 {
    f0 + (1.0 - f0) * (1.0 - v_h.clamp(0.0, 1.0)).powi(5)
}

/// The highlight times N·L, as the shader computes it, for the products of
/// unit vectors and `r_specularScale` `scale`.
pub fn specular(n_h: f32, n_l: f32, n_v: f32, v_h: f32, lum: f32, scale: f32) -> f32 {
    if n_l <= 0.0 {
        return 0.0;
    }
    let a2 = alpha2(lum);
    let f0 = q3_renderer_wgpu::lighting::specular_gloss(lum, scale);
    fresnel(f0, v_h) * ggx(n_h.max(0.0), a2) * smith_visibility(n_l, n_v.max(1e-4), a2) * n_l
}

/// The smallest GGX `α` of an authored material: a mirror-smooth texel
/// keeps a highlight of some size (a point light's would be invisible).
pub const MIN_ALPHA: f32 = 0.05;

/// The highlight times N·L of an authored material (stage 4's material
/// maps), as the shader computes it.
pub fn specular_material(n_h: f32, n_l: f32, n_v: f32, v_h: f32, roughness: f32, metallic: f32) -> f32 {
    if n_l <= 0.0 {
        return 0.0;
    }
    let alpha = (roughness * roughness).max(MIN_ALPHA);
    let a2 = alpha * alpha;
    let f0 = 0.04 + (1.0 - 0.04) * metallic;
    fresnel(f0, v_h) * ggx(n_h.max(0.0), a2) * smith_visibility(n_l, n_v.max(1e-4), a2) * n_l
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_renderer_wgpu::lighting;

    /// Authored materials: rougher is dimmer and wider, a metal reflects
    /// 25 times what a dielectric does head-on.
    #[test]
    fn authored_materials() {
        let peak = |r| specular_material(1.0, 1.0, 1.0, 1.0, r, 0.0);
        assert!(peak(0.2) > peak(0.5) && peak(0.5) > peak(0.9));
        let off = |r| specular_material(0.98, 1.0, 1.0, 1.0, r, 0.0) / peak(r);
        assert!(off(0.9) > off(0.3));
        let m = specular_material(1.0, 1.0, 1.0, 1.0, 0.4, 1.0) / specular_material(1.0, 1.0, 1.0, 1.0, 0.4, 0.0);
        assert!((m - 25.0).abs() < 1e-3, "{m}");
        assert_eq!(specular_material(1.0, -0.2, 1.0, 1.0, 0.4, 1.0), 0.0);
        // the shader uses the same constants
        assert!(SPECULAR_WGSL.contains("max(mat.x * mat.x, 0.05)") && SPECULAR_WGSL.contains("mix(0.04, 1.0, mat.y)"));
    }

    /// GGX is a distribution of normals: its projected integral over the
    /// hemisphere is 1, for every roughness the luminance can give.
    #[test]
    fn ggx_is_normalised() {
        for lum in [0.0, 0.5, 1.0] {
            let a2 = alpha2(lum);
            // ∫ D(θ) cos θ sin θ dθ dφ
            let n = 20000;
            let mut sum = 0.0f64;
            for i in 0..n {
                let t = (i as f64 + 0.5) / n as f64 * std::f64::consts::FRAC_PI_2;
                sum += ggx(t.cos() as f32, a2) as f64 * t.cos() * t.sin();
            }
            let total = sum * std::f64::consts::FRAC_PI_2 / n as f64 * 2.0 * std::f64::consts::PI;
            assert!((total - 1.0).abs() < 2e-3, "lum {lum}: {total}");
        }
    }

    /// Head-on (light and viewer along the normal) the highlight has the
    /// Blinn-Phong strength times `(s + 2) / (s + 8)`: 0.6 for dull
    /// texels, 0.88 for bright ones. The feel of the highlights stays.
    #[test]
    fn head_on_matches_blinn_phong() {
        for lum in [0.1f32, 0.5, 1.0] {
            let s = lighting::specular_exponent(lum);
            let ours = specular(1.0, 1.0, 1.0, 1.0, lum, 0.25);
            let theirs = lighting::specular(1.0, 1.0, lum, 0.25);
            let want = (s + 2.0) / (s + 8.0);
            assert!((ours / theirs - want).abs() < 1e-3, "lum {lum}: {} vs {want}", ours / theirs);
        }
    }

    /// Energy: lit head-on, the surface never reflects more light than it
    /// receives (the white furnace with F = 1 stays at or below 1).
    #[test]
    fn reflects_no_more_than_it_receives() {
        for lum in [0.0f32, 0.5, 1.0] {
            let a2 = alpha2(lum);
            let n = 400;
            let mut sum = 0.0f64;
            // view straight down the normal, integrate over light directions
            for i in 0..n {
                for j in 0..n {
                    let t = (i as f32 + 0.5) / n as f32 * std::f32::consts::FRAC_PI_2;
                    let p = (j as f32 + 0.5) / n as f32 * 2.0 * PI;
                    let l = [t.sin() * p.cos(), t.sin() * p.sin(), t.cos()];
                    let h = { let v = [l[0], l[1], l[2] + 1.0]; let m = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(); [v[0] / m, v[1] / m, v[2] / m] };
                    let brdf = ggx(h[2], a2) * smith_visibility(l[2], 1.0, a2);
                    sum += (brdf * l[2] * t.sin()) as f64;
                }
            }
            let total = sum * (std::f64::consts::FRAC_PI_2 / n as f64) * (2.0 * std::f64::consts::PI / n as f64);
            assert!(total <= 1.0 && total > 0.5, "lum {lum}: {total}");
        }
    }

    /// Fresnel: reflectance rises from F0 at normal incidence to 1 at
    /// grazing angles.
    #[test]
    fn fresnel_rises_to_grazing() {
        assert_eq!(fresnel(0.1, 1.0), 0.1);
        assert!((fresnel(0.1, 0.0) - 1.0).abs() < 1e-6);
        let mut last = 0.0;
        for i in (0..=10).rev() {
            let f = fresnel(0.1, i as f32 / 10.0);
            assert!(f >= last);
            last = f;
        }
    }

    /// Nothing from behind the surface, and the highlight peaks at the
    /// mirror direction.
    #[test]
    fn lobe_shape() {
        assert_eq!(specular(1.0, -0.1, 1.0, 1.0, 0.5, 0.25), 0.0);
        assert!(specular(1.0, 1.0, 1.0, 1.0, 0.5, 0.25) > specular(0.95, 1.0, 1.0, 1.0, 0.5, 0.25));
    }

    /// The shader text defines the function lit.wgsl calls.
    #[test]
    fn shader_has_the_signature() {
        assert!(SPECULAR_WGSL.contains("fn specular(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, lum: f32) -> f32"));
    }
}
