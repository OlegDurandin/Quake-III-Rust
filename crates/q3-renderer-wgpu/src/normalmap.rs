//! Generated normal maps for `r_normalMapping` (our extension, wgpu only;
//! see [`crate::lighting`]). Retail textures have none, so one is made at
//! upload from the colour image: its luminance is a height map, a Sobel
//! filter gives the slopes, and the normal is `normalize(-k·dh/ds,
//! -k·dh/dt, 1)` in the texture's (s, t, n) frame with `k` =
//! [`HEIGHT_SCALE`] times `r_normalMapStrength`. The luminance is kept in
//! alpha (the gloss of [`crate::lighting::specular`] when the normal map
//! is bound instead of the colour image). The mip chain averages the
//! normals of the level above and renormalises them.
//!
//! The texels are `Rgba8Snorm`, so a flat normal is exactly (0, 0, 1)
//! after filtering: a flat height map changes nothing.
//!
//! # Which images get one
//!
//! [`wants_normal_map`]: only mipmapped, picmip-able, repeating images
//! whose name is a file (not `*white`, `*lightmap3`, `*dlight`, `*fog`,
//! `*scratch` ...), at least 8x8, and not under:
//!
//! - any name containing `lightmap`;
//! - `gfx/` (2D, HUD, the fx sprites), `menu/`, `ui/`, `fonts/`,
//!   `icons/`, `levelshots/` (2D art; most are `nomipmaps`/`nopicmip`
//!   anyway);
//! - `env/` and `textures/skies/` (sky boxes and cloud layers);
//! - `sprites/` (billboards);
//! - `textures/effects/` (the environment maps of `tcGen environment`).

use q3_renderer::Image;
use q3_renderer::qgl::{GL_CLAMP, GL_CLAMP_TO_EDGE};

/// Texels of height per unit of luminance at `r_normalMapStrength 1`.
pub const HEIGHT_SCALE: f32 = 6.0;

/// Name prefixes without normal maps (lower case).
const SKIPPED_PREFIXES: [&str; 10] =
    ["gfx/", "menu/", "ui/", "fonts/", "icons/", "levelshots/", "env/", "textures/skies/", "sprites/", "textures/effects/"];

/// Whether an image gets a normal map (see the module docs).
pub fn wants_normal_map(image: &Image) -> bool {
    let clamp = matches!(image.wrap_clamp_mode, GL_CLAMP | GL_CLAMP_TO_EDGE);
    wants_normal_map_parts(&image.name, image.mipmap, image.allow_picmip, clamp, image.width, image.height)
}

/// [`wants_normal_map`] from the image's name, flags and size.
pub fn wants_normal_map_parts(name: &str, mipmap: bool, allow_picmip: bool, clamp: bool, width: i32, height: i32) -> bool {
    if !mipmap || !allow_picmip || clamp || width < 8 || height < 8 || name.is_empty() || name.starts_with('*') {
        return false;
    }
    let name = name.to_ascii_lowercase().replace('\\', "/");
    !name.contains("lightmap") && !SKIPPED_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Rec. 601 luminance of an RGBA8 texel, 0..1.
fn luminance(p: &[u8]) -> f32 {
    (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0
}

/// A unit vector or 0..1 value as a snorm8 byte.
fn snorm(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

/// Packs `normal` (unit) and `lum` as one `Rgba8Snorm` texel.
fn texel(normal: [f32; 3], lum: f32) -> [i8; 4] {
    [snorm(normal[0]), snorm(normal[1]), snorm(normal[2]), snorm(lum)]
}

/// The normal map of a `width` x `height` RGBA8 image (wrapping at the
/// edges, as the image repeats), `Rgba8Snorm` texels: xyz the normal in
/// the texture frame (+x along s, +y along t, +z out of the surface), w
/// the luminance.
pub fn generate(rgba: &[u8], width: usize, height: usize, strength: f32) -> Vec<i8> {
    let (w, h) = (width.max(1), height.max(1));
    let mut lum = vec![0f32; w * h];
    par_rows(&mut lum, w, |y, row| {
        for (x, l) in row.iter_mut().enumerate() {
            let i = y * w + x;
            *l = rgba.get(i * 4..i * 4 + 4).map_or(0.0, luminance);
        }
    });
    let at = |x: isize, y: isize| lum[(y.rem_euclid(h as isize) as usize) * w + x.rem_euclid(w as isize) as usize];
    let k = HEIGHT_SCALE * strength;
    let mut out = vec![0i8; w * h * 4];
    par_rows(&mut out, w * 4, |y, row| {
        let y = y as isize;
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let x = x as isize;
            // Sobel: 8 times the slope of a linear ramp
            let gx = (at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)) - (at(x - 1, y - 1) + 2.0 * at(x - 1, y) + at(x - 1, y + 1));
            let gy = (at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)) - (at(x - 1, y - 1) + 2.0 * at(x, y - 1) + at(x + 1, y - 1));
            let n = normalize([-k * gx / 8.0, -k * gy / 8.0, 1.0]);
            px.copy_from_slice(&texel(n, at(x, y)));
        }
    });
    out
}

/// The alpha of an authored material's normal map texel (stage 4):
/// negative, so the shaders tell it from a generated map's luminance
/// (`material` in lit.wgsl decodes it). Dielectrics take -0.02 to -0.49,
/// metals (metallic over a half) -0.51 to -0.98, the roughness along each
/// range: 63 steps each at snorm8's precision.
pub fn material_code(roughness: f32, metallic: f32) -> f32 {
    let r = roughness.clamp(0.0, 1.0);
    -(if metallic > 0.5 { 0.51 } else { 0.02 } + 0.47 * r)
}

/// `(roughness, metallic)` of an alpha `a` < 0 ([`material_code`]), as
/// the shader decodes it; `None` for a generated map's luminance.
pub fn decode_material(a: f32) -> Option<(f32, f32)> {
    if a >= 0.0 {
        return None;
    }
    let c = -a;
    let metal = c > 0.5;
    let r = ((c - if metal { 0.51 } else { 0.02 }) / 0.47).clamp(0.0, 1.0);
    Some((r, if metal { 1.0 } else { 0.0 }))
}

/// The normal map of an image with material maps (stage 4), `Rgba8Snorm`
/// texels as [`generate`]'s: xyz from the authored normal map (glTF's
/// convention, green up the image, so its y is negated into the texture
/// frame's +t), or generated from `rgba` without one; w the
/// [`material_code`] of the ORM map's roughness (green) and metallic
/// (blue), or the luminance without one. All three are `width` x `height`.
pub fn from_material(rgba: &[u8], normal: Option<&[u8]>, orm: Option<&[u8]>, width: usize, height: usize, strength: f32) -> Vec<i8> {
    let (w, h) = (width.max(1), height.max(1));
    let mut out = match normal {
        Some(nm) if nm.len() >= w * h * 4 => {
            let mut out = vec![0i8; w * h * 4];
            par_rows(&mut out, w * 4, |y, row| {
                for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let i = (y * w + x) * 4;
                    let c = |v: u8| v as f32 / 127.5 - 1.0;
                    let n = normalize([c(nm[i]), -c(nm[i + 1]), c(nm[i + 2]).max(0.0)]);
                    px.copy_from_slice(&texel(n, rgba.get(i..i + 4).map_or(0.0, luminance)));
                }
            });
            out
        }
        _ => generate(rgba, w, h, strength),
    };
    if let Some(orm) = orm.filter(|m| m.len() >= w * h * 4) {
        for (px, m) in out.as_chunks_mut::<4>().0.iter_mut().zip(orm.as_chunks::<4>().0) {
            px[3] = snorm(material_code(m[1] as f32 / 255.0, m[2] as f32 / 255.0));
        }
    }
    out
}

/// Fills `out`, rows of `row_len` items, calling `f(row, items)` for each
/// row: in bands on every core when there is much to do (high-resolution
/// textures made normal maps most of a map's load time), else here.
fn par_rows<T: Send>(out: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = out.len() / row_len.max(1);
    let threads = if out.len() < 256 * 256 { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()) };
    let band = rows.div_ceil(threads).max(1);
    let f = &f;
    std::thread::scope(|s| {
        for (i, chunk) in out.chunks_mut(band * row_len.max(1)).enumerate() {
            let mut run = move || {
                for (j, row) in chunk.chunks_mut(row_len.max(1)).enumerate() {
                    f(i * band + j, row);
                }
            };
            if threads == 1 {
                run();
            } else {
                s.spawn(run);
            }
        }
    });
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 0.0, 1.0] }
}

/// The next mip of a normal map: each texel of the `nw` x `nh` level
/// averages its (up to) 2x2 texels of the `w` x `h` level above, the
/// normal renormalised.
pub fn downsample(level: &[i8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<i8> {
    let (nw, nh) = (nw.max(1), nh.max(1));
    let (sx, sy) = ((w / nw).max(1), (h / nh).max(1));
    let mut out = vec![0i8; nw * nh * 4];
    par_rows(&mut out, nw * 4, |y, row| {
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let mut acc = [0f32; 4];
            let mut n = 0.0;
            for dy in 0..sy {
                for dx in 0..sx {
                    let (qx, qy) = ((x * sx + dx).min(w - 1), (y * sy + dy).min(h - 1));
                    let p = &level[(qy * w + qx) * 4..][..4];
                    for c in 0..4 {
                        acc[c] += p[c] as f32 / 127.0;
                    }
                    n += 1.0;
                }
            }
            let nrm = normalize([acc[0], acc[1], acc[2]]);
            px.copy_from_slice(&texel(nrm, acc[3] / n));
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let g = f(x, y);
                v.extend_from_slice(&[g, g, g, 255]);
            }
        }
        v
    }

    fn decode(t: &[i8]) -> [f32; 3] {
        [t[0] as f32 / 127.0, t[1] as f32 / 127.0, t[2] as f32 / 127.0]
    }

    #[test]
    fn flat_is_straight_up() {
        let n = generate(&grey(16, 16, |_, _| 90), 16, 16, 1.0);
        for t in n.chunks_exact(4) {
            assert_eq!(&t[..3], &[0, 0, 127]);
            assert_eq!(t[3], snorm(90.0 / 255.0));
        }
        let m = downsample(&n, 16, 16, 8, 8);
        assert!(m.chunks_exact(4).all(|t| t[..3] == [0, 0, 127]));
    }

    #[test]
    fn ramp_tilts_as_expected() {
        // luminance rising by 4/255 per texel along s (a 64-wide ramp
        // wraps at the edges; look at the middle)
        let (w, h) = (64, 8);
        let rgba = grey(w, h, |x, _| (x * 4) as u8);
        for strength in [1.0, 2.0] {
            let n = generate(&rgba, w, h, strength);
            let t = &n[(4 * w + 32) * 4..][..4];
            let slope = HEIGHT_SCALE * strength * 4.0 / 255.0;
            let expect = normalize([-slope, 0.0, 1.0]);
            let got = decode(t);
            for c in 0..3 {
                assert!((got[c] - expect[c]).abs() < 1.5 / 127.0, "strength {strength}: {got:?} vs {expect:?}");
            }
            // tilted away from the rising side, none along t
            assert!(got[0] < 0.0 && t[1] == 0);
        }
        // a ramp along t tilts along -y
        let n = generate(&grey(8, 64, |_, y| (y * 4) as u8), 8, 64, 1.0);
        let t = &n[(32 * 8 + 4) * 4..][..4];
        assert!(t[0] == 0 && t[1] < 0);
    }

    #[test]
    fn mips_average_and_renormalise() {
        let mut level = Vec::new();
        // two texels tilted +x and -x average to straight up
        for x in 0..4 {
            let n = if x % 2 == 0 { normalize([0.5, 0.0, 1.0]) } else { normalize([-0.5, 0.0, 1.0]) };
            level.extend_from_slice(&texel(n, 0.5));
        }
        let m = downsample(&level, 2, 2, 1, 1);
        assert_eq!(&m[..3], &[0, 0, 127]);
        assert_eq!(m[3], snorm(0.5));
        // non-square levels
        assert_eq!(downsample(&level, 4, 1, 2, 1).len(), 8);
    }

    #[test]
    fn skip_list() {
        let ok = |name: &str| wants_normal_map_parts(name, true, true, false, 64, 64);
        assert!(ok("textures/gothic_wall/iron01_e.tga"));
        assert!(ok("models/players/sarge/body.tga"));
        assert!(!ok("*lightmap0"));
        assert!(!ok("*white"));
        assert!(!ok("maps/foo/lightmap_3.tga"));
        assert!(!ok("gfx/2d/crosshaira.tga"));
        assert!(!ok("menu/art/back_0.tga"));
        assert!(!ok("env/space1_up.tga"));
        assert!(!ok("textures/skies/inteldimclouds.tga"));
        assert!(!ok("Sprites/plasmaa.tga"));
        assert!(!ok("textures/effects/tinfx.tga"));
        assert!(!wants_normal_map_parts("textures/a/b.tga", false, true, false, 64, 64));
        assert!(!wants_normal_map_parts("textures/a/b.tga", true, false, false, 64, 64));
        assert!(!wants_normal_map_parts("textures/a/b.tga", true, true, true, 64, 64));
        assert!(!wants_normal_map_parts("textures/a/b.tga", true, true, false, 4, 64));
    }

    #[test]
    fn material_codes_round_trip() {
        for metal in [0.0, 1.0] {
            for r in [0.0, 0.3, 0.7, 1.0] {
                let a = snorm(material_code(r, metal)) as f32 / 127.0;
                let (dr, dm) = decode_material(a).unwrap();
                assert_eq!(dm, metal);
                assert!((dr - r).abs() < 1.0 / 50.0, "{r} {metal}: {dr}");
            }
        }
        // a generated map's luminance, even black, is no material
        assert_eq!(decode_material(0.0), None);
        assert_eq!(decode_material(0.6), None);
    }

    /// An authored normal map (glTF's convention) of a height field gives
    /// the normals the generator makes from the same height field.
    #[test]
    fn authored_normals_match_the_generated_frame() {
        let (w, h) = (16, 16);
        // a ramp rising along +s and along +t (down the image)
        let height = |x: usize, y: usize| (x + y) as f32 / 32.0;
        let mut grey = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let v = (height(x % 8, y % 8) * 255.0) as u8;
                grey[(y * w + x) * 4..][..4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let generated = generate(&grey, w, h, 1.0);
        let g = &generated[(4 * w + 4) * 4..][..4];
        // the generated normal leans against the slope: -x, -t
        assert!(g[0] < 0 && g[1] < 0 && g[2] > 0, "{g:?}");
        // glTF's normal map of the same surface: red -x, green up the
        // image, which is +t's opposite, so the slope down the image
        // leans the normal up the image: green above the middle
        let px = [(-0.3f32 * 127.5 + 127.5) as u8, (0.3f32 * 127.5 + 127.5) as u8, 230, 255];
        let nm: Vec<u8> = px.iter().copied().cycle().take(w * h * 4).collect();
        let m = from_material(&grey, Some(&nm), None, w, h, 1.0);
        assert!(m[0] < 0 && m[1] < 0 && m[2] > 0, "{:?}", &m[..4]);
        // the luminance stays in w without an ORM map
        assert!(m[3] >= 0);
    }

    #[test]
    fn orm_sets_the_material() {
        let rgba = vec![200u8; 4 * 4 * 4];
        let orm: Vec<u8> = [255u8, 128, 255, 255].iter().copied().cycle().take(64).collect();
        let m = from_material(&rgba, None, Some(&orm), 4, 4, 1.0);
        let (r, metal) = decode_material(m[3] as f32 / 127.0).unwrap();
        assert_eq!(metal, 1.0);
        assert!((r - 0.5).abs() < 0.03, "{r}");
        // generated normals of a flat image: straight out
        assert_eq!(&m[..3], &[0, 0, 127]);
    }

}
