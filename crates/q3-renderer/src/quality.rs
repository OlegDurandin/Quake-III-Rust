//! `r_quality` (our extension): one setting for the picture, from the
//! retail look to everything the renderers can do.
//!
//! Choosing a level sets the cvars it stands for, once; they can then be
//! changed one by one, and stay as changed until `r_quality` is set
//! again. `r_qualityApplied` (archived) remembers the level last applied,
//! so a level is not applied again over such changes at the next start.
//!
//! | Level | Picture | fps, `demo four` at 1600x1200, M2 Pro |
//! |---|---|---|
//! | 0 | retail | ~790 |
//! | 1 | + anisotropy, tonemap, FXAA, sharpening, per-pixel dlights, bumps, specular | ~750 |
//! | 2 (default) | + TAA in place of FXAA, bloom, SSAO, sun shadows, rounder curves and models | ~220 |
//! | 3 | + 4x multisampling and FXAA on top of TAA, SSR, volumetric light | ~150 |
//!
//! The levels name cvars of both renderers; GL ignores the wgpu-only ones
//! and needs `r_fbo 1` for tonemap, bloom and SSAO. Latched cvars
//! (multisampling, anisotropy, `r_normalMapping`) take effect at the next
//! `vid_restart` when the level is changed in the game; at the start of
//! the game they take effect at once (it is applied before `R_Register`).

use q3_common::cvar::{Cvars, flags};
use q3_shared::com_printf;

/// The cvars every level sets, and their value at levels 0..=3.
const LEVELS: &[(&str, [&str; 4])] = &[
    ("r_ext_multisample", ["0", "0", "0", "4"]),
    ("r_ext_texture_filter_anisotropic", ["0", "1", "1", "1"]),
    ("r_ext_max_anisotropy", ["2", "16", "16", "16"]),
    ("r_tonemap", ["0", "1", "1", "1"]),
    ("r_bloom", ["0", "0", "1", "1"]),
    ("r_ssao", ["0", "0", "1", "1"]),
    ("r_fxaa", ["0", "1", "0", "1"]),
    ("r_taa", ["0", "0", "1", "1"]),
    ("r_sharpen", ["0", "0.3", "0.4", "0.5"]),
    ("r_dlightMode", ["0", "1", "1", "1"]),
    ("r_normalMapping", ["0", "1", "1", "1"]),
    ("r_deluxeLight", ["0", "1", "1", "1"]),
    ("r_specular", ["0", "1", "1", "1"]),
    ("r_sunShadows", ["0", "0", "1", "1"]),
    ("r_dlightShadows", ["0", "0", "1", "1"]),
    ("r_hdr", ["0", "1", "1", "1"]),
    ("r_ssr", ["0", "0", "0", "1"]),
    ("r_volumetric", ["0", "0", "0", "1"]),
    // rounder curves and models: finer patches, the most detailed model
    // LOD at any distance, MD3 models smoothed
    ("r_subdivisions", ["4", "4", "2", "1"]),
    ("r_lodbias", ["0", "0", "-2", "-2"]),
    ("r_smoothModels", ["0", "0", "1", "1"]),
    // the sun shadows replace the blob under the players
    ("cg_shadows", ["1", "1", "0", "0"]),
];

/// The default level.
pub const DEFAULT: &str = "2";

/// The level `r_quality` asks for, clamped to 0..=3.
fn level(cvars: &mut Cvars) -> usize {
    cvars.get("r_quality", DEFAULT, flags::ARCHIVE).integer().clamp(0, 3) as usize
}

/// Applies `r_quality` if it differs from the level last applied: sets
/// the level's cvars. Called before `R_Register` and at every
/// `RE_BeginFrame`.
pub fn apply(cvars: &mut Cvars) {
    let level = level(cvars);
    let applied = cvars.get("r_qualityApplied", "", flags::ARCHIVE);
    if applied.string().as_str() == level.to_string() {
        return;
    }
    com_printf!("r_quality {level}\n");
    for (name, values) in LEVELS {
        cvars.set(name, values[level]);
    }
    cvars.set("r_qualityApplied", &level.to_string());
}

/// The value `name` gets at `level` (for the tests).
#[cfg(test)]
fn value(name: &str, level: usize) -> &'static str {
    LEVELS.iter().find(|(n, _)| *n == name).unwrap().1[level]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_once_and_keeps_later_changes() {
        let mut cv = Cvars::new();
        apply(&mut cv);
        assert_eq!(cv.find("r_taa").unwrap().string().as_str(), value("r_taa", 2));
        cv.set("r_ssao", "0");
        apply(&mut cv);
        assert_eq!(cv.find("r_ssao").unwrap().string().as_str(), "0");
        cv.set("r_quality", "0");
        apply(&mut cv);
        assert_eq!(cv.find("r_taa").unwrap().string().as_str(), "0");
        assert_eq!(cv.find("cg_shadows").unwrap().string().as_str(), "1");
        assert_eq!(cv.find("r_qualityApplied").unwrap().string().as_str(), "0");
    }

    #[test]
    fn levels_are_clamped() {
        let mut cv = Cvars::new();
        cv.set("r_quality", "9");
        apply(&mut cv);
        assert_eq!(cv.find("r_ext_multisample").unwrap().string().as_str(), "4");
    }
}
