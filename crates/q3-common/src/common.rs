//! The engine core shared by the server and the client: the state that the
//! C code keeps in globals (`cvar_vars`, `cmd_text`, `cmd_argv`, the file
//! system, the network sockets and the collision map).
//!
//! The frame loop itself (`Com_Frame`) lives in the binary, above the server
//! and the client.

use std::time::Instant;

use crate::cm::ClipMap;
use crate::cmd::{CmdArgs, CommandBuffer, CommandRegistry};
use crate::cvar::Cvars;
use crate::fs::FileSystem;
use crate::net::Net;

/// Which subsystem implements a registered console command. Each subsystem
/// dispatches on the command name itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdOwner {
    Common,
    Server,
    Client,
}

/// The engine core (see the module docs).
pub struct Common {
    pub cvars: Cvars,
    /// Registered console commands.
    pub cmds: CommandRegistry<CmdOwner>,
    /// `cmd_text`: pending command text.
    pub cbuf: CommandBuffer,
    /// The arguments of the command being executed (`Cmd_Argv`).
    pub args: CmdArgs,
    pub fs: FileSystem,
    pub net: Net,
    /// The collision world, shared by the server and the client.
    pub cm: ClipMap,
    /// `com_frameTime`: the time the current frame started.
    pub frame_time: i32,
    start: Instant,
}

impl Common {
    pub fn new(mut cvars: Cvars, fs: FileSystem) -> Self {
        let cm = ClipMap::new(&mut cvars);
        Common {
            cvars,
            cmds: CommandRegistry::new(),
            cbuf: CommandBuffer::new(),
            args: CmdArgs::default(),
            fs,
            net: Net::new(),
            cm,
            frame_time: 0,
            start: Instant::now(),
        }
    }

    /// `Sys_Milliseconds`: time since the engine started.
    pub fn milliseconds(&self) -> i32 {
        self.start.elapsed().as_millis() as i32
    }

    /// `Cmd_TokenizeString`: makes `text` the current command.
    pub fn tokenize(&mut self, text: &str) {
        self.args = CmdArgs::tokenize(text);
    }
}

/// `Com_RealTime`: the local wall clock as `qtime_t` fields
/// `[sec, min, hour, mday, mon, year - 1900, wday, yday, isdst]`, and the
/// seconds since the epoch.
pub fn real_time() -> ([i32; 9], i64) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // civil-from-days (UTC; the original used localtime)
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (hour, min, sec) = (rem / 3600, rem % 3600 / 60, rem % 60);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mday = doy - (153 * mp + 2) / 5 + 1;
    let mon = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(mon <= 2);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    const CUM: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let yday = CUM[(mon - 1) as usize] + mday - 1 + i64::from(leap && mon > 2);
    let wday = (days + 4).rem_euclid(7);
    (
        [sec, min, hour, mday, mon - 1, year - 1900, wday, yday, 0].map(|v| v as i32),
        secs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_time_is_sane() {
        let (t, secs) = real_time();
        assert!(secs > 1_700_000_000);
        assert!((0..60).contains(&t[0]) && (0..24).contains(&t[2]));
        assert!((1..=31).contains(&t[3]) && (0..12).contains(&t[4]));
        assert!(t[5] >= 123 && (0..7).contains(&t[6]) && (0..366).contains(&t[7]));
    }
}
