//! `Com_Error` as a Rust error type.
//!
//! The C engine longjmps back to the main loop on an error. Here the error is
//! propagated with `?` up to the frame loop, which handles it the same way.

use std::fmt;

/// Severity of an engine error (`errorParm_t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// Exit the entire game with a popup window.
    Fatal,
    /// Print to console and disconnect from the game.
    Drop,
    /// Don't kill the server.
    ServerDisconnect,
    /// The client was disconnected by the server.
    Disconnect,
    /// Pop up the "need a CD" dialog.
    NeedCd,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComError {
    pub kind: ErrorKind,
    pub message: String,
}

impl ComError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub fn fatal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Fatal, message)
    }

    pub fn drop(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Drop, message)
    }
}

impl fmt::Display for ComError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ComError {}

pub type Q3Result<T> = Result<T, ComError>;

/// `Com_Error(ERR_DROP, ...)` as an early return.
#[macro_export]
macro_rules! drop_error {
    ($($arg:tt)*) => {
        return Err($crate::error::ComError::drop(::std::format!($($arg)*)))
    };
}

/// `Com_Error(ERR_FATAL, ...)` as an early return.
#[macro_export]
macro_rules! fatal_error {
    ($($arg:tt)*) => {
        return Err($crate::error::ComError::fatal(::std::format!($($arg)*)))
    };
}
