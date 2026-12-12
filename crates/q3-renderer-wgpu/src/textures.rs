//! The renderer's images on the GPU: what `Upload32` (`tr_image.c`)
//! hands to `glTexImage2D`, and the cinematic frames of
//! `RE_UploadCinematic`.

use q3_renderer::qgl::GL_CLAMP;
use q3_renderer::tr_image::UploadPlan;
use q3_renderer::{Image, ImageIndex};

/// An image's texture.
pub struct GpuImage {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    /// `GL_CLAMP` (clamp to edge); otherwise `GL_REPEAT`.
    pub clamp: bool,
    /// Sampled with `r_textureMode`'s filters; otherwise linear, unmipped.
    pub mipmap: bool,
}

/// The textures by [`ImageIndex`] (`tr.images`).
#[derive(Default)]
pub struct Textures {
    pub images: Vec<Option<GpuImage>>,
}

/// A 2D `Rgba8Unorm` texture with `levels` mips.
fn create_texture(device: &wgpu::Device, name: &str, width: u32, height: u32, levels: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(name),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Writes `width * height` RGBA pixels into mip `level` of `texture`.
fn write_level(queue: &wgpu::Queue, texture: &wgpu::Texture, level: u32, width: u32, height: u32, rgba: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        rgba,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
}

impl Textures {
    /// `Upload32` / `R_CreateImage`: image `index` from the mip chain of
    /// `plan` (level 0 first, sizes halving, as `glTexImage2D` gets them).
    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, index: ImageIndex, image: &Image, plan: &UploadPlan) {
        let Some(base) = plan.levels.first() else { return };
        let (width, height) = (base.width.max(1) as u32, base.height.max(1) as u32);
        let levels = plan.levels.len() as u32;
        let texture = create_texture(device, &image.name, width, height, levels);
        for l in &plan.levels {
            write_level(queue, &texture, l.level as u32, l.width.max(1) as u32, l.height.max(1) as u32, &l.data);
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let gpu = GpuImage { texture, view, width, height, mip_levels: levels, clamp: image.wrap_clamp_mode == GL_CLAMP, mipmap: image.mipmap };
        self.set(index, gpu);
    }

    /// `RE_UploadCinematic`: replaces image `index` with one unmipped,
    /// clamped level of `width * height` RGBA (a new texture if the size
    /// changed, as GL respecifies it). True if the texture is new.
    pub fn update(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, index: ImageIndex, width: i32, height: i32, rgba: &[u8]) -> bool {
        let (w, h) = (width.max(1) as u32, height.max(1) as u32);
        if rgba.len() < w as usize * h as usize * 4 {
            return false;
        }
        let reuse = self.images.get(index).and_then(Option::as_ref).is_some_and(|t| t.width == w && t.height == h && t.mip_levels == 1);
        if !reuse {
            let texture = create_texture(device, "*scratch", w, h, 1);
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.set(index, GpuImage { texture, view, width: w, height: h, mip_levels: 1, clamp: true, mipmap: false });
        }
        if let Some(Some(t)) = self.images.get(index) {
            write_level(queue, &t.texture, 0, w, h, &rgba[..w as usize * h as usize * 4]);
        }
        !reuse
    }

    /// The view of image `index`, if uploaded.
    pub fn view(&self, index: ImageIndex) -> Option<&wgpu::TextureView> {
        self.images.get(index).and_then(Option::as_ref).map(|t| &t.view)
    }

    fn set(&mut self, index: ImageIndex, image: GpuImage) {
        if self.images.len() <= index {
            self.images.resize_with(index + 1, || None);
        }
        self.images[index] = Some(image);
    }

    /// `R_DeleteTextures`.
    pub fn clear(&mut self) {
        self.images.clear();
    }
}
