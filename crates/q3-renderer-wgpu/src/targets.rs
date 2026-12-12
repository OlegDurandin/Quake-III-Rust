//! The offscreen targets a frame is drawn into: what the GL back end gets
//! from the window's back buffer (or `r_fbo`'s scene buffer in
//! q3-platform `scene.rs`). The scene is HDR ([`SCENE_FORMAT`], so
//! overbright and additive stages are not clipped until the present), with
//! `Depth24PlusStencil8`, multisampled with `r_ext_multisample` and
//! resolved into the single-sampled scene texture at the end of every
//! render pass.

use crate::pipelines::TargetFormats;
use crate::post::SCENE_FORMAT;

/// The depth/stencil format (`PIXELFORMAT: Z(24-bit) stencil(8-bits)`).
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// The format of the frame read back for screenshots (the present pass
/// draws into it as into the surface).
pub const READBACK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The largest sample count up to `requested` (`r_ext_multisample`) that
/// the scene's colour and depth formats both support; 1 for 0 or 1.
pub fn sample_count(adapter: &wgpu::Adapter, requested: i32) -> u32 {
    let color = adapter.get_texture_format_features(SCENE_FORMAT).flags;
    let depth = adapter.get_texture_format_features(DEPTH_FORMAT).flags;
    [16, 8, 4, 2]
        .into_iter()
        .find(|&n| n <= requested.max(1) as u32 && color.sample_count_supported(n) && depth.sample_count_supported(n))
        .unwrap_or(1)
}

fn texture(device: &wgpu::Device, label: &str, (w, h): (u32, u32), format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// The frame's targets, `vid_width` x `vid_height`.
pub struct SceneTargets {
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    /// The resolved scene colour: single-sampled, readable as a texture
    /// (post-processing and the present pass) and a render attachment.
    pub color: wgpu::Texture,
    pub color_view: wgpu::TextureView,
    /// The multisampled colour drawn into, resolved into `color`.
    pub msaa_view: Option<wgpu::TextureView>,
    /// The depth/stencil drawn with (multisampled like the colour).
    pub depth: wgpu::Texture,
    pub depth_view: wgpu::TextureView,
    /// The scene depth as a texture for post-processing (`DepthOnly`).
    /// Single-sampled: the drawn depth itself without multisampling.
    /// TODO(post): with multisampling this is a separate texture that
    /// nothing fills yet; SSAO under MSAA needs a depth resolve pass
    /// (sample 0 of `depth`) before `PostChain::apply_view`.
    pub depth_sample_view: wgpu::TextureView,
    _depth_resolved: Option<wgpu::Texture>,
    /// The final frame in [`READBACK_FORMAT`] for screenshots, made on
    /// first use.
    pub readback: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl SceneTargets {
    pub fn new(device: &wgpu::Device, width: u32, height: u32, samples: u32) -> SceneTargets {
        use wgpu::TextureUsages as U;
        let size = (width.max(1), height.max(1));
        let color = texture(device, "q3 scene", size, SCENE_FORMAT, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC);
        let color_view = color.create_view(&Default::default());
        let msaa_view = (samples > 1)
            .then(|| texture(device, "q3 scene msaa", size, SCENE_FORMAT, samples, U::RENDER_ATTACHMENT).create_view(&Default::default()));
        let depth_usage = if samples > 1 { U::RENDER_ATTACHMENT } else { U::RENDER_ATTACHMENT | U::TEXTURE_BINDING };
        let depth = texture(device, "q3 depth", size, DEPTH_FORMAT, samples, depth_usage);
        let depth_view = depth.create_view(&Default::default());
        let depth_only = wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() };
        let (depth_sample_view, depth_resolved) = if samples > 1 {
            let t = texture(device, "q3 depth resolved", size, DEPTH_FORMAT, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
            (t.create_view(&depth_only), Some(t))
        } else {
            (depth.create_view(&depth_only), None)
        };
        SceneTargets {
            width: size.0,
            height: size.1,
            samples,
            color,
            color_view,
            msaa_view,
            depth,
            depth_view,
            depth_sample_view,
            _depth_resolved: depth_resolved,
            readback: None,
        }
    }

    /// The formats the stage pipelines are built for.
    pub fn formats(&self) -> TargetFormats {
        TargetFormats { color: SCENE_FORMAT, sample_count: self.samples, depth: Some(DEPTH_FORMAT) }
    }

    /// The colour attachment of a scene pass: the multisampled target
    /// resolving into the scene, or the scene itself.
    pub fn color_attachment(&self, load: wgpu::LoadOp<wgpu::Color>) -> wgpu::RenderPassColorAttachment<'_> {
        let (view, resolve_target) = match &self.msaa_view {
            Some(m) => (m, Some(&self.color_view)),
            None => (&self.color_view, None),
        };
        wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } }
    }

    /// The readback target, made on first use.
    pub fn readback(&mut self, device: &wgpu::Device) -> &(wgpu::Texture, wgpu::TextureView) {
        let size = (self.width, self.height);
        self.readback.get_or_insert_with(|| {
            let t = texture(device, "q3 readback", size, READBACK_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let v = t.create_view(&Default::default());
            (t, v)
        })
    }
}

/// `width * height` RGBA rows (top row first) cut to the GL rectangle
/// `x, y, w, h` (`y` from the bottom) as `glReadPixels( GL_RGB )` returns
/// it: RGB, bottom row first. Pixels outside the frame are black.
pub fn rgb_bottom_up(rgba: &[u8], width: u32, height: u32, x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w.max(0) as usize, h.max(0) as usize);
    let mut out = vec![0u8; w * h * 3];
    for row in 0..h {
        let gl_row = y + row as i32;
        if gl_row < 0 || gl_row >= height as i32 {
            continue;
        }
        let src_row = (height as i32 - 1 - gl_row) as usize;
        for col in 0..w {
            let sx = x + col as i32;
            if sx < 0 || sx >= width as i32 {
                continue;
            }
            let s = (src_row * width as usize + sx as usize) * 4;
            let d = (row * w + col) * 3;
            out[d..d + 3].copy_from_slice(&rgba[s..s + 3]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_rows_bottom_up() {
        // 2x2: top row red, green; bottom row blue, white
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        assert_eq!(rgb_bottom_up(&rgba, 2, 2, 0, 0, 2, 2), [0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 0]);
        // the top right pixel alone
        assert_eq!(rgb_bottom_up(&rgba, 2, 2, 1, 1, 1, 1), [0, 255, 0]);
        // outside is black
        assert_eq!(rgb_bottom_up(&rgba, 2, 2, 1, 1, 2, 1), [0, 255, 0, 0, 0, 0]);
    }
}
