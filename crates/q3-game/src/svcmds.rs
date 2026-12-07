//! Commands that can be executed by the server console, but not remote
//! clients, and IP filtering (port of `code/game/g_svcmds.c`).
//!
//! # Packet filtering
//!
//! Addresses are added or removed from the filter list with
//! `addip <ip>` / `removeip <ip>`. The address is in dot format, and `*`
//! matches any value, so an entire class C network is `addip 192.246.40.*`.
//! `removeip` only removes an address specified exactly the same way.
//! `listip` prints the current list (the `g_banIPs` cvar).
//!
//! `g_filterBan 1` (the default) rejects matching addresses; `0` admits
//! only matching addresses (a private game).
//!
//! Bans persist in the `g_banIPs` cvar, so `MAX_CVAR_VALUE_STRING` limits
//! them to around 20 masks.

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use q3_bg::*;
use q3_shared::ExecWhen;
use q3_shared::MAX_CVAR_VALUE_STRING;

use crate::game::Game;
use crate::local::ClientConnected;
use crate::main::g_printf;
use crate::{GameImport, Q3Result};

/// `ipFilter_t`. `mask` and `compare` hold the four address bytes in
/// memory order (`*(unsigned *)b` on a little-endian machine).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IpFilter {
    pub mask: u32,
    pub compare: u32,
}

/// `MAX_IPFILTERS`.
pub const MAX_IPFILTERS: usize = 1024;

/// g_svcmds.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `ipFilters[0..numIPFilters]`.
    pub ip_filters: Vec<IpFilter>,
}

/// C `atoi` of a string of decimal digits stored into a `byte`.
fn digits_to_byte(num: &[u8]) -> u8 {
    num.iter().fold(0i32, |v, &c| v.wrapping_mul(10).wrapping_add(i32::from(c - b'0'))) as u8
}

/// `StringToFilter`.
fn string_to_filter(imp: &mut dyn GameImport, s: &str) -> Option<IpFilter> {
    let bytes = s.as_bytes();
    let mut p = 0;
    let mut b = [0u8; 4];
    let mut m = [0u8; 4];
    let at = |p: usize| bytes.get(p).copied().unwrap_or(0);

    for i in 0..4 {
        if !at(p).is_ascii_digit() {
            if at(p) == b'*' {
                // 'match any': b[i] and m[i] to 0
                p += 1;
                if at(p) == 0 {
                    break;
                }
                p += 1;
                continue;
            }
            g_printf(imp, &format!("Bad filter address: {}\n", &s[p.min(s.len())..]));
            return None;
        }

        let start = p;
        while at(p).is_ascii_digit() {
            p += 1;
        }
        b[i] = digits_to_byte(&bytes[start..p]);
        m[i] = 255;

        if at(p) == 0 {
            break;
        }
        p += 1;
    }

    Some(IpFilter {
        mask: u32::from_le_bytes(m),
        compare: u32::from_le_bytes(b),
    })
}

/// `UpdateIPBans`.
fn update_ip_bans(g: &Game, imp: &mut dyn GameImport) {
    let mut iplist_final = String::new();
    for f in &g.svcmds.ip_filters {
        if f.compare == 0xffff_ffff {
            continue;
        }

        let b = f.compare.to_le_bytes();
        let m = f.mask.to_le_bytes();
        let mut ip = String::new();
        for j in 0..4 {
            if m[j] != 255 {
                ip.push('*');
            } else {
                ip.push_str(&b[j].to_string());
            }
            ip.push(if j < 3 { '.' } else { ' ' });
        }
        if iplist_final.len() + ip.len() < MAX_CVAR_VALUE_STRING {
            iplist_final.push_str(&ip);
        } else {
            imp.print("g_banIPs overflowed at MAX_CVAR_VALUE_STRING\n");
            break;
        }
    }

    imp.cvar_set("g_banIPs", &iplist_final);
}

/// `G_FilterPacket`: true if a client from address `from` (`"a.b.c.d"`,
/// optionally `:port`) must be rejected.
pub fn g_filter_packet(g: &Game, from: &str) -> bool {
    let bytes = from.as_bytes();
    let at = |p: usize| bytes.get(p).copied().unwrap_or(0);
    // ioq3 fix: start from zeroed bytes; C reads uninitialized ones for
    // addresses with fewer than four parts
    let mut m = [0u8; 4];
    let mut i = 0;
    let mut p = 0;
    while at(p) != 0 && i < 4 {
        m[i] = 0;
        while at(p).is_ascii_digit() {
            m[i] = m[i].wrapping_mul(10).wrapping_add(at(p) - b'0');
            p += 1;
        }
        if at(p) == 0 || at(p) == b':' {
            break;
        }
        i += 1;
        p += 1;
    }

    let input = u32::from_le_bytes(m);
    for f in &g.svcmds.ip_filters {
        if input & f.mask == f.compare {
            return g.cv.g_filter_ban.integer != 0;
        }
    }

    g.cv.g_filter_ban.integer == 0
}

/// `AddIP`.
fn add_ip(g: &mut Game, imp: &mut dyn GameImport, s: &str) {
    let filters = &mut g.svcmds.ip_filters;
    let i = match filters.iter().position(|f| f.compare == 0xffff_ffff) {
        Some(i) => i, // free spot
        None => {
            if filters.len() == MAX_IPFILTERS {
                g_printf(imp, "IP filter list is full\n");
                return;
            }
            filters.push(IpFilter::default());
            filters.len() - 1
        }
    };

    g.svcmds.ip_filters[i] = string_to_filter(imp, s).unwrap_or(IpFilter {
        mask: g.svcmds.ip_filters[i].mask,
        compare: 0xffff_ffff,
    });

    update_ip_bans(g, imp);
}

/// `G_ProcessIPBans`: add every space separated mask of `g_banIPs`.
///
/// As in C, only masks followed by a space are added (`UpdateIPBans`
/// writes one after each), and the filters already in the list stay.
pub fn g_process_ip_bans(g: &mut Game, imp: &mut dyn GameImport) {
    // C walks g_banIPs.string itself, which AddIP -> UpdateIPBans ->
    // trap_Cvar_Set doesn't change until the next trap_Cvar_Update
    let list = g.cv.g_ban_ips.string.clone();
    let mut t = list.as_str();
    while !t.is_empty() {
        let Some(sp) = t.find(' ') else { break };
        let (ip, rest) = t.split_at(sp);
        let rest = rest.trim_start_matches(' ');
        if !ip.is_empty() {
            add_ip(g, imp, ip);
        }
        t = rest;
    }
}

/// `Svcmd_AddIP_f`.
pub fn svcmd_add_ip_f(g: &mut Game, imp: &mut dyn GameImport) {
    if imp.argc() < 2 {
        // ioq3 fix: usage text
        g_printf(imp, "Usage: addip <ip-mask>\n");
        return;
    }

    let s = imp.argv(1);
    add_ip(g, imp, &s);
}

/// `Svcmd_RemoveIP_f`.
pub fn svcmd_remove_ip_f(g: &mut Game, imp: &mut dyn GameImport) {
    if imp.argc() < 2 {
        // ioq3 fix: usage text
        g_printf(imp, "Usage: removeip <ip-mask>\n");
        return;
    }

    let s = imp.argv(1);

    let Some(f) = string_to_filter(imp, &s) else {
        return;
    };

    if let Some(i) = g.svcmds.ip_filters.iter().position(|x| *x == f) {
        g.svcmds.ip_filters[i].compare = 0xffff_ffff;
        g_printf(imp, "Removed.\n");
        update_ip_bans(g, imp);
        return;
    }

    g_printf(imp, &format!("Didn't find {s}.\n"));
}

/// `Svcmd_EntityList_f`.
///
/// ioq3 fix: also lists entity 0.
pub fn svcmd_entity_list_f(g: &Game, imp: &mut dyn GameImport) {
    for e in 0..g.level.num_entities {
        if !g.ents[e].inuse {
            continue;
        }
        g_printf(imp, &format!("{e:3}:"));
        let e_type = imp.gentity(e).s.e_type;
        let name = match e_type {
            ET_GENERAL => "ET_GENERAL          ".to_owned(),
            ET_PLAYER => "ET_PLAYER           ".to_owned(),
            ET_ITEM => "ET_ITEM             ".to_owned(),
            ET_MISSILE => "ET_MISSILE          ".to_owned(),
            ET_MOVER => "ET_MOVER            ".to_owned(),
            ET_BEAM => "ET_BEAM             ".to_owned(),
            ET_PORTAL => "ET_PORTAL           ".to_owned(),
            ET_SPEAKER => "ET_SPEAKER          ".to_owned(),
            ET_PUSH_TRIGGER => "ET_PUSH_TRIGGER     ".to_owned(),
            ET_TELEPORT_TRIGGER => "ET_TELEPORT_TRIGGER ".to_owned(),
            ET_INVISIBLE => "ET_INVISIBLE        ".to_owned(),
            ET_GRAPPLE => "ET_GRAPPLE          ".to_owned(),
            t => format!("{t:3}                 "),
        };
        g_printf(imp, &name);
        if !g.ents[e].classname.is_empty() {
            g_printf(imp, &g.ents[e].classname);
        }
        g_printf(imp, "\n");
    }
}

/// `ClientForString`: a client slot number or an exact (case-insensitive)
/// name.
pub fn client_for_string(g: &Game, imp: &mut dyn GameImport, s: &str) -> Option<usize> {
    // numeric values are just slot numbers
    if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let idnum = q3_shared::strings::atoi(s);
        if idnum < 0 || idnum as usize >= g.level.maxclients {
            imp.print(&format!("Bad client slot: {idnum}\n"));
            return None;
        }

        let cl = idnum as usize;
        if g.clients[cl].pers.connected == ClientConnected::Disconnected {
            g_printf(imp, &format!("Client {idnum} is not connected\n"));
            return None;
        }
        return Some(cl);
    }

    // check for a name match
    for i in 0..g.level.maxclients {
        let cl = &g.clients[i];
        if cl.pers.connected == ClientConnected::Disconnected {
            continue;
        }
        if cl.pers.netname.eq_ignore_ascii_case(s) {
            return Some(i);
        }
    }

    g_printf(imp, &format!("User {s} is not on the server\n"));
    None
}

/// `Svcmd_ForceTeam_f`: `forceteam <player> <team>`.
pub fn svcmd_force_team_f(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // ioq3 fix: usage instead of an empty lookup
    if imp.argc() < 3 {
        g_printf(imp, "Usage: forceteam <player> <team>\n");
        return Ok(());
    }

    // find the player
    let s = imp.argv(1);
    let Some(cl) = client_for_string(g, imp, &s) else {
        return Ok(());
    };

    // set the team
    let s = imp.argv(2);
    crate::cmds::set_team(g, imp, cl, &s)
}

/// `ConsoleCommand`: true if the game handled the command.
pub fn console_command(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<bool> {
    let cmd = imp.argv(0);

    if cmd.eq_ignore_ascii_case("entitylist") {
        svcmd_entity_list_f(g, imp);
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("forceteam") {
        svcmd_force_team_f(g, imp)?;
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("game_memory") {
        crate::mem::svcmd_game_mem_f(g, imp);
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("addbot") {
        crate::bot::svcmd_add_bot_f(g, imp)?;
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("botlist") {
        crate::bot::svcmd_bot_list_f(g, imp);
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("abort_podium") {
        crate::arenas::svcmd_abort_podium_f(g, imp);
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("addip") {
        svcmd_add_ip_f(g, imp);
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("removeip") {
        svcmd_remove_ip_f(g, imp);
        return Ok(true);
    }

    if cmd.eq_ignore_ascii_case("listip") {
        imp.send_console_command(ExecWhen::Now, "g_banIPs\n");
        return Ok(true);
    }

    if g.cv.g_dedicated.integer != 0 {
        if cmd.eq_ignore_ascii_case("say") {
            // ioq3 fix: end the print with a newline
            let text = crate::cmds::concat_args(imp, 1);
            imp.send_server_command(None, &format!("print \"server: {text}\n\""));
            return Ok(true);
        }
        // everything else will also be printed as a say command
        let text = crate::cmds::concat_args(imp, 0);
        imp.send_server_command(None, &format!("print \"server: {text}\n\""));
        return Ok(true);
    }

    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_bytes() {
        let mut g = Game::new();
        g.svcmds.ip_filters.push(IpFilter {
            mask: u32::from_le_bytes([255, 255, 255, 0]),
            compare: u32::from_le_bytes([192, 168, 1, 0]),
        });
        g.cv.g_filter_ban.integer = 1;
        assert!(g_filter_packet(&g, "192.168.1.77:27960"));
        assert!(!g_filter_packet(&g, "192.168.2.77:27960"));
        g.cv.g_filter_ban.integer = 0;
        assert!(!g_filter_packet(&g, "192.168.1.77"));
        assert!(g_filter_packet(&g, "10.0.0.1"));
    }
}
