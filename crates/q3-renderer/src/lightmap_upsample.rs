//! Smooth lightmaps (our extension): lightmap pages enlarged at map load
//! with a cubic B-spline, for a back end that asks
//! ([`crate::Backend::lightmap_scale`]).
//!
//! Retail lightmaps hold one texel per 16 units, and bilinear filtering
//! shows the grid: static shadow edges step along it, and light pools and
//! shaded columns crease at every texel where the slope of the light
//! changes. The cubic B-spline's slope is continuous. Evaluated here at
//! `scale` times the texel density and then read bilinearly as before,
//! it gives smooth gradients and rounded shadow edges at no cost per
//! frame: the creases left are `scale` times smaller.
//!
//! q3map packs the surfaces' lightmap blocks edge to edge, so the filter
//! reads only texels of the block it is in (clamped to the block's edge):
//! a surface never takes in the light of its neighbour on the page. The
//! surfaces' lightmap coordinates stay as they are; a texel centre of the
//! old page lies `scale / 2` texels inside its block on the new one, so
//! the bilinear read at a block's outer coordinates stays inside it too.

/// The side of an input page (`LIGHTMAP_SIZE`).
pub const PAGE: usize = 128;

/// A surface's lightmap block: `x, y, w, h` in texels of its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Block {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// The cubic B-spline weights of the four texels around a point `f`
/// (0..1) past the texel centre below it.
pub fn weights(f: f32) -> [f32; 4] {
    let (f2, f3) = (f * f, f * f * f);
    [
        (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0,
        (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0,
        (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0,
        f3 / 6.0,
    ]
}

/// Along one axis: for each of the `scale` new texels over old texel
/// `k`, the four old texels it reads (clamped to `lo..lo + len`) and
/// their weights.
fn taps(k: usize, sub: usize, scale: usize, lo: usize, len: usize) -> ([usize; 4], [f32; 4]) {
    // the new texel's centre, in old texels from old texel k's centre
    let p = (sub as f32 + 0.5) / scale as f32 - 0.5;
    let base = k as isize + p.floor() as isize;
    let w = weights(p - p.floor());
    let clamp = |i: isize| i.clamp(lo as isize, (lo + len - 1) as isize) as usize;
    ([clamp(base - 1), clamp(base), clamp(base + 1), clamp(base + 2)], w)
}

/// `rgba`, a `PAGE`x`PAGE` RGBA lightmap page, enlarged `scale` times
/// with the B-spline, each texel of `blocks` filtered within its block
/// (texels in no block, within the page). Alpha is kept opaque.
pub fn upsample(rgba: &[u8], blocks: &[Block], scale: usize) -> Vec<u8> {
    // which block each old texel belongs to; a later block over an
    // earlier one wins (q3map writes no overlaps)
    let whole = Block { x: 0, y: 0, w: PAGE, h: PAGE };
    let mut owner = vec![whole; PAGE * PAGE];
    for b in blocks {
        if b.w == 0 || b.h == 0 || b.x + b.w > PAGE || b.y + b.h > PAGE {
            continue;
        }
        for y in b.y..b.y + b.h {
            owner[y * PAGE + b.x..y * PAGE + b.x + b.w].fill(*b);
        }
    }
    let size = PAGE * scale;
    let mut out = vec![255u8; size * size * 4];
    for ky in 0..PAGE {
        for kx in 0..PAGE {
            let b = owner[ky * PAGE + kx];
            for sy in 0..scale {
                let (ys, wy) = taps(ky, sy, scale, b.y, b.h);
                for sx in 0..scale {
                    let (xs, wx) = taps(kx, sx, scale, b.x, b.w);
                    let mut c = [0f32; 3];
                    for (j, &y) in ys.iter().enumerate() {
                        for (i, &x) in xs.iter().enumerate() {
                            let w = wy[j] * wx[i];
                            let t = &rgba[(y * PAGE + x) * 4..];
                            for ch in 0..3 {
                                c[ch] += w * t[ch] as f32;
                            }
                        }
                    }
                    let o = ((ky * scale + sy) * size + kx * scale + sx) * 4;
                    for ch in 0..3 {
                        out[o + ch] = c[ch].round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let mut p = vec![255u8; PAGE * PAGE * 4];
        for y in 0..PAGE {
            for x in 0..PAGE {
                p[(y * PAGE + x) * 4..(y * PAGE + x) * 4 + 3].copy_from_slice(&f(x, y));
            }
        }
        p
    }

    fn at(out: &[u8], scale: usize, x: usize, y: usize) -> [u8; 4] {
        let o = (y * PAGE * scale + x) * 4;
        out[o..o + 4].try_into().unwrap()
    }

    #[test]
    fn weights_sum_to_one_and_are_positive() {
        for k in 0..=20 {
            let w = weights(k as f32 / 20.0);
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-6);
            assert!(w.iter().all(|&v| v >= 0.0));
        }
    }

    /// Flat light stays flat and a ramp stays a ramp (inside a block):
    /// no ringing, nothing out of range.
    #[test]
    fn flat_and_linear_light_survive() {
        let flat = upsample(&page(|_, _| [100, 150, 200]), &[], 4);
        assert!(flat.as_chunks::<4>().0.iter().all(|t| *t == [100, 150, 200, 255]));
        let ramp = upsample(&page(|x, _| [(x * 2) as u8, 0, 0]), &[], 4);
        // new texel X's centre is old coordinate (X + 0.5) / 4, i.e.
        // (X + 0.5) / 4 - 0.5 texels past old texel 0's centre
        for x in 8..400 {
            let want = 2.0 * ((x as f32 + 0.5) / 4.0 - 0.5);
            assert!((at(&ramp, 4, x, 7)[0] as f32 - want).abs() <= 0.5, "{x}");
        }
    }

    /// A block takes in nothing of its neighbour on the page.
    #[test]
    fn blocks_do_not_bleed() {
        let a = Block { x: 0, y: 0, w: 8, h: 8 };
        let b = Block { x: 8, y: 0, w: 8, h: 8 };
        let p = page(|x, _| if x < 8 { [0, 0, 0] } else { [255, 255, 255] });
        let out = upsample(&p, &[a, b], 4);
        for y in 0..32 {
            for x in 0..32 {
                assert_eq!(at(&out, 4, x, y)[..3], [0, 0, 0]);
                assert_eq!(at(&out, 4, 32 + x, y)[..3], [255, 255, 255]);
            }
        }
        // without the blocks the step is smoothed across
        let smooth = upsample(&p, &[], 4);
        assert!(at(&smooth, 4, 31, 0)[0] > 0 && at(&smooth, 4, 32, 0)[0] < 255);
    }
}
