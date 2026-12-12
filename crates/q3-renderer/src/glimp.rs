//! The window and OpenGL context the renderer draws into.
//!
//! The `GLimp_*` functions of the platform code (`unix/linux_glimp.c`,
//! `macosx/macosx_glimp.m`) as a trait, implemented by `q3-platform`.
//! The renderer uses the fixed-function pipeline of OpenGL 1.x, so the
//! context must be a compatibility (legacy) context: on macOS that is the
//! 2.1 legacy profile.

use std::ffi::c_void;
use std::sync::Arc;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// The video mode the renderer asks for (`r_mode`, `r_fullscreen`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoMode {
    pub width: i32,
    pub height: i32,
    pub fullscreen: bool,
    /// Bits per color (`r_colorbits`, 0 = desktop default).
    pub color_bits: i32,
    pub depth_bits: i32,
    pub stencil_bits: i32,
    /// Draw at the display's full resolution (Retina: 2x the mode in
    /// pixels). Off, the drawable and `glConfig` use the mode's size in
    /// points, as the C engine and ioquake3's SDL window do.
    pub high_dpi: bool,
    /// Multisample antialiasing: samples per pixel, 0 for none
    /// (ioq3 `r_ext_multisample`).
    pub samples: i32,
    /// `r_fbo` (our extension): draw the frame into a floating-point
    /// buffer and present it through a shader. The samples then go to
    /// that buffer, not the window.
    pub fbo: bool,
    /// `r_supersample` (our extension, with `fbo`): the scene buffer is
    /// this many times the drawable in each direction (1 = off, 2 = 4
    /// samples per pixel), averaged down by the present pass. `glConfig`
    /// gets the scene buffer's size.
    pub supersample: i32,
}

/// How [`GlWindow::present`] turns the floating-point frame into the
/// window's pixels: retail's `R_SetColorMappings` ramp, computed instead
/// of looked up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresentParams {
    /// `r_gamma`.
    pub gamma: f32,
    /// `tr.overbrightBits`: the frame is scaled by `2^bits`.
    pub overbright_bits: i32,
    /// `r_tonemap`: a soft shoulder instead of the clip at white.
    pub tonemap: bool,
}

impl Default for PresentParams {
    fn default() -> Self {
        PresentParams { gamma: 1.0, overbright_bits: 0, tonemap: false }
    }
}

/// What the platform reports about the context it created.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContextInfo {
    /// The drawable size in pixels (may differ from the requested mode on
    /// high-dpi displays or when the window manager resizes it).
    pub width: i32,
    pub height: i32,
    pub color_bits: i32,
    pub depth_bits: i32,
    pub stencil_bits: i32,
    pub fullscreen: bool,
    /// The display refresh rate in Hz, 0 if unknown.
    pub display_frequency: i32,
}

/// `GLimp_*`: the platform's window and GL context.
pub trait GlWindow {
    /// `GLimp_Init` / mode change: creates (or recreates) the window and a
    /// current OpenGL compatibility context for `mode`. `None` if it
    /// failed (the renderer then tries a fallback mode, as `GLimp_Init`
    /// does with `r_mode 3`).
    fn set_mode(&mut self, mode: VideoMode) -> Option<ContextInfo>;
    /// The current drawable size, after window resizes.
    fn drawable_size(&self) -> (i32, i32);
    /// `qwglGetProcAddress` / `dlsym`: a GL entry point of the current
    /// context, null if missing.
    fn get_proc_address(&self, name: &str) -> *const c_void;
    /// `GLimp_EndFrame`: presents the back buffer.
    fn swap_buffers(&mut self);

    /// `RB_DrawBuffer`, at the start of each frame: notify the presentation
    /// pass which buffer receives the scene. True if the platform bound
    /// its own scene buffer (`r_fbo`): the renderer then leaves
    /// `glDrawBuffer` alone.
    fn set_draw_buffer(&mut self, _buffer: u32) -> bool {
        false
    }
    /// `r_fbo`: draws the frame into the window's back buffer (overbright,
    /// gamma and tonemapping included), right before the swap. True if it
    /// did: the back buffer then holds the final picture, and a screenshot
    /// taken now needs no gamma correction of its own.
    fn present(&mut self) -> bool {
        false
    }
    /// `r_fbo`: the settings of [`GlWindow::present`].
    fn set_present(&mut self, _params: PresentParams) {}
    /// `r_fbo`: make what was drawn so far readable by `glReadPixels`
    /// (a multisampled buffer is not); before flares read the depth.
    fn prepare_read(&mut self) {}
    /// `GLimp_SetGamma`: hardware gamma ramps (256 entries each); false if
    /// not supported (the renderer then brightens the textures instead).
    fn set_gamma(&mut self, _red: &[u16; 256], _green: &[u16; 256], _blue: &[u16; 256]) -> bool {
        false
    }
    /// True if the gamma of [`GlWindow::set_gamma`] only affects the
    /// game's drawable, not the whole display (the C macOS build applies
    /// it in a shader pass): `R_SetColorMappings` then allows overbright
    /// bits in windowed mode too, as that build does (`Q3_GL_LINKED`).
    fn windowed_gamma(&self) -> bool {
        false
    }
    /// `r_bloom` (our extension): adds a glow around the bright parts of
    /// the 3D view at `viewport` (x, y from the lower left, width, height,
    /// in window pixels) to the draw buffer. `threshold` and `intensity`
    /// are in framebuffer units. Leaves the GL state as it found it.
    fn bloom(&mut self, _viewport: [i32; 4], _threshold: f32, _intensity: f32) {}
    /// `r_ssao` (our extension): darkens creases and contact points of the
    /// 3D view at `viewport` (as for [`GlWindow::bloom`]) from its depth
    /// buffer; `projection` is the view's projection matrix, `radius` the
    /// reach in world units; `show` replaces the view with the occlusion
    /// (`r_ssao 2`). Leaves the GL state as it found it.
    fn ssao(&mut self, _viewport: [i32; 4], _projection: &[f32; 16], _radius: f32, _intensity: f32, _show: bool) {}
    /// `r_swapInterval`: vsync interval (0 = off), applied by `GLimp_Init`
    /// and whenever the cvar changes.
    fn set_swap_interval(&mut self, _interval: i32) {}
    /// `GLimp_Shutdown`: destroys the context (and the window if
    /// `destroy_window`).
    fn shutdown(&mut self, destroy_window: bool);
}

/// What a GPU API needs to make a presentable surface on the window: its
/// raw window and display handles (winit's `Arc<Window>` is one).
pub trait SurfaceHandle: HasWindowHandle + HasDisplayHandle + Send + Sync {}

impl<T: HasWindowHandle + HasDisplayHandle + Send + Sync + ?Sized> SurfaceHandle for T {}

/// The platform window without an OpenGL context, for renderers that make
/// their own surface on it (our extension: the wgpu renderer). The
/// window half of `GLimp_*`.
pub trait SurfaceWindow {
    /// `GLimp_Init` / mode change: creates (or reuses) the window for
    /// `mode` and returns what it got, with the handles to draw into.
    /// `None` if it failed (the renderer then tries the fallback mode).
    /// [`ContextInfo`]'s bit counts are what the renderer will make its
    /// own buffers with.
    fn set_mode(&mut self, mode: VideoMode) -> Option<(ContextInfo, Arc<dyn SurfaceHandle>)>;
    /// The current drawable size in pixels, after window resizes.
    fn drawable_size(&self) -> (i32, i32);
    /// `GLimp_Shutdown`: lets go of the window (destroys it if
    /// `destroy_window`).
    fn shutdown(&mut self, destroy_window: bool);
}
