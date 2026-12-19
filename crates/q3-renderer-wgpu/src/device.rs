//! The instance, surface, adapter and device, and presenting the frame:
//! the wgpu side of `GLimp_Init`, `GLimp_EndFrame` and `GLimp_Shutdown`.

use std::sync::Arc;

use q3_renderer::glimp::SurfaceHandle;

/// The number of uncaptured wgpu errors (validation, out of memory) so
/// far; the first few are printed.
pub static UNCAPTURED_ERRORS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `r_swapInterval`: 0 doesn't wait for the vertical retrace. The `Auto`
/// modes fall back to what the surface supports (Fifo is always there).
pub fn present_mode(swap_interval: i32) -> wgpu::PresentMode {
    if swap_interval != 0 { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync }
}

/// The surface colour space: Display P3 where the surface offers it for
/// `format`. The GL window's drawable is not colour matched: its values
/// go to the display as they are, which on a P3 panel (every recent Mac)
/// is P3. wgpu tags its layer sRGB by default, and the compositor's
/// conversion to P3 then shows the same values paler. Tagging P3 skips
/// the conversion, so both renderers look alike; else sRGB.
fn color_space(caps: &wgpu::SurfaceCapabilities, format: wgpu::TextureFormat) -> wgpu::SurfaceColorSpace {
    let p3 = caps.format_capabilities.iter().any(|f| f.format == format && f.color_spaces.contains(wgpu::SurfaceColorSpaces::DISPLAY_P3));
    if p3 { wgpu::SurfaceColorSpace::DisplayP3 } else { wgpu::SurfaceColorSpace::Srgb }
}

/// The extended range surface, `(Rgba16Float, ExtendedDisplayP3)`, if
/// the surface offers it (an EDR display on macOS): values above 1 are
/// brighter than SDR white, up to the display's headroom. The values are
/// sRGB-encoded as in [`color_space`]'s P3, so below 1 nothing changes.
fn hdr_surface(caps: &wgpu::SurfaceCapabilities) -> Option<(wgpu::TextureFormat, wgpu::SurfaceColorSpace)> {
    let f = wgpu::TextureFormat::Rgba16Float;
    let ok = caps.format_capabilities.iter().any(|c| c.format == f && c.color_spaces.contains(wgpu::SurfaceColorSpaces::EXTENDED_DISPLAY_P3));
    ok.then_some((f, wgpu::SurfaceColorSpace::ExtendedDisplayP3))
}

/// The surface format: an 8-bit non-sRGB one, as the GL back buffer (the
/// renderer does its own gamma), else the first.
fn surface_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    let preferred = [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm];
    preferred.into_iter().find(|f| formats.contains(f)).or_else(|| formats.first().copied())
}

/// What [`Gpu::acquire`] got.
pub enum Acquire {
    Frame(wgpu::SurfaceTexture),
    Skip,
    Unavailable,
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
    /// The surface is extended range ([`hdr_surface`]).
    pub hdr: bool,
}

impl Gpu {
    /// The device for `window`, its surface configured at `width` x
    /// `height` pixels, extended range if `hdr` asks and the surface has
    /// it, with those of `optional` features the adapter has. An error
    /// string if wgpu can't drive the window.
    pub fn new(window: Arc<dyn SurfaceHandle>, width: u32, height: u32, swap_interval: i32, hdr: bool, optional: wgpu::Features) -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window).map_err(|e| e.to_string())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let wanted = adapter.features() & optional;
        let experimental = if wanted.intersects(wgpu::Features::all_experimental_mask()) {
            // SAFETY: wgpu's experimental features (here only
            // EXPERIMENTAL_RAY_QUERY, asked for by next's r_gi) may misbehave
            // if misused; the caller asked for them by name and the adapter
            // has them. Nothing else is opted in: without such a request
            // the token stays disabled.
            unsafe { wgpu::ExperimentalFeatures::enabled() }
        } else {
            wgpu::ExperimentalFeatures::disabled()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("q3"),
            experimental_features: experimental,
            // r_showtris draws lines where the device can; the sample
            // counts beyond WebGPU's 1 and 4 (r_ext_multisample 2, 8) need
            // the adapter's own format features (targets::sample_count)
            required_features: adapter.features() & (wgpu::Features::POLYGON_MODE_LINE | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES | optional),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        // validation errors are logged, not fatal (wgpu panics by default)
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| {
            let n = UNCAPTURED_ERRORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if n < 32 {
                q3_shared::com_printf!("WARNING: wgpu: {}\n", e);
            }
        }));
        let caps = surface.get_capabilities(&adapter);
        let format = surface_format(&caps.formats).ok_or("the surface has no formats")?;
        let mut config = surface.get_default_config(&adapter, width.max(1), height.max(1)).ok_or("the adapter can't present to the window")?;
        let hdr_space = if hdr { hdr_surface(&caps) } else { None };
        (config.format, config.color_space) = hdr_space.unwrap_or((format, color_space(&caps, format)));
        config.present_mode = present_mode(swap_interval);
        surface.configure(&device, &config);
        Ok(Gpu { instance, surface, adapter, device, queue, config, swap_interval, hdr: hdr_space.is_some() })
    }

    /// The display's headroom now (1: none; see [`hdr_surface`]), or 1
    /// on an SDR surface. Main thread only (AppKit).
    pub fn headroom(&self) -> f32 {
        if !self.hdr {
            return 1.0;
        }
        self.surface.display_hdr_info(&self.adapter).tone_map_headroom().unwrap_or(1.0).max(1.0)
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

    /// The frame's surface texture. [`Acquire::Unavailable`] if the window
    /// can't show anything now (occluded, or timed out waiting for a
    /// drawable, as when the screen is locked); [`Acquire::Skip`] if only
    /// this frame has none (the surface had to be configured again).
    pub fn acquire(&mut self) -> Acquire {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => Acquire::Frame(t),
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                // draw this one, configure for the next
                self.surface.configure(&self.device, &self.config);
                Acquire::Frame(t)
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                Acquire::Skip
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => Acquire::Unavailable,
            #[allow(unreachable_patterns)]
            _ => Acquire::Skip,
        }
    }

    /// `GLimp_EndFrame`: presents `frame` after the submitted work.
    pub fn present(&self, frame: wgpu::SurfaceTexture) {
        self.queue.present(frame);
    }
}
