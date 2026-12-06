//! Operator console commands.
//!
//! Port of `code/server/sv_ccmds.c`: commands that only the server console
//! (stdin, or a remote operator through rcon) can issue. They are registered
//! in the common command registry with owner [`CmdOwner::Server`]; the engine
//! routes them to [`Ctx::execute_operator_command`], which reads the
//! arguments from `com.args`.
//!
//! The ioquake3-only additions (IP ban lists, `kickall`/`kickbots`/`kicknum`,
//! `tell`/`sayto`, tab completion) are not part of retail 1.32 and are not
//! ported.

use q3_common::common::CmdOwner;
use q3_common::cvar::flags;
use q3_common::error::Q3Result;
use q3_common::net::{NetAdr, NetAdrType, NetSrc, PORT_AUTHORIZE};
use q3_shared::game::exports;
use q3_shared::state::PlayerState;
use q3_shared::strings::{atoi, clean_str, eq_nocase, eq_nocase_n, print_strlen};
use q3_shared::{MAX_QPATH, MAX_STRING_CHARS, com_printf};

use crate::init::truncate;
use crate::{ClientState, Ctx, PERS_SCORE, ServerState, SNAPFLAG_SERVERCOUNT};

/// `CS_WARMUP` (bg_public.h): the configstring holding the warmup end time.
const CS_WARMUP: i32 = 5;
/// `GT_FFA` (bg_public.h).
const GT_FFA: f32 = 0.0;
/// `GT_SINGLE_PLAYER` (bg_public.h).
const GT_SINGLE_PLAYER: i32 = 2;
/// `AUTHORIZE_SERVER_NAME` (qcommon.h).
const AUTHORIZE_SERVER_NAME: &str = "authorize.quake3arena.com";

/// Every command `SV_AddOperatorCommands` can register. `say` is only
/// registered on a dedicated server.
pub const OPERATOR_COMMANDS: &[&str] = &[
    "heartbeat",
    "kick",
    "banUser",
    "banClient",
    "clientkick",
    "status",
    "serverinfo",
    "systeminfo",
    "dumpuser",
    "map_restart",
    "sectorlist",
    "map",
    "devmap",
    "spmap",
    "spdevmap",
    "killserver",
    "say",
];

impl Ctx<'_> {
    /// `SV_AddOperatorCommands`. The C version guards with a function-local
    /// static; here the guard is whether `heartbeat` is already registered,
    /// which has the same effect per engine instance.
    pub fn add_operator_commands(&mut self) {
        if self.com.cmds.names().any(|n| n == "heartbeat") {
            return;
        }
        let dedicated = self.sv.cvars.dedicated.integer() != 0;
        for &name in OPERATOR_COMMANDS {
            if name == "say" && !dedicated {
                continue;
            }
            self.com.cmds.add(name, Some(CmdOwner::Server));
        }
    }

    /// `SV_RemoveOperatorCommands`. In 1.32 the body is compiled out because
    /// removing the commands would leave no way to start the server again,
    /// so this deliberately does nothing.
    pub(crate) fn remove_operator_commands(&mut self) {}

    /// Runs the operator command `name` with the arguments in `com.args`.
    /// Returns `false` if `name` is not a server operator command.
    pub fn execute_operator_command(&mut self, name: &str) -> Q3Result<bool> {
        let Some(&cmd) = OPERATOR_COMMANDS.iter().find(|c| c.eq_ignore_ascii_case(name)) else {
            return Ok(false);
        };
        match cmd {
            "heartbeat" => self.heartbeat_f(),
            "kick" => self.kick_f()?,
            "banUser" => self.ban_f(false),
            "banClient" => self.ban_f(true),
            "clientkick" => self.kick_num_f()?,
            "status" => self.status_f(),
            "serverinfo" => self.serverinfo_f(),
            "systeminfo" => self.systeminfo_f(),
            "dumpuser" => self.dump_user_f(),
            "map_restart" => self.map_restart_f()?,
            "sectorlist" => self.sv.sv.world.sector_list(&self.sv.sv.sv_entities),
            "map" | "devmap" | "spmap" | "spdevmap" => self.map_f()?,
            "killserver" => self.kill_server_f()?,
            "say" => self.con_say_f(),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn server_running(&self) -> bool {
        self.sv.cvars.sv_running.integer() != 0
    }

    /// `SV_GetPlayerByName`: the slot of the player named by argument 1,
    /// compared case-insensitively with and without colour codes.
    fn get_player_by_name(&self) -> Option<usize> {
        if !self.server_running() {
            return None;
        }
        if self.com.args.argc() < 2 {
            com_printf!("No player specified.\n");
            return None;
        }
        let s = self.com.args.argv(1);
        let found = find_player_by_name(
            self.sv.clients.iter().map(|c| (c.state != ClientState::Free, c.name.as_str())),
            s,
        );
        if found.is_none() {
            com_printf!("Player {} is not on the server\n", s);
        }
        found
    }

    /// `SV_GetPlayerByNum`: the slot whose number is argument 1.
    fn get_player_by_num(&self) -> Option<usize> {
        if !self.server_running() {
            return None;
        }
        if self.com.args.argc() < 2 {
            com_printf!("No player specified.\n");
            return None;
        }
        let s = self.com.args.argv(1);
        match parse_slot(s, self.sv.maxclients()) {
            Err(SlotError::NotNumeric) => {
                com_printf!("Bad slot number: {}\n", s);
                None
            }
            Err(SlotError::OutOfRange(n)) => {
                com_printf!("Bad client slot: {}\n", n);
                None
            }
            Ok(n) => {
                if self.sv.clients[n].state == ClientState::Free {
                    com_printf!("Client {} is not active\n", n);
                    return None;
                }
                Some(n)
            }
        }
    }

    /// `SV_Map_f`: `map`, `devmap`, `spmap` and `spdevmap` — start the
    /// server on another map.
    ///
    /// ioq3 fix: `spdevmap` enables cheats (1.32 always cleared them in the
    /// single player branch, so `spdevmap` behaved like `spmap`).
    fn map_f(&mut self) -> Q3Result<()> {
        let map = self.com.args.argv(1).to_string();
        // an empty name would only probe "maps/.bsp"
        if map.is_empty() {
            return Ok(());
        }

        // check that the map is there before tearing anything down, so a
        // mistyped name doesn't end the current game
        let expanded = truncate(&format!("maps/{map}.bsp"), MAX_QPATH);
        match self.com.fs.fopen_read(&expanded)? {
            Some((f, _)) => self.com.fs.fclose(f),
            None => {
                com_printf!("Can't find map {}\n", expanded);
                return Ok(());
            }
        }

        // make sure the latched gametype is applied
        self.com.cvars.get("g_gametype", "0", flags::SERVERINFO | flags::USERINFO | flags::LATCH);

        let cmd = self.com.args.argv(0).to_string();
        let (cheat, kill_bots);
        if eq_nocase_n(&cmd, "sp", 2) {
            self.com.cvars.set_value("g_gametype", GT_SINGLE_PLAYER as f32);
            self.com.cvars.set_value("g_doWarmup", 0.0);
            // sv_maxclients can only change through the latch
            self.com.cvars.set_latched("sv_maxclients", "8");
            cheat = eq_nocase(cmd.get(2..).unwrap_or(""), "devmap");
            kill_bots = true;
        } else {
            let dev = eq_nocase(&cmd, "devmap");
            cheat = dev;
            kill_bots = dev;
            if self.sv.cvars.gametype.integer() == GT_SINGLE_PLAYER {
                self.com.cvars.set_value("g_gametype", GT_FFA);
            }
        }

        // copy the name: a restart re-execs the config and would clobber the
        // command arguments
        let mapname = truncate(&map, MAX_QPATH);
        self.spawn_server(&mapname, kill_bots)?;

        // "map" disallows cheats, "devmap" allows them
        self.com.cvars.set("sv_cheats", if cheat { "1" } else { "0" });
        Ok(())
    }

    /// `SV_MapRestart_f`: restarts the level in place without sending a new
    /// gamestate, so everyone starts at the same moment regardless of load
    /// times.
    ///
    /// ioq3 fix: clients that were still loading (not yet active) enter the
    /// world with no previous usercmd instead of being forced active with
    /// the stale command from the last map, which hung them. The ioq3
    /// `oldServerTime` and `sv.time` changes depend on fields this port
    /// (like 1.32) doesn't have and are not adopted.
    fn map_restart_f(&mut self) -> Q3Result<()> {
        // only once per frame
        if self.com.frame_time == self.sv.sv.server_id {
            return Ok(());
        }
        if !self.server_running() {
            com_printf!("Server is not running.\n");
            return Ok(());
        }
        if self.sv.sv.restart_time != 0 {
            return Ok(());
        }

        let delay = if self.com.args.argc() > 1 { atoi(self.com.args.argv(1)) } else { 5 };
        if delay != 0 && self.com.cvars.variable_value("g_doWarmup") == 0.0 {
            self.sv.sv.restart_time = self.sv.time.wrapping_add(delay.wrapping_mul(1000));
            let t = self.sv.sv.restart_time;
            self.set_configstring(CS_WARMUP, &t.to_string())?;
            return Ok(());
        }

        // a maxclients or gametype change can't be done in place: do a full
        // map load instead
        if self.sv.cvars.maxclients.modified() || self.sv.cvars.gametype.modified() {
            com_printf!("variable change -- restarting.\n");
            let mapname = truncate(&self.com.cvars.variable_string("mapname"), MAX_QPATH);
            return self.spawn_server(&mapname, false);
        }

        // let clients notice that a restart happened
        self.sv.snap_flag_server_bit ^= SNAPFLAG_SERVERCOUNT;

        // new serverid; restarted_server_id is intentionally left alone so
        // that several restarts in a row are still handled
        self.sv.sv.server_id = crate::init::new_server_id(self.com.frame_time, self.sv.sv.server_id);
        let id = self.sv.sv.server_id;
        self.com.cvars.set("sv_serverid", &id.to_string());

        // reset the game in place; configstrings that change now are
        // broadcast because `restarting` is set
        self.sv.sv.state = ServerState::Loading;
        self.sv.sv.restarting = true;

        self.restart_game_progs()?;

        // let the game settle for a few frames
        for _ in 0..3 {
            let t = self.sv.time;
            self.call_game(&[exports::GAME_RUN_FRAME, t])?;
            self.sv.time += 100;
        }

        self.sv.sv.state = ServerState::Game;
        self.sv.sv.restarting = false;

        // reconnect and begin every client
        for i in 0..self.sv.maxclients() {
            if self.sv.clients[i].state < ClientState::Connected {
                continue;
            }
            let is_bot = self.sv.clients[i].netchan.remote_address.kind == NetAdrType::Bot;

            self.sv.add_server_command(i, "map_restart\n");

            // connect again, this time not for the first time
            let denied = self.call_game(&[exports::GAME_CLIENT_CONNECT, i as i32, 0, is_bot as i32])?;
            if denied != 0 {
                // unusual: the client was accepted before the restart
                let reason = self.vm()?.read_cstr(denied)?;
                self.drop_client(i, &reason)?;
                com_printf!("SV_MapRestart_f({}): dropped client {} - denied!\n", delay, i);
                continue;
            }

            if self.sv.clients[i].state == ClientState::Active {
                let cmd = self.sv.clients[i].last_usercmd;
                self.client_enter_world(i, Some(&cmd))?;
            } else {
                self.client_enter_world(i, None)?;
            }
        }

        // one more frame so the game sees all the players
        let t = self.sv.time;
        self.call_game(&[exports::GAME_RUN_FRAME, t])?;
        self.sv.time += 100;
        Ok(())
    }

    /// Drops client `i` as kicked, keeping it from lingering as a zombie
    /// with an old packet time.
    fn kick_client(&mut self, i: usize) -> Q3Result<()> {
        self.drop_client(i, "was kicked")?;
        self.sv.clients[i].last_packet_time = self.sv.time;
        Ok(())
    }

    /// `SV_Kick_f`: `kick <name>`, `kick all`, `kick allbots`.
    ///
    /// ioq3 fix: "Cannot kick host player" goes to the operator console
    /// instead of being broadcast to every client.
    fn kick_f(&mut self) -> Q3Result<()> {
        if !self.server_running() {
            com_printf!("Server is not running.\n");
            return Ok(());
        }
        if self.com.args.argc() != 2 {
            com_printf!("Usage: kick <player name>\nkick all = kick everyone\nkick allbots = kick all bots\n");
            return Ok(());
        }

        let Some(cl) = self.get_player_by_name() else {
            let arg = self.com.args.argv(1).to_string();
            let all = eq_nocase(&arg, "all");
            let bots = eq_nocase(&arg, "allbots");
            if all || bots {
                for i in 0..self.sv.maxclients() {
                    let c = &self.sv.clients[i];
                    if c.state == ClientState::Free {
                        continue;
                    }
                    let kind = c.netchan.remote_address.kind;
                    if (all && kind == NetAdrType::Loopback) || (bots && kind != NetAdrType::Bot) {
                        continue;
                    }
                    self.kick_client(i)?;
                }
            }
            return Ok(());
        };
        if self.sv.clients[cl].netchan.remote_address.kind == NetAdrType::Loopback {
            com_printf!("Cannot kick host player\n");
            return Ok(());
        }
        self.kick_client(cl)
    }

    /// `SV_Ban_f` (`banUser <name>`) and `SV_BanNum_f`
    /// (`banClient <num>`): ask the id authorize server to ban the player's
    /// IP. That server no longer exists, but the protocol is kept.
    ///
    /// ioq3 fix: "Cannot kick host player" goes to the operator console
    /// instead of being broadcast to every client.
    fn ban_f(&mut self, by_num: bool) {
        if !self.server_running() {
            com_printf!("Server is not running.\n");
            return;
        }
        if self.com.args.argc() != 2 {
            if by_num {
                com_printf!("Usage: banClient <client number>\n");
            } else {
                com_printf!("Usage: banUser <player name>\n");
            }
            return;
        }
        let cl = if by_num { self.get_player_by_num() } else { self.get_player_by_name() };
        let Some(cl) = cl else { return };
        let remote = self.sv.clients[cl].netchan.remote_address;
        if remote.kind == NetAdrType::Loopback {
            com_printf!("Cannot kick host player\n");
            return;
        }

        // resolve the authorize server on first use. In C the zeroed address
        // is NA_BOT (not NA_BAD) so the lookup runs until it succeeds; here
        // the default is `Bad`, so an empty IP alone means "unresolved".
        let auth = &mut self.sv.authorize_address;
        if auth.ip[0] == 0 {
            com_printf!("Resolving {}\n", AUTHORIZE_SERVER_NAME);
            let Some(mut adr) = NetAdr::parse(AUTHORIZE_SERVER_NAME) else {
                com_printf!("Couldn't resolve address\n");
                return;
            };
            adr.port = PORT_AUTHORIZE;
            *auth = adr;
            com_printf!(
                "{} resolved to {}.{}.{}.{}:{}\n",
                AUTHORIZE_SERVER_NAME,
                adr.ip[0],
                adr.ip[1],
                adr.ip[2],
                adr.ip[3],
                adr.port
            );
        }

        let auth = self.sv.authorize_address;
        if auth.kind != NetAdrType::Bad {
            let ip = remote.ip;
            self.com.net.out_of_band_print(
                NetSrc::Server,
                &auth,
                &format!("banUser {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]),
            );
            com_printf!("{} was banned from coming back\n", self.sv.clients[cl].name);
        }
    }

    /// `SV_KickNum_f`: `clientkick <num>`.
    ///
    /// ioq3 fix: "Cannot kick host player" goes to the operator console
    /// instead of being broadcast to every client.
    fn kick_num_f(&mut self) -> Q3Result<()> {
        if !self.server_running() {
            com_printf!("Server is not running.\n");
            return Ok(());
        }
        if self.com.args.argc() != 2 {
            com_printf!("Usage: kicknum <client number>\n");
            return Ok(());
        }
        let Some(cl) = self.get_player_by_num() else { return Ok(()) };
        if self.sv.clients[cl].netchan.remote_address.kind == NetAdrType::Loopback {
            com_printf!("Cannot kick host player\n");
            return Ok(());
        }
        self.kick_client(cl)
    }

    /// `SV_Status_f`: the map and a table of the connected clients.
    ///
    /// ioq3 fix: name padding ignores colour codes and always leaves at
    /// least one space, and the colour reset comes right after the name.
    /// The 1.32 columns (including lastmsg and qport) are kept for tools
    /// that parse them.
    fn status_f(&mut self) {
        if !self.server_running() {
            com_printf!("Server is not running.\n");
            return;
        }
        com_printf!("map: {}\n", self.sv.cvars.mapname.string());
        com_printf!("num score ping name            lastmsg address               qport rate\n");
        com_printf!("--- ----- ---- --------------- ------- --------------------- ----- -----\n");
        for i in 0..self.sv.maxclients() {
            if self.sv.clients[i].state == ClientState::Free {
                continue;
            }
            // SV_GameClientNum
            let addr = self.sv.sv.game_data.client_addr(i as i32);
            let score = self
                .vm()
                .and_then(|vm| vm.read_pod::<PlayerState>(addr))
                .map(|ps| ps.persistant[PERS_SCORE])
                .unwrap_or(0);
            let cl = &self.sv.clients[i];
            let row = StatusRow {
                num: i,
                score,
                state: cl.state,
                ping: cl.ping,
                name: &cl.name,
                lastmsg: self.sv.time.wrapping_sub(cl.last_packet_time),
                address: cl.netchan.remote_address.to_string(),
                qport: cl.netchan.qport,
                rate: cl.rate,
            };
            com_printf!("{}", row.format());
        }
        com_printf!("\n");
    }

    /// `SV_ConSay_f`: `say <text>` from the dedicated server console, sent
    /// to everyone as chat.
    ///
    /// ioq3 fix: the text is also echoed on the server console, and it is
    /// bounded to the C buffer size instead of overflowing it. The 1.32
    /// wire format (newline inside the quotes) is kept.
    fn con_say_f(&mut self) {
        if !self.server_running() {
            com_printf!("Server is not running.\n");
            return;
        }
        if self.com.args.argc() < 2 {
            return;
        }
        let text = console_say_text(&self.com.args.args());
        com_printf!("{}\n", text);
        self.sv.send_server_command(None, &format!("chat \"{text}\n\""));
    }

    /// `SV_Heartbeat_f`: send a heartbeat to the masters on the next frame.
    fn heartbeat_f(&mut self) {
        self.sv.next_heartbeat_time = -9999999;
    }

    /// `SV_Serverinfo_f`.
    fn serverinfo_f(&mut self) {
        com_printf!("Server info settings:\n");
        com_printf!("{}", format_info(&self.com.cvars.info_string(flags::SERVERINFO)));
    }

    /// `SV_Systeminfo_f`.
    ///
    /// ioq3 fix: uses the big info string, as the systeminfo configstring
    /// itself does, so long pak lists aren't cut short.
    fn systeminfo_f(&mut self) {
        com_printf!("System info settings:\n");
        com_printf!("{}", format_info(&self.com.cvars.info_string_big(flags::SYSTEMINFO)));
    }

    /// `SV_DumpUser_f`: `dumpuser <name>` prints the player's userinfo.
    fn dump_user_f(&mut self) {
        if !self.server_running() {
            com_printf!("Server is not running.\n");
            return;
        }
        if self.com.args.argc() != 2 {
            com_printf!("Usage: info <userid>\n");
            return;
        }
        let Some(cl) = self.get_player_by_name() else { return };
        com_printf!("userinfo\n");
        com_printf!("--------\n");
        com_printf!("{}", format_info(&self.sv.clients[cl].userinfo));
    }

    /// `SV_KillServer_f`.
    fn kill_server_f(&mut self) -> Q3Result<()> {
        self.shutdown("killserver", false)
    }
}

/// The slot of the first in-use client whose name matches `s`, either
/// exactly or with colour codes and unprintables removed (case-insensitive).
/// `clients` yields `(in_use, name)` per slot.
fn find_player_by_name<'a>(clients: impl Iterator<Item = (bool, &'a str)>, s: &str) -> Option<usize> {
    for (i, (in_use, name)) in clients.enumerate() {
        if !in_use {
            continue;
        }
        if eq_nocase(name, s) {
            return Some(i);
        }
        // C copies into a 64 byte buffer before cleaning
        if eq_nocase(&clean_str(&truncate(name, 64)), s) {
            return Some(i);
        }
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
enum SlotError {
    NotNumeric,
    OutOfRange(i64),
}

/// Parses a client slot number: digits only, below `maxclients`.
fn parse_slot(s: &str, maxclients: usize) -> Result<usize, SlotError> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SlotError::NotNumeric);
    }
    // an empty string is 0, like atoi; huge numbers saturate and are
    // rejected by the range check
    let n = s.bytes().fold(0i64, |acc, b| acc.saturating_mul(10).saturating_add((b - b'0') as i64));
    if n >= maxclients as i64 {
        return Err(SlotError::OutOfRange(n));
    }
    Ok(n as usize)
}

/// The text of a console `say`: `console: ` and the arguments, with one pair
/// of surrounding quotes removed, bounded like the C 1024 byte buffer.
fn console_say_text(args: &str) -> String {
    let mut p = args;
    if let Some(rest) = p.strip_prefix('"') {
        // C chops the last character, whatever it is
        let mut chars = rest.chars();
        chars.next_back();
        p = chars.as_str();
    }
    truncate(&format!("console: {p}"), MAX_STRING_CHARS)
}

/// One line of the `status` table.
struct StatusRow<'a> {
    num: usize,
    score: i32,
    state: ClientState,
    ping: i32,
    name: &'a str,
    lastmsg: i32,
    address: String,
    qport: i32,
    rate: i32,
}

impl StatusRow<'_> {
    fn format(&self) -> String {
        let mut s = format!("{:3} {:5} ", self.num, self.score);
        match self.state {
            ClientState::Connected => s.push_str("CNCT "),
            ClientState::Zombie => s.push_str("ZMBI "),
            _ => s.push_str(&format!("{:4} ", self.ping.min(9999))),
        }
        s.push_str(self.name);
        s.push_str("^7");
        let pad = 16usize.saturating_sub(print_strlen(self.name)).max(1);
        s.extend(std::iter::repeat_n(' ', pad));
        s.push_str(&format!("{:7} ", self.lastmsg));
        s.push_str(&self.address);
        let pad = 22usize.saturating_sub(self.address.chars().count());
        s.extend(std::iter::repeat_n(' ', pad));
        s.push_str(&format!("{:5} {:5}\n", self.qport, self.rate));
        s
    }
}

/// `Info_Print`: one `key value` line per pair, keys padded to 20 columns.
fn format_info(s: &str) -> String {
    let mut rest = s.strip_prefix('\\').unwrap_or(s);
    let mut out = String::new();
    while !rest.is_empty() {
        let (key, after) = match rest.split_once('\\') {
            Some((k, a)) => (k, Some(a)),
            None => (rest, None),
        };
        out.push_str(&format!("{key:<20}"));
        let Some(after) = after else {
            out.push_str("MISSING VALUE\n");
            break;
        };
        // the separator after a value is consumed, so a trailing backslash
        // simply ends the listing
        let (value, after) = after.split_once('\\').unwrap_or((after, ""));
        out.push_str(value);
        out.push('\n');
        rest = after;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_by_name_strips_colours() {
        let clients = [(true, "^1Red^7Dog"), (false, "Free"), (true, "Visor")];
        assert_eq!(find_player_by_name(clients.iter().copied(), "reddog"), Some(0));
        assert_eq!(find_player_by_name(clients.iter().copied(), "^1RED^7dog"), Some(0));
        assert_eq!(find_player_by_name(clients.iter().copied(), "visor"), Some(2));
        assert_eq!(find_player_by_name(clients.iter().copied(), "free"), None);
        assert_eq!(find_player_by_name(clients.iter().copied(), "nobody"), None);
    }

    #[test]
    fn slot_parsing() {
        assert_eq!(parse_slot("3", 8), Ok(3));
        assert_eq!(parse_slot("", 8), Ok(0));
        assert_eq!(parse_slot("8", 8), Err(SlotError::OutOfRange(8)));
        assert_eq!(parse_slot("-1", 8), Err(SlotError::NotNumeric));
        assert_eq!(parse_slot("1a", 8), Err(SlotError::NotNumeric));
        assert!(matches!(parse_slot("99999999999999999999999", 8), Err(SlotError::OutOfRange(_))));
    }

    #[test]
    fn say_text() {
        assert_eq!(console_say_text("hello there"), "console: hello there");
        assert_eq!(console_say_text("\"quoted\""), "console: quoted");
        assert_eq!(console_say_text("\""), "console: ");
        assert_eq!(console_say_text(&"x".repeat(2000)).chars().count(), MAX_STRING_CHARS - 1);
    }

    fn row<'a>(name: &'a str, state: ClientState, address: &str) -> StatusRow<'a> {
        StatusRow {
            num: 1,
            score: 12,
            state,
            ping: 50,
            name,
            lastmsg: 33,
            address: address.to_string(),
            qport: 1234,
            rate: 25000,
        }
    }

    #[test]
    fn status_row_columns() {
        let r = row("Visor", ClientState::Active, "1.2.3.4:27960").format();
        let expected = format!("  1    12   50 Visor^7{}{:7} {:<22}{:5} {:5}\n", " ".repeat(11), 33, "1.2.3.4:27960", 1234, 25000);
        assert_eq!(r, expected);
        // colour codes don't shift the following columns
        let c = row("^1Visor", ClientState::Active, "1.2.3.4:27960").format();
        assert_eq!(c.replace("^1", ""), r);
        let z = row("Visor", ClientState::Zombie, "bot").format();
        assert!(z.starts_with("  1    12 ZMBI Visor"));
        let n = row("Visor", ClientState::Connected, "bot").format();
        assert!(n.starts_with("  1    12 CNCT Visor"));
        // a long name still leaves a space before lastmsg
        let l = row("ABCDEFGHIJKLMNOPQRST", ClientState::Active, "bot").format();
        assert!(l.contains("QRST^7      33 "));
    }

    #[test]
    fn ping_capped() {
        let mut r = row("a", ClientState::Active, "bot");
        r.ping = 123456;
        assert!(r.format().starts_with("  1    12 9999 a"));
    }

    #[test]
    fn info_format() {
        assert_eq!(format_info("\\a\\1\\bb\\2"), format!("{:<20}1\n{:<20}2\n", "a", "bb"));
        assert_eq!(format_info("a\\1\\b"), format!("{:<20}1\n{:<20}MISSING VALUE\n", "a", "b"));
        assert_eq!(format_info(""), "");
        assert_eq!(format_info("\\"), "");
        let long = "k".repeat(25);
        assert_eq!(format_info(&format!("\\{long}\\v")), format!("{long}v\n"));
    }
}
