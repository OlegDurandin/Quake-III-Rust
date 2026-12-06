//! Console output (`Com_Printf` / `Com_DPrintf`).
//!
//! Printing is a process-wide facility in Quake: any subsystem may print at
//! any time. Output goes to a replaceable sink (the console, a redirect
//! buffer for rcon, stdout by default).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

type Sink = Box<dyn FnMut(&str) + Send>;

static SINK: Mutex<Option<Sink>> = Mutex::new(None);
static DEVELOPER: AtomicBool = AtomicBool::new(false);

/// Installs a new output sink, returning the previous one.
pub fn set_sink(sink: Option<Sink>) -> Option<Sink> {
    std::mem::replace(&mut *SINK.lock().unwrap_or_else(|e| e.into_inner()), sink)
}

/// Enables or disables developer (`Com_DPrintf`) output.
pub fn set_developer(on: bool) {
    DEVELOPER.store(on, Ordering::Relaxed);
}

pub fn developer() -> bool {
    DEVELOPER.load(Ordering::Relaxed)
}

/// Writes text to the current sink.
pub fn print(text: &str) {
    let mut guard = SINK.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_mut() {
        Some(sink) => sink(text),
        None => {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(text.as_bytes());
            let _ = out.flush();
        }
    }
}

/// `Com_Printf`.
#[macro_export]
macro_rules! com_printf {
    ($($arg:tt)*) => {
        $crate::print::print(&::std::format!($($arg)*))
    };
}

/// `Com_DPrintf`: printed only when `developer` is set.
#[macro_export]
macro_rules! com_dprintf {
    ($($arg:tt)*) => {
        if $crate::print::developer() {
            $crate::print::print(&::std::format!($($arg)*))
        }
    };
}
