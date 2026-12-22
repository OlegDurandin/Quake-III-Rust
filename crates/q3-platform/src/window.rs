//! The game window and its OpenGL context (`GLimp_*`).
//!
//! Port of `GLimp_Init`, `GLimp_SetMode`, `GLimp_EndFrame` and
//! `GLimp_Shutdown` (`unix/linux_glimp.c`, `macosx/macosx_glimp.m`; ioq3
//! `sdl/sdl_glimp.c`). The renderer draws with fixed-function OpenGL 1.x,
//! so the context is a compatibility one: the legacy 2.1 profile on macOS
//! (created through NSOpenGL, as glutin only creates core contexts there),
//! a compatibility-profile context through glutin elsewhere.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;

use q3_renderer::glimp::{ContextInfo, GlWindow, PresentParams, VideoMode};
use q3_shared::com_printf;
use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Fullscreen, Window, WindowAttributes};

use crate::active::active_event_loop;

/// `WINDOW_CLASS_NAME`: the original window title; the title used is
/// [`q3_common::product::get`]`().window_title`.
pub const WINDOW_TITLE: &str = "Quake 3: Arena";

/// The winit window, shared by the GL code and the input code (which
/// grabs the pointer); empty while no window exists.
#[derive(Clone, Default)]
pub struct SharedWindow(Rc<RefCell<Option<Arc<Window>>>>);

impl SharedWindow {
    pub fn get(&self) -> Option<Arc<Window>> {
        self.0.borrow().clone()
    }

    pub(crate) fn set(&self, w: Option<Arc<Window>>) {
        *self.0.borrow_mut() = w;
    }
}

/// A current OpenGL context on the window.
pub(crate) trait GlContext {
    fn get_proc_address(&self, name: &str) -> *const c_void;
    fn swap_buffers(&self);
    /// The window's drawable changed size.
    fn resized(&self, width: u32, height: u32);
    /// `r_swapInterval`.
    fn set_swap_interval(&self, interval: i32);
    /// Color, depth and stencil bits of the pixel format.
    fn bits(&self) -> (i32, i32, i32);
}

/// How the OpenGL context is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlBackend {
    /// glutin: EGL, GLX or WGL compatibility context. On macOS glutin's
    /// CGL backend only makes 3.2/4.1 core contexts, which have no
    /// fixed-function pipeline.
    Glutin,
    /// NSOpenGL with the legacy (2.1) profile.
    #[cfg(target_os = "macos")]
    NsOpenGl,
}

impl Default for GlBackend {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        return GlBackend::NsOpenGl;
        #[cfg(not(target_os = "macos"))]
        GlBackend::Glutin
    }
}

/// The platform window: implements the renderer's `GLimp_*` contract.
pub struct PlatformWindow {
    window: SharedWindow,
    backend: GlBackend,
    title: String,
    swap_interval: i32,
    /// The drawable size the context was last told about.
    size: (u32, u32),
    /// The shader gamma pass of the current context (`GLW_InitGamma`);
    /// dropped before the context.
    gamma: Option<crate::gamma::GammaPass>,
    /// `r_bloom` of the current context, made on first use (`Some(None)`:
    /// not available); dropped before the context.
    bloom: Option<Option<crate::bloom::BloomPass>>,
    /// `r_ssao`, like `bloom`.
    ssao: Option<Option<crate::ssao::SsaoPass>>,
    /// `r_fbo`: the scene buffer of the current context and mode.
    scene: Option<crate::scene::SceneTarget>,
    /// `r_supersample`: the scene buffer's size over the drawable's, in
    /// each direction (1 without a scene buffer).
    supersample: i32,
    /// Its settings, kept across mode changes.
    present_params: PresentParams,
    /// The frame went through [`GlWindow::present`]: no gamma pass at the
    /// swap.
    presented: bool,
    ctx: Option<Box<dyn GlContext>>,
    draw_to_back: bool,
    /// The context draws at the display's full resolution
    /// ([`VideoMode::high_dpi`]); otherwise in points.
    high_dpi: bool,
}

/// The drawable size of `window` in pixels: its physical size at full
/// resolution, else its size in points.
pub(crate) fn drawable_px(window: &Window, high_dpi: bool) -> winit::dpi::PhysicalSize<u32> {
    let s = window.inner_size();
    if high_dpi {
        s
    } else {
        let l = s.to_logical::<f64>(window.scale_factor());
        winit::dpi::PhysicalSize::new(l.width.round() as u32, l.height.round() as u32)
    }
}

impl PlatformWindow {
    /// A window that doesn't exist yet: [`GlWindow::set_mode`] creates it,
    /// inside [`crate::with_active_event_loop`].
    pub fn new(window: SharedWindow) -> Self {
        Self::with_backend(window, GlBackend::default())
    }

    pub fn with_backend(window: SharedWindow, backend: GlBackend) -> Self {
        PlatformWindow { window, backend, ctx: None, title: q3_common::product::get().window_title.to_string(), swap_interval: 0, size: (0, 0), gamma: None, bloom: None, ssao: None, scene: None, supersample: 1, present_params: PresentParams::default(), presented: false, draw_to_back: true, high_dpi: true }
    }

    /// The window shared with the input code.
    pub fn shared(&self) -> &SharedWindow {
        &self.window
    }

    /// `r_swapInterval`: 0 (the default) doesn't wait for the vertical
    /// retrace.
    pub fn set_swap_interval(&mut self, interval: i32) {
        self.swap_interval = interval;
        if let Some(ctx) = &self.ctx {
            ctx.set_swap_interval(interval);
        }
    }

    fn attributes(&self, el: &ActiveEventLoop, mode: &VideoMode) -> WindowAttributes {
        window_attributes(el, &self.title, mode)
    }

    /// Creates the window (unless it can be kept) and the context.
    fn create(&mut self, el: &ActiveEventLoop, mode: &VideoMode) -> Result<(), String> {
        let attrs = self.attributes(el, mode);
        self.gamma = None;
        self.bloom = None;
        self.ssao = None;
        self.scene = None;
        match self.backend {
            #[cfg(target_os = "macos")]
            GlBackend::NsOpenGl => {
                let window = match self.window.get() {
                    Some(w) => {
                        apply_mode(&w, mode);
                        w
                    }
                    None => Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?),
                };
                self.window.set(Some(window.clone()));
                self.high_dpi = mode.high_dpi;
                self.ctx = Some(Box::new(crate::gl_macos::NsGlContext::new(&window, mode)?));
            }
            GlBackend::Glutin => {
                // the pixel format is chosen with the window (X11 visuals,
                // WGL), so the window is recreated with the context
                self.window.set(None);
                // glutin surfaces are always full resolution
                self.high_dpi = true;
                let (window, ctx) = crate::gl_glutin::create(el, attrs, mode)?;
                self.window.set(Some(Arc::new(window)));
                self.ctx = Some(Box::new(ctx));
            }
        }
        Ok(())
    }

    fn context_info(&self) -> Option<ContextInfo> {
        let window = self.window.get()?;
        let ctx = self.ctx.as_ref()?;
        let size = drawable_px(&window, self.high_dpi);
        let (color_bits, depth_bits, stencil_bits) = ctx.bits();
        let display_frequency = display_frequency(&window);
        let ss = self.supersample as u32;
        Some(ContextInfo {
            width: (size.width * ss) as i32,
            height: (size.height * ss) as i32,
            color_bits,
            depth_bits,
            stencil_bits,
            fullscreen: window.fullscreen().is_some(),
            display_frequency,
        })
    }
}

/// The attributes of a new game window for `mode`.
pub(crate) fn window_attributes(el: &ActiveEventLoop, title: &str, mode: &VideoMode) -> WindowAttributes {
    let attrs = Window::default_attributes()
        .with_title(title.to_string())
        .with_inner_size(LogicalSize::new(mode.width.max(1), mode.height.max(1)))
        // a mode change is a vid_restart: the window keeps its size
        .with_resizable(false)
        .with_active(crate::takes_focus());
    if mode.fullscreen {
        attrs.with_fullscreen(Some(Fullscreen::Borderless(el.primary_monitor())))
    } else {
        attrs
    }
}

/// The display refresh rate of `window`'s monitor in Hz, 0 if unknown.
pub(crate) fn display_frequency(window: &Window) -> i32 {
    window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(0, |mhz| ((mhz + 500) / 1000) as i32)
}

/// Switches an existing window to `mode`.
pub(crate) fn apply_mode(window: &Window, mode: &VideoMode) {
    if mode.fullscreen {
        if window.fullscreen().is_none() {
            window.set_fullscreen(Some(Fullscreen::Borderless(window.current_monitor())));
        }
    } else {
        if window.fullscreen().is_some() {
            window.set_fullscreen(None);
        }
        let _ = window.request_inner_size(LogicalSize::new(mode.width.max(1), mode.height.max(1)));
    }
}

impl PlatformWindow {
    /// The size the frame is drawn at: the drawable's, times
    /// `r_supersample`.
    fn scene_size(&self) -> (i32, i32) {
        let (w, h) = self.drawable_size();
        (w * self.supersample, h * self.supersample)
    }

    /// `r_fbo`: (re)makes the scene buffer for `mode` in the current
    /// context. The post passes are made again too, as what they read
    /// changes with it.
    fn setup_scene(&mut self, mode: &VideoMode) {
        self.bloom = None;
        self.ssao = None;
        self.scene = None;
        self.supersample = 1;
        self.presented = false;
        let Some(ctx) = &self.ctx else { return };
        if mode.fbo {
            self.scene = crate::scene::SceneTarget::new(&|name| ctx.get_proc_address(name), mode.samples);
            match &mut self.scene {
                Some(s) => {
                    s.set_params(self.present_params);
                    self.supersample = mode.supersample.clamp(1, 2);
                    com_printf!(
                        "...using a floating-point scene buffer ({} samples, {}x size)\n",
                        mode.samples.max(0),
                        self.supersample
                    );
                }
                None => com_printf!("WARNING: r_fbo needs GLSL 1.20 and framebuffer objects\n"),
            }
        }
    }
}

impl GlWindow for PlatformWindow {
    /// `GLimp_EndFrame`: forward renderer interval changes to the platform context.
    fn set_swap_interval(&mut self, interval: i32) {
        PlatformWindow::set_swap_interval(self, interval);
    }

    /// `GLimp_Init` / `GLimp_SetMode`.
    fn set_mode(&mut self, mode: VideoMode) -> Option<ContextInfo> {
        if self.ctx.is_some()
            && let Some(window) = self.window.get()
        {
            // the context survives a mode change: only the window changes
            apply_mode(&window, &mode);
            window.set_visible(true);
            self.setup_scene(&mode);
            return self.context_info();
        }
        // r_fbo: the samples are the scene buffer's, not the window's
        let window_mode = VideoMode { samples: if mode.fbo { 0 } else { mode.samples }, ..mode };
        let created = active_event_loop(|el| self.create(el, &window_mode));
        match created {
            None => {
                com_printf!("GLimp_SetMode: no event loop to create the window in\n");
                return None;
            }
            Some(Err(e)) => {
                com_printf!("GLimp_SetMode: {}\n", e);
                self.ctx = None;
                return None;
            }
            Some(Ok(())) => {}
        }
        if let Some(ctx) = &self.ctx {
            ctx.set_swap_interval(self.swap_interval);
            // GLW_InitGamma (the C macOS build: shader based gamma)
            self.gamma = crate::gamma::GammaPass::new(&|name| ctx.get_proc_address(name));
            if self.gamma.is_some() {
                com_printf!("...using shader based gamma\n");
            }
        }
        self.setup_scene(&mode);
        let info = self.context_info()?;
        let (w, h) = self.drawable_size();
        self.size = (w as u32, h as u32);
        if let Some(w) = self.window.get().filter(|_| crate::takes_focus()) {
            w.focus_window();
        }
        Some(info)
    }

    /// `GLimp_SetGamma` through the shader pass.
    fn set_gamma(&mut self, red: &[u16; 256], green: &[u16; 256], blue: &[u16; 256]) -> bool {
        match &mut self.gamma {
            Some(g) => {
                g.set_gamma(red, green, blue);
                true
            }
            None => false,
        }
    }

    /// The shader gamma only touches the game's drawable (as in the C
    /// macOS build), so overbright works in a window.
    fn windowed_gamma(&self) -> bool {
        self.gamma.is_some() || self.scene.is_some()
    }

    fn set_draw_buffer(&mut self, buffer: u32) -> bool {
        self.draw_to_back = buffer == q3_renderer::qgl::GL_BACK;
        let (w, h) = self.scene_size();
        self.scene.as_mut().is_some_and(|s| s.begin(w, h))
    }

    fn present(&mut self) -> bool {
        let (w, h) = self.drawable_size();
        let ss = self.supersample;
        let Some(scene) = self.scene.as_mut().filter(|s| s.active()) else { return false };
        scene.present(w, h);
        self.presented = true;
        if ss == 1 {
            return true;
        }
        // r_supersample: the back buffer is smaller than glConfig says, so
        // reads (screenshots) come from the scene buffer, before the
        // present pass's gamma
        scene.read_from_scene();
        false
    }

    fn set_present(&mut self, params: PresentParams) {
        self.present_params = params;
        if let Some(s) = &mut self.scene {
            s.set_params(params);
        }
    }

    fn prepare_read(&mut self) {
        if let Some(s) = &mut self.scene {
            s.resolve();
        }
    }

    /// `r_bloom` (our extension, see [`crate::bloom`]).
    fn bloom(&mut self, viewport: [i32; 4], threshold: f32, intensity: f32) {
        let view = self.scene.as_mut().and_then(|s| s.resolve());
        let Some(ctx) = &self.ctx else { return };
        let pass = self.bloom.get_or_insert_with(|| {
            let pass = crate::bloom::BloomPass::new(&|name| ctx.get_proc_address(name));
            if pass.is_none() {
                com_printf!("WARNING: r_bloom needs GLSL 1.20 and framebuffer objects\n");
            }
            pass
        });
        if let Some(pass) = pass {
            pass.apply(viewport, view, threshold, intensity);
        }
    }

    /// `r_ssao` (our extension, see [`crate::ssao`]).
    fn ssao(&mut self, viewport: [i32; 4], projection: &[f32; 16], radius: f32, intensity: f32, show: bool) {
        let view = self.scene.as_mut().and_then(|s| s.resolve());
        let size = view.map_or_else(|| self.scene_size(), |v| v.size);
        let Some(ctx) = &self.ctx else { return };
        let pass = self.ssao.get_or_insert_with(|| {
            let pass = crate::ssao::SsaoPass::new(&|name| ctx.get_proc_address(name));
            if pass.is_none() {
                com_printf!("WARNING: r_ssao needs GLSL 1.20 and framebuffer objects\n");
            }
            pass
        });
        if let Some(pass) = pass {
            pass.apply(viewport, view, size, projection, radius, intensity, show);
        }
    }

    fn drawable_size(&self) -> (i32, i32) {
        self.window.get().map_or((0, 0), |w| {
            let s = drawable_px(&w, self.high_dpi);
            (s.width as i32, s.height as i32)
        })
    }

    fn get_proc_address(&self, name: &str) -> *const c_void {
        self.ctx.as_ref().map_or(std::ptr::null(), |c| c.get_proc_address(name))
    }


    /// `GLimp_EndFrame`.
    fn swap_buffers(&mut self) {
        let (Some(ctx), Some(window)) = (&self.ctx, self.window.get()) else { return };
        let s = drawable_px(&window, self.high_dpi);
        if (s.width, s.height) != self.size && s.width > 0 && s.height > 0 {
            ctx.resized(s.width, s.height);
            self.size = (s.width, s.height);
        }
        // GLW_ApplyGamma (r_fbo: done by the present pass)
        if let Some(g) = &mut self.gamma
            && !std::mem::take(&mut self.presented)
        {
            g.apply(s.width as i32, s.height as i32, self.draw_to_back);
        }
        ctx.swap_buffers();
    }

    /// `GLimp_Shutdown`.
    fn shutdown(&mut self, destroy_window: bool) {
        self.gamma = None;
        self.bloom = None;
        self.ssao = None;
        self.scene = None;
        self.ctx = None;
        if let Some(w) = self.window.get() {
            if destroy_window {
                self.window.set(None);
            } else {
                // a fullscreen window must not linger over the desktop
                w.set_fullscreen(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_interval_is_retained_until_context_creation() {
        let mut platform = PlatformWindow::new(SharedWindow::default());
        let renderer_window: &mut dyn GlWindow = &mut platform;
        renderer_window.set_swap_interval(1);
        assert_eq!(platform.swap_interval, 1);
    }
}
