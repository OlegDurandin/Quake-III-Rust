//! Material maps for the retail textures, which have none: glTF's
//! occlusion-roughness-metallic (`<stem>_orm.tga`, occlusion in red,
//! roughness in green, metallic in blue) that the renderers load next to a
//! texture. Without one they take the gloss from the luminance, so every
//! bright texel shines alike; with one a metal shines in its own colour
//! and stone stays matte.
//!
//! # What a texel is made of
//!
//! The kind of surface comes from the texture's name ([`classify`]): the
//! retail names say what they are (`metalbridge06`, `pitted_rust`,
//! `largeblockfloor3`, `stucco7top`), and the folders have a usual kind
//! (`base_support` metal, `gothic_wall` stone). Each kind has a base
//! roughness ([`Kind`]). Within a texture, per texel ([`orm_map`]):
//!
//! - local contrast (the deviation of the luminance around the texel)
//!   makes it rougher: grime, pits and grain scatter light;
//! - a texel darker than its surroundings (dirt in a joint, a crevice) is
//!   rougher still;
//! - on a metal, a texel in a patch of rust colour (orange to brown,
//!   saturated, not bright; the colour blurred by [`RUST_BLUR`] texels)
//!   is rust: not metal, and rough;
//! - on a metal but polished chrome, a patch of near-white or glowing
//!   colour ([`glowing`]) is a lamp's glass or paint: not metal.
//!
//! Glow and blend overlays and flares (`*.glow.*`, `*.blend.*`,
//! `*_flare*`) are light, not a surface: never metal, never occluded
//! ([`is_light`]).
//!
//! # Occlusion
//!
//! A cavity map ([`occlusion`]): a texel darker than its surroundings is
//! taken to be lower (a joint between bricks, a pit, the gap around a
//! panel), and lower texels see less of the sky. The darkening is
//! measured at two scales (sigma 1.5 and [`CAVITY_BROAD`] texels), so
//! both fine grain and whole joints count, softened by a blur of
//! [`CAVITY_BLUR`] texels so that noise does not speckle, and limited to
//! [`MAX_OCCLUSION`]. `cl_renderer next` multiplies the texture's colour
//! by it (`r_occlusion`).

use crate::gaussian;

/// What a texture is made of: metal or not, its base roughness, and how
/// much its local contrast adds to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kind {
    pub metal: bool,
    pub roughness: f32,
    pub contrast_gain: f32,
}

/// Polished metal: chrome, steel, the `_shiny` variants.
pub const SHINY_METAL: Kind = Kind { metal: true, roughness: 0.3, contrast_gain: 1.0 };
/// Worked metal: plates, grates, supports, pipes.
pub const METAL: Kind = Kind { metal: true, roughness: 0.42, contrast_gain: 1.5 };
/// Rusted metal: its rust-coloured texels become rust ([`orm_map`]).
pub const RUSTY_METAL: Kind = Kind { metal: true, roughness: 0.55, contrast_gain: 1.5 };
/// Painted or coated panels.
pub const PAINTED: Kind = Kind { metal: false, roughness: 0.6, contrast_gain: 1.5 };
/// Stone, brick, concrete, plaster.
pub const STONE: Kind = Kind { metal: false, roughness: 0.85, contrast_gain: 0.5 };
/// Wood.
pub const WOOD: Kind = Kind { metal: false, roughness: 0.7, contrast_gain: 1.0 };
/// Flesh and slime: wet, so fairly smooth.
pub const ORGANIC: Kind = Kind { metal: false, roughness: 0.45, contrast_gain: 1.0 };
/// What the name does not tell.
pub const OTHER: Kind = Kind { metal: false, roughness: 0.75, contrast_gain: 1.0 };

/// Name prefixes (lower case) of images with no material map: effects,
/// liquids and skies (shaders, not surfaces), and player skins and weapon
/// hits, which keep the retail look.
const SKIPPED: [&str; 9] = [
    "textures/sfx/",
    "textures/effects/",
    "textures/liquids/",
    "textures/skies/",
    "env/",
    "models/players/",
    "models/weaphits/",
    "models/flags/",
    "models/powerups/instant/",
];

/// Whether `word` is in the file name: as a part of it for long words,
/// at the start or end of one of its parts (split at `_`, digits and
/// dots) for short ones, which are often inside other words (`tin` in
/// `painting`).
fn has(file: &str, word: &str) -> bool {
    if word.len() >= 5 {
        return file.contains(word);
    }
    file.split(|c: char| !c.is_ascii_alphabetic()).any(|p| p.starts_with(word) || p.ends_with(word))
}

/// The kind of image `name` (lower case, e.g.
/// `textures/gothic_trim/pitted_rust2.jpg`), `None` for one that gets no
/// material map (see the module docs).
pub fn classify(name: &str) -> Option<Kind> {
    let name = name.to_ascii_lowercase();
    if !(name.starts_with("textures/") || name.starts_with("models/"))
        || !(name.ends_with(".tga") || name.ends_with(".jpg"))
        || name.contains("lightmap")
        || name.ends_with("_n.tga")
        || name.ends_with("_orm.tga")
        || SKIPPED.iter().any(|p| name.starts_with(p))
    {
        return None;
    }
    let (folder, file) = name.rsplit_once('/').unwrap_or(("", &name));
    let any = |words: &[&str]| words.iter().any(|w| has(file, w));
    let kind = if is_light(&name) {
        // the lit-up overlays of lamps and screens, and flares
        OTHER
    } else if folder.ends_with("/skin") || folder.ends_with("/organics") || any(&["flesh", "blood", "goop", "meat", "gut"]) {
        ORGANIC
    } else if any(&["wood"]) {
        WOOD
    } else if any(&["chrome", "shiny", "shiney", "steel"]) {
        SHINY_METAL
    } else if any(&["rust"]) {
        RUSTY_METAL
    } else if any(&["brick", "block", "stone", "concrete", "stucco", "marble", "sand", "tile", "column", "tower", "skull"]) {
        STONE
    } else if any(&[
        "metal", "met", "iron", "pewter", "zinc", "grate", "grill", "girder", "pipe", "pip", "support", "bridge", "clang", "diamond", "plate", "panel", "techfloor",
        "mech", "spider", "wire", "cable", "fence", "steed", "train", "atech", "gold", "brass", "copper", "bronze", "tin",
    ]) {
        METAL
    } else if any(&["dirt"]) || folder.starts_with("textures/gothic_") || folder.starts_with("textures/stone") {
        // after metal: "dirty_pewter" is metal
        STONE
    } else if ["textures/base_support", "textures/base_trim", "textures/base_door", "textures/base_light"].contains(&folder)
        || folder.starts_with("models/weapons")
        || folder.starts_with("models/powerups")
        || folder.starts_with("models/ammo")
    {
        METAL
    } else if folder == "textures/base_wall" || folder == "textures/base_floor" {
        PAINTED
    } else {
        OTHER
    };
    Some(kind)
}

/// Whether image `name` is light rather than a surface: the lit-up
/// overlays of lamps and screens (`*.glow.*`, `*.blend.*`) and flares.
pub fn is_light(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let file = name.rsplit_once('/').map_or(name.as_str(), |(_, f)| f);
    ["glow", "blend", "flare"].iter().any(|w| has(file, w))
}

/// Sigma, in texels, of the broad scale of the cavity map (whole joints
/// between blocks).
pub const CAVITY_BROAD: f32 = 5.0;
/// Sigma, in texels, of the blur that softens the cavity map.
pub const CAVITY_BLUR: f32 = 0.8;
/// The most a texel is occluded: 1 - its smallest occlusion.
pub const MAX_OCCLUSION: f32 = 0.45;

/// The occlusion (0..1, 1 open) of each texel of luminance `lum` (`w` x
/// `h`), given its blurs at sigma 1.5 (`fine`) and [`CAVITY_BROAD`]
/// (`broad`): see the module docs.
pub fn occlusion(lum: &[f32], fine: &[f32], broad: &[f32], w: usize, h: usize, wrap: bool) -> Vec<f32> {
    let cavity: Vec<f32> = lum.iter().zip(fine).zip(broad).map(|((l, f), b)| 1.5 * (f - l).max(0.0) + 1.5 * (b - l).max(0.0)).collect();
    gaussian(&cavity, w, h, CAVITY_BLUR, wrap).into_iter().map(|c| 1.0 - c.clamp(0.0, MAX_OCCLUSION)).collect()
}

/// Hue (degrees), saturation and value of an RGB texel, 0..1 each.
fn hsv(p: &[u8]) -> (f32, f32, f32) {
    let [r, g, b] = [p[0], p[1], p[2]].map(|v| v as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max > 0.0 { d / max } else { 0.0 };
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s, max)
}

/// Whether a colour is the colour of rust: orange to brown, saturated,
/// not bright. Gold and brass (hue 45 to 55) are not rust.
pub fn rust_coloured(p: &[u8]) -> bool {
    let (h, s, v) = hsv(p);
    (8.0..=35.0).contains(&h) && s > 0.4 && v < 0.7
}

/// Whether a colour glows: near white, or a bright lamp colour (value
/// over 0.9). On a light fixture that is its glass, on a wall its paint.
pub fn glowing(p: &[u8]) -> bool {
    hsv(p).2 > 0.9
}

/// Sigma, in texels, of the blur of the colour that rust is told from:
/// whole patches of rust, not single texels, so a worn metal does not
/// turn into a speckle of mirror and rust.
pub const RUST_BLUR: f32 = 2.0;

/// The ORM map of an RGBA8 image (`w` x `h`, rows top down) of kind
/// `kind`: RGB rows top down, red the [`occlusion`] (255 everywhere
/// unless `occlude`), green the roughness, blue the metallic (0 or 255).
/// `wrap`: whether the image repeats (else its edges clamp).
pub fn orm_map(rgba: &[u8], w: usize, h: usize, kind: Kind, wrap: bool, occlude: bool) -> Vec<u8> {
    let lum: Vec<f32> = rgba.as_chunks::<4>().0.iter().take(w * h).map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0).collect();
    let sq: Vec<f32> = lum.iter().map(|l| l * l).collect();
    let mean = gaussian(&lum, w, h, 1.5, wrap);
    let mean_sq = gaussian(&sq, w, h, 1.5, wrap);
    let broad = gaussian(&lum, w, h, 6.0, wrap);
    let ao = if occlude { occlusion(&lum, &mean, &gaussian(&lum, w, h, CAVITY_BROAD, wrap), w, h, wrap) } else { vec![1.0; w * h] };
    let channel = |c: usize| -> Vec<f32> {
        let v: Vec<f32> = rgba.as_chunks::<4>().0.iter().take(w * h).map(|p| p[c] as f32).collect();
        if kind.metal { gaussian(&v, w, h, RUST_BLUR, wrap) } else { v }
    };
    let (red, green, blue) = (channel(0), channel(1), channel(2));
    let mut out = Vec::with_capacity(w * h * 3);
    for i in 0..w * h {
        let p = [red[i], green[i], blue[i]].map(|v| v.round().clamp(0.0, 255.0) as u8);
        let contrast = (mean_sq[i] - mean[i] * mean[i]).max(0.0).sqrt();
        let dirt = ((broad[i] - lum[i]) * 3.0).clamp(0.0, 1.0);
        let mut r = kind.roughness + kind.contrast_gain * contrast + 0.25 * dirt;
        let mut metal = kind.metal;
        if metal && rust_coloured(&p) {
            metal = false;
            r = r.max(0.8);
        } else if metal && kind != SHINY_METAL && glowing(&p) {
            metal = false;
        }
        let g = (r.clamp(0.05, 1.0) * 255.0).round() as u8;
        let o = (ao[i] * 255.0).round().clamp(0.0, 255.0) as u8;
        out.extend_from_slice(&[o, g, if metal { 255 } else { 0 }]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_a_texture_is() {
        assert_eq!(classify("textures/gothic_floor/metalbridge06.jpg"), Some(METAL));
        assert_eq!(classify("textures/gothic_trim/pitted_rust2.jpg"), Some(RUSTY_METAL));
        assert_eq!(classify("textures/gothic_floor/largeblockfloor3.jpg"), Some(STONE));
        assert_eq!(classify("textures/gothic_trim/stucco7top.jpg"), Some(STONE));
        assert_eq!(classify("textures/base_trim/pewter_shiney.tga"), Some(SHINY_METAL));
        // pewter is dull: polished, a light one burnt out white under a lamp
        assert_eq!(classify("textures/base_trim/dirty_pewter.jpg"), Some(METAL));
        assert_eq!(classify("textures/base_wall/redmet.jpg"), Some(METAL));
        assert_eq!(classify("textures/base_trim/dark_tin2.tga"), Some(METAL));
        assert_eq!(classify("textures/base_wall/basewall01.jpg"), Some(PAINTED));
        assert_eq!(classify("textures/gothic_wall/iron01_e.jpg"), Some(METAL));
        assert_eq!(classify("textures/gothic_wall/xian_wall1.jpg"), Some(STONE));
        assert_eq!(classify("textures/skin/chapthroat2.jpg"), Some(ORGANIC));
        assert_eq!(classify("textures/gothic_trim/wood2.jpg"), Some(WOOD));
        // "rocketl" is no rock
        assert_eq!(classify("models/weapons2/rocketl/rocketl.jpg"), Some(METAL));
        // lamps' glow overlays and flares are light; screens are no metal
        assert_eq!(classify("textures/base_light/light1blue.blend.jpg"), Some(OTHER));
        assert_eq!(classify("textures/base_light/cornerlight.glow.tga"), Some(OTHER));
        assert_eq!(classify("models/mapobjects/gratelamp/gratelamp_flare.tga"), Some(OTHER));
        assert_eq!(classify("textures/base_wall/comp3.tga"), Some(PAINTED));
        assert_eq!(classify("textures/base_trim/proto_comp.tga"), Some(METAL));
        // a word inside another one is not the word
        assert_ne!(classify("textures/base_wall/painting.jpg"), Some(METAL));
        // effects, liquids, skies, players: none
        for n in ["textures/sfx/portal_sfx3.tga", "textures/liquids/lavahell.jpg", "textures/skies/x.tga", "models/players/sarge/body.tga", "gfx/2d/a.tga"] {
            assert_eq!(classify(n), None, "{n}");
        }
    }

    #[test]
    fn joints_are_occluded_and_flat_surfaces_are_not() {
        // grey blocks with a dark joint along x = 8
        let mut rgba = Vec::new();
        for i in 0..32 * 32 {
            rgba.extend_from_slice(if i % 32 == 8 { &[40, 40, 40, 255] } else { &[150, 150, 150, 255] });
        }
        let orm = orm_map(&rgba, 32, 32, STONE, true, true);
        let ao = |x: usize| orm[(16 * 32 + x) * 3];
        assert!(ao(8) < 200, "joint {}", ao(8));
        assert!(ao(8) >= ((1.0 - MAX_OCCLUSION) * 255.0) as u8 - 1);
        assert_eq!(ao(24), 255, "open block");
        // without occlusion, and for a flat image, red stays 255
        assert!(orm_map(&rgba, 32, 32, STONE, true, false).chunks(3).all(|p| p[0] == 255));
        let flat: Vec<u8> = [120u8, 120, 120, 255].repeat(32 * 32);
        assert!(orm_map(&flat, 32, 32, STONE, true, true).chunks(3).all(|p| p[0] == 255));
        // lamps' overlays and flares are light
        assert!(is_light("textures/base_light/light1blue.blend.jpg"));
        assert!(is_light("models/mapobjects/gratelamp/gratelamp_flare.tga"));
        assert!(!is_light("textures/gothic_wall/blocks17.jpg"));
    }

    #[test]
    fn rust_is_rust() {
        assert!(rust_coloured(&[140, 70, 30, 255]));
        assert!(!rust_coloured(&[120, 125, 135, 255])); // grey-blue steel
        assert!(!rust_coloured(&[250, 200, 120, 255])); // bright sand
        assert!(!rust_coloured(&[170, 130, 40, 255])); // gold
    }

    #[test]
    fn a_flat_metal_is_smooth_metal_and_its_rust_is_not() {
        let mut rgba = Vec::new();
        for i in 0..16 * 16 {
            rgba.extend_from_slice(if i % 16 < 8 { &[120, 125, 135, 255] } else { &[140, 70, 30, 255] });
        }
        let orm = orm_map(&rgba, 16, 16, METAL, true, true);
        let at = |x: usize, y: usize| &orm[(y * 16 + x) * 3..][..3];
        // inside the steel half, away from the edge: base roughness, metal
        let steel = at(3, 8);
        assert_eq!(steel[2], 255);
        assert!((steel[1] as f32 / 255.0 - METAL.roughness).abs() < 0.03, "{steel:?}");
        let rust = at(12, 8);
        assert_eq!(rust[2], 0);
        assert!(rust[1] as f32 / 255.0 >= 0.8);
    }

    #[test]
    fn a_lamps_glass_is_not_metal() {
        assert!(glowing(&[250, 250, 245, 255]));
        assert!(glowing(&[90, 140, 240, 255])); // a blue lamp
        assert!(!glowing(&[170, 130, 40, 255])); // gold
        let mut rgba = Vec::new();
        for i in 0..16 * 16 {
            rgba.extend_from_slice(if i % 16 < 8 { &[120, 125, 135, 255] } else { &[250, 250, 245, 255] });
        }
        let orm = orm_map(&rgba, 16, 16, METAL, true, true);
        assert_eq!(orm[(8 * 16 + 3) * 3 + 2], 255);
        assert_eq!(orm[(8 * 16 + 12) * 3 + 2], 0);
        // chrome stays chrome where it is bright
        assert_eq!(orm_map(&rgba, 16, 16, SHINY_METAL, true, true)[(8 * 16 + 12) * 3 + 2], 255);
    }

    #[test]
    fn grime_is_rougher() {
        // a noisy stone is rougher than a flat one
        let flat: Vec<u8> = (0..32 * 32).flat_map(|_| [128, 128, 128, 255]).collect();
        let noisy: Vec<u8> = (0..32 * 32).flat_map(|i| { let v = if (i * 7919) % 3 == 0 { 60 } else { 180 }; [v, v, v, 255] }).collect();
        let mean = |orm: &[u8]| orm.chunks(3).map(|p| p[1] as f32).sum::<f32>() / (32.0 * 32.0);
        assert!(mean(&orm_map(&noisy, 32, 32, PAINTED, true, true)) > mean(&orm_map(&flat, 32, 32, PAINTED, true, true)) + 10.0);
    }
}
