//! The OpenGL context through glutin (EGL, GLX, WGL).
//!
//! Port of `GLW_SetMode` / `GLW_StartDriverAndSetMode`
//! (`unix/linux_glimp.c`, `win32/win_glimp.c`): a double-buffered pixel
//! format with the requested depth and stencil bits (falling back to no
//! stencil, then 16-bit depth) and a compatibility-profile context, since
//! the renderer uses the fixed-function pipeline.

use std::ffi::{CString, c_void};
use std::num::NonZeroU32;

use glutin::config::{Config, ConfigTemplateBuilder, GetGlConfig, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext, Version,
};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow as _};
use q3_renderer::glimp::VideoMode;
use raw_window_handle::HasWindowHandle;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

use crate::window::GlContext;

/// A glutin context and window surface, current on this thread.
pub(crate) struct GlutinContext {
    // the surface goes before the context
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
}

/// The best config: double-buffered, then as close to the requested depth
/// and stencil as possible, then with at least the requested multisample
/// count (ioq3 `r_ext_multisample`) and no more samples than needed.
fn pick_config(configs: Box<dyn Iterator<Item = Config> + '_>, mode: &VideoMode) -> Option<Config> {
    let want_depth = if mode.depth_bits > 0 { mode.depth_bits as u8 } else { 24 };
    let want_stencil = mode.stencil_bits.max(0) as u8;
    let want_samples = mode.samples.clamp(0, 16) as u8;
    configs.max_by_key(|c| {
        (
            c.depth_size() >= want_depth,
            c.stencil_size() >= want_stencil,
            c.num_samples() >= want_samples,
            !c.srgb_capable(),
            u8::MAX - c.num_samples(),
            c.depth_size(),
        )
    })
}

/// Creates the window and a current compatibility context on it.
pub(crate) fn create(
    el: &ActiveEventLoop,
    attrs: WindowAttributes,
    mode: &VideoMode,
) -> Result<(Window, GlutinContext), String> {
    let mut template = ConfigTemplateBuilder::new().with_alpha_size(8).with_depth_size(16);
    if mode.samples > 0 {
        // without it the platform may not list multisampled formats
        template = template.with_multisampling(mode.samples.clamp(1, 16) as u8);
    }
    let (window, config) = DisplayBuilder::new()
        .with_window_attributes(Some(attrs))
        // find_configs fails instead of returning no configs
        .build(el, template, |configs| pick_config(configs, mode).expect("no OpenGL pixel format"))
        .map_err(|e| e.to_string())?;
    let window = window.ok_or("no window")?;
    let raw = window.window_handle().map_err(|e| e.to_string())?.as_raw();
    let display = config.display();

    // compatibility profile first; any desktop GL context next (Mesa gives
    // compatibility contexts without an explicit profile)
    let tries = [
        ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(2, 1))))
            .with_profile(GlProfile::Compatibility)
            .build(Some(raw)),
        ContextAttributesBuilder::new().with_context_api(ContextApi::OpenGl(None)).build(Some(raw)),
    ];
    let not_current = tries
        .iter()
        // SAFETY: the window handle stays valid while the window lives
        .find_map(|a| unsafe { display.create_context(&config, a) }.ok())
        .ok_or("can't create an OpenGL compatibility context")?;

    let surface_attrs = window.build_surface_attributes(Default::default()).map_err(|e| e.to_string())?;
    // SAFETY: as above
    let surface =
        unsafe { display.create_window_surface(&config, &surface_attrs) }.map_err(|e| e.to_string())?;
    let context = not_current.make_current(&surface).map_err(|e| e.to_string())?;
    Ok((window, GlutinContext { surface, context }))
}

impl GlContext for GlutinContext {
    fn get_proc_address(&self, name: &str) -> *const c_void {
        let Ok(name) = CString::new(name) else { return std::ptr::null() };
        self.context.display().get_proc_address(&name)
    }

    fn swap_buffers(&self) {
        let _ = self.surface.swap_buffers(&self.context);
    }

    fn resized(&self, width: u32, height: u32) {
        if let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) {
            self.surface.resize(&self.context, w, h);
        }
    }

    fn set_swap_interval(&self, interval: i32) {
        let i = match NonZeroU32::new(interval.max(0) as u32) {
            Some(n) => SwapInterval::Wait(n),
            None => SwapInterval::DontWait,
        };
        let _ = self.surface.set_swap_interval(&self.context, i);
    }

    fn bits(&self) -> (i32, i32, i32) {
        let c = self.context.config();
        let color = match c.color_buffer_type() {
            Some(glutin::config::ColorBufferType::Rgb { r_size, g_size, b_size }) => {
                r_size as i32 + g_size as i32 + b_size as i32
            }
            _ => 24,
        };
        (color, c.depth_size() as i32, c.stencil_size() as i32)
    }
}
