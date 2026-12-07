//! Definitions shared by the engine and the game modules.
//!
//! Port of `code/game/q_shared.h`, `q_shared.c` and `q_math.c`.

pub mod charset;
pub mod game;
pub mod info;
pub mod latin1;
pub mod math;
pub mod modules;
pub mod parse;
pub mod state;
pub mod print;
pub mod strings;
pub mod surfaceflags;
pub mod tr_types;

/// Maximum length of a game-relative path name.
pub const MAX_QPATH: usize = 64;
/// Maximum length of an OS path.
pub const MAX_OSPATH: usize = 256;
/// Maximum length of a string passed between the engine and the game.
pub const MAX_STRING_CHARS: usize = 1024;
/// Maximum number of tokens on a command line.
pub const MAX_STRING_TOKENS: usize = 1024;
/// Maximum length of a single token.
pub const MAX_TOKEN_CHARS: usize = 1024;

pub const MAX_INFO_STRING: usize = 1024;
pub const MAX_INFO_KEY: usize = 1024;
pub const MAX_INFO_VALUE: usize = 1024;
pub const BIG_INFO_STRING: usize = 8192;
pub const BIG_INFO_KEY: usize = 8192;
pub const BIG_INFO_VALUE: usize = 8192;

pub const MAX_NAME_LENGTH: usize = 32;

/// Maximum length of a cvar value string as seen by the VMs (`vmCvar_t`).
pub const MAX_CVAR_VALUE_STRING: usize = 256;

pub const MAX_CLIENTS: usize = 64;
pub const MAX_LOCATIONS: usize = 64;
pub const GENTITYNUM_BITS: u32 = 10;
pub const MAX_GENTITIES: usize = 1 << GENTITYNUM_BITS;
pub const ENTITYNUM_NONE: i32 = MAX_GENTITIES as i32 - 1;
pub const ENTITYNUM_WORLD: i32 = MAX_GENTITIES as i32 - 2;
pub const ENTITYNUM_MAX_NORMAL: i32 = MAX_GENTITIES as i32 - 2;
pub const MAX_MODELS: usize = 256;
pub const MAX_SOUNDS: usize = 256;
pub const MAX_CONFIGSTRINGS: usize = 1024;
pub const CS_SERVERINFO: usize = 0;
pub const CS_SYSTEMINFO: usize = 1;
pub const RESERVED_CONFIGSTRINGS: usize = 2;
pub const MAX_GAMESTATE_CHARS: usize = 16000;

pub const MAX_STATS: usize = 16;
pub const MAX_PERSISTANT: usize = 16;
pub const MAX_POWERUPS: usize = 16;
pub const MAX_WEAPONS: usize = 16;
pub const MAX_PS_EVENTS: usize = 2;

/// Bit vector of area visibility.
pub const MAX_MAP_AREA_BYTES: usize = 32;

/// Command execution timing for `Cbuf_ExecuteText`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecWhen {
    /// Don't return until completed.
    Now,
    /// Insert at the current position, but don't run yet.
    Insert,
    /// Add to the end of the command buffer.
    Append,
}

impl ExecWhen {
    pub fn from_i32(v: i32) -> Option<Self> {
        match v {
            0 => Some(Self::Now),
            1 => Some(Self::Insert),
            2 => Some(Self::Append),
            _ => None,
        }
    }
}
