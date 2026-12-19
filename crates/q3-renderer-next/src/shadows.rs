//! Soft shadows (stage 3, step 3): percentage-closer soft shadows (PCSS,
//! Fernando 2005) for the wgpu renderer's sun shadows (`r_sunShadows`)
//! and dynamic light shadows (`r_dlightShadows`), put into its shaders as
//! [`ShaderPatch`]es in place of their fixed 3x3 tent.
//!
//! The tent makes every shadow edge equally soft, a few texels wide. Real
//! lights have a size, so a shadow is sharp where the caster touches the
//! receiver and softens with the distance between them. PCSS does that in
//! two steps per pixel:
//! 1. a blocker search: [`TAPS`] depth reads (`textureLoad`) over the
//!    widest penumbra the receiver could have give the mean depth of what
//!    shades it;
//! 2. the penumbra from that depth ([`sun_penumbra`], [`dlight_penumbra`])
//!    sets the radius of the filter: [`TAPS`] bilinear comparisons spread
//!    over a Vogel disk ([`vogel`]).
//!
//! The radius is never smaller than the tent's reach ([`SOFT_MIN`]), so
//! contact shadows are as soft as before and no more aliased, and never
//! larger than [`SOFT_MAX`] texels: the sun's cascade choice keeps that
//! margin inside the map (the `margin` patch), so wide penumbrae do not
//! read past a cascade's edge.
//!
//! The sizes of the lights are chosen for the look, not measured: the sun
//! as a disk of angular radius atan([`SUN_TAN`]) (1.1°, about four times
//! the real sun's, so a jumping player's shadow visibly softens), the
//! dynamic lights as spheres of radius [`DLIGHT_SIZE`] (a rocket's glow).
//!
//! `r_softShadows 0` (latched) keeps the wgpu renderer's tent.

use q3_renderer_wgpu::pipelines::{DLIGHT_PCF_STUB, SUN_MARGIN_STUB, SUN_PCF_STUB, ShaderPatch};

/// The sun's PCSS (replaces `pcf` and `margin` of shadow.wgsl).
pub const SOFT_SUN_WGSL: &str = include_str!("shaders/soft_sun.wgsl");
/// The dlights' PCSS (replaces `dlight_pcf` of dlight_shadow.wgsl).
pub const SOFT_DLIGHT_WGSL: &str = include_str!("shaders/soft_dlight.wgsl");

/// The smallest filter radius, in texels: the reach of the 3x3 tent.
pub const SOFT_MIN: f32 = 1.5;
/// The largest sun filter radius, in texels of the cascade.
pub const SOFT_MAX: f32 = 8.0;
/// The largest dlight filter radius, in texels of the cube face (smaller
/// maps, nearer lights).
pub const DLIGHT_SOFT_MAX: f32 = 6.0;
/// The tangent of the sun's angular radius.
pub const SUN_TAN: f32 = 0.02;
/// The radius of a dynamic light, world units.
pub const DLIGHT_SIZE: f32 = 4.0;
/// Taps of the sun's blocker search and filter.
pub const TAPS: u32 = 16;
/// Taps of a dlight's (up to four lights, each over its whole footprint).
pub const DLIGHT_TAPS: u32 = 12;
/// `dlightshadow::NEAR`.
const DLIGHT_NEAR: f32 = 2.0;

/// The patches for the wgpu back end.
pub fn patches() -> Vec<ShaderPatch> {
    let fn_text = |src: &str, name: &str| {
        let i = src.find(&format!("fn {name}(")).expect("function in the shader");
        let j = src[i..].find("\n}\n").expect("function's end") + i + 3;
        src[i..j].to_owned()
    };
    // the helpers and constants go with the first function patched
    let head = |src: &str, first: &str| src[..src.find(&format!("fn {first}(")).expect("function")].to_owned();
    let sun_rest = &SOFT_SUN_WGSL[SOFT_SUN_WGSL.find("// shadows::vogel").expect("vogel")..];
    vec![
        ShaderPatch { stub: SUN_MARGIN_STUB, with: format!("{}{}", head(SOFT_SUN_WGSL, "margin"), fn_text(SOFT_SUN_WGSL, "margin")) },
        ShaderPatch { stub: SUN_PCF_STUB, with: sun_rest.to_owned() },
        ShaderPatch { stub: DLIGHT_PCF_STUB, with: SOFT_DLIGHT_WGSL.to_owned() },
    ]
}

/// Tap `i` of `n` on the unit disk (Vogel's spiral: radius `sqrt((i +
/// 0.5) / n)`, the golden angle between taps): even coverage without a
/// grid's banding.
pub fn vogel(i: u32, n: u32) -> [f32; 2] {
    let r = ((i as f32 + 0.5) / n as f32).sqrt();
    let t = i as f32 * 2.399_963_2;
    [t.cos() * r, t.sin() * r]
}

/// The sun's filter radius in texels: a blocker `blocker` and a receiver
/// `receiver` (map depths, 0..1) apart over a depth range of `range`
/// world units, in a cascade of `texel` world units per texel.
pub fn sun_penumbra(receiver: f32, blocker: f32, range: f32, texel: f32) -> f32 {
    ((receiver - blocker) * range * SUN_TAN / texel).clamp(SOFT_MIN, SOFT_MAX)
}

/// The distance along a cube face's axis of map depth `z`, for `k` = far /
/// (far - NEAR) (the inverse of `dlightshadow::cube_coord`'s depth).
pub fn dlight_distance(z: f32, k: f32) -> f32 {
    DLIGHT_NEAR / (1.0 - z / k).max(1e-6)
}

/// A dlight's filter radius in texels of a `size`² face: receiver and
/// blocker at distances `dr`, `db` from the light.
pub fn dlight_penumbra(dr: f32, db: f32, size: f32) -> f32 {
    (DLIGHT_SIZE * (dr - db) / db.max(1e-3) * size / (2.0 * dr)).clamp(SOFT_MIN, DLIGHT_SOFT_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_renderer_wgpu::pipelines::{DLIGHT_SHADOW_WGSL, SHADOW_WGSL, patch_source};

    /// The shader constants are the ones documented here.
    #[test]
    fn shader_constants_match() {
        for (src, line) in [
            (SOFT_SUN_WGSL, format!("const SOFT_MIN: f32 = {SOFT_MIN:?};")),
            (SOFT_SUN_WGSL, format!("const SOFT_MAX: f32 = {SOFT_MAX:?};")),
            (SOFT_SUN_WGSL, format!("const SUN_TAN: f32 = {SUN_TAN:?};")),
            (SOFT_SUN_WGSL, format!("const SOFT_TAPS: u32 = {TAPS}u;")),
            (SOFT_DLIGHT_WGSL, format!("const DL_SOFT_MIN: f32 = {SOFT_MIN:?};")),
            (SOFT_DLIGHT_WGSL, format!("const DL_SOFT_MAX: f32 = {DLIGHT_SOFT_MAX:?};")),
            (SOFT_DLIGHT_WGSL, format!("const DL_LIGHT_SIZE: f32 = {DLIGHT_SIZE:?};")),
            (SOFT_DLIGHT_WGSL, format!("const DL_TAPS: u32 = {DLIGHT_TAPS}u;")),
        ] {
            assert!(src.contains(&line), "{line}");
        }
    }

    /// Each patch lands once and leaves no stub behind.
    #[test]
    fn patches_apply() {
        let p = patches();
        let sun = patch_source(SHADOW_WGSL, &p);
        assert!(!sun.contains(SUN_PCF_STUB) && !sun.contains(SUN_MARGIN_STUB));
        assert_eq!(sun.matches("fn pcf(").count(), 1);
        assert_eq!(sun.matches("fn margin(").count(), 1);
        assert_eq!(sun.matches("fn vogel(").count(), 1);
        let dl = patch_source(DLIGHT_SHADOW_WGSL, &p);
        assert!(!dl.contains(DLIGHT_PCF_STUB));
        assert_eq!(dl.matches("fn dlight_pcf(").count(), 1);
    }

    /// The disk's taps are inside it, centred, and spread (no two close).
    #[test]
    fn vogel_disk() {
        let taps: Vec<_> = (0..TAPS).map(|i| vogel(i, TAPS)).collect();
        let (mut sx, mut sy) = (0.0, 0.0);
        for t in &taps {
            assert!(t[0].hypot(t[1]) <= 1.0);
            sx += t[0];
            sy += t[1];
        }
        assert!((sx / TAPS as f32).abs() < 0.1 && (sy / TAPS as f32).abs() < 0.1);
        for (i, a) in taps.iter().enumerate() {
            for b in &taps[i + 1..] {
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 0.15);
            }
        }
    }

    /// Contact shadows keep the tent's width, the penumbra grows with the
    /// distance to the blocker, and is capped.
    #[test]
    fn penumbra_grows_with_distance() {
        // cascade 0: a texel is about 0.4 units; depth range 6000 units
        let (range, texel) = (6000.0, 0.4);
        assert_eq!(sun_penumbra(0.5, 0.5, range, texel), SOFT_MIN);
        let near = sun_penumbra(0.5, 0.5 - 16.0 / range, range, texel);
        let far = sun_penumbra(0.5, 0.5 - 64.0 / range, range, texel);
        // 16 units above the floor: 0.32 units of penumbra, under a texel
        assert_eq!(near, SOFT_MIN);
        // 64 units: 1.28 units, 3.2 texels
        assert!((far - 3.2).abs() < 1e-3, "{far}");
        assert_eq!(sun_penumbra(0.9, 0.0, range, texel), SOFT_MAX);
    }

    #[test]
    fn dlight_penumbra_and_depth() {
        let k = 400.0 / (400.0 - DLIGHT_NEAR);
        for d in [10.0f32, 100.0, 399.0] {
            let z = k * (1.0 - DLIGHT_NEAR / d);
            assert!((dlight_distance(z, k) - d).abs() < 1e-2 * d, "{d}");
        }
        assert_eq!(dlight_penumbra(100.0, 100.0, 512.0), SOFT_MIN);
        // a wall corner 100 units from the light, floor 150 units away:
        // 2 units of penumbra, 3.4 texels at 150 units (0.59 units each)
        let p = dlight_penumbra(150.0, 100.0, 512.0);
        assert!((p - 3.413).abs() < 1e-2, "{p}");
        assert_eq!(dlight_penumbra(300.0, 10.0, 512.0), DLIGHT_SOFT_MAX);
    }
}
