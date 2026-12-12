//! Bounced light for lightmaps (radiosity, option `-bounce N`).
//!
//! Not part of q3map 1.0s: an extension in the spirit of q3map2's
//! `-bounce` (NetRadiant, GPL-2.0), written from scratch as a final gather
//! over the finished lightmaps rather than q3map2's radiosity lights. It is
//! off by default, so the default light stage stays byte-identical to C
//! (see PARITY.md).
//!
//! After the direct pass every planar lightmapped surface holds its light
//! in floating point. A bounce pass shoots [`RAYS`] cosine-weighted rays
//! from each luxel of each planar surface. A ray that ends on the front of
//! another planar lightmapped surface reads the luxel it lands on and
//! multiplies it by that surface's albedo (the average colour of its
//! texture). The mean over the rays, times `-bouncescale`, is light
//! arriving from the room around the luxel, and it is added to it. Pass
//! `k + 1` bounces only what pass `k` added. The direct pass emits its
//! light minus the worldspawn ambient, which is a flat fill, not light
//! that hits anything.
//!
//! Rays that end in the sky, in the void, on patches, triangle soups or
//! vertex-lit surfaces bring nothing back. Patches, triangle soups, vertex
//! colours and the light grid are not bounced.
use super::*;

/// Rays per luxel and pass, rotated per luxel like the dirt rays.
pub(super) const RAYS: usize = 32;
/// How far a bounce ray looks, in units.
const REACH: f32 = 4096.;

/// The `-bounce*` options.
#[derive(Clone, Copy, Debug)]
pub(super) struct BounceOptions {
    /// `-bounce`: number of passes.
    pub passes: usize,
    /// `-bouncescale`: multiplies the light each pass gathers.
    pub scale: f32,
}

/// The luxel of a lightmap `width` × `height` with `origin` and axes
/// `xdir`, `ydir` nearest to world point `p` (projected onto the axes,
/// least squares on their Gram matrix, so skewed axes work too).
pub(super) fn luxel_at(
    origin: Vec3,
    xdir: Vec3,
    ydir: Vec3,
    width: usize,
    height: usize,
    p: Vec3,
) -> Option<(usize, usize)> {
    let d = p - origin;
    let (a, b, c) = (dot(xdir, xdir), dot(xdir, ydir), dot(ydir, ydir));
    let det = a * c - b * b;
    if width == 0 || height == 0 || det.abs() < 1e-9 {
        return None;
    }
    let (u, v) = (dot(d, xdir), dot(d, ydir));
    let x = (c * u - b * v) / det;
    let y = (a * v - b * u) / det;
    let fit = |t: f32, n: usize| t.round().clamp(0., (n - 1) as f32) as usize;
    Some((fit(x, width), fit(y, height)))
}

/// Light a surface gives back: zero channels clamp, `ambient` is removed.
pub(super) fn emitted(light: Vec3, ambient: Vec3) -> Vec3 {
    Vec3(std::array::from_fn(|k| (light[k] - ambient[k]).max(0.)))
}

impl Context<'_> {
    /// Whether surface `i` takes part in bounces: planar with a lightmap.
    fn bounces(&self, i: usize) -> bool {
        let s = &self.b.surfaces[i];
        s.surface_type == MST_PLANAR && s.lightmap_num >= 0 && s.lightmap_width > 0
    }

    /// The light one bounce pass adds to surface `i`, given what every
    /// surface emits (`emit[j]`, row-major luxels, empty for none). Empty
    /// when the surface does not bounce.
    pub fn bounce(&self, i: usize, emit: &[Vec<Vec3>]) -> Vec<Vec3> {
        let Some(o) = self.o.bounce else {
            return vec![];
        };
        if !self.bounces(i) || emit[i].is_empty() {
            return vec![];
        }
        let s = &self.b.surfaces[i];
        let (width, height) = (s.lightmap_width as usize, s.lightmap_height as usize);
        let [xdir, ydir, normal] = s.lightmap_vecs.map(Vec3);
        let origin = Vec3(s.lightmap_origin);
        let mut w = Work::default();
        let mut out = vec![Vec3::ZERO; width * height];
        for y in 0..height {
            for x in 0..width {
                let base = ma(ma(origin + normal, x as f32, xdir), y as f32, ydir) + self.offset[i];
                let Some(p) = [(0., 0.), (-1., 0.), (1., 0.), (0., -1.), (0., 1.)]
                    .into_iter()
                    .map(|(a, b)| ma(ma(base, a / 4., xdir), b / 4., ydir))
                    .find(|&p| !self.tr.in_solid(p, 0))
                else {
                    continue;
                };
                let mut sum = Vec3::ZERO;
                for dir in dirt::hemisphere::<RAYS>(normal, dirt::spin(i, x, y)) {
                    sum += self.bounce_ray(p, dir, emit, &mut w)
                }
                out[y * width + x] = sum * (o.scale / RAYS as f32)
            }
        }
        out
    }

    /// The light coming back along one ray from `p` in direction `dir`.
    fn bounce_ray(&self, p: Vec3, dir: Vec3, emit: &[Vec<Vec3>], w: &mut Work) -> Vec3 {
        let hit = self.tr.trace(self, p, vma(p, REACH, dir), true, w);
        let Some(j) = hit.surface else {
            return Vec3::ZERO;
        };
        let s = &self.b.surfaces[j];
        let [xdir, ydir, normal] = s.lightmap_vecs.map(Vec3);
        if !self.bounces(j) || emit[j].is_empty() || dot(dir, normal) >= 0. {
            return Vec3::ZERO;
        }
        let (width, height) = (s.lightmap_width as usize, s.lightmap_height as usize);
        let at = hit.pos - self.offset[j];
        let Some((x, y)) = luxel_at(Vec3(s.lightmap_origin), xdir, ydir, width, height, at) else {
            return Vec3::ZERO;
        };
        let albedo = self.materials[s.shader_num as usize].info.average_color * (1. / 255.);
        let l = emit[j][y * width + x];
        Vec3(std::array::from_fn(|k| l[k] * albedo[k]))
    }
}
