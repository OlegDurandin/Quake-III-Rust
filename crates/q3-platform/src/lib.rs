//! The platform layer: the window, its OpenGL context, keyboard and mouse.
//!
//! Replaces `code/unix` (`linux_glimp.c`, `linux_qgl.c`), `code/macosx`
//! and the input half of `code/win32`, following ioquake3's
//! `code/sdl/sdl_glimp.c` and `sdl_input.c`, on top of winit.
//!
//! - [`PlatformWindow`] implements the renderer's
//!   [`GlWindow`](q3_renderer::glimp::GlWindow) (`GLimp_*`);
//!   [`SurfacePlatformWindow`] its
//!   [`SurfaceWindow`](q3_renderer::glimp::SurfaceWindow), a window
//!   without a GL context for the wgpu renderer.
//! - [`Input`] turns winit events into the engine's [`SysEvent`]s
//!   (`Sys_GetEvent`) and grabs the mouse (`IN_Frame`).
//! - [`CpalDevice`] is the sound output device (`SNDDMA_*`, ioq3's
//!   `sdl_snd.c`) on cpal.
//! - [`run`] hands the main thread to winit and calls the engine frame
//!   whenever the event loop is idle.

mod active;
pub mod audio;
pub mod events;
mod bloom;
mod scene;
mod ssao;
mod gamma;
mod gl_glutin;
#[cfg(target_os = "macos")]
mod gl_macos;
pub mod input;
pub mod keymap;
pub mod surface;
pub mod window;

pub use active::{active_event_loop, with_active_event_loop};
pub use audio::CpalDevice;
pub use events::{EventQueue, SysEvent, SysEventKind};
pub use input::{Input, InputFrame};
pub use surface::SurfacePlatformWindow;
pub use window::{GlBackend, PlatformWindow, SharedWindow};

use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the game takes the keyboard focus: at launch, when its window
/// is created and after a mode change. Our extension (`--no-focus`): a
/// benchmark or demo started from a script leaves the focus where it is,
/// so keys typed in another window cannot end the demo (Escape
/// disconnects, as in retail). On macOS such a game never gets the
/// keyboard at all, even when clicked.
static TAKE_FOCUS: AtomicBool = AtomicBool::new(true);

/// Sets whether the game takes the focus; call it before [`run`].
pub fn set_take_focus(take: bool) {
    TAKE_FOCUS.store(take, Ordering::Relaxed);
}

/// Whether the game takes the focus (see [`set_take_focus`]).
pub fn takes_focus() -> bool {
    TAKE_FOCUS.load(Ordering::Relaxed)
}

/// What [`run`] drives: the engine.
pub trait PlatformApp {
    /// Where window and device events go, if anywhere.
    fn input(&mut self) -> Option<&mut Input>;
    /// `Sys_Milliseconds`: the time stamped on queued events.
    fn milliseconds(&self) -> i32;
    /// One engine frame (`Com_Frame`), run inside
    /// [`with_active_event_loop`] so the renderer can create the window.
    /// Returns false to leave the event loop.
    fn frame(&mut self) -> bool;
    /// AppKit can terminate directly from its application menu.
    fn exiting(&mut self) {}
}

struct Runner<'a, A: PlatformApp> {
    app: &'a mut A,
    started: bool,
}

impl<A: PlatformApp> ApplicationHandler for Runner<'_, A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Poll);
        self.started = true;
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let time = self.app.milliseconds();
        if let Some(input) = self.app.input()
            && input.owns_window(id)
        {
            input.handle_window_event(&event, time);
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        let time = self.app.milliseconds();
        if let Some(input) = self.app.input() {
            input.handle_device_event(&event, time);
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.app.exiting();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if !self.started || event_loop.exiting() {
            return;
        }
        if !with_active_event_loop(event_loop, || self.app.frame()) {
            event_loop.exit();
        }
    }
}

/// Runs the winit event loop on this (the main) thread until the app's
/// frame returns false: events are queued as they arrive, and a frame runs
/// each time the loop runs out of events (`ControlFlow::Poll`).
pub fn run(app: &mut impl PlatformApp) -> Result<(), String> {
    let mut builder = EventLoop::builder();
    #[cfg(target_os = "macos")]
    {
        // winit activates the application at launch, and since macOS 14
        // the system grants that to a process started from the active
        // application whatever `activateIgnoringOtherApps` says: only an
        // application that may not be activated keeps the focus away. Its
        // window still shows and draws but never gets the keyboard.
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        if !takes_focus() {
            builder.with_activation_policy(ActivationPolicy::Prohibited);
            builder.with_activate_ignoring_other_apps(false);
        }
    }
    let event_loop = builder.build().map_err(|e| e.to_string())?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut runner = Runner { app, started: false };
    event_loop.run_app(&mut runner).map_err(|e| e.to_string())
}
