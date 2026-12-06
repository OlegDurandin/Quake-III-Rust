//! The server frame, reliable server commands, connectionless packets and
//! master server heartbeats.
//!
//! Port of `code/server/sv_main.c`, with security fixes from ioquake3
//! (each noted as "ioq3 fix" on the function it applies to).
//!
//! Remote console commands cannot be executed here: running a console
//! command needs the engine's command dispatcher, which lives above the
//! server. [`Ctx::packet_event`] therefore hands an authenticated rcon
//! command back to the caller as an [`RconRequest`]; the engine executes it
//! with its print output captured and returns that output through
//! [`Ctx::rcon_reply`] (this replaces `Com_BeginRedirect` /
//! `SV_FlushRedirect` / `Com_EndRedirect`).

use std::collections::HashMap;
use std::mem::offset_of;
use std::sync::Mutex;

use q3_common::cmd::CmdArgs;
use q3_common::cvar::flags;
use q3_common::error::Q3Result;
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::{NetAdr, NetAdrType, NetSrc, PORT_MASTER};
use q3_shared::game::{SVF_BOT, exports};
use q3_shared::state::PlayerState;
use q3_shared::{BIG_INFO_STRING, CS_SERVERINFO, CS_SYSTEMINFO, MAX_STRING_CHARS, com_dprintf, com_printf, info};

use crate::init::truncate;
use crate::{ClientState, Ctx, MAX_MASTER_SERVERS, MAX_RELIABLE_COMMANDS, PACKET_BACKUP, PERS_SCORE, Server};

/// Interval between heartbeats to the master servers.
const HEARTBEAT_MSEC: i32 = 300 * 1000;
/// Game name announced to the masters; changes only if the info/status
/// format changes incompatibly.
const HEARTBEAT_GAME: &str = "QuakeArena-1";
/// `GT_SINGLE_PLAYER`.
const GT_SINGLE_PLAYER: f32 = 2.0;
/// Size of one rcon output packet (`SV_OUTPUTBUF_LENGTH`): kept small so a
/// reply fits in an unfragmented out-of-band datagram.
pub const SV_OUTPUTBUF_LENGTH: usize = 1024 - 16;
/// Longest challenge echoed back in `getinfo`/`getstatus` replies.
const MAX_CHALLENGE_LEN: usize = 128;
/// Longest server command accepted by `SV_SendServerCommand` (ioq3 fix for
/// the "q3msgboom" overflow).
const MAX_SERVER_COMMAND_LEN: usize = 1022;

/// An authenticated rcon command that the engine has to execute (see the
/// module docs). The engine should run `command` through its command
/// dispatcher with the print output captured, then pass the output to
/// [`Ctx::rcon_reply`] with `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RconRequest {
    pub from: NetAdr,
    pub command: String,
}

// ---------------------------------------------------------------------------
// flood protection (ioq3 SVC_RateLimit, simplified)

/// One leaky bucket: `burst` requests may be made at once, then one per
/// `period` milliseconds.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LeakyBucket {
    last_time: i32,
    burst: i32,
}

impl LeakyBucket {
    /// `SVC_RateLimit`: true if the request should be dropped.
    pub(crate) fn limit(&mut self, burst: i32, period: i32, now: i32) -> bool {
        let interval = now.wrapping_sub(self.last_time);
        let expired = interval / period;
        let remainder = interval % period;
        if expired > self.burst || interval < 0 {
            self.burst = 0;
            self.last_time = now;
        } else {
            self.burst -= expired;
            self.last_time = now - remainder;
        }
        if self.burst < burst {
            self.burst += 1;
            return false;
        }
        true
    }
}

/// Most addresses tracked at once; a flood from more sources than this
/// is refused outright, like ioq3 when it runs out of buckets.
const MAX_BUCKETS: usize = 16384;

/// Per-address buckets plus the global ones (the C statics).
#[derive(Default)]
pub(crate) struct RateLimits {
    by_address: HashMap<[u8; 4], LeakyBucket>,
    /// Limits the bandwidth spent answering getinfo/getstatus.
    outbound: LeakyBucket,
    /// Limits bad rcon passwords from all addresses together.
    bad_rcon: LeakyBucket,
}

impl RateLimits {
    /// `SVC_RateLimitAddress`: true if a request from `from` should be
    /// dropped. Non-IP sources (loopback, bots) are never limited.
    pub(crate) fn limit_address(&mut self, from: &NetAdr, burst: i32, period: i32, now: i32) -> bool {
        if from.kind != NetAdrType::Ip {
            return false;
        }
        if !self.by_address.contains_key(&from.ip) && self.by_address.len() >= MAX_BUCKETS {
            // reclaim buckets that have fully drained
            let horizon = burst.saturating_mul(period);
            self.by_address.retain(|_, b| {
                let d = now.wrapping_sub(b.last_time);
                (0..=horizon).contains(&d)
            });
            if self.by_address.len() >= MAX_BUCKETS {
                return true;
            }
        }
        let bucket = self.by_address.entry(from.ip).or_insert(LeakyBucket { last_time: now, burst: 0 });
        bucket.limit(burst, period, now)
    }
}

static RATE_LIMITS: Mutex<Option<RateLimits>> = Mutex::new(None);

fn with_limits<R>(f: impl FnOnce(&mut RateLimits) -> R) -> R {
    let mut g = RATE_LIMITS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(RateLimits::default))
}

/// The resolved master server addresses (`static netadr_t adr[]` of
/// `SV_MasterHeartbeat`).
static MASTER_ADDRESSES: Mutex<[Option<NetAdr>; MAX_MASTER_SERVERS]> = Mutex::new([None; MAX_MASTER_SERVERS]);

// ---------------------------------------------------------------------------
// pure helpers

/// `SV_ExpandNewlines`: turns each newline into the two characters `\n` so a
/// command prints on one line. The result is bounded like the C 1024-byte
/// buffer (ioq3 keeps the same bound; the loop never writes past it).
pub(crate) fn expand_newlines(s: &str) -> String {
    const LIMIT: usize = 1024 - 3;
    let mut out = String::new();
    for c in s.chars() {
        if out.len() >= LIMIT {
            break;
        }
        if c == '\n' {
            out.push_str("\\n");
        } else {
            out.push(c);
        }
    }
    out
}

/// Compares two byte strings in time that depends only on their lengths, so
/// a remote attacker cannot learn a password prefix from response timing.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() != b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

/// The command part of an rcon line, `rcon <password> <command>`, taken
/// from the raw text instead of the tokens so quoting survives (id bug 543):
/// skip the four letters of `rcon`, blanks, the password and blanks again.
/// Bounded to 1023 bytes like the C `remaining` buffer.
fn rcon_command_text(raw: &str) -> &str {
    let b = raw.as_bytes();
    let mut p = 4.min(b.len());
    while p < b.len() && b[p] == b' ' {
        p += 1;
    }
    while p < b.len() && b[p] != b' ' {
        p += 1;
    }
    while p < b.len() && b[p] == b' ' {
        p += 1;
    }
    q3_shared::strings::truncate(raw.get(p..).unwrap_or(""), 1023)
}

/// The player lines of a status response, `<score> <ping> "<name>"`, as
/// many as fit in a `MAX_MSGLEN` buffer (`SVC_Status`).
pub(crate) fn status_players<'a>(players: impl IntoIterator<Item = (i32, i32, &'a str)>) -> String {
    let mut status = String::new();
    for (score, ping, name) in players {
        let line = format!("{score} {ping} \"{name}\"\n");
        if status.len() + line.len() >= MAX_MSGLEN {
            break; // full
        }
        status.push_str(&line);
    }
    status
}

/// Splits rcon output into datagram-sized pieces, breaking after a newline
/// where possible (Com_Printf flushed the redirect buffer per print call).
fn redirect_chunks(output: &str) -> Vec<&str> {
    let max = SV_OUTPUTBUF_LENGTH - 1;
    let mut chunks = Vec::new();
    let mut rest = output;
    while !rest.is_empty() {
        if rest.len() <= max {
            chunks.push(rest);
            break;
        }
        let mut cut = max;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        if let Some(nl) = rest[..cut].rfind('\n') {
            cut = nl + 1;
        }
        chunks.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    chunks
}

// ---------------------------------------------------------------------------
// reliable server commands

impl Server {
    /// `SV_AddServerCommand`: queues a reliable command for client `ci`;
    /// it will be executed before any later snapshot.
    ///
    /// If the client is about to lose an unacknowledged command it must be
    /// dropped; C calls `SV_DropClient` here, which needs the game VM, so
    /// the drop is recorded in `pending_drop` and done by [`Ctx::frame`]
    /// (or the end of [`Ctx::packet_event`]). The test is `==` rather than
    /// `>=` so a broadcast print issued while dropping does not recurse.
    ///
    /// ioq3 fix: commands for a client whose drop already reset its
    /// gamestate (`gamestate_message_num == -1`) do not trigger a second
    /// drop.
    pub(crate) fn add_server_command(&mut self, ci: usize, cmd: &str) {
        let cl = &mut self.clients[ci];
        cl.reliable_sequence += 1;
        if cl.reliable_sequence - cl.reliable_acknowledge == MAX_RELIABLE_COMMANDS as i32 + 1 {
            if cl.gamestate_message_num == -1 {
                return;
            }
            com_printf!("===== pending server commands =====\n");
            let mut i = cl.reliable_acknowledge + 1;
            while i <= cl.reliable_sequence {
                let idx = (i & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize;
                com_printf!("cmd {:5}: {}\n", i, cl.reliable_commands[idx]);
                i += 1;
            }
            com_printf!("cmd {:5}: {}\n", i, cmd);
            if cl.pending_drop.is_none() {
                cl.pending_drop = Some("Server command overflow".into());
            }
            return;
        }
        let idx = (cl.reliable_sequence & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize;
        cl.reliable_commands[idx] = truncate(cmd, MAX_STRING_CHARS);
    }

    /// `SV_SendServerCommand`: sends a reliable command (`cp`, `print`,
    /// `chat`, ...) to the client game of one client, or of every primed
    /// client when `client` is `None`.
    ///
    /// ioq3 fix: commands longer than 1022 characters are discarded (the
    /// "q3msgboom" overflow advisory).
    pub fn send_server_command(&mut self, client: Option<usize>, cmd: &str) {
        // the C message buffer is MAX_MSGLEN bytes
        let message = truncate(cmd, MAX_MSGLEN);
        if message.len() > MAX_SERVER_COMMAND_LEN {
            return;
        }
        if let Some(ci) = client {
            if ci < self.clients.len() {
                self.add_server_command(ci, &message);
            }
            return;
        }
        // echo broadcast prints on a dedicated console
        if self.cvars.dedicated.integer() != 0 && message.starts_with("print") {
            com_printf!("broadcast: {}\n", expand_newlines(&message));
        }
        for ci in 0..self.clients.len() {
            if self.clients[ci].state < ClientState::Primed {
                continue;
            }
            self.add_server_command(ci, &message);
        }
    }
}

// ---------------------------------------------------------------------------
// frame, packets, masters

impl Ctx<'_> {
    /// `SV_BotFrame`: the botlib arrives in phase 5.
    pub(crate) fn bot_frame(&mut self, _time: i32) -> Q3Result<()> {
        Ok(())
    }

    /// Drops the clients whose reliable command queue overflowed (the
    /// deferred half of `SV_AddServerCommand`). Dropping broadcasts a
    /// message that may overflow further clients, so this repeats until no
    /// drop is pending (bounded by the client count).
    fn process_pending_drops(&mut self) -> Q3Result<()> {
        for _ in 0..=self.sv.maxclients() {
            let mut any = false;
            for ci in 0..self.sv.maxclients() {
                let Some(reason) = self.sv.clients[ci].pending_drop.take() else { continue };
                if self.sv.clients[ci].state <= ClientState::Zombie {
                    continue; // already gone
                }
                any = true;
                self.drop_client(ci, &reason)?;
            }
            if !any {
                break;
            }
        }
        Ok(())
    }

    /// `SV_MasterHeartbeat`: tells the masters every few minutes that this
    /// server is alive. Only `dedicated 2` (internet) servers do this.
    ///
    /// Master names are resolved only when the cvar changed, and the result
    /// is cached; a name that fails to resolve is cleared so it does not
    /// cost a lookup every time.
    ///
    /// ioq3 fix: the original tested `strstr(":", name)` (arguments
    /// swapped), so an explicit port in `sv_masterN` was always replaced by
    /// `PORT_MASTER`; here the default applies only when no port is given.
    pub(crate) fn master_heartbeat(&mut self) {
        if self.sv.cvars.dedicated.integer() != 2 {
            return;
        }
        if self.sv.time < self.sv.next_heartbeat_time {
            return;
        }
        self.sv.next_heartbeat_time = self.sv.time.wrapping_add(HEARTBEAT_MSEC);

        let mut cache = MASTER_ADDRESSES.lock().unwrap_or_else(|e| e.into_inner());
        for i in 0..MAX_MASTER_SERVERS.min(self.sv.cvars.master.len()) {
            let var = self.sv.cvars.master[i].clone();
            let name = var.string().clone();
            if name.is_empty() {
                continue;
            }
            if var.modified() || cache[i].is_none() {
                var.set_modified(false);
                com_printf!("Resolving {}\n", name);
                let Some(mut adr) = NetAdr::parse(&name) else {
                    com_printf!("Couldn't resolve address: {}\n", name);
                    cache[i] = None;
                    self.com.cvars.set(var.name(), "");
                    var.set_modified(false);
                    continue;
                };
                if !name.contains(':') {
                    adr.port = PORT_MASTER;
                }
                com_printf!("{} resolved to {}\n", name, adr);
                cache[i] = Some(adr);
            }
            let Some(adr) = cache[i] else { continue };
            com_printf!("Sending heartbeat to {}\n", name);
            self.com.net.out_of_band_print(NetSrc::Server, &adr, &format!("heartbeat {HEARTBEAT_GAME}\n"));
        }
    }

    /// `SV_MasterShutdown`: tells the masters the server is going away by
    /// sending a heartbeat at once, twice in case one is lost. When a master
    /// then polls and gets no answer it delists the server.
    pub(crate) fn master_shutdown(&mut self) {
        self.sv.next_heartbeat_time = -9999;
        self.master_heartbeat();
        self.sv.next_heartbeat_time = -9999;
        self.master_heartbeat();
    }

    /// The score of game client `i` (`SV_GameClientNum(i)->persistant
    /// [PERS_SCORE]`); 0 if the game memory cannot be read.
    fn client_score(&mut self, i: usize) -> i32 {
        let addr = self.sv.sv.game_data.client_addr(i as i32)
            + (offset_of!(PlayerState, persistant) + PERS_SCORE * 4) as i32;
        match self.vm.get() {
            Some(vm) => vm.read_pod::<i32>(addr).unwrap_or(0),
            None => 0,
        }
    }

    /// True in single player, where info and status queries are ignored.
    fn single_player(&self) -> bool {
        self.com.cvars.variable_value("g_gametype") == GT_SINGLE_PLAYER
            || self.com.cvars.variable_value("ui_singlePlayerActive") != 0.0
    }

    /// The common flood checks of getinfo/getstatus (ioq3 fix: they could
    /// be used as traffic amplifiers): per-address and global outbound
    /// leaky buckets, and a sane challenge length (the Auriemma infostring
    /// advisory). True if the request should be answered.
    fn query_allowed(&mut self, from: &NetAdr, what: &str, challenge: &str) -> bool {
        let now = self.com.milliseconds();
        if with_limits(|l| l.limit_address(from, 10, 1000, now)) {
            com_dprintf!("{what}: rate limit from {from} exceeded, dropping request\n");
            return false;
        }
        if with_limits(|l| l.outbound.limit(10, 100, now)) {
            com_dprintf!("{what}: rate limit exceeded, dropping request\n");
            return false;
        }
        challenge.len() <= MAX_CHALLENGE_LEN
    }

    /// `SVC_Status`: everything a server browser can see about the server
    /// and its players, requested after the short info query.
    ///
    /// ioq3 fixes: ignored while `ui_singlePlayerActive`; rate limited and
    /// challenge length checked (see `query_allowed`).
    fn svc_status(&mut self, from: NetAdr, challenge: &str) {
        if self.single_player() {
            return;
        }
        if !self.query_allowed(&from, "SVC_Status", challenge) {
            return;
        }
        let mut infostring = self.com.cvars.info_string(flags::SERVERINFO);
        // the challenge is echoed so masters can reject spoofed replies
        let _ = info::set_value_for_key(&mut infostring, "challenge", challenge);
        // restricted (demo) installs advertise it in the keywords
        if self.com.cvars.variable_value("fs_restrict") != 0.0 {
            let keywords = format!("demo {}", info::value_for_key(&infostring, "sv_keywords"));
            let _ = info::set_value_for_key(&mut infostring, "sv_keywords", &keywords);
        }

        let mut players = Vec::new();
        for i in 0..self.sv.maxclients() {
            if self.sv.clients[i].state >= ClientState::Connected {
                let score = self.client_score(i);
                let cl = &self.sv.clients[i];
                players.push((score, cl.ping, cl.name.clone()));
            }
        }
        let status = status_players(players.iter().map(|(s, p, n)| (*s, *p, n.as_str())));
        self.com.net.out_of_band_print(NetSrc::Server, &from, &format!("statusResponse\n{infostring}\n{status}"));
    }

    /// `SVC_Info`: a short description of the server, enough to decide
    /// whether to ask for the full status.
    ///
    /// ioq3 fixes: rate limited and challenge length checked (see
    /// `query_allowed`).
    fn svc_info(&mut self, from: NetAdr, challenge: &str) {
        if self.single_player() {
            return;
        }
        if !self.query_allowed(&from, "SVC_Info", challenge) {
            return;
        }
        let maxclients = self.sv.cvars.maxclients.integer();
        let private = self.sv.cvars.private_clients.integer();
        // private slots are not counted
        let count = self
            .sv
            .clients
            .iter()
            .skip(private.max(0) as usize)
            .filter(|c| c.state >= ClientState::Connected)
            .count();

        let mut s = String::new();
        let mut set = |k: &str, v: &str| {
            let _ = info::set_value_for_key(&mut s, k, v);
        };
        set("challenge", challenge);
        set("protocol", &q3_common::PROTOCOL_VERSION.to_string());
        set("hostname", &self.sv.cvars.hostname.string());
        set("mapname", &self.sv.cvars.mapname.string());
        set("clients", &count.to_string());
        set("sv_maxclients", &(maxclients - private).to_string());
        set("gametype", &self.sv.cvars.gametype.integer().to_string());
        set("pure", &self.sv.cvars.pure.integer().to_string());
        let min_ping = self.sv.cvars.min_ping.integer();
        if min_ping != 0 {
            set("minPing", &min_ping.to_string());
        }
        let max_ping = self.sv.cvars.max_ping.integer();
        if max_ping != 0 {
            set("maxPing", &max_ping.to_string());
        }
        let gamedir = self.com.cvars.variable_string("fs_game");
        if !gamedir.is_empty() {
            set("game", &gamedir);
        }
        self.com.net.out_of_band_print(NetSrc::Server, &from, &format!("infoResponse\n{s}"));
    }

    /// `SV_FlushRedirect` for a captured rcon output: sends it to `from` as
    /// `print` packets of at most `SV_OUTPUTBUF_LENGTH` bytes. Call this
    /// with the output of the command of an [`RconRequest`].
    pub fn rcon_reply(&mut self, from: NetAdr, output: &str) {
        self.sv.redirect_address = from;
        for chunk in redirect_chunks(output) {
            self.com.net.out_of_band_print(NetSrc::Server, &from, &format!("print\n{chunk}"));
        }
    }

    /// `SVC_RemoteCommand`: an rcon packet. The output of a valid command
    /// goes back to the sender; the command itself is returned for the
    /// engine to execute (see the module docs). Messages for a missing or
    /// wrong password are sent back directly.
    ///
    /// ioq3 fixes: the single global 500 ms limit (id bug 534) is replaced
    /// by a per-address leaky bucket (10 per second) so rcon can be neither
    /// an amplifier nor a dictionary attack vector, plus a global bucket for
    /// bad passwords; the password is compared in constant time (not in
    /// ioq3, a further hardening).
    fn svc_remote_command(&mut self, from: NetAdr, args: &CmdArgs) -> Option<RconRequest> {
        let now = self.com.milliseconds();
        if with_limits(|l| l.limit_address(&from, 10, 1000, now)) {
            com_dprintf!("SVC_RemoteCommand: rate limit from {from} exceeded, dropping request\n");
            return None;
        }
        let password = self.sv.cvars.rcon_password.string().clone();
        let valid = !password.is_empty() && constant_time_eq(args.argv(1).as_bytes(), password.as_bytes());
        if !valid {
            if with_limits(|l| l.bad_rcon.limit(10, 1000, now)) {
                com_dprintf!("SVC_RemoteCommand: rate limit exceeded, dropping request\n");
                return None;
            }
            com_printf!("Bad rcon from {}:\n{}\n", from, args.argv(2));
        } else {
            com_printf!("Rcon from {}:\n{}\n", from, args.argv(2));
        }

        if password.is_empty() {
            self.rcon_reply(from, "No rconpassword set on the server.\n");
            None
        } else if !valid {
            self.rcon_reply(from, "Bad rconpassword.\n");
            None
        } else {
            Some(RconRequest { from, command: rcon_command_text(args.raw()).to_owned() })
        }
    }

    /// `SV_ConnectionlessPacket`: a packet starting with four 0xff bytes.
    /// Clients in the game may still send these. The payload of `connect`
    /// is Huffman compressed from byte 12 on.
    fn connectionless_packet(&mut self, from: NetAdr, msg: &mut Msg) -> Q3Result<Option<RconRequest>> {
        msg.begin_reading_oob();
        msg.read_long(); // the -1 marker

        if msg.cursize >= 11 && &msg.data[4..11] == b"connect" {
            let mut data = msg.data[..msg.cursize.min(msg.data.len())].to_vec();
            q3_common::huffman::decompress(&mut data, 12, msg.maxsize);
            if data.len() > msg.data.len() {
                msg.data.resize(data.len(), 0);
            }
            msg.data[..data.len()].copy_from_slice(&data);
            msg.cursize = data.len();
        }

        let s = msg.read_string_line();
        self.com.tokenize(&s);
        let args = self.com.args.clone();
        let c = args.argv(0);
        com_dprintf!("SV packet {} : {}\n", from, c);

        if c.eq_ignore_ascii_case("getstatus") {
            self.svc_status(from, args.argv(1));
        } else if c.eq_ignore_ascii_case("getinfo") {
            self.svc_info(from, args.argv(1));
        } else if c.eq_ignore_ascii_case("getchallenge") {
            self.get_challenge(from)?;
        } else if c.eq_ignore_ascii_case("connect") {
            self.direct_connect(from, args.argv(1))?;
        } else if c.eq_ignore_ascii_case("ipAuthorize") {
            self.authorize_ip_packet(from, args.as_slice())?;
        } else if c.eq_ignore_ascii_case("rcon") {
            return Ok(self.svc_remote_command(from, &args));
        } else if c.eq_ignore_ascii_case("disconnect") {
            // a client that just started a local server may get stray
            // disconnects from its old server: nothing to do
        } else {
            com_dprintf!("bad connectionless packet from {}:\n{}\n", from, s);
        }
        Ok(None)
    }

    /// `SV_PacketEvent`: a packet arrived from `from`.
    ///
    /// Sequenced packets carry a qport after the sequence number, so
    /// several clients behind one IP can be told apart, and a client whose
    /// NAT router changed its UDP port is still recognised (the port is
    /// updated). Zombie clients still run the netchan so their final
    /// reliable message is not resent, but nothing else.
    ///
    /// Returns an rcon command for the engine to execute (see the module
    /// docs).
    pub fn packet_event(&mut self, from: NetAdr, msg: &mut Msg) -> Q3Result<Option<RconRequest>> {
        if msg.cursize >= 4 && msg.data[..4] == [0xff; 4] {
            let r = self.connectionless_packet(from, msg);
            self.process_pending_drops()?;
            return r;
        }

        msg.begin_reading_oob();
        msg.read_long(); // sequence number
        let qport = msg.read_short() & 0xffff;

        for ci in 0..self.sv.maxclients() {
            let cl = &mut self.sv.clients[ci];
            if cl.state == ClientState::Free {
                continue;
            }
            if !from.base_eq(&cl.netchan.remote_address) {
                continue;
            }
            if cl.netchan.qport != qport {
                continue;
            }
            if cl.netchan.remote_address.port != from.port {
                com_printf!("SV_PacketEvent: fixing up a translated port\n");
                cl.netchan.remote_address.port = from.port;
            }
            if cl.netchan_process(msg, &self.sv.cvars) && cl.state != ClientState::Zombie {
                cl.last_packet_time = self.sv.time; // don't time out
                self.execute_client_message(ci, msg)?;
            }
            self.process_pending_drops()?;
            return Ok(None);
        }

        // a sequenced packet from an unknown address: tell it to go away
        self.com.net.out_of_band_print(NetSrc::Server, &from, "disconnect");
        Ok(None)
    }

    /// `SV_CalcPings`: each active client's ping is the average delay
    /// between sending a snapshot and its acknowledgement; the game gets a
    /// copy in the player state. Bots have ping 0.
    fn calc_pings(&mut self) -> Q3Result<()> {
        for i in 0..self.sv.maxclients() {
            let cl = &self.sv.clients[i];
            if cl.state != ClientState::Active {
                self.sv.clients[i].ping = 999;
                continue;
            }
            let Some(g) = cl.gentity else {
                self.sv.clients[i].ping = 999;
                continue;
            };
            if self.gentity(g)?.r.sv_flags & SVF_BOT != 0 {
                self.sv.clients[i].ping = 0;
                continue;
            }
            let cl = &mut self.sv.clients[i];
            let (mut total, mut count) = (0i32, 0i32);
            for f in cl.frames.iter().take(PACKET_BACKUP) {
                if f.message_acked <= 0 {
                    continue;
                }
                total = total.wrapping_add(f.message_acked - f.message_sent);
                count += 1;
            }
            cl.ping = if count == 0 { 999 } else { (total / count).min(999) };
            let ping = cl.ping;
            let addr = self.sv.sv.game_data.client_addr(i as i32) + offset_of!(PlayerState, ping) as i32;
            self.vm()?.write_pod(addr, &ping)?;
        }
        Ok(())
    }

    /// `SV_CheckTimeouts`: drops clients that sent nothing for `sv_timeout`
    /// seconds and frees zombies after `sv_zombietime`. Server time is used
    /// rather than real time so a debugger pause does not drop the local
    /// client, and a client must be late several frames in a row.
    ///
    /// ioq3 fix: the drop/zombie points are computed with wrapping
    /// arithmetic so huge cvar values cannot overflow.
    fn check_timeouts(&mut self) -> Q3Result<()> {
        let time = self.sv.time;
        let droppoint = time.wrapping_sub(self.sv.cvars.timeout.integer().saturating_mul(1000));
        let zombiepoint = time.wrapping_sub(self.sv.cvars.zombietime.integer().saturating_mul(1000));

        for i in 0..self.sv.maxclients() {
            let cl = &mut self.sv.clients[i];
            // packet times can be off after a level change
            if cl.last_packet_time > time {
                cl.last_packet_time = time;
            }
            if cl.state == ClientState::Zombie && cl.last_packet_time < zombiepoint {
                // the name is already gone, so log the slot number
                com_dprintf!("Going from CS_ZOMBIE to CS_FREE for client {}\n", i);
                cl.state = ClientState::Free; // can be reused now
                continue;
            }
            if cl.state >= ClientState::Connected && cl.last_packet_time < droppoint {
                cl.timeout_count += 1;
                if cl.timeout_count > 5 {
                    self.drop_client(i, "timed out")?;
                    // no zombie phase for a client that went silent
                    self.sv.clients[i].state = ClientState::Free;
                }
            } else {
                cl.timeout_count = 0;
            }
        }
        Ok(())
    }

    /// `SV_CheckPaused`: the game pauses (`cl_paused`) only while a single
    /// human client is connected.
    fn check_paused(&mut self) -> bool {
        if self.com.cvars.variable_integer("cl_paused") == 0 {
            return false;
        }
        let count = self
            .sv
            .clients
            .iter()
            .filter(|c| c.state >= ClientState::Connected && c.netchan.remote_address.kind != NetAdrType::Bot)
            .count();
        if count > 1 {
            // more than one player: no pause
            if self.com.cvars.variable_integer("sv_paused") != 0 {
                self.com.cvars.set("sv_paused", "0");
            }
            return false;
        }
        if self.com.cvars.variable_integer("sv_paused") == 0 {
            self.com.cvars.set("sv_paused", "1");
        }
        true
    }

    /// `SV_FrameMsec`: milliseconds until the next server frame is due
    /// (ioq3 addition, for the engine's sleep).
    pub fn frame_msec(&self) -> i32 {
        let fps = self.sv.cvars.fps.integer().max(1);
        (1000 / fps - self.sv.sv.time_residual).max(0)
    }

    /// `SV_Frame`: runs the game in `sv_fps` steps for the `msec` of real
    /// time that passed, then sends snapshots. Client movement comes from
    /// the packet events processed before this.
    ///
    /// ioq3 fixes: after the restarts for server time or snapshot entity
    /// wrapping the current map is loaded again (`map <mapname>`); 1.32
    /// ran `vstr nextmap`, which by default is `map_restart 0` and cannot
    /// work once the server has been shut down. A negative `msec` is
    /// ignored and the residual time saturates instead of overflowing.
    /// `com_speeds` timing is not ported.
    pub fn frame(&mut self, msec: i32) -> Q3Result<()> {
        // the menu kills the server through this cvar
        if self.sv.cvars.killserver.integer() != 0 {
            self.shutdown("Server was killed.\n", false)?;
            self.com.cvars.set("sv_killserver", "0");
            return Ok(());
        }
        if self.sv.cvars.sv_running.integer() == 0 {
            return Ok(());
        }
        // a lone local player may pause the game
        if self.check_paused() {
            return Ok(());
        }

        if self.sv.cvars.fps.integer() < 1 {
            self.com.cvars.set("sv_fps", "10");
        }
        let frame_msec = 1000 / self.sv.cvars.fps.integer().max(1);
        let dedicated = self.sv.cvars.dedicated.integer() != 0;

        self.sv.sv.time_residual = self.sv.sv.time_residual.saturating_add(msec.max(0));

        if !dedicated {
            let t = self.sv.time.wrapping_add(self.sv.sv.time_residual);
            self.bot_frame(t)?;
        }

        if dedicated && self.sv.sv.time_residual < frame_msec {
            // wait for a packet or until a server frame is due
            self.com.net.sleep((frame_msec - self.sv.sv.time_residual) as u32);
            return Ok(());
        }

        // restart before the server time reaches the sign bit, instead of
        // handling negative time everywhere (about 23 days)
        if self.sv.time > 0x7000_0000 {
            let map = self.com.cvars.variable_string("mapname");
            self.shutdown("Restarting server due to time wrapping", false)?;
            self.com.cbuf.add_text(&format!("map {map}\n"));
            return Ok(());
        }
        // with many clients on one long map this one can come first
        if self.sv.next_snapshot_entities >= 0x7FFF_FFFE - self.sv.num_snapshot_entities {
            let map = self.com.cvars.variable_string("mapname");
            self.shutdown("Restarting server due to numSnapshotEntities wrapping", false)?;
            self.com.cbuf.add_text(&format!("map {map}\n"));
            return Ok(());
        }

        if self.sv.sv.restart_time != 0 && self.sv.time >= self.sv.sv.restart_time {
            self.sv.sv.restart_time = 0;
            self.com.cbuf.add_text("map_restart 0\n");
            return Ok(());
        }

        // refresh the info configstrings when their cvars changed
        if self.com.cvars.modified_flags & flags::SERVERINFO != 0 {
            let s = self.com.cvars.info_string(flags::SERVERINFO);
            self.set_configstring(CS_SERVERINFO as i32, &s)?;
            self.com.cvars.modified_flags &= !flags::SERVERINFO;
        }
        if self.com.cvars.modified_flags & flags::SYSTEMINFO != 0 {
            let s = truncate(&self.com.cvars.info_string_big(flags::SYSTEMINFO), BIG_INFO_STRING);
            self.set_configstring(CS_SYSTEMINFO as i32, &s)?;
            self.com.cvars.modified_flags &= !flags::SYSTEMINFO;
        }

        // pings from all acknowledged frames
        self.calc_pings()?;

        if dedicated {
            let t = self.sv.time;
            self.bot_frame(t)?;
        }

        // advance the game in fixed steps
        while self.sv.sv.time_residual >= frame_msec {
            self.sv.sv.time_residual -= frame_msec;
            self.sv.time += frame_msec;
            let t = self.sv.time;
            self.call_game(&[exports::GAME_RUN_FRAME, t])?;
        }

        self.process_pending_drops()?;
        self.check_timeouts()?;
        self.send_client_messages()?;
        self.master_heartbeat();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_newlines_escapes_and_bounds() {
        assert_eq!(expand_newlines("print \"hi\n\""), "print \"hi\\n\"");
        let long = "\n".repeat(2000);
        let out = expand_newlines(&long);
        assert!(out.len() <= 1022);
        assert!(out.chars().all(|c| c == '\\' || c == 'n'));
    }

    #[test]
    fn leaky_bucket_allows_burst_then_refills() {
        let mut b = LeakyBucket::default();
        let t0 = 10_000;
        b.last_time = t0;
        for _ in 0..10 {
            assert!(!b.limit(10, 1000, t0));
        }
        assert!(b.limit(10, 1000, t0));
        // one period later one more request is allowed
        assert!(!b.limit(10, 1000, t0 + 1000));
        assert!(b.limit(10, 1000, t0 + 1000));
        // time going backwards resets the bucket
        assert!(!b.limit(10, 1000, t0 - 5));
    }

    #[test]
    fn rate_limits_are_per_address_and_skip_loopback() {
        let mut l = RateLimits::default();
        let a = NetAdr::ip([1, 2, 3, 4], 27960);
        let b = NetAdr::ip([5, 6, 7, 8], 27960);
        for _ in 0..10 {
            assert!(!l.limit_address(&a, 10, 1000, 500));
        }
        assert!(l.limit_address(&a, 10, 1000, 500));
        assert!(!l.limit_address(&b, 10, 1000, 500));
        for _ in 0..100 {
            assert!(!l.limit_address(&NetAdr::LOOPBACK, 10, 1000, 500));
        }
    }

    #[test]
    fn constant_time_compare() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secret1"));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn rcon_command_extraction() {
        assert_eq!(rcon_command_text("rcon pass map q3dm17"), "map q3dm17");
        assert_eq!(rcon_command_text("rcon   pass    say \"a  b\""), "say \"a  b\"");
        assert_eq!(rcon_command_text("rcon pass"), "");
        assert_eq!(rcon_command_text("rc"), "");
    }

    #[test]
    fn status_lines_are_bounded() {
        let s = status_players([(5, 50, "Visor"), (-1, 999, "Sarge")]);
        assert_eq!(s, "5 50 \"Visor\"\n-1 999 \"Sarge\"\n");
        let name = "x".repeat(1000);
        let many = status_players((0..100).map(|_| (0, 0, name.as_str())));
        assert!(many.len() < MAX_MSGLEN);
    }

    #[test]
    fn redirect_chunks_fit_and_cover() {
        let out = "line of rcon output\n".repeat(200);
        let chunks = redirect_chunks(&out);
        assert!(chunks.iter().all(|c| c.len() < SV_OUTPUTBUF_LENGTH));
        assert_eq!(chunks.concat(), out);
        assert!(chunks.iter().all(|c| c.ends_with('\n')));
        assert!(redirect_chunks("").is_empty());
    }

    #[test]
    fn reliable_overflow_marks_pending_drop() {
        let dir = std::env::temp_dir().join("q3-server-main-loop-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.to_string_lossy().into_owned();
        let mut cvars = q3_common::cvar::Cvars::new();
        let cfg = q3_common::fs::FsConfig { base_path: path.clone(), home_path: path };
        let Ok(fs) = q3_common::fs::FileSystem::new(&mut cvars, &cfg) else { return };
        let mut com = q3_common::common::Common::new(cvars, fs);
        let mut sv = Server::new(&mut com);
        sv.clients = vec![crate::Client::default()];
        sv.clients[0].state = ClientState::Active;
        for i in 0..MAX_RELIABLE_COMMANDS {
            sv.send_server_command(Some(0), &format!("print \"{i}\""));
        }
        assert!(sv.clients[0].pending_drop.is_none());
        sv.send_server_command(Some(0), "print \"one too many\"");
        assert_eq!(sv.clients[0].pending_drop.as_deref(), Some("Server command overflow"));
        // over-long commands are refused
        let seq = sv.clients[0].reliable_sequence;
        sv.send_server_command(Some(0), &"x".repeat(2000));
        assert_eq!(sv.clients[0].reliable_sequence, seq);
    }
}
