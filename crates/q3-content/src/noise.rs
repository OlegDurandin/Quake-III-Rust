//! Tileable value noise: a hashed lattice with a period, so a texture made
//! from it repeats without seams. Deterministic (no random state).

/// A 32-bit integer hash (lowbias32, by Chris Wellons, public domain).
pub fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// A hash of lattice point `(x, y)` of `seed`, 0..1.
pub fn lattice(x: i32, y: i32, seed: u32) -> f32 {
    let h = hash((x as u32).wrapping_mul(0x9e37_79b1) ^ hash((y as u32).wrapping_add(seed.wrapping_mul(0x85eb_ca6b))));
    (h >> 8) as f32 / (1u32 << 24) as f32
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Value noise at `(u, v)` (0..1 is one period) with `cells` lattice cells
/// a period, 0..1.
pub fn value(u: f32, v: f32, cells: i32, seed: u32) -> f32 {
    let (x, y) = (u * cells as f32, v * cells as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(x - x0), smooth(y - y0));
    let w = |i: i32| i.rem_euclid(cells);
    let (ix, iy) = (x0 as i32, y0 as i32);
    let a = lattice(w(ix), w(iy), seed);
    let b = lattice(w(ix + 1), w(iy), seed);
    let c = lattice(w(ix), w(iy + 1), seed);
    let d = lattice(w(ix + 1), w(iy + 1), seed);
    let top = a + (b - a) * fx;
    let bottom = c + (d - c) * fx;
    top + (bottom - top) * fy
}

/// Fractal noise: `octaves` of [`value`] from `cells` cells, each twice as
/// fine and half as strong, 0..1.
pub fn fbm(u: f32, v: f32, cells: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut total, mut c) = (0.0, 1.0, 0.0, cells);
    for o in 0..octaves {
        sum += amp * value(u, v, c, seed.wrapping_add(o * 1013));
        total += amp;
        amp *= 0.5;
        c *= 2;
    }
    sum / total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_and_stays_in_range() {
        for i in 0..50 {
            let v = i as f32 / 50.0;
            assert!((value(0.0, v, 8, 3) - value(1.0, v, 8, 3)).abs() < 1e-5);
            assert!((fbm(v, 0.0, 4, 5, 9) - fbm(v, 1.0, 4, 5, 9)).abs() < 1e-5);
            let f = fbm(v, v * 0.7, 4, 5, 9);
            assert!((0.0..=1.0).contains(&f));
        }
    }
}
