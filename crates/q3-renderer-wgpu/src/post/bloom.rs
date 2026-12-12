//! Bloom: a glow around the bright parts of the 3D view (`r_bloom`,
//! q3-platform `bloom.rs` `BloomPass`).
//!
//! A bright pass keeps what lies above the threshold while shrinking the
//! view to a quarter. A chain of [`LEVELS`] textures, each half the size of
//! the one before, is blurred with a separable Gaussian, so the glow
//! spreads both tight and wide. The levels are added onto the view.
//!
//! `threshold` and `intensity` are in scene units (before the overbright of
//! the present pass): the brightest channel's excess over `threshold` is
//! kept, hue preserved, and the sum of the blurred levels times
//! `intensity` is added. Threshold 0 makes the whole view glow.

use bytemuck::{Pod, Zeroable};

/// Blur levels: a quarter of the view, then an eighth, and so on.
pub const LEVELS: usize = 4;

/// The sizes of the blur levels of a `w` x `h` view (`level_sizes` of the
/// GL version).
pub fn level_sizes(w: u32, h: u32) -> [(u32, u32); LEVELS] {
    std::array::from_fn(|i| ((w >> (2 + i)).max(1), (h >> (2 + i)).max(1)))
}

/// The 9-tap binomial Gaussian (row 12 of Pascal's triangle without its
/// two outermost taps per side, sigma about 1.7 texels) as 5 bilinear
/// fetches: `(offset, weight)` of the centre, then of each of the two
/// symmetric pairs. Two neighbouring taps `i`, `i + 1` become one fetch
/// between them at their weighted mean offset, with their summed weight.
pub fn gaussian_taps() -> [(f32, f32); 3] {
    let binomial = |k: u32| (0..k).fold(1.0f64, |c, i| c * f64::from(12 - i) / f64::from(i + 1));
    // taps 0..4 of the half kernel: C(12, 6), C(12, 5), ...
    let w: [f64; 5] = std::array::from_fn(|i| binomial(6 - i as u32));
    let total = w[0] + 2.0 * w[1..].iter().sum::<f64>();
    let pair = |a: usize| {
        let weight = w[a] + w[a + 1];
        ((a as f64 * w[a] + (a + 1) as f64 * w[a + 1]) / weight, weight / total)
    };
    let (o1, w1) = pair(1);
    let (o2, w2) = pair(3);
    [(0.0, (w[0] / total) as f32), (o1 as f32, w1 as f32), (o2 as f32, w2 as f32)]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BrightUniforms {
    region: [f32; 4],
    texel: [f32; 2],
    threshold: f32,
    pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlurUniforms {
    dir: [f32; 2],
    pad: [f32; 2],
    weights: [f32; 4],
    offsets: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CombineUniforms {
    intensity: f32,
    pad: [f32; 3],
}

/// One blur level: a texture and its ping-pong partner.
struct Level {
    views: [wgpu::TextureView; 2],
    size: (u32, u32),
}

pub(super) struct BloomPass {
    sampled_bgl: wgpu::BindGroupLayout,
    combine_bgl: wgpu::BindGroupLayout,
    bright: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    combine: wgpu::RenderPipeline,
    /// Sized for the view, made on first use.
    levels: Vec<Level>,
    view_size: (u32, u32),
}

impl BloomPass {
    pub(super) fn new(device: &wgpu::Device) -> BloomPass {
        let f = super::SCENE_FORMAT;
        let (sampled_bgl, sampled) =
            super::layout(device, "post bloom", &[super::uniform_entry(0), super::float_texture_entry(1), super::sampler_entry(2)]);
        let mut entries = vec![super::uniform_entry(0), super::sampler_entry(1)];
        entries.extend((0..LEVELS as u32).map(|i| super::float_texture_entry(2 + i)));
        let (combine_bgl, combine_layout) = super::layout(device, "post bloom combine", &entries);
        let bright = super::module(device, "post bloom bright", include_str!("../shaders/post/bloom_bright.wgsl"));
        let blur = super::module(device, "post bloom blur", include_str!("../shaders/post/bloom_blur.wgsl"));
        let combine = super::module(device, "post bloom combine", include_str!("../shaders/post/bloom_combine.wgsl"));
        // added onto the view, keeping its alpha
        let add = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        BloomPass {
            bright: super::pipeline(device, "post bloom bright", &bright, "fs_main", &sampled, f, None),
            blur: super::pipeline(device, "post bloom blur", &blur, "fs_main", &sampled, f, None),
            combine: super::pipeline(device, "post bloom combine", &combine, "fs_main", &combine_layout, f, Some(add)),
            sampled_bgl,
            combine_bgl,
            levels: Vec::new(),
            view_size: (0, 0),
        }
    }

    /// (Re)creates the levels for a `w` x `h` view.
    fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        if self.view_size == (w, h) {
            return;
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        self.levels = level_sizes(w, h)
            .into_iter()
            .map(|size| Level { views: std::array::from_fn(|_| super::target(device, "post bloom level", size, super::SCENE_FORMAT, usage).1), size })
            .collect();
        self.view_size = (w, h);
    }

    /// Adds the glow of the view at `vp` of `scene` (`scene_size`) to it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        scene: &wgpu::TextureView,
        scene_size: (u32, u32),
        vp: [u32; 4],
        threshold: f32,
        intensity: f32,
    ) {
        let [x, y, w, h] = vp;
        if w < 8 || h < 8 || intensity <= 0.0 {
            return;
        }
        self.resize(device, w, h);
        let (sw, sh) = (scene_size.0 as f32, scene_size.1 as f32);
        let taps = gaussian_taps();
        let weights = [taps[0].1, taps[1].1, taps[2].1, 0.0];
        let offsets = [taps[0].0, taps[1].0, taps[2].0, 0.0];
        // all uniforms first, in one buffer
        let mut block = super::UniformBlock::new(device);
        let mut slots = Vec::with_capacity(3 * LEVELS);
        for i in 0..LEVELS {
            let (lw, lh) = self.levels[i].size;
            let bright = if i == 0 {
                BrightUniforms { region: [x as f32 / sw, y as f32 / sh, w as f32 / sw, h as f32 / sh], texel: [1.0 / sw, 1.0 / sh], threshold, pad: 0.0 }
            } else {
                let (pw, ph) = self.levels[i - 1].size;
                BrightUniforms { region: [0.0, 0.0, 1.0, 1.0], texel: [1.0 / pw as f32, 1.0 / ph as f32], threshold: 0.0, pad: 0.0 }
            };
            slots.push(block.push(&bright));
            for dir in [[1.0 / lw as f32, 0.0], [0.0, 1.0 / lh as f32]] {
                slots.push(block.push(&BlurUniforms { dir, pad: [0.0; 2], weights, offsets }));
            }
        }
        let combine = block.push(&CombineUniforms { intensity, pad: [0.0; 3] });
        let ub = block.finish(device, "post bloom");
        let sampled = |label: &str, at: super::UniformSlot, src: &wgpu::TextureView| {
            super::bind_group(
                device,
                label,
                &self.sampled_bgl,
                &[super::slot(&ub, at), wgpu::BindingResource::TextureView(src), wgpu::BindingResource::Sampler(sampler)],
            )
        };

        // bright pass into level 0, then blur and shrink down the chain
        for (i, l) in self.levels.iter().enumerate() {
            let src = if i == 0 { scene } else { &self.levels[i - 1].views[0] };
            let bg = sampled("post bloom bright", slots[3 * i], src);
            super::draw(encoder, "post bloom bright", &l.views[0], None, &self.bright, &bg);
            for (k, (from, to)) in [(0, 1), (1, 0)].into_iter().enumerate() {
                let bg = sampled("post bloom blur", slots[3 * i + 1 + k], &l.views[from]);
                super::draw(encoder, "post bloom blur", &l.views[to], None, &self.blur, &bg);
            }
        }

        // add the levels onto the view
        let mut resources = vec![super::slot(&ub, combine), wgpu::BindingResource::Sampler(sampler)];
        resources.extend(self.levels.iter().map(|l| wgpu::BindingResource::TextureView(&l.views[0])));
        let bg = super::bind_group(device, "post bloom combine", &self.combine_bgl, &resources);
        super::draw(encoder, "post bloom combine", scene, Some(vp), &self.combine, &bg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_halve_from_a_quarter() {
        assert_eq!(level_sizes(1280, 960), [(320, 240), (160, 120), (80, 60), (40, 30)]);
        assert_eq!(level_sizes(20, 9), [(5, 2), (2, 1), (1, 1), (1, 1)]);
    }

    /// The constants of the GL blur shader.
    #[test]
    fn gaussian_taps_match_the_gl_shader() {
        let t = gaussian_taps();
        let want: [(f64, f64); 3] = [(0.0, 0.2270270270), (1.3846153846, 0.3162162162), (3.2307692308, 0.0702702703)];
        for ((o, w), (wo, ww)) in t.iter().zip(want) {
            assert!((f64::from(*o) - wo).abs() < 1e-6 && (f64::from(*w) - ww).abs() < 1e-6, "{o} {w} vs {wo} {ww}");
        }
        // the kernel sums to one
        let sum = t[0].1 + 2.0 * (t[1].1 + t[2].1);
        assert!((sum - 1.0).abs() < 1e-6, "{sum}");
    }
}
