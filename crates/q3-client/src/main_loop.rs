//! Client init, frame, connection state machine, out-of-band packets, server browser and commands.
//!
//! Port of `code/client/cl_main.c`.
//!
//! Server browser lists: the C fixed arrays with separate counts
//! (`cls.numlocalservers`, ...) are the `Vec`s of [`ClientStatic`], whose
//! length is the count. `cls.numglobalservers` is kept because it is -1
//! while a `globalservers` request waits for its first answer (the old list
//! stays in place until then, as in C). New entries start visible: the C ui
//! marks every slot visible before a refresh, so entries filled in later are
//! visible there too.
//!
//! Engine hooks the C code calls directly and this module cannot (it has no
//! access to the server or the event loop):
//! - `CL_Connect_f` / `CL_PlayDemo_f` only set `sv_killserver 1`; the server
//!   frame (which runs before the client frame) does the shutdown, instead
//!   of the immediate `SV_Shutdown` / `SV_Frame( 0 )`.
//! - `CL_DownloadsComplete` does not pump `Com_EventLoop`.
//! - `Cbuf_Execute` calls (`CL_Init`, `CL_NextDemo`) and `Cbuf_ExecuteText(
//!   EXEC_NOW )` (avidemo screenshots) leave the text in the command buffer
//!   for the engine to run.

use q3_common::common::CmdOwner;
use q3_common::cvar::{CvarRef, Cvars, flags};
use q3_common::error::{ComError, ErrorKind, Q3Result};
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::{NUM_SERVER_PORTS, NetAdr, NetAdrType, NetSrc, PORT_AUTHORIZE, PORT_MASTER, PORT_SERVER, PORT_UPDATE};
use q3_common::netchan::Netchan;
use q3_common::protocol::{MAX_RELIABLE_COMMANDS, svc};
use q3_common::{PROTOCOL_VERSION, drop_error, fatal_error};
use q3_shared::state::EntityState;
use q3_shared::strings::{atoi, eq_nocase, truncate};
use q3_shared::{BIG_INFO_STRING, MAX_CONFIGSTRINGS, MAX_INFO_STRING, MAX_NAME_LENGTH, MAX_QPATH, MAX_STRING_CHARS, com_dprintf, com_printf, info};

use crate::{
    ClCtx, Client, ClientActive, ClientConnection, ClientStatic, ConnState, DemoFile, KEYCATCH_UI, MAX_GLOBAL_SERVERS,
    MAX_OTHER_SERVERS, MAX_PINGREQUESTS, MAX_SERVERSTATUSREQUESTS, Ping, RETRANSMIT_TIMEOUT, ServerAddress, ServerInfo,
};

/// `UPDATE_SERVER_NAME` (qcommon.h).
pub const UPDATE_SERVER_NAME: &str = "update.quake3arena.com";
/// `MASTER_SERVER_NAME` (qcommon.h).
pub const MASTER_SERVER_NAME: &str = "master.quake3arena.com";
/// `MASTER_SERVER_NAME2` (qcommon.h of this source tree: the community
/// master).
pub const MASTER_SERVER_NAME2: &str = "directory.ioquake3.org";
/// `AUTHORIZE_SERVER_NAME` (qcommon.h).
pub const AUTHORIZE_SERVER_NAME: &str = "authorize.quake3arena.com";
/// `demo_protocols` (common.c): demo file extensions `.dm_NN` we can play.
pub const DEMO_PROTOCOLS: &[i32] = &[66, 67, 68];
/// `CDKEY_LEN` (q_shared.h).
pub const CDKEY_LEN: usize = 16;
/// `CDCHKSUM_LEN` (q_shared.h).
pub const CDCHKSUM_LEN: usize = 2;

// server browser sources (`AS_*`, q_shared.h)
pub const AS_LOCAL: i32 = 0;
pub const AS_MPLAYER: i32 = 1;
pub const AS_GLOBAL: i32 = 2;
pub const AS_FAVORITES: i32 = 3;

/// `MAX_SERVERSPERPACKET`.
const MAX_SERVERSPERPACKET: usize = 256;
/// Master servers `globalservers` asks: `sv_master1..5` (see sv_init.c).
const CL_NUM_SV_MASTERS: usize = 5;

// uiExport_t / uiMenuCommand_t (ui_public.h)
const UI_SET_ACTIVE_MENU: i32 = 7;
const UIMENU_NONE: i32 = 0;
const UIMENU_MAIN: i32 = 1;
const UIMENU_NEED_CD: i32 = 3;

// pak reference flags (`FS_*_REF`, qcommon.h)
const FS_UI_REF: u32 = 0x02;
const FS_CGAME_REF: u32 = 0x04;

/// Every command `CL_Init` registers (owner [`CmdOwner::Client`]); the
/// engine routes them to [`ClCtx::execute_client_command`].
pub const CLIENT_COMMANDS: &[&str] = &[
    "cmd",
    "configstrings",
    "clientinfo",
    "snd_restart",
    "vid_restart",
    "disconnect",
    "record",
    "demo",
    "cinematic",
    "stoprecord",
    "connect",
    "reconnect",
    "localservers",
    "globalservers",
    "rcon",
    "setenv",
    "ping",
    "serverstatus",
    "showip",
    "fs_openedList",
    "fs_referencedList",
    "model",
];

/// Client cvars (`cl_*`, `m_*`, ...), registered by `CL_Init`.
///
/// [`Default`] builds handles in a private registry, so a [`Client`] can be
/// put together before `CL_Init`; [`ClCtx::init`] replaces them with the
/// engine's ([`ClientCvars::register`]).
#[derive(Debug)]
pub struct ClientCvars {
    pub noprint: CvarRef,
    pub motd: CvarRef,
    pub timeout: CvarRef,
    pub time_nudge: CvarRef,
    pub shownet: CvarRef,
    pub show_send: CvarRef,
    pub show_time_delta: CvarRef,
    pub freeze_demo: CvarRef,
    /// `rcon_client_password` (`rconPassword`).
    pub rcon_client_password: CvarRef,
    /// `cl_activeAction` (`activeAction`).
    pub active_action: CvarRef,
    /// `cl_timedemo` (`timedemo`).
    pub timedemo: CvarRef,
    pub avidemo: CvarRef,
    pub forceavidemo: CvarRef,
    /// `rconAddress`.
    pub rcon_address: CvarRef,
    pub yawspeed: CvarRef,
    pub pitchspeed: CvarRef,
    pub anglespeedkey: CvarRef,
    pub maxpackets: CvarRef,
    pub packetdup: CvarRef,
    pub run: CvarRef,
    /// `cl_sensitivity` (`sensitivity`).
    pub sensitivity: CvarRef,
    pub mouse_accel: CvarRef,
    pub freelook: CvarRef,
    /// `cl_showMouseRate` (`cl_showmouserate`).
    pub show_mouse_rate: CvarRef,
    pub allow_download: CvarRef,
    pub con_x_offset: CvarRef,
    /// `cl_inGameVideo` (`r_inGameVideo`).
    pub in_game_video: CvarRef,
    pub server_status_resend_time: CvarRef,
    pub m_pitch: CvarRef,
    pub m_yaw: CvarRef,
    pub m_forward: CvarRef,
    pub m_side: CvarRef,
    pub m_filter: CvarRef,
    pub motd_string: CvarRef,
    /// `cl_maxPing`.
    pub max_ping: CvarRef,
    // engine cvars the client reads (created by Com_Init)
    /// `com_cl_running` (`cl_running`).
    pub cl_running: CvarRef,
    /// `com_sv_running` (`sv_running`).
    pub sv_running: CvarRef,
    pub cl_paused: CvarRef,
    pub sv_paused: CvarRef,
    /// `com_timescale` (`timescale`).
    pub timescale: CvarRef,
}

impl Default for ClientCvars {
    fn default() -> Self {
        Self::register(&mut Cvars::new())
    }
}

impl ClientCvars {
    /// The cvar part of `CL_Init`.
    pub fn register(cv: &mut Cvars) -> Self {
        use flags::*;
        let noprint = cv.get("cl_noprint", "0", 0);
        let motd = cv.get("cl_motd", "1", 0);
        let timeout = cv.get("cl_timeout", "200", 0);
        let time_nudge = cv.get("cl_timeNudge", "0", TEMP);
        let shownet = cv.get("cl_shownet", "0", TEMP);
        let show_send = cv.get("cl_showSend", "0", TEMP);
        let show_time_delta = cv.get("cl_showTimeDelta", "0", TEMP);
        let freeze_demo = cv.get("cl_freezeDemo", "0", TEMP);
        let rcon_client_password = cv.get("rconPassword", "", TEMP);
        let active_action = cv.get("activeAction", "", TEMP);
        let timedemo = cv.get("timedemo", "0", 0);
        let avidemo = cv.get("cl_avidemo", "0", 0);
        let forceavidemo = cv.get("cl_forceavidemo", "0", 0);
        let rcon_address = cv.get("rconAddress", "", 0);
        let yawspeed = cv.get("cl_yawspeed", "140", ARCHIVE);
        let pitchspeed = cv.get("cl_pitchspeed", "140", ARCHIVE);
        let anglespeedkey = cv.get("cl_anglespeedkey", "1.5", 0);
        let maxpackets = cv.get("cl_maxpackets", "30", ARCHIVE);
        let packetdup = cv.get("cl_packetdup", "1", ARCHIVE);
        let run = cv.get("cl_run", "1", ARCHIVE);
        let sensitivity = cv.get("sensitivity", "5", ARCHIVE);
        let mouse_accel = cv.get("cl_mouseAccel", "0", ARCHIVE);
        let freelook = cv.get("cl_freelook", "1", ARCHIVE);
        let show_mouse_rate = cv.get("cl_showmouserate", "0", 0);
        let allow_download = cv.get("cl_allowDownload", "0", ARCHIVE);
        let con_x_offset = cv.get("cl_conXOffset", "0", 0);
        let in_game_video = cv.get("r_inGameVideo", "1", ARCHIVE);
        let server_status_resend_time = cv.get("cl_serverStatusResendTime", "750", 0);

        // init autoswitch so the ui will have it correctly even if the
        // cgame hasn't been started
        cv.get("cg_autoswitch", "1", ARCHIVE);

        let m_pitch = cv.get("m_pitch", "0.022", ARCHIVE);
        let m_yaw = cv.get("m_yaw", "0.022", ARCHIVE);
        let m_forward = cv.get("m_forward", "0.25", ARCHIVE);
        let m_side = cv.get("m_side", "0.25", ARCHIVE);
        let m_filter = cv.get("m_filter", "0", ARCHIVE);
        let motd_string = cv.get("cl_motdString", "", ROM);
        let max_ping = cv.get("cl_maxPing", "800", ARCHIVE);

        // userinfo
        cv.get("name", "UnnamedPlayer", USERINFO | ARCHIVE);
        cv.get("rate", "3000", USERINFO | ARCHIVE);
        cv.get("snaps", "20", USERINFO | ARCHIVE);
        let model = q3_common::product::get().default_model;
        cv.get("model", model, USERINFO | ARCHIVE);
        cv.get("headmodel", model, USERINFO | ARCHIVE);
        cv.get("team_model", "james", USERINFO | ARCHIVE);
        cv.get("team_headmodel", "*james", USERINFO | ARCHIVE);
        cv.get("g_redTeam", "Stroggs", SERVERINFO | ARCHIVE);
        cv.get("g_blueTeam", "Pagans", SERVERINFO | ARCHIVE);
        cv.get("color1", "4", USERINFO | ARCHIVE);
        cv.get("color2", "5", USERINFO | ARCHIVE);
        cv.get("handicap", "100", USERINFO | ARCHIVE);
        cv.get("teamtask", "0", USERINFO);
        cv.get("sex", "male", USERINFO | ARCHIVE);
        cv.get("cl_anonymous", "0", USERINFO | ARCHIVE);
        cv.get("password", "", USERINFO);
        cv.get("cg_predictItems", "1", USERINFO | ARCHIVE);

        // cgame might not be initialized before menu is used
        cv.get("cg_viewsize", "100", ARCHIVE);

        // VM_Init (ioq3): 0 runs the native module when one is registered,
        // anything else the QVM
        cv.get("vm_cgame", "0", ARCHIVE);
        cv.get("vm_ui", "0", ARCHIVE);

        // download progress for the ui (set by name by the parser)
        cv.get("cl_downloadName", "", TEMP);
        cv.get("cl_downloadSize", "0", TEMP);
        cv.get("cl_downloadCount", "0", TEMP);
        cv.get("cl_downloadTime", "0", TEMP);

        ClientCvars {
            noprint,
            motd,
            timeout,
            time_nudge,
            shownet,
            show_send,
            show_time_delta,
            freeze_demo,
            rcon_client_password,
            active_action,
            timedemo,
            avidemo,
            forceavidemo,
            rcon_address,
            yawspeed,
            pitchspeed,
            anglespeedkey,
            maxpackets,
            packetdup,
            run,
            sensitivity,
            mouse_accel,
            freelook,
            show_mouse_rate,
            allow_download,
            con_x_offset,
            in_game_video,
            server_status_resend_time,
            m_pitch,
            m_yaw,
            m_forward,
            m_side,
            m_filter,
            motd_string,
            max_ping,
            cl_running: cv.get("cl_running", "0", ROM),
            sv_running: cv.get("sv_running", "0", ROM),
            cl_paused: cv.get("cl_paused", "0", ROM),
            sv_paused: cv.get("sv_paused", "0", ROM),
            timescale: cv.get("timescale", "1", CHEAT | SYSTEMINFO),
        }
    }
}

/// `serverStatus_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerStatus {
    pub string: String,
    pub address: NetAdr,
    pub time: i32,
    pub start_time: i32,
    pub pending: bool,
    pub print: bool,
    pub retrieved: bool,
}

/// Ping and server status requests (`cl_pinglist`, `cl_serverStatusList`)
/// and the other small globals of `cl_main.c`.
#[derive(Debug)]
pub struct PingState {
    /// `cl_pinglist`; a slot is free when its port is 0.
    pub pinglist: Vec<Ping>,
    /// `cl_serverStatusList`.
    pub server_status_list: Vec<ServerStatus>,
    /// `serverStatusCount`.
    pub server_status_count: i32,
    /// `cls.rconAddress` (ioq3): where the last rcon went, so its `print`
    /// replies are accepted.
    pub rcon_address: NetAdr,
    /// `cl_cdkey` (common.c): the cd key, sent to the authorize server.
    pub cdkey: String,
    /// The `recursive` guard of `CL_Shutdown`.
    shutting_down: bool,
}

impl Default for PingState {
    fn default() -> Self {
        PingState {
            pinglist: vec![Ping::default(); MAX_PINGREQUESTS],
            server_status_list: vec![ServerStatus::default(); MAX_SERVERSTATUSREQUESTS],
            server_status_count: 0,
            rcon_address: NetAdr::default(),
            cdkey: String::new(),
            shutting_down: false,
        }
    }
}

impl Client {
    /// `CL_AddReliableCommand`: queues a command for the server; a full
    /// queue is an `ERR_DROP`.
    pub fn add_reliable_command(&mut self, cmd: &str) -> Q3Result<()> {
        self.add_reliable_command_ex(cmd, false)
    }

    /// `CL_AddReliableCommand` with the ioq3 `isDisconnectCmd` argument.
    /// ioq3 fix: the queue is full at `MAX_RELIABLE_COMMANDS` unacknowledged
    /// commands (retail allowed one more, overwriting an unacknowledged
    /// one), except that the final `disconnect` may use that last slot.
    pub fn add_reliable_command_ex(&mut self, cmd: &str, is_disconnect: bool) -> Q3Result<()> {
        let clc = &mut self.clc;
        let unacknowledged = clc.reliable_sequence - clc.reliable_acknowledge;
        let max = MAX_RELIABLE_COMMANDS as i32;
        if (is_disconnect && unacknowledged > max) || (!is_disconnect && unacknowledged >= max) {
            drop_error!("Client command overflow");
        }
        clc.reliable_sequence += 1;
        let index = (clc.reliable_sequence & (max - 1)) as usize;
        clc.reliable_commands[index] = truncate(cmd, MAX_STRING_CHARS - 1).to_owned();
        Ok(())
    }
}

/// `Info_Print`.
fn info_print(s: &str) {
    for (key, value) in info::pairs(s) {
        let value = if value.is_empty() { "MISSING VALUE" } else { value };
        com_printf!("{:<20}{}\n", key, value);
    }
}

/// `Info_SetValueForKey`, printing the C warning on failure.
fn set_info(s: &mut String, key: &str, value: &str) {
    if let Err(e) = info::set_value_for_key(s, key, value) {
        com_printf!("Info_SetValueForKey({}): {:?}\n", key, e);
    }
}

/// The C `netadrtype_t` value of an address type (`serverInfo_t.netType`).
fn netadr_type_c(kind: NetAdrType) -> i32 {
    match kind {
        NetAdrType::Bot => 0,
        NetAdrType::Bad => 1,
        NetAdrType::Loopback => 2,
        NetAdrType::Broadcast => 3,
        NetAdrType::Ip => 4,
    }
}

/// `CL_DemoFilename`: `demoNNNN`. ioq3 fix: out of range numbers clamp to
/// 9999 instead of producing `demo9999.tga`.
pub fn demo_filename(number: i32) -> String {
    format!("demo{:04}", number.clamp(0, 9999))
}

/// One demo frame: the message sequence, the length and the message
/// (`CL_WriteDemoMessage`, `CL_Record_f`).
pub fn demo_frame(sequence: i32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    out.extend_from_slice(&sequence.to_le_bytes());
    out.extend_from_slice(&(payload.len() as i32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// The end of demo marker `CL_StopRecord_f` writes.
pub const DEMO_END: [u8; 8] = [0xff; 8];

/// What [`read_demo_frame`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemoFrame {
    /// A message: the sequence number and the data.
    Message(i32, Vec<u8>),
    /// The end marker or the end of the file.
    End,
    /// The file ends inside a message.
    Truncated,
}

fn read_le_i32(df: &mut DemoFile) -> Option<i32> {
    let b = df.data.get(df.pos..df.pos + 4)?;
    df.pos += 4;
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Reads the next frame of a demo being played (the file part of
/// `CL_ReadDemoMessage`). A length above `MAX_MSGLEN` (or negative other
/// than the end marker) is an `ERR_DROP`.
pub fn read_demo_frame(df: &mut DemoFile) -> Q3Result<DemoFrame> {
    let Some(seq) = read_le_i32(df) else { return Ok(DemoFrame::End) };
    let Some(len) = read_le_i32(df) else { return Ok(DemoFrame::End) };
    if len == -1 {
        return Ok(DemoFrame::End);
    }
    if len < 0 || len as usize > MAX_MSGLEN {
        drop_error!("CL_ReadDemoMessage: demoMsglen > MAX_MSGLEN");
    }
    let len = len as usize;
    let Some(data) = df.data.get(df.pos..df.pos + len) else {
        df.pos = df.data.len();
        return Ok(DemoFrame::Truncated);
    };
    let data = data.to_vec();
    df.pos += len;
    Ok(DemoFrame::Message(seq, data))
}

/// The server addresses of a `getserversResponse` packet
/// (`CL_ServersResponsePacket`): `\` + 4 ip bytes + 2 port bytes (big
/// endian) per server, ending at `\EOT`. ioq3 fix: never reads past the end
/// of the packet.
pub fn parse_servers_response(data: &[u8]) -> Vec<ServerAddress> {
    let mut out = Vec::new();
    let mut p = 0;
    while p + 1 < data.len() {
        // advance past the next backslash
        while p < data.len() {
            let c = data[p];
            p += 1;
            if c == b'\\' {
                break;
            }
        }
        if p + 6 >= data.len() {
            break;
        }
        let ip = [data[p], data[p + 1], data[p + 2], data[p + 3]];
        let port = u16::from_be_bytes([data[p + 4], data[p + 5]]);
        p += 6;
        // syntax check
        if data[p] != b'\\' {
            break;
        }
        com_dprintf!("server: {} ip: {}.{}.{}.{}:{}\n", out.len(), ip[0], ip[1], ip[2], ip[3], port);
        out.push(ServerAddress { ip, port });
        if out.len() >= MAX_SERVERSPERPACKET {
            break;
        }
        // parse out EOT
        if data.get(p + 1..p + 4) == Some(b"EOT") {
            break;
        }
    }
    out
}

/// `CL_InitServerInfo`. `visible` is left alone, as in C; a new entry is
/// visible (see the module docs).
fn init_server_info(server: &mut ServerInfo, address: &ServerAddress) {
    *server = ServerInfo {
        adr: NetAdr::ip(address.ip, address.port),
        ping: -1,
        visible: server.visible,
        ..ServerInfo::default()
    };
}

fn new_server_info(address: &ServerAddress) -> ServerInfo {
    let mut s = ServerInfo { visible: true, ..ServerInfo::default() };
    init_server_info(&mut s, address);
    s
}

/// `CL_SetServerInfo`.
fn set_server_info(server: &mut ServerInfo, info: Option<&str>, ping: i32) {
    if let Some(info) = info {
        let v = |k: &str| info::value_for_key(info, k);
        server.clients = atoi(v("clients"));
        server.host_name = truncate(v("hostname"), MAX_NAME_LENGTH - 1).to_owned();
        server.map_name = truncate(v("mapname"), MAX_NAME_LENGTH - 1).to_owned();
        server.max_clients = atoi(v("sv_maxclients"));
        server.game = truncate(v("game"), MAX_NAME_LENGTH - 1).to_owned();
        server.game_type = atoi(v("gametype"));
        server.net_type = atoi(v("nettype"));
        server.min_ping = atoi(v("minping"));
        server.max_ping = atoi(v("maxping"));
        server.punkbuster = atoi(v("punkbuster"));
    }
    server.ping = ping;
}

/// `CL_SetServerInfoByAddress`.
fn set_server_info_by_address(cls: &mut ClientStatic, from: &NetAdr, info: Option<&str>, ping: i32) {
    let lists = [
        &mut cls.local_servers,
        &mut cls.mplayer_servers,
        &mut cls.global_servers,
        &mut cls.favorite_servers,
    ];
    for list in lists {
        for s in list.iter_mut().filter(|s| from.same(&s.adr)) {
            set_server_info(s, info, ping);
        }
    }
}

/// The server list of a browser source (`AS_*`).
fn servers_mut(cls: &mut ClientStatic, source: i32) -> &mut Vec<ServerInfo> {
    match source {
        AS_LOCAL => &mut cls.local_servers,
        AS_MPLAYER => &mut cls.mplayer_servers,
        AS_FAVORITES => &mut cls.favorite_servers,
        _ => &mut cls.global_servers,
    }
}

/// `CL_ServerAddressKnown`: several master servers may report the same game
/// server.
fn server_address_known(cls: &ClientStatic, address: &ServerAddress) -> bool {
    let list = if cls.master_num == 0 { &cls.global_servers } else { &cls.mplayer_servers };
    if list.iter().any(|s| s.adr.kind == NetAdrType::Ip && s.adr.ip == address.ip && s.adr.port == address.port) {
        return true;
    }
    cls.master_num == 0 && cls.global_server_addresses.contains(address)
}

/// A random number for challenges (`rand()`), from the hasher's random
/// keys.
fn random_u32() -> u32 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(std::time::SystemTime::now()) as u32
}

/// `Sys_ShowIP`: the address of the interface used for outgoing traffic
/// (found by routing a UDP socket, which sends nothing).
fn local_ip() -> Option<std::net::Ipv4Addr> {
    let s = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    s.connect(("192.0.2.1", 9)).ok()?;
    match s.local_addr().ok()? {
        std::net::SocketAddr::V4(a) if !a.ip().is_unspecified() => Some(*a.ip()),
        _ => None,
    }
}

impl ClCtx<'_> {
    fn cl_running(&self) -> bool {
        self.com.cvars.variable_integer("cl_running") != 0
    }

    fn sv_running(&self) -> bool {
        self.com.cvars.variable_integer("sv_running") != 0
    }

    fn net_qport(&self) -> i32 {
        self.com.cvars.variable_integer("net_qport")
    }

    fn oob_print(&mut self, to: &NetAdr, text: &str) {
        self.com.net.out_of_band_print(NetSrc::Client, to, text);
    }

    /// `CL_CDDialog`: called by `Com_Error` when a cd is needed.
    pub fn cd_dialog(&mut self) {
        self.cl.cls.cddialog = true; // start it next frame
    }

    // ------------------------------------------------------------------
    // init and shutdown

    /// `CL_Init`: registers cvars and commands, starts the console and
    /// input; the renderer, ui and sound start in `start_hunk_users`.
    pub fn init(&mut self) -> Q3Result<()> {
        com_printf!("----- Client Initialization -----\n");

        // the cvars first, so the other modules' init can use them
        self.cl.cvars = ClientCvars::register(&mut self.com.cvars);
        // Netchan_Init (Com_Init): the qport default, if the engine hasn't
        // registered it yet
        let qport = self.com.milliseconds() & 0xffff;
        self.com.cvars.get("net_qport", &qport.to_string(), flags::INIT);

        self.con_init();
        self.clear_state();
        self.cl.cls.state = ConnState::Disconnected; // no longer CA_UNINITIALIZED
        self.cl.cls.realtime = 0;
        self.init_input();

        for name in CLIENT_COMMANDS {
            self.com.cmds.add(name, Some(CmdOwner::Client));
        }
        self.init_ref();
        self.scr_init();

        self.com.cvars.set("cl_running", "1");
        com_printf!("----- Client Initialization Complete -----\n");
        Ok(())
    }

    /// `CL_Shutdown`.
    pub fn shutdown(&mut self) -> Q3Result<()> {
        com_printf!("----- CL_Shutdown -----\n");
        if self.cl.pings.shutting_down {
            com_printf!("recursive shutdown\n");
            return Ok(());
        }
        self.cl.pings.shutting_down = true;

        let r = self.shutdown_inner();

        self.cl.pings.shutting_down = false;
        self.cl.cls = ClientStatic::default();
        com_printf!("-----------------------\n");
        r
    }

    fn shutdown_inner(&mut self) -> Q3Result<()> {
        self.disconnect(true)?;
        self.cl.snd.shutdown(self.com);
        self.shutdown_ref();
        self.shutdown_ui()?;
        for name in CLIENT_COMMANDS {
            self.com.cmds.remove(name);
        }
        self.com.cvars.set("cl_running", "0");
        Ok(())
    }

    /// `CL_ShutdownRef`. The renderer object stays (it is the platform's);
    /// `shutdown(true)` tears down its window and context, and the next
    /// `begin_registration` must bring them back.
    pub fn shutdown_ref(&mut self) {
        self.cl.re.shutdown(self.com, true);
    }

    /// `CL_InitRef`. The renderer is created by the engine binary and
    /// handed over in [`Client::re`]; this only does what is left.
    pub fn init_ref(&mut self) {
        com_printf!("----- Initializing Renderer ----\n");
        com_printf!("-------------------------------\n");
        // unpause so the cgame definately gets a snapshot and renders a frame
        self.com.cvars.set("cl_paused", "0");
    }

    /// `CL_InitRenderer`. (The console field width is the console's own
    /// business, from `cls.glconfig`.)
    fn init_renderer(&mut self) -> Q3Result<()> {
        // this sets up the renderer and calls R_Init
        self.cl.cls.glconfig = self.cl.re.begin_registration(self.com)?;
        // load character sets
        self.cl.cls.cyrillic_shader = self.cl.re.register_shader_no_mip(self.com, q3_shared::charset::CYRILLIC_SHADER)?;
        self.cl.cls.char_set_shader = self.cl.re.register_shader(self.com, "gfx/2d/bigchars")?;
        self.cl.cls.white_shader = self.cl.re.register_shader(self.com, "white")?;
        self.cl.cls.console_shader = self.cl.re.register_shader(self.com, "console")?;
        Ok(())
    }

    /// `CL_StartHunkUsers`: starts the renderer, sound, ui (and nothing
    /// else) if they aren't running.
    pub fn start_hunk_users(&mut self) -> Q3Result<()> {
        if !self.cl_running() {
            return Ok(());
        }
        if !self.cl.cls.renderer_started {
            self.cl.cls.renderer_started = true;
            self.init_renderer()?;
        }
        if !self.cl.cls.sound_started {
            // the sound system object is created by the engine binary
            self.cl.cls.sound_started = true;
            self.cl.snd.init(self.com);
        }
        if !self.cl.cls.sound_registered {
            self.cl.cls.sound_registered = true;
            self.cl.snd.begin_registration(self.com)?;
        }
        if !self.cl.cls.ui_started {
            self.cl.cls.ui_started = true;
            self.init_ui()?;
        }
        Ok(())
    }

    /// `CL_ShutdownAll`: shuts down cgame, ui and the renderer.
    pub fn shutdown_all(&mut self) -> Q3Result<()> {
        // clear sounds
        self.cl.snd.disable_sounds();
        self.shutdown_cgame()?;
        self.shutdown_ui()?;
        // shutdown the renderer, but don't destroy the window or context
        self.cl.re.shutdown(self.com, false);

        let cls = &mut self.cl.cls;
        cls.ui_started = false;
        cls.cgame_started = false;
        cls.renderer_started = false;
        cls.sound_registered = false;
        Ok(())
    }

    /// `CL_FlushMemory`: the server is changing maps (hunk cleared).
    ///
    /// Called by `CL_MapLoading`, `CL_Connect_f`, `CL_PlayDemo_f` and
    /// `CL_ParseGamestate`, the only ways a client gets into a game, and by
    /// `Com_Error`.
    pub fn flush_memory(&mut self) -> Q3Result<()> {
        self.shutdown_all()?;
        // if not running a server clear the collision map (there is no
        // hunk: everything else is owned)
        if !self.sv_running() {
            self.com.cm.clear();
        }
        self.start_hunk_users()
    }

    /// `CL_MapLoading`: a local server is starting a map.
    ///
    /// Updates the screen to let the user know about it, then dumps all
    /// client memory from cgame, ui and renderer.
    pub fn map_loading(&mut self) -> Q3Result<()> {
        if !self.cl_running() {
            return Ok(());
        }
        self.con_close();
        self.cl.cls.key_catchers = 0;

        // if we are already connected to the local host, stay connected
        if self.cl.cls.state >= ConnState::Connected && eq_nocase(&self.cl.cls.servername, "localhost") {
            self.cl.cls.state = ConnState::Connected; // so the connect screen is drawn
            self.cl.cls.update_info_string.clear();
            self.cl.clc.server_message.clear();
            self.cl.cl.game_state = Default::default();
            self.cl.clc.last_packet_sent_time = -9999;
            self.scr_update_screen()?;
        } else {
            // clear nextmap so the cinematic shutdown doesn't execute it
            self.com.cvars.set("nextmap", "");
            self.disconnect(true)?;
            self.cl.cls.servername = "localhost".into();
            self.cl.cls.state = ConnState::Challenging; // so the connect screen is drawn
            self.cl.cls.key_catchers = 0;
            self.scr_update_screen()?;
            self.cl.clc.connect_time = -RETRANSMIT_TIMEOUT;
            self.cl.clc.server_address = NetAdr::LOOPBACK;
            // we don't need a challenge on the localhost
            self.check_for_resend()?;
        }
        Ok(())
    }

    /// `CL_ClearState`: wipes `cl` at a new gamestate.
    pub fn clear_state(&mut self) {
        self.cl.cl = ClientActive::default();
    }

    /// `CL_Disconnect`.
    ///
    /// Called when a connection, demo, or cinematic is being terminated.
    /// Goes from a connected state to either a menu state or a console
    /// state, and sends a disconnect message to the server. This is also
    /// called on `Com_Error` and `Com_Quit`, so failures sending the
    /// disconnect are only printed.
    pub fn disconnect(&mut self, show_main_menu: bool) -> Q3Result<()> {
        if !self.cl_running() {
            return Ok(());
        }

        // shutting down the client so enter full screen ui mode
        self.com.cvars.set("r_uiFullScreen", "1");

        if self.cl.clc.demorecording {
            self.stop_record();
        }

        self.cl.clc.download = None;
        self.cl.clc.download_temp_name.clear();
        self.cl.clc.download_name.clear();
        self.com.cvars.set("cl_downloadName", "");

        self.cl.clc.demofile = None;

        if self.cl.uivm.is_some() && show_main_menu {
            self.call_ui(&[UI_SET_ACTIVE_MENU, UIMENU_NONE])?;
        }

        self.scr_stop_cinematic();
        self.cl.snd.clear_sound_buffer();

        // send a disconnect message to the server, a few times in case one
        // is dropped
        if self.cl.cls.state >= ConnState::Connected {
            let r = self.cl.add_reliable_command_ex("disconnect", true).and_then(|()| {
                self.write_packet()?;
                self.write_packet()?;
                self.write_packet()
            });
            if let Err(e) = r {
                com_dprintf!("CL_Disconnect: {}\n", e.message);
            }
        }

        // ioq3 fix: forget the pure server's paks
        self.com.fs.pure_server_set_loaded_paks("", "");
        self.com.fs.pure_server_set_referenced_paks("", "");

        self.clear_state();

        // wipe the client connection
        self.cl.clc = ClientConnection::default();
        self.cl.cls.state = ConnState::Disconnected;

        // allow cheats locally
        self.com.cvars.set("sv_cheats", "1");

        // not connected to a pure server anymore
        self.cl.cls.connected_to_pure_server = false;
        Ok(())
    }

    /// `CL_ForwardCommandToServer`: an unknown console command goes to the
    /// server as a reliable command when connected.
    ///
    /// Things like godmode, noclip, etc, are commands directed to the
    /// server, so when they are typed in at the console they need to be
    /// forwarded. `string` is the whole command line; the arguments are in
    /// `com.args`.
    pub fn forward_command_to_server(&mut self, string: &str) -> Q3Result<()> {
        let cmd = self.com.args.argv(0).to_owned();

        // ignore key up commands
        if cmd.starts_with('-') {
            return Ok(());
        }
        if self.cl.clc.demoplaying || self.cl.cls.state < ConnState::Connected || cmd.starts_with('+') {
            com_printf!("Unknown command \"{}\"\n", cmd);
            return Ok(());
        }
        if self.com.args.argc() > 1 {
            self.cl.add_reliable_command(string)
        } else {
            self.cl.add_reliable_command(&cmd)
        }
    }

    // ------------------------------------------------------------------
    // motd and authorization

    /// `CL_RequestMotd`.
    fn request_motd(&mut self) {
        if self.cl.cvars.motd.integer() == 0 {
            return;
        }
        com_printf!("Resolving {}\n", UPDATE_SERVER_NAME);
        let Some(mut adr) = NetAdr::parse(UPDATE_SERVER_NAME) else {
            com_printf!("Couldn't resolve address\n");
            return;
        };
        adr.port = PORT_UPDATE;
        com_printf!("{} resolved to {}\n", UPDATE_SERVER_NAME, adr);
        self.cl.cls.update_server = adr;

        // (rand() << 16) ^ rand() ^ Com_Milliseconds()
        let challenge = (random_u32() ^ self.com.milliseconds() as u32) as i32;
        self.cl.cls.update_challenge = challenge.to_string();

        let mut info = String::new();
        set_info(&mut info, "challenge", &self.cl.cls.update_challenge.clone());
        let renderer = q3_shared::latin1::decode_cstr(&self.cl.cls.glconfig.renderer_string);
        set_info(&mut info, "renderer", &renderer);
        set_info(&mut info, "version", &self.com.cvars.variable_string("version"));
        self.oob_print(&adr, &format!("getmotd \"{info}\"\n"));
    }

    /// `CL_RequestAuthorization`: whenever the client tries to get a
    /// challenge from the server it wants to connect to, it also blindly
    /// fires off `getKeyAuthorize <anonymous> <cdkey>` to the authorize
    /// server, which the game server then asks about our address.
    ///
    /// A failed lookup is remembered (the C code retried it, blocking, on
    /// every retransmit).
    fn request_authorization(&mut self) {
        if self.cl.cls.authorize_server.port == 0 {
            com_printf!("Resolving {}\n", AUTHORIZE_SERVER_NAME);
            match NetAdr::parse(AUTHORIZE_SERVER_NAME) {
                Some(mut adr) => {
                    adr.port = PORT_AUTHORIZE;
                    com_printf!("{} resolved to {}\n", AUTHORIZE_SERVER_NAME, adr);
                    self.cl.cls.authorize_server = adr;
                }
                None => {
                    com_printf!("Couldn't resolve address\n");
                    self.cl.cls.authorize_server = NetAdr { kind: NetAdrType::Bad, ip: [0; 4], port: PORT_AUTHORIZE };
                    return;
                }
            }
        }
        if self.cl.cls.authorize_server.kind == NetAdrType::Bad {
            return;
        }

        let nums: String = if self.com.cvars.variable_value("fs_restrict") != 0.0 {
            "demota".into()
        } else {
            // only the alphanumeric characters of the cdkey, to avoid any
            // dashes or spaces
            self.cl.pings.cdkey.chars().take(32).filter(char::is_ascii_alphanumeric).collect()
        };
        let anonymous = self.com.cvars.get("cl_anonymous", "0", flags::INIT | flags::SYSTEMINFO).integer();
        let to = self.cl.cls.authorize_server;
        self.oob_print(&to, &format!("getKeyAuthorize {anonymous} {nums}"));
    }

    // ------------------------------------------------------------------
    // console commands

    /// Executes a client command registered by `CL_Init`, or one of the
    /// input, key and console commands; false if `name` isn't one. The
    /// arguments are in `com.args`.
    pub fn execute_client_command(&mut self, name: &str) -> Q3Result<bool> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "cmd" => self.forward_to_server_cmd()?,
            "configstrings" => self.configstrings_cmd(),
            "clientinfo" => self.clientinfo_cmd(),
            "snd_restart" => self.snd_restart_cmd()?,
            "vid_restart" => self.vid_restart_cmd()?,
            "disconnect" => self.disconnect_cmd()?,
            "record" => self.record_cmd()?,
            "demo" => self.play_demo_cmd()?,
            "cinematic" => self.play_cinematic_cmd()?,
            "stoprecord" => self.stop_record(),
            "connect" => self.connect_cmd()?,
            "reconnect" => self.reconnect_cmd(),
            "localservers" => self.local_servers_cmd(),
            "globalservers" => self.global_servers_cmd(),
            "rcon" => self.rcon_cmd(),
            "setenv" => self.setenv_cmd(),
            "ping" => self.ping_cmd(),
            "serverstatus" => self.server_status_cmd(),
            "showip" => self.show_ip_cmd(),
            "fs_openedlist" => com_printf!("Opened PK3 Names: {}\n", self.com.fs.loaded_pak_names()),
            "fs_referencedlist" => com_printf!("Referenced PK3 Names: {}\n", self.com.fs.referenced_pak_names()),
            "model" => self.set_model_cmd(),
            _ => {
                if self.execute_input_command(name) || self.execute_key_command(name) {
                    return Ok(true);
                }
                if self.execute_console_command(name)? {
                    return Ok(true);
                }
                // the renderer's commands (R_Init adds them as the client's)
                if self.cl.re.execute_command(self.com, name)? {
                    return Ok(true);
                }
                // the sound system's (S_Init adds them as the client's)
                return self.cl.snd.execute_command(self.com, name);
            }
        }
        Ok(true)
    }

    /// `CL_ForwardToServer_f`.
    fn forward_to_server_cmd(&mut self) -> Q3Result<()> {
        if self.cl.cls.state != ConnState::Active || self.cl.clc.demoplaying {
            com_printf!("Not connected to a server.\n");
            return Ok(());
        }
        // don't forward the first argument
        if self.com.args.argc() > 1 {
            let args = self.com.args.args();
            self.cl.add_reliable_command(&args)?;
        }
        Ok(())
    }

    /// `CL_Setenv_f`. Setting is not supported (changing the environment of
    /// a running multithreaded process is unsound); reading is.
    fn setenv_cmd(&mut self) {
        let argc = self.com.args.argc();
        let name = self.com.args.argv(1);
        if argc > 2 {
            com_printf!("setenv: changing the environment is not supported\n");
        } else if argc == 2 {
            match std::env::var(name) {
                Ok(v) => com_printf!("{}={}\n", name, v),
                Err(_) => com_printf!("{} undefined\n", name),
            }
        }
    }

    /// `CL_Disconnect_f`.
    fn disconnect_cmd(&mut self) -> Q3Result<()> {
        self.scr_stop_cinematic();
        self.com.cvars.set("ui_singlePlayerActive", "0");
        let state = self.cl.cls.state;
        if state != ConnState::Disconnected && state != ConnState::Cinematic {
            // the reason only shows with `developer 1` (handle_error)
            return Err(ComError::new(ErrorKind::Disconnect, "Disconnected from server: disconnect command"));
        }
        Ok(())
    }

    /// `CL_Reconnect_f`.
    fn reconnect_cmd(&mut self) {
        let server = self.cl.cls.servername.clone();
        if server.is_empty() || server == "localhost" {
            com_printf!("Can't reconnect to localhost.\n");
            return;
        }
        self.com.cvars.set("ui_singlePlayerActive", "0");
        self.com.cbuf.add_text(&format!("connect {server}\n"));
    }

    /// `CL_Connect_f`.
    fn connect_cmd(&mut self) -> Q3Result<()> {
        if self.com.args.argc() != 2 {
            com_printf!("usage: connect [server]\n");
            return Ok(());
        }
        self.com.cvars.set("ui_singlePlayerActive", "0");

        // fire a message off to the motd server
        self.request_motd();

        // clear any previous "server full" type messages
        self.cl.clc.server_message.clear();

        let server = self.com.args.argv(1).to_owned();

        // make sure a local server is killed (by the server frame, which
        // runs before the next client frame)
        self.com.cvars.set("sv_killserver", "1");

        self.disconnect(true)?;
        self.con_close();

        self.cl.cls.servername = truncate(&server, q3_shared::MAX_OSPATH - 1).to_owned();

        let Some(mut adr) = NetAdr::parse(&self.cl.cls.servername) else {
            com_printf!("Bad server address\n");
            self.cl.cls.state = ConnState::Disconnected;
            return Ok(());
        };
        if adr.port == 0 && adr.kind == NetAdrType::Ip {
            adr.port = PORT_SERVER;
        }
        self.cl.clc.server_address = adr;
        com_printf!(
            "{} resolved to {}.{}.{}.{}:{}\n",
            self.cl.cls.servername,
            adr.ip[0],
            adr.ip[1],
            adr.ip[2],
            adr.ip[3],
            adr.port
        );

        // if we aren't playing on a lan, we need to authenticate with the
        // cd key
        self.cl.cls.state = if adr.is_local() { ConnState::Challenging } else { ConnState::Connecting };

        self.cl.cls.key_catchers = 0;
        self.cl.clc.connect_time = -99999; // CL_CheckForResend() will fire immediately
        self.cl.clc.connect_packet_count = 0;

        // server connection string
        self.com.cvars.set("cl_currentServerAddress", &server);
        Ok(())
    }

    /// `CL_Rcon_f`: sends the rest of the command line over as an
    /// unconnected command.
    fn rcon_cmd(&mut self) {
        let password = self.cl.cvars.rcon_client_password.string().clone();
        // ioq3 fix: test for an empty password (the C pointer test never
        // failed)
        if password.is_empty() {
            com_printf!("You must set 'rconpassword' before\nissuing an rcon command.\n");
            return;
        }

        // the original text after "rcon " keeps the quoting (bug 543)
        let rest = self.com.args.raw().get(5..).unwrap_or("").to_owned();
        let mut message = vec![0xff; 4];
        message.extend(q3_shared::latin1::encode(&format!("rcon {password} {rest}")));
        message.push(0);

        let to = if self.cl.cls.state >= ConnState::Connected {
            self.cl.clc.netchan.remote_address
        } else {
            let address = self.cl.cvars.rcon_address.string().clone();
            if address.is_empty() {
                com_printf!("You must either be connected,\nor set the 'rconAddress' cvar\nto issue rcon commands\n");
                return;
            }
            let Some(mut to) = NetAdr::parse(&address) else {
                com_printf!("Bad rconAddress\n");
                return;
            };
            if to.port == 0 && to.kind == NetAdrType::Ip {
                to.port = PORT_SERVER;
            }
            to
        };
        self.com.net.send_packet(NetSrc::Client, &message, &to);
        self.cl.pings.rcon_address = to;
    }

    /// `CL_SendPureChecksums`: the referenced pak checksums for a pure
    /// server. The command is `"cp"`, built in C as `"Yf"` + 10 per
    /// character to hide it from string searches.
    fn send_pure_checksums(&mut self) -> Q3Result<()> {
        let checksums = self.com.fs.referenced_pak_pure_checksums();
        let cmd: String = "Yf".chars().map(|c| char::from(c as u8 + 10)).collect();
        let msg = format!("{cmd} {} {checksums}", self.cl.cl.server_id);
        self.cl.add_reliable_command(truncate(&msg, q3_shared::MAX_INFO_VALUE - 1))
    }

    /// `CL_Vid_Restart_f`: restarts the video subsystem. The ui and cgame
    /// are reloaded too, because the renderer doesn't know what graphics to
    /// reload.
    fn vid_restart_cmd(&mut self) -> Q3Result<()> {
        // our extension: the renderer is made when the game starts (quake3
        // platform.rs create_renderer), so a vid_restart keeps it
        if let Some(r) = self.com.cvars.find("cl_renderer").and_then(|v| v.latched_string()) {
            com_printf!("cl_renderer \"{}\" needs a restart of the game: vid_restart keeps the current renderer\n", r);
        }
        // don't let them loop during the restart
        self.cl.snd.stop_all_sounds();
        self.shutdown_ui()?;
        self.shutdown_cgame()?;
        self.shutdown_ref();
        // client is no longer pure until new checksums are sent
        // (CL_ResetPureClientAtServer). Only when connected: queued while
        // disconnected, repeated restarts would overflow the queue.
        if self.cl.cls.state >= ConnState::Connected {
            self.cl.add_reliable_command("vdr")?;
        }
        // clear pak references
        self.com.fs.clear_pak_references(FS_UI_REF | FS_CGAME_REF);
        // reinitialize the filesystem if the game directory or checksum has
        // changed
        let feed = self.cl.clc.checksum_feed;
        self.com.fs.conditional_restart(&mut self.com.cvars, feed)?;

        let cls = &mut self.cl.cls;
        cls.renderer_started = false;
        cls.ui_started = false;
        cls.cgame_started = false;
        cls.sound_registered = false;

        // unpause so the cgame definately gets a snapshot and renders a frame
        self.com.cvars.set("cl_paused", "0");

        self.init_ref();
        self.start_hunk_users()?;

        // start the cgame if connected
        let state = self.cl.cls.state;
        if state > ConnState::Connected && state != ConnState::Cinematic {
            self.cl.cls.cgame_started = true;
            self.init_cgame()?;
            self.send_pure_checksums()?;
        }
        Ok(())
    }

    /// `CL_Snd_Restart_f`: restarts the sound subsystem. The cgame and game
    /// must restart too because the sound handles are invalid.
    fn snd_restart_cmd(&mut self) -> Q3Result<()> {
        self.cl.snd.shutdown(self.com);
        // S_Init: the sound system object is the engine's and stays
        self.cl.snd.init(self.com);
        self.vid_restart_cmd()
    }

    /// `CL_Configstrings_f`.
    fn configstrings_cmd(&mut self) {
        if self.cl.cls.state != ConnState::Active {
            com_printf!("Not connected to a server.\n");
            return;
        }
        for (i, s) in self.cl.cl.game_state.strings.iter().enumerate().take(MAX_CONFIGSTRINGS) {
            if !s.is_empty() {
                com_printf!("{:4}: {}\n", i, s);
            }
        }
    }

    /// `CL_Clientinfo_f`.
    fn clientinfo_cmd(&mut self) {
        com_printf!("--------- Client Information ---------\n");
        com_printf!("state: {}\n", self.cl.cls.state as i32);
        com_printf!("Server: {}\n", self.cl.cls.servername);
        com_printf!("User info settings:\n");
        info_print(&self.com.cvars.info_string(flags::USERINFO));
        com_printf!("--------------------------------------\n");
    }

    /// `CL_SetModel_f`.
    fn set_model_cmd(&mut self) {
        let arg = self.com.args.argv(1).to_owned();
        if arg.is_empty() {
            com_printf!("model is set to {}\n", self.com.cvars.variable_string("model"));
        } else {
            self.com.cvars.set("model", &arg);
            self.com.cvars.set("headmodel", &arg);
        }
    }

    /// `CL_ShowIP_f`.
    fn show_ip_cmd(&mut self) {
        match local_ip() {
            Some(ip) => com_printf!("IP: {}\n", ip),
            None => com_printf!("IP: unknown\n"),
        }
    }

    // ------------------------------------------------------------------
    // demo recording

    /// `CL_WriteDemoMessage`: dumps the current net message, prefixed by
    /// the length.
    pub fn write_demo_message(&mut self, msg: &Msg, header_bytes: usize) {
        let seq = self.cl.clc.server_message_sequence;
        let Some(df) = self.cl.clc.demofile.as_mut() else { return };
        // skip the packet sequencing information
        let payload = msg.as_bytes().get(header_bytes..).unwrap_or(&[]);
        df.data.extend(demo_frame(seq, payload));
    }

    /// `CL_StopRecord_f`: writes the demo out.
    fn stop_record(&mut self) {
        if !self.cl.clc.demorecording {
            com_printf!("Not recording a demo.\n");
            return;
        }
        // finish up
        if let Some(mut df) = self.cl.clc.demofile.take() {
            df.data.extend_from_slice(&DEMO_END);
            self.com.fs.write_file(&df.qpath, &df.data);
        }
        self.cl.clc.demorecording = false;
        self.cl.clc.sp_demo_recording = false;
        com_printf!("Stopped demo.\n");
    }

    /// `CL_Record_f`: `record [demoname]` begins recording a demo from the
    /// current position. The file is written when recording stops.
    fn record_cmd(&mut self) -> Q3Result<()> {
        if self.com.args.argc() > 2 {
            com_printf!("record <demoname>\n");
            return Ok(());
        }
        if self.cl.clc.demorecording {
            if !self.cl.clc.sp_demo_recording {
                com_printf!("Already recording.\n");
            }
            return Ok(());
        }
        if self.cl.cls.state != ConnState::Active {
            com_printf!("You must be in a level to record.\n");
            return Ok(());
        }

        // sync 0 doesn't prevent recording, so not forcing it off ..
        // everyone does g_sync 1 ; record ; g_sync 0 ..
        if self.com.cvars.variable_value("g_synchronousClients") == 0.0 {
            com_printf!("^3WARNING: You should set 'g_synchronousClients 1' for smoother demo recording\n");
        }

        let (demo_name, name) = if self.com.args.argc() == 2 {
            let demo_name = truncate(self.com.args.argv(1), MAX_QPATH - 1).to_owned();
            let name = format!("demos/{demo_name}.dm_{PROTOCOL_VERSION}");
            (demo_name, name)
        } else {
            // scan for a free demo name
            let mut found = (String::new(), String::new());
            for number in 0..=9999 {
                let demo_name = demo_filename(number);
                let name = format!("demos/{demo_name}.dm_{PROTOCOL_VERSION}");
                let exists = self.com.fs.file_exists(&name);
                found = (demo_name, name);
                if !exists {
                    break;
                }
            }
            found
        };

        com_printf!("recording to {}.\n", name);
        let gamestate = self.demo_gamestate_message()?;
        let clc = &mut self.cl.clc;
        clc.demorecording = true;
        clc.sp_demo_recording = self.com.cvars.variable_value("ui_recordSPDemo") != 0.0;
        clc.demo_name = demo_name;
        // don't start saving messages until a non-delta compressed message
        // is received
        clc.demowaiting = true;
        clc.demofile = Some(DemoFile {
            qpath: name,
            data: demo_frame(clc.server_message_sequence - 1, gamestate.as_bytes()),
            pos: 0,
        });
        // the rest of the demo file will be copied from net messages
        Ok(())
    }

    /// The gamestate message that starts a demo (`CL_Record_f`).
    fn demo_gamestate_message(&self) -> Q3Result<Msg> {
        let (cl, clc) = (&self.cl.cl, &self.cl.clc);
        let mut buf = Msg::new(MAX_MSGLEN);
        buf.bitstream();

        // all server->client messages acknowledge
        buf.write_long(clc.reliable_sequence);
        buf.write_byte(svc::GAMESTATE);
        buf.write_long(clc.server_command_sequence);

        // configstrings
        for (i, s) in cl.game_state.strings.iter().enumerate().take(MAX_CONFIGSTRINGS) {
            if s.is_empty() {
                continue;
            }
            buf.write_byte(svc::CONFIGSTRING);
            buf.write_short(i as i32);
            buf.write_big_string(s);
        }

        // baselines
        let nullstate = EntityState::default();
        for ent in cl.entity_baselines.iter().filter(|e| e.number != 0) {
            buf.write_byte(svc::BASELINE);
            buf.write_delta_entity(Some(&nullstate), Some(ent), true)?;
        }
        buf.write_byte(svc::EOF);

        // finished writing the gamestate stuff: the client num and the
        // checksum feed
        buf.write_long(clc.client_num);
        buf.write_long(clc.checksum_feed);

        // finished writing the client packet
        buf.write_byte(svc::EOF);
        Ok(buf)
    }

    // ------------------------------------------------------------------
    // demo playback

    /// `CL_DemoCompleted`, with ioq3's frame time stats (min, average,
    /// max and standard deviation of the frames' durations) and ours:
    /// the hitches, frames over twice the median, and the worst frames.
    fn demo_completed(&mut self) -> Q3Result<()> {
        if self.cl.cvars.timedemo.integer() != 0 {
            let time = self.com.milliseconds() - self.cl.clc.time_demo_start;
            if time > 0 {
                let frames = self.cl.clc.time_demo_frames;
                com_printf!(
                    "{} frames, {:3.1} seconds: {:3.1} fps\n",
                    frames,
                    f64::from(time) / 1000.0,
                    f64::from(frames) * 1000.0 / f64::from(time)
                );
                if let Some(s) = TimeDemoStats::new(&self.cl.clc.time_demo_durations) {
                    com_printf!("{}\n", s);
                }
            }
        }
        self.disconnect(true)?;
        self.next_demo()
    }

    /// `CL_ReadDemoMessage`.
    pub fn read_demo_message(&mut self) -> Q3Result<()> {
        let Some(df) = self.cl.clc.demofile.as_mut() else {
            return self.demo_completed();
        };
        match read_demo_frame(df)? {
            DemoFrame::End => self.demo_completed(),
            DemoFrame::Truncated => {
                com_printf!("Demo file was truncated.\n");
                self.demo_completed()
            }
            DemoFrame::Message(seq, data) => {
                self.cl.clc.server_message_sequence = seq;
                let mut buf = Msg::from_bytes(&data, MAX_MSGLEN);
                self.cl.clc.last_packet_time = self.cl.cls.realtime;
                buf.readcount = 0;
                self.parse_server_message(&mut buf)
            }
        }
    }

    /// `CL_WalkDemoExt`: tries `demos/<arg>.dm_<protocol>` for each demo
    /// protocol; the name tried last and the file if found.
    fn walk_demo_ext(&mut self, arg: &str) -> (String, Option<Vec<u8>>) {
        let mut name = String::new();
        for p in DEMO_PROTOCOLS {
            name = format!("demos/{arg}.dm_{p}");
            if let Some(data) = self.com.fs.read_file(&name) {
                com_printf!("Demo file: {}\n", name);
                return (name, Some(data));
            }
            com_printf!("Not found: {}\n", name);
        }
        (name, None)
    }

    /// `CL_PlayDemo_f`: `demo <demoname>`.
    fn play_demo_cmd(&mut self) -> Q3Result<()> {
        if self.com.args.argc() != 2 {
            com_printf!("playdemo <demoname>\n");
            return Ok(());
        }

        // make sure a local server is killed
        self.com.cvars.set("sv_killserver", "1");
        self.disconnect(true)?;

        // open the demo file
        let arg = self.com.args.argv(1).to_owned();

        // check for an extension .dm_?? (?? is protocol)
        let b = arg.as_bytes();
        let has_ext = b.len() > 6 && {
            let e = &b[b.len() - 6..];
            e[0] == b'.' && e[1].eq_ignore_ascii_case(&b'd') && e[2].eq_ignore_ascii_case(&b'm') && e[3] == b'_'
        };
        let (name, data) = if has_ext {
            let protocol = atoi(&arg[arg.len() - 2..]);
            if DEMO_PROTOCOLS.contains(&protocol) {
                let name = format!("demos/{arg}");
                let data = self.com.fs.read_file(&name);
                (name, data)
            } else {
                com_printf!("Protocol {} not supported for demos\n", protocol);
                self.walk_demo_ext(&arg[..arg.len() - 6])
            }
        } else {
            self.walk_demo_ext(&arg)
        };

        let Some(data) = data else {
            drop_error!("couldn't open {}", name);
        };
        self.cl.clc.demofile = Some(DemoFile { qpath: name, data, pos: 0 });
        self.cl.clc.demo_name = truncate(&arg, MAX_QPATH - 1).to_owned();

        self.con_close();

        self.cl.cls.state = ConnState::Connected;
        self.cl.clc.demoplaying = true;
        self.cl.cls.servername = truncate(&arg, q3_shared::MAX_OSPATH - 1).to_owned();

        // read demo messages until connected
        while self.cl.cls.state >= ConnState::Connected && self.cl.cls.state < ConnState::Primed {
            self.read_demo_message()?;
        }
        // don't get the first snapshot this frame, to prevent the long time
        // from the gamestate load from causing a time skip
        self.cl.clc.first_demo_frame_skipped = false;
        Ok(())
    }

    /// `CL_StartDemoLoop`: closing the main menu restarts the demo loop.
    pub fn start_demo_loop(&mut self) {
        self.com.cbuf.add_text("d1\n");
        self.cl.cls.key_catchers = 0;
    }

    /// `CL_NextDemo`: called when a demo or cinematic finishes. If the
    /// `nextdemo` cvar is set, that command is issued (it runs with the
    /// rest of the command buffer).
    pub fn next_demo(&mut self) -> Q3Result<()> {
        let v = truncate(&self.com.cvars.variable_string("nextdemo"), MAX_STRING_CHARS - 1).to_owned();
        com_dprintf!("CL_NextDemo: {}\n", v);
        if v.is_empty() {
            return Ok(());
        }
        self.com.cvars.set("nextdemo", "");
        self.com.cbuf.add_text(&v);
        self.com.cbuf.add_text("\n");
        Ok(())
    }

    // ------------------------------------------------------------------
    // downloads

    /// `CL_DownloadsComplete`: called when all downloading has been
    /// completed.
    pub fn downloads_complete(&mut self) -> Q3Result<()> {
        // if we downloaded files we need to restart the file system
        if self.cl.clc.download_restart {
            self.cl.clc.download_restart = false;
            // we possibly downloaded a pak: restart the file system to load
            // it
            let feed = self.cl.clc.checksum_feed;
            self.com.fs.restart(&mut self.com.cvars, feed)?;
            // inform the server so we get new gamestate info; by sending
            // the donedl command we request a new gamestate, so we don't
            // want to load stuff yet
            return self.cl.add_reliable_command("donedl");
        }

        // let the client game init and load data
        self.cl.cls.state = ConnState::Loading;

        // (C pumps Com_EventLoop here, which may change the gamestate)
        if self.cl.cls.state != ConnState::Loading {
            return Ok(());
        }

        // starting to load a map so we get out of full screen ui mode
        self.com.cvars.set("r_uiFullScreen", "0");

        // flush client memory and start loading stuff; this also (re)loads
        // the ui
        self.flush_memory()?;

        // initialize the CGame
        self.cl.cls.cgame_started = true;
        self.init_cgame()?;

        // set pure checksums
        self.send_pure_checksums()?;

        self.write_packet()?;
        self.write_packet()?;
        self.write_packet()
    }

    /// `CL_BeginDownload`: requests a file to download from the server,
    /// stored in the current game directory.
    fn begin_download(&mut self, local_name: &str, remote_name: &str) -> Q3Result<()> {
        com_dprintf!(
            "***** CL_BeginDownload *****\nLocalname: {}\nRemotename: {}\n****************************\n",
            local_name,
            remote_name
        );
        self.cl.clc.download_name = truncate(local_name, q3_shared::MAX_OSPATH - 1).to_owned();
        self.cl.clc.download_temp_name = format!("{local_name}.tmp");

        // set so the ui gets access to it
        let cv = &mut self.com.cvars;
        cv.set("cl_downloadName", remote_name);
        cv.set("cl_downloadSize", "0");
        cv.set("cl_downloadCount", "0");
        cv.set_value("cl_downloadTime", self.cl.cls.realtime as f32);

        self.cl.clc.download_block = 0; // starting new file
        self.cl.clc.download_count = 0;

        self.cl.add_reliable_command(&format!("download {remote_name}"))
    }

    /// `CL_NextDownload`: a download completed or failed.
    pub fn next_download(&mut self) -> Q3Result<()> {
        // we are looking to start a download here; the list format is
        // @remotename@localname@remotename@localname, etc.
        if self.cl.clc.download_list.is_empty() {
            return self.downloads_complete();
        }
        let list = std::mem::take(&mut self.cl.clc.download_list);
        let s = list.strip_prefix('@').unwrap_or(&list);
        let Some((remote_name, rest)) = s.split_once('@') else {
            return self.downloads_complete();
        };
        let (local_name, rest) = rest.split_once('@').unwrap_or((rest, ""));

        // ioq3 fix (FS_CheckDirTraversal): the names come from the server,
        // never write outside the game directory
        if local_name.contains("..") || local_name.starts_with('/') || local_name.contains('\\') || local_name.contains(':') {
            drop_error!("Invalid download name {}", local_name);
        }

        self.begin_download(local_name, remote_name)?;
        self.cl.clc.download_restart = true;

        // move over the rest
        self.cl.clc.download_list = rest.to_owned();
        Ok(())
    }

    /// `CL_InitDownloads`: after receiving a valid game state, checks the
    /// local paks against the server's and starts downloading the missing
    /// ones.
    pub fn init_downloads(&mut self) -> Q3Result<()> {
        if self.cl.cvars.allow_download.integer() == 0 {
            // autodownload is disabled on the client, but it's possible
            // that some referenced files on the server are missing
            if let Some(missing) = self.com.fs.compare_paks(false) {
                com_printf!(
                    "\nWARNING: You are missing some files referenced by the server:\n{}\
                     You might not be able to join the game\n\
                     Go to the setting menu to turn on autodownload, or get the file elsewhere\n\n",
                    missing
                );
            }
        } else if let Some(list) = self.com.fs.compare_paks(true) {
            com_printf!("Need paks: {}\n", list);
            self.cl.clc.download_list = list;
            if !self.cl.clc.download_list.is_empty() {
                // if autodownloading is not enabled on the server
                self.cl.cls.state = ConnState::Connected;
                return self.next_download();
            }
        }
        self.downloads_complete()
    }

    // ------------------------------------------------------------------
    // connection

    /// `CL_CheckForResend`: resends a connect message if the last one has
    /// timed out.
    fn check_for_resend(&mut self) -> Q3Result<()> {
        // don't send anything if playing back a demo
        if self.cl.clc.demoplaying {
            return Ok(());
        }
        // resend if we haven't gotten a reply yet
        let state = self.cl.cls.state;
        if state != ConnState::Connecting && state != ConnState::Challenging {
            return Ok(());
        }
        if self.cl.cls.realtime - self.cl.clc.connect_time < RETRANSMIT_TIMEOUT {
            return Ok(());
        }

        self.cl.clc.connect_time = self.cl.cls.realtime; // for retransmit requests
        self.cl.clc.connect_packet_count += 1;

        let to = self.cl.clc.server_address;
        match state {
            ConnState::Connecting => {
                // requesting a challenge
                if !to.is_lan() {
                    self.request_authorization();
                }
                self.oob_print(&to, "getchallenge");
            }
            ConnState::Challenging => {
                // sending back the challenge
                let port = self.net_qport();
                let mut info = truncate(&self.com.cvars.info_string(flags::USERINFO), MAX_INFO_STRING - 1).to_owned();
                set_info(&mut info, "protocol", &PROTOCOL_VERSION.to_string());
                set_info(&mut info, "qport", &port.to_string());
                set_info(&mut info, "challenge", &self.cl.clc.challenge.to_string());

                // quotes around the userinfo keep the server's tokenizer
                // from splitting it at spaces
                let data = q3_shared::latin1::encode(&format!("connect \"{info}\""));
                self.com.net.out_of_band_data(NetSrc::Client, &to, &data);
                // the most current userinfo has been sent, so watch for any
                // newer changes to userinfo variables
                self.com.cvars.modified_flags &= !flags::USERINFO;
            }
            _ => fatal_error!("CL_CheckForResend: bad cls.state"),
        }
        Ok(())
    }

    /// `CL_DisconnectPacket`: the server can drop the client and the
    /// netchan based disconnect can be lost. If the client keeps sending
    /// packets, the server sends out of band disconnect packets so the
    /// client doesn't have to wait for the full timeout period.
    fn disconnect_packet(&mut self, from: &NetAdr) -> Q3Result<()> {
        if self.cl.cls.state < ConnState::Authorizing {
            return Ok(());
        }
        // if not from our server, ignore it
        if !from.same(&self.cl.clc.netchan.remote_address) {
            return Ok(());
        }
        // if we have received packets within three seconds, ignore it (it
        // might be a malicious spoof)
        if self.cl.cls.realtime - self.cl.clc.last_packet_time < 3000 {
            return Ok(());
        }
        // drop the connection
        com_printf!("Server disconnected for unknown reason\n");
        self.com.cvars.set("com_errorMessage", "Server disconnected for unknown reason\n");
        self.disconnect(true)
    }

    /// `CL_MotdPacket`.
    fn motd_packet(&mut self, from: &NetAdr, info: &str) {
        // if not from our server, ignore it
        if !from.same(&self.cl.cls.update_server) {
            return;
        }
        // check challenge
        if info::value_for_key(info, "challenge") != self.cl.cls.update_challenge {
            return;
        }
        let motd = info::value_for_key(info, "motd").to_owned();
        self.cl.cls.update_info_string = truncate(info, MAX_INFO_STRING - 1).to_owned();
        self.com.cvars.set("cl_motdString", &motd);
    }

    /// `CL_ServersResponsePacket`.
    fn servers_response_packet(&mut self, msg: &Msg) {
        com_printf!("CL_ServersResponsePacket\n");
        let cls = &mut self.cl.cls;

        if cls.numglobalservers == -1 {
            // state to detect lack of servers or lack of response
            cls.numglobalservers = 0;
            cls.global_servers.clear();
            cls.global_server_addresses.clear();
        }

        let addresses = parse_servers_response(msg.as_bytes());
        let max = if cls.master_num == 0 { MAX_GLOBAL_SERVERS } else { MAX_OTHER_SERVERS };

        let mut i = 0;
        while i < addresses.len() {
            let count = if cls.master_num == 0 { cls.global_servers.len() } else { cls.mplayer_servers.len() };
            if count >= max {
                break;
            }
            let a = &addresses[i];
            i += 1;
            if server_address_known(cls, a) {
                continue;
            }
            let list = if cls.master_num == 0 { &mut cls.global_servers } else { &mut cls.mplayer_servers };
            list.push(new_server_info(a));
        }

        // if getting the global list and we couldn't store the servers in
        // the main list anymore, just store the addresses in an additional
        // list
        if cls.master_num == 0 {
            for a in &addresses[i..] {
                if cls.global_server_addresses.len() >= MAX_GLOBAL_SERVERS {
                    break;
                }
                if !server_address_known(cls, a) {
                    cls.global_server_addresses.push(*a);
                }
            }
        }

        let total = if cls.master_num == 0 {
            cls.numglobalservers = cls.global_servers.len() as i32;
            cls.global_servers.len() + cls.global_server_addresses.len()
        } else {
            cls.mplayer_servers.len()
        };
        com_printf!("{} servers parsed (total {})\n", addresses.len(), total);
    }

    /// `CL_ConnectionlessPacket`: responses to broadcasts, etc.
    fn connectionless_packet(&mut self, from: NetAdr, msg: &mut Msg) -> Q3Result<()> {
        msg.begin_reading_oob();
        msg.read_long(); // skip the -1

        let s = msg.read_string_line();
        let args = q3_common::cmd::CmdArgs::tokenize(&s);
        let c = args.argv(0);

        com_dprintf!("CL packet {}: {}\n", from, c);

        // challenge from the server we are connecting to
        if eq_nocase(c, "challengeResponse") {
            if self.cl.cls.state != ConnState::Connecting {
                com_printf!("Unwanted challenge response received.  Ignored.\n");
            } else {
                // start sending challenge response instead of challenge
                // request packets
                let clc = &mut self.cl.clc;
                clc.challenge = atoi(args.argv(1));
                self.cl.cls.state = ConnState::Challenging;
                clc.connect_packet_count = 0;
                clc.connect_time = -99999;
                // take this address as the new server address. This
                // allows a server proxy to hand off connections to multiple
                // servers
                clc.server_address = from;
                com_dprintf!("challengeResponse: {}\n", clc.challenge);
            }
            return Ok(());
        }

        // server connection
        if eq_nocase(c, "connectResponse") {
            if self.cl.cls.state >= ConnState::Connected {
                com_printf!("Dup connect received.  Ignored.\n");
                return Ok(());
            }
            if self.cl.cls.state != ConnState::Challenging {
                com_printf!("connectResponse packet while not connecting.  Ignored.\n");
                return Ok(());
            }
            // ioq3 fix: the port must match too
            if !from.same(&self.cl.clc.server_address) {
                com_printf!("connectResponse from a different address.  Ignored.\n");
                com_printf!("{} should have been {}\n", from, self.cl.clc.server_address);
                return Ok(());
            }
            self.cl.clc.netchan = Netchan::new(NetSrc::Client, from, self.net_qport());
            self.cl.cls.state = ConnState::Connected;
            self.cl.clc.last_packet_sent_time = -9999; // send first packet immediately
            return Ok(());
        }

        // server responding to an info broadcast
        if eq_nocase(c, "infoResponse") {
            self.server_info_packet(from, msg);
            return Ok(());
        }

        // server responding to a get playerlist
        if eq_nocase(c, "statusResponse") {
            self.server_status_response(from, msg);
            return Ok(());
        }

        // a disconnect message from the server, which will happen if the
        // server dropped the connection but it is still getting packets
        // from us
        if eq_nocase(c, "disconnect") {
            return self.disconnect_packet(&from);
        }

        // ioq3 fix: echo and print are only accepted from the server we
        // talk to or the last rcon address, so spoofed packets can't make
        // us flood others or fill the console
        let trusted = from.same(&self.cl.clc.server_address) || from.same(&self.cl.pings.rcon_address);

        // echo request from server
        if eq_nocase(c, "echo") {
            if trusted {
                let text = args.argv(1).to_owned();
                self.oob_print(&from, &text);
            }
            return Ok(());
        }

        // cd check: we don't use these now, so dump them on the floor
        if eq_nocase(c, "keyAuthorize") {
            return Ok(());
        }

        // global MOTD from id
        if eq_nocase(c, "motd") {
            let info = args.argv(1).to_owned();
            self.motd_packet(&from, &info);
            return Ok(());
        }

        // print request from server
        if eq_nocase(c, "print") {
            if trusted {
                let s = msg.read_string();
                self.cl.clc.server_message = truncate(&s, MAX_STRING_CHARS - 1).to_owned();
                com_printf!("{}", s);
            }
            return Ok(());
        }

        // list of servers sent back by a master server
        if c.starts_with("getserversResponse") {
            self.servers_response_packet(msg);
            return Ok(());
        }

        com_dprintf!("Unknown connectionless packet command.\n");
        Ok(())
    }

    /// `CL_PacketEvent`: a packet from the network (or loopback).
    pub fn packet_event(&mut self, from: NetAdr, msg: &mut Msg) -> Q3Result<()> {
        self.cl.clc.last_packet_time = self.cl.cls.realtime;

        if msg.cursize >= 4 && msg.data[..4] == [0xff; 4] {
            return self.connectionless_packet(from, msg);
        }

        if self.cl.cls.state < ConnState::Connected {
            return Ok(()); // can't be a valid sequenced packet
        }

        if msg.cursize < 4 {
            com_printf!("{}: Runt packet\n", from);
            return Ok(());
        }

        // packet from server
        if !from.same(&self.cl.clc.netchan.remote_address) {
            com_dprintf!("{}:sequenced packet without connection\n", from);
            return Ok(());
        }

        if !self.netchan_process(msg)? {
            return Ok(()); // out of order, duplicated, etc
        }

        // the header is different lengths for reliable and unreliable
        // messages
        let header_bytes = msg.readcount;

        // track the last message received so it can be returned in client
        // messages, allowing the server to detect a dropped gamestate
        // (the first long of the message, which the netchan leaves as the
        // incoming sequence also for reassembled fragments)
        self.cl.clc.server_message_sequence = self.cl.clc.netchan.incoming_sequence;

        self.cl.clc.last_packet_time = self.cl.cls.realtime;
        self.parse_server_message(msg)?;

        // we don't know if it is ok to save a demo message until after we
        // have parsed the frame
        if self.cl.clc.demorecording && !self.cl.clc.demowaiting {
            self.write_demo_message(msg, header_bytes);
        }
        Ok(())
    }

    /// `CL_CheckTimeout`.
    fn check_timeout(&mut self) -> Q3Result<()> {
        let paused = self.cl.cvars.cl_paused.integer() != 0 && self.cl.cvars.sv_paused.integer() != 0;
        let state = self.cl.cls.state;
        let timeout = (self.cl.cvars.timeout.value() * 1000.0) as i32;
        if !paused
            && state >= ConnState::Connected
            && state != ConnState::Cinematic
            && self.cl.cls.realtime - self.cl.clc.last_packet_time > timeout
        {
            self.cl.cl.timeoutcount += 1;
            if self.cl.cl.timeoutcount > 5 {
                // timeoutcount saves debugger
                com_printf!("\nServer connection timed out.\n");
                return self.disconnect(true);
            }
        } else {
            self.cl.cl.timeoutcount = 0;
        }
        Ok(())
    }

    /// `CL_CheckUserinfo`.
    fn check_userinfo(&mut self) -> Q3Result<()> {
        // don't add reliable commands when not yet connected
        if self.cl.cls.state < ConnState::Challenging {
            return Ok(());
        }
        // don't overflow the reliable command buffer when paused
        if self.cl.cvars.cl_paused.integer() != 0 {
            return Ok(());
        }
        // send a reliable userinfo update if needed
        if self.com.cvars.modified_flags & flags::USERINFO != 0 {
            self.com.cvars.modified_flags &= !flags::USERINFO;
            let info = self.com.cvars.info_string(flags::USERINFO);
            self.cl.add_reliable_command(&format!("userinfo \"{info}\""))?;
        }
        Ok(())
    }

    /// `CL_Frame`.
    pub fn frame(&mut self, mut msec: i32) -> Q3Result<()> {
        if !self.cl_running() {
            return Ok(());
        }

        if self.cl.cls.cddialog {
            // bring up the cd error dialog if needed
            self.cl.cls.cddialog = false;
            self.call_ui(&[UI_SET_ACTIVE_MENU, UIMENU_NEED_CD])?;
        } else if self.cl.cls.state == ConnState::Disconnected
            && self.cl.cls.key_catchers & KEYCATCH_UI == 0
            && !self.sv_running()
        {
            // if disconnected, bring up the menu
            self.cl.snd.stop_all_sounds();
            self.call_ui(&[UI_SET_ACTIVE_MENU, UIMENU_MAIN])?;
        }

        // if recording an avi, lock to a fixed fps
        let avidemo = self.cl.cvars.avidemo.integer();
        if avidemo != 0 && msec != 0 {
            // save the current screen
            if self.cl.cls.state == ConnState::Active || self.cl.cvars.forceavidemo.integer() != 0 {
                self.com.cbuf.insert_text("screenshot silent\n");
            }
            // fixed time for next frame
            msec = (((1000 / avidemo) as f32) * self.cl.cvars.timescale.value()) as i32;
            if msec == 0 {
                msec = 1;
            }
        }

        // save the msec before checking pause
        self.cl.cls.real_frametime = msec;
        // decide the simulation time
        self.cl.cls.frametime = msec;
        self.cl.cls.realtime += msec;

        if self.com.cvars.variable_integer("cl_timegraph") != 0 {
            self.scr_debug_graph(self.cl.cls.real_frametime as f32 * 0.25, 0);
        }

        // see if we need to update any userinfo
        self.check_userinfo()?;
        // if we haven't gotten a packet in a long time, drop the connection
        self.check_timeout()?;
        // send intentions now
        self.send_cmd()?;
        // resend a connection request if necessary
        self.check_for_resend()?;
        // decide on the serverTime to render
        self.set_cgame_time()?;
        // update the screen
        self.scr_update_screen()?;
        // update audio
        self.cl.snd.update_frame(self.com);
        // advance local effects for next frame
        self.scr_run_cinematic()?;
        self.con_run_console();

        self.cl.cls.framecount += 1;
        Ok(())
    }

    // ------------------------------------------------------------------
    // server browser

    /// `CL_ServerInfoPacket`.
    fn server_info_packet(&mut self, from: NetAdr, msg: &mut Msg) {
        let info_string = msg.read_string();

        // if this isn't the correct protocol version, ignore it
        let prot = atoi(info::value_for_key(&info_string, "protocol"));
        if prot != PROTOCOL_VERSION {
            com_dprintf!("Different protocol info packet: {}\n", info_string);
            return;
        }

        // iterate servers waiting for ping response
        let realtime = self.cl.cls.realtime;
        let waiting = self
            .cl
            .pings
            .pinglist
            .iter()
            .position(|p| p.adr.port != 0 && p.time == 0 && from.same(&p.adr));
        if let Some(i) = waiting {
            let ping = &mut self.cl.pings.pinglist[i];
            // calc ping time
            ping.time = realtime - ping.start + 1;
            com_dprintf!("ping time {}ms from {}\n", ping.time, from);

            // save of info
            ping.info = truncate(&info_string, MAX_INFO_STRING - 1).to_owned();

            // tack on the net type; these must match the netnames strings
            // of the ui
            let net_type = match from.kind {
                NetAdrType::Broadcast | NetAdrType::Ip => 1,
                _ => 0,
            };
            set_info(&mut ping.info, "nettype", &net_type.to_string());
            let time = ping.time;
            set_server_info_by_address(&mut self.cl.cls, &from, Some(&info_string), time);
            return;
        }

        // if not just sent a local broadcast or pinging local servers
        if self.cl.cls.ping_update_source != AS_LOCAL {
            return;
        }

        let local = &mut self.cl.cls.local_servers;
        // avoid duplicate
        if local.iter().any(|s| from.same(&s.adr)) {
            return;
        }
        if local.len() >= MAX_OTHER_SERVERS {
            com_dprintf!("MAX_OTHER_SERVERS hit, dropping infoResponse\n");
            return;
        }

        // add this to the list
        local.push(ServerInfo {
            adr: from,
            ping: -1,
            net_type: netadr_type_c(from.kind),
            visible: true,
            ..ServerInfo::default()
        });

        let mut info = truncate(&msg.read_string(), MAX_INFO_STRING - 2).to_owned();
        if !info.is_empty() {
            if !info.ends_with('\n') {
                info.push('\n');
            }
            com_printf!("{}: {}", from, info);
        }
    }

    /// `CL_GetServerStatus`: the status slot for `from`: its own, a
    /// retrieved one, or the oldest.
    fn get_server_status(&mut self, from: &NetAdr) -> usize {
        let list = &self.cl.pings.server_status_list;
        if let Some(i) = list.iter().position(|s| from.same(&s.address)) {
            return i;
        }
        if let Some(i) = list.iter().position(|s| s.retrieved) {
            return i;
        }
        // the oldest (the first on ties, as in C)
        let mut oldest = 0;
        for (i, s) in list.iter().enumerate() {
            if s.start_time < list[oldest].start_time {
                oldest = i;
            }
        }
        oldest
    }

    /// `CL_ServerStatus`: `(status, text)`; see the C comment for the
    /// status values.
    ///
    /// `None` resets all requests. A `max_len` of 0 stands for the C NULL
    /// string: it resets the request for this address. Otherwise the result
    /// is 1 with the status text once the server answered, and 0 while the
    /// request is (re)sent.
    pub fn server_status(&mut self, server_address: Option<&str>, max_len: usize) -> Q3Result<(i32, String)> {
        // if no server address then reset all server status requests
        let Some(server_address) = server_address else {
            for s in &mut self.cl.pings.server_status_list {
                s.address.port = 0;
                s.retrieved = true;
            }
            return Ok((0, String::new()));
        };
        // get the address
        let Some(to) = NetAdr::parse(server_address) else {
            return Ok((0, String::new()));
        };
        let idx = self.get_server_status(&to);
        let now = self.com.milliseconds();
        let resend = self.cl.cvars.server_status_resend_time.integer();
        let status = &mut self.cl.pings.server_status_list[idx];

        // if no server status string then reset the server status request
        // for this address
        if max_len == 0 {
            status.retrieved = true;
            return Ok((0, String::new()));
        }

        if to.same(&status.address) {
            // if we received a response for this server status request
            if !status.pending {
                let text = truncate(&status.string, max_len - 1).to_owned();
                status.retrieved = true;
                status.start_time = 0;
                return Ok((1, text));
            }
            // resend the request regularly
            if status.start_time < now - resend {
                status.print = false;
                status.pending = true;
                status.retrieved = false;
                status.time = 0;
                status.start_time = now;
                self.oob_print(&to, "getstatus");
            }
        } else if status.retrieved {
            status.address = to;
            status.print = false;
            status.pending = true;
            status.retrieved = false;
            status.start_time = now;
            status.time = 0;
            self.oob_print(&to, "getstatus");
        }
        Ok((0, String::new()))
    }

    /// `CL_ServerStatusResponse`.
    fn server_status_response(&mut self, from: NetAdr, msg: &mut Msg) {
        // if we didn't request this server status
        let Some(idx) = self.cl.pings.server_status_list.iter().position(|s| from.same(&s.address)) else {
            return;
        };
        let print = self.cl.pings.server_status_list[idx].print;

        let settings = msg.read_string_line();
        let mut out = settings.clone();

        if print {
            com_printf!("Server settings:\n");
            // print cvars
            let body = settings.strip_prefix('\\').unwrap_or(&settings);
            if !body.is_empty() {
                for pair in body.split('\\').collect::<Vec<_>>().chunks(2) {
                    com_printf!("{:<24}", pair[0]);
                    if let Some(v) = pair.get(1) {
                        com_printf!("{}\n", v);
                    }
                }
            }
        }

        out.push('\\');

        if print {
            com_printf!("\nPlayers:\n");
            com_printf!("num: score: ping: name:\n");
        }
        let mut i = 0;
        loop {
            let line = msg.read_string_line();
            if line.is_empty() {
                break;
            }
            out.push('\\');
            out.push_str(&line);
            if print {
                let mut it = line.split_whitespace();
                let score = it.next().map_or(0, atoi);
                let ping = it.next().map_or(0, atoi);
                // the name is after the second space
                let name = line.splitn(3, ' ').nth(2).unwrap_or("unknown");
                com_printf!("{:<2}   {:<3}    {:<3}   {}\n", i, score, ping, name);
            }
            i += 1;
        }
        out.push('\\');

        let now = self.com.milliseconds();
        let status = &mut self.cl.pings.server_status_list[idx];
        status.string = truncate(&out, BIG_INFO_STRING - 1).to_owned();
        status.time = now;
        status.address = from;
        status.pending = false;
        if print {
            status.retrieved = true;
        }
    }

    /// `CL_LocalServers_f`.
    fn local_servers_cmd(&mut self) {
        com_printf!("Scanning for servers on the local network...\n");

        // reset the list, waiting for response
        self.cl.cls.local_servers.clear();
        self.cl.cls.ping_update_source = AS_LOCAL;

        // the 'xxx' in the message is a challenge that will be echoed back
        // by the server. We don't care about that here, but master servers
        // can use that to prevent spoofed server responses from invalid ip
        let message = b"\xff\xff\xff\xffgetinfo xxx";

        // send each message twice in case one is dropped
        for _ in 0..2 {
            // send a broadcast packet on each server port; we support
            // multiple server ports so a single machine can nicely run
            // multiple servers
            for j in 0..NUM_SERVER_PORTS {
                let to = NetAdr { kind: NetAdrType::Broadcast, ip: [255; 4], port: PORT_SERVER + j };
                self.com.net.send_packet(NetSrc::Client, message, &to);
            }
        }
    }

    /// `CL_GlobalServers_f`. ioq3 fix: source zero queries all configured
    /// masters, and 1 through 5 select a single master for the global list.
    /// The retail UI's former MPlayer source still uses its separate list.
    fn global_servers_cmd(&mut self) {
        let args = self.com.args.clone();
        let master = atoi(args.argv(1));
        if args.argc() < 3 || !(0..=CL_NUM_SV_MASTERS as i32).contains(&master) {
            com_printf!("usage: globalservers <master# 0-5> <protocol> [keywords]\n");
            return;
        }

        let retail_mplayer = master == 1 && self.cl.uivm.as_ref().is_some_and(|ui| !ui.is_native());
        self.cl.cls.master_num = i32::from(retail_mplayer);
        if retail_mplayer {
            self.cl.cls.mplayer_servers.clear();
            self.cl.cls.ping_update_source = AS_MPLAYER;
        } else {
            self.cl.cls.numglobalservers = -1;
            self.cl.cls.ping_update_source = AS_GLOBAL;
        }

        let mut command = format!("getservers {}", args.argv(2));
        // tack on keywords
        for i in 3..args.argc() {
            command.push(' ');
            command.push_str(args.argv(i));
        }
        // if we are a demo, automatically add a "demo" keyword
        if self.com.cvars.variable_value("fs_restrict") != 0.0 {
            command.push_str(" demo");
        }

        let masters: Vec<_> = (1..=CL_NUM_SV_MASTERS)
            .filter(|&i| master == 0 || retail_mplayer || i == master as usize)
            .map(|i| self.com.cvars.variable_string(&format!("sv_master{i}")))
            .collect();

        let mut sent = 0;
        for (i, m) in masters.iter().enumerate() {
            if m.is_empty() || masters[..i].iter().any(|o| eq_nocase(o, m)) {
                continue; // empty or duplicate
            }
            let Some(mut to) = NetAdr::parse(m) else {
                com_printf!("Couldn't resolve master server {}\n", m);
                continue;
            };
            if !m.contains(':') {
                to.port = PORT_MASTER; // NetAdr::parse defaults to the game port
            }
            com_printf!("...{} ({})\n", m, to);
            self.com.net.out_of_band_print(NetSrc::Server, &to, &command);
            sent += 1;
        }
        if sent == 0 {
            com_printf!("No master server could be resolved.\n");
        }
    }

    /// `CL_GetPing`: `(address, ping time)` of ping slot `n`.
    pub fn get_ping(&mut self, n: usize) -> (String, i32) {
        let Some(ping) = self.cl.pings.pinglist.get(n) else { return (String::new(), 0) };
        if ping.adr.port == 0 {
            // empty slot
            return (String::new(), 0);
        }
        let adr = ping.adr;
        let mut time = ping.time;
        if time == 0 {
            // check for timeout
            time = self.cl.cls.realtime - ping.start;
            let max_ping = self.com.cvars.variable_integer("cl_maxPing").max(100);
            if time < max_ping {
                // not timed out yet
                time = 0;
            }
        }
        let (info, ping_time) = (ping.info.clone(), ping.time);
        set_server_info_by_address(&mut self.cl.cls, &adr, Some(&info), ping_time);
        (adr.to_string(), time)
    }

    /// `CL_UpdateServerInfo`.
    pub fn update_server_info(&mut self, n: usize) {
        let Some(ping) = self.cl.pings.pinglist.get(n) else { return };
        if ping.adr.port == 0 {
            return;
        }
        let (adr, info, time) = (ping.adr, ping.info.clone(), ping.time);
        set_server_info_by_address(&mut self.cl.cls, &adr, Some(&info), time);
    }

    /// `CL_GetPingInfo`.
    pub fn get_ping_info(&self, n: usize) -> String {
        match self.cl.pings.pinglist.get(n) {
            Some(p) if p.adr.port != 0 => p.info.clone(),
            _ => String::new(), // empty slot
        }
    }

    /// `CL_ClearPing`.
    pub fn clear_ping(&mut self, n: usize) {
        if let Some(p) = self.cl.pings.pinglist.get_mut(n) {
            p.adr.port = 0;
        }
    }

    /// `CL_GetPingQueueCount`.
    pub fn get_ping_queue_count(&self) -> i32 {
        self.cl.pings.pinglist.iter().filter(|p| p.adr.port != 0).count() as i32
    }

    /// `CL_GetFreePing`: a free slot, or the oldest one.
    fn get_free_ping(&mut self) -> usize {
        let realtime = self.cl.cls.realtime;
        let list = &mut self.cl.pings.pinglist;
        for (i, p) in list.iter_mut().enumerate() {
            // find free ping slot
            if p.adr.port != 0 {
                if p.time == 0 {
                    if realtime - p.start < 500 {
                        // still waiting for response
                        continue;
                    }
                } else if p.time < 500 {
                    // results have not been queried
                    continue;
                }
            }
            // clear it
            p.adr.port = 0;
            return i;
        }
        // use oldest entry
        let mut best = 0;
        let mut oldest = i32::MIN;
        for (i, p) in list.iter().enumerate() {
            let time = realtime - p.start;
            if time > oldest {
                oldest = time;
                best = i;
            }
        }
        best
    }

    /// `CL_Ping_f`.
    pub(crate) fn ping_cmd(&mut self) {
        if self.com.args.argc() != 2 {
            com_printf!("usage: ping [server]\n");
            return;
        }
        let Some(to) = NetAdr::parse(self.com.args.argv(1)) else { return };
        let i = self.get_free_ping();
        let realtime = self.cl.cls.realtime;
        let p = &mut self.cl.pings.pinglist[i];
        p.adr = to;
        p.start = realtime;
        p.time = 0;
        set_server_info_by_address(&mut self.cl.cls, &to, None, 0);
        self.oob_print(&to, "getinfo xxx");
    }

    /// `CL_UpdateVisiblePings_f`.
    pub fn update_visible_pings(&mut self, source: i32) -> Q3Result<bool> {
        if !(AS_LOCAL..=AS_FAVORITES).contains(&source) {
            return Ok(false);
        }
        self.cl.cls.ping_update_source = source;
        let mut status = false;

        let mut slots = self.get_ping_queue_count() as usize;
        if slots < MAX_PINGREQUESTS {
            let mut max = servers_mut(&mut self.cl.cls, source).len();
            if source == AS_GLOBAL {
                max = max.min(self.cl.cls.numglobalservers.max(0) as usize);
            }
            for i in 0..max {
                let server = &servers_mut(&mut self.cl.cls, source)[i];
                if !server.visible {
                    continue;
                }
                if server.ping == -1 {
                    if slots >= MAX_PINGREQUESTS {
                        break;
                    }
                    let adr = server.adr;
                    let pings = &mut self.cl.pings.pinglist;
                    // already on the list?
                    if pings.iter().any(|p| p.adr.port != 0 && p.adr.same(&adr)) {
                        continue;
                    }
                    status = true;
                    let Some(j) = pings.iter().position(|p| p.adr.port == 0) else { break };
                    pings[j] = Ping { adr, start: self.cl.cls.realtime, time: 0, info: pings[j].info.clone() };
                    self.oob_print(&adr, "getinfo xxx");
                    slots += 1;
                } else if server.ping == 0 {
                    // the server has a ping higher than cl_maxPing or the
                    // ping packet got lost: if we are updating global
                    // servers, overwrite this server with one from the
                    // additional global servers (`visible` stays untouched)
                    if source == AS_GLOBAL
                        && let Some(a) = self.cl.cls.global_server_addresses.pop()
                    {
                        init_server_info(&mut self.cl.cls.global_servers[i], &a);
                    }
                }
            }
        }

        if slots != 0 {
            status = true;
        }
        for i in 0..MAX_PINGREQUESTS {
            if self.cl.pings.pinglist[i].adr.port == 0 {
                continue;
            }
            let (_, ping_time) = self.get_ping(i);
            if ping_time != 0 {
                self.clear_ping(i);
                status = true;
            }
        }
        Ok(status)
    }

    /// `CL_ServerStatus_f`.
    fn server_status_cmd(&mut self) {
        let server = if self.com.args.argc() != 2 {
            if self.cl.cls.state != ConnState::Active || self.cl.clc.demoplaying {
                com_printf!("Not connected to a server.\n");
                com_printf!("Usage: serverstatus [server]\n");
                return;
            }
            self.cl.cls.servername.clone()
        } else {
            self.com.args.argv(1).to_owned()
        };
        let Some(to) = NetAdr::parse(&server) else { return };

        self.oob_print(&to, "getstatus");

        let idx = self.get_server_status(&to);
        let status = &mut self.cl.pings.server_status_list[idx];
        status.address = to;
        status.print = true;
        status.pending = true;
    }

    /// `UI_VERIFY_CDKEY` as the ui sees it: always valid, as in ioquake3's
    /// `STANDALONE` build of `CL_CDKeyValidate`. id's authorize server is
    /// gone, so the key checks nothing; without this the main menu opens
    /// the CD key prompt until any key (even an empty one) is accepted.
    /// [`Self::cd_key_validate`] keeps the retail format check.
    pub fn ui_verify_cd_key(_key: &str, _checksum: Option<&str>) -> bool {
        true
    }

    /// `CL_CDKeyValidate`.
    pub fn cd_key_validate(key: &str, checksum: Option<&str>) -> bool {
        if key.len() != CDKEY_LEN {
            return false;
        }
        if checksum.is_some_and(|c| c.len() != CDCHKSUM_LEN) {
            return false;
        }
        let mut sum: u8 = 0;
        for ch in key.bytes() {
            let ch = ch.to_ascii_uppercase();
            if !b"2378ABCDGHJLPRSTW".contains(&ch) || ch == b'8' {
                return false;
            }
            sum = sum.wrapping_add(ch);
        }
        match checksum {
            Some(c) => eq_nocase(&format!("{sum:02x}"), c),
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cd_key_validate() {
        // all valid characters, any checksum length 2
        let key = "2337ABCDGHJLPRST";
        let sum = key.bytes().fold(0u8, |a, b| a.wrapping_add(b));
        let chk = format!("{sum:02x}");
        assert!(ClCtx::cd_key_validate(key, None));
        assert!(ClCtx::cd_key_validate(key, Some(&chk)));
        assert!(ClCtx::cd_key_validate(&key.to_lowercase(), Some(&chk.to_uppercase())));
        assert!(!ClCtx::cd_key_validate(key, Some("zz")));
        assert!(!ClCtx::cd_key_validate(key, Some("abc")));
        // wrong length, invalid characters
        assert!(!ClCtx::cd_key_validate("2337ABCD", None));
        assert!(!ClCtx::cd_key_validate("2337ABCDGHJLPRS8", None));
        assert!(!ClCtx::cd_key_validate("2337ABCDGHJLPRS1", None));
        assert!(!ClCtx::cd_key_validate("2337ABCDGHJLPRS-", None));
    }

    #[test]
    fn servers_response_parsing() {
        let mut pkt = b"\xff\xff\xff\xffgetserversResponse".to_vec();
        pkt.extend_from_slice(b"\\");
        pkt.extend_from_slice(&[192, 168, 1, 2, 0x6d, 0x38]); // 27960
        pkt.extend_from_slice(b"\\");
        pkt.extend_from_slice(&[10, 0, 0, 1, 0x6d, 0x39]);
        pkt.extend_from_slice(b"\\EOT\0\0\0");
        let a = parse_servers_response(&pkt);
        assert_eq!(
            a,
            vec![
                ServerAddress { ip: [192, 168, 1, 2], port: 27960 },
                ServerAddress { ip: [10, 0, 0, 1], port: 27961 },
            ]
        );
        // truncated packets never read out of bounds
        for n in 0..pkt.len() {
            let a = parse_servers_response(&pkt[..n]);
            assert!(a.len() <= 2);
        }
        // a syntax error stops the parse
        let mut bad = b"getserversResponse\\".to_vec();
        bad.extend_from_slice(&[1, 2, 3, 4, 0, 80, b'x', b'\\']);
        assert!(parse_servers_response(&bad).is_empty());
    }

    #[test]
    fn demo_framing_round_trip() {
        let mut df = DemoFile::default();
        df.data.extend(demo_frame(41, b"gamestate"));
        df.data.extend(demo_frame(42, b"snap"));
        df.data.extend_from_slice(&DEMO_END);
        assert_eq!(read_demo_frame(&mut df).unwrap(), DemoFrame::Message(41, b"gamestate".to_vec()));
        assert_eq!(read_demo_frame(&mut df).unwrap(), DemoFrame::Message(42, b"snap".to_vec()));
        assert_eq!(read_demo_frame(&mut df).unwrap(), DemoFrame::End);
        assert_eq!(read_demo_frame(&mut df).unwrap(), DemoFrame::End);

        // truncated message
        let mut df = DemoFile { data: demo_frame(1, b"0123456789")[..12].to_vec(), ..Default::default() };
        assert_eq!(read_demo_frame(&mut df).unwrap(), DemoFrame::Truncated);

        // oversize and negative lengths are drops
        let mut data = 1i32.to_le_bytes().to_vec();
        data.extend_from_slice(&((MAX_MSGLEN + 1) as i32).to_le_bytes());
        assert!(read_demo_frame(&mut DemoFile { data, ..Default::default() }).is_err());
        let mut data = 1i32.to_le_bytes().to_vec();
        data.extend_from_slice(&(-5i32).to_le_bytes());
        assert!(read_demo_frame(&mut DemoFile { data, ..Default::default() }).is_err());
    }

    #[test]
    fn demo_names() {
        assert_eq!(demo_filename(0), "demo0000");
        assert_eq!(demo_filename(123), "demo0123");
        assert_eq!(demo_filename(12345), "demo9999");
    }

    #[test]
    fn server_info_fields() {
        let mut s = ServerInfo::default();
        let info = "\\hostname\\My Server\\mapname\\q3dm17\\clients\\3\\sv_maxclients\\16\\gametype\\4\\nettype\\1\\minping\\0\\maxping\\400\\game\\osp";
        set_server_info(&mut s, Some(info), 55);
        assert_eq!(s.host_name, "My Server");
        assert_eq!(s.map_name, "q3dm17");
        assert_eq!((s.clients, s.max_clients, s.game_type, s.net_type), (3, 16, 4, 1));
        assert_eq!((s.min_ping, s.max_ping, s.ping), (0, 400, 55));
        assert_eq!(s.game, "osp");
        set_server_info(&mut s, None, 9);
        assert_eq!((s.host_name.as_str(), s.ping), ("My Server", 9));
    }

    #[test]
    fn server_address_dedup() {
        let mut cls = ClientStatic::default();
        let a = ServerAddress { ip: [1, 2, 3, 4], port: 27960 };
        assert!(!server_address_known(&cls, &a));
        cls.global_servers.push(new_server_info(&a));
        assert!(server_address_known(&cls, &a));
        assert!(cls.global_servers[0].visible && cls.global_servers[0].ping == -1);
        let b = ServerAddress { ip: [1, 2, 3, 4], port: 27961 };
        assert!(!server_address_known(&cls, &b));
        cls.global_server_addresses.push(b);
        assert!(server_address_known(&cls, &b));
    }

    #[test]
    fn reliable_command_overflow() {
        let mut cl = Client {
            cls: Default::default(),
            cl: Default::default(),
            clc: Default::default(),
            con: Default::default(),
            keys: Default::default(),
            input: Default::default(),
            cin: Default::default(),
            cvars: Default::default(),
            pings: Default::default(),
            cgvm: None,
            uivm: None,
            native_cgame: None,
            native_ui: None,
            re: Box::new(crate::refapi::NullRenderer::default()),
            snd: Box::new(crate::sound::NullSound::default()),
        };
        for i in 0..MAX_RELIABLE_COMMANDS {
            cl.add_reliable_command(&format!("cmd {i}")).unwrap();
        }
        assert!(cl.add_reliable_command("one too many").is_err());
        // the disconnect may still use the last slot
        cl.add_reliable_command_ex("disconnect", true).unwrap();
        assert_eq!(cl.clc.reliable_commands[(cl.clc.reliable_sequence & 63) as usize], "disconnect");
    }
}

/// The frame time stats of a timedemo (ioq3's `CL_DemoCompleted`, and the
/// hitches: frames over twice the median).
#[derive(Debug, PartialEq)]
pub struct TimeDemoStats {
    pub min: u16,
    pub avg: f64,
    pub max: u16,
    pub std_dev: f64,
    pub median: u16,
    /// Frames over twice the median (at least 1 ms over it).
    pub hitches: usize,
    /// The slowest frames: (frame number, milliseconds), worst first.
    pub worst: Vec<(usize, u16)>,
}

impl TimeDemoStats {
    /// The stats of `durations` (milliseconds per frame); none if empty.
    pub fn new(durations: &[u16]) -> Option<TimeDemoStats> {
        if durations.is_empty() {
            return None;
        }
        let n = durations.len() as f64;
        let avg = durations.iter().map(|&d| f64::from(d)).sum::<f64>() / n;
        let var = durations.iter().map(|&d| (f64::from(d) - avg).powi(2)).sum::<f64>() / n;
        let mut sorted = durations.to_vec();
        sorted.sort_unstable();
        let median = sorted[sorted.len() / 2];
        let limit = (median * 2).max(median + 1);
        let mut worst: Vec<(usize, u16)> = durations.iter().copied().enumerate().collect();
        worst.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        worst.truncate(5);
        Some(TimeDemoStats {
            min: sorted[0],
            avg,
            max: sorted[sorted.len() - 1],
            std_dev: var.sqrt(),
            median,
            hitches: durations.iter().filter(|&&d| d > limit).count(),
            worst,
        })
    }
}

impl std::fmt::Display for TimeDemoStats {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "frame ms: min {} avg {:.1} max {} std dev {:.1} median {}; {} hitches (over twice the median); worst:",
            self.min, self.avg, self.max, self.std_dev, self.median, self.hitches
        )?;
        for (frame, ms) in &self.worst {
            write!(f, " {ms} at {frame}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod time_demo_tests {
    use super::TimeDemoStats;

    #[test]
    fn stats_find_the_hitches() {
        assert_eq!(TimeDemoStats::new(&[]), None);
        let s = TimeDemoStats::new(&[6, 6, 7, 6, 40, 6, 13, 6]).unwrap();
        assert_eq!((s.min, s.max, s.median, s.hitches), (6, 40, 6, 2));
        assert_eq!(s.worst[..2], [(4, 40), (6, 13)]);
        assert!((s.avg - 11.25).abs() < 1e-9);
    }
}
