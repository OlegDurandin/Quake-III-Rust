//! The macOS OpenGL context: NSOpenGL with the legacy profile.
//!
//! Port of `GLimp_SetMode` / `CreateGameWindow` of
//! `macosx/macosx_glimp.m`: an `NSOpenGLPixelFormat` with
//! `NSOpenGLProfileVersionLegacy` (OpenGL 2.1 with the fixed-function
//! pipeline) and an `NSOpenGLContext` attached to winit's content view.
//! glutin can't be used here: its CGL backend always picks a core profile.
#![allow(deprecated)] // all of NSOpenGL is deprecated, and all we need

use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::{AllocAnyThread, MainThreadMarker, msg_send};
use objc2_app_kit::{
    NSOpenGLContext, NSOpenGLContextParameter, NSOpenGLPFAAccelerated, NSOpenGLPFAAlphaSize, NSOpenGLPFAColorSize,
    NSOpenGLPFADepthSize, NSOpenGLPFADoubleBuffer, NSOpenGLPFAMultisample, NSOpenGLPFAOpenGLProfile,
    NSOpenGLPFASampleBuffers, NSOpenGLPFASamples, NSOpenGLPFAStencilSize,
    NSOpenGLPixelFormat, NSOpenGLPixelFormatAttribute, NSOpenGLProfileVersionLegacy, NSView,
};
use q3_renderer::glimp::VideoMode;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::window::GlContext;

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
const RTLD_LAZY: c_int = 1;
const OPENGL_FRAMEWORK: &std::ffi::CStr = c"/System/Library/Frameworks/OpenGL.framework/OpenGL";

/// An `NSOpenGLContext` current on the main thread, drawing into the
/// window's view.
pub(crate) struct NsGlContext {
    ctx: Retained<NSOpenGLContext>,
    /// Keeps the view alive while the context draws into it.
    _view: Retained<NSView>,
    mtm: MainThreadMarker,
    /// `dlopen` of OpenGL.framework, for `get_proc_address`.
    lib: *mut c_void,
    bits: (i32, i32, i32),
}

/// `NSOpenGLPixelFormat` for the legacy profile; tries without stencil,
/// then with a 16-bit depth buffer, like the fallbacks of `GLW_SetMode`.
/// With `mode.samples` (ioq3 `r_ext_multisample`) each is tried
/// multisampled first.
fn pixel_format(mode: &VideoMode) -> Option<Retained<NSOpenGLPixelFormat>> {
    let color = if mode.color_bits > 16 || mode.color_bits <= 0 { 24 } else { 16 };
    let depth = if mode.depth_bits > 0 { mode.depth_bits as u32 } else { 24 };
    let stencil = mode.stencil_bits.max(0) as u32;
    let samples = mode.samples.clamp(0, 16) as u32;
    let tries = [(depth, stencil), (depth, 0), (16, 0)];
    let tries = tries.into_iter().flat_map(|(d, s)| [(d, s, samples), (d, s, 0)]).filter(|t| samples > 0 || t.2 == 0);
    tries.into_iter().find_map(|(depth, stencil, samples)| {
        let mut attrs: Vec<NSOpenGLPixelFormatAttribute> = vec![
            NSOpenGLPFAOpenGLProfile,
            NSOpenGLProfileVersionLegacy,
            NSOpenGLPFADoubleBuffer,
            NSOpenGLPFAAccelerated,
            NSOpenGLPFAColorSize,
            color,
            NSOpenGLPFAAlphaSize,
            if color == 24 { 8 } else { 0 },
            NSOpenGLPFADepthSize,
            depth,
            NSOpenGLPFAStencilSize,
            stencil,
        ];
        if samples > 0 {
            attrs.extend([NSOpenGLPFAMultisample, NSOpenGLPFASampleBuffers, 1, NSOpenGLPFASamples, samples]);
        }
        attrs.push(0);
        let attrs_ptr = NonNull::new(attrs.as_mut_ptr())?;
        // SAFETY: a zero-terminated attribute list that outlives the call
        unsafe { NSOpenGLPixelFormat::initWithAttributes(NSOpenGLPixelFormat::alloc(), attrs_ptr) }
    })
}

/// `getValues:forAttribute:forVirtualScreen:` of the pixel format.
fn pixel_format_value(pf: &NSOpenGLPixelFormat, attr: NSOpenGLPixelFormatAttribute) -> i32 {
    let mut v: i32 = 0;
    let p: *mut i32 = &mut v;
    // SAFETY: `p` points to one GLint, which is what this attribute fills
    unsafe {
        let _: () = msg_send![pf, getValues: p, forAttribute: attr, forVirtualScreen: 0i32];
    }
    v
}

impl NsGlContext {
    /// Creates the context on `window`'s view and makes it current.
    pub(crate) fn new(window: &Window, mode: &VideoMode) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("the GL context must be created on the main thread")?;
        let handle = window.window_handle().map_err(|e| e.to_string())?.as_raw();
        let RawWindowHandle::AppKit(handle) = handle else {
            return Err("not an AppKit window".into());
        };
        // SAFETY: winit's content view, alive as long as the window
        let view: Retained<NSView> =
            unsafe { Retained::retain(handle.ns_view.as_ptr().cast()) }.ok_or("the window has no view")?;

        let pf = pixel_format(mode).ok_or("no legacy OpenGL pixel format")?;
        let ctx = NSOpenGLContext::initWithFormat_shareContext(NSOpenGLContext::alloc(), &pf, None)
            .ok_or("NSOpenGLContext creation failed")?;
        // full-resolution drawables on retina displays (the drawable is the
        // window's physical size), unless the mode asks for points
        view.setWantsBestResolutionOpenGLSurface(mode.high_dpi);
        // views become layer-backed on their own after being added to a
        // window, which breaks their bond with the context: do it first
        // (as glutin does)
        view.setWantsLayer(true);
        ctx.setView(Some(&view), mtm);
        ctx.makeCurrentContext();
        ctx.update(mtm);

        // SAFETY: a constant path; Drop releases the reference after the last swap
        let lib = unsafe { dlopen(OPENGL_FRAMEWORK.as_ptr(), RTLD_LAZY) };
        if lib.is_null() {
            return Err("can't load OpenGL.framework".into());
        }
        let bits = (
            pixel_format_value(&pf, NSOpenGLPFAColorSize),
            pixel_format_value(&pf, NSOpenGLPFADepthSize),
            pixel_format_value(&pf, NSOpenGLPFAStencilSize),
        );
        Ok(NsGlContext { ctx, _view: view, mtm, lib, bits })
    }
}

impl GlContext for NsGlContext {
    fn get_proc_address(&self, name: &str) -> *const c_void {
        let Ok(name) = CString::new(name) else { return std::ptr::null() };
        // SAFETY: a valid handle and a nul-terminated name
        unsafe { dlsym(self.lib, name.as_ptr()) }
    }

    fn swap_buffers(&self) {
        self.ctx.flushBuffer();
    }

    fn resized(&self, _width: u32, _height: u32) {
        self.ctx.update(self.mtm);
    }

    fn set_swap_interval(&self, interval: i32) {
        let v: *const i32 = &interval;
        // SAFETY: the swap interval parameter reads one GLint
        unsafe {
            let _: () = msg_send![&*self.ctx, setValues: v, forParameter: NSOpenGLContextParameter::SwapInterval];
        }
    }

    fn bits(&self) -> (i32, i32, i32) {
        self.bits
    }
}

impl Drop for NsGlContext {
    fn drop(&mut self) {
        NSOpenGLContext::clearCurrentContext();
        self.ctx.clearDrawable();
        // SAFETY: this context owns one successful dlopen reference.
        unsafe { dlclose(self.lib) };
    }
}
