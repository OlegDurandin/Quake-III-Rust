//! Types the engine exchanges with the game modules (game, cgame, ui).
//!
//! Port of the `q_shared.h` parts of the module interfaces: `vmCvar_t`,
//! `qtime_t`, `connstate_t` and `gameState_t`. They are used natively (by
//! the Rust modules and the engine's import implementations); where a QVM
//! sees them, the engine converts to the C layout.

use crate::{MAX_CONFIGSTRINGS, MAX_CVAR_VALUE_STRING};

/// `vmCvar_t`: a module's view of a cvar, refreshed by `Cvar_Update`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VmCvar {
    /// The engine's handle of the cvar (`Cvar_Register` sets it).
    pub handle: i32,
    /// The cvar's modification count when last updated; `-1` forces the
    /// next update.
    pub modification_count: i32,
    pub value: f32,
    pub integer: i32,
    /// The value, at most `MAX_CVAR_VALUE_STRING - 1` bytes as the VMs
    /// see it.
    pub string: String,
}

impl VmCvar {
    /// The longest value a module sees (the C `char string[256]`).
    pub const MAX_STRING: usize = MAX_CVAR_VALUE_STRING - 1;
}

/// `qtime_t`: `struct tm` as `Com_RealTime` fills it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QTime {
    pub tm_sec: i32,
    pub tm_min: i32,
    pub tm_hour: i32,
    pub tm_mday: i32,
    pub tm_mon: i32,
    pub tm_year: i32,
    pub tm_wday: i32,
    pub tm_yday: i32,
    pub tm_isdst: i32,
}

impl QTime {
    /// From the nine `struct tm` fields in C order.
    pub fn from_fields(f: [i32; 9]) -> Self {
        QTime {
            tm_sec: f[0],
            tm_min: f[1],
            tm_hour: f[2],
            tm_mday: f[3],
            tm_mon: f[4],
            tm_year: f[5],
            tm_wday: f[6],
            tm_yday: f[7],
            tm_isdst: f[8],
        }
    }

    /// The nine `struct tm` fields in C order.
    pub fn fields(&self) -> [i32; 9] {
        [
            self.tm_sec,
            self.tm_min,
            self.tm_hour,
            self.tm_mday,
            self.tm_mon,
            self.tm_year,
            self.tm_wday,
            self.tm_yday,
            self.tm_isdst,
        ]
    }
}

/// `connstate_t`. The numeric values cross the VM interfaces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum ConnState {
    #[default]
    Uninitialized = 0,
    /// Not talking to a server.
    Disconnected,
    /// Not used any more, was checking the cd key.
    Authorizing,
    /// Sending request packets to the server.
    Connecting,
    /// Sending challenge packets to the server.
    Challenging,
    /// netchan established, getting the gamestate.
    Connected,
    /// Only during cgame initialization, never during the main loop.
    Loading,
    /// Got the gamestate, waiting for the first frame.
    Primed,
    /// Game views should be displayed.
    Active,
    /// Playing a cinematic or a static pic, not connected to a server.
    Cinematic,
}

/// `gameState_t`: the configstrings. Kept as strings; the cgame's
/// `trap_GetGameState` gets the C layout built from them
/// ([`GameState::to_c_layout`]).
#[derive(Debug, Clone, PartialEq)]
pub struct GameState {
    pub strings: Vec<String>,
}

impl Default for GameState {
    fn default() -> Self {
        GameState { strings: vec![String::new(); MAX_CONFIGSTRINGS] }
    }
}

impl GameState {
    /// Configstring `index`, "" when out of range.
    pub fn get(&self, index: usize) -> &str {
        self.strings.get(index).map_or("", |s| s.as_str())
    }

    /// The C `gameState_t`: `int stringOffsets[MAX_CONFIGSTRINGS]`,
    /// `char stringData[MAX_GAMESTATE_CHARS]`, `int dataCount`. Offset 0 is
    /// the shared empty string, as `CL_ParseGamestate` /
    /// `CL_ConfigstringModified` build it.
    pub fn to_c_layout(&self) -> Vec<u8> {
        use crate::MAX_GAMESTATE_CHARS;
        let mut offsets = vec![0i32; MAX_CONFIGSTRINGS];
        let mut data = vec![0u8; MAX_GAMESTATE_CHARS];
        let mut count = 1usize; // leave a 0 at the start for empty strings
        for (i, s) in self.strings.iter().enumerate().take(MAX_CONFIGSTRINGS) {
            if s.is_empty() {
                continue;
            }
            let bytes = crate::latin1::encode(s);
            if count + bytes.len() + 1 > MAX_GAMESTATE_CHARS {
                break;
            }
            offsets[i] = count as i32;
            data[count..count + bytes.len()].copy_from_slice(&bytes);
            count += bytes.len() + 1;
        }
        let mut out = Vec::with_capacity(MAX_CONFIGSTRINGS * 4 + MAX_GAMESTATE_CHARS + 4);
        for o in offsets {
            out.extend_from_slice(&o.to_le_bytes());
        }
        out.extend_from_slice(&data);
        out.extend_from_slice(&(count as i32).to_le_bytes());
        out
    }
}
