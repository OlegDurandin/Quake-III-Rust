//! The instance, surface, adapter and device, and presenting the frame:
//! the wgpu side of `GLimp_Init`, `GLimp_EndFrame` and `GLimp_Shutdown`.

use std::sync::Arc;

use q3_renderer::glimp::SurfaceHandle;

/// `r_swapInterval`: 0 doesn't wait for the vertical retrace. The `Auto`
/// modes fall back to what the surface supports (Fifo is always there).
pub fn present_mode(swap_interval: i32) -> wgpu::PresentMode {
    if swap_interval != 0 { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync }
}

/// The surface format: an 8-bit non-sRGB one, as the GL back buffer (the
/// renderer does its own gamma), else the first.
fn surface_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    let preferred = [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm];
    preferred.into_iter().find(|f| formats.contains(f)).or_else(|| formats.first().copied())
}

/// A device presenting to the window.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub surface: wgpu::Surface<'static>,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    /// `r_swapInterval` the surface was configured with.
    pub swap_interval: i32,
}

impl Gpu {
    /// The device for `window`, its surface configured at `width` x
    /// `height` pixels. An error string if wgpu can't drive the window.
    pub fn new(window: Arc<dyn SurfaceHandle>, width: u32, height: u32, swap_interval: i32) -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window).map_err(|e| e.to_string())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("q3"),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let caps = surface.get_capabilities(&adapter);
        let format = surface_format(&caps.formats).ok_or("the surface has no formats")?;
        let mut config = surface.get_default_config(&adapter, width.max(1), height.max(1)).ok_or("the adapter can't present to the window")?;
        config.format = format;
        config.present_mode = present_mode(swap_interval);
        surface.configure(&device, &config);
        Ok(Gpu { instance, surface, adapter, device, queue, config, swap_interval })
    }

    /// Reconfigures the surface if the drawable changed size or
    /// `r_swapInterval` changed (`GLimp_EndFrame`'s resize check).
    pub fn update(&mut self, width: i32, height: i32, swap_interval: i32) {
        let (w, h) = (width.max(0) as u32, height.max(0) as u32);
        let resized = w > 0 && h > 0 && (w, h) != (self.config.width, self.config.height);
        if resized || swap_interval != self.swap_interval {
            if resized {
                self.config.width = w;
                self.config.height = h;
            }
            self.swap_interval = swap_interval;
            self.config.present_mode = present_mode(swap_interval);
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// The frame's surface texture, `None` if there is none to draw this
    /// frame (occluded, timed out, or the surface had to be configured
    /// again).
    pub fn acquire(&mut self) -> Option<wgpu::SurfaceTexture> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => Some(t),
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                // draw this one, configure for the next
                let t = Some(t);
                self.surface.configure(&self.device, &self.config);
                t
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                None
            }
            _ => None,
        }
    }

    /// `GLimp_EndFrame`: presents `frame` after the submitted work.
    pub fn present(&self, frame: wgpu::SurfaceTexture) {
        self.queue.present(frame);
    }
}
