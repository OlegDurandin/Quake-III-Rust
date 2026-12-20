//! How far an upscaled image strays from the one it replaces: the
//! upscaled image is box-filtered back to the original size and the two
//! are compared texel by texel (`hires-check`).

/// The differences of an upscaled image from its original.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Diff {
    /// The original's size.
    pub width: usize,
    pub height: usize,
    /// Mean absolute difference of the colour channels, 0..1.
    pub colour: f32,
    /// Mean absolute difference of alpha, 0..1.
    pub alpha: f32,
    /// The upscale's mean luminance less the original's, -1..1: the
    /// upscaler takes bright speckle for noise and wipes it out, which
    /// darkens a noisy texture as a whole.
    pub brightness: f32,
    /// The share of texels with alpha at least 128 (what `alphaFunc
    /// GE128` keeps) in the original and in the upscale (its own texels,
    /// as the game tests them: a bar one texel wide, filtered back, may
    /// average under 128 where its edges fall between texels).
    pub coverage_before: f32,
    pub coverage_after: f32,
}

impl Diff {
    /// One number to sort by, worst highest: colour, alpha and the change
    /// in alpha-test coverage (which shows as holes or solid grates).
    pub fn score(&self) -> f32 {
        self.colour + self.alpha + 2.0 * self.brightness.abs() + 2.0 * (self.coverage_after - self.coverage_before).abs()
    }
}

/// Compares `big` (`bw` x `bh`, RGBA) with `small` (`w` x `h`, RGBA), the
/// big one box-filtered to the small one's size; `None` unless the sizes
/// are a whole multiple of each other, the same both ways.
pub fn compare(small: &[u8], w: usize, h: usize, big: &[u8], bw: usize, bh: usize) -> Option<Diff> {
    if w == 0 || h == 0 || !bw.is_multiple_of(w) || !bh.is_multiple_of(h) || bw / w != bh / h || small.len() < w * h * 4 || big.len() < bw * bh * 4 {
        return None;
    }
    let s = bw / w;
    let inv = 1.0 / (s * s) as f32;
    let (mut colour, mut alpha, mut before, mut after) = (0f64, 0f64, 0usize, 0usize);
    let mut shift = 0f64;
    let lum = |p: [f32; 3]| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0f32; 4];
            for dy in 0..s {
                let row = (y * s + dy) * bw;
                for dx in 0..s {
                    let p = &big[(row + x * s + dx) * 4..][..4];
                    for c in 0..4 {
                        acc[c] += p[c] as f32;
                    }
                    after += (p[3] >= 128) as usize;
                }
            }
            let o = &small[(y * w + x) * 4..][..4];
            colour += (0..3).map(|c| (acc[c] * inv - o[c] as f32).abs() as f64).sum::<f64>() / 3.0;
            shift += (lum([acc[0] * inv, acc[1] * inv, acc[2] * inv]) - lum([o[0] as f32, o[1] as f32, o[2] as f32])) as f64;
            let a = acc[3] * inv;
            alpha += (a - o[3] as f32).abs() as f64;
            before += (o[3] >= 128) as usize;
        }
    }
    let n = (w * h) as f64;
    Some(Diff {
        width: w,
        height: h,
        colour: (colour / n / 255.0) as f32,
        alpha: (alpha / n / 255.0) as f32,
        brightness: (shift / n / 255.0) as f32,
        coverage_before: (before as f64 / n) as f32,
        coverage_after: (after as f64 / (n * (s * s) as f64)) as f32,
    })
}

/// The two images side by side for a look, RGB rows top down: the
/// original enlarged to the upscaled size (nearest texel) on the left,
/// the upscaled one on the right; colour above, alpha (grey) below.
/// Returns (width, height, texels).
pub fn pair(small: &[u8], w: usize, h: usize, big: &[u8], bw: usize, bh: usize) -> (usize, usize, Vec<u8>) {
    let (ow, oh) = (bw * 2, bh * 2);
    let mut out = vec![0u8; ow * oh * 3];
    for y in 0..bh {
        for x in 0..bw {
            let o = &small[((y * h / bh) * w + x * w / bw) * 4..][..4];
            let b = &big[(y * bw + x) * 4..][..4];
            for (px, at) in [(o, x), (b, bw + x)] {
                out[(y * ow + at) * 3..][..3].copy_from_slice(&px[..3]);
                out[((bh + y) * ow + at) * 3..][..3].copy_from_slice(&[px[3]; 3]);
            }
        }
    }
    (ow, oh, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `small` with each texel repeated `s` x `s` times.
    fn blow_up(small: &[u8], w: usize, h: usize, s: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..h * s {
            for x in 0..w * s {
                out.extend_from_slice(&small[((y / s) * w + x / s) * 4..][..4]);
            }
        }
        out
    }

    #[test]
    fn a_faithful_upscale_has_no_error() {
        let small: Vec<u8> = (0..4 * 3 * 4).map(|i| (i * 13 % 256) as u8).collect();
        let d = compare(&small, 4, 3, &blow_up(&small, 4, 3, 4), 16, 12).unwrap();
        assert_eq!((d.colour, d.alpha, d.brightness), (0.0, 0.0, 0.0));
        assert_eq!(d.coverage_before, d.coverage_after);
        assert_eq!(d.score(), 0.0);
    }

    #[test]
    fn lost_alpha_shows() {
        // a grate: half its texels see-through, all of them solid after
        let small: Vec<u8> = (0..16).flat_map(|i| [100, 100, 100, if i % 2 == 0 { 255 } else { 0 }]).collect();
        let mut big = blow_up(&small, 4, 4, 2);
        for p in big.chunks_mut(4) {
            p[3] = 255;
        }
        let d = compare(&small, 4, 4, &big, 8, 8).unwrap();
        assert_eq!(d.colour, 0.0);
        assert!((d.alpha - 0.5).abs() < 1e-6);
        assert_eq!((d.coverage_before, d.coverage_after), (0.5, 1.0));
        assert!(d.score() > 1.0);
    }

    #[test]
    fn darkening_shows() {
        let small = [200u8, 200, 200, 255].repeat(4);
        let big = [100u8, 100, 100, 255].repeat(16);
        let d = compare(&small, 2, 2, &big, 4, 4).unwrap();
        assert!((d.brightness + 100.0 / 255.0).abs() < 1e-3, "{}", d.brightness);
    }

    #[test]
    fn sizes_must_match() {
        assert!(compare(&[0; 16], 2, 2, &[0; 4 * 12], 4, 3).is_none());
    }
}
