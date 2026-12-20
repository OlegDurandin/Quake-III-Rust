//! Bringing an upscaled image back to the colours of its original
//! (`hires-match`). Real-ESRGAN takes the bright speckle of a noisy
//! texture (stone grain, metal grit) for noise and wipes it out, so such
//! textures came out darker as a whole: a fifth of the pack by more than
//! 3% of luminance, the worst by 10%.
//!
//! The fix is one step of back-projection: shrink the upscale to the
//! original's size, take the difference from the original, blur it over
//! [`BLUR`] original texels (the broad colour, not the texel-sized
//! speckle the network rightly smoothed) and add it back enlarged. The
//! network's fine detail stays; the mean colour is the original's.

use crate::gaussian;

/// Sigma, in texels of the original, of the blur of the correction.
pub const BLUR: f32 = 1.0;

/// The RGBA upscale `up` (`bw` x `bh`, a whole multiple `s` of the
/// original `orig`'s `w` x `h`) with its colour corrected towards
/// `orig`'s (see the module docs); alpha is kept. `wrap`: whether the
/// image repeats. `None` unless the sizes are a whole multiple.
pub fn back_project(orig: &[u8], w: usize, h: usize, up: &[u8], bw: usize, bh: usize, wrap: bool) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || !bw.is_multiple_of(w) || !bh.is_multiple_of(h) || bw / w != bh / h || orig.len() < w * h * 4 || up.len() < bw * bh * 4 {
        return None;
    }
    let s = bw / w;
    let inv = 1.0 / (s * s) as f32;
    // the difference of the original from the shrunk upscale, per channel
    let mut diff = [vec![0f32; w * h], vec![0f32; w * h], vec![0f32; w * h]];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0f32; 3];
            for dy in 0..s {
                let row = (y * s + dy) * bw;
                for dx in 0..s {
                    let p = &up[(row + x * s + dx) * 4..][..3];
                    for c in 0..3 {
                        acc[c] += p[c] as f32;
                    }
                }
            }
            for c in 0..3 {
                diff[c][y * w + x] = orig[(y * w + x) * 4 + c] as f32 - acc[c] * inv;
            }
        }
    }
    let diff = diff.map(|d| gaussian(&d, w, h, BLUR, wrap));
    // enlarged bilinearly between the original's texel centres
    let at = |i: isize, n: usize| -> usize { if wrap { i.rem_euclid(n as isize) as usize } else { i.clamp(0, n as isize - 1) as usize } };
    let taps = |n: usize, big: usize| -> Vec<(usize, usize, f32)> {
        (0..big)
            .map(|o| {
                let f = (o as f32 + 0.5) / s as f32 - 0.5;
                let i = f.floor();
                (at(i as isize, n), at(i as isize + 1, n), f - i)
            })
            .collect()
    };
    let (xs, ys) = (taps(w, bw), taps(h, bh));
    let mut out = up[..bw * bh * 4].to_vec();
    for (y, &(y0, y1, fy)) in ys.iter().enumerate() {
        for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
            let p = &mut out[(y * bw + x) * 4..][..3];
            for (c, v) in p.iter_mut().enumerate() {
                let d = &diff[c];
                let top = d[y0 * w + x0] + (d[y0 * w + x1] - d[y0 * w + x0]) * fx;
                let bottom = d[y1 * w + x0] + (d[y1 * w + x1] - d[y1 * w + x0]) * fx;
                *v = (*v as f32 + top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::compare;

    #[test]
    fn a_darkened_upscale_gets_its_brightness_back() {
        // the original: grey with bright speckle; the upscale: the speckle
        // wiped out, a flat darker grey with fine detail of its own
        let (w, h, s) = (16, 16, 4);
        let orig: Vec<u8> = (0..w * h).flat_map(|i| { let v = if i % 5 == 0 { 230 } else { 90 }; [v, v, v, 255] }).collect();
        let up: Vec<u8> = (0..w * h * s * s).flat_map(|i| { let v = 80 + (i % 3) as u8 * 4; [v, v, v, 200] }).collect();
        let before = compare(&orig, w, h, &up, w * s, h * s).unwrap();
        let fixed = back_project(&orig, w, h, &up, w * s, h * s, true).unwrap();
        let after = compare(&orig, w, h, &fixed, w * s, h * s).unwrap();
        assert!(before.brightness < -0.1, "{}", before.brightness);
        assert!(after.brightness.abs() < 0.005, "{}", after.brightness);
        // the alpha and the fine detail stay
        assert!(fixed.chunks(4).all(|p| p[3] == 200));
        assert_ne!(fixed[0], fixed[4]);
    }

    #[test]
    fn a_faithful_upscale_is_left_alone() {
        let orig: Vec<u8> = (0..8 * 8).flat_map(|i| [i as u8 * 3, 100, 50, 255]).collect();
        let mut up = Vec::new();
        for y in 0..16 {
            for x in 0..16 {
                up.extend_from_slice(&orig[((y / 2) * 8 + x / 2) * 4..][..4]);
            }
        }
        assert_eq!(back_project(&orig, 8, 8, &up, 16, 16, true).unwrap(), up);
    }
}
