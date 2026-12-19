//! Engine core shared by the client and the server (port of `code/qcommon`):
//! console variables, commands, the virtual filesystem and checksums.

pub mod cm;
pub mod cmd;
pub mod common;
pub mod cvar;
pub mod error;
pub mod fs;
pub mod huffman;
pub mod md4;
pub mod msg;
pub mod net;
pub mod netchan;
pub mod product;
pub mod protocol;

pub use error::{ComError, ErrorKind, Q3Result};

/// Network protocol version (`PROTOCOL_VERSION`).
pub const PROTOCOL_VERSION: i32 = 68;
