//! Perlin-style noise for `GF_NOISE` waveforms. Port of `tr_noise.c`.
//! Group A.

use crate::TrRenderer;

/// `NOISE_SIZE`.
pub const NOISE_SIZE: usize = 256;
/// `NOISE_MASK`.
pub const NOISE_MASK: usize = NOISE_SIZE - 1;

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

impl NoiseModState {
    /// `R_NoiseInit`. C seeds `srand(1001)` and uses the C library `rand()`;
    /// the tables (and so the noise) depend on that generator — use the
    /// MSVC LCG of the retail Windows build and note it.
    pub fn init(&mut self) {
        todo!("R_NoiseInit")
    }

    /// `R_NoiseGet4f`.
    pub fn get4f(&self, x: f32, y: f32, z: f32, t: f32) -> f32 {
        let _ = (x, y, z, t);
        todo!("R_NoiseGet4f")
    }
}

impl TrRenderer {
    /// `R_NoiseGet4f` on the renderer's tables.
    pub fn r_noise_get4f(&self, x: f32, y: f32, z: f32, t: f32) -> f32 {
        self.noise.get4f(x, y, z, t)
    }
}
