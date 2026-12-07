//! The interface to the ui VM, including the server browser data.
//!
//! Port of `code/client/cl_ui.c`. The module is a QVM or a native
//! [`q3_ui::UiExport`] (see [`crate::modules`]); the QVM system calls here
//! call the same functions as the native imports
//! ([`crate::modules::UiImports`]). The system call plumbing shared with
//! the cgame is in [`crate::cgame`].

use std::cell::RefCell;

use q3_common::cvar::flags;
use q3_common::error::Q3Result;
use q3_common::net::{NetAdr, NetAdrType};
use q3_shared::state::Pod;
use q3_shared::{ExecWhen, MAX_CONFIGSTRINGS, MAX_INFO_STRING, MAX_NAME_LENGTH, MAX_STRING_CHARS, com_dprintf};
use q3_vm::{SyscallArgs, Vm, traps};

pub use q3_ui::{AS_FAVORITES, AS_GLOBAL, AS_LOCAL, AS_MPLAYER, UiClientState, ui_menu};
pub use q3_ui::{SORT_CLIENTS, SORT_GAME, SORT_HOST, SORT_MAP, SORT_PING, SORT_PUNKBUSTER, UI_API_VERSION, UI_OLD_API_VERSION};

use crate::cgame::{CommonCall, PcCall, VmKind, str_arg};
use crate::modules::UiKind;
use crate::{ClCtx, ClientStatic, ConnState, KEYCATCH_UI, MAX_GLOBAL_SERVERS, MAX_OTHER_SERVERS, ServerInfo};

/// `uiImport_t` (ui_public.h): the ui system call numbers.
pub mod ui_imports {
    pub const UI_ERROR: i32 = 0;
    pub const UI_PRINT: i32 = 1;
    pub const UI_MILLISECONDS: i32 = 2;
    pub const UI_CVAR_SET: i32 = 3;
    pub const UI_CVAR_VARIABLEVALUE: i32 = 4;
    pub const UI_CVAR_VARIABLESTRINGBUFFER: i32 = 5;
    pub const UI_CVAR_SETVALUE: i32 = 6;
    pub const UI_CVAR_RESET: i32 = 7;
    pub const UI_CVAR_CREATE: i32 = 8;
    pub const UI_CVAR_INFOSTRINGBUFFER: i32 = 9;
    pub const UI_ARGC: i32 = 10;
    pub const UI_ARGV: i32 = 11;
    pub const UI_CMD_EXECUTETEXT: i32 = 12;
    pub const UI_FS_FOPENFILE: i32 = 13;
    pub const UI_FS_READ: i32 = 14;
    pub const UI_FS_WRITE: i32 = 15;
    pub const UI_FS_FCLOSEFILE: i32 = 16;
    pub const UI_FS_GETFILELIST: i32 = 17;
    pub const UI_R_REGISTERMODEL: i32 = 18;
    pub const UI_R_REGISTERSKIN: i32 = 19;
    pub const UI_R_REGISTERSHADERNOMIP: i32 = 20;
    pub const UI_R_CLEARSCENE: i32 = 21;
    pub const UI_R_ADDREFENTITYTOSCENE: i32 = 22;
    pub const UI_R_ADDPOLYTOSCENE: i32 = 23;
    pub const UI_R_ADDLIGHTTOSCENE: i32 = 24;
    pub const UI_R_RENDERSCENE: i32 = 25;
    pub const UI_R_SETCOLOR: i32 = 26;
    pub const UI_R_DRAWSTRETCHPIC: i32 = 27;
    pub const UI_UPDATESCREEN: i32 = 28;
    pub const UI_CM_LERPTAG: i32 = 29;
    pub const UI_CM_LOADMODEL: i32 = 30;
    pub const UI_S_REGISTERSOUND: i32 = 31;
    pub const UI_S_STARTLOCALSOUND: i32 = 32;
    pub const UI_KEY_KEYNUMTOSTRINGBUF: i32 = 33;
    pub const UI_KEY_GETBINDINGBUF: i32 = 34;
    pub const UI_KEY_SETBINDING: i32 = 35;
    pub const UI_KEY_ISDOWN: i32 = 36;
    pub const UI_KEY_GETOVERSTRIKEMODE: i32 = 37;
    pub const UI_KEY_SETOVERSTRIKEMODE: i32 = 38;
    pub const UI_KEY_CLEARSTATES: i32 = 39;
    pub const UI_KEY_GETCATCHER: i32 = 40;
    pub const UI_KEY_SETCATCHER: i32 = 41;
    pub const UI_GETCLIPBOARDDATA: i32 = 42;
    pub const UI_GETGLCONFIG: i32 = 43;
    pub const UI_GETCLIENTSTATE: i32 = 44;
    pub const UI_GETCONFIGSTRING: i32 = 45;
    pub const UI_LAN_GETPINGQUEUECOUNT: i32 = 46;
    pub const UI_LAN_CLEARPING: i32 = 47;
    pub const UI_LAN_GETPING: i32 = 48;
    pub const UI_LAN_GETPINGINFO: i32 = 49;
    pub const UI_CVAR_REGISTER: i32 = 50;
    pub const UI_CVAR_UPDATE: i32 = 51;
    pub const UI_MEMORY_REMAINING: i32 = 52;
    pub const UI_GET_CDKEY: i32 = 53;
    pub const UI_SET_CDKEY: i32 = 54;
    pub const UI_R_REGISTERFONT: i32 = 55;
    pub const UI_R_MODELBOUNDS: i32 = 56;
    pub const UI_PC_ADD_GLOBAL_DEFINE: i32 = 57;
    pub const UI_PC_LOAD_SOURCE: i32 = 58;
    pub const UI_PC_FREE_SOURCE: i32 = 59;
    pub const UI_PC_READ_TOKEN: i32 = 60;
    pub const UI_PC_SOURCE_FILE_AND_LINE: i32 = 61;
    pub const UI_S_STOPBACKGROUNDTRACK: i32 = 62;
    pub const UI_S_STARTBACKGROUNDTRACK: i32 = 63;
    pub const UI_REAL_TIME: i32 = 64;
    pub const UI_LAN_GETSERVERCOUNT: i32 = 65;
    pub const UI_LAN_GETSERVERADDRESSSTRING: i32 = 66;
    pub const UI_LAN_GETSERVERINFO: i32 = 67;
    pub const UI_LAN_MARKSERVERVISIBLE: i32 = 68;
    pub const UI_LAN_UPDATEVISIBLEPINGS: i32 = 69;
    pub const UI_LAN_RESETPINGS: i32 = 70;
    pub const UI_LAN_LOADCACHEDSERVERS: i32 = 71;
    pub const UI_LAN_SAVECACHEDSERVERS: i32 = 72;
    pub const UI_LAN_ADDSERVER: i32 = 73;
    pub const UI_LAN_REMOVESERVER: i32 = 74;
    pub const UI_CIN_PLAYCINEMATIC: i32 = 75;
    pub const UI_CIN_STOPCINEMATIC: i32 = 76;
    pub const UI_CIN_RUNCINEMATIC: i32 = 77;
    pub const UI_CIN_DRAWCINEMATIC: i32 = 78;
    pub const UI_CIN_SETEXTENTS: i32 = 79;
    pub const UI_R_REMAP_SHADER: i32 = 80;
    pub const UI_VERIFY_CDKEY: i32 = 81;
    pub const UI_LAN_SERVERSTATUS: i32 = 82;
    pub const UI_LAN_GETSERVERPING: i32 = 83;
    pub const UI_LAN_SERVERISVISIBLE: i32 = 84;
    pub const UI_LAN_COMPARESERVERS: i32 = 85;
    /// 1.32.
    pub const UI_FS_SEEK: i32 = 86;
    pub const UI_SET_PBCLSTATUS: i32 = 87;

    pub const UI_MEMSET: i32 = 100;
    pub const UI_MEMCPY: i32 = 101;
    pub const UI_STRNCPY: i32 = 102;
    pub const UI_SIN: i32 = 103;
    pub const UI_COS: i32 = 104;
    pub const UI_ATAN2: i32 = 105;
    pub const UI_SQRT: i32 = 106;
    pub const UI_FLOOR: i32 = 107;
    pub const UI_CEIL: i32 = 108;
}

/// `uiExport_t` (ui_public.h): the `vmMain` commands of the ui.
pub mod ui_exports {
    /// System reserved.
    pub const UI_GETAPIVERSION: i32 = 0;
    /// `UI_Init( qboolean inGameLoad )`.
    pub const UI_INIT: i32 = 1;
    pub const UI_SHUTDOWN: i32 = 2;
    /// `UI_KeyEvent( int key )`.
    pub const UI_KEY_EVENT: i32 = 3;
    /// `UI_MouseEvent( int dx, int dy )`.
    pub const UI_MOUSE_EVENT: i32 = 4;
    /// `UI_Refresh( int time )`.
    pub const UI_REFRESH: i32 = 5;
    pub const UI_IS_FULLSCREEN: i32 = 6;
    /// `UI_SetActiveMenu( uiMenuCommand_t menu )`.
    pub const UI_SET_ACTIVE_MENU: i32 = 7;
    /// `qboolean UI_ConsoleCommand( int realTime )`.
    pub const UI_CONSOLE_COMMAND: i32 = 8;
    /// `UI_DrawConnectScreen( qboolean overlay )`.
    pub const UI_DRAW_CONNECT_SCREEN: i32 = 9;
    pub const UI_HASUNIQUECDKEY: i32 = 10;
}

/// `uiClientState_t` in the C layout, for the QVM ([`UiClientState`] is
/// the native one).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VmUiClientState {
    /// `connstate_t`.
    pub conn_state: i32,
    pub connect_packet_count: i32,
    pub client_num: i32,
    pub servername: [u8; MAX_STRING_CHARS],
    pub update_info_string: [u8; MAX_STRING_CHARS],
    pub message_string: [u8; MAX_STRING_CHARS],
}

impl Default for VmUiClientState {
    fn default() -> Self {
        // SAFETY: all-zero is a valid VmUiClientState (Pod)
        unsafe { std::mem::zeroed() }
    }
}
// SAFETY: repr(C), three i32 then byte arrays, no padding.
unsafe impl Pod for VmUiClientState {}

impl From<&UiClientState> for VmUiClientState {
    fn from(s: &UiClientState) -> Self {
        let mut vs = VmUiClientState {
            conn_state: s.conn_state as i32,
            connect_packet_count: s.connect_packet_count,
            client_num: s.client_num,
            ..Default::default()
        };
        copy_cstr(&mut vs.servername, &s.servername);
        copy_cstr(&mut vs.update_info_string, &s.update_info_string);
        copy_cstr(&mut vs.message_string, &s.message_string);
        vs
    }
}

/// `Q_strncpyz` into a fixed buffer.
fn copy_cstr(dst: &mut [u8], s: &str) {
    q3_shared::latin1::encode_into(s, dst);
}

thread_local! {
    /// `cl_cdkey`: 16 characters for the base game, 16 for the mod (when
    /// the ui says it uses a unique key), NUL terminated.
    static CL_CDKEY: RefCell<[u8; 34]> = const { RefCell::new(*b"                                \0\0") };
}

/// The current cd key buffer (`cl_cdkey`), as read from / written to the
/// `q3key` file by the client main loop.
pub fn cd_key() -> [u8; 34] {
    CL_CDKEY.with(|k| *k.borrow())
}

/// Replaces the cd key buffer (`cl_cdkey`).
pub fn set_cd_key(key: [u8; 34]) {
    CL_CDKEY.with(|k| *k.borrow_mut() = key);
}

/// The 16 cd key characters at `offset` (0: the base game, 16: the mod).
pub(crate) fn cd_key_part(offset: usize) -> String {
    let key = cd_key();
    q3_shared::latin1::decode_cstr(&key[offset..offset + 16])
}

/// `GetClipboardData`: there is no system clipboard yet
/// (`Sys_GetClipboardData`), so it is always empty.
pub(crate) fn clipboard_data() -> String {
    String::new()
}

/// Size of a `serverInfo_t` in `servercache.dat`.
const SERVER_INFO_SIZE: usize = 152;

/// Writes `s` as a C `serverInfo_t` (with a `netadr_t` in its retail
/// layout: type, ip, ipx, port in network byte order).
fn write_server_info(out: &mut Vec<u8>, s: &ServerInfo) {
    let kind = match s.adr.kind {
        NetAdrType::Bot => 0i32,
        NetAdrType::Bad => 1,
        NetAdrType::Loopback => 2,
        NetAdrType::Broadcast => 3,
        NetAdrType::Ip => 4,
    };
    out.extend_from_slice(&i32::to_le_bytes(kind));
    out.extend_from_slice(&s.adr.ip);
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(&s.adr.port.to_be_bytes());
    for name in [&s.host_name, &s.map_name, &s.game] {
        let mut buf = [0u8; MAX_NAME_LENGTH];
        copy_cstr(&mut buf, name);
        out.extend_from_slice(&buf);
    }
    let ints = [
        s.net_type,
        s.game_type,
        s.clients,
        s.max_clients,
        s.min_ping,
        s.max_ping,
        s.ping,
        s.visible as i32,
        s.punkbuster,
    ];
    for v in ints {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Reads a C `serverInfo_t` (see [`write_server_info`]).
fn read_server_info(b: &[u8]) -> ServerInfo {
    let int = |o: usize| i32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let kind = match int(0) {
        0 => NetAdrType::Bot,
        2 => NetAdrType::Loopback,
        3 => NetAdrType::Broadcast,
        4 => NetAdrType::Ip,
        _ => NetAdrType::Bad,
    };
    let adr = NetAdr { kind, ip: b[4..8].try_into().unwrap(), port: u16::from_be_bytes([b[18], b[19]]) };
    let name = |o: usize| {
        let s = &b[o..o + MAX_NAME_LENGTH];
        q3_shared::latin1::decode(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
    };
    let base = 20 + 3 * MAX_NAME_LENGTH;
    ServerInfo {
        adr,
        host_name: name(20),
        map_name: name(20 + MAX_NAME_LENGTH),
        game: name(20 + 2 * MAX_NAME_LENGTH),
        net_type: int(base),
        game_type: int(base + 4),
        clients: int(base + 8),
        max_clients: int(base + 12),
        min_ping: int(base + 16),
        max_ping: int(base + 20),
        ping: int(base + 24),
        visible: int(base + 28) != 0,
        punkbuster: int(base + 32),
    }
}

/// The C arrays behind a server list: `max` entries, the first `count`
/// in use.
fn list_mut(cls: &mut ClientStatic, source: i32) -> Option<(&mut Vec<ServerInfo>, usize)> {
    match source {
        AS_LOCAL => Some((&mut cls.local_servers, MAX_OTHER_SERVERS)),
        AS_MPLAYER => Some((&mut cls.mplayer_servers, MAX_OTHER_SERVERS)),
        AS_GLOBAL => Some((&mut cls.global_servers, MAX_GLOBAL_SERVERS)),
        AS_FAVORITES => Some((&mut cls.favorite_servers, MAX_OTHER_SERVERS)),
        _ => None,
    }
}

fn list(cls: &ClientStatic, source: i32) -> Option<&Vec<ServerInfo>> {
    match source {
        AS_LOCAL => Some(&cls.local_servers),
        AS_MPLAYER => Some(&cls.mplayer_servers),
        AS_GLOBAL => Some(&cls.global_servers),
        AS_FAVORITES => Some(&cls.favorite_servers),
        _ => None,
    }
}

/// `LAN_GetServerPtr`.
fn server_ptr(cls: &ClientStatic, source: i32, n: i32) -> Option<&ServerInfo> {
    usize::try_from(n).ok().and_then(|n| list(cls, source)?.get(n))
}

impl ClientStatic {
    /// `LAN_ResetPings`.
    pub fn lan_reset_pings(&mut self, source: i32) {
        if let Some((servers, _)) = list_mut(self, source) {
            for s in servers.iter_mut() {
                s.ping = -1;
            }
        }
    }

    /// `LAN_AddServer`: 1 if added, 0 if already there, -1 if the list is
    /// full or the source bad.
    pub fn lan_add_server(&mut self, source: i32, name: &str, address: &str) -> i32 {
        let numglobal = self.numglobalservers.max(0) as usize;
        let Some((servers, max)) = list_mut(self, source) else { return -1 };
        // the global list counts numglobalservers, the others their length
        let count = if source == AS_GLOBAL { numglobal } else { servers.len() };
        if count >= max {
            return -1;
        }
        let adr = NetAdr::parse(address).unwrap_or_default();
        if servers.iter().take(count).any(|s| s.adr.same(&adr)) {
            return 0;
        }
        let entry = ServerInfo {
            adr,
            host_name: q3_shared::strings::truncate(name, MAX_NAME_LENGTH - 1).to_owned(),
            visible: true,
            ..Default::default()
        };
        if servers.len() <= count {
            servers.resize(count + 1, ServerInfo::default());
        }
        servers[count] = entry;
        if source == AS_GLOBAL {
            servers.truncate(count + 1);
            self.numglobalservers = count as i32 + 1;
        }
        1
    }

    /// `LAN_RemoveServer`.
    pub fn lan_remove_server(&mut self, source: i32, addr: &str) {
        let numglobal = self.numglobalservers.max(0) as usize;
        let Some((servers, _)) = list_mut(self, source) else { return };
        let count = if source == AS_GLOBAL { numglobal.min(servers.len()) } else { servers.len() };
        let comp = NetAdr::parse(addr).unwrap_or_default();
        if let Some(i) = servers.iter().take(count).position(|s| s.adr.same(&comp)) {
            servers.remove(i);
            if source == AS_GLOBAL {
                self.numglobalservers -= 1;
            }
        }
    }

    /// `LAN_GetServerCount`.
    pub fn lan_server_count(&self, source: i32) -> i32 {
        match source {
            AS_GLOBAL => self.numglobalservers,
            _ => list(self, source).map_or(0, |l| l.len() as i32),
        }
    }

    /// `LAN_GetServerAddressString`: "" for a bad source or index.
    pub fn lan_server_address_string(&self, source: i32, n: i32) -> String {
        server_ptr(self, source, n).map_or_else(String::new, |s| s.adr.to_string())
    }

    /// `LAN_GetServerInfo`: the server as an info string.
    pub fn lan_server_info(&self, source: i32, n: i32) -> String {
        let Some(server) = server_ptr(self, source, n) else { return String::new() };
        let mut info = String::new();
        let pairs = [
            ("hostname", server.host_name.clone()),
            ("mapname", server.map_name.clone()),
            ("clients", server.clients.to_string()),
            ("sv_maxclients", server.max_clients.to_string()),
            ("ping", server.ping.to_string()),
            ("minping", server.min_ping.to_string()),
            ("maxping", server.max_ping.to_string()),
            ("game", server.game.clone()),
            ("gametype", server.game_type.to_string()),
            ("nettype", server.net_type.to_string()),
            ("addr", server.adr.to_string()),
            ("punkbuster", server.punkbuster.to_string()),
        ];
        for (k, v) in pairs {
            if let Err(e) = q3_shared::info::set_value_for_key(&mut info, k, &v) {
                com_dprintf!("LAN_GetServerInfo: {:?}\n", e);
            }
        }
        info
    }

    /// `LAN_GetServerPing`: -1 for a bad source or index.
    pub fn lan_server_ping(&self, source: i32, n: i32) -> i32 {
        server_ptr(self, source, n).map_or(-1, |s| s.ping)
    }

    /// `LAN_CompareServers`: <0, 0, >0 like `strcmp`, reversed if
    /// `sort_dir` is set.
    pub fn lan_compare_servers(&self, source: i32, sort_key: i32, sort_dir: i32, s1: i32, s2: i32) -> i32 {
        use std::cmp::Ordering;
        let (Some(a), Some(b)) = (server_ptr(self, source, s1), server_ptr(self, source, s2)) else {
            return 0;
        };
        let res = match sort_key {
            SORT_HOST => q3_shared::strings::cmp_nocase(&a.host_name, &b.host_name),
            SORT_MAP => q3_shared::strings::cmp_nocase(&a.map_name, &b.map_name),
            // ioq3 fix: sub sort by max clients
            SORT_CLIENTS if a.clients == b.clients => a.max_clients.cmp(&b.max_clients),
            SORT_CLIENTS => a.clients.cmp(&b.clients),
            SORT_GAME => a.game_type.cmp(&b.game_type),
            SORT_PING => a.ping.cmp(&b.ping),
            _ => Ordering::Equal,
        };
        let res = if sort_dir != 0 { res.reverse() } else { res };
        res as i32
    }

    /// `LAN_MarkServerVisible`: `n == -1` marks the whole list.
    pub fn lan_mark_server_visible(&mut self, source: i32, n: i32, visible: bool) {
        let Some((servers, _)) = list_mut(self, source) else { return };
        if n == -1 {
            for s in servers.iter_mut() {
                s.visible = visible;
            }
        } else if let Some(s) = usize::try_from(n).ok().and_then(|n| servers.get_mut(n)) {
            s.visible = visible;
        }
    }

    /// `LAN_ServerIsVisible`.
    pub fn lan_server_is_visible(&self, source: i32, n: i32) -> bool {
        server_ptr(self, source, n).is_some_and(|s| s.visible)
    }
}

impl ClCtx<'_> {
    /// `LAN_LoadCachedServers`: the global, mplayer and favorite lists from
    /// `servercache.dat` (in the retail binary layout).
    pub fn lan_load_cached_servers(&mut self) -> Q3Result<()> {
        let cls = &mut self.cl.cls;
        cls.numglobalservers = 0;
        cls.global_servers.clear();
        cls.mplayer_servers.clear();
        cls.favorite_servers.clear();
        cls.global_server_addresses.clear();
        let Some((h, len)) = self.com.fs.sv_fopen_read("servercache.dat")? else {
            return Ok(());
        };
        let mut data = vec![0u8; len];
        let n = self.com.fs.read(&mut data, h);
        self.com.fs.fclose(h);
        data.truncate(n?);

        let lists = MAX_GLOBAL_SERVERS + 2 * MAX_OTHER_SERVERS;
        let expected = (lists * SERVER_INFO_SIZE) as i32;
        let int = |o: usize| data.get(o..o + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));
        let (Some(numglobal), Some(nummplayer), Some(numfavorite), Some(size)) = (int(0), int(4), int(8), int(12)) else {
            return Ok(());
        };
        if size != expected || data.len() < 16 + lists * SERVER_INFO_SIZE {
            return Ok(());
        }
        let read_list = |start: usize, count: i32, max: usize| -> Vec<ServerInfo> {
            (0..(count.max(0) as usize).min(max))
                .map(|k| read_server_info(&data[start + k * SERVER_INFO_SIZE..]))
                .collect()
        };
        let global_start = 16;
        let mplayer_start = global_start + MAX_GLOBAL_SERVERS * SERVER_INFO_SIZE;
        let favorite_start = mplayer_start + MAX_OTHER_SERVERS * SERVER_INFO_SIZE;
        let cls = &mut self.cl.cls;
        cls.global_servers = read_list(global_start, numglobal, MAX_GLOBAL_SERVERS);
        cls.numglobalservers = cls.global_servers.len() as i32;
        cls.mplayer_servers = read_list(mplayer_start, nummplayer, MAX_OTHER_SERVERS);
        cls.favorite_servers = read_list(favorite_start, numfavorite, MAX_OTHER_SERVERS);
        Ok(())
    }

    /// `LAN_SaveServersToCache`.
    pub fn lan_save_servers_to_cache(&mut self) -> Q3Result<()> {
        let cls = &self.cl.cls;
        let numglobal = cls.numglobalservers.clamp(0, cls.global_servers.len() as i32);
        let mut out = Vec::new();
        out.extend_from_slice(&numglobal.to_le_bytes());
        out.extend_from_slice(&(cls.mplayer_servers.len() as i32).to_le_bytes());
        out.extend_from_slice(&(cls.favorite_servers.len() as i32).to_le_bytes());
        let size = ((MAX_GLOBAL_SERVERS + 2 * MAX_OTHER_SERVERS) * SERVER_INFO_SIZE) as i32;
        out.extend_from_slice(&size.to_le_bytes());
        for (servers, max) in [
            (&cls.global_servers, MAX_GLOBAL_SERVERS),
            (&cls.mplayer_servers, MAX_OTHER_SERVERS),
            (&cls.favorite_servers, MAX_OTHER_SERVERS),
        ] {
            let empty = ServerInfo::default();
            for k in 0..max {
                write_server_info(&mut out, servers.get(k).unwrap_or(&empty));
            }
        }
        let Some(h) = self.com.fs.sv_fopen_write("servercache.dat")? else {
            return Ok(());
        };
        let r = self.com.fs.write(&out, h);
        self.com.fs.fclose(h);
        r.map(|_| ())
    }

    /// `GetClientState`.
    pub(crate) fn ui_client_state(&self) -> UiClientState {
        UiClientState {
            conn_state: self.cl.cls.state,
            connect_packet_count: self.cl.clc.connect_packet_count,
            client_num: self.cl.cl.snap.ps.client_num,
            servername: self.cl.cls.servername.clone(),
            update_info_string: self.cl.cls.update_info_string.clone(),
            message_string: self.cl.clc.server_message.clone(),
        }
    }

    /// `GetConfigString`: `None` for a bad index or an empty configstring.
    pub(crate) fn ui_config_string(&self, index: i32) -> Option<String> {
        let index = usize::try_from(index).ok().filter(|&i| i < MAX_CONFIGSTRINGS)?;
        let s = self.cl.cl.game_state.get(index);
        (!s.is_empty()).then(|| s.to_owned())
    }

    /// `Cbuf_ExecuteText` for the ui.
    ///
    /// The browser reads the ping queue in the same UI call that starts
    /// the ping. Other immediate commands remain deferred because they
    /// can unload the module while it is executing.
    pub(crate) fn ui_cmd_execute_text(&mut self, when: ExecWhen, text: &str) {
        let line = text.trim();
        if when == ExecWhen::Now && !line.contains([';', '\r', '\n']) {
            let args = q3_common::cmd::CmdArgs::tokenize(line);
            if args.argv(0).eq_ignore_ascii_case("ping") {
                let saved = std::mem::replace(&mut self.com.args, args);
                self.ping_cmd();
                self.com.args = saved;
                return;
            }
        }
        match when {
            ExecWhen::Now | ExecWhen::Insert => self.com.cbuf.insert_text(text),
            ExecWhen::Append => self.com.cbuf.add_text(text),
        }
    }

    /// The offset of the cd key half in use: 16 (the mod's own) if a mod
    /// is running and `has_unique_key` (`UI_usesUniqueCDKey`, which
    /// re-enters the running ui) says it has its own key, else 0.
    pub(crate) fn cd_key_offset_with(&mut self, has_unique_key: impl FnOnce(&mut Self) -> Q3Result<bool>) -> Q3Result<usize> {
        // ioq3: fs_game read with Cvar_VariableString
        if self.com.cvars.variable_string("fs_game").is_empty() {
            return Ok(0);
        }
        Ok(if has_unique_key(self)? { 16 } else { 0 })
    }

    /// `CLUI_SetCDKey`: replaces the 16 key characters at `offset`.
    pub(crate) fn set_cd_key_part(&mut self, offset: usize, new: &[u8]) {
        let mut key = cd_key();
        key[offset..offset + 16].copy_from_slice(&new[..16]);
        if offset == 16 {
            key[32] = 0;
        }
        set_cd_key(key);
        // set the flag so the file will be written at the next opportunity
        self.com.cvars.modified_flags |= flags::ARCHIVE;
    }

    /// The cd key offset for a QVM ui, re-entering it directly.
    fn cd_key_offset(&mut self, uivm: &mut Vm) -> Q3Result<usize> {
        self.cd_key_offset_with(|ctx| {
            let mut handler = UiReentry { ctx };
            Ok(uivm.call(&mut handler, &[ui_exports::UI_HASUNIQUECDKEY])? == 1)
        })
    }

    /// `CL_UISystemCalls`: the ui module is making a system call.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn ui_syscall(&mut self, vm: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
        use ui_imports::*;
        let i = |n: usize| a.int(n);
        let common = match a.num() {
            UI_ERROR => Some(CommonCall::Error),
            UI_PRINT => Some(CommonCall::Print),
            UI_MILLISECONDS => Some(CommonCall::Milliseconds),
            UI_CVAR_REGISTER => Some(CommonCall::CvarRegister),
            UI_CVAR_UPDATE => Some(CommonCall::CvarUpdate),
            UI_CVAR_SET => Some(CommonCall::CvarSet),
            UI_CVAR_VARIABLESTRINGBUFFER => Some(CommonCall::CvarStringBuffer),
            UI_ARGC => Some(CommonCall::Argc),
            UI_ARGV => Some(CommonCall::Argv),
            UI_FS_FOPENFILE => Some(CommonCall::FsFOpenFile),
            UI_FS_READ => Some(CommonCall::FsRead),
            UI_FS_WRITE => Some(CommonCall::FsWrite),
            UI_FS_FCLOSEFILE => Some(CommonCall::FsFCloseFile),
            UI_FS_SEEK => Some(CommonCall::FsSeek),
            UI_R_REGISTERMODEL => Some(CommonCall::RRegisterModel),
            UI_R_REGISTERSKIN => Some(CommonCall::RRegisterSkin),
            UI_R_REGISTERSHADERNOMIP => Some(CommonCall::RRegisterShaderNoMip),
            UI_R_REGISTERFONT => Some(CommonCall::RRegisterFont),
            UI_R_CLEARSCENE => Some(CommonCall::RClearScene),
            UI_R_ADDREFENTITYTOSCENE => Some(CommonCall::RAddRefEntityToScene),
            UI_R_ADDPOLYTOSCENE => Some(CommonCall::RAddPolyToScene),
            UI_R_ADDLIGHTTOSCENE => Some(CommonCall::RAddLightToScene),
            UI_R_RENDERSCENE => Some(CommonCall::RRenderScene),
            UI_R_SETCOLOR => Some(CommonCall::RSetColor),
            UI_R_DRAWSTRETCHPIC => Some(CommonCall::RDrawStretchPic),
            UI_R_MODELBOUNDS => Some(CommonCall::RModelBounds),
            UI_R_REMAP_SHADER => Some(CommonCall::RRemapShader),
            UI_UPDATESCREEN => Some(CommonCall::UpdateScreen(VmKind::Ui)),
            UI_S_REGISTERSOUND => Some(CommonCall::SRegisterSound),
            UI_S_STARTLOCALSOUND => Some(CommonCall::SStartLocalSound),
            UI_S_STARTBACKGROUNDTRACK => Some(CommonCall::SStartBackgroundTrack),
            UI_S_STOPBACKGROUNDTRACK => Some(CommonCall::SStopBackgroundTrack),
            UI_KEY_ISDOWN => Some(CommonCall::KeyIsDown),
            UI_KEY_GETCATCHER => Some(CommonCall::KeyGetCatcher),
            UI_KEY_SETCATCHER => Some(CommonCall::KeySetCatcher),
            UI_GETGLCONFIG => Some(CommonCall::GetGlconfig),
            UI_MEMORY_REMAINING => Some(CommonCall::MemoryRemaining),
            UI_REAL_TIME => Some(CommonCall::RealTime),
            UI_CIN_PLAYCINEMATIC => {
                com_dprintf!("UI_CIN_PlayCinematic\n");
                Some(CommonCall::CinPlayCinematic)
            }
            UI_CIN_STOPCINEMATIC => Some(CommonCall::CinStopCinematic),
            UI_CIN_RUNCINEMATIC => Some(CommonCall::CinRunCinematic),
            UI_CIN_DRAWCINEMATIC => Some(CommonCall::CinDrawCinematic),
            UI_CIN_SETEXTENTS => Some(CommonCall::CinSetExtents),
            UI_MEMSET => Some(CommonCall::Memset),
            UI_MEMCPY => Some(CommonCall::Memcpy),
            UI_STRNCPY => Some(CommonCall::Strncpy),
            UI_SIN => Some(CommonCall::Sin),
            UI_COS => Some(CommonCall::Cos),
            UI_ATAN2 => Some(CommonCall::Atan2),
            UI_SQRT => Some(CommonCall::Sqrt),
            UI_FLOOR => Some(CommonCall::Floor),
            UI_CEIL => Some(CommonCall::Ceil),
            _ => None,
        };
        if let Some(call) = common {
            return self.common_vm_syscall(vm, call, a);
        }
        let pc = match a.num() {
            UI_PC_ADD_GLOBAL_DEFINE => Some(PcCall::AddGlobalDefine),
            UI_PC_LOAD_SOURCE => Some(PcCall::LoadSource),
            UI_PC_FREE_SOURCE => Some(PcCall::FreeSource),
            UI_PC_READ_TOKEN => Some(PcCall::ReadToken),
            UI_PC_SOURCE_FILE_AND_LINE => Some(PcCall::SourceFileAndLine),
            _ => None,
        };
        if let Some(pc) = pc {
            return self.pc_syscall(vm, pc, a);
        }

        Ok(match a.num() {
            UI_CVAR_VARIABLEVALUE => {
                let name = str_arg(vm, i(1))?;
                traps::float_as_int(self.com.cvars.variable_value(&name))
            }
            UI_CVAR_SETVALUE => {
                let name = str_arg(vm, i(1))?;
                self.com.cvars.set_value(&name, a.float(2));
                0
            }
            UI_CVAR_RESET => {
                let name = str_arg(vm, i(1))?;
                self.com.cvars.reset(&name);
                0
            }
            UI_CVAR_CREATE => {
                let (name, value) = (str_arg(vm, i(1))?, str_arg(vm, i(2))?);
                self.com.cvars.get(&name, &value, i(3) as u32);
                0
            }
            UI_CVAR_INFOSTRINGBUFFER => {
                // Cvar_InfoStringBuffer
                let s = self.com.cvars.info_string(i(1) as u32);
                vm.write_cstr(i(2), &s, i(3).max(0) as usize)?;
                0
            }
            UI_CMD_EXECUTETEXT => {
                let text = str_arg(vm, i(2))?;
                let Some(when) = ExecWhen::from_i32(i(1)) else {
                    q3_common::drop_error!("Cbuf_ExecuteText: bad exec_when");
                };
                self.ui_cmd_execute_text(when, &text);
                0
            }
            UI_FS_GETFILELIST => {
                let (path, ext) = (str_arg(vm, i(1))?, str_arg(vm, i(2))?);
                let (count, bytes) = self.com.fs.get_file_list(&path, &ext, i(4).max(0) as usize);
                vm.write_bytes(i(3), &bytes)?;
                count as i32
            }
            UI_CM_LERPTAG => {
                // the ui gets no return value
                self.common_vm_syscall(vm, CommonCall::RLerpTag, a)?;
                0
            }
            UI_KEY_KEYNUMTOSTRINGBUF => {
                let s = crate::keys::keynum_to_string(i(1));
                vm.write_cstr(i(2), &s, i(3).max(0) as usize)?;
                0
            }
            UI_KEY_GETBINDINGBUF => {
                let s = self.cl.keys.get_binding(i(1)).to_owned();
                vm.write_cstr(i(2), &s, i(3).max(0) as usize)?;
                0
            }
            UI_KEY_SETBINDING => {
                let binding = str_arg(vm, i(2))?;
                self.cl.keys.set_binding(i(1), &binding);
                0
            }
            UI_KEY_GETOVERSTRIKEMODE => self.cl.keys.overstrike_mode() as i32,
            UI_KEY_SETOVERSTRIKEMODE => {
                self.cl.keys.set_overstrike_mode(i(1) != 0);
                0
            }
            UI_KEY_CLEARSTATES => {
                // the key up events may go back into the ui
                self.with_vm_parked(VmKind::Ui, vm, |ctx| ctx.key_clear_states())?;
                0
            }
            UI_GETCLIPBOARDDATA => {
                vm.write_cstr(i(1), &clipboard_data(), i(2).max(0) as usize)?;
                0
            }
            UI_GETCLIENTSTATE => {
                let state = VmUiClientState::from(&self.ui_client_state());
                vm.write_pod(i(1), &state)?;
                0
            }
            UI_GETCONFIGSTRING => {
                let (index, buf, size) = (i(1), i(2), i(3));
                if index < 0 || index as usize >= MAX_CONFIGSTRINGS {
                    return Ok(0);
                }
                match self.ui_config_string(index) {
                    Some(s) => {
                        vm.write_cstr(buf, &s, size.max(0) as usize)?;
                        1
                    }
                    None => {
                        if size > 0 {
                            vm.write_cstr(buf, "", 1)?;
                        }
                        0
                    }
                }
            }
            UI_LAN_LOADCACHEDSERVERS => {
                self.lan_load_cached_servers()?;
                0
            }
            UI_LAN_SAVECACHEDSERVERS => {
                self.lan_save_servers_to_cache()?;
                0
            }
            UI_LAN_ADDSERVER => {
                let (name, address) = (str_arg(vm, i(2))?, str_arg(vm, i(3))?);
                self.cl.cls.lan_add_server(i(1), &name, &address)
            }
            UI_LAN_REMOVESERVER => {
                let addr = str_arg(vm, i(2))?;
                self.cl.cls.lan_remove_server(i(1), &addr);
                0
            }
            UI_LAN_GETPINGQUEUECOUNT => self.get_ping_queue_count(),
            UI_LAN_CLEARPING => {
                self.clear_ping(i(1).max(0) as usize);
                0
            }
            UI_LAN_GETPING => {
                let (adr, time) = self.get_ping(i(1).max(0) as usize);
                vm.write_cstr(i(2), &adr, i(3).max(0) as usize)?;
                vm.write_i32(i(4), time)?;
                0
            }
            UI_LAN_GETPINGINFO => {
                let info = self.get_ping_info(i(1).max(0) as usize);
                vm.write_cstr(i(2), &info, i(3).max(0) as usize)?;
                0
            }
            UI_LAN_GETSERVERCOUNT => self.cl.cls.lan_server_count(i(1)),
            UI_LAN_GETSERVERADDRESSSTRING => {
                let s = self.cl.cls.lan_server_address_string(i(1), i(2));
                vm.write_cstr(i(3), &s, i(4).max(0) as usize)?;
                0
            }
            UI_LAN_GETSERVERINFO => {
                if i(3) != 0 {
                    let s = self.cl.cls.lan_server_info(i(1), i(2));
                    let s = q3_shared::strings::truncate(&s, MAX_INFO_STRING - 1).to_owned();
                    vm.write_cstr(i(3), &s, i(4).max(0) as usize)?;
                }
                0
            }
            UI_LAN_GETSERVERPING => self.cl.cls.lan_server_ping(i(1), i(2)),
            UI_LAN_MARKSERVERVISIBLE => {
                self.cl.cls.lan_mark_server_visible(i(1), i(2), i(3) != 0);
                0
            }
            UI_LAN_SERVERISVISIBLE => self.cl.cls.lan_server_is_visible(i(1), i(2)) as i32,
            UI_LAN_UPDATEVISIBLEPINGS => self.update_visible_pings(i(1))? as i32,
            UI_LAN_RESETPINGS => {
                self.cl.cls.lan_reset_pings(i(1));
                0
            }
            UI_LAN_SERVERSTATUS => {
                // LAN_GetServerStatus; NULL pointers are allowed
                let address = if i(1) == 0 { None } else { Some(str_arg(vm, i(1))?) };
                let max_len = i(3).max(0) as usize;
                let (status, text) = self.server_status(address.as_deref(), max_len)?;
                if i(2) != 0 && max_len > 0 {
                    vm.write_cstr(i(2), &text, max_len)?;
                }
                status
            }
            UI_LAN_COMPARESERVERS => self.cl.cls.lan_compare_servers(i(1), i(2), i(3), i(4), i(5)),
            UI_GET_CDKEY => {
                // CLUI_GetCDKey
                let offset = self.cd_key_offset(vm)?;
                let mut buf = [0u8; 17];
                buf[..16].copy_from_slice(&cd_key()[offset..offset + 16]);
                let size = (i(2).max(0) as usize).min(buf.len());
                vm.write_bytes(i(1), &buf[..size])?;
                0
            }
            UI_SET_CDKEY => {
                // CLUI_SetCDKey
                let offset = self.cd_key_offset(vm)?;
                let new = vm.slice(i(1), 16)?.to_vec();
                self.set_cd_key_part(offset, &new);
                0
            }
            UI_SET_PBCLSTATUS => 0,
            UI_VERIFY_CDKEY => {
                let key = str_arg(vm, i(1))?;
                let checksum = if i(2) == 0 { None } else { Some(str_arg(vm, i(2))?) };
                ClCtx::cd_key_validate(&key, checksum.as_deref()) as i32
            }
            n => q3_common::drop_error!("Bad UI system trap: {n}"),
        })
    }

    /// `CL_ShutdownUI`.
    pub fn shutdown_ui(&mut self) -> Q3Result<()> {
        // ioq3: through Key_SetCatcher
        let catcher = self.key_get_catcher() & !KEYCATCH_UI;
        self.key_set_catcher(catcher);
        self.cl.cls.ui_started = false;
        if self.cl.uivm.is_none() {
            return Ok(());
        }
        let r = self.call_ui(&[ui_exports::UI_SHUTDOWN]);
        self.cl.uivm = None;
        r.map(|_| ())
    }

    /// `CL_InitUI`: loads the ui (native or `vm/ui.qvm`, see
    /// [`crate::modules`]) and calls `UI_INIT`.
    pub fn init_ui(&mut self) -> Q3Result<()> {
        // load the module; ioq3 forces a QVM on a pure server, but a native
        // module is part of the engine, not a file a client could replace
        let Some(module) = self.create_module::<UiKind>()? else {
            q3_common::fatal_error!("VM_Create on UI failed");
        };
        self.cl.uivm = Some(module);

        // sanity check
        let v = self.call_ui(&[ui_exports::UI_GETAPIVERSION])?;
        if v != UI_API_VERSION && v != UI_OLD_API_VERSION {
            // ioq3 fix: free the VM now, so UI_SHUTDOWN doesn't get called
            // later
            self.cl.uivm = None;
            self.cl.cls.ui_started = false;
            q3_common::drop_error!("User Interface is version {v}, expected {UI_API_VERSION}");
        }
        // init for this gamestate
        let state = self.cl.cls.state;
        let in_game_load = state >= ConnState::Authorizing && state < ConnState::Active;
        self.call_ui(&[ui_exports::UI_INIT, in_game_load as i32])?;
        Ok(())
    }

    /// `UI_usesUniqueCDKey`: whether the ui (a mod) has its own cd key.
    pub fn ui_uses_unique_cd_key(&mut self) -> Q3Result<bool> {
        if self.cl.uivm.is_none() {
            return Ok(false);
        }
        Ok(self.call_ui(&[ui_exports::UI_HASUNIQUECDKEY])? == 1)
    }

    /// `UI_GameCommand`: lets the ui claim the current console command.
    pub fn ui_command(&mut self) -> Q3Result<bool> {
        if self.cl.uivm.is_none() {
            return Ok(false);
        }
        let realtime = self.cl.cls.realtime;
        Ok(self.call_ui(&[ui_exports::UI_CONSOLE_COMMAND, realtime])? != 0)
    }

    /// `VM_Call( uivm, ... )`; 0 when the ui isn't loaded.
    pub fn call_ui(&mut self, args: &[i32]) -> Q3Result<i32> {
        self.call_vm(VmKind::Ui, args)
    }
}

/// System calls of a ui call made from inside a ui system call.
struct UiReentry<'a, 'b> {
    ctx: &'a mut ClCtx<'b>,
}

impl q3_vm::SystemCalls for UiReentry<'_, '_> {
    fn syscall(&mut self, vm: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
        self.ctx.ui_syscall(vm, a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_sizes() {
        assert_eq!(size_of::<VmUiClientState>(), 12 + 3 * 1024);
        let mut out = Vec::new();
        write_server_info(&mut out, &ServerInfo::default());
        assert_eq!(out.len(), SERVER_INFO_SIZE);
    }

    #[test]
    fn server_info_round_trip() {
        let s = ServerInfo {
            adr: NetAdr::ip([10, 1, 2, 3], 27961),
            host_name: "host".into(),
            map_name: "q3dm17".into(),
            game: "baseq3".into(),
            net_type: 1,
            game_type: 3,
            clients: 4,
            max_clients: 16,
            min_ping: 5,
            max_ping: 400,
            ping: 50,
            visible: true,
            punkbuster: 0,
        };
        let mut out = Vec::new();
        write_server_info(&mut out, &s);
        assert_eq!(read_server_info(&out), s);
    }

    #[test]
    fn lan_lists() {
        let mut cls = ClientStatic::default();
        assert_eq!(cls.lan_add_server(AS_GLOBAL, "a", "1.2.3.4:27960"), 1);
        assert_eq!(cls.lan_add_server(AS_GLOBAL, "a again", "1.2.3.4:27960"), 0);
        assert_eq!(cls.lan_add_server(AS_GLOBAL, "b", "1.2.3.5:27960"), 1);
        assert_eq!(cls.lan_add_server(7, "x", "1.2.3.5"), -1);
        assert_eq!(cls.lan_server_count(AS_GLOBAL), 2);
        assert_eq!(cls.lan_server_address_string(AS_GLOBAL, 1), "1.2.3.5:27960");
        assert_eq!(cls.lan_server_address_string(AS_GLOBAL, 9), "");
        cls.global_servers[0].ping = 30;
        cls.global_servers[1].ping = 20;
        assert_eq!(cls.lan_compare_servers(AS_GLOBAL, SORT_PING, 0, 0, 1), 1);
        assert_eq!(cls.lan_compare_servers(AS_GLOBAL, SORT_PING, 1, 0, 1), -1);
        assert_eq!(cls.lan_compare_servers(AS_GLOBAL, SORT_HOST, 0, 0, 1), -1);
        let info = cls.lan_server_info(AS_GLOBAL, 0);
        assert_eq!(q3_shared::info::value_for_key(&info, "hostname"), "a");
        assert_eq!(q3_shared::info::value_for_key(&info, "addr"), "1.2.3.4:27960");
        cls.lan_mark_server_visible(AS_GLOBAL, -1, false);
        assert!(!cls.lan_server_is_visible(AS_GLOBAL, 0));
        cls.lan_reset_pings(AS_GLOBAL);
        assert_eq!(cls.lan_server_ping(AS_GLOBAL, 1), -1);
        cls.lan_remove_server(AS_GLOBAL, "1.2.3.4:27960");
        assert_eq!(cls.lan_server_count(AS_GLOBAL), 1);
        assert_eq!(cls.lan_server_address_string(AS_GLOBAL, 0), "1.2.3.5:27960");
        assert_eq!(cls.lan_add_server(AS_FAVORITES, "f", "1.2.3.6:27960"), 1);
        assert_eq!(cls.lan_server_count(AS_FAVORITES), 1);
    }
}

/// Tests with the retail game data; they skip silently without it.
#[cfg(test)]
pub(crate) mod retail_tests {
    use q3_common::common::Common;
    use q3_common::cvar::Cvars;
    use q3_common::fs::{FileSystem, FsConfig};

    use super::*;
    use crate::Client;

    /// A `Common` with the pk3 file system over the retail data, or `None`.
    pub(crate) fn retail_common() -> Option<Common> {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
        if !base.join("baseq3/pak0.pk3").is_file() {
            return None;
        }
        let home = std::env::temp_dir().join("q3-client-vm-tests");
        std::fs::create_dir_all(&home).ok()?;
        let mut cvars = Cvars::new();
        let cfg = FsConfig {
            base_path: base.to_string_lossy().into_owned(),
            home_path: home.to_string_lossy().into_owned(),
        };
        let fs = FileSystem::new(&mut cvars, &cfg).ok()?;
        Some(Common::new(cvars, fs))
    }

    pub(crate) fn test_client() -> Client {
        Client {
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
        }
    }

    #[test]
    fn immediate_ui_ping_is_visible_before_the_next_frame() {
        let Some(mut com) = retail_common() else { return };
        let mut cl = test_client();
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        ctx.com.tokenize("original command");
        ctx.ui_cmd_execute_text(ExecWhen::Now, "ping 127.0.0.1:27960\n");
        assert_eq!(ctx.get_ping_queue_count(), 1);
        assert_eq!(ctx.com.args.argv(0), "original");
        assert!(ctx.com.cbuf.next_line().is_none());
    }

    #[test]
    fn ui_qvm_init() {
        let Some(mut com) = retail_common() else { return };
        let mut cl = test_client();
        cl.cls.glconfig = cl.re.begin_registration(&mut com).unwrap();
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };

        let image = ctx.com.fs.read_file("vm/ui.qvm").expect("vm/ui.qvm");
        ctx.cl.uivm = Some(crate::modules::Module::Qvm(Vm::load("ui", &image).unwrap()));
        // the baseq3 ui (q3_ui) reports the old API version 4, which
        // CL_InitUI accepts; the missionpack ui reports UI_API_VERSION
        assert_eq!(ctx.call_ui(&[ui_exports::UI_GETAPIVERSION]).unwrap(), UI_OLD_API_VERSION);
        ctx.cl.uivm = None;

        ctx.init_ui().unwrap();
        assert!(ctx.cl.uivm.is_some());
        // UI_Init registered its cvars
        assert!(ctx.com.cvars.find("ui_ffa_fraglimit").is_some() || ctx.com.cvars.find("ui_browserMaster").is_some());

        // an unknown command isn't claimed
        ctx.com.tokenize("no_such_ui_command");
        assert!(!ctx.ui_command().unwrap());
        // q3_ui answers qtrue (mods are expected to answer qfalse)
        assert!(ctx.ui_uses_unique_cd_key().unwrap());

        ctx.shutdown_ui().unwrap();
        assert!(ctx.cl.uivm.is_none());
        assert!(!ctx.ui_command().unwrap());
    }
}
