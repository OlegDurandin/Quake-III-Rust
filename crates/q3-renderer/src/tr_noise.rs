//! Perlin-style noise for `GF_NOISE` waveforms. Port of `tr_noise.c`.
//! Group A.

use crate::TrRenderer;

/// `NOISE_SIZE`.
pub const NOISE_SIZE: usize = 256;
/// `NOISE_MASK`.
pub const NOISE_MASK: usize = NOISE_SIZE - 1;

/// `RAND_MAX` of the MSVC C library.
const MSVC_RAND_MAX: i32 = 0x7fff;

/// The C library `rand()` of the retail Windows build (MSVC's LCG), so the
/// noise tables match retail 1.32 exactly: `seed = seed * 214013 +
/// 2531011; return (seed >> 16) & 0x7fff`.
#[derive(Debug, Clone, Copy)]
struct MsvcRand(u32);

impl MsvcRand {
    /// `srand(seed)`.
    fn new(seed: u32) -> Self {
        MsvcRand(seed)
    }

    /// `rand()`.
    fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.0 >> 16) & 0x7fff) as i32
    }
}

/// The tables of tr_noise.c (`s_noise_table`, `s_noise_perm`).
#[derive(Debug, Clone, PartialEq)]
pub struct NoiseModState {
    pub noise_table: [f32; NOISE_SIZE],
    pub noise_perm: [i32; NOISE_SIZE],
}

impl Default for NoiseModState {
    fn default() -> Self {
        NoiseModState {
            noise_table: [0.0; NOISE_SIZE],
            noise_perm: [0; NOISE_SIZE],
        }
    }
}

/// `LERP( a, b, w )` of tr_noise.c (float math).
#[inline]
fn lerp(a: f32, b: f32, w: f32) -> f32 {
    a * (1.0 - w) + b * w
}

impl NoiseModState {
    /// `R_NoiseInit`. C seeds `srand(1001)` and uses the C library
    /// `rand()`, so the tables depend on the platform's generator. This
    /// uses the MSVC LCG (`RAND_MAX` 0x7fff) of the retail Windows build,
    /// so `GF_NOISE` waveforms match retail 1.32 bit for bit.
    pub fn init(&mut self) {
        let mut rng = MsvcRand::new(1001);
        for i in 0..NOISE_SIZE {
            // (rand() / (float)RAND_MAX) is float; "* 2.0 - 1.0" is double
            let r = rng.next() as f32 / MSVC_RAND_MAX as f32;
            self.noise_table[i] = (r as f64 * 2.0 - 1.0) as f32;
            // (unsigned char)(rand() / (float)RAND_MAX * 255), float math
            let p = rng.next() as f32 / MSVC_RAND_MAX as f32 * 255.0;
            self.noise_perm[i] = p as i32 as u8 as i32;
        }
    }

    /// `VAL( a )`.
    #[inline]
    fn val(&self, a: i32) -> i32 {
        self.noise_perm[(a as usize) & NOISE_MASK]
    }

    /// `GetNoiseValue`: `INDEX( x, y, z, t )` into the noise table.
    #[inline]
    fn get_noise_value(&self, x: i32, y: i32, z: i32, t: i32) -> f32 {
        let index = self.val(
            x.wrapping_add(self.val(y.wrapping_add(self.val(z.wrapping_add(self.val(t)))))),
        );
        self.noise_table[index as usize & NOISE_MASK]
    }

    /// `R_NoiseGet4f`.
    pub fn get4f(&self, x: f32, y: f32, z: f32, t: f32) -> f32 {
        // (int)floor(x) is done in double in C; exact for floats
        let ix = (x as f64).floor() as i32;
        let fx = x - ix as f32;
        let iy = (y as f64).floor() as i32;
        let fy = y - iy as f32;
        let iz = (z as f64).floor() as i32;
        let fz = z - iz as f32;
        let it = (t as f64).floor() as i32;
        let ft = t - it as f32;

        let mut value = [0.0f32; 2];
        for (i, v) in value.iter_mut().enumerate() {
            let ti = it.wrapping_add(i as i32);
            let front = [
                self.get_noise_value(ix, iy, iz, ti),
                self.get_noise_value(ix.wrapping_add(1), iy, iz, ti),
                self.get_noise_value(ix, iy.wrapping_add(1), iz, ti),
                self.get_noise_value(ix.wrapping_add(1), iy.wrapping_add(1), iz, ti),
            ];
            let back = [
                self.get_noise_value(ix, iy, iz.wrapping_add(1), ti),
                self.get_noise_value(ix.wrapping_add(1), iy, iz.wrapping_add(1), ti),
                self.get_noise_value(ix, iy.wrapping_add(1), iz.wrapping_add(1), ti),
                self.get_noise_value(ix.wrapping_add(1), iy.wrapping_add(1), iz.wrapping_add(1), ti),
            ];
            let fvalue = lerp(lerp(front[0], front[1], fx), lerp(front[2], front[3], fx), fy);
            let bvalue = lerp(lerp(back[0], back[1], fx), lerp(back[2], back[3], fx), fy);
            *v = lerp(fvalue, bvalue, fz);
        }
        lerp(value[0], value[1], ft)
    }
}

impl TrRenderer {
    /// `R_NoiseGet4f` on the renderer's tables.
    pub fn r_noise_get4f(&self, x: f32, y: f32, z: f32, t: f32) -> f32 {
        self.noise.get4f(x, y, z, t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msvc_rand_sequence() {
        // srand(1); rand() x3 with the MSVC CRT
        let mut r = MsvcRand::new(1);
        assert_eq!([r.next(), r.next(), r.next()], [41, 18467, 6334]);
    }

    #[test]
    fn noise_is_deterministic_and_bounded() {
        let mut n = NoiseModState::default();
        n.init();
        assert!(n.noise_table.iter().all(|v| (-1.0..=1.0).contains(v)));
        assert!(n.noise_perm.iter().all(|p| (0..=255).contains(p)));
        let mut m = NoiseModState::default();
        m.init();
        assert_eq!(n, m);
        // at integer lattice points the noise is a table value
        let v = n.get4f(1.0, 2.0, 3.0, 4.0);
        assert_eq!(v, n.get_noise_value(1, 2, 3, 4));
        for i in 0..100 {
            let f = i as f32 * 0.37;
            let v = n.get4f(f, -f, f * 0.5, f * 2.0);
            assert!((-1.0..=1.0).contains(&v));
        }
    }
}
