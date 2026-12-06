//! Network protocol definitions shared by the client and the server
//! (`qcommon.h`).

/// Number of old messages that must be kept on client and server for delta
/// compression and ping estimation.
pub const PACKET_BACKUP: usize = 32;
pub const PACKET_MASK: i32 = PACKET_BACKUP as i32 - 1;
/// Max number of usercmd_t in a packet.
pub const MAX_PACKET_USERCMDS: usize = 32;
/// Max string commands buffered for retransmit.
pub const MAX_RELIABLE_COMMANDS: usize = 64;
pub const MAX_DOWNLOAD_WINDOW: usize = 8;
pub const MAX_DOWNLOAD_BLKSIZE: usize = 2048;
/// Max number of usercmds the client keeps (`CMD_BACKUP`); must be a
/// power of two.
pub const CMD_BACKUP: usize = 64;
pub const CMD_MASK: i32 = CMD_BACKUP as i32 - 1;

pub const SNAPFLAG_RATE_DELAYED: i32 = 1;
/// Snapshot used during connection and for zombies.
pub const SNAPFLAG_NOT_ACTIVE: i32 = 2;
/// Toggled every map_restart so transitions can be detected.
pub const SNAPFLAG_SERVERCOUNT: i32 = 4;

/// Server to client message opcodes (`svc_ops_e`).
pub mod svc {
    pub const BAD: i32 = 0;
    pub const NOP: i32 = 1;
    pub const GAMESTATE: i32 = 2;
    pub const CONFIGSTRING: i32 = 3;
    pub const BASELINE: i32 = 4;
    pub const SERVER_COMMAND: i32 = 5;
    pub const DOWNLOAD: i32 = 6;
    pub const SNAPSHOT: i32 = 7;
    pub const EOF: i32 = 8;
}

/// Client to server message opcodes (`clc_ops_e`).
pub mod clc {
    pub const BAD: i32 = 0;
    pub const NOP: i32 = 1;
    pub const MOVE: i32 = 2;
    pub const MOVE_NO_DELTA: i32 = 3;
    pub const CLIENT_COMMAND: i32 = 4;
    pub const EOF: i32 = 5;
}
