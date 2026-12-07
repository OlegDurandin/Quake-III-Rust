//! Session data: the only client data that stays persistant across level
//! loads and tournament restarts (port of `code/game/g_session.c`).
//!
//! Stored in the `session` and `session<N>` cvars in the retail seven-field
//! format, so sessions survive a switch between this module and the QVM.

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use q3_bg::*;
use q3_shared::info::value_for_key;

use crate::GameImport;
use crate::game::Game;
use crate::local::{ClientConnected, SpectatorState};
use crate::main::g_printf;

/// g_session.c has no statics.
#[derive(Debug, Default)]
pub struct State {}

/// `G_WriteClientSessionData`: called on game shutdown.
pub fn g_write_client_session_data(g: &Game, imp: &mut dyn GameImport, client: usize) {
    let sess = &g.clients[client].sess;
    let s = format!(
        "{} {} {} {} {} {} {}",
        sess.session_team,
        sess.spectator_time,
        sess.spectator_state as i32,
        sess.spectator_client,
        sess.wins,
        sess.losses,
        i32::from(sess.team_leader)
    );
    let var = format!("session{client}");
    imp.cvar_set(&var, &s);
}

/// C `sscanf( s, "%i %i ...", ... )` for one `%i`: skips white space, then
/// reads an optionally signed decimal, `0x` hex or `0` octal integer.
/// Returns the value and the rest of the string, or `None` on a matching
/// failure (which ends the scan in C).
fn scan_int(s: &str) -> Option<(i32, &str)> {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let b = s.as_bytes();
    let mut i = 0;
    let neg = match b.first() {
        Some(b'-') => {
            i += 1;
            true
        }
        Some(b'+') => {
            i += 1;
            false
        }
        _ => false,
    };
    let (radix, start) = if b.get(i) == Some(&b'0') && matches!(b.get(i + 1), Some(b'x' | b'X')) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit) {
        (16, i + 2)
    } else if b.get(i) == Some(&b'0') {
        (8, i)
    } else {
        (10, i)
    };
    let mut end = start;
    let mut v: i64 = 0;
    while let Some(d) = b.get(end).and_then(|&c| (c as char).to_digit(radix)) {
        v = v.wrapping_mul(i64::from(radix)).wrapping_add(i64::from(d));
        end += 1;
    }
    if end == start {
        return None;
    }
    let v = if neg { v.wrapping_neg() } else { v };
    Some((v as i32, &s[end..]))
}

/// `G_ReadSessionData`: called on a reconnect.
///
/// As with `sscanf`, the fields after a malformed one keep their old
/// values (the three C locals that would be left uninitialized read as 0).
pub fn g_read_session_data(g: &mut Game, imp: &mut dyn GameImport, client: usize) {
    let var = format!("session{client}");
    let s = imp.cvar_variable_string(&var);

    let mut session_team = 0;
    let mut spectator_state = 0;
    let mut team_leader = 0;
    {
        let sess = &mut g.clients[client].sess;
        let mut fields: [&mut i32; 7] = [
            &mut session_team,
            &mut sess.spectator_time,
            &mut spectator_state,
            &mut sess.spectator_client,
            &mut sess.wins,
            &mut sess.losses,
            &mut team_leader,
        ];
        let mut rest = s.as_str();
        for f in fields.iter_mut() {
            let Some((v, r)) = scan_int(rest) else { break };
            **f = v;
            rest = r;
        }
    }

    let sess = &mut g.clients[client].sess;
    sess.session_team = session_team;
    sess.spectator_state = SpectatorState::from_i32(spectator_state);
    sess.team_leader = team_leader != 0;
}

/// `G_InitSessionData`: called on a first-time connect.
pub fn g_init_session_data(g: &mut Game, imp: &mut dyn GameImport, client: usize, userinfo: &str) {
    // initial team determination
    if g.cv.g_gametype.integer >= GT_TEAM {
        if g.cv.g_team_auto_join.integer != 0 {
            g.clients[client].sess.session_team = crate::client::pick_team(g, -1);
            crate::cmds::broadcast_team_change(g, imp, client, -1);
        } else {
            // always spawn as spectator in team games
            g.clients[client].sess.session_team = TEAM_SPECTATOR;
        }
    } else {
        let value = value_for_key(userinfo, "team");
        if value.starts_with('s') {
            // a willing spectator, not a waiting-in-line
            g.clients[client].sess.session_team = TEAM_SPECTATOR;
        } else {
            g.clients[client].sess.session_team = match g.cv.g_gametype.integer {
                GT_TOURNAMENT => {
                    // if the game is full, go into a waiting mode
                    if g.level.num_non_spectator_clients >= 2 {
                        TEAM_SPECTATOR
                    } else {
                        TEAM_FREE
                    }
                }
                // GT_FFA, GT_SINGLE_PLAYER and default
                _ => {
                    if g.cv.g_max_game_clients.integer > 0
                        && g.level.num_non_spectator_clients as i32 >= g.cv.g_max_game_clients.integer
                    {
                        TEAM_SPECTATOR
                    } else {
                        TEAM_FREE
                    }
                }
            };
        }
    }

    let sess = &mut g.clients[client].sess;
    sess.spectator_state = SpectatorState::Free;
    sess.spectator_time = g.level.time;

    g_write_client_session_data(g, imp, client);
}

/// `G_InitWorldSession`.
pub fn g_init_world_session(g: &mut Game, imp: &mut dyn GameImport) {
    let s = imp.cvar_variable_string("session");
    let gt = q3_shared::strings::atoi(&s);

    // if the gametype changed since the last session, don't use any
    // client sessions
    if g.cv.g_gametype.integer != gt {
        g.level.new_session = true;
        g_printf(imp, "Gametype changed, clearing session data.\n");
    }
}

/// `G_WriteSessionData`.
pub fn g_write_session_data(g: &mut Game, imp: &mut dyn GameImport) {
    imp.cvar_set("session", &g.cv.g_gametype.integer.to_string());

    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected == ClientConnected::Connected {
            g_write_client_session_data(g, imp, i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::scan_int;

    #[test]
    fn sscanf_i() {
        assert_eq!(scan_int(" 12 x"), Some((12, " x")));
        assert_eq!(scan_int("-3"), Some((-3, "")));
        assert_eq!(scan_int("0x1f"), Some((31, "")));
        assert_eq!(scan_int("010"), Some((8, "")));
        assert_eq!(scan_int("0"), Some((0, "")));
        assert_eq!(scan_int("abc"), None);
        assert_eq!(scan_int(""), None);
    }
}
