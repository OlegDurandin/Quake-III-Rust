//! Ambient occlusion for lightmaps ("dirtmapping", option `-dirty`).
//!
//! Not part of q3map 1.0s: an extension modelled on the dirtmapping of
//! q3map2 (NetRadiant, GPL-2.0), written from its documented behaviour and
//! with the same option names (`-dirty`, `-dirtdepth`, `-dirtscale`,
//! `-dirtgain`). It is off by default, so the default light stage stays
//! byte-identical to C (see PARITY.md).
//!
//! Each lightmap sample traces a fixed set of rays, cosine-weighted over the
//! hemisphere of its normal, `depth` units long. A ray that hits something
//! after `d` units occludes by `1 - d / depth`; the factor is
//! `(1 - scale * mean occlusion) ^ gain`, clamped to 0..1, and it scales the
//! whole sample (ambient and direct light), which darkens inner corners,
//! the feet of walls and the gaps between close surfaces.
use super::*;

/// Rays per sample. The set is rotated per sample, and `-extra` averages
/// four samples per luxel, so neighbours do not band.
pub(super) const RAYS: usize = 24;

/// The `-dirt*` options.
#[derive(Clone, Copy, Debug)]
pub(super) struct DirtOptions {
    /// `-dirtdepth`: how far a ray looks for an occluder, in units.
    pub depth: f32,
    /// `-dirtscale`: occlusion strength.
    pub scale: f32,
    /// `-dirtgain`: exponent on the result; above 1 darkens more.
    pub gain: f32,
}
impl Default for DirtOptions {
    fn default() -> Self {
        Self {
            depth: 128.,
            scale: 1.,
            gain: 1.,
        }
    }
}

/// `N` unit directions around +z, cosine-weighted (projected onto the disk
/// they are evenly spread by area): a golden-angle spiral.
pub(super) fn directions<const N: usize>() -> [[f32; 3]; N] {
    let golden = std::f32::consts::PI * (3. - 5f32.sqrt());
    std::array::from_fn(|k| {
        let u = (k as f32 + 0.5) / N as f32;
        let r = u.sqrt();
        let (s, c) = (k as f32 * golden).sin_cos();
        [r * c, r * s, (1. - u).sqrt()]
    })
}

/// The dirt factor from the hit distances of one sample's rays (`None`:
/// nothing within `depth`).
pub(super) fn dirt_value(hits: impl IntoIterator<Item = Option<f32>>, o: &DirtOptions) -> f32 {
    let (mut n, mut gather) = (0usize, 0f32);
    for h in hits {
        n += 1;
        if let Some(d) = h {
            gather += (1. - d / o.depth).clamp(0., 1.)
        }
    }
    if n == 0 {
        return 1.;
    }
    (1. - o.scale * gather / n as f32)
        .clamp(0., 1.)
        .powf(o.gain)
}

/// A per-sample rotation of the ray set, in radians, from integer
/// coordinates (a hash: stable from run to run and thread to thread).
pub(super) fn spin(surface: usize, x: usize, y: usize) -> f32 {
    let mut h = (surface as u32).wrapping_mul(0x9E37_79B1)
        ^ (x as u32).wrapping_mul(0x85EB_CA77)
        ^ (y as u32).wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xffff) as f32 / 65536. * std::f32::consts::TAU
}

impl Context<'_> {
    /// The dirt factor at a lightmap sample `p` with `normal`; 1 without
    /// `-dirty`.
    pub fn dirt(&self, p: Vec3, normal: Vec3, spin: f32, w: &mut Work) -> f32 {
        let Some(o) = self.o.dirt else {
            return 1.;
        };
        let hits = hemisphere::<RAYS>(normal, spin).map(|dir| {
            let hit = self.tr.trace(self, p, vma(p, o.depth, dir), false, w);
            hit.solid.then(|| vector_length(hit.pos - p) as f32)
        });
        dirt_value(hits, &o)
    }
}

/// [`directions`] turned onto the hemisphere of `normal` and rotated about
/// it by `spin` radians.
pub(super) fn hemisphere<const N: usize>(normal: Vec3, spin: f32) -> [Vec3; N] {
    let (t, b) = make_normal_vectors(normal);
    let (s, c) = spin.sin_cos();
    directions::<N>().map(|[x, y, z]| {
        let (x, y) = (x * c - y * s, x * s + y * c);
        t * x + b * y + normal * z
    })
}
