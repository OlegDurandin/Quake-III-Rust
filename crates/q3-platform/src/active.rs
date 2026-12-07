//! Access to winit's active event loop from inside the engine frame.
//!
//! winit 0.30 creates windows only through the `ActiveEventLoop` handed to
//! the application callbacks, but `GLimp_Init` runs deep inside the engine
//! (the renderer calls [`GlWindow::set_mode`](q3_renderer::glimp::GlWindow)
//! during `vid_restart`). The application handler wraps each engine frame
//! in [`with_active_event_loop`], and the window code borrows the loop with
//! [`active_event_loop`] for the duration of that call.

use std::cell::Cell;
use std::ptr;

use winit::event_loop::ActiveEventLoop;

thread_local! {
    static ACTIVE: Cell<*const ActiveEventLoop> = const { Cell::new(ptr::null()) };
}

/// Restores the previous pointer when the scope ends, even on unwind.
struct Restore(*const ActiveEventLoop);

impl Drop for Restore {
    fn drop(&mut self) {
        ACTIVE.with(|a| a.set(self.0));
    }
}

/// Runs `f` with `event_loop` available to [`active_event_loop`].
pub fn with_active_event_loop<R>(event_loop: &ActiveEventLoop, f: impl FnOnce() -> R) -> R {
    let prev = ACTIVE.with(|a| a.replace(event_loop));
    let _restore = Restore(prev);
    f()
}

/// Calls `f` with the active event loop, if called (on the main thread)
/// inside [`with_active_event_loop`].
pub fn active_event_loop<R>(f: impl FnOnce(&ActiveEventLoop) -> R) -> Option<R> {
    let p = ACTIVE.with(Cell::get);
    // SAFETY: the pointer is only non-null while `with_active_event_loop`
    // holds the reference it came from on this thread's stack, and the
    // reference handed to `f` can't outlive this call.
    let el = unsafe { p.as_ref() }?;
    Some(f(el))
}
