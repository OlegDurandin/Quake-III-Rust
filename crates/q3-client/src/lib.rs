//! The game client.
//!
//! Port of `code/client` (without the sound mixer, which is phase 8). The C
//! globals `cls`, `cl` and `clc` (`client.h`) become [`ClientStatic`],
//! [`ClientActive`] and [`ClientConnection`], held by [`Client`] together
//! with the console, the key state, the VMs and the renderer and sound
//! interfaces. Code that needs the engine core too runs on a [`ClCtx`].
//!
//! Modules, one per C file:
//! - [`main_loop`] (`cl_main.c`): init, frame, connection state machine,
//!   out-of-band packets, server browser, commands
//! - [`net_chan`] (`cl_net_chan.c`), [`parse`] (`cl_parse.c`)
//! - [`input`] (`cl_input.c`): buttons, usercmds, `CL_WritePacket`
//! - [`keys`] (`cl_keys.c`), [`console`] (`cl_console.c`),
//!   [`scrn`] (`cl_scrn.c`)
//! - [`cgame`] (`cl_cgame.c`), [`ui`] (`cl_ui.c`): the module interfaces
//! - [`modules`]: the cgame and ui as QVMs or native Rust modules
//!   (`q3_cgame::CgameExport`, `q3_ui::UiExport`)
//! - [`cin`] (`cl_cin.c`): RoQ cinematics
//! - [`refapi`] (`tr_public.h`), [`sound`] (`snd_public.h`): the renderer
//!   and sound interfaces

pub mod cgame;
pub mod cin;
pub mod console;
pub mod input;
pub mod keys;
pub mod main_loop;
pub mod modules;
pub mod net_chan;
pub mod parse;
pub mod refapi;
pub mod scrn;
pub mod sound;
pub mod ui;

use q3_common::common::Common;
use q3_common::net::NetAdr;
use q3_common::netchan::Netchan;
use q3_common::protocol::{CMD_BACKUP, MAX_RELIABLE_COMMANDS, PACKET_BACKUP};
use q3_shared::math::Vec3;
use q3_shared::state::{EntityState, PlayerState, UserCmd};
use q3_shared::{MAX_GENTITIES, MAX_MAP_AREA_BYTES};

pub use q3_shared::modules::{ConnState, GameState};

/// Time between connection packet retransmits (`RETRANSMIT_TIMEOUT`).
pub const RETRANSMIT_TIMEOUT: i32 = 3000;
/// `MAX_PARSE_ENTITIES`.
pub const MAX_PARSE_ENTITIES: usize = 2048;
/// `MAX_JOYSTICK_AXIS`.
pub const MAX_JOYSTICK_AXIS: usize = 6;
/// `MAX_GLOBAL_SERVERS`.
pub const MAX_GLOBAL_SERVERS: usize = 4096;
/// `MAX_OTHER_SERVERS`.
pub const MAX_OTHER_SERVERS: usize = 128;
/// `MAX_PINGREQUESTS`.
pub const MAX_PINGREQUESTS: usize = 32;
/// `MAX_SERVERSTATUSREQUESTS`.
pub const MAX_SERVERSTATUSREQUESTS: usize = 16;

// key catchers (`KEYCATCH_*`, q_shared.h)
pub const KEYCATCH_CONSOLE: i32 = 0x0001;
pub const KEYCATCH_UI: i32 = 0x0002;
pub const KEYCATCH_MESSAGE: i32 = 0x0004;
pub const KEYCATCH_CGAME: i32 = 0x0008;

/// `clSnapshot_t`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClSnapshot {
    /// Cleared if delta parsing was invalid.
    pub valid: bool,
    /// Rate delayed and dropped commands.
    pub snap_flags: i32,
    /// Server time the message is valid for (in msec).
    pub server_time: i32,
    /// Copied from netchan incoming_sequence.
    pub message_num: i32,
    /// messageNum the delta is from.
    pub delta_num: i32,
    /// Time from when cmdNum-1 was sent to time packet was received.
    pub ping: i32,
    /// Portal area visibility bits.
    pub areamask: [u8; MAX_MAP_AREA_BYTES],
    /// The next cmdNum the server is expecting.
    pub cmd_num: i32,
    /// Complete information about the current player at this time.
    pub ps: PlayerState,
    /// All of the entities that need to be presented.
    pub num_entities: i32,
    /// At the time of this snapshot.
    pub parse_entities_num: i32,
    /// Execute all commands up to this before making the snapshot current.
    pub server_command_num: i32,
}

impl Default for ClSnapshot {
    fn default() -> Self {
        ClSnapshot {
            valid: false,
            snap_flags: 0,
            server_time: 0,
            message_num: 0,
            delta_num: 0,
            ping: 0,
            areamask: [0; MAX_MAP_AREA_BYTES],
            cmd_num: 0,
            ps: PlayerState::default(),
            num_entities: 0,
            parse_entities_num: 0,
            server_command_num: 0,
        }
    }
}

/// `outPacket_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OutPacket {
    /// cl.cmdNumber when packet was sent.
    pub p_cmd_number: i32,
    /// usercmd serverTime when packet was sent.
    pub p_server_time: i32,
    /// cls.realtime when packet was sent.
    pub p_realtime: i32,
}

/// `clientActive_t`: wiped completely at every new gamestate, potentially
/// several times during an established connection.
#[derive(Debug, Clone)]
pub struct ClientActive {
    /// It requires several frames in a timeout condition to disconnect.
    pub timeoutcount: i32,
    /// Latest received from server.
    pub snap: ClSnapshot,
    /// May be paused during play.
    pub server_time: i32,
    /// To prevent time from flowing backwards.
    pub old_server_time: i32,
    /// To check tournament restarts.
    pub old_frame_server_time: i32,
    /// cl.serverTime = cls.realtime + cl.serverTimeDelta.
    pub server_time_delta: i32,
    /// Set if any cgame frame has been forced to extrapolate.
    pub extrapolated_snapshot: bool,
    /// Set on parse of any valid packet.
    pub new_snapshots: bool,
    /// Configstrings.
    pub game_state: GameState,
    /// Extracted from CS_SERVERINFO.
    pub mapname: String,
    /// Index (not anded off) into parse_entities.
    pub parse_entities_num: i32,
    /// Added to by mouse events.
    pub mouse_dx: [i32; 2],
    pub mouse_dy: [i32; 2],
    pub mouse_index: i32,
    /// Set by joystick events.
    pub joystick_axis: [i32; MAX_JOYSTICK_AXIS],
    /// Current weapon to add to the usercmd (from the cgame).
    pub cgame_user_cmd_value: i32,
    pub cgame_sensitivity: f32,
    /// cmds[cmdNumber] is the predicted command, [cmdNumber-1] is the last
    /// properly generated command.
    pub cmds: [UserCmd; CMD_BACKUP],
    /// Incremented each frame.
    pub cmd_number: i32,
    /// Information about each packet we have sent out.
    pub out_packets: [OutPacket; PACKET_BACKUP],
    /// The client's idea of the view angles, sent to the server each frame.
    pub viewangles: Vec3,
    /// Included in each client message so the server can tell if it is
    /// for a prior map_restart.
    pub server_id: i32,
    pub snapshots: Vec<ClSnapshot>,
    /// For delta compression when not in previous frame.
    pub entity_baselines: Vec<EntityState>,
    pub parse_entities: Vec<EntityState>,
}

impl Default for ClientActive {
    fn default() -> Self {
        ClientActive {
            timeoutcount: 0,
            snap: ClSnapshot::default(),
            server_time: 0,
            old_server_time: 0,
            old_frame_server_time: 0,
            server_time_delta: 0,
            extrapolated_snapshot: false,
            new_snapshots: false,
            game_state: GameState::default(),
            mapname: String::new(),
            parse_entities_num: 0,
            mouse_dx: [0; 2],
            mouse_dy: [0; 2],
            mouse_index: 0,
            joystick_axis: [0; MAX_JOYSTICK_AXIS],
            cgame_user_cmd_value: 0,
            cgame_sensitivity: 0.0,
            cmds: [UserCmd::default(); CMD_BACKUP],
            cmd_number: 0,
            out_packets: [OutPacket::default(); PACKET_BACKUP],
            viewangles: Vec3::ZERO,
            server_id: 0,
            snapshots: vec![ClSnapshot::default(); PACKET_BACKUP],
            entity_baselines: vec![EntityState::default(); MAX_GENTITIES],
            parse_entities: vec![EntityState::default(); MAX_PARSE_ENTITIES],
        }
    }
}

/// The most timedemo frame durations kept (`MAX_TIMEDEMO_DURATIONS` is
/// 4096 in ioq3, a ring; ours keep every frame of a long demo).
pub const TIME_DEMO_MAX_DURATIONS: usize = 1 << 16;

/// `clientConnection_t`: wiped when disconnecting from a server, either to
/// go to a full screen console, play a demo, or connect to a different
/// server.
#[derive(Debug)]
pub struct ClientConnection {
    pub client_num: i32,
    /// For retransmits during connection.
    pub last_packet_sent_time: i32,
    /// For timeouts.
    pub last_packet_time: i32,
    pub server_address: NetAdr,
    /// For connection retransmits.
    pub connect_time: i32,
    /// For display on the connection dialog.
    pub connect_packet_count: i32,
    /// For display on the connection dialog.
    pub server_message: String,
    /// From the server to use for connecting.
    pub challenge: i32,
    /// From the server for checksum calculations.
    pub checksum_feed: i32,

    // our reliable messages that go to the server
    pub reliable_sequence: i32,
    /// The last one the server has executed.
    pub reliable_acknowledge: i32,
    pub reliable_commands: Vec<String>,

    /// Server message (unreliable) sequence; not cleared at level changes.
    pub server_message_sequence: i32,
    /// Reliable messages received from the server.
    pub server_command_sequence: i32,
    /// Last server command grabbed or executed with CL_GetServerCommand.
    pub last_executed_server_command: i32,
    pub server_commands: Vec<String>,

    // file transfer from the server
    /// The open download file (`clc.download`), written whole on completion
    /// is not possible since it can be large: the bytes received so far.
    pub download: Option<Vec<u8>>,
    pub download_temp_name: String,
    pub download_name: String,
    pub download_number: i32,
    /// Block we are waiting for.
    pub download_block: i32,
    /// How many bytes we got.
    pub download_count: i32,
    pub download_size: i32,
    /// List of paks we need to download.
    pub download_list: String,
    /// If true, we need to do another FS_Restart because we downloaded a pak.
    pub download_restart: bool,

    // demo information
    pub demo_name: String,
    pub sp_demo_recording: bool,
    pub demorecording: bool,
    pub demoplaying: bool,
    /// Don't record until a non-delta message is received.
    pub demowaiting: bool,
    pub first_demo_frame_skipped: bool,
    /// The demo being recorded (bytes so far) or played (whole file and
    /// read position).
    pub demofile: Option<DemoFile>,
    /// Counter of rendered frames.
    pub time_demo_frames: i32,
    /// cls.realtime before first frame.
    pub time_demo_start: i32,
    /// Each frame will be at this time + frameNum * 50.
    pub time_demo_base_time: i32,
    /// The realtime of the last timedemo frame, and each frame's duration
    /// in milliseconds (ioq3's `timeDemoDurations`, kept whole up to
    /// [`TIME_DEMO_MAX_DURATIONS`] frames).
    pub time_demo_last_frame: i32,
    pub time_demo_durations: Vec<u16>,

    pub netchan: Netchan,
}

/// A demo file: recorded in memory and written on stop, or read whole for
/// playback.
#[derive(Debug, Clone, Default)]
pub struct DemoFile {
    pub qpath: String,
    pub data: Vec<u8>,
    /// Read position when playing.
    pub pos: usize,
}

impl Default for ClientConnection {
    fn default() -> Self {
        ClientConnection {
            client_num: 0,
            last_packet_sent_time: 0,
            last_packet_time: 0,
            server_address: NetAdr::default(),
            connect_time: 0,
            connect_packet_count: 0,
            server_message: String::new(),
            challenge: 0,
            checksum_feed: 0,
            reliable_sequence: 0,
            reliable_acknowledge: 0,
            reliable_commands: vec![String::new(); MAX_RELIABLE_COMMANDS],
            server_message_sequence: 0,
            server_command_sequence: 0,
            last_executed_server_command: 0,
            server_commands: vec![String::new(); MAX_RELIABLE_COMMANDS],
            download: None,
            download_temp_name: String::new(),
            download_name: String::new(),
            download_number: 0,
            download_block: 0,
            download_count: 0,
            download_size: 0,
            download_list: String::new(),
            download_restart: false,
            demo_name: String::new(),
            sp_demo_recording: false,
            demorecording: false,
            demoplaying: false,
            demowaiting: false,
            first_demo_frame_skipped: false,
            demofile: None,
            time_demo_frames: 0,
            time_demo_start: 0,
            time_demo_base_time: 0,
            time_demo_last_frame: 0,
            time_demo_durations: Vec::new(),
            netchan: Netchan::new(q3_common::net::NetSrc::Client, NetAdr::default(), 0),
        }
    }
}

/// `ping_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ping {
    pub adr: NetAdr,
    pub start: i32,
    pub time: i32,
    pub info: String,
}

/// `serverInfo_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerInfo {
    pub adr: NetAdr,
    pub host_name: String,
    pub map_name: String,
    pub game: String,
    pub net_type: i32,
    pub game_type: i32,
    pub clients: i32,
    pub max_clients: i32,
    pub min_ping: i32,
    pub max_ping: i32,
    pub ping: i32,
    pub visible: bool,
    pub punkbuster: i32,
}

/// `serverAddress_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ServerAddress {
    pub ip: [u8; 4],
    pub port: u16,
}

/// `clientStatic_t`: never wiped, used even when no client connection is
/// active at all.
#[derive(Debug, Default)]
pub struct ClientStatic {
    /// Connection status.
    pub state: ConnState,
    /// `KEYCATCH_*` bit flags.
    pub key_catchers: i32,
    /// Bring up the cd needed dialog next frame.
    pub cddialog: bool,
    /// Name of server from original connect (used by reconnect).
    pub servername: String,

    // when the server clears the hunk, all of these must be restarted
    pub renderer_started: bool,
    pub sound_started: bool,
    pub sound_registered: bool,
    pub ui_started: bool,
    pub cgame_started: bool,

    pub framecount: i32,
    /// msec since last frame.
    pub frametime: i32,
    /// Ignores pause.
    pub realtime: i32,
    /// Ignoring pause, so console always works.
    pub real_frametime: i32,

    pub local_servers: Vec<ServerInfo>,
    pub global_servers: Vec<ServerInfo>,
    /// `numglobalservers` (may be ahead of `global_servers.len()` while the
    /// list is refreshed, as in C).
    pub numglobalservers: i32,
    /// Additional global servers.
    pub global_server_addresses: Vec<ServerAddress>,
    pub favorite_servers: Vec<ServerInfo>,
    pub mplayer_servers: Vec<ServerInfo>,
    /// Source currently pinging or updating.
    pub ping_update_source: i32,
    pub master_num: i32,

    // update server info
    pub update_server: NetAdr,
    pub update_challenge: String,
    pub update_info_string: String,
    pub authorize_server: NetAdr,

    /// `cl_connectedToPureServer` (cl_parse.c): `sv_pure` of the server's
    /// systeminfo, set by `CL_SystemInfoChanged`, cleared on disconnect.
    pub connected_to_pure_server: bool,

    // rendering info
    pub glconfig: refapi::GlConfig,
    pub char_set_shader: i32,
    pub cyrillic_shader: i32,
    pub white_shader: i32,
    pub console_shader: i32,
}

/// `kbutton_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct KButton {
    /// Key nums holding it down.
    pub down: [i32; 2],
    /// msec timestamp.
    pub downtime: u32,
    /// msec down this frame if both a down and up happened.
    pub msec: u32,
    /// Current state.
    pub active: bool,
    /// Set when down, not cleared when up.
    pub was_pressed: bool,
}

/// The whole client: the C globals of `code/client`.
pub struct Client {
    /// `cls`.
    pub cls: ClientStatic,
    /// `cl`.
    pub cl: ClientActive,
    /// `clc`.
    pub clc: ClientConnection,
    /// The console (`con`, [`console`]).
    pub con: console::Console,
    /// Key bindings and key state (`keys[]`, [`keys`]).
    pub keys: keys::Keys,
    /// The input buttons and mouse state ([`input`]).
    pub input: input::InputState,
    /// The cinematics ([`cin`]).
    pub cin: cin::Cinematics,
    /// Client cvars ([`main_loop::ClientCvars`]).
    pub cvars: main_loop::ClientCvars,
    /// Pings and server status requests ([`main_loop`]).
    pub pings: main_loop::PingState,
    /// `cgvm`: the cgame module, taken out while it runs.
    pub cgvm: Option<modules::CgameModule>,
    /// `uivm`: the ui module, taken out while it runs.
    pub uivm: Option<modules::UiModule>,
    /// The native cgame, used when `vm_cgame` is 0
    /// ([`Client::register_native_cgame`]).
    pub native_cgame: Option<modules::CgameFactory>,
    /// The native ui, used when `vm_ui` is 0
    /// ([`Client::register_native_ui`]).
    pub native_ui: Option<modules::UiFactory>,
    /// `re`.
    pub re: Box<dyn refapi::Renderer>,
    /// The sound system (`S_*`).
    pub snd: Box<dyn sound::SoundSystem>,
}

/// Everything client code needs: the client and the engine core.
pub struct ClCtx<'a> {
    pub cl: &'a mut Client,
    pub com: &'a mut Common,
}

impl Client {
    /// A client with the given renderer and sound system, not yet
    /// initialized ([`ClCtx::init`]).
    pub fn new(re: Box<dyn refapi::Renderer>, snd: Box<dyn sound::SoundSystem>) -> Self {
        Client {
            cls: ClientStatic::default(),
            cl: ClientActive::default(),
            clc: ClientConnection::default(),
            con: console::Console::default(),
            keys: keys::Keys::default(),
            input: input::InputState::default(),
            cin: cin::Cinematics::default(),
            cvars: main_loop::ClientCvars::default(),
            pings: main_loop::PingState::default(),
            cgvm: None,
            uivm: None,
            native_cgame: None,
            native_ui: None,
            re,
            snd,
        }
    }

    /// Runs `f` with a context holding the engine core.
    pub fn with_ctx<R>(&mut self, com: &mut Common, f: impl FnOnce(&mut ClCtx) -> R) -> R {
        f(&mut ClCtx { cl: self, com })
    }
}
