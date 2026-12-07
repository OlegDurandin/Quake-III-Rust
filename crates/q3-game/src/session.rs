//! Cross-map client sessions stored in the seven-field baseq3 cvar format.
use crate::GameImport;
use crate::game::Game;
use crate::local::{ClientConnected, ClientSession, SpectatorState};
use q3_bg::*;

#[derive(Debug, Default)]
pub struct State {}

fn write_client(g: &Game, imp: &mut dyn GameImport, client: usize) {
    let s = &g.clients[client].sess;
    imp.cvar_set(
        &format!("session{client}"),
        &format!(
            "{} {} {} {} {} {} {}",
            s.session_team,
            s.spectator_time,
            s.spectator_state as i32,
            s.spectator_client,
            s.wins,
            s.losses,
            i32::from(s.team_leader)
        ),
    );
}

pub fn g_read_session_data(g: &mut Game, imp: &mut dyn GameImport, client: usize) -> bool {
    let stored = imp.cvar_variable_string(&format!("session{client}"));
    let fields = stored
        .split_whitespace()
        .map(str::parse::<i32>)
        .collect::<Result<Vec<_>, _>>();
    let Ok(fields) = fields else {
        return false;
    };
    let &[team, time, state, target, wins, losses, leader] = fields.as_slice() else {
        return false;
    };
    if !(TEAM_FREE..=TEAM_SPECTATOR).contains(&team) || !(0..=3).contains(&state) {
        return false;
    }
    g.clients[client].sess = ClientSession {
        session_team: team,
        spectator_time: time,
        spectator_state: SpectatorState::from_i32(state),
        spectator_client: target,
        wins,
        losses,
        team_leader: leader != 0,
    };
    true
}

pub fn g_init_session_data(g: &mut Game, imp: &mut dyn GameImport, client: usize, userinfo: &str, bot: bool) {
    let mode = g.cv.g_gametype.integer;
    let team = if mode >= GT_TEAM {
        if bot && q3_shared::info::value_for_key(userinfo, "team").eq_ignore_ascii_case("red") {
            TEAM_RED
        } else if bot && q3_shared::info::value_for_key(userinfo, "team").eq_ignore_ascii_case("blue") {
            TEAM_BLUE
        } else if bot || g.cv.g_team_auto_join.integer != 0 {
            crate::client::pick_team(g, client as i32)
        } else {
            TEAM_SPECTATOR
        }
    } else if q3_shared::info::value_for_key(userinfo, "team").starts_with('s')
        || mode == GT_TOURNAMENT && g.level.num_non_spectator_clients >= 2
        || g.cv.g_max_game_clients.integer > 0
            && g.level.num_non_spectator_clients >= g.cv.g_max_game_clients.integer as usize
    {
        TEAM_SPECTATOR
    } else {
        TEAM_FREE
    };
    g.clients[client].sess = ClientSession {
        session_team: team,
        spectator_time: g.level.time,
        spectator_state: SpectatorState::Free,
        ..Default::default()
    };
    write_client(g, imp, client);
}

pub fn g_init_world_session(g: &mut Game, imp: &mut dyn GameImport) {
    g.level.new_session = g.cv.g_gametype.integer != imp.cvar_variable_integer_value("session");
}

pub fn g_write_session_data(g: &mut Game, imp: &mut dyn GameImport) {
    imp.cvar_set("session", &g.cv.g_gametype.integer.to_string());
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected == ClientConnected::Connected {
            write_client(g, imp, i);
        }
    }
}
