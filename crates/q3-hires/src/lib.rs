//! Tools for the local high-resolution texture packs (see
//! `tools/upscale/README.md`): normal maps made from the upscaled
//! textures, written next to them as `<stem>_n.tga`, the material maps
//! the renderer loads ([`q3_renderer::tr_image::material_map_names`]).
//!
//! # The normal maps
//!
//! The renderer can make a normal map itself at upload (`r_normalMapping`,
//! `q3_renderer_wgpu::normalmap`): luminance as height, a 3x3 Sobel
//! filter. On a 4x upscaled texture that sees only the finest detail,
//! which is mostly the upscaler's own noise, and a large dark area slopes
//! the whole surface. [`normal_map`] does better, with time it does not
//! have at load:
//!
//! - The height is a band-pass of the luminance: differences of Gaussian
//!   blurs one octave apart ([`OCTAVES`]), each band weighted. The finest
//!   band (under one texel of the retail image) is mostly noise and weak;
//!   the bands of the retail texels up to a few of them (rivets, cracks,
//!   brick joints, panel edges) are strong; what is broader than
//!   [`OCTAVES`] is albedo, not shape, and is dropped.
//! - The slope per texel is scaled by the upscale factor, so a map is as
//!   deep in the world as the renderer's at the retail size.
//! - Steep slopes are compressed ([`MAX_SLOPE`]), so no texel faces away.
//! - World textures repeat, so the blurs wrap around; model skins are
//!   atlases, so they clamp at the edges.

pub mod check;
pub mod matching;
pub mod materials;
pub mod pack;
pub mod zip;

use q3_renderer::tr_image::material_map_names;

/// The bands of the height: the blur radius (sigma, in texels of the
/// retail image) at the coarse end of each, and its weight. A band runs
/// from the previous one's sigma (the first from the image itself).
pub const OCTAVES: [(f32, f32); 6] = [(0.25, 0.25), (0.5, 0.6), (1.0, 1.0), (2.0, 1.1), (4.0, 1.0), (8.0, 0.7)];

/// The height, in texels of the retail image, of a unit of the band-passed
/// luminance at strength 1: the renderer's `HEIGHT_SCALE`.
pub const DEPTH: f32 = 6.0;

/// The steepest slope kept: steeper ones are compressed towards it.
pub const MAX_SLOPE: f32 = 2.5;

/// Name prefixes (lower case) of images that get no normal map, as the
/// renderer's `wants_normal_map`: sky boxes, cloud layers, environment
/// maps.
const SKIPPED_PREFIXES: [&str; 3] = ["env/", "textures/skies/", "textures/effects/"];

/// Whether image `name` (lower case) gets a normal map: a world texture
/// or model skin, not a sky, an environment map or a light map.
pub fn wants_normals(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    (name.starts_with("textures/") || name.starts_with("models/"))
        && (name.ends_with(".tga") || name.ends_with(".jpg"))
        && !name.contains("lightmap")
        && !name.ends_with("_n.tga")
        && !name.ends_with("_orm.tga")
        && !SKIPPED_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// The name of the normal map of image `name`: `<stem>_n.tga`.
pub fn normal_name(name: &str) -> String {
    let [n, _] = material_map_names(name);
    n
}

/// Whether image `name` repeats: world textures do; model skins, sky
/// boxes and 2D art (menus, HUD, icons, sprites) don't.
pub fn wraps(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("textures/")
}

/// The settings of [`normal_map`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// How many times larger the image is than the retail one.
    pub scale: f32,
    /// A factor on [`DEPTH`].
    pub strength: f32,
    /// Whether the image repeats (else its edges clamp).
    pub wrap: bool,
}

/// Rec. 601 luminance of an RGBA8 texel, 0..1, as the renderer's.
fn luminance(p: &[u8]) -> f32 {
    (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0
}

/// Index `i` of a row or column `n` long: wrapped or clamped.
fn edge(i: isize, n: usize, wrap: bool) -> usize {
    if wrap { i.rem_euclid(n as isize) as usize } else { i.clamp(0, n as isize - 1) as usize }
}

/// `count` lines of `n` items of a field: item `j` of line `k` at
/// `k * line + j * step`.
#[derive(Clone, Copy)]
struct Lines {
    n: usize,
    count: usize,
    line: usize,
    step: usize,
}

/// One box blur of radius `r` along each of `lines`: a running sum over
/// the `2r + 1` items around each.
fn box_lines(src: &[f32], dst: &mut [f32], lines: Lines, r: usize, wrap: bool) {
    let Lines { n, count, line, step } = lines;
    let inv = 1.0 / (2 * r + 1) as f32;
    for k in 0..count {
        let at = |j: isize| src[k * line + edge(j, n, wrap) * step];
        let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for j in 0..n {
            dst[k * line + j * step] = sum * inv;
            let j = j as isize;
            sum += at(j + r as isize + 1) - at(j - r as isize);
        }
    }
}

/// `field` (`w` x `h`) blurred with a Gaussian of `sigma` texels: three
/// box blurs each way, whose radii make up its variance.
pub fn gaussian(field: &[f32], w: usize, h: usize, sigma: f32, wrap: bool) -> Vec<f32> {
    // three boxes of radius r have the variance of 3 * ((2r+1)^2 - 1) / 12
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize;
    let mut a = field.to_vec();
    if r == 0 {
        return a;
    }
    let mut b = vec![0f32; a.len()];
    for _ in 0..3 {
        box_lines(&a, &mut b, Lines { n: w, count: h, line: w, step: 1 }, r, wrap);
        std::mem::swap(&mut a, &mut b);
    }
    for _ in 0..3 {
        box_lines(&a, &mut b, Lines { n: h, count: w, line: 1, step: w }, r, wrap);
        std::mem::swap(&mut a, &mut b);
    }
    a
}

/// The height field of an RGBA8 image (`w` x `h`, rows top down): the
/// weighted bands of its luminance ([`OCTAVES`]), in units of luminance.
pub fn height(rgba: &[u8], w: usize, h: usize, p: &Params) -> Vec<f32> {
    let lum: Vec<f32> = rgba.as_chunks::<4>().0.iter().take(w * h).map(|p| luminance(p)).collect();
    let mut out = vec![0f32; w * h];
    let (mut fine, mut blur) = (lum, 0f32);
    for &(sigma, weight) in &OCTAVES {
        // blurs add up their variances
        let coarse = gaussian(&fine, w, h, (sigma * sigma - blur * blur).max(0.0).sqrt() * p.scale, p.wrap);
        for ((o, f), c) in out.iter_mut().zip(&fine).zip(&coarse) {
            *o += weight * (f - c);
        }
        (fine, blur) = (coarse, sigma);
    }
    out
}

/// Compresses a slope towards [`MAX_SLOPE`]: about `s` when gentle.
fn soft(s: f32) -> f32 {
    s / (1.0 + (s / MAX_SLOPE).powi(2)).sqrt()
}

/// The tangent-space normal map of an RGBA8 image (`w` x `h`, rows top
/// down) in glTF's convention: RGB, x in red along +s, y in green up the
/// image, z in blue, each -1..1 as 0..255.
pub fn normal_map(rgba: &[u8], w: usize, h: usize, p: &Params) -> Vec<u8> {
    let hf = height(rgba, w, h, p);
    // texels of height per unit, in texels of this image
    let k = DEPTH * p.strength * p.scale;
    let at = |x: isize, y: isize| hf[edge(y, h, p.wrap) * w + edge(x, w, p.wrap)];
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h as isize {
        for x in 0..w as isize {
            // the slope along +s (right) and +t (down)
            let ds = soft(k * (at(x + 1, y) - at(x - 1, y)) * 0.5);
            let dt = soft(k * (at(x, y + 1) - at(x, y - 1)) * 0.5);
            // the normal leans against the slope, (-ds, -dt, 1) in
            // (s, t, n); glTF's green is up the image, against +t
            let l = (ds * ds + dt * dt + 1.0).sqrt();
            let enc = |v: f32| ((v / l * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            out.extend_from_slice(&[enc(-ds), enc(dt), enc(1.0)]);
        }
    }
    out
}

/// A normal map ([`normal_map`]'s RGB rows) shrunk `f` times each way:
/// the normals of each `f` x `f` block averaged and renormalised, so the
/// bumps finer than the new texels still tilt the light on average (as
/// a mip level does). Returns the map and its size; the map as it was
/// unless `f` > 1 divides both sides.
pub fn shrink_normals(rgb: &[u8], w: usize, h: usize, f: usize) -> (Vec<u8>, usize, usize) {
    if f <= 1 || !w.is_multiple_of(f) || !h.is_multiple_of(f) {
        return (rgb[..w * h * 3].to_vec(), w, h);
    }
    let (sw, sh) = (w / f, h / f);
    let dec = |v: u8| v as f32 / 127.5 - 1.0;
    let mut out = Vec::with_capacity(sw * sh * 3);
    for y in 0..sh {
        for x in 0..sw {
            let mut n = [0f32; 3];
            for dy in 0..f {
                for dx in 0..f {
                    let p = &rgb[((y * f + dy) * w + x * f + dx) * 3..][..3];
                    for c in 0..3 {
                        n[c] += dec(p[c]);
                    }
                }
            }
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            out.extend(n.map(|v| ((v / l * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8));
        }
    }
    (out, sw, sh)
}

/// An uncompressed 32-bit TGA of RGBA rows top down, written bottom up
/// as retail's.
pub fn tga32(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    out.extend_from_slice(&(w as u16).to_le_bytes());
    out.extend_from_slice(&(h as u16).to_le_bytes());
    out.extend_from_slice(&[32, 8]);
    out.reserve(w * h * 4);
    for row in rgba.chunks_exact(w * 4).take(h).rev() {
        for p in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    out
}

/// An uncompressed 24-bit TGA of RGB rows top down, written bottom up as
/// retail's (the game's loader ignores the top-down flag).
pub fn tga24(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    out.extend_from_slice(&(w as u16).to_le_bytes());
    out.extend_from_slice(&(h as u16).to_le_bytes());
    out.extend_from_slice(&[24, 0]);
    out.reserve(w * h * 3);
    for row in rgb.chunks_exact(w * 3).take(h).rev() {
        for p in row.as_chunks::<3>().0 {
            out.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let g = f(x, y);
                v.extend_from_slice(&[g, g, g, 255]);
            }
        }
        v
    }

    const P: Params = Params { scale: 4.0, strength: 1.0, wrap: true };

    #[test]
    fn names() {
        assert!(wants_normals("textures/base_wall/metalfloor_wall_10.tga"));
        assert!(wants_normals("models/weapons2/rocketl/rocketl.jpg"));
        assert!(!wants_normals("textures/skies/inteldimclouds.tga"));
        assert!(!wants_normals("env/xen.tga"));
        assert!(!wants_normals("textures/effects/envmap.tga"));
        assert!(!wants_normals("gfx/2d/crosshaira.tga"));
        assert!(!wants_normals("textures/base_wall/foo_n.tga"));
        assert_eq!(normal_name("textures/base_wall/foo.jpg"), "textures/base_wall/foo_n.tga");
        assert!(wraps("textures/a/b.tga") && !wraps("models/a/b.tga") && !wraps("gfx/2d/bigchars.tga") && !wraps("env/xen_rt.tga"));
    }

    #[test]
    fn gaussian_keeps_the_mean_and_flat_fields() {
        let f: Vec<f32> = (0..64 * 32).map(|i| ((i * 37) % 11) as f32).collect();
        let g = gaussian(&f, 64, 32, 3.0, true);
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        assert!((mean(&f) - mean(&g)).abs() < 1e-3);
        let flat = gaussian(&vec![0.5; 100], 10, 10, 2.0, false);
        assert!(flat.iter().all(|v| (v - 0.5).abs() < 1e-6));
    }

    #[test]
    fn a_flat_image_is_flat() {
        let n = normal_map(&image(32, 32, |_, _| 90), 32, 32, &P);
        assert!(n.as_chunks::<3>().0.iter().all(|p| *p == [128, 128, 255]));
    }

    #[test]
    fn bumps_lean_away_from_their_top() {
        // a bright bump in the middle: right of it the surface falls
        // to the right (normal leans right, red up), below it falls down
        // the image (normal leans down, green down)
        let (w, h) = (64, 64);
        let rgba = image(w, h, |x, y| {
            let d = ((x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2)).sqrt();
            (255.0 * (-d * d / 50.0).exp()) as u8
        });
        let n = normal_map(&rgba, w, h, &P);
        let px = |x: usize, y: usize| &n[(y * w + x) * 3..][..3];
        assert!(px(38, 32)[0] > 140, "{:?}", px(38, 32));
        assert!(px(26, 32)[0] < 116);
        assert!(px(32, 38)[1] < 116);
        assert!(px(32, 26)[1] > 140);
        assert!(n.as_chunks::<3>().0.iter().all(|p| p[2] >= 128));
    }

    #[test]
    fn wrapping_has_no_seam() {
        // two halves have a step in the middle and, wrapped, one at the
        // edge too: wrapped, the edge columns slope as much as the middle
        // ones; clamped, much less
        let (w, h) = (32, 8);
        let rgba = image(w, h, |x, _| if x < w / 2 { 200 } else { 60 });
        let wrapped = normal_map(&rgba, w, h, &P);
        let clamped = normal_map(&rgba, w, h, &Params { wrap: false, ..P });
        let lean = |n: &[u8], x: usize| (n[x * 3] as i32 - 128).abs();
        assert!(lean(&wrapped, 0) > 40 && lean(&wrapped, w - 1) > 40, "{} {}", lean(&wrapped, 0), lean(&wrapped, w - 1));
        assert!((lean(&wrapped, 0) - lean(&wrapped, w / 2)).abs() < 4);
        assert!(lean(&clamped, 0) * 3 < lean(&wrapped, 0), "{}", lean(&clamped, 0));
    }

    #[test]
    fn shrinking_keeps_the_mean_tilt() {
        // a 2x2 block of a flat and a tilted normal, twice each
        let up = [128u8, 128, 255];
        let tilted = [218u8, 128, 218];
        let rgb: Vec<u8> = [up, tilted, tilted, up].concat();
        let (n, w, h) = shrink_normals(&rgb, 2, 2, 2);
        assert_eq!((w, h), (1, 1));
        assert!(n[0] > 160 && n[0] < 218, "{n:?}");
        assert_eq!(n[1], 128);
        // an odd size is left as it is
        assert_eq!(shrink_normals(&[1, 2, 3], 1, 1, 2), (vec![1, 2, 3], 1, 1));
    }

    #[test]
    fn tga_round_trip() {
        let rgb: Vec<u8> = (0..5 * 3 * 3).map(|i| i as u8 * 5).collect();
        let pic = q3_renderer::tr_image_tga::load_tga("t", &tga24(&rgb, 5, 3)).unwrap();
        assert_eq!((pic.width, pic.height), (5, 3));
        let back: Vec<u8> = pic.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        assert_eq!(back, rgb);
    }
}
