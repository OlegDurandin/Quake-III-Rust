//! Client commands (port of `code/game/g_cmds.c`).
//!
//! Retail baseq3 build. ioq3 compiles the voice chat commands (`vsay`,
//! `vsay_team`, `vtell`, `vosay`, `vosay_team`, `votell`, `vtaunt`:
//! `G_VoiceTo`, `G_Voice`, `Cmd_Voice_f`, `Cmd_VoiceTell_f`,
//! `Cmd_VoiceTaunt_f`) only for `MISSIONPACK`, because the baseq3 cgame
//! doesn't handle the `vchat` / `vtchat` / `vtell` server commands they
//! send; they are left out here the same way, so the commands reach the
//! "unknown cmd" reply.

// C-faithful index loops over level.clients / entity slots.
#![allow(clippy::needless_range_loop)]

use q3_bg::*;
use q3_shared::game::SVF_BOT;
use q3_shared::state::Trace;
use q3_shared::strings::{atof, atoi, clean_str, truncate};
use q3_shared::{ExecWhen, MAX_STRING_CHARS, MAX_WEAPONS};

use crate::game::Game;
use crate::local::{
    ClientConnected, FL_GODMODE, FL_NOTARGET, MAX_NETNAME, MAX_VOTE_COUNT, PlayerTeamStateState, SpectatorState,
};
use crate::{GameImport, Q3Result};

/// g_cmds.c statics (none).
#[derive(Debug, Default)]
pub struct State {}

/// `SAY_ALL`.
pub const SAY_ALL: i32 = 0;
/// `SAY_TEAM`.
pub const SAY_TEAM: i32 = 1;
/// `SAY_TELL`.
pub const SAY_TELL: i32 = 2;

/// `MAX_SAY_TEXT`.
const MAX_SAY_TEXT: usize = 150;

/// `EC`: the escape character the cgame uses to find the end of a chat
/// name.
const EC: char = '\x19';

/// `COLOR_WHITE`, `COLOR_GREEN`, `COLOR_CYAN`, `COLOR_MAGENTA`.
const COLOR_WHITE: char = '7';
const COLOR_GREEN: char = '2';
const COLOR_CYAN: char = '5';
const COLOR_MAGENTA: char = '6';

/// `Q_strncpyz` into a buffer of `size` bytes: at most `size - 1`
/// characters.
fn strncpyz(s: &str, size: usize) -> String {
    truncate(s, size - 1).to_owned()
}

/// `DeathmatchScoreboardMessage`.
///
/// ioq3 fixes: bots get no scoreboard (they don't parse it), and the
/// entries are limited to the 1000 bytes of the buffer (retail checked
/// against 1024 with a 1400 byte buffer and could overflow the command).
pub fn deathmatch_scoreboard_message(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    const STRING_SIZE: usize = 1000;

    // don't send scores to bots, they don't parse it
    if imp.gentity(ent).r.sv_flags & SVF_BOT != 0 {
        return;
    }

    // send the latest information on all clients
    let mut string = String::new();
    let score_flags = 0;

    let num_sorted = g.level.num_connected_clients;

    let mut i = 0;
    while i < num_sorted {
        let sorted = g.level.sorted_clients[i];
        let cl = &g.clients[sorted];
        let ps = imp.player_state(sorted);

        let ping = if cl.pers.connected == ClientConnected::Connecting {
            -1
        } else if ps.ping < 999 {
            ps.ping
        } else {
            999
        };

        let accuracy = if cl.accuracy_shots != 0 {
            cl.accuracy_hits * 100 / cl.accuracy_shots
        } else {
            0
        };
        let perfect = i32::from(ps.persistant[PERS_RANK] == 0 && ps.persistant[PERS_KILLED] == 0);

        let entry = format!(
            " {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            sorted,
            ps.persistant[PERS_SCORE],
            ping,
            (g.level.time - cl.pers.enter_time) / 60000,
            score_flags,
            imp.gentity(sorted).s.powerups,
            accuracy,
            ps.persistant[PERS_IMPRESSIVE_COUNT],
            ps.persistant[PERS_EXCELLENT_COUNT],
            ps.persistant[PERS_GAUNTLET_FRAG_COUNT],
            ps.persistant[PERS_DEFEND_COUNT],
            ps.persistant[PERS_ASSIST_COUNT],
            perfect,
            ps.persistant[PERS_CAPTURES]
        );
        if string.len() + entry.len() >= STRING_SIZE {
            break;
        }
        string.push_str(&entry);
        i += 1;
    }

    let msg = format!(
        "scores {} {} {}{}",
        i,
        g.level.team_scores[TEAM_RED as usize],
        g.level.team_scores[TEAM_BLUE as usize],
        string
    );
    imp.send_server_command(Some(ent), &msg);
}

/// `Cmd_Score_f`: request current scoreboard information.
pub fn cmd_score_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    deathmatch_scoreboard_message(g, imp, ent);
}

/// `CheatsOk`.
pub fn cheats_ok(g: &Game, imp: &mut dyn GameImport, ent: usize) -> bool {
    if g.cv.g_cheats.integer == 0 {
        imp.send_server_command(Some(ent), "print \"Cheats are not enabled on this server.\n\"");
        return false;
    }
    if g.ents[ent].health <= 0 {
        imp.send_server_command(Some(ent), "print \"You must be alive to use this command.\n\"");
        return false;
    }
    true
}

/// `ConcatArgs`: the arguments from `start` on, joined by spaces, at most
/// `MAX_STRING_CHARS - 2` bytes.
pub fn concat_args(imp: &mut dyn GameImport, start: usize) -> String {
    let mut line = String::new();
    let c = imp.argc();
    for i in start..c {
        let arg = imp.argv(i);
        if line.len() + arg.len() >= MAX_STRING_CHARS - 1 {
            break;
        }
        line.push_str(&arg);
        if i != c - 1 {
            line.push(' ');
        }
    }
    line
}

/// `SanitizeString`: remove case and control characters (and the colour
/// codes the console's escape char starts).
///
/// ioq3 replaced its only caller, `ClientNumberFromString`, by a
/// `Q_CleanStr` comparison; kept for completeness.
#[allow(dead_code)]
pub fn sanitize_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            chars.next(); // skip color code
            continue;
        }
        if (c as u32) < 32 {
            continue;
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// `StringIsInteger` (ioq3): true if `s` is a non-empty run of digits.
pub fn string_is_integer(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `ClientNumberFromString`: a player number for either a number or name
/// string, -1 if invalid.
///
/// ioq3 fix: `check_nums` / `check_names` select what `s` may be, a number
/// must be all digits (retail took any string starting with a digit, so a
/// player named "1v1" could never be addressed by name), and names are
/// compared colour-stripped and case-insensitively.
pub fn client_number_from_string(g: &Game, imp: &mut dyn GameImport, to: usize, s: &str, check_nums: bool, check_names: bool) -> i32 {
    if check_nums {
        // numeric values could be slot numbers
        if string_is_integer(s) {
            let idnum = atoi(s);
            if idnum >= 0
                && (idnum as usize) < g.level.maxclients
                && g.clients[idnum as usize].pers.connected == ClientConnected::Connected
            {
                return idnum;
            }
        }
    }

    if check_names {
        // check for a name match
        for idnum in 0..g.level.maxclients {
            let cl = &g.clients[idnum];
            if cl.pers.connected != ClientConnected::Connected {
                continue;
            }
            let clean_name = clean_str(&strncpyz(&cl.pers.netname, MAX_STRING_CHARS));
            if clean_name.eq_ignore_ascii_case(s) {
                return idnum as i32;
            }
        }
    }

    imp.send_server_command(Some(to), &format!("print \"User {s} is not on the server\n\""));
    -1
}

/// `Cmd_Give_f`: give items to a client.
pub fn cmd_give_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if !cheats_ok(g, imp, ent) {
        return Ok(());
    }
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };

    let name = concat_args(imp, 1);

    let give_all = name.eq_ignore_ascii_case("all");

    if give_all || name.eq_ignore_ascii_case("health") {
        g.ents[ent].health = imp.player_state(c).stats[STAT_MAX_HEALTH];
        if !give_all {
            return Ok(());
        }
    }

    if give_all || name.eq_ignore_ascii_case("weapons") {
        // Ferrovane has six weapons; the other numbers have no item
        let all = if q3_bg::profile::ferrovane() {
            q3_bg::fv_items::FV_WEAPONS.iter().fold(0, |m, w| m | 1 << w)
        } else {
            (1 << WP_NUM_WEAPONS) - 1 - (1 << WP_GRAPPLING_HOOK) - (1 << WP_NONE)
        };
        imp.player_state_mut(c).stats[STAT_WEAPONS] = all;
        if !give_all {
            return Ok(());
        }
    }

    if give_all || name.eq_ignore_ascii_case("ammo") {
        let ps = imp.player_state_mut(c);
        for a in ps.ammo.iter_mut().take(MAX_WEAPONS) {
            *a = 999;
        }
        if !give_all {
            return Ok(());
        }
    }

    if give_all || name.eq_ignore_ascii_case("armor") {
        imp.player_state_mut(c).stats[STAT_ARMOR] = 200;
        if !give_all {
            return Ok(());
        }
    }

    for (award, counter) in [
        ("excellent", PERS_EXCELLENT_COUNT),
        ("impressive", PERS_IMPRESSIVE_COUNT),
        ("gauntletaward", PERS_GAUNTLET_FRAG_COUNT),
        ("defend", PERS_DEFEND_COUNT),
        ("assist", PERS_ASSIST_COUNT),
    ] {
        if name.eq_ignore_ascii_case(award) {
            imp.player_state_mut(c).persistant[counter] += 1;
            return Ok(());
        }
    }

    // spawn a specific item right on the player
    if !give_all {
        let Some(it) = bg_find_item(&name) else {
            return Ok(());
        };

        let it_ent = crate::utils::g_spawn(g, imp)?;
        let origin = imp.gentity(ent).r.current_origin;
        imp.gentity_mut(it_ent).s.origin = origin;
        g.ents[it_ent].classname = it.classname.unwrap_or_default().to_owned();
        crate::items::g_spawn_item(g, imp, it_ent, it)?;
        crate::items::finish_spawning_item(g, imp, it_ent)?;
        let trace = Trace::default();
        crate::items::touch_item(g, imp, it_ent, ent, &trace)?;
        if g.ents[it_ent].inuse {
            crate::utils::g_free_entity(g, imp, it_ent);
        }
    }
    Ok(())
}

/// `Cmd_God_f`: sets client to godmode (`god`).
pub fn cmd_god_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    if !cheats_ok(g, imp, ent) {
        return;
    }

    g.ents[ent].flags ^= FL_GODMODE;
    let msg = if g.ents[ent].flags & FL_GODMODE == 0 {
        "godmode OFF\n"
    } else {
        "godmode ON\n"
    };

    imp.send_server_command(Some(ent), &format!("print \"{msg}\""));
}

/// `Cmd_Notarget_f`: sets client to notarget (`notarget`).
pub fn cmd_notarget_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    if !cheats_ok(g, imp, ent) {
        return;
    }

    g.ents[ent].flags ^= FL_NOTARGET;
    let msg = if g.ents[ent].flags & FL_NOTARGET == 0 {
        "notarget OFF\n"
    } else {
        "notarget ON\n"
    };

    imp.send_server_command(Some(ent), &format!("print \"{msg}\""));
}

/// `Cmd_Noclip_f` (`noclip`).
pub fn cmd_noclip_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    if !cheats_ok(g, imp, ent) {
        return;
    }
    let Some(c) = g.ents[ent].client else {
        return;
    };

    let msg = if g.clients[c].noclip {
        "noclip OFF\n"
    } else {
        "noclip ON\n"
    };
    g.clients[c].noclip = !g.clients[c].noclip;

    imp.send_server_command(Some(ent), &format!("print \"{msg}\""));
}

/// `Cmd_LevelShot_f`: this is just to help generate the level pictures for
/// the menus. It goes to the intermission immediately and sends over a
/// command to the client to resize the view, hide the scoreboard, and take
/// a special screenshot.
///
/// ioq3 fix: only the local client may take one, and any gametype but
/// single player works (retail insisted on FFA).
pub fn cmd_level_shot_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let local = g.ents[ent].client.is_some_and(|c| g.clients[c].pers.local_client);
    if !local {
        imp.send_server_command(
            Some(ent),
            "print \"The levelshot command must be executed by a local client\n\"",
        );
        return Ok(());
    }

    if !cheats_ok(g, imp, ent) {
        return Ok(());
    }

    // doesn't work in single player
    if g.cv.g_gametype.integer == GT_SINGLE_PLAYER {
        imp.send_server_command(Some(ent), "print \"Must not be in singleplayer mode for levelshot\n\"");
        return Ok(());
    }

    crate::main::begin_intermission(g, imp)?;
    imp.send_server_command(Some(ent), "clientLevelShot");
    Ok(())
}

/// `Cmd_TeamTask_f`.
pub fn cmd_team_task_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(client) = g.ents[ent].client else {
        return Ok(());
    };
    if imp.argc() != 2 {
        return Ok(());
    }
    let arg = imp.argv(1);
    let task = atoi(&arg);

    let mut userinfo = imp.get_userinfo(client);
    let _ = q3_shared::info::set_value_for_key(&mut userinfo, "teamtask", &task.to_string());
    imp.set_userinfo(client, &userinfo);
    crate::client::client_userinfo_changed(g, imp, client)
}

/// `Cmd_Kill_f`.
pub fn cmd_kill_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        return Ok(());
    }
    if g.ents[ent].health <= 0 {
        return Ok(());
    }
    g.ents[ent].flags &= !FL_GODMODE;
    g.ents[ent].health = -999;
    imp.player_state_mut(c).stats[STAT_HEALTH] = -999;
    crate::combat::player_die(g, imp, ent, ent, ent, 100000, MOD_SUICIDE)
}

/// `BroadcastTeamChange`: let everyone know about a team change.
pub fn broadcast_team_change(g: &Game, imp: &mut dyn GameImport, client: usize, old_team: i32) {
    let cl = &g.clients[client];
    let what = match cl.sess.session_team {
        TEAM_RED => "joined the red team.",
        TEAM_BLUE => "joined the blue team.",
        TEAM_SPECTATOR if old_team != TEAM_SPECTATOR => "joined the spectators.",
        TEAM_FREE => "joined the battle.",
        _ => return,
    };
    imp.send_server_command(None, &format!("cp \"{}^7 {what}\n\"", cl.pers.netname));
}

/// `SetTeam`.
///
/// ioq3 fixes: team balance doesn't apply to the local client or bots and
/// counts without the client's slot (retail used `ps.clientNum`, wrong
/// while following); a body is only left if the client was in the game;
/// a client that isn't connected yet (an early team command or team
/// preference) gets its team but no broadcast or `ClientBegin`.
///
/// ioq3 also replaced `spectatorTime` by a tournament queue
/// (`AddTournamentQueue`, `spectatorNum`); that lives in the session and
/// tournament code of g_main.c / g_session.c, which keep the retail
/// `spectatorTime` here.
pub fn set_team(g: &mut Game, imp: &mut dyn GameImport, ent: usize, s: &str) -> Q3Result<()> {
    let Some(client) = g.ents[ent].client else {
        return Ok(());
    };

    // see what change is requested
    let client_num = client;
    let mut spec_client = 0;
    let spec_state;
    let mut team;

    if s.eq_ignore_ascii_case("scoreboard") || s.eq_ignore_ascii_case("score") {
        team = TEAM_SPECTATOR;
        spec_state = SpectatorState::Scoreboard;
    } else if s.eq_ignore_ascii_case("follow1") {
        team = TEAM_SPECTATOR;
        spec_state = SpectatorState::Follow;
        spec_client = -1;
    } else if s.eq_ignore_ascii_case("follow2") {
        team = TEAM_SPECTATOR;
        spec_state = SpectatorState::Follow;
        spec_client = -2;
    } else if s.eq_ignore_ascii_case("spectator") || s.eq_ignore_ascii_case("s") {
        team = TEAM_SPECTATOR;
        spec_state = SpectatorState::Free;
    } else if g.cv.g_gametype.integer >= GT_TEAM {
        // if running a team game, assign player to one of the teams
        spec_state = SpectatorState::Not;
        team = if s.eq_ignore_ascii_case("red") || s.eq_ignore_ascii_case("r") {
            TEAM_RED
        } else if s.eq_ignore_ascii_case("blue") || s.eq_ignore_ascii_case("b") {
            TEAM_BLUE
        } else {
            // pick the team with the least number of players
            crate::client::pick_team(g, client_num as i32)
        };

        if g.cv.g_team_force_balance.integer != 0
            && !g.clients[client].pers.local_client
            && imp.gentity(ent).r.sv_flags & SVF_BOT == 0
        {
            let blue = crate::client::team_count(g, client_num as i32, TEAM_BLUE);
            let red = crate::client::team_count(g, client_num as i32, TEAM_RED);

            // We allow a spread of two
            if team == TEAM_RED && red - blue > 1 {
                imp.send_server_command(Some(client_num), "cp \"Red team has too many players.\n\"");
                return Ok(()); // ignore the request
            }
            if team == TEAM_BLUE && blue - red > 1 {
                imp.send_server_command(Some(client_num), "cp \"Blue team has too many players.\n\"");
                return Ok(()); // ignore the request
            }

            // It's ok, the team we are switching to has less or same number
            // of players
        }
    } else {
        // force them to spectators if there aren't any spots free
        spec_state = SpectatorState::Not;
        team = TEAM_FREE;
    }

    // override decision if limiting the players
    if (g.cv.g_gametype.integer == GT_TOURNAMENT && g.level.num_non_spectator_clients >= 2)
        || (g.cv.g_max_game_clients.integer > 0
            && g.level.num_non_spectator_clients >= g.cv.g_max_game_clients.integer as usize)
    {
        team = TEAM_SPECTATOR;
    }

    // decide if we will allow the change
    let old_team = g.clients[client].sess.session_team;
    if team == old_team && team != TEAM_SPECTATOR {
        return Ok(());
    }

    // execute the team change

    // if the player was dead leave the body, but only if they're actually
    // in game
    if imp.player_state(client).stats[STAT_HEALTH] <= 0
        && g.clients[client].pers.connected == ClientConnected::Connected
    {
        crate::client::copy_to_body_que(g, imp, ent)?;
    }

    // he starts at 'base'
    g.clients[client].pers.team_state.state = PlayerTeamStateState::Begin;
    if old_team != TEAM_SPECTATOR {
        // Kill him (makes sure he loses flags, etc)
        g.ents[ent].flags &= !FL_GODMODE;
        g.ents[ent].health = 0;
        imp.player_state_mut(client).stats[STAT_HEALTH] = 0;
        crate::combat::player_die(g, imp, ent, ent, ent, 100000, MOD_SUICIDE)?;
    }

    // they go to the end of the line for tournements
    if team == TEAM_SPECTATOR {
        g.clients[client].sess.spectator_time = g.level.time;
    }

    let sess = &mut g.clients[client].sess;
    sess.session_team = team;
    sess.spectator_state = spec_state;
    sess.spectator_client = spec_client;

    sess.team_leader = false;
    if team == TEAM_RED || team == TEAM_BLUE {
        let team_leader = crate::client::team_leader(g, team);
        // if there is no team leader or the team leader is a bot and this
        // client is not a bot
        if team_leader == -1
            || (imp.gentity(client_num).r.sv_flags & SVF_BOT == 0
                && imp.gentity(team_leader as usize).r.sv_flags & SVF_BOT != 0)
        {
            crate::main::set_leader(g, imp, team, client_num)?;
        }
    }
    // make sure there is a team leader on the team the player came from
    if old_team == TEAM_RED || old_team == TEAM_BLUE {
        crate::main::check_team_leader(g, imp, old_team)?;
    }

    // get and distribute relevant parameters
    crate::client::client_userinfo_changed(g, imp, client_num)?;

    // client hasn't spawned yet, they sent an early team command, teampref
    // userinfo, or g_teamAutoJoin is enabled
    if g.clients[client].pers.connected != ClientConnected::Connected {
        return Ok(());
    }

    broadcast_team_change(g, imp, client, old_team);

    crate::client::client_begin(g, imp, client_num)
}

/// `StopFollowing`: if the client being followed leaves the game, or you
/// just want to drop to free floating spectator mode.
///
/// ioq3 fix: the view angles are set from the followed view so the
/// spectator doesn't snap, and a dead followed player's health isn't kept
/// (the client would show a dead view).
pub fn stop_following(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else {
        return;
    };
    {
        let ps = imp.player_state_mut(c);
        ps.persistant[PERS_TEAM] = TEAM_SPECTATOR;
    }
    g.clients[c].sess.session_team = TEAM_SPECTATOR;
    g.clients[c].sess.spectator_state = SpectatorState::Free;
    imp.player_state_mut(c).pm_flags &= !PMF_FOLLOW;
    imp.gentity_mut(ent).r.sv_flags &= !SVF_BOT;
    imp.player_state_mut(c).client_num = ent as i32;

    let viewangles = imp.player_state(c).viewangles;
    crate::client::set_client_view_angle(g, imp, ent, viewangles);

    // don't use dead view angles
    let ps = imp.player_state_mut(c);
    if ps.stats[STAT_HEALTH] <= 0 {
        ps.stats[STAT_HEALTH] = 1;
    }
}

/// `Cmd_Team_f`.
pub fn cmd_team_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    if imp.argc() != 2 {
        let msg = match g.clients[c].sess.session_team {
            TEAM_BLUE => "print \"Blue team\n\"",
            TEAM_RED => "print \"Red team\n\"",
            TEAM_FREE => "print \"Free team\n\"",
            TEAM_SPECTATOR => "print \"Spectator team\n\"",
            _ => return Ok(()),
        };
        imp.send_server_command(Some(ent), msg);
        return Ok(());
    }

    if g.clients[c].switch_team_time > g.level.time {
        imp.send_server_command(Some(ent), "print \"May not switch teams more than once per 5 seconds.\n\"");
        return Ok(());
    }

    // if they are playing a tournement game, count as a loss
    if g.cv.g_gametype.integer == GT_TOURNAMENT && g.clients[c].sess.session_team == TEAM_FREE {
        g.clients[c].sess.losses += 1;
    }

    let s = imp.argv(1);
    set_team(g, imp, ent, &s)?;

    g.clients[c].switch_team_time = g.level.time + 5000;
    Ok(())
}

/// `Cmd_Follow_f`.
pub fn cmd_follow_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    if imp.argc() != 2 {
        if g.clients[c].sess.spectator_state == SpectatorState::Follow {
            stop_following(g, imp, ent);
        }
        return Ok(());
    }

    let arg = imp.argv(1);
    let i = client_number_from_string(g, imp, ent, &arg, true, true);
    if i == -1 {
        return Ok(());
    }
    let i = i as usize;

    // can't follow self
    if i == c {
        return Ok(());
    }

    // can't follow another spectator
    if g.clients[i].sess.session_team == TEAM_SPECTATOR {
        return Ok(());
    }

    // if they are playing a tournement game, count as a loss
    if g.cv.g_gametype.integer == GT_TOURNAMENT && g.clients[c].sess.session_team == TEAM_FREE {
        g.clients[c].sess.losses += 1;
    }

    // first set them to spectator
    if g.clients[c].sess.session_team != TEAM_SPECTATOR {
        set_team(g, imp, ent, "spectator")?;
    }

    g.clients[c].sess.spectator_state = SpectatorState::Follow;
    g.clients[c].sess.spectator_client = i as i32;
    Ok(())
}

/// `Cmd_FollowCycle_f`.
///
/// ioq3 fix: a dedicated `follow1` / `follow2` camera switches between the
/// two automatic targets instead of indexing `level.clients[-1]`.
pub fn cmd_follow_cycle_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize, dir: i32) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };

    // if they are playing a tournement game, count as a loss
    if g.cv.g_gametype.integer == GT_TOURNAMENT && g.clients[c].sess.session_team == TEAM_FREE {
        g.clients[c].sess.losses += 1;
    }
    // first set them to spectator
    if g.clients[c].sess.spectator_state == SpectatorState::Not {
        set_team(g, imp, ent, "spectator")?;
    }

    if dir != 1 && dir != -1 {
        return Err(imp.error(&format!("Cmd_FollowCycle_f: bad dir {dir}")));
    }

    // if dedicated follow client, just switch between the two auto clients
    if g.clients[c].sess.spectator_client < 0 {
        let sess = &mut g.clients[c].sess;
        if sess.spectator_client == -1 {
            sess.spectator_client = -2;
        } else if sess.spectator_client == -2 {
            sess.spectator_client = -1;
        }
        return Ok(());
    }

    let maxclients = g.level.maxclients as i32;
    let mut clientnum = g.clients[c].sess.spectator_client;
    let original = clientnum;
    loop {
        clientnum += dir;
        if clientnum >= maxclients {
            clientnum = 0;
        }
        if clientnum < 0 {
            clientnum = maxclients - 1;
        }

        let cl = &g.clients[clientnum as usize];
        // can only follow connected clients, and can't follow another
        // spectator
        if cl.pers.connected == ClientConnected::Connected && cl.sess.session_team != TEAM_SPECTATOR {
            // this is good, we can use it
            g.clients[c].sess.spectator_client = clientnum;
            g.clients[c].sess.spectator_state = SpectatorState::Follow;
            return Ok(());
        }

        if clientnum == original {
            break;
        }
    }

    // leave it where it was
    Ok(())
}

/// `G_SayTo`.
#[allow(clippy::too_many_arguments)]
fn g_say_to(g: &Game, imp: &mut dyn GameImport, ent: usize, other: usize, mode: i32, color: char, name: &str, message: &str) {
    if !g.ents[other].inuse {
        return;
    }
    let Some(oc) = g.ents[other].client else {
        return;
    };
    if g.clients[oc].pers.connected != ClientConnected::Connected {
        return;
    }
    if mode == SAY_TEAM && !crate::team::on_same_team(g, ent, other) {
        return;
    }
    // no chatting to players in tournements
    let ec = g.ents[ent].client.unwrap_or(ent);
    if g.cv.g_gametype.integer == GT_TOURNAMENT
        && g.clients[oc].sess.session_team == TEAM_FREE
        && g.clients[ec].sess.session_team != TEAM_FREE
    {
        return;
    }

    let cmd = if mode == SAY_TEAM { "tchat" } else { "chat" };
    imp.send_server_command(Some(other), &format!("{cmd} \"{name}^{color}{message}\""));
}

/// `G_Say`.
///
/// ioq3 fix: a tell target is checked for being an in-use client before
/// its team is read.
pub fn g_say(g: &mut Game, imp: &mut dyn GameImport, ent: usize, target: Option<usize>, mut mode: i32, chat_text: &str) {
    let Some(c) = g.ents[ent].client else {
        return;
    };

    if g.cv.g_gametype.integer < GT_TEAM && mode == SAY_TEAM {
        mode = SAY_ALL;
    }

    let netname = g.clients[c].pers.netname.clone();
    let (name, color) = match mode {
        SAY_TEAM => {
            crate::main::g_log_printf(g, imp, &format!("sayteam: {netname}: {chat_text}\n"));
            let name = match crate::team::team_get_location_msg(g, imp, ent, 64) {
                Some(location) => format!("{EC}({netname}^{COLOR_WHITE}{EC}) ({location}){EC}: "),
                None => format!("{EC}({netname}^{COLOR_WHITE}{EC}){EC}: "),
            };
            (name, COLOR_CYAN)
        }
        SAY_TELL => {
            let same_team = target.is_some_and(|t| {
                g.ents[t].inuse
                    && g.ents[t].client.is_some_and(|tc| {
                        g.cv.g_gametype.integer >= GT_TEAM
                            && g.clients[tc].sess.session_team == g.clients[c].sess.session_team
                    })
            });
            let location = if same_team {
                crate::team::team_get_location_msg(g, imp, ent, 64)
            } else {
                None
            };
            let name = match location {
                Some(location) => format!("{EC}[{netname}^{COLOR_WHITE}{EC}] ({location}){EC}: "),
                None => format!("{EC}[{netname}^{COLOR_WHITE}{EC}]{EC}: "),
            };
            (name, COLOR_MAGENTA)
        }
        _ => {
            crate::main::g_log_printf(g, imp, &format!("say: {netname}: {chat_text}\n"));
            (format!("{netname}^{COLOR_WHITE}{EC}: "), COLOR_GREEN)
        }
    };
    // char name[64]
    let name = strncpyz(&name, 64);

    // don't let text be too long for malicious reasons
    let text = strncpyz(chat_text, MAX_SAY_TEXT);

    if let Some(target) = target {
        g_say_to(g, imp, ent, target, mode, color, &name, &text);
        return;
    }

    // echo the text to the console
    if g.cv.g_dedicated.integer != 0 {
        crate::main::g_printf(imp, &format!("{name}{text}\n"));
    }

    // send it to all the appropriate clients
    for j in 0..g.level.maxclients {
        g_say_to(g, imp, ent, j, mode, color, &name, &text);
    }
}

/// `SanitizeChatText` (ioq3): newlines become spaces, so a chat line
/// can't fake extra console lines.
fn sanitize_chat_text(text: &str) -> String {
    text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

/// `Cmd_Say_f`.
///
/// ioq3 fix: `SanitizeChatText`.
pub fn cmd_say_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize, mode: i32, arg0: bool) {
    if imp.argc() < 2 && !arg0 {
        return;
    }

    let p = if arg0 { concat_args(imp, 0) } else { concat_args(imp, 1) };
    let p = sanitize_chat_text(&p);

    g_say(g, imp, ent, None, mode, &p);
}

/// `Cmd_Tell_f`.
///
/// ioq3 fixes: needs a message (usage reply otherwise), the target may be
/// given by name, `SanitizeChatText`.
pub fn cmd_tell_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    if imp.argc() < 3 {
        imp.send_server_command(Some(ent), "print \"Usage: tell <player id> <message>\n\"");
        return;
    }

    let arg = imp.argv(1);
    let target_num = client_number_from_string(g, imp, ent, &arg, true, true);
    if target_num == -1 {
        return;
    }

    let target = target_num as usize;
    let Some(tc) = g.ents[target].client.filter(|_| g.ents[target].inuse) else {
        return;
    };

    let p = concat_args(imp, 2);
    let p = sanitize_chat_text(&p);

    let from = g.ents[ent].client.map(|c| g.clients[c].pers.netname.clone()).unwrap_or_default();
    let to = g.clients[tc].pers.netname.clone();
    crate::main::g_log_printf(g, imp, &format!("tell: {from} to {to}: {p}\n"));
    g_say(g, imp, ent, Some(target), SAY_TELL, &p);
    // don't tell to the player self if it was already directed to this
    // player; also don't send the chat back to a bot
    if ent != target && imp.gentity(ent).r.sv_flags & SVF_BOT == 0 {
        g_say(g, imp, ent, Some(ent), SAY_TELL, &p);
    }
}

/// `gc_orders`.
const GC_ORDERS: [&str; 7] = [
    "hold your position",
    "hold this position",
    "come here",
    "cover me",
    "guard location",
    "search and destroy",
    "report",
];

/// `Cmd_GameCommand_f` (`gc <player> <order>`).
///
/// ioq3 fixes: usage reply, the order index is range checked (retail
/// allowed one past the table), the target goes through
/// `ClientNumberFromString` and must be an in-use client, it is logged,
/// and the copy to the sender is skipped for a self-order or a bot.
pub fn cmd_game_command_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let numgc_orders = GC_ORDERS.len() as i32;

    if imp.argc() != 3 {
        imp.send_server_command(
            Some(ent),
            &format!("print \"Usage: gc <player id> <order 0-{}>\n\"", numgc_orders - 1),
        );
        return;
    }

    let arg = imp.argv(2);
    let order = atoi(&arg);

    if order < 0 || order >= numgc_orders {
        imp.send_server_command(Some(ent), &format!("print \"Bad order: {order}\n\""));
        return;
    }

    let arg = imp.argv(1);
    let target_num = client_number_from_string(g, imp, ent, &arg, true, true);
    if target_num == -1 {
        return;
    }

    let target = target_num as usize;
    let Some(tc) = g.ents[target].client.filter(|_| g.ents[target].inuse) else {
        return;
    };
    let order = GC_ORDERS[order as usize];
    let from = g.ents[ent].client.map(|c| g.clients[c].pers.netname.clone()).unwrap_or_default();
    let to = g.clients[tc].pers.netname.clone();
    crate::main::g_log_printf(g, imp, &format!("tell: {from} to {to}: {order}\n"));
    g_say(g, imp, ent, Some(target), SAY_TELL, order);
    // don't tell to the player self if it was already directed to this
    // player; also don't send the chat back to a bot
    if ent != target && imp.gentity(ent).r.sv_flags & SVF_BOT == 0 {
        g_say(g, imp, ent, Some(ent), SAY_TELL, order);
    }
}

/// `Cmd_Where_f`.
///
/// ioq3 fix: prints `r.currentOrigin` (a client's `s.origin` is not kept
/// up to date).
pub fn cmd_where_f(_g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let origin = imp.gentity(ent).r.current_origin;
    imp.send_server_command(Some(ent), &format!("print \"{}\n\"", crate::utils::vtos(origin)));
}

/// `gameNames`.
const GAME_NAMES: [&str; 8] = [
    "Free For All",
    "Tournament",
    "Single Player",
    "Team Deathmatch",
    "Capture the Flag",
    "One Flag CTF",
    "Overload",
    "Harvester",
];

/// True if `arg` holds a command separator (ioq3: `;`, `\n` or `\r`).
fn has_command_separator(arg: &str) -> bool {
    arg.contains([';', '\n', '\r'])
}

/// `Cmd_CallVote_f`.
///
/// ioq3 fixes: newlines count as command separators too; no new vote
/// while a passed map change is pending; `kick` / `clientkick` resolve
/// the player now (by name or slot) and refuse the host.
pub fn cmd_call_vote_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else {
        return;
    };

    if g.cv.g_allow_vote.integer == 0 {
        imp.send_server_command(Some(ent), "print \"Voting not allowed here.\n\"");
        return;
    }

    if g.level.vote_time != 0 {
        imp.send_server_command(Some(ent), "print \"A vote is already in progress.\n\"");
        return;
    }
    if g.clients[c].pers.vote_count >= MAX_VOTE_COUNT {
        imp.send_server_command(Some(ent), "print \"You have called the maximum number of votes.\n\"");
        return;
    }
    if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        imp.send_server_command(Some(ent), "print \"Not allowed to call a vote as spectator.\n\"");
        return;
    }

    // make sure it is a valid command to vote on
    let arg1 = imp.argv(1);
    let arg2 = imp.argv(2);

    // check for command separators in arg2
    if has_command_separator(&arg2) {
        imp.send_server_command(Some(ent), "print \"Invalid vote string.\n\"");
        return;
    }

    const VOTES: [&str; 9] = [
        "map_restart",
        "nextmap",
        "map",
        "g_gametype",
        "kick",
        "clientkick",
        "g_doWarmup",
        "timelimit",
        "fraglimit",
    ];
    if !VOTES.iter().any(|v| arg1.eq_ignore_ascii_case(v)) {
        imp.send_server_command(Some(ent), "print \"Invalid vote string.\n\"");
        imp.send_server_command(
            Some(ent),
            "print \"Vote commands are: map_restart, nextmap, map <mapname>, g_gametype <n>, kick <player>, clientkick <clientnum>, g_doWarmup, timelimit <time>, fraglimit <frags>.\n\"",
        );
        return;
    }

    // if there is still a vote to be executed
    if g.level.vote_execute_time != 0 {
        // don't start a vote when map change or restart is in progress
        let vs = &g.level.vote_string;
        if q3_shared::strings::eq_nocase_n(vs, "map", 3) || q3_shared::strings::eq_nocase_n(vs, "nextmap", 7) {
            imp.send_server_command(Some(ent), "print \"Vote after map change.\n\"");
            return;
        }

        g.level.vote_execute_time = 0;
        imp.send_console_command(ExecWhen::Append, &format!("{}\n", g.level.vote_string));
    }

    let size = crate::local::VOTE_STRING_SIZE;
    // special case for g_gametype, check for bad values
    if arg1.eq_ignore_ascii_case("g_gametype") {
        let i = atoi(&arg2);
        if i == GT_SINGLE_PLAYER || !(GT_FFA..GT_MAX_GAME_TYPE).contains(&i) {
            imp.send_server_command(Some(ent), "print \"Invalid gametype.\n\"");
            return;
        }

        g.level.vote_string = strncpyz(&format!("{arg1} {i}"), size);
        g.level.vote_display_string = strncpyz(&format!("{arg1} {}", GAME_NAMES[i as usize]), size);
    } else if arg1.eq_ignore_ascii_case("map") {
        // special case for map changes, we want to reset the nextmap
        // setting; this allows a player to change maps, but not upset the
        // map rotation
        let s = imp.cvar_variable_string("nextmap");
        g.level.vote_string = if !s.is_empty() {
            strncpyz(&format!("{arg1} {arg2}; set nextmap \"{s}\""), size)
        } else {
            strncpyz(&format!("{arg1} {arg2}"), size)
        };
        g.level.vote_display_string = g.level.vote_string.clone();
    } else if arg1.eq_ignore_ascii_case("nextmap") {
        let s = imp.cvar_variable_string("nextmap");
        if s.is_empty() {
            imp.send_server_command(Some(ent), "print \"nextmap not set.\n\"");
            return;
        }
        g.level.vote_string = "vstr nextmap".into();
        g.level.vote_display_string = g.level.vote_string.clone();
    } else if arg1.eq_ignore_ascii_case("clientkick") || arg1.eq_ignore_ascii_case("kick") {
        let i = client_number_from_string(
            g,
            imp,
            ent,
            &arg2,
            arg1.eq_ignore_ascii_case("clientkick"),
            arg1.eq_ignore_ascii_case("kick"),
        );
        if i == -1 {
            return;
        }

        if g.clients[i as usize].pers.local_client {
            imp.send_server_command(Some(ent), "print \"Cannot kick host player.\n\"");
            return;
        }

        g.level.vote_string = format!("clientkick {i}");
        g.level.vote_display_string = strncpyz(&format!("kick {}", g.clients[i as usize].pers.netname), size);
    } else {
        g.level.vote_string = strncpyz(&format!("{arg1} \"{arg2}\""), size);
        g.level.vote_display_string = g.level.vote_string.clone();
    }

    let netname = g.clients[c].pers.netname.clone();
    imp.send_server_command(None, &format!("print \"{netname} called a vote.\n\""));

    // start the voting, the caller automatically votes yes
    g.level.vote_time = g.level.time;
    g.level.vote_yes = 1;
    g.level.vote_no = 0;

    for i in 0..g.level.maxclients {
        imp.player_state_mut(i).e_flags &= !EF_VOTED;
    }
    imp.player_state_mut(c).e_flags |= EF_VOTED;

    imp.set_configstring(CS_VOTE_TIME, &g.level.vote_time.to_string());
    imp.set_configstring(CS_VOTE_STRING, &g.level.vote_display_string);
    imp.set_configstring(CS_VOTE_YES, &g.level.vote_yes.to_string());
    imp.set_configstring(CS_VOTE_NO, &g.level.vote_no.to_string());
}

/// True if a `vote` / `teamvote` argument means yes.
///
/// ioq3 fix: `y`, `Y` or `1` as the first character (retail looked at the
/// second character for `Y` / `1`, so "Y" and "1" counted as no).
fn vote_is_yes(msg: &str) -> bool {
    let first = msg.chars().next().unwrap_or('\0');
    first.eq_ignore_ascii_case(&'y') || first == '1'
}

/// `Cmd_Vote_f`.
///
/// ioq3 fix: see `vote_is_yes`.
pub fn cmd_vote_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else {
        return;
    };

    if g.level.vote_time == 0 {
        imp.send_server_command(Some(ent), "print \"No vote in progress.\n\"");
        return;
    }
    if imp.player_state(c).e_flags & EF_VOTED != 0 {
        imp.send_server_command(Some(ent), "print \"Vote already cast.\n\"");
        return;
    }
    if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        imp.send_server_command(Some(ent), "print \"Not allowed to vote as spectator.\n\"");
        return;
    }

    imp.send_server_command(Some(ent), "print \"Vote cast.\n\"");

    imp.player_state_mut(c).e_flags |= EF_VOTED;

    // char msg[64]
    let msg = strncpyz(&imp.argv(1), 64);

    if vote_is_yes(&msg) {
        g.level.vote_yes += 1;
        imp.set_configstring(CS_VOTE_YES, &g.level.vote_yes.to_string());
    } else {
        g.level.vote_no += 1;
        imp.set_configstring(CS_VOTE_NO, &g.level.vote_no.to_string());
    }

    // a majority will be determined in CheckVote, which will also account
    // for players entering or leaving
}

/// `Cmd_CallTeamVote_f`.
///
/// ioq3 fix: newlines count as command separators too.
pub fn cmd_call_team_vote_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else {
        return;
    };

    let team = g.clients[c].sess.session_team;
    let cs_offset = match team {
        TEAM_RED => 0,
        TEAM_BLUE => 1,
        _ => return,
    };

    if g.cv.g_allow_vote.integer == 0 {
        imp.send_server_command(Some(ent), "print \"Voting not allowed here.\n\"");
        return;
    }

    if g.level.team_vote_time[cs_offset] != 0 {
        imp.send_server_command(Some(ent), "print \"A team vote is already in progress.\n\"");
        return;
    }
    if g.clients[c].pers.team_vote_count >= MAX_VOTE_COUNT {
        imp.send_server_command(Some(ent), "print \"You have called the maximum number of team votes.\n\"");
        return;
    }
    if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        imp.send_server_command(Some(ent), "print \"Not allowed to call a vote as spectator.\n\"");
        return;
    }

    // make sure it is a valid command to vote on
    let arg1 = imp.argv(1);
    let mut arg2 = String::new();
    for i in 2..imp.argc() {
        if i > 2 {
            arg2.push(' ');
        }
        arg2.push_str(&imp.argv(i));
    }
    let mut arg2 = strncpyz(&arg2, q3_shared::MAX_STRING_TOKENS);

    // check for command separators in arg2
    if has_command_separator(&arg2) {
        imp.send_server_command(Some(ent), "print \"Invalid vote string.\n\"");
        return;
    }

    if arg1.eq_ignore_ascii_case("leader") {
        let i: i32;
        if arg2.is_empty() {
            i = imp.player_state(c).client_num;
        } else {
            // numeric values are just slot numbers
            let bytes = arg2.as_bytes();
            let mut k = 0;
            while k < 3 {
                if k >= bytes.len() || !bytes[k].is_ascii_digit() {
                    break;
                }
                k += 1;
            }
            if k >= 3 || k >= bytes.len() {
                let n = atoi(&arg2);
                if n < 0 || n as usize >= g.level.maxclients {
                    imp.send_server_command(Some(ent), &format!("print \"Bad client slot: {n}\n\""));
                    return;
                }

                if !g.ents[n as usize].inuse {
                    imp.send_server_command(Some(ent), &format!("print \"Client {n} is not active\n\""));
                    return;
                }
                i = n;
            } else {
                let leader = clean_str(&strncpyz(&arg2, MAX_NETNAME));
                let found = (0..g.level.maxclients).find(|&n| {
                    let cl = &g.clients[n];
                    cl.pers.connected != ClientConnected::Disconnected
                        && cl.sess.session_team == team
                        && clean_str(&strncpyz(&cl.pers.netname, MAX_NETNAME)).eq_ignore_ascii_case(&leader)
                });
                let Some(n) = found else {
                    imp.send_server_command(
                        Some(ent),
                        &format!("print \"{arg2} is not a valid player on your team.\n\""),
                    );
                    return;
                };
                i = n as i32;
            }
        }
        arg2 = i.to_string();
    } else {
        imp.send_server_command(Some(ent), "print \"Invalid vote string.\n\"");
        imp.send_server_command(Some(ent), "print \"Team vote commands are: leader <player>.\n\"");
        return;
    }

    g.level.team_vote_string[cs_offset] = strncpyz(&format!("{arg1} {arg2}"), crate::local::VOTE_STRING_SIZE);

    let netname = g.clients[c].pers.netname.clone();
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected == ClientConnected::Disconnected {
            continue;
        }
        if g.clients[i].sess.session_team == team {
            imp.send_server_command(Some(i), &format!("print \"{netname} called a team vote.\n\""));
        }
    }

    // start the voting, the caller automatically votes yes
    g.level.team_vote_time[cs_offset] = g.level.time;
    g.level.team_vote_yes[cs_offset] = 1;
    g.level.team_vote_no[cs_offset] = 0;

    for i in 0..g.level.maxclients {
        if g.clients[i].sess.session_team == team {
            imp.player_state_mut(i).e_flags &= !EF_TEAMVOTED;
        }
    }
    imp.player_state_mut(c).e_flags |= EF_TEAMVOTED;

    imp.set_configstring(CS_TEAMVOTE_TIME + cs_offset, &g.level.team_vote_time[cs_offset].to_string());
    imp.set_configstring(CS_TEAMVOTE_STRING + cs_offset, &g.level.team_vote_string[cs_offset]);
    imp.set_configstring(CS_TEAMVOTE_YES + cs_offset, &g.level.team_vote_yes[cs_offset].to_string());
    imp.set_configstring(CS_TEAMVOTE_NO + cs_offset, &g.level.team_vote_no[cs_offset].to_string());
}

/// `Cmd_TeamVote_f`.
///
/// ioq3 fix: see `vote_is_yes`.
pub fn cmd_team_vote_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else {
        return;
    };

    let team = g.clients[c].sess.session_team;
    let cs_offset = match team {
        TEAM_RED => 0,
        TEAM_BLUE => 1,
        _ => return,
    };

    if g.level.team_vote_time[cs_offset] == 0 {
        imp.send_server_command(Some(ent), "print \"No team vote in progress.\n\"");
        return;
    }
    if imp.player_state(c).e_flags & EF_TEAMVOTED != 0 {
        imp.send_server_command(Some(ent), "print \"Team vote already cast.\n\"");
        return;
    }
    if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        imp.send_server_command(Some(ent), "print \"Not allowed to vote as spectator.\n\"");
        return;
    }

    imp.send_server_command(Some(ent), "print \"Team vote cast.\n\"");

    imp.player_state_mut(c).e_flags |= EF_TEAMVOTED;

    let msg = strncpyz(&imp.argv(1), 64);

    if vote_is_yes(&msg) {
        g.level.team_vote_yes[cs_offset] += 1;
        imp.set_configstring(CS_TEAMVOTE_YES + cs_offset, &g.level.team_vote_yes[cs_offset].to_string());
    } else {
        g.level.team_vote_no[cs_offset] += 1;
        imp.set_configstring(CS_TEAMVOTE_NO + cs_offset, &g.level.team_vote_no[cs_offset].to_string());
    }

    // a majority will be determined in TeamCheckVote, which will also
    // account for players entering or leaving
}

/// `Cmd_SetViewpos_f`.
pub fn cmd_set_viewpos_f(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.cv.g_cheats.integer == 0 {
        imp.send_server_command(Some(ent), "print \"Cheats are not enabled on this server.\n\"");
        return Ok(());
    }
    if imp.argc() != 5 {
        imp.send_server_command(Some(ent), "print \"usage: setviewpos x y z yaw\n\"");
        return Ok(());
    }

    let mut angles = q3_shared::math::Vec3::ZERO;
    let mut origin = q3_shared::math::Vec3::ZERO;
    for i in 0..3 {
        origin[i] = atof(&imp.argv(i + 1));
    }

    angles[1] = atof(&imp.argv(4));

    crate::misc::teleport_player(g, imp, ent, origin, angles)
}

/// `Cmd_Stats_f`: the level coverage report is commented out in the C
/// source, so this does nothing.
pub fn cmd_stats_f(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) {}

/// `ClientCommand`.
///
/// ioq3 fix: a local client that isn't fully in the game yet may still
/// send `team` (the UI does when starting a local team game); everything
/// else waits for `CON_CONNECTED`.
pub fn client_command(g: &mut Game, imp: &mut dyn GameImport, client_num: usize) -> Q3Result<()> {
    let ent = client_num;
    let Some(c) = g.ents[ent].client else {
        return Ok(()); // not fully in game yet
    };
    if g.clients[c].pers.connected != ClientConnected::Connected {
        if g.clients[c].pers.local_client {
            // Handle early team command sent by UI when starting a local
            // team play game.
            let cmd = imp.argv(0);
            if cmd.eq_ignore_ascii_case("team") {
                cmd_team_f(g, imp, ent)?;
            }
        }
        return Ok(()); // not fully in game yet
    }

    let cmd = imp.argv(0);
    let is = |name: &str| cmd.eq_ignore_ascii_case(name);

    if is("say") {
        cmd_say_f(g, imp, ent, SAY_ALL, false);
        return Ok(());
    }
    if is("say_team") {
        cmd_say_f(g, imp, ent, SAY_TEAM, false);
        return Ok(());
    }
    if is("tell") {
        cmd_tell_f(g, imp, ent);
        return Ok(());
    }
    if is("score") {
        cmd_score_f(g, imp, ent);
        return Ok(());
    }

    // ignore all other commands when at intermission
    if g.level.intermissiontime != 0 {
        cmd_say_f(g, imp, ent, SAY_ALL, true);
        return Ok(());
    }

    if is("give") {
        cmd_give_f(g, imp, ent)?;
    } else if is("god") {
        cmd_god_f(g, imp, ent);
    } else if is("notarget") {
        cmd_notarget_f(g, imp, ent);
    } else if is("noclip") {
        cmd_noclip_f(g, imp, ent);
    } else if is("kill") {
        cmd_kill_f(g, imp, ent)?;
    } else if is("teamtask") {
        cmd_team_task_f(g, imp, ent)?;
    } else if is("levelshot") {
        cmd_level_shot_f(g, imp, ent)?;
    } else if is("follow") {
        cmd_follow_f(g, imp, ent)?;
    } else if is("follownext") {
        cmd_follow_cycle_f(g, imp, ent, 1)?;
    } else if is("followprev") {
        cmd_follow_cycle_f(g, imp, ent, -1)?;
    } else if is("team") {
        cmd_team_f(g, imp, ent)?;
    } else if is("where") {
        cmd_where_f(g, imp, ent);
    } else if is("callvote") {
        cmd_call_vote_f(g, imp, ent);
    } else if is("vote") {
        cmd_vote_f(g, imp, ent);
    } else if is("callteamvote") {
        cmd_call_team_vote_f(g, imp, ent);
    } else if is("teamvote") {
        cmd_team_vote_f(g, imp, ent);
    } else if is("gc") {
        cmd_game_command_f(g, imp, ent);
    } else if is("setviewpos") {
        cmd_set_viewpos_f(g, imp, ent)?;
    } else if is("stats") {
        cmd_stats_f(g, imp, ent);
    } else {
        imp.send_server_command(Some(client_num), &format!("print \"unknown cmd {cmd}\n\""));
    }
    Ok(())
}
