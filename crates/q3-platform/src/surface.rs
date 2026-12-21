//! The game window without an OpenGL context (our extension), for
//! renderers that make their own surface on it (the wgpu renderer).
//!
//! The window half of `GLimp_SetMode` / `GLimp_Shutdown`, as in
//! [`PlatformWindow`](crate::PlatformWindow): the same window attributes,
//! mode switches and drawable size, and the same [`SharedWindow`] with the
//! input code.

use std::sync::Arc;

use q3_renderer::glimp::{ContextInfo, SurfaceHandle, SurfaceWindow, VideoMode};
use q3_shared::com_printf;

use crate::active::active_event_loop;
use crate::window::{SharedWindow, apply_mode, display_frequency, drawable_px, window_attributes};

/// What the renderer reports as its pixel format: it makes 8-bit color
/// and a 24-bit depth, 8-bit stencil buffer itself.
const BITS: (i32, i32, i32) = (32, 24, 8);

/// The platform window for a renderer that brings its own GPU surface.
pub struct SurfacePlatformWindow {
    window: SharedWindow,
    title: String,
    /// The drawable is at the display's full resolution
    /// ([`VideoMode::high_dpi`]); otherwise in points.
    high_dpi: bool,
}

impl SurfacePlatformWindow {
    /// A window that doesn't exist yet: [`SurfaceWindow::set_mode`]
    /// creates it, inside [`crate::with_active_event_loop`].
    pub fn new(window: SharedWindow) -> Self {
        SurfacePlatformWindow { window, title: q3_common::product::get().window_title.to_string(), high_dpi: true }
    }

    /// The window shared with the input code.
    pub fn shared(&self) -> &SharedWindow {
        &self.window
    }
}

impl SurfaceWindow for SurfacePlatformWindow {
    /// `GLimp_SetMode`, without the context: an existing window switches
    /// to `mode`, otherwise one is created in the active event loop.
    fn set_mode(&mut self, mode: VideoMode) -> Option<(ContextInfo, Arc<dyn SurfaceHandle>)> {
        let window = match self.window.get() {
            Some(w) => {
                apply_mode(&w, &mode);
                w.set_visible(true);
                w
            }
            None => {
                let created = active_event_loop(|el| el.create_window(window_attributes(el, &self.title, &mode)));
                match created {
                    None => {
                        com_printf!("GLimp_SetMode: no event loop to create the window in\n");
                        return None;
                    }
                    Some(Err(e)) => {
                        com_printf!("GLimp_SetMode: {}\n", e);
                        return None;
                    }
                    Some(Ok(w)) => {
                        let w = Arc::new(w);
                        self.window.set(Some(w.clone()));
                        if crate::takes_focus() {
                            w.focus_window();
                        }
                        w
                    }
                }
            }
        };
        self.high_dpi = mode.high_dpi;
        let size = drawable_px(&window, self.high_dpi);
        let (color_bits, depth_bits, stencil_bits) = BITS;
        let info = ContextInfo {
            width: size.width as i32,
            height: size.height as i32,
            color_bits,
            depth_bits,
            stencil_bits,
            fullscreen: window.fullscreen().is_some(),
            display_frequency: display_frequency(&window),
        };
        Some((info, window))
    }

    fn drawable_size(&self) -> (i32, i32) {
        self.window.get().map_or((0, 0), |w| {
            let s = drawable_px(&w, self.high_dpi);
            (s.width as i32, s.height as i32)
        })
    }

    /// `GLimp_Shutdown`.
    fn shutdown(&mut self, destroy_window: bool) {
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
