//! Glossy screen-space reflections (stage 3, step 6b): the wgpu
//! renderer's `r_ssr` traces the mirror direction and blurs the result
//! the same few pixels everywhere, so a polished floor shows a sharp,
//! smudged copy of the room. Here the ray is mirrored about a microfacet
//! normal drawn from the GGX distribution (the lobe [`crate::pbr`]'s
//! specular uses), a different one each frame; TAA averages them into a
//! reflection that is sharp where the reflected thing is close and
//! spreads out with distance, as on rough metal (Stachowiak, "Stochastic
//! Screen-Space Reflections", 2015, one ray a pixel). Put in as a
//! [`ShaderPatch`] of the trace's `ssr_dir`.
//!
//! Quake III has no roughness data: chrome (`tcGen environment`, mask
//! reflectance 0.25) gets α [`SHARP`], metal floors (0.15) α [`ROUGH`].
//! The Fresnel weight, the march, the fades and the blur stay those of
//! `r_ssr`. Without TAA the frame-to-frame noise shows; `r_quality 3`
//! turns on both. `r_ssrGloss 0` (latched) keeps the mirror.

use q3_renderer_wgpu::pipelines::ShaderPatch;
use q3_renderer_wgpu::post::SSR_DIR_STUB;

/// The GGX α of chrome.
pub const SHARP: f32 = 0.05;
/// The GGX α of metal floors and grates.
pub const ROUGH: f32 = 0.22;

/// The patch for the wgpu back end's reflections.
pub fn patch() -> ShaderPatch {
    let with = format!("const GLOSS_SHARP: f32 = {SHARP:?};\nconst GLOSS_ROUGH: f32 = {ROUGH:?};\n{}", include_str!("shaders/gloss_ssr.wgsl"));
    ShaderPatch { stub: SSR_DIR_STUB, with }
}

/// The cosine of the angle between a GGX microfacet normal and the
/// surface normal, for a uniform `x` in 0..1 (the inverse of the CDF of
/// D(h)·cos θ_h, as the shader).
pub fn ggx_cos(x: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    ((1.0 - x) / (1.0 + (a2 - 1.0) * x)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A smooth surface reflects in the mirror direction; the median
    /// microfacet of a lobe of α is at tan θ = α.
    #[test]
    fn lobe() {
        assert!((ggx_cos(0.7, 1e-4) - 1.0).abs() < 1e-6);
        for a in [SHARP, ROUGH, 0.5] {
            let c = ggx_cos(0.5, a);
            let tan = (1.0 - c * c).sqrt() / c;
            assert!((tan - a).abs() < 1e-4, "α {a}: {tan}");
        }
        assert!(ggx_cos(0.9, ROUGH) < ggx_cos(0.9, SHARP));
    }

    /// The patch replaces `ssr_dir` once and keeps the trace.
    #[test]
    fn patch_applies() {
        let src = q3_renderer_wgpu::pipelines::patch_source(q3_renderer_wgpu::post::SSR_WGSL, &[patch()]);
        assert!(!src.contains(SSR_DIR_STUB));
        assert_eq!(src.matches("fn ssr_dir(").count(), 1);
        assert!(src.contains("fn fs_trace(") && src.contains("GLOSS_ROUGH"));
    }
}
