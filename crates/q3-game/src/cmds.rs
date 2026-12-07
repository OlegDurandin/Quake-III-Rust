//! Client commands (port of `code/game/g_cmds.c`).

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_cmds.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `DeathmatchScoreboardMessage`.
pub fn deathmatch_scoreboard_message(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    use q3_bg::*;
    let mut entries = String::new();
    let mut count = 0;
    for &i in &g.level.sorted_clients[..g.level.num_connected_clients] {
        let c = &g.clients[i];
        let ps = imp.player_state(i);
        let p = &ps.persistant;
        let ping = if c.pers.connected == crate::local::ClientConnected::Connecting {
            -1
        } else {
            ps.ping.min(999)
        };
        let accuracy = (100 * c.accuracy_hits).checked_div(c.accuracy_shots).unwrap_or(0);
        let perfect = i32::from(p[PERS_RANK] == 0 && p[PERS_KILLED] == 0);
        let row = format!(
            " {i} {} {ping} {} 0 {} {accuracy} {} {} {} {} {} {perfect} {}",
            p[PERS_SCORE],
            (g.level.time - c.pers.enter_time) / 60000,
            imp.gentity(i).s.powerups,
            p[PERS_IMPRESSIVE_COUNT],
            p[PERS_EXCELLENT_COUNT],
            p[PERS_GAUNTLET_FRAG_COUNT],
            p[PERS_DEFEND_COUNT],
            p[PERS_ASSIST_COUNT],
            p[PERS_CAPTURES]
        );
        if entries.len() + row.len() > 980 {
            break;
        }
        entries.push_str(&row);
        count += 1;
    }
    imp.send_server_command(
        Some(ent),
        &format!(
            "scores {count} {} {}{entries}",
            g.level.team_scores[TEAM_RED as usize], g.level.team_scores[TEAM_BLUE as usize]
        ),
    );
}

/// `Cmd_Score_f`: request current scoreboard information.
pub fn cmd_score_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    deathmatch_scoreboard_message(g, imp, ent);
}

/// `ConcatArgs`: the arguments from `start` on, joined by spaces.
pub fn concat_args(imp: &mut dyn GameImport, start: usize) -> String {
    let c = imp.argc();
    let mut line = String::new();
    for i in start..c {
        line.push_str(&imp.argv(i));
        if i != c - 1 {
            line.push(' ');
        }
    }
    line
}

/// `BroadcastTeamChange`.
pub fn broadcast_team_change(g: &Game, imp: &mut dyn GameImport, client: usize, old_team: i32) {
    use q3_bg::*;
    let who = &g.clients[client];
    let message = match who.sess.session_team {
        TEAM_RED => "joined the red team",
        TEAM_BLUE => "joined the blue team",
        TEAM_SPECTATOR if old_team != TEAM_SPECTATOR => "joined the spectators",
        TEAM_FREE if old_team != TEAM_FREE => "joined the battle",
        _ => return,
    };
    imp.send_server_command(None, &format!("cp \"{}^7 {message}\"", who.pers.netname));
}

/// `SetTeam`.
pub fn set_team(g: &mut Game, imp: &mut dyn GameImport, ent: usize, s: &str) -> Q3Result<()> {
    use q3_bg::*;

    let team = match s.to_ascii_lowercase().as_str() {
        "red" | "r" if g.cv.g_gametype.integer >= GT_TEAM => TEAM_RED,
        "blue" | "b" if g.cv.g_gametype.integer >= GT_TEAM => TEAM_BLUE,
        "spectator" | "s" => TEAM_SPECTATOR,
        _ if g.cv.g_gametype.integer < GT_TEAM => TEAM_FREE,
        _ => crate::client::pick_team(g, ent as i32),
    };
    let old = g.clients[ent].sess.session_team;
    if team == TEAM_SPECTATOR && team == old {
        stop_following(g, imp, ent);
        return Ok(());
    }
    if team == old {
        return Ok(());
    }
    if matches!(team, TEAM_RED | TEAM_BLUE)
        && g.cv.g_team_force_balance.integer != 0
        && crate::client::team_count(g, ent as i32, team)
            > crate::client::team_count(g, ent as i32, crate::team::other_team(team))
    {
        imp.send_server_command(Some(ent), "cp \"Team has too many players.\"");
        return Ok(());
    }
    if team == TEAM_FREE
        && old == TEAM_SPECTATOR
        && (g.cv.g_gametype.integer == GT_TOURNAMENT && g.level.num_non_spectator_clients >= 2
            || g.cv.g_max_game_clients.integer > 0
                && g.level.num_non_spectator_clients >= g.cv.g_max_game_clients.integer as usize)
    {
        return Ok(());
    }
    if team == TEAM_SPECTATOR {
        g.clients[ent].sess.spectator_time = g.level.time;
    }
    if old != TEAM_SPECTATOR && g.ents[ent].health > 0 {
        crate::combat::player_die(g, imp, ent, ent, ent, 100000, MOD_SUICIDE)?;
    }
    g.clients[ent].sess.session_team = team;
    g.clients[ent].sess.spectator_state = if team == TEAM_SPECTATOR {
        crate::local::SpectatorState::Free
    } else {
        crate::local::SpectatorState::Not
    };
    g.clients[ent].sess.team_leader = false;
    for t in [old, team] {
        if matches!(t, TEAM_RED | TEAM_BLUE) {
            crate::main::check_team_leader(g, imp, t)?;
        }
    }
    g.clients[ent].pers.team_state.state = crate::local::PlayerTeamStateState::Begin;
    broadcast_team_change(g, imp, ent, old);
    crate::client::client_userinfo_changed(g, imp, ent)?;
    crate::client::client_begin(g, imp, ent)
}

/// `StopFollowing`: if the client being followed leaves the game, or you
/// just want to drop to free floating spectator mode.
pub fn stop_following(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    g.clients[ent].sess.spectator_state = crate::local::SpectatorState::Free;
    g.clients[ent].sess.spectator_client = 0;
    let ps = imp.player_state_mut(ent);
    ps.pm_type = q3_bg::PM_SPECTATOR;
    ps.persistant[q3_bg::PERS_TEAM] = q3_bg::TEAM_SPECTATOR;
    ps.pm_flags &= !q3_bg::PMF_FOLLOW;
    ps.client_num = ent as i32;
}

fn follow(g: &mut Game, imp: &mut dyn GameImport, ent: usize, target: usize) -> Q3Result<()> {
    if ent == target
        || g.clients[target].sess.session_team == q3_bg::TEAM_SPECTATOR
        || g.clients[target].pers.connected != crate::local::ClientConnected::Connected
    {
        return Ok(());
    }
    if g.clients[ent].sess.session_team != q3_bg::TEAM_SPECTATOR {
        set_team(g, imp, ent, "spectator")?;
    }
    g.clients[ent].sess.spectator_state = crate::local::SpectatorState::Follow;
    g.clients[ent].sess.spectator_client = target as i32;
    Ok(())
}

pub fn cmd_follow_cycle_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize, dir: i32) -> Q3Result<()> {
    let count = g.level.maxclients as i32;
    let start = g.clients[ent].sess.spectator_client;
    for offset in 1..=count {
        let i = (start + offset * dir).rem_euclid(count) as usize;
        if i != ent
            && g.clients[i].pers.connected == crate::local::ClientConnected::Connected
            && g.clients[i].sess.session_team != q3_bg::TEAM_SPECTATOR
        {
            return follow(g, imp, ent, i);
        }
    }
    Ok(())
}

fn vote_target(g: &Game, value: &str) -> Option<usize> {
    (0..g.level.maxclients).find(|&i| {
        g.clients[i].pers.connected == crate::local::ClientConnected::Connected
            && (value.parse::<usize>() == Ok(i) || g.clients[i].pers.netname.eq_ignore_ascii_case(value))
    })
}

fn vote_command(g: &Game, imp: &mut dyn GameImport) -> Option<String> {
    use q3_bg::*;
    let command = imp.argv(1).to_ascii_lowercase();
    let value = imp.argv(2);
    match command.as_str() {
        "map_restart" if value.is_empty() => Some(command),
        "nextmap" if !imp.cvar_variable_string("nextmap").is_empty() => Some("vstr nextmap".into()),
        "map" if !value.is_empty() && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_/".contains(&c)) => {
            let rotation = imp.cvar_variable_string("nextmap");
            Some(if rotation.is_empty() {
                format!("map {value}")
            } else {
                format!("map {value}; set nextmap \"{rotation}\"")
            })
        }
        "kick" | "clientkick" => vote_target(g, &value).map(|i| format!("clientkick {i}")),
        "g_gametype" | "map_restart" | "g_dowarmup" | "timelimit" | "fraglimit" => {
            let n = value.parse::<u32>().ok()?;
            if command == "g_gametype" && !matches!(n as i32, GT_FFA | GT_TOURNAMENT | GT_TEAM | GT_CTF) {
                return None;
            }
            Some(format!("{command} {n}"))
        }
        _ => None,
    }
}

fn handle_vote(g: &mut Game, imp: &mut dyn GameImport, ent: usize, team_only: bool, call: bool) {
    use q3_bg::*;
    let team = g.clients[ent].sess.session_team;
    if team == TEAM_SPECTATOR || team_only && !matches!(team, TEAM_RED | TEAM_BLUE) || g.level.intermissiontime != 0 {
        return;
    }
    let offset = usize::from(team == TEAM_BLUE);
    let (active, bit, cs_time, cs_string, cs_yes, cs_no) = if team_only {
        (
            g.level.team_vote_time[offset],
            EF_TEAMVOTED,
            CS_TEAMVOTE_TIME + offset,
            CS_TEAMVOTE_STRING + offset,
            CS_TEAMVOTE_YES + offset,
            CS_TEAMVOTE_NO + offset,
        )
    } else {
        (
            g.level.vote_time,
            EF_VOTED,
            CS_VOTE_TIME,
            CS_VOTE_STRING,
            CS_VOTE_YES,
            CS_VOTE_NO,
        )
    };
    if call {
        let called = if team_only {
            g.clients[ent].pers.team_vote_count
        } else {
            g.clients[ent].pers.vote_count
        };
        if active != 0 || g.cv.g_allow_vote.integer == 0 || called >= crate::local::MAX_VOTE_COUNT {
            return;
        }
        let cmd = if team_only {
            if !imp.argv(1).eq_ignore_ascii_case("leader") {
                return;
            }
            let value = imp.argv(2);
            let Some(target) = (if value.is_empty() {
                Some(ent)
            } else {
                vote_target(g, &value)
            }) else {
                return;
            };
            if g.clients[target].sess.session_team != team {
                return;
            }
            format!("leader {target}")
        } else {
            let Some(cmd) = vote_command(g, imp) else {
                imp.send_server_command(Some(ent), "print \"Invalid vote string.\\n\"");
                return;
            };
            cmd
        };
        let time = g.level.time.max(1);
        if team_only {
            g.level.team_vote_string[offset] = cmd.clone();
            g.level.team_vote_time[offset] = time;
            g.level.team_vote_yes[offset] = 1;
            g.level.team_vote_no[offset] = 0;
            g.clients[ent].pers.team_vote_count += 1;
        } else {
            if g.level.vote_execute_time != 0 {
                imp.send_console_command(q3_shared::ExecWhen::Append, &format!("{}\n", g.level.vote_string));
                g.level.vote_execute_time = 0;
            }
            g.level.vote_string = cmd.clone();
            g.level.vote_display_string = cmd.clone();
            g.level.vote_time = time;
            g.level.vote_yes = 1;
            g.level.vote_no = 0;
            g.clients[ent].pers.vote_count += 1;
        }
        for i in 0..g.level.maxclients {
            if !team_only || g.clients[i].sess.session_team == team {
                imp.player_state_mut(i).e_flags &= !bit;
            }
        }
        imp.set_configstring(cs_time, &time.to_string());
        imp.set_configstring(cs_string, &cmd);
        imp.set_configstring(cs_yes, "1");
        imp.set_configstring(cs_no, "0");
    } else {
        if active == 0 || imp.player_state(ent).e_flags & bit != 0 {
            return;
        }
        let yes = matches!(imp.argv(1).to_ascii_lowercase().as_str(), "yes" | "y" | "1");
        let count = match (team_only, yes) {
            (true, true) => &mut g.level.team_vote_yes[offset],
            (true, false) => &mut g.level.team_vote_no[offset],
            (false, true) => &mut g.level.vote_yes,
            (false, false) => &mut g.level.vote_no,
        };
        *count += 1;
        imp.set_configstring(if yes { cs_yes } else { cs_no }, &count.to_string());
    }
    imp.player_state_mut(ent).e_flags |= bit;
}

/// `ClientCommand`.
pub fn client_command(g: &mut Game, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
    match imp.argv(0).to_ascii_lowercase().as_str() {
        "follow" if imp.argc() == 2 => {
            if let Some(i) = vote_target(g, &imp.argv(1)) {
                follow(g, imp, client, i)?;
            }
        }
        "follow" if g.clients[client].sess.spectator_state == crate::local::SpectatorState::Follow => {
            stop_following(g, imp, client)
        }
        "follownext" => cmd_follow_cycle_f(g, imp, client, 1)?,
        "followprev" => cmd_follow_cycle_f(g, imp, client, -1)?,
        "callvote" => handle_vote(g, imp, client, false, true),
        "vote" => handle_vote(g, imp, client, false, false),
        "callteamvote" => handle_vote(g, imp, client, true, true),
        "teamvote" => handle_vote(g, imp, client, true, false),
        "team" if imp.argc() == 2 => {
            let arg = imp.argv(1);
            set_team(g, imp, client, &arg)?;
        }
        "setviewpos" if imp.argc() == 5 && g.cv.g_cheats.integer != 0 && g.ents[client].health > 0 => {
            let mut coords = [0.; 4];
            for (i, v) in coords.iter_mut().enumerate() {
                let Ok(n) = imp.argv(i + 1).parse::<f32>() else {
                    return Ok(());
                };
                if !n.is_finite() {
                    return Ok(());
                }
                *v = n;
            }
            let [x, y, z, yaw] = coords;
            use q3_shared::math::Vec3;
            crate::misc::teleport_player(g, imp, client, Vec3([x, y, z]), Vec3([0., yaw, 0.]))?;
        }
        "score" => cmd_score_f(g, imp, client),
        "say" | "say_team" | "tell" => {
            let command = imp.argv(0).to_ascii_lowercase();
            let start = if command == "tell" { 2 } else { 1 };
            let text: String = concat_args(imp, start)
                .chars()
                .filter(|c| !c.is_control() && *c != '"')
                .take(150)
                .collect();
            let name = &g.clients[client].pers.netname;
            if command == "tell" {
                if let Some(target) = vote_target(g, &imp.argv(1)) {
                    let msg = format!("chat \"[{name}^7]: ^6{text}\"");
                    imp.send_server_command(Some(target), &msg);
                    if target != client {
                        imp.send_server_command(Some(client), &msg);
                    }
                }
            } else if command == "say_team" && g.cv.g_gametype.integer >= q3_bg::GT_TEAM {
                let location =
                    crate::team::team_get_location(g, imp, client).and_then(|i| g.ents[i].message.as_deref());
                let loc = location.map_or(String::new(), |s| format!(" ({s})"));
                let msg = format!("tchat \"({name}^7){loc}: ^5{text}\"");
                crate::main::print_team(g, imp, g.clients[client].sess.session_team, &msg);
            } else {
                imp.send_server_command(None, &format!("chat \"{name}^7: ^2{text}\""));
            }
        }
        "kill" if g.ents[client].health > 0 && g.level.intermissiontime == 0 => {
            crate::combat::g_damage(
                g,
                imp,
                client,
                Some(client),
                Some(client),
                None,
                None,
                100000,
                crate::local::DAMAGE_NO_PROTECTION,
                q3_bg::MOD_SUICIDE,
            )?;
        }
        _ => {}
    }
    Ok(())
}
