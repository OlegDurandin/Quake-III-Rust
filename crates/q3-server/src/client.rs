//! Server code for dealing with clients: connection handshake, dropping,
//! gamestate, downloads and the parsing of client packets.
//!
//! Port of `code/server/sv_client.c`, with the ioquake3 bug and security
//! fixes that keep protocol 68 (retail 1.32) compatibility. ioq3-only
//! features (VoIP, IPv6, the legacy protocol switch, HTTP downloads,
//! bans) are not ported.

use q3_common::error::Q3Result;
use q3_common::fs::{FileSystem, filename_eq};
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::{NetAdr, NetAdrType, NetSrc};
use q3_common::netchan::Netchan;
use q3_shared::game::exports;
use q3_shared::state::{EntityState, UserCmd};
use q3_shared::strings::{S_COLOR_WHITE, atoi, eq_nocase};
use q3_shared::{
    MAX_CONFIGSTRINGS, MAX_CVAR_VALUE_STRING, MAX_GENTITIES, MAX_INFO_STRING, MAX_NAME_LENGTH, MAX_QPATH,
    MAX_STRING_CHARS, com_dprintf, com_printf, info,
};

use crate::init::truncate;
use crate::{
    Challenge, Client, ClientState, Ctx, MAX_DOWNLOAD_BLKSIZE, MAX_DOWNLOAD_WINDOW,
    MAX_PACKET_USERCMDS, MAX_RELIABLE_COMMANDS, PACKET_MASK, Server, ServerState, clc, svc,
};

/// The id authorize server (`AUTHORIZE_SERVER_NAME`).
const AUTHORIZE_SERVER_NAME: &str = "authorize.quake3arena.com";
/// `PORT_AUTHORIZE`.
const PORT_AUTHORIZE: u16 = 27952;
/// How long a client may wait for the authorize server before it is let
/// in anyway (`AUTHORIZE_TIMEOUT`).
const AUTHORIZE_TIMEOUT: i32 = 5000;
/// `GT_SINGLE_PLAYER`.
const GT_SINGLE_PLAYER: f32 = 2.0;
/// `SV_Heartbeat_f`: forces a heartbeat on the next frame.
const HEARTBEAT_NOW: i32 = -9999999;

/// A pseudo-random 15-bit value standing in for C `rand()` (only used for
/// challenge numbers, which must merely be hard to guess).
fn rand15() -> i32 {
    use std::cell::Cell;
    thread_local!(static STATE: Cell<u32> = const { Cell::new(0) });
    STATE.with(|s| {
        let mut x = s.get();
        if x == 0 {
            x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() ^ d.as_secs() as u32)
                .unwrap_or(0x1234_5678)
                | 1;
        }
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        s.set(x);
        ((x >> 8) & 0x7fff) as i32
    })
}

/// A fresh challenge number.
fn new_challenge(time: i32) -> i32 {
    ((rand15() << 16) ^ rand15()) ^ time
}

/// `Com_HashKey`, used to key the usercmd delta compression with the last
/// acknowledged server command.
///
/// ioq3 fix (`MSG_HashKey`): `%` and bytes above 127 hash as `.`, because
/// that is how the client's `MSG_ReadString` stored the command; otherwise
/// a command with such characters desynchronises the key.
pub(crate) fn hash_key(s: &str, maxlen: usize) -> i32 {
    let bytes = q3_shared::latin1::encode(s);
    let mut hash: i32 = 0;
    for (i, &b) in bytes.iter().take(maxlen).enumerate() {
        if b == 0 {
            break;
        }
        let c = if b & 0x80 != 0 || b == b'%' { b'.' } else { b };
        hash = hash.wrapping_add((c as i32).wrapping_mul(119 + i as i32));
    }
    hash ^ (hash >> 10) ^ (hash >> 20)
}

/// The `rate` a client gets from its userinfo (part of
/// `SV_UserinfoChanged`): LAN clients are not limited when `lan_unlimited`,
/// otherwise the value is clamped to 1000..=90000, defaulting to 3000.
pub(crate) fn userinfo_rate(userinfo: &str, lan_unlimited: bool) -> i32 {
    if lan_unlimited {
        return 99999;
    }
    let val = info::value_for_key(userinfo, "rate");
    if val.is_empty() { 3000 } else { atoi(val).clamp(1000, 90000) }
}

/// The snapshot interval from the userinfo `snaps` (1..=30 per second,
/// default 20).
pub(crate) fn userinfo_snapshot_msec(userinfo: &str) -> i32 {
    let val = info::value_for_key(userinfo, "snaps");
    if val.is_empty() { 50 } else { 1000 / atoi(val).clamp(1, 30) }
}

/// Whether a requested download may be served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DownloadCheck {
    Allowed,
    /// Not a pk3 the server references.
    Unreferenced,
    /// One of id's paks (`missionpack` = Team Arena).
    IdPak { missionpack: bool },
}

/// ioq3 fix: only pk3 files in the server's referenced pak list (`gamedir/
/// name` without extension, as `FS_ReferencedPakNames` gives them) may be
/// downloaded; 1.32 served any file below the home or base path, including
/// `../` paths.
pub(crate) fn check_download(name: &str, referenced_paks: &str) -> DownloadCheck {
    if name.contains("..") || name.contains("::") {
        return DownloadCheck::Unreferenced;
    }
    let Some((base, ext)) = name.rsplit_once('.') else {
        return DownloadCheck::Unreferenced;
    };
    if !eq_nocase(ext, "pk3") {
        return DownloadCheck::Unreferenced;
    }
    if !referenced_paks.split_whitespace().any(|p| filename_eq(p, base)) {
        return DownloadCheck::Unreferenced;
    }
    let missionpack = FileSystem::is_id_pak(base, "missionpack");
    if missionpack || FileSystem::is_id_pak(base, "baseq3") {
        return DownloadCheck::IdPak { missionpack };
    }
    DownloadCheck::Allowed
}

/// The checksum test of `SV_VerifyPaks_f`. `args` is the tokenized
/// `cp <serverId> <cgame> <ui> @ <ref>... <encoded count>` command;
/// `cgame`/`ui` are the pure checksums of the paks the server would load
/// them from (`None` if not in a pak); `server_paks` the pure checksums of
/// all loaded paks.
pub(crate) fn pure_checksums_valid(
    args: &[String],
    cgame: Option<i32>,
    ui: Option<i32>,
    server_paks: &[i32],
    checksum_feed: i32,
) -> bool {
    let (Some(cgame), Some(ui)) = (cgame, ui) else { return false };
    let argv = |i: usize| args.get(i).map_or("", String::as_str);
    // at least "cp serverId cgame ui @ count" (the retail check counts
    // from Cmd_Argc, which includes the command name)
    if args.len() < 6 {
        return false;
    }
    let mut cur = 2;
    // the first two must be the cgame and ui checksums
    for expected in [cgame, ui] {
        let a = argv(cur);
        cur += 1;
        if a.starts_with('@') || atoi(a) != expected {
            return false;
        }
    }
    // then the delimiter
    if !argv(cur).starts_with('@') {
        return false;
    }
    cur += 1;
    let sums: Vec<i32> = args[cur..].iter().map(|a| atoi(a)).collect();
    // the last value encodes the number of checksums
    let Some((&encoded, client)) = sums.split_last() else { return false };

    // no checksum may appear twice, so a client cannot repeat one it knows
    for (i, a) in client.iter().enumerate() {
        if client.iter().enumerate().any(|(j, b)| i != j && a == b) {
            return false;
        }
    }
    // every checksum must be of a pak the server has loaded
    let server_paks = &server_paks[..server_paks.len().min(1024)];
    if !client.iter().all(|c| server_paks.contains(c)) {
        return false;
    }
    // and the count must check out
    let mut check = checksum_feed;
    for c in client {
        check ^= c;
    }
    check ^= client.len() as i32;
    check == encoded
}

/// `FS_FileIsInPAK`: the pure checksum of the pak `filename` would be loaded
/// from, `None` if it is not in a pak (a directory hit comes first, or the
/// file does not exist).
///
/// The file system does not expose its pak directories, so each pk3 on the
/// search path is reopened here; this only runs once per `cp` command.
fn file_is_in_pak(fs: &FileSystem, filename: &str) -> Option<i32> {
    use q3_common::fs::SearchPath;
    let filename = filename.strip_prefix(['/', '\\']).unwrap_or(filename);
    if filename.contains("..") || filename.contains("::") {
        return None;
    }
    for sp in fs.search_paths() {
        match sp {
            SearchPath::Pack(p) => {
                let Ok(zip) = q3_common::fs::pk3::ZipArchive::open(&p.filename) else { continue };
                if zip.find(filename).is_some() {
                    return Some(p.pure_checksum);
                }
            }
            SearchPath::Dir(d) => {
                if fs.build_os_path(&d.path, &d.gamedir, filename).is_file() {
                    return None;
                }
            }
        }
    }
    None
}

/// Rebuilds the current command with each argument passed through
/// ioq3's `Cmd_Args_Sanitize`: arguments are cut to a cvar value's length
/// and newlines, carriage returns and semicolons become spaces, so a client
/// command cannot smuggle extra console commands into the game's
/// `trap_SendConsoleCommand` calls.
fn sanitized_args(args: &[String]) -> String {
    let mut out = String::new();
    for (i, a) in args.iter().enumerate() {
        let a: String = if i == 0 {
            a.clone()
        } else {
            a.chars()
                .take(MAX_CVAR_VALUE_STRING - 1)
                .map(|c| if matches!(c, '\n' | '\r' | ';') { ' ' } else { c })
                .collect()
        };
        if i > 0 {
            out.push(' ');
        }
        // tokens never contain a quote, so quoting reproduces them exactly
        out.push('"');
        out.push_str(&a);
        out.push('"');
    }
    out
}

impl Server {
    /// ioq3 `SV_FreeClient`: releases what a client slot holds (queued
    /// netchan messages, download buffers). The download file handle is
    /// closed by [`Ctx::close_download`].
    pub(crate) fn free_client_buffers(&mut self, ci: usize) {
        let cl = &mut self.clients[ci];
        cl.netchan_queue.clear();
        cl.download_name.clear();
        for b in &mut cl.download_blocks {
            *b = Vec::new();
        }
    }
}

impl Ctx<'_> {
    /// `SV_GetChallenge`: answers a `getchallenge` request with a challenge
    /// number the client must quote in its `connect`, so connections can't
    /// be made from spoofed addresses. Internet clients are first checked
    /// with the id authorize server, which answers through
    /// [`Ctx::authorize_ip_packet`].
    ///
    /// ioq3 fixes: a new challenge number is generated on every request
    /// (so a client can't keep an old one to get under `sv_maxPing`); if
    /// the authorize server can't be resolved the client is answered at
    /// once (1.32 kept it waiting for the 5 second timeout). The ioq3
    /// rate limiting, game name check and client challenge belong to
    /// protocol 71 / `sv_main.c` and are not part of this function here.
    ///
    /// The authorize server name is resolved once; a failed lookup is
    /// remembered by leaving `authorize_address` of type `Bad` with
    /// `PORT_AUTHORIZE` as its port.
    pub(crate) fn get_challenge(&mut self, from: NetAdr) -> Q3Result<()> {
        // nobody can join a single player game
        if self.com.cvars.variable_value("g_gametype") == GT_SINGLE_PLAYER
            || self.com.cvars.variable_value("ui_singlePlayerActive") != 0.0
        {
            return Ok(());
        }
        let time = self.sv.time;

        // reuse the challenge record of this address, else the oldest one
        let mut oldest = 0;
        let mut oldest_time = i32::MAX;
        let mut found = None;
        for (i, c) in self.sv.challenges.iter().enumerate() {
            if !c.connected && from.same(&c.adr) {
                found = Some(i);
                break;
            }
            if c.time < oldest_time {
                oldest_time = c.time;
                oldest = i;
            }
        }
        let i = match found {
            Some(i) => i,
            None => {
                let c = &mut self.sv.challenges[oldest];
                c.adr = from;
                c.first_time = time;
                c.connected = false;
                oldest
            }
        };
        let c = &mut self.sv.challenges[i];
        c.challenge = new_challenge(time);
        c.time = time;
        let first_time = c.first_time;

        // internet clients are checked with the authorize server first
        if from.kind == NetAdrType::Ip && !from.is_lan() {
            let auth = &mut self.sv.authorize_address;
            if auth.kind == NetAdrType::Bad && auth.port == 0 {
                com_printf!("Resolving {}\n", AUTHORIZE_SERVER_NAME);
                match NetAdr::parse(AUTHORIZE_SERVER_NAME) {
                    Some(mut a) => {
                        a.port = PORT_AUTHORIZE;
                        com_printf!("{} resolved to {}\n", AUTHORIZE_SERVER_NAME, a);
                        *auth = a;
                    }
                    None => auth.port = PORT_AUTHORIZE, // don't try again
                }
            }
            if self.sv.authorize_address.kind == NetAdrType::Bad {
                com_printf!("Couldn't resolve auth server address\n");
            } else if time - first_time > AUTHORIZE_TIMEOUT {
                // assume the authorize server is down and let them in
                com_dprintf!("authorize server timed out\n");
            } else {
                com_dprintf!("sending getIpAuthorize for {}\n", from);
                let mut game = self.com.cvars.variable_string("fs_game");
                if game.is_empty() {
                    game = q3_common::fs::BASEGAME.to_owned();
                }
                // the 0 stands for the obsolete sv_allowanonymous flag
                let text = format!(
                    "getIpAuthorize {} {}.{}.{}.{} {} 0 {}",
                    self.sv.challenges[i].challenge,
                    from.ip[0],
                    from.ip[1],
                    from.ip[2],
                    from.ip[3],
                    game,
                    self.sv.cvars.strict_auth.string()
                );
                let to = self.sv.authorize_address;
                self.com.net.out_of_band_print(NetSrc::Server, &to, &text);
                return Ok(());
            }
        }

        let c = &mut self.sv.challenges[i];
        c.ping_time = time;
        let text = format!("challengeResponse {}", c.challenge);
        let to = c.adr;
        self.com.net.out_of_band_print(NetSrc::Server, &to, &text);
        Ok(())
    }

    /// `SV_AuthorizeIpPacket`: the authorize server's verdict on a client
    /// (`ipAuthorize <challenge> <accept|demo|unknown|...> [reason]`).
    /// `args` is the tokenized packet (`Cmd_Argv`), `args[0]` being
    /// `ipAuthorize`.
    ///
    /// A missing reason uses the default message (1.32 tested for a NULL
    /// that `Cmd_Argv` never returns and so printed an empty line).
    pub(crate) fn authorize_ip_packet(&mut self, from: NetAdr, args: &[String]) -> Q3Result<()> {
        if !from.base_eq(&self.sv.authorize_address) {
            com_printf!("SV_AuthorizeIpPacket: not from authorize server\n");
            return Ok(());
        }
        let argv = |n: usize| args.get(n).map_or("", String::as_str);
        let challenge = atoi(argv(1));
        let Some(i) = self.sv.challenges.iter().position(|c| c.challenge == challenge) else {
            com_printf!("SV_AuthorizeIpPacket: challenge not found\n");
            return Ok(());
        };

        // answer the original client
        self.sv.challenges[i].ping_time = self.sv.time;
        let to = self.sv.challenges[i].adr;
        let (verdict, reason) = (argv(2), argv(3));
        let print = |default: &str| format!("print\n{}\n", if reason.is_empty() { default } else { reason });

        let text = if eq_nocase(verdict, "demo") {
            if self.com.cvars.variable_value("fs_restrict") != 0.0 {
                // a demo client connecting to a demo server
                let text = format!("challengeResponse {}", self.sv.challenges[i].challenge);
                self.com.net.out_of_band_print(NetSrc::Server, &to, &text);
                return Ok(());
            }
            "print\nServer is not a demo server\n".to_owned()
        } else if eq_nocase(verdict, "accept") {
            let text = format!("challengeResponse {}", self.sv.challenges[i].challenge);
            self.com.net.out_of_band_print(NetSrc::Server, &to, &text);
            return Ok(());
        } else if eq_nocase(verdict, "unknown") {
            print("Awaiting CD key authorization")
        } else {
            print("Someone is using this CD Key")
        };
        self.com.net.out_of_band_print(NetSrc::Server, &to, &text);
        // forget the challenge so the authorize timeout can't let them in
        self.sv.challenges[i] = Challenge::default();
        Ok(())
    }

    /// The client slot already used by `from` (same IP and qport or port).
    fn find_client_slot(&self, from: &NetAdr, qport: i32) -> Option<usize> {
        self.sv.clients.iter().position(|cl| {
            cl.state != ClientState::Free
                && from.base_eq(&cl.netchan.remote_address)
                && (cl.netchan.qport == qport || from.port == cl.netchan.remote_address.port)
        })
    }

    /// `SV_DirectConnect`: a `connect "<userinfo>"` packet. `userinfo` is
    /// the first argument of the tokenized packet.
    ///
    /// ioq3 fixes: the forced `ip` key may not overflow the userinfo; an
    /// empty `password` no longer matches an unset `sv_privatePassword`
    /// (which gave everyone the private slots); a reused slot's download
    /// and queued messages are released.
    pub(crate) fn direct_connect(&mut self, from: NetAdr, userinfo: &str) -> Q3Result<()> {
        com_dprintf!("SVC_DirectConnect ()\n");
        let mut userinfo = truncate(userinfo, MAX_INFO_STRING);
        let time = self.sv.time;

        let version = atoi(info::value_for_key(&userinfo, "protocol"));
        if version != q3_common::PROTOCOL_VERSION {
            let text = format!("print\nServer uses protocol version {}.\n", q3_common::PROTOCOL_VERSION);
            self.com.net.out_of_band_print(NetSrc::Server, &from, &text);
            com_dprintf!("    rejected connect from version {}\n", version);
            return Ok(());
        }
        let challenge = atoi(info::value_for_key(&userinfo, "challenge"));
        let qport = atoi(info::value_for_key(&userinfo, "qport"));

        // quick reject of reconnects that come too fast
        if let Some(i) = self.find_client_slot(&from, qport) {
            if time - self.sv.clients[i].last_connect_time < self.sv.cvars.reconnectlimit.integer() * 1000 {
                com_dprintf!("{}:reconnect rejected : too soon\n", from);
                return Ok(());
            }
        }

        // force the ip key so the game can filter on it, unless that would
        // overflow the userinfo
        let ip = if from.is_local() { "localhost".to_owned() } else { from.to_string() };
        if ip.len() + userinfo.len() + 4 >= MAX_INFO_STRING {
            self.com.net.out_of_band_print(
                NetSrc::Server,
                &from,
                "print\nUserinfo string length exceeded.  Try removing setu cvars from your config.\n",
            );
            return Ok(());
        }
        let _ = info::set_value_for_key(&mut userinfo, "ip", &ip);

        // non-local clients must quote a valid challenge
        if !from.is_local() {
            let Some(i) = self.sv.challenges.iter().position(|c| from.same(&c.adr) && c.challenge == challenge) else {
                self.com.net.out_of_band_print(NetSrc::Server, &from, "print\nNo or bad challenge for address.\n");
                return Ok(());
            };
            let ping = time - self.sv.challenges[i].ping_time;
            com_printf!("Client {} connecting with {} challenge ping\n", i, ping);
            self.sv.challenges[i].connected = true;

            // LAN clients are never rejected for their ping
            if !from.is_lan() {
                let (min, max) = (self.sv.cvars.min_ping.value(), self.sv.cvars.max_ping.value());
                if min != 0.0 && (ping as f32) < min {
                    self.com.net.out_of_band_print(NetSrc::Server, &from, "print\nServer is for high pings only\n");
                    com_dprintf!("Client {} rejected on a too low ping\n", i);
                    // forget the address, or retrying would keep raising
                    // the measured ping until it passes
                    self.sv.challenges[i].adr.port = 0;
                    return Ok(());
                }
                if max != 0.0 && (ping as f32) > max {
                    self.com.net.out_of_band_print(NetSrc::Server, &from, "print\nServer is for low pings only\n");
                    com_dprintf!("Client {} rejected on a too high ping\n", i);
                    return Ok(());
                }
            }
        }

        let maxclients = self.sv.maxclients();
        let slot = if let Some(i) = self.find_client_slot(&from, qport) {
            // a reconnect reuses the slot (the game is not told about the
            // disconnect, that would lose the player's userinfo)
            com_printf!("{}:reconnect\n", from);
            i
        } else {
            // sv_privateClients slots are kept for clients that know
            // sv_privatePassword
            let password = info::value_for_key(&userinfo, "password");
            let start = if !password.is_empty() && *password == *self.sv.cvars.private_password.string() {
                0
            } else {
                (self.sv.cvars.private_clients.integer().max(0) as usize).min(maxclients)
            };
            match (start..maxclients).find(|&i| self.sv.clients[i].state == ClientState::Free) {
                Some(i) => i,
                None if from.is_local() => {
                    // the local player may push out a bot
                    let bots = (start..maxclients)
                        .filter(|&i| self.sv.clients[i].netchan.remote_address.kind == NetAdrType::Bot)
                        .count();
                    if maxclients > 0 && bots >= maxclients - start {
                        self.drop_client(maxclients - 1, "only bots on server")?;
                        maxclients - 1
                    } else {
                        q3_common::fatal_error!("server is full on local connect\n");
                    }
                }
                None => {
                    self.com.net.out_of_band_print(NetSrc::Server, &from, "print\nServer is full.\n");
                    com_dprintf!("Rejected a connection.\n");
                    return Ok(());
                }
            }
        };

        // build the new connection: the only place a client is initialized
        self.close_download(slot);
        self.sv.free_client_buffers(slot);
        self.sv.clients[slot] = Client {
            gentity: Some(slot as i32),
            challenge,
            netchan: Netchan::new(NetSrc::Server, from, qport),
            userinfo: truncate(&userinfo, MAX_INFO_STRING),
            ..Client::default()
        };

        // the game may reject the connection or change the userinfo
        let denied = self.call_game(&[exports::GAME_CLIENT_CONNECT, slot as i32, 1, 0])?;
        if denied != 0 {
            let reason = self.vm()?.read_cstr(denied)?;
            self.com.net.out_of_band_print(NetSrc::Server, &from, &format!("print\n{reason}\n"));
            com_dprintf!("Game rejected a connection: {}.\n", reason);
            return Ok(());
        }

        self.user_info_changed(slot);

        self.com.net.out_of_band_print(NetSrc::Server, &from, "connectResponse");

        let cl = &mut self.sv.clients[slot];
        com_dprintf!("Going from CS_FREE to CS_CONNECTED for {}\n", cl.name);
        cl.state = ClientState::Connected;
        cl.next_snapshot_time = time;
        cl.last_packet_time = time;
        cl.last_connect_time = time;
        // the first packet from the client will come with a different
        // serverId and acknowledge a later message, forcing the gamestate
        cl.gamestate_message_num = -1;

        // tell the master when the first client arrives or the server fills
        let count = self.sv.clients.iter().filter(|c| c.state >= ClientState::Connected).count();
        if count == 1 || count == maxclients {
            self.sv.next_heartbeat_time = HEARTBEAT_NOW;
        }
        Ok(())
    }

    /// `SV_BotFreeClient` (the copy in `game.rs` is private to that module).
    fn free_bot_client(&mut self, ci: usize) -> Q3Result<()> {
        let cl = &mut self.sv.clients[ci];
        cl.state = ClientState::Free;
        cl.name.clear();
        if let Some(g) = cl.gentity {
            let addr = self.sv.sv.game_data.entity_addr(g);
            let mut ent = self.read_entity(addr)?;
            ent.r.sv_flags &= !q3_shared::game::SVF_BOT;
            self.write_entity(addr, &ent)?;
        }
        Ok(())
    }

    /// `SV_DropClient`: the player leaves the server, willingly or not. Not
    /// used when the whole server goes down (`SV_FinalMessage` does that).
    ///
    /// ioq3 fixes: the challenge record is cleared rather than just marked
    /// unconnected; the reliable sequence is reset to the acknowledged one
    /// first, so the print and disconnect commands always fit and can't
    /// overflow into a recursive drop; bots go straight to `Free` (they
    /// have no connection to wind down); queued netchan messages are freed
    /// (`SV_FreeClient`).
    pub(crate) fn drop_client(&mut self, ci: usize, reason: &str) -> Q3Result<()> {
        if self.sv.clients[ci].state == ClientState::Zombie {
            return Ok(()); // already dropped
        }
        let is_bot = self.sv.clients[ci].netchan.remote_address.kind == NetAdrType::Bot;
        if !is_bot {
            let adr = self.sv.clients[ci].netchan.remote_address;
            if let Some(c) = self.sv.challenges.iter_mut().find(|c| adr.same(&c.adr)) {
                *c = Challenge::default();
            }
        }

        // kill any download and free the queues
        self.close_download(ci);
        self.sv.free_client_buffers(ci);

        let cl = &mut self.sv.clients[ci];
        cl.reliable_sequence = cl.reliable_acknowledge;
        cl.gamestate_message_num = -1;
        cl.pending_drop = None;

        // tell everyone why they got dropped
        let name = cl.name.clone();
        self.sv.send_server_command(None, &format!("print \"{name}{S_COLOR_WHITE} {reason}\n\""));

        // let the game remove the body, among other things
        self.call_game(&[exports::GAME_CLIENT_DISCONNECT, ci as i32])?;

        // add the disconnect command
        self.sv.send_server_command(Some(ci), &format!("disconnect \"{reason}\""));

        if is_bot {
            self.free_bot_client(ci)?;
            self.sv.clients[ci].state = ClientState::Free;
        } else {
            com_dprintf!("Going to CS_ZOMBIE for {}\n", name);
            self.sv.clients[ci].state = ClientState::Zombie; // free in a few seconds
        }

        // nuke the userinfo
        self.sv.set_userinfo(ci as i32, "")?;

        // tell the master as soon as the server is empty
        if self.sv.clients.iter().all(|c| c.state < ClientState::Connected) {
            self.sv.next_heartbeat_time = HEARTBEAT_NOW;
        }
        Ok(())
    }

    /// `SV_SendClientGameState`: the first message to a connected client,
    /// sent on connection, on each map load, and again when the client
    /// acknowledges a later message but still has the wrong gamestate.
    pub(crate) fn send_client_game_state(&mut self, ci: usize) -> Q3Result<()> {
        let cl = &mut self.sv.clients[ci];
        com_dprintf!("SV_SendClientGameState() for {}\n", cl.name);
        com_dprintf!("Going from CS_CONNECTED to CS_PRIMED for {}\n", cl.name);
        cl.state = ClientState::Primed;
        cl.pure_authentic = 0;
        cl.got_cp = false;
        // a later acknowledge from the client with the old serverId means
        // this message was lost and must be resent
        cl.gamestate_message_num = cl.netchan.outgoing_sequence;

        let mut msg = Msg::new(MAX_MSGLEN);
        // which reliable client commands we have received
        msg.write_long(cl.last_client_command);
        // pending server commands go first: the gamestate carries the
        // reliable sequence, which the client takes as its command sequence
        Server::update_server_commands_to_client(cl, &mut msg);

        msg.write_byte(svc::GAMESTATE);
        msg.write_long(cl.reliable_sequence);

        for (i, cs) in self.sv.sv.configstrings.iter().enumerate().take(MAX_CONFIGSTRINGS) {
            if !cs.is_empty() {
                msg.write_byte(svc::CONFIGSTRING);
                msg.write_short(i as i32);
                msg.write_big_string(cs);
            }
        }

        let nullstate = EntityState::default();
        for sv_ent in self.sv.sv.sv_entities.iter().take(MAX_GENTITIES) {
            let base = &sv_ent.baseline;
            if base.number == 0 {
                continue;
            }
            msg.write_byte(svc::BASELINE);
            msg.write_delta_entity(Some(&nullstate), Some(base), true)?;
        }

        msg.write_byte(svc::EOF);
        msg.write_long(ci as i32);
        msg.write_long(self.sv.sv.checksum_feed);

        self.send_message_to_client(msg, ci);
        Ok(())
    }

    /// `SV_ClientEnterWorld`: the first usercmd of a gamestate puts the
    /// client in the game.
    ///
    /// ioq3 fix: a missing usercmd clears `last_usercmd` instead of
    /// dereferencing NULL.
    pub(crate) fn client_enter_world(&mut self, ci: usize, cmd: Option<&UserCmd>) -> Q3Result<()> {
        com_dprintf!("Going from CS_PRIMED to CS_ACTIVE for {}\n", self.sv.clients[ci].name);
        self.sv.clients[ci].state = ClientState::Active;

        // set up the entity for the client
        let addr = self.sv.sv.game_data.entity_addr(ci as i32);
        let mut ent = self.read_entity(addr)?;
        ent.s.number = ci as i32;
        self.write_entity(addr, &ent)?;

        let time = self.sv.time;
        let cl = &mut self.sv.clients[ci];
        cl.gentity = Some(ci as i32);
        cl.delta_message = -1;
        cl.next_snapshot_time = time; // a snapshot right away
        cl.last_usercmd = cmd.copied().unwrap_or_default();

        self.call_game(&[exports::GAME_CLIENT_BEGIN, ci as i32])?;
        Ok(())
    }

    // ----------------------------------------------------------------
    // client command execution
    // ----------------------------------------------------------------

    /// `SV_CloseDownload`: ends a download and frees its buffers.
    pub(crate) fn close_download(&mut self, ci: usize) {
        let cl = &mut self.sv.clients[ci];
        if cl.download != 0 {
            self.com.fs.fclose(cl.download);
        }
        cl.download = 0;
        cl.download_name.clear();
        for b in &mut cl.download_blocks {
            *b = Vec::new();
        }
    }

    /// `SV_StopDownload_f`: the client aborts its download.
    fn stop_download_f(&mut self, ci: usize) {
        let cl = &self.sv.clients[ci];
        if !cl.download_name.is_empty() {
            com_dprintf!("clientDownload: {} : file \"{}\" aborted\n", ci, cl.download_name);
        }
        self.close_download(ci);
    }

    /// `SV_DoneDownload_f`: downloads are done; resend the gamestate, which
    /// may have changed meanwhile.
    ///
    /// ioq3 fix: ignored from an active client, which could otherwise force
    /// gamestate resends at will.
    fn done_download_f(&mut self, ci: usize) -> Q3Result<()> {
        if self.sv.clients[ci].state == ClientState::Active {
            return Ok(());
        }
        com_dprintf!("clientDownload: {} Done\n", self.sv.clients[ci].name);
        self.send_client_game_state(ci)
    }

    /// `SV_NextDownload_f`: the client acknowledges a block; it must be the
    /// one we are waiting for.
    fn next_download_f(&mut self, ci: usize) -> Q3Result<()> {
        let block = atoi(self.com.args.argv(1));
        let time = self.sv.time;
        let cl = &mut self.sv.clients[ci];
        if block == cl.download_client_block {
            com_dprintf!("clientDownload: {} : client acknowledge of block {}\n", ci, block);
            // a zero-length block marks the end of the file
            let idx = cl.download_client_block.rem_euclid(MAX_DOWNLOAD_WINDOW as i32) as usize;
            if cl.download_block_size[idx] == 0 {
                com_printf!("clientDownload: {} : file \"{}\" completed\n", ci, cl.download_name);
                self.close_download(ci);
                return Ok(());
            }
            cl.download_send_time = time;
            cl.download_client_block += 1;
            return Ok(());
        }
        // an acknowledge for the wrong block (the client won't see the
        // disconnect message, its cgame isn't loaded yet)
        self.drop_client(ci, "broken download")
    }

    /// `SV_BeginDownload_f`: remembers the requested file;
    /// [`Ctx::write_download_to_client`] opens it.
    fn begin_download_f(&mut self, ci: usize) {
        self.close_download(ci);
        let name = truncate(self.com.args.argv(1), MAX_QPATH);
        self.sv.clients[ci].download_name = name;
    }

    /// `SV_WriteDownloadToClient`: opens the requested file if needed and
    /// adds as many blocks to `msg` as the client's rate and snapshot
    /// interval allow.
    ///
    /// ioq3 fixes: only referenced pk3 files can be downloaded (see
    /// [`check_download`]); the file is closed again when the download is
    /// refused.
    pub(crate) fn write_download_to_client(&mut self, ci: usize, msg: &mut Msg) -> Q3Result<()> {
        if self.sv.clients[ci].download_name.is_empty() {
            return Ok(()); // nothing being downloaded
        }

        if self.sv.clients[ci].download == 0 {
            let name = self.sv.clients[ci].download_name.clone();
            com_printf!("clientDownload: {} : begining \"{}\"\n", ci, name);

            let check = check_download(&name, &self.com.fs.referenced_pak_names());
            let allow = self.sv.cvars.allow_download.integer() != 0;
            let opened = if allow && check == DownloadCheck::Allowed {
                match self.com.fs.sv_fopen_read(&name)? {
                    Some((h, len)) if len > 0 => Some((h, len)),
                    Some((h, _)) => {
                        self.com.fs.fclose(h);
                        None
                    }
                    None => None,
                }
            } else {
                None
            };

            let Some((handle, len)) = opened else {
                // can't auto-download the file: tell the client why
                let error = match check {
                    DownloadCheck::Unreferenced => {
                        com_printf!("clientDownload: {} : \"{}\" is not referenced and cannot be downloaded.\n", ci, name);
                        format!("File \"{name}\" is not referenced and cannot be downloaded.")
                    }
                    DownloadCheck::IdPak { missionpack } => {
                        com_printf!("clientDownload: {} : \"{}\" cannot download id pk3 files\n", ci, name);
                        if missionpack {
                            format!(
                                "Cannot autodownload Team Arena file \"{name}\"\n\
                                 The Team Arena mission pack can be found in your local game store."
                            )
                        } else {
                            format!("Cannot autodownload id pk3 file \"{name}\"")
                        }
                    }
                    DownloadCheck::Allowed if !allow => {
                        com_printf!("clientDownload: {} : \"{}\" download disabled\n", ci, name);
                        if self.sv.cvars.pure.integer() != 0 {
                            format!(
                                "Could not download \"{name}\" because autodownloading is disabled on the server.\n\n\
                                 You will need to get this file elsewhere before you can connect to this pure server.\n"
                            )
                        } else {
                            format!(
                                "Could not download \"{name}\" because autodownloading is disabled on the server.\n\n\
                                 The server you are connecting to is not a pure server, set autodownload to No in \
                                 your settings and you might be able to join the game anyway.\n"
                            )
                        }
                    }
                    DownloadCheck::Allowed => {
                        // a referenced pak should always be found
                        com_printf!("clientDownload: {} : \"{}\" file not found on server\n", ci, name);
                        format!("File \"{name}\" not found on server for autodownloading.\n")
                    }
                };
                msg.write_byte(svc::DOWNLOAD);
                msg.write_short(0); // the client expects block zero
                msg.write_long(-1); // an invalid size flags the error
                msg.write_string(&error);
                self.sv.clients[ci].download_name.clear();
                return Ok(());
            };

            let cl = &mut self.sv.clients[ci];
            cl.download = handle;
            cl.download_size = len as i32;
            cl.download_current_block = 0;
            cl.download_client_block = 0;
            cl.download_xmit_block = 0;
            cl.download_count = 0;
            cl.download_eof = false;
        }

        // fill the window with blocks read ahead
        loop {
            let cl = &mut self.sv.clients[ci];
            if cl.download_current_block - cl.download_client_block >= MAX_DOWNLOAD_WINDOW as i32
                || cl.download_size == cl.download_count
            {
                break;
            }
            let idx = cl.download_current_block.rem_euclid(MAX_DOWNLOAD_WINDOW as i32) as usize;
            if cl.download_blocks[idx].len() != MAX_DOWNLOAD_BLKSIZE {
                cl.download_blocks[idx] = vec![0; MAX_DOWNLOAD_BLKSIZE];
            }
            let n = self.com.fs.read(&mut cl.download_blocks[idx], cl.download).unwrap_or(0);
            if n == 0 {
                // the file ended early (or failed): treat it as the end
                cl.download_block_size[idx] = 0;
                cl.download_count = cl.download_size;
                break;
            }
            cl.download_block_size[idx] = n as i32;
            cl.download_count += n as i32;
            cl.download_current_block += 1;
        }

        // queue the zero-length end block once everything is read
        let cl = &mut self.sv.clients[ci];
        if cl.download_count == cl.download_size
            && !cl.download_eof
            && cl.download_current_block - cl.download_client_block < MAX_DOWNLOAD_WINDOW as i32
        {
            let idx = cl.download_current_block.rem_euclid(MAX_DOWNLOAD_WINDOW as i32) as usize;
            cl.download_block_size[idx] = 0;
            cl.download_current_block += 1;
            cl.download_eof = true;
        }

        // as many blocks as the rate allows in one snapshot interval
        let mut rate = cl.rate;
        let max_rate = self.sv.cvars.max_rate.integer();
        if max_rate != 0 {
            if max_rate < 1000 {
                self.com.cvars.set("sv_MaxRate", "1000");
            }
            rate = rate.min(self.sv.cvars.max_rate.integer());
        }
        let cl = &mut self.sv.clients[ci];
        let mut blocks_per_snap = if rate == 0 {
            1
        } else {
            (rate * cl.snapshot_msec / 1000 + MAX_DOWNLOAD_BLKSIZE as i32) / MAX_DOWNLOAD_BLKSIZE as i32
        };
        if blocks_per_snap < 0 {
            blocks_per_snap = 1;
        }

        let time = self.sv.time;
        while blocks_per_snap > 0 {
            blocks_per_snap -= 1;
            if cl.download_client_block == cl.download_current_block {
                return Ok(()); // nothing to send
            }
            if cl.download_xmit_block == cl.download_current_block {
                // the whole window is out; resend it after a second without
                // an acknowledge
                if time - cl.download_send_time > 1000 {
                    cl.download_xmit_block = cl.download_client_block;
                } else {
                    return Ok(());
                }
            }

            let idx = cl.download_xmit_block.rem_euclid(MAX_DOWNLOAD_WINDOW as i32) as usize;
            msg.write_byte(svc::DOWNLOAD);
            msg.write_short(cl.download_xmit_block);
            // block zero also carries the file size
            if cl.download_xmit_block == 0 {
                msg.write_long(cl.download_size);
            }
            let size = cl.download_block_size[idx];
            msg.write_short(size);
            if size > 0 {
                msg.write_data(&cl.download_blocks[idx][..size as usize]);
            }
            com_dprintf!("clientDownload: {} : writing block {}\n", ci, cl.download_xmit_block);

            // the next block goes with the next snapshot, the rate keeps
            // the pace
            cl.download_xmit_block += 1;
            cl.download_send_time = time;
        }
        Ok(())
    }

    /// `SV_Disconnect_f`: the client is leaving.
    fn disconnect_f(&mut self, ci: usize) -> Q3Result<()> {
        self.drop_client(ci, "disconnected")
    }

    /// `SV_VerifyPaks_f`: on a pure server, the `cp` command must list the
    /// cgame and ui paks the server would use, and only paks the server has
    /// loaded; otherwise the client is dropped (after one last snapshot so
    /// it gets the message).
    fn verify_paks_f(&mut self, ci: usize) -> Q3Result<()> {
        if self.sv.cvars.pure.integer() == 0 {
            return Ok(());
        }
        let args = self.com.args.as_slice().to_vec();

        // a cp from before the last checksum feed change is stale (the
        // serverId is a frame count, it only goes up)
        if atoi(args.get(1).map_or("", String::as_str)) < self.sv.sv.checksum_feed_server_id {
            com_dprintf!("ignoring outdated cp command from client {}\n", self.sv.clients[ci].name);
            return Ok(());
        }

        let cgame = file_is_in_pak(&self.com.fs, "vm/cgame.qvm");
        let ui = if cgame.is_some() { file_is_in_pak(&self.com.fs, "vm/ui.qvm") } else { None };
        let server_paks: Vec<i32> =
            self.com.fs.loaded_pak_pure_checksums().split_whitespace().map(atoi).collect();
        let good = pure_checksums_valid(&args, cgame, ui, &server_paks, self.sv.sv.checksum_feed);

        let cl = &mut self.sv.clients[ci];
        cl.got_cp = true;
        if good {
            cl.pure_authentic = 1;
        } else {
            cl.pure_authentic = 0;
            cl.next_snapshot_time = -1;
            cl.state = ClientState::Active;
            self.send_client_snapshot(ci)?;
            self.drop_client(ci, "Unpure client detected. Invalid .PK3 files referenced!")?;
        }
        Ok(())
    }

    /// `SV_ResetPureClient_f`: `vdr`, the client restarted its file system.
    fn reset_pure_client_f(&mut self, ci: usize) {
        let cl = &mut self.sv.clients[ci];
        cl.pure_authentic = 0;
        cl.got_cp = false;
    }

    /// `SV_UserinfoChanged`: takes name, rate, snaps and handicap out of a
    /// new userinfo, and keeps the server-set `ip` key in it.
    ///
    /// ioq3 fix: if restoring `ip` would overflow the userinfo the client
    /// is dropped ("userinfo string length exceeded"). As this runs without
    /// a result, the drop is left in `pending_drop` for the caller's next
    /// safe point.
    pub(crate) fn user_info_changed(&mut self, ci: usize) {
        let lan_unlimited = {
            let cl = &self.sv.clients[ci];
            cl.netchan.remote_address.is_lan()
                && self.sv.cvars.dedicated.integer() != 2
                && self.sv.cvars.lan_force_rate.integer() == 1
        };
        let cl = &mut self.sv.clients[ci];
        cl.name = truncate(info::value_for_key(&cl.userinfo, "name"), MAX_NAME_LENGTH);

        // LAN clients on a non-public server need no rate limit
        cl.rate = userinfo_rate(&cl.userinfo, lan_unlimited);

        let val = info::value_for_key(&cl.userinfo, "handicap");
        if !val.is_empty() {
            let i = atoi(val);
            if i <= 0 || i > 100 || val.len() > 4 {
                let _ = info::set_value_for_key(&mut cl.userinfo, "handicap", "100");
            }
        }

        cl.snapshot_msec = userinfo_snapshot_msec(&cl.userinfo);

        // the ip key is set by the server (bans rely on it) and the client
        // may have dropped it in its update
        let adr = cl.netchan.remote_address;
        let ip = if adr.is_local() { "localhost".to_owned() } else { adr.to_string() };
        let val = info::value_for_key(&cl.userinfo, "ip");
        let len = if val.is_empty() {
            ip.len() + 4 + cl.userinfo.len()
        } else {
            (ip.len() + cl.userinfo.len()).saturating_sub(val.len())
        };
        if len >= MAX_INFO_STRING {
            cl.pending_drop = Some("userinfo string length exceeded".to_owned());
        } else {
            let _ = info::set_value_for_key(&mut cl.userinfo, "ip", &ip);
        }
    }

    /// `SV_UpdateUserinfo_f`: the client sent a new userinfo; the game may
    /// override parts of it.
    fn update_userinfo_f(&mut self, ci: usize) -> Q3Result<()> {
        self.sv.clients[ci].userinfo = truncate(self.com.args.argv(1), MAX_INFO_STRING);
        self.user_info_changed(ci);
        self.call_game(&[exports::GAME_CLIENT_USERINFO_CHANGED, ci as i32])?;
        Ok(())
    }

    /// `SV_ExecuteClientCommand`: runs a client command, either one of the
    /// server's own (`ucmds`) or, if allowed, the game's. Also used by the
    /// bot code.
    ///
    /// ioq3 fixes: commands only reach the game from primed or active
    /// clients, and with their arguments sanitized (`Cmd_Args_Sanitize`).
    pub(crate) fn execute_client_command(&mut self, ci: usize, s: &str, client_ok: bool) -> Q3Result<()> {
        self.com.tokenize(s);
        let cmd = self.com.args.argv(0).to_owned();
        let processed = match cmd.as_str() {
            "userinfo" => {
                self.update_userinfo_f(ci)?;
                true
            }
            "disconnect" => {
                self.disconnect_f(ci)?;
                true
            }
            "cp" => {
                self.verify_paks_f(ci)?;
                true
            }
            "vdr" => {
                self.reset_pure_client_f(ci);
                true
            }
            "download" => {
                self.begin_download_f(ci);
                true
            }
            "nextdl" => {
                self.next_download_f(ci)?;
                true
            }
            "stopdl" => {
                self.stop_download_f(ci);
                true
            }
            "donedl" => {
                self.done_download_f(ci)?;
                true
            }
            _ => false,
        };

        if client_ok {
            // pass unknown commands to the game
            let state = self.sv.clients[ci].state;
            if !processed
                && self.sv.sv.state == ServerState::Game
                && matches!(state, ClientState::Active | ClientState::Primed)
            {
                let clean = sanitized_args(self.com.args.as_slice());
                self.com.tokenize(&clean);
                self.call_game(&[exports::GAME_CLIENT_COMMAND, ci as i32])?;
            }
        } else if !processed {
            com_dprintf!("client text ignored for {}: {}\n", self.sv.clients[ci].name, cmd);
        }
        Ok(())
    }

    /// `SV_ClientCommand`: one reliable client command from a packet.
    /// Returns false if the rest of the packet must not be processed.
    fn client_command(&mut self, ci: usize, msg: &mut Msg) -> Q3Result<bool> {
        let seq = msg.read_long();
        let s = msg.read_string();

        // already executed?
        if self.sv.clients[ci].last_client_command >= seq {
            return Ok(true);
        }
        com_dprintf!("clientCommand: {} : {} : {}\n", self.sv.clients[ci].name, seq, s);

        // drop the client if commands were lost
        let last = self.sv.clients[ci].last_client_command;
        if seq > last + 1 {
            com_printf!("Client {} lost {} clientCommands\n", self.sv.clients[ci].name, seq - last + 1);
            self.drop_client(ci, "Lost reliable commands")?;
            return Ok(false);
        }

        // flood protection: an active client gets one command a second
        // through to the game; the excess is ignored but the client keeps
        // playing (clients still loading may spam, e.g. while downloading)
        let time = self.sv.time;
        let cl = &mut self.sv.clients[ci];
        let client_ok = !(self.com.cvars.variable_integer("cl_running") == 0
            && cl.state >= ClientState::Active
            && self.sv.cvars.flood_protect.integer() != 0
            && time < cl.next_reliable_time);
        cl.next_reliable_time = time + 1000;

        self.execute_client_command(ci, &s, client_ok)?;

        let cl = &mut self.sv.clients[ci];
        cl.last_client_command = seq;
        cl.last_client_command_string = truncate(&s, MAX_STRING_CHARS);
        Ok(true)
    }

    /// `SV_ClientThink`: runs one usercmd in the game. Also used by the bot
    /// code.
    pub(crate) fn client_think(&mut self, ci: usize, cmd: &UserCmd) -> Q3Result<()> {
        self.sv.clients[ci].last_usercmd = *cmd;
        if self.sv.clients[ci].state != ClientState::Active {
            return Ok(()); // may have been kicked during the last usercmd
        }
        self.call_game(&[exports::GAME_CLIENT_THINK, ci as i32])?;
        Ok(())
    }

    /// `SV_UserMove`: the usercmds of a packet. They usually repeat those of
    /// the last packets so lost packets are recovered, and fast clients may
    /// pack several per frame.
    fn user_move(&mut self, ci: usize, msg: &mut Msg, delta: bool) -> Q3Result<()> {
        let pure = self.sv.cvars.pure.integer() != 0;
        let time = self.sv.time;
        let cl = &mut self.sv.clients[ci];
        cl.delta_message = if delta { cl.message_acknowledge } else { -1 };

        let count = msg.read_byte();
        if count < 1 {
            com_printf!("cmdCount < 1\n");
            return Ok(());
        }
        if count as usize > MAX_PACKET_USERCMDS {
            com_printf!("cmdCount > MAX_PACKET_USERCMDS\n");
            return Ok(());
        }

        // the delta key mixes the checksum feed, the message acknowledge and
        // the last acknowledged server command
        let ack_cmd = &cl.reliable_commands[(cl.reliable_acknowledge & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize];
        let key = self.sv.sv.checksum_feed ^ cl.message_acknowledge ^ hash_key(ack_cmd, 32);

        let mut cmds = Vec::with_capacity(count as usize);
        let mut old = UserCmd::default();
        for _ in 0..count {
            let cmd = msg.read_delta_usercmd_key(key, &old);
            cmds.push(cmd);
            old = cmd;
        }

        // for the ping calculation
        cl.frames[(cl.message_acknowledge & PACKET_MASK) as usize].message_acked = time;

        // no cp yet on a pure server: an active client gets the gamestate
        // again; leftover moves from a client still loading are ignored
        if pure && cl.pure_authentic == 0 && !cl.got_cp {
            if cl.state == ClientState::Active {
                com_dprintf!("{}: didn't get cp command, resending gamestate\n", cl.name);
                self.send_client_game_state(ci)?;
            }
            return Ok(());
        }

        // the first usercmd of this gamestate puts the client in the world
        if self.sv.clients[ci].state == ClientState::Primed {
            self.client_enter_world(ci, Some(&cmds[0]))?;
        }

        // the cp command was bad
        if pure && self.sv.clients[ci].pure_authentic == 0 {
            self.drop_client(ci, "Cannot validate pure client!")?;
            return Ok(());
        }

        if self.sv.clients[ci].state != ClientState::Active {
            self.sv.clients[ci].delta_message = -1;
            return Ok(());
        }

        // the repeated old commands are skipped by their server time
        let last_time = cmds[cmds.len() - 1].server_time;
        for cmd in &cmds {
            // from before a map_restart
            if cmd.server_time > last_time {
                continue;
            }
            // already executed (cl_packetdup resends)
            if cmd.server_time <= self.sv.clients[ci].last_usercmd.server_time {
                continue;
            }
            self.client_think(ci, cmd)?;
        }
        Ok(())
    }

    /// `SV_ExecuteClientMessage`: parses a client packet.
    ///
    /// ioq3 fixes: a reliable acknowledge ahead of the reliable sequence is
    /// rejected too (1.32 only checked for one too far behind); a dropped
    /// gamestate is only resent to clients that are not active yet.
    pub(crate) fn execute_client_message(&mut self, ci: usize, msg: &mut Msg) -> Q3Result<()> {
        msg.bitstream();

        let server_id = msg.read_long();
        let cl = &mut self.sv.clients[ci];
        cl.message_acknowledge = msg.read_long();
        if cl.message_acknowledge < 0 {
            // only hackers send these; leaving them hanging is more
            // annoying for them than a drop (release builds don't drop)
            return Ok(());
        }

        cl.reliable_acknowledge = msg.read_long();
        // garbled acknowledges would make us resend thousands of commands
        let pending = cl.reliable_sequence.wrapping_sub(cl.reliable_acknowledge);
        if !(0..MAX_RELIABLE_COMMANDS as i32).contains(&pending) {
            cl.reliable_acknowledge = cl.reliable_sequence;
            return Ok(());
        }

        // a packet for an older gamestate: ignore it, or resend the
        // gamestate. Downloading clients keep their gamestate until done
        // (also right after the last nextdl, bug 536), and get the new
        // one afterwards.
        if server_id != self.sv.sv.server_id
            && cl.download_name.is_empty()
            && !cl.last_client_command_string.contains("nextdl")
        {
            if server_id >= self.sv.sv.restarted_server_id && server_id < self.sv.sv.server_id {
                // it just hasn't caught up with the map_restart(s) yet
                com_dprintf!("{} : ignoring pre map_restart / outdated client message\n", cl.name);
                return Ok(());
            }
            // the client lost the last gamestate we sent: resend
            if cl.state != ClientState::Active && cl.message_acknowledge > cl.gamestate_message_num {
                com_dprintf!("{} : dropped gamestate, resending\n", cl.name);
                self.send_client_game_state(ci)?;
            }
            return Ok(());
        }

        // optional reliable client commands
        let c = loop {
            let c = msg.read_byte();
            if c == clc::EOF || c != clc::CLIENT_COMMAND {
                break c;
            }
            if !self.client_command(ci, msg)? {
                return Ok(()); // dropped
            }
            if self.sv.clients[ci].state == ClientState::Zombie {
                return Ok(()); // disconnect command
            }
        };

        // the usercmds
        if c == clc::MOVE {
            self.user_move(ci, msg, true)?;
        } else if c == clc::MOVE_NO_DELTA {
            self.user_move(ci, msg, false)?;
        } else if c != clc::EOF {
            com_printf!("WARNING: bad command byte for client {}\n", ci);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_is_clamped_and_defaulted() {
        assert_eq!(userinfo_rate("\\name\\x", false), 3000);
        assert_eq!(userinfo_rate("\\rate\\25000", false), 25000);
        assert_eq!(userinfo_rate("\\rate\\10", false), 1000);
        assert_eq!(userinfo_rate("\\rate\\1000000", false), 90000);
        assert_eq!(userinfo_rate("\\rate\\abc", false), 1000);
        assert_eq!(userinfo_rate("\\rate\\25000", true), 99999);
    }

    #[test]
    fn snaps_are_clamped() {
        assert_eq!(userinfo_snapshot_msec(""), 50);
        assert_eq!(userinfo_snapshot_msec("\\snaps\\0"), 1000);
        assert_eq!(userinfo_snapshot_msec("\\snaps\\40"), 1000 / 30);
        assert_eq!(userinfo_snapshot_msec("\\snaps\\20"), 50);
    }

    #[test]
    fn downloads_are_limited_to_referenced_custom_paks() {
        let refs = "baseq3/pak0 baseq3/ztn_map  missionpack/pak1";
        assert_eq!(check_download("baseq3/ztn_map.pk3", refs), DownloadCheck::Allowed);
        assert_eq!(check_download("BASEQ3/ZTN_MAP.PK3", refs), DownloadCheck::Allowed);
        assert_eq!(check_download("baseq3/pak0.pk3", refs), DownloadCheck::IdPak { missionpack: false });
        assert_eq!(check_download("missionpack/pak1.pk3", refs), DownloadCheck::IdPak { missionpack: true });
        assert_eq!(check_download("baseq3/other.pk3", refs), DownloadCheck::Unreferenced);
        assert_eq!(check_download("baseq3/ztn_map.cfg", refs), DownloadCheck::Unreferenced);
        assert_eq!(check_download("../../etc/passwd", refs), DownloadCheck::Unreferenced);
        assert_eq!(check_download("baseq3/../baseq3/ztn_map.pk3", refs), DownloadCheck::Unreferenced);
        assert_eq!(check_download("baseq3/ztn_map", refs), DownloadCheck::Unreferenced);
    }

    fn tokens(s: &str) -> Vec<String> {
        q3_common::cmd::CmdArgs::tokenize(s).as_slice().to_vec()
    }

    #[test]
    fn pure_checksum_verification() {
        let feed = 0x1234;
        let (a, b) = (111, 222);
        let encoded = feed ^ a ^ b ^ 2;
        let server = [10, 20, a, b, 30];
        let good = tokens(&format!("cp 5 10 20 @ {a} {b} {encoded}"));
        assert!(pure_checksums_valid(&good, Some(10), Some(20), &server, feed));
        // wrong cgame
        assert!(!pure_checksums_valid(&good, Some(11), Some(20), &server, feed));
        // cgame not in a pak
        assert!(!pure_checksums_valid(&good, None, Some(20), &server, feed));
        // a pak the server doesn't have
        let e = feed ^ a ^ 999 ^ 2;
        assert!(!pure_checksums_valid(&tokens(&format!("cp 5 10 20 @ {a} 999 {e}")), Some(10), Some(20), &server, feed));
        // duplicates
        let e = feed ^ a ^ a ^ 2;
        assert!(!pure_checksums_valid(&tokens(&format!("cp 5 10 20 @ {a} {a} {e}")), Some(10), Some(20), &server, feed));
        // bad count
        assert!(!pure_checksums_valid(&tokens(&format!("cp 5 10 20 @ {a} {b} 7")), Some(10), Some(20), &server, feed));
        // missing delimiter / too short
        assert!(!pure_checksums_valid(&tokens(&format!("cp 5 10 20 {a} {b} {encoded}")), Some(10), Some(20), &server, feed));
        assert!(!pure_checksums_valid(&tokens("cp 5 10 20 @"), Some(10), Some(20), &server, feed));
        // no referenced paks at all is fine if the count matches
        let e = feed ^ 0;
        assert!(pure_checksums_valid(&tokens(&format!("cp 5 10 20 @ {e}")), Some(10), Some(20), &server, feed));
    }

    #[test]
    fn hash_key_matches_client_side_string() {
        // '%' and high characters hash like the '.' the client stores
        assert_eq!(hash_key("say 100%", 32), hash_key("say 100.", 32));
        assert_eq!(hash_key("na\u{e9}", 32), hash_key("na.", 32));
        assert_eq!(hash_key("", 32), 0);
        // only the first maxlen characters count
        assert_eq!(hash_key("abcdef", 3), hash_key("abcxyz", 3));
        let h: i32 = (b'a' as i32) * 119;
        assert_eq!(hash_key("a", 32), h ^ (h >> 10) ^ (h >> 20));
    }

    #[test]
    fn sanitized_args_round_trip() {
        let args = tokens("say \"hello; quit\" x");
        let clean = tokens(&sanitized_args(&args));
        assert_eq!(clean, vec!["say", "hello  quit", "x"]);
        let args = vec!["tell".to_owned(), String::new(), "a".repeat(300)];
        let clean = tokens(&sanitized_args(&args));
        assert_eq!(clean.len(), 3);
        assert_eq!(clean[1], "");
        assert_eq!(clean[2].len(), MAX_CVAR_VALUE_STRING - 1);
    }
}
