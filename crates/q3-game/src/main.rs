//! Game initialization, the frame, scores, intermission, exit rules and
//! votes (port of `code/game/g_main.c`); `vmMain` is the
//! [`GameExport`] impl of [`Game`].

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use q3_bg::*;
use q3_common::cvar::flags::*;
use q3_common::fs::FsMode;
use q3_shared::game::SVF_BOT;
use q3_shared::math::Vec3;
use q3_shared::strings::S_COLOR_WHITE;
use q3_shared::{ExecWhen, MAX_CLIENTS, MAX_GENTITIES};

use crate::game::Game;
use crate::q_math::vec_to_angles;
use crate::local::*;
use crate::utils::{classname_field, g_find, g_free_entity, g_model_index, g_pick_target, g_sound_index};
use crate::{GameExport, GameImport, Q3Result, VmCvar};

/// g_main.c statics.
#[derive(Debug)]
pub struct State {
    /// `lastMod` of `CheckCvars`.
    pub check_cvars_last_mod: i32,
}

impl Default for State {
    fn default() -> Self {
        State {
            check_cvars_last_mod: -1,
        }
    }
}

/// `cvarTable_t`.
pub struct CvarTableEntry {
    /// The game's copy, if it keeps one.
    pub vm_cvar: Option<fn(&mut Cvars) -> &mut VmCvar>,
    pub cvar_name: &'static str,
    pub default_string: &'static str,
    pub cvar_flags: u32,
    /// Track this variable, and announce if changed.
    pub track_change: bool,
}

const fn cv(
    vm_cvar: Option<fn(&mut Cvars) -> &mut VmCvar>,
    cvar_name: &'static str,
    default_string: &'static str,
    cvar_flags: u32,
    track_change: bool,
) -> CvarTableEntry {
    CvarTableEntry {
        vm_cvar,
        cvar_name,
        default_string,
        cvar_flags,
        track_change,
    }
}

/// `gamedate`: C uses `__DATE__`; the Rust build reports the crate version.
pub const GAMEDATE: &str = concat!("q3-game ", env!("CARGO_PKG_VERSION"));

/// `gameCvarTable` (retail: no MISSIONPACK entries, so no `teamShader`
/// remaps).
pub static GAME_CVAR_TABLE: &[CvarTableEntry] = &[
    // don't override the cheat state set by the system
    cv(Some(|c| &mut c.g_cheats), "sv_cheats", "", 0, false),
    // noset vars
    cv(None, "gamename", GAMEVERSION, SERVERINFO | ROM, false),
    cv(None, "gamedate", GAMEDATE, ROM, false),
    cv(Some(|c| &mut c.g_restarted), "g_restarted", "0", ROM, false),
    cv(None, "sv_mapname", "", SERVERINFO | ROM, false),
    // latched vars
    cv(
        Some(|c| &mut c.g_gametype),
        "g_gametype",
        "0",
        SERVERINFO | USERINFO | LATCH,
        false,
    ),
    cv(
        Some(|c| &mut c.g_maxclients),
        "sv_maxclients",
        "8",
        SERVERINFO | LATCH | ARCHIVE,
        false,
    ),
    cv(
        Some(|c| &mut c.g_max_game_clients),
        "g_maxGameClients",
        "0",
        SERVERINFO | LATCH | ARCHIVE,
        false,
    ),
    // change anytime vars
    cv(Some(|c| &mut c.g_dmflags), "dmflags", "0", SERVERINFO | ARCHIVE, true),
    cv(
        Some(|c| &mut c.g_fraglimit),
        "fraglimit",
        "20",
        SERVERINFO | ARCHIVE | NORESTART,
        true,
    ),
    cv(
        Some(|c| &mut c.g_timelimit),
        "timelimit",
        "0",
        SERVERINFO | ARCHIVE | NORESTART,
        true,
    ),
    cv(
        Some(|c| &mut c.g_capturelimit),
        "capturelimit",
        "8",
        SERVERINFO | ARCHIVE | NORESTART,
        true,
    ),
    cv(
        Some(|c| &mut c.g_synchronous_clients),
        "g_synchronousClients",
        "0",
        SYSTEMINFO,
        false,
    ),
    cv(Some(|c| &mut c.g_friendly_fire), "g_friendlyFire", "0", ARCHIVE, true),
    cv(Some(|c| &mut c.g_team_auto_join), "g_teamAutoJoin", "0", ARCHIVE, false),
    cv(
        Some(|c| &mut c.g_team_force_balance),
        "g_teamForceBalance",
        "0",
        ARCHIVE,
        false,
    ),
    cv(Some(|c| &mut c.g_warmup), "g_warmup", "20", ARCHIVE, true),
    // ioq3 fix: archived like g_warmup
    cv(Some(|c| &mut c.g_do_warmup), "g_doWarmup", "0", ARCHIVE, true),
    cv(Some(|c| &mut c.g_log), "g_log", "games.log", ARCHIVE, false),
    cv(Some(|c| &mut c.g_log_sync), "g_logSync", "0", ARCHIVE, false),
    cv(Some(|c| &mut c.g_password), "g_password", "", USERINFO, false),
    cv(Some(|c| &mut c.g_ban_ips), "g_banIPs", "", ARCHIVE, false),
    cv(Some(|c| &mut c.g_filter_ban), "g_filterBan", "1", ARCHIVE, false),
    cv(Some(|c| &mut c.g_needpass), "g_needpass", "0", SERVERINFO | ROM, false),
    cv(Some(|c| &mut c.g_dedicated), "dedicated", "0", 0, false),
    cv(Some(|c| &mut c.g_speed), "g_speed", "320", 0, true),
    cv(Some(|c| &mut c.g_gravity), "g_gravity", "800", 0, true),
    cv(Some(|c| &mut c.g_knockback), "g_knockback", "1000", 0, true),
    cv(Some(|c| &mut c.g_quadfactor), "g_quadfactor", "3", 0, true),
    cv(Some(|c| &mut c.g_weapon_respawn), "g_weaponrespawn", "5", 0, true),
    cv(
        Some(|c| &mut c.g_weapon_team_respawn),
        "g_weaponTeamRespawn",
        "30",
        0,
        true,
    ),
    cv(Some(|c| &mut c.g_forcerespawn), "g_forcerespawn", "20", 0, true),
    cv(Some(|c| &mut c.g_inactivity), "g_inactivity", "0", 0, true),
    cv(Some(|c| &mut c.g_debug_move), "g_debugMove", "0", 0, false),
    cv(Some(|c| &mut c.g_debug_damage), "g_debugDamage", "0", 0, false),
    cv(Some(|c| &mut c.g_debug_alloc), "g_debugAlloc", "0", 0, false),
    cv(Some(|c| &mut c.g_motd), "g_motd", "", 0, false),
    cv(Some(|c| &mut c.g_blood), "com_blood", "1", 0, false),
    cv(Some(|c| &mut c.g_podium_dist), "g_podiumDist", "80", 0, false),
    cv(Some(|c| &mut c.g_podium_drop), "g_podiumDrop", "70", 0, false),
    cv(Some(|c| &mut c.g_allow_vote), "g_allowVote", "1", ARCHIVE, false),
    cv(Some(|c| &mut c.g_list_entity), "g_listEntity", "0", 0, false),
    cv(Some(|c| &mut c.g_smooth_clients), "g_smoothClients", "1", 0, false),
    cv(Some(|c| &mut c.pmove_fixed), "pmove_fixed", "0", SYSTEMINFO, false),
    cv(Some(|c| &mut c.pmove_msec), "pmove_msec", "8", SYSTEMINFO, false),
    cv(Some(|c| &mut c.g_rankings), "g_rankings", "0", 0, false),
];

/// `G_Printf`: C formats into a 1024 byte buffer.
pub fn g_printf(imp: &mut dyn GameImport, msg: &str) {
    imp.print(q3_shared::strings::truncate(msg, 1023));
}

/// `G_Error`: `return Err(g_error(imp, msg))`. C formats into a 1024
/// byte buffer and calls `trap_Error`, which doesn't return.
pub fn g_error(imp: &mut dyn GameImport, msg: &str) -> q3_common::error::ComError {
    imp.error(q3_shared::strings::truncate(msg, 1023))
}

/// `G_FindTeams`: chain together all entities with a matching team field.
/// Entity teams are used for item groups and multi-entity mover groups.
///
/// All but the first will have the `FL_TEAMSLAVE` flag set and teammaster
/// field set; all but the last will have the teamchain field set to the
/// next one.
///
/// ioq3 fix: starts at `MAX_CLIENTS`, client slots never have a team.
pub fn g_find_teams(g: &mut Game, imp: &mut dyn GameImport) {
    let mut c = 0;
    let mut c2 = 0;
    for i in MAX_CLIENTS..g.level.num_entities {
        let e = &g.ents[i];
        if !e.inuse || e.flags & FL_TEAMSLAVE != 0 {
            continue;
        }
        let Some(team) = e.team.clone() else { continue };
        g.ents[i].teammaster = Some(i);
        c += 1;
        c2 += 1;
        for j in i + 1..g.level.num_entities {
            let e2 = &g.ents[j];
            if !e2.inuse || e2.flags & FL_TEAMSLAVE != 0 {
                continue;
            }
            if e2.team.as_deref() == Some(team.as_str()) {
                c2 += 1;
                g.ents[j].teamchain = g.ents[i].teamchain;
                g.ents[i].teamchain = Some(j);
                g.ents[j].teammaster = Some(i);
                g.ents[j].flags |= FL_TEAMSLAVE;

                // make sure that targets only point at the master
                if let Some(tn) = g.ents[j].targetname.take() {
                    g.ents[i].targetname = Some(tn);
                }
            }
        }
    }

    g_printf(imp, &format!("{c} teams with {c2} entities\n"));
}

/// `G_RemapTeamShaders`: MISSIONPACK only, nothing in retail.
pub fn g_remap_team_shaders(_g: &mut Game, _imp: &mut dyn GameImport) {}

/// `G_RegisterCvars`. (No retail cvar has `teamShader`, so
/// `G_RemapTeamShaders` isn't triggered here.)
pub fn g_register_cvars(g: &mut Game, imp: &mut dyn GameImport) {
    g.cvar_mod_counts = vec![0; GAME_CVAR_TABLE.len()];
    for (i, cv) in GAME_CVAR_TABLE.iter().enumerate() {
        match cv.vm_cvar {
            Some(f) => {
                let vm = f(&mut g.cv);
                imp.cvar_register(Some(vm), cv.cvar_name, cv.default_string, cv.cvar_flags);
                g.cvar_mod_counts[i] = vm.modification_count;
            }
            None => imp.cvar_register(None, cv.cvar_name, cv.default_string, cv.cvar_flags),
        }
    }

    // check some things
    if g.cv.g_gametype.integer < 0 || g.cv.g_gametype.integer >= GT_MAX_GAME_TYPE {
        g_printf(imp, &format!(
            "g_gametype {} is out of range, defaulting to 0\n",
            g.cv.g_gametype.integer
        ));
        imp.cvar_set("g_gametype", "0");
        // ioq3 fix: also refresh the game's copy, which still has the bad value
        imp.cvar_update(&mut g.cv.g_gametype);
    }

    g.level.warmup_modification_count = g.cv.g_warmup.modification_count;
}

/// `G_UpdateCvars`.
pub fn g_update_cvars(g: &mut Game, imp: &mut dyn GameImport) {
    for (i, cv) in GAME_CVAR_TABLE.iter().enumerate() {
        let Some(f) = cv.vm_cvar else { continue };
        let vm = f(&mut g.cv);
        imp.cvar_update(vm);
        if g.cvar_mod_counts[i] != vm.modification_count {
            g.cvar_mod_counts[i] = vm.modification_count;
            if cv.track_change {
                imp.send_server_command(
                    None,
                    &format!("print \"Server: {} changed to {}\n\"", cv.cvar_name, vm.string),
                );
            }
        }
    }
}

/// `G_InitGame`.
///
/// ioq3 fixes: the client slots are named `clientslot` (`g_listEntity`,
/// `entitylist`), and `CS_INTERMISSION` is cleared, so a `map_restart`
/// right after `LogExit` doesn't leave the clients muted.
pub fn g_init_game(
    g: &mut Game,
    imp: &mut dyn GameImport,
    level_time: i32,
    random_seed: i32,
    restart: bool,
) -> Q3Result<()> {
    g_printf(imp, "------- Game Initialization -------\n");
    g_printf(imp, &format!("gamename: {GAMEVERSION}\n"));
    g_printf(imp, &format!("gamedate: {GAMEDATE}\n"));

    g.srand(random_seed);

    g_register_cvars(g, imp);
    g.retail_rules = imp.cvar_variable_integer_value("test_retailRules") != 0;

    crate::svcmds::g_process_ip_bans(g, imp);

    crate::mem::g_init_memory(g);

    // set some level globals
    g.level = LevelLocals {
        time: level_time,
        start_time: level_time,
        ..Default::default()
    };

    g.level.snd_fry = g_sound_index(imp, "sound/player/fry.wav")?; // FIXME standing in lava / slime

    if g.cv.g_gametype.integer != GT_SINGLE_PLAYER && !g.cv.g_log.string.is_empty() {
        let mode = if g.cv.g_log_sync.integer != 0 {
            FsMode::AppendSync
        } else {
            FsMode::Append
        };
        let (f, _) = imp.fs_fopen_file(&g.cv.g_log.string, mode);
        g.level.log_file = f;
        if f == 0 {
            g_printf(imp, &format!("WARNING: Couldn't open logfile: {}\n", g.cv.g_log.string));
        } else {
            let serverinfo = imp.get_serverinfo();
            g_log_printf(g, imp, "------------------------------------------------------------\n");
            g_log_printf(g, imp, &format!("InitGame: {serverinfo}\n"));
        }
    } else {
        g_printf(imp, "Not logging to disk.\n");
    }

    crate::session::g_init_world_session(g, imp);

    // initialize all entities for this game
    g.ents = vec![GEntity::default(); MAX_GENTITIES];

    // initialize all clients for this game
    g.level.maxclients = (g.cv.g_maxclients.integer.max(0) as usize).min(MAX_CLIENTS);
    g.clients = vec![GClient::default(); MAX_CLIENTS];

    // set client fields on player ents
    for i in 0..g.level.maxclients {
        g.ents[i].client = Some(i);
    }

    // ioq3 fix: name the client slots
    for i in 0..MAX_CLIENTS {
        g.ents[i].classname = "clientslot".to_owned();
    }

    // always leave room for the max number of clients, even if they aren't
    // all used, so numbers inside that range are NEVER anything but clients
    g.level.num_entities = MAX_CLIENTS;

    // let the server system know where the entites are
    imp.locate_game_data(g.level.num_entities);

    // reserve some spots for dead player bodies
    crate::client::init_body_que(g, imp)?;

    crate::items::clear_registered_items(g, imp)?;

    // parse the key/value pairs and spawn gentities
    crate::spawn::g_spawn_entities_from_string(g, imp)?;

    // general initialization
    g_find_teams(g, imp);

    // make sure we have flags for CTF, etc
    if g.cv.g_gametype.integer >= GT_TEAM {
        crate::items::g_check_team_items(g, imp)?;
    }

    crate::items::save_registered_items(g, imp);

    g_printf(imp, "-----------------------------------\n");

    if g.cv.g_gametype.integer == GT_SINGLE_PLAYER || imp.cvar_variable_integer_value("com_buildScript") != 0 {
        g_model_index(imp, SP_PODIUM_MODEL)?;
        g_sound_index(imp, "sound/player/gurp1.wav")?;
        g_sound_index(imp, "sound/player/gurp2.wav")?;
    }

    if imp.cvar_variable_integer_value("bot_enable") != 0 {
        crate::ai_main::bot_ai_setup(g, imp, restart)?;
        crate::ai_main::bot_ai_load_map(g, imp, restart)?;
        crate::bot::g_init_bots(g, imp, restart)?;
    }

    g_remap_team_shaders(g, imp);

    // ioq3 fix: clear a stale intermission
    imp.set_configstring(CS_INTERMISSION, "");
    Ok(())
}

/// `G_ShutdownGame`.
pub fn g_shutdown_game(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<()> {
    g_printf(imp, "==== ShutdownGame ====\n");

    if g.level.log_file != 0 {
        g_log_printf(g, imp, "ShutdownGame:\n");
        g_log_printf(g, imp, "------------------------------------------------------------\n");
        imp.fs_fclose_file(g.level.log_file);
        // ioq3 fix: forget the closed handle
        g.level.log_file = 0;
    }

    // write all the client session data so we can get it back
    crate::session::g_write_session_data(g, imp);

    if imp.cvar_variable_integer_value("bot_enable") != 0 {
        crate::ai_main::bot_ai_shutdown(g, imp, restart)?;
    }
    Ok(())
}

// ========================================================================
// PLAYER COUNTING / SCORE SORTING

/// `AddTournamentPlayer`: if there are less than two tournament players,
/// put a spectator in the game and restart.
pub fn add_tournament_player(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    if g.level.num_playing_clients >= 2 {
        return Ok(());
    }

    // never change during intermission
    if g.level.intermissiontime != 0 {
        return Ok(());
    }

    let mut next_in_line: Option<usize> = None;
    for i in 0..g.level.maxclients {
        let client = &g.clients[i];
        if client.pers.connected != ClientConnected::Connected || client.sess.session_team != TEAM_SPECTATOR {
            continue;
        }
        // never select the dedicated follow or scoreboard clients
        if client.sess.spectator_state == SpectatorState::Scoreboard || client.sess.spectator_client < 0 {
            continue;
        }
        if next_in_line.is_none_or(|n| client.sess.spectator_time < g.clients[n].sess.spectator_time) {
            next_in_line = Some(i);
        }
    }

    let Some(next) = next_in_line else {
        return Ok(());
    };

    g.level.warmup_time = -1;

    // set them to free-for-all team
    crate::cmds::set_team(g, imp, next, "f")
}

/// `RemoveTournamentLoser`: make the loser a spectator at the back of the
/// line.
pub fn remove_tournament_loser(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    if g.level.num_playing_clients != 2 {
        return Ok(());
    }
    let client_num = g.level.sorted_clients[1];
    if g.clients[client_num].pers.connected != ClientConnected::Connected {
        return Ok(());
    }
    // make them a spectator
    crate::cmds::set_team(g, imp, client_num, "s")
}

/// `RemoveTournamentWinner`.
#[allow(dead_code)] // unused in C as well
pub fn remove_tournament_winner(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    if g.level.num_playing_clients != 2 {
        return Ok(());
    }
    let client_num = g.level.sorted_clients[0];
    if g.clients[client_num].pers.connected != ClientConnected::Connected {
        return Ok(());
    }
    // make them a spectator
    crate::cmds::set_team(g, imp, client_num, "s")
}

/// `AdjustTournamentScores`.
pub fn adjust_tournament_scores(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    let client_num = g.level.sorted_clients[0];
    if g.clients[client_num].pers.connected == ClientConnected::Connected {
        g.clients[client_num].sess.wins += 1;
        crate::client::client_userinfo_changed(g, imp, client_num)?;
    }

    let client_num = g.level.sorted_clients[1];
    if g.clients[client_num].pers.connected == ClientConnected::Connected {
        g.clients[client_num].sess.losses += 1;
        crate::client::client_userinfo_changed(g, imp, client_num)?;
    }
    Ok(())
}

/// `SortRanks`.
fn sort_ranks(g: &Game, imp: &dyn GameImport, a: usize, b: usize) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let ca = &g.clients[a];
    let cb = &g.clients[b];

    // sort special clients last
    if ca.sess.spectator_state == SpectatorState::Scoreboard || ca.sess.spectator_client < 0 {
        return Greater;
    }
    if cb.sess.spectator_state == SpectatorState::Scoreboard || cb.sess.spectator_client < 0 {
        return Less;
    }

    // then connecting clients
    if ca.pers.connected == ClientConnected::Connecting {
        return Greater;
    }
    if cb.pers.connected == ClientConnected::Connecting {
        return Less;
    }

    // then spectators
    if ca.sess.session_team == TEAM_SPECTATOR && cb.sess.session_team == TEAM_SPECTATOR {
        return ca.sess.spectator_time.cmp(&cb.sess.spectator_time);
    }
    if ca.sess.session_team == TEAM_SPECTATOR {
        return Greater;
    }
    if cb.sess.session_team == TEAM_SPECTATOR {
        return Less;
    }

    // then sort by score
    let sa = imp.player_state(a).persistant[PERS_SCORE];
    let sb = imp.player_state(b).persistant[PERS_SCORE];
    sb.cmp(&sa)
}

/// `CalculateRanks`: recalculates the score ranks of all players. Called
/// on every client connect, begin, disconnect, death, and team change.
pub fn calculate_ranks(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    g.level.follow1 = -1;
    g.level.follow2 = -1;
    g.level.num_connected_clients = 0;
    g.level.num_non_spectator_clients = 0;
    g.level.num_playing_clients = 0;
    g.level.num_voting_clients = 0; // don't count bots
    g.level.numteam_voting_clients = [0; 2];
    for i in 0..g.level.maxclients {
        let cl = &g.clients[i];
        if cl.pers.connected == ClientConnected::Disconnected {
            continue;
        }
        g.level.sorted_clients[g.level.num_connected_clients] = i;
        g.level.num_connected_clients += 1;

        if cl.sess.session_team == TEAM_SPECTATOR {
            continue;
        }
        g.level.num_non_spectator_clients += 1;

        // decide if this should be auto-followed
        if cl.pers.connected == ClientConnected::Connected {
            g.level.num_playing_clients += 1;
            if imp.gentity(i).r.sv_flags & SVF_BOT == 0 {
                g.level.num_voting_clients += 1;
                if cl.sess.session_team == TEAM_RED {
                    g.level.numteam_voting_clients[0] += 1;
                } else if cl.sess.session_team == TEAM_BLUE {
                    g.level.numteam_voting_clients[1] += 1;
                }
            }
            if g.level.follow1 == -1 {
                g.level.follow1 = i as i32;
            } else if g.level.follow2 == -1 {
                g.level.follow2 = i as i32;
            }
        }
    }

    let n = g.level.num_connected_clients;
    let mut sorted = g.level.sorted_clients[..n].to_vec();
    sorted.sort_by(|&a, &b| sort_ranks(g, imp, a, b));
    g.level.sorted_clients[..n].copy_from_slice(&sorted);

    // set the rank value for all clients that are connected and not
    // spectators
    if g.cv.g_gametype.integer >= GT_TEAM {
        // in team games, rank is just the order of the teams, 0=red,
        // 1=blue, 2=tied
        let rank = if g.level.team_scores[TEAM_RED as usize] == g.level.team_scores[TEAM_BLUE as usize] {
            2
        } else if g.level.team_scores[TEAM_RED as usize] > g.level.team_scores[TEAM_BLUE as usize] {
            0
        } else {
            1
        };
        for i in 0..n {
            imp.player_state_mut(g.level.sorted_clients[i]).persistant[PERS_RANK] = rank;
        }
    } else {
        let mut rank = -1;
        let mut score = 0;
        for i in 0..g.level.num_playing_clients {
            let ci = g.level.sorted_clients[i];
            let new_score = imp.player_state(ci).persistant[PERS_SCORE];
            if i == 0 || new_score != score {
                rank = i as i32;
                // assume we aren't tied until the next client is checked
                imp.player_state_mut(ci).persistant[PERS_RANK] = rank;
            } else {
                // we are tied with the previous client
                imp.player_state_mut(g.level.sorted_clients[i - 1]).persistant[PERS_RANK] = rank | RANK_TIED_FLAG;
                imp.player_state_mut(ci).persistant[PERS_RANK] = rank | RANK_TIED_FLAG;
            }
            score = new_score;
            if g.cv.g_gametype.integer == GT_SINGLE_PLAYER && g.level.num_playing_clients == 1 {
                imp.player_state_mut(ci).persistant[PERS_RANK] = rank | RANK_TIED_FLAG;
            }
        }
    }

    // set the CS_SCORES1/2 configstrings, which will be visible to everyone
    if g.cv.g_gametype.integer >= GT_TEAM {
        imp.set_configstring(CS_SCORES1, &g.level.team_scores[TEAM_RED as usize].to_string());
        imp.set_configstring(CS_SCORES2, &g.level.team_scores[TEAM_BLUE as usize].to_string());
    } else if n == 0 {
        imp.set_configstring(CS_SCORES1, &SCORE_NOT_PRESENT.to_string());
        imp.set_configstring(CS_SCORES2, &SCORE_NOT_PRESENT.to_string());
    } else if n == 1 {
        let s = imp.player_state(g.level.sorted_clients[0]).persistant[PERS_SCORE];
        imp.set_configstring(CS_SCORES1, &s.to_string());
        imp.set_configstring(CS_SCORES2, &SCORE_NOT_PRESENT.to_string());
    } else {
        let s1 = imp.player_state(g.level.sorted_clients[0]).persistant[PERS_SCORE];
        let s2 = imp.player_state(g.level.sorted_clients[1]).persistant[PERS_SCORE];
        imp.set_configstring(CS_SCORES1, &s1.to_string());
        imp.set_configstring(CS_SCORES2, &s2.to_string());
    }

    // see if it is time to end the level
    check_exit_rules(g, imp)?;

    // if we are at the intermission, send the new info to everyone
    if g.level.intermissiontime != 0 {
        send_scoreboard_message_to_all_clients(g, imp);
    }
    Ok(())
}

// ========================================================================
// MAP CHANGING

/// `SendScoreboardMessageToAllClients`: at `BeginIntermission` time and
/// whenever ranks are recalculated due to enters/exits/forced team changes.
pub fn send_scoreboard_message_to_all_clients(g: &mut Game, imp: &mut dyn GameImport) {
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected == ClientConnected::Connected {
            crate::cmds::deathmatch_scoreboard_message(g, imp, i);
        }
    }
}

/// `MoveClientToIntermission`: when the intermission starts, this will be
/// called for all players. If a new client connects, this will be called
/// after the spawn function.
pub fn move_client_to_intermission(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else { return };
    // take out of follow mode if needed
    if g.clients[c].sess.spectator_state == SpectatorState::Follow {
        crate::cmds::stop_following(g, imp, ent);
    }

    // move to the spot
    let origin = g.level.intermission_origin;
    let angle = g.level.intermission_angle;
    imp.gentity_mut(ent).s.origin = origin;
    let ps = imp.player_state_mut(c);
    ps.origin = origin;
    ps.viewangles = angle;
    ps.pm_type = PM_INTERMISSION;

    // clean up powerup info
    ps.powerups = [0; q3_shared::MAX_POWERUPS];

    ps.e_flags = 0;
    let e = imp.gentity_mut(ent);
    e.s.e_flags = 0;
    e.s.e_type = ET_GENERAL;
    e.s.modelindex = 0;
    e.s.loop_sound = 0;
    e.s.event = 0;
    e.r.contents = 0;
}

/// `FindIntermissionPoint`: also used for spectator spawns.
pub fn find_intermission_point(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // find the intermission spot
    match g_find(g, None, classname_field, "info_player_intermission") {
        None => {
            // the map creator forgot to put in an intermission point...
            let (_, origin, angles) = crate::client::select_spawn_point(g, imp, Vec3::ZERO)?;
            g.level.intermission_origin = origin;
            g.level.intermission_angle = angles;
        }
        Some(ent) => {
            let s = imp.gentity(ent).s;
            g.level.intermission_origin = s.origin;
            g.level.intermission_angle = s.angles;
            // if it has a target, look towards it
            if let Some(target) = g.ents[ent].target.clone()
                && let Some(t) = g_pick_target(g, imp, Some(&target))
            {
                let dir = imp.gentity(t).s.origin - g.level.intermission_origin;
                g.level.intermission_angle = vec_to_angles(dir);
            }
        }
    }
    Ok(())
}

/// `BeginIntermission`.
///
/// ioq3 fix: the clients are moved to the intermission point before the
/// single player podium is built, so the podium models copy the players'
/// intermission state.
pub fn begin_intermission(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    if g.level.intermissiontime != 0 {
        return Ok(()); // already active
    }

    // if in tournement mode, change the wins / losses
    if g.cv.g_gametype.integer == GT_TOURNAMENT {
        adjust_tournament_scores(g, imp)?;
    }

    g.level.intermissiontime = g.level.time;
    find_intermission_point(g, imp)?;

    // move all clients to the intermission point
    for i in 0..g.level.maxclients {
        if !g.ents[i].inuse {
            continue;
        }
        // respawn if dead
        if g.ents[i].health <= 0 {
            crate::client::respawn(g, imp, i)?;
        }
        move_client_to_intermission(g, imp, i);
    }

    // if single player game
    if g.cv.g_gametype.integer == GT_SINGLE_PLAYER {
        crate::arenas::update_tournament_info(g, imp)?;
        crate::arenas::spawn_models_on_victory_pads(g, imp)?;
    }

    // send the current scoring to all clients
    send_scoreboard_message_to_all_clients(g, imp);
    Ok(())
}

/// `g_maxclients.integer` as a client loop bound (C indexes
/// `level.clients` with it directly).
fn g_maxclients(g: &Game) -> usize {
    g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize
}

/// `ExitLevel`: when the intermission has been exited, the server is
/// either killed or moved to a new level based on the "nextmap" cvar.
///
/// ioq3 fix: when `nextmap` is `map_restart 0` (the single map default of
/// the ui) and a `d1` map rotation exists, start the rotation instead of
/// restarting the same map forever.
pub fn exit_level(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // bot interbreeding
    crate::ai_main::bot_interbreed_end_match(g, imp);

    // if we are running a tournement map, kick the loser to spectator
    // status, which will automatically grab the next spectator and restart
    if g.cv.g_gametype.integer == GT_TOURNAMENT {
        if !g.level.restarted {
            remove_tournament_loser(g, imp)?;
            imp.send_console_command(ExecWhen::Append, "map_restart 0\n");
            g.level.restarted = true;
            g.level.changemap = None;
            g.level.intermissiontime = 0;
        }
        return Ok(());
    }

    let nextmap = imp.cvar_variable_string("nextmap");
    let d1 = imp.cvar_variable_string("d1");

    if nextmap.eq_ignore_ascii_case("map_restart 0") && !d1.is_empty() {
        imp.cvar_set("nextmap", "vstr d2");
        imp.send_console_command(ExecWhen::Append, "vstr d1\n");
    } else {
        imp.send_console_command(ExecWhen::Append, "vstr nextmap\n");
    }

    g.level.changemap = None;
    g.level.intermissiontime = 0;

    // reset all the scores so we don't enter the intermission again
    g.level.team_scores[TEAM_RED as usize] = 0;
    g.level.team_scores[TEAM_BLUE as usize] = 0;
    for i in 0..g_maxclients(g) {
        if g.clients[i].pers.connected != ClientConnected::Connected {
            continue;
        }
        imp.player_state_mut(i).persistant[PERS_SCORE] = 0;
    }

    // we need to do this here before changing to CON_CONNECTING
    crate::session::g_write_session_data(g, imp);

    // change all client states to connecting, so the early players into the
    // next level will know the others aren't done reconnecting
    for i in 0..g_maxclients(g) {
        if g.clients[i].pers.connected == ClientConnected::Connected {
            g.clients[i].pers.connected = ClientConnected::Connecting;
        }
    }
    Ok(())
}

/// `G_LogPrintf`: print to the logfile with a time stamp if it is open
/// (and to the console on a dedicated server).
///
/// ioq3 fix: the time stamp counts from the start of the level
/// (`level.startTime`), not from server start.
pub fn g_log_printf(g: &Game, imp: &mut dyn GameImport, text: &str) {
    let mut sec = (g.level.time - g.level.start_time) / 1000;
    let min = sec / 60;
    sec -= min * 60;
    let tens = sec / 10;
    sec -= tens * 10;

    // C formats into a 1024 byte buffer after the 7 character stamp
    let text = q3_shared::strings::truncate(text, 1024 - 8);
    let string = format!("{min:3}:{tens}{sec} {text}");

    if g.cv.g_dedicated.integer != 0 {
        g_printf(imp, text);
    }

    if g.level.log_file == 0 {
        return;
    }

    imp.fs_write(&q3_shared::latin1::encode(&string), g.level.log_file);
}

/// `LogExit`: append information about this game to the log file.
pub fn log_exit(g: &mut Game, imp: &mut dyn GameImport, string: &str) {
    g_log_printf(g, imp, &format!("Exit: {string}\n"));

    g.level.intermission_queued = g.level.time;

    // this will keep the clients from playing any voice sounds that will
    // get cut off when the queued intermission starts
    imp.set_configstring(CS_INTERMISSION, "1");

    // don't send more than 32 scores (FIXME?)
    let num_sorted = g.level.num_connected_clients.min(32);

    if g.cv.g_gametype.integer >= GT_TEAM {
        g_log_printf(
            g,
            imp,
            &format!(
                "red:{}  blue:{}\n",
                g.level.team_scores[TEAM_RED as usize], g.level.team_scores[TEAM_BLUE as usize]
            ),
        );
    }

    for i in 0..num_sorted {
        let ci = g.level.sorted_clients[i];
        let cl = &g.clients[ci];

        if cl.sess.session_team == TEAM_SPECTATOR {
            continue;
        }
        if cl.pers.connected == ClientConnected::Connecting {
            continue;
        }

        let ps = imp.player_state(ci);
        let ping = if ps.ping < 999 { ps.ping } else { 999 };
        let score = ps.persistant[PERS_SCORE];

        let line = format!("score: {score}  ping: {ping}  client: {ci} {}\n", cl.pers.netname);
        g_log_printf(g, imp, &line);
    }
}

/// `CheckIntermissionExit`: the level will stay at the intermission for a
/// minimum of 5 seconds. If all players wish to continue, the level will
/// then exit; if one or more players have not acknowledged the continue,
/// the game will wait 10 seconds before going on.
///
/// ioq3 fixes: bots are recognized by their own entity (C used
/// `ps.clientNum`, the followed player for spectators), and with only bots
/// connected the level exits after the delay instead of waiting forever.
pub fn check_intermission_exit(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    if g.cv.g_gametype.integer == GT_SINGLE_PLAYER {
        return Ok(());
    }

    // see which players are ready
    let mut ready = 0;
    let mut not_ready = 0;
    let mut ready_mask = 0;
    let mut player_count = 0;
    for i in 0..g_maxclients(g) {
        let cl = &g.clients[i];
        if cl.pers.connected != ClientConnected::Connected {
            continue;
        }
        if imp.gentity(i).r.sv_flags & SVF_BOT != 0 {
            continue;
        }

        player_count += 1;
        if cl.ready_to_exit {
            ready += 1;
            if i < 16 {
                ready_mask |= 1 << i;
            }
        } else {
            not_ready += 1;
        }
    }

    // copy the readyMask to each player's stats so it can be displayed on
    // the scoreboard
    for i in 0..g_maxclients(g) {
        if g.clients[i].pers.connected != ClientConnected::Connected {
            continue;
        }
        imp.player_state_mut(i).stats[STAT_CLIENTS_READY] = ready_mask;
    }

    // never exit in less than five seconds
    if g.level.time < g.level.intermissiontime + 5000 {
        return Ok(());
    }

    // only test ready status when there are real players present
    if player_count > 0 {
        // if nobody wants to go, clear timer
        if ready == 0 {
            g.level.ready_to_exit = false;
            return Ok(());
        }

        // if everyone wants to go, go now
        if not_ready == 0 {
            return exit_level(g, imp);
        }
    }

    // the first person to ready starts the ten second timeout
    if !g.level.ready_to_exit {
        g.level.ready_to_exit = true;
        g.level.exit_time = g.level.time;
    }

    // if we have waited ten seconds since at least one player wanted to
    // exit, go ahead
    if g.level.time < g.level.exit_time + 10000 {
        return Ok(());
    }

    exit_level(g, imp)
}

/// `ScoreIsTied`.
pub fn score_is_tied(g: &Game, imp: &dyn GameImport) -> bool {
    if g.level.num_playing_clients < 2 {
        return false;
    }

    if g.cv.g_gametype.integer >= GT_TEAM {
        return g.level.team_scores[TEAM_RED as usize] == g.level.team_scores[TEAM_BLUE as usize];
    }

    let a = imp.player_state(g.level.sorted_clients[0]).persistant[PERS_SCORE];
    let b = imp.player_state(g.level.sorted_clients[1]).persistant[PERS_SCORE];
    a == b
}

/// `CheckExitRules`: there will be a delay between the time the exit is
/// qualified for and the time everyone is moved to the intermission spot,
/// so you can see the last frag.
///
/// ioq3 fixes: out of range `timelimit` (negative or overflowing the msec
/// product), `fraglimit` and `capturelimit` are reset to 0, and the
/// fraglimit applies with fewer than two players too (a lone player
/// against no one still ends the match).
pub fn check_exit_rules(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // if at the intermission, wait for all non-bots to signal ready, then
    // go to next level
    if g.level.intermissiontime != 0 {
        return check_intermission_exit(g, imp);
    }

    if g.level.intermission_queued != 0 {
        if g.level.time - g.level.intermission_queued >= INTERMISSION_DELAY_TIME {
            g.level.intermission_queued = 0;
            begin_intermission(g, imp)?;
        }
        return Ok(());
    }

    // check for sudden death
    if score_is_tied(g, imp) {
        // always wait for sudden death
        return Ok(());
    }

    if g.cv.g_timelimit.integer < 0 || g.cv.g_timelimit.integer > i32::MAX / 60000 {
        g_printf(
            imp,
            &format!("timelimit {} is out of range, defaulting to 0\n", g.cv.g_timelimit.integer),
        );
        imp.cvar_set("timelimit", "0");
        imp.cvar_update(&mut g.cv.g_timelimit);
    }

    if g.cv.g_timelimit.integer != 0
        && g.level.warmup_time == 0
        && g.level.time - g.level.start_time >= g.cv.g_timelimit.integer * 60000
    {
        imp.send_server_command(None, "print \"Timelimit hit.\n\"");
        log_exit(g, imp, "Timelimit hit.");
        return Ok(());
    }

    if g.cv.g_fraglimit.integer < 0 {
        g_printf(
            imp,
            &format!("fraglimit {} is out of range, defaulting to 0\n", g.cv.g_fraglimit.integer),
        );
        imp.cvar_set("fraglimit", "0");
        imp.cvar_update(&mut g.cv.g_fraglimit);
    }

    if g.cv.g_gametype.integer < GT_CTF && g.cv.g_fraglimit.integer != 0 {
        let fraglimit = g.cv.g_fraglimit.integer;
        if g.level.team_scores[TEAM_RED as usize] >= fraglimit {
            imp.send_server_command(None, "print \"Red hit the fraglimit.\n\"");
            log_exit(g, imp, "Fraglimit hit.");
            return Ok(());
        }

        if g.level.team_scores[TEAM_BLUE as usize] >= fraglimit {
            imp.send_server_command(None, "print \"Blue hit the fraglimit.\n\"");
            log_exit(g, imp, "Fraglimit hit.");
            return Ok(());
        }

        for i in 0..g_maxclients(g) {
            let cl = &g.clients[i];
            if cl.pers.connected != ClientConnected::Connected {
                continue;
            }
            if cl.sess.session_team != TEAM_FREE {
                continue;
            }

            if imp.player_state(i).persistant[PERS_SCORE] >= fraglimit {
                let netname = cl.pers.netname.clone();
                log_exit(g, imp, "Fraglimit hit.");
                imp.send_server_command(
                    None,
                    &format!("print \"{netname}{S_COLOR_WHITE} hit the fraglimit.\n\""),
                );
                return Ok(());
            }
        }
    }

    if g.cv.g_capturelimit.integer < 0 {
        g_printf(
            imp,
            &format!("capturelimit {} is out of range, defaulting to 0\n", g.cv.g_capturelimit.integer),
        );
        imp.cvar_set("capturelimit", "0");
        imp.cvar_update(&mut g.cv.g_capturelimit);
    }

    if g.cv.g_gametype.integer >= GT_CTF && g.cv.g_capturelimit.integer != 0 {
        let capturelimit = g.cv.g_capturelimit.integer;
        if g.level.team_scores[TEAM_RED as usize] >= capturelimit {
            imp.send_server_command(None, "print \"Red hit the capturelimit.\n\"");
            log_exit(g, imp, "Capturelimit hit.");
            return Ok(());
        }

        if g.level.team_scores[TEAM_BLUE as usize] >= capturelimit {
            imp.send_server_command(None, "print \"Blue hit the capturelimit.\n\"");
            log_exit(g, imp, "Capturelimit hit.");
            return Ok(());
        }
    }
    Ok(())
}

// ========================================================================
// FUNCTIONS CALLED EVERY FRAME

/// `CheckTournament`: once a frame, check for changes in tournement player
/// state.
///
/// ioq3 fixes: `g_warmup` 0 or 1 starts the match at once instead of
/// setting a warmup end in the past, and team deathmatch (not only CTF)
/// waits for a player on each team.
pub fn check_tournament(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // check because we run 3 game frames before calling Connect and/or
    // ClientBegin for clients on a map_restart
    if g.level.num_playing_clients == 0 {
        return Ok(());
    }

    if g.cv.g_gametype.integer == GT_TOURNAMENT {
        // pull in a spectator if needed
        if g.level.num_playing_clients < 2 {
            add_tournament_player(g, imp)?;
        }

        // if we don't have two players, go back to "waiting for players"
        if g.level.num_playing_clients != 2 {
            if g.level.warmup_time != -1 {
                g.level.warmup_time = -1;
                imp.set_configstring(CS_WARMUP, &g.level.warmup_time.to_string());
                g_log_printf(g, imp, "Warmup:\n");
            }
            return Ok(());
        }

        if g.level.warmup_time == 0 {
            return Ok(());
        }

        // if the warmup is changed at the console, restart it
        if g.cv.g_warmup.modification_count != g.level.warmup_modification_count {
            g.level.warmup_modification_count = g.cv.g_warmup.modification_count;
            g.level.warmup_time = -1;
        }

        // if all players have arrived, start the countdown
        if g.level.warmup_time < 0 {
            if g.level.num_playing_clients == 2 {
                // fudge by -1 to account for extra delays
                if g.cv.g_warmup.integer > 1 {
                    g.level.warmup_time = g.level.time + (g.cv.g_warmup.integer - 1) * 1000;
                } else {
                    g.level.warmup_time = 0;
                }

                imp.set_configstring(CS_WARMUP, &g.level.warmup_time.to_string());
            }
            return Ok(());
        }

        // if the warmup time has counted down, restart
        if g.level.time > g.level.warmup_time {
            g.level.warmup_time += 10000;
            imp.cvar_set("g_restarted", "1");
            imp.send_console_command(ExecWhen::Append, "map_restart 0\n");
            g.level.restarted = true;
            return Ok(());
        }
    } else if g.cv.g_gametype.integer != GT_SINGLE_PLAYER && g.level.warmup_time != 0 {
        let mut not_enough = false;

        if g.cv.g_gametype.integer >= GT_TEAM {
            let blue = crate::client::team_count(g, -1, TEAM_BLUE);
            let red = crate::client::team_count(g, -1, TEAM_RED);

            if red < 1 || blue < 1 {
                not_enough = true;
            }
        } else if g.level.num_playing_clients < 2 {
            not_enough = true;
        }

        if not_enough {
            if g.level.warmup_time != -1 {
                g.level.warmup_time = -1;
                imp.set_configstring(CS_WARMUP, &g.level.warmup_time.to_string());
                g_log_printf(g, imp, "Warmup:\n");
            }
            return Ok(()); // still waiting for team members
        }

        if g.level.warmup_time == 0 {
            return Ok(());
        }

        // if the warmup is changed at the console, restart it
        if g.cv.g_warmup.modification_count != g.level.warmup_modification_count {
            g.level.warmup_modification_count = g.cv.g_warmup.modification_count;
            g.level.warmup_time = -1;
        }

        // if all players have arrived, start the countdown
        if g.level.warmup_time < 0 {
            // fudge by -1 to account for extra delays
            if g.cv.g_warmup.integer > 1 {
                g.level.warmup_time = g.level.time + (g.cv.g_warmup.integer - 1) * 1000;
            } else {
                g.level.warmup_time = 0;
            }

            imp.set_configstring(CS_WARMUP, &g.level.warmup_time.to_string());
            return Ok(());
        }

        // if the warmup time has counted down, restart
        if g.level.time > g.level.warmup_time {
            g.level.warmup_time += 10000;
            imp.cvar_set("g_restarted", "1");
            imp.send_console_command(ExecWhen::Append, "map_restart 0\n");
            g.level.restarted = true;
            return Ok(());
        }
    }
    Ok(())
}

/// `CheckVote`.
pub fn check_vote(g: &mut Game, imp: &mut dyn GameImport) {
    if g.level.vote_execute_time != 0 && g.level.vote_execute_time < g.level.time {
        g.level.vote_execute_time = 0;
        imp.send_console_command(ExecWhen::Append, &format!("{}\n", g.level.vote_string));
    }
    if g.level.vote_time == 0 {
        return;
    }
    if g.level.time - g.level.vote_time >= VOTE_TIME {
        imp.send_server_command(None, "print \"Vote failed.\n\"");
    } else {
        // ATVI Q3 1.32 Patch #9, WNF
        if g.level.vote_yes > g.level.num_voting_clients / 2 {
            // execute the command, then remove the vote
            imp.send_server_command(None, "print \"Vote passed.\n\"");
            g.level.vote_execute_time = g.level.time + 3000;
        } else if g.level.vote_no >= g.level.num_voting_clients / 2 {
            // same behavior as a timeout
            imp.send_server_command(None, "print \"Vote failed.\n\"");
        } else {
            // still waiting for a majority
            return;
        }
    }
    g.level.vote_time = 0;
    imp.set_configstring(CS_VOTE_TIME, "");
}

/// `PrintTeam`.
pub fn print_team(g: &Game, imp: &mut dyn GameImport, team: i32, message: &str) {
    for i in 0..g.level.maxclients {
        if g.clients[i].sess.session_team != team {
            continue;
        }
        imp.send_server_command(Some(i), message);
    }
}

/// `SetLeader`.
pub fn set_leader(g: &mut Game, imp: &mut dyn GameImport, team: i32, client: usize) -> Q3Result<()> {
    // ioq3 fix: ignore out of range client numbers (from a team vote)
    if client >= g.level.maxclients {
        return Ok(());
    }
    let netname = g.clients[client].pers.netname.clone();
    if g.clients[client].pers.connected == ClientConnected::Disconnected {
        print_team(g, imp, team, &format!("print \"{netname} is not connected\n\""));
        return Ok(());
    }
    if g.clients[client].sess.session_team != team {
        print_team(
            g,
            imp,
            team,
            &format!("print \"{netname} is not on the team anymore\n\""),
        );
        return Ok(());
    }
    for i in 0..g.level.maxclients {
        if g.clients[i].sess.session_team != team {
            continue;
        }
        if g.clients[i].sess.team_leader {
            g.clients[i].sess.team_leader = false;
            crate::client::client_userinfo_changed(g, imp, i)?;
        }
    }
    g.clients[client].sess.team_leader = true;
    crate::client::client_userinfo_changed(g, imp, client)?;
    print_team(g, imp, team, &format!("print \"{netname} is the new team leader\n\""));
    Ok(())
}

/// `CheckTeamLeader`: if `team` has no leader, make the first human (and
/// failing that, the first player) of the team leader.
///
/// ioq3 fix: the fallback to any player only runs when no human was
/// found (C always ran it, so a team could end up with two leaders).
pub fn check_team_leader(g: &mut Game, imp: &mut dyn GameImport, team: i32) -> Q3Result<()> {
    let maxclients = g.level.maxclients;
    let mut i = 0;
    while i < maxclients {
        if g.clients[i].sess.session_team == team && g.clients[i].sess.team_leader {
            break;
        }
        i += 1;
    }
    if i >= maxclients {
        i = 0;
        while i < maxclients {
            if g.clients[i].sess.session_team == team && imp.gentity(i).r.sv_flags & SVF_BOT == 0 {
                g.clients[i].sess.team_leader = true;
                break;
            }
            i += 1;
        }

        if i >= maxclients {
            for i in 0..maxclients {
                if g.clients[i].sess.session_team != team {
                    continue;
                }
                g.clients[i].sess.team_leader = true;
                break;
            }
        }
    }
    Ok(())
}

/// `CheckTeamVote`.
pub fn check_team_vote(g: &mut Game, imp: &mut dyn GameImport, team: i32) -> Q3Result<()> {
    let cs_offset = if team == TEAM_RED {
        0
    } else if team == TEAM_BLUE {
        1
    } else {
        return Ok(());
    };

    if g.level.team_vote_time[cs_offset] == 0 {
        return Ok(());
    }
    if g.level.time - g.level.team_vote_time[cs_offset] >= VOTE_TIME {
        imp.send_server_command(None, "print \"Team vote failed.\n\"");
    } else if g.level.team_vote_yes[cs_offset] > g.level.numteam_voting_clients[cs_offset] / 2 {
        // execute the command, then remove the vote
        imp.send_server_command(None, "print \"Team vote passed.\n\"");
        let s = g.level.team_vote_string[cs_offset].clone();
        if s.starts_with("leader") {
            // set the team leader
            let n = q3_shared::strings::atoi(s.get(7..).unwrap_or(""));
            if let Ok(n) = usize::try_from(n) {
                set_leader(g, imp, team, n)?;
            }
        } else {
            imp.send_console_command(ExecWhen::Append, &format!("{s}\n"));
        }
    } else if g.level.team_vote_no[cs_offset] >= g.level.numteam_voting_clients[cs_offset] / 2 {
        // same behavior as a timeout
        imp.send_server_command(None, "print \"Team vote failed.\n\"");
    } else {
        // still waiting for a majority
        return Ok(());
    }
    g.level.team_vote_time[cs_offset] = 0;
    imp.set_configstring(CS_TEAMVOTE_TIME + cs_offset, "");
    Ok(())
}

/// `CheckCvars`.
pub fn check_cvars(g: &mut Game, imp: &mut dyn GameImport) {
    if g.cv.g_password.modification_count != g.main.check_cvars_last_mod {
        g.main.check_cvars_last_mod = g.cv.g_password.modification_count;
        if !g.cv.g_password.string.is_empty() && !g.cv.g_password.string.eq_ignore_ascii_case("none") {
            imp.cvar_set("g_needpass", "1");
        } else {
            imp.cvar_set("g_needpass", "0");
        }
    }
}

/// `G_RunThink`: runs thinking code for this frame if necessary.
///
/// ioq3 fix: `thinktime` is an `int`; as a `float` large level times lost
/// precision.
pub fn g_run_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let thinktime = g.ents[ent].nextthink;
    if thinktime <= 0 {
        return Ok(());
    }
    if thinktime > g.level.time {
        return Ok(());
    }

    g.ents[ent].nextthink = 0;
    let Some(think) = g.ents[ent].think else {
        return Err(g_error(imp, "NULL ent->think"));
    };
    think(g, imp, ent)
}

/// `G_RunFrame`: advances the non-player objects in the world.
pub fn g_run_frame(g: &mut Game, imp: &mut dyn GameImport, level_time: i32) -> Q3Result<()> {
    // if we are waiting for the level to restart, do nothing
    if g.level.restarted {
        return Ok(());
    }

    g.level.framenum += 1;
    g.level.previous_time = g.level.time;
    g.level.time = level_time;
    let _msec = g.level.time - g.level.previous_time;

    // get any cvar changes
    g_update_cvars(g, imp);

    // go through all allocated objects
    let _start = imp.milliseconds();
    let mut i = 0;
    while i < g.level.num_entities {
        let ent = i;
        i += 1;
        if !g.ents[ent].inuse {
            continue;
        }

        // clear events that are too old
        if g.level.time - g.ents[ent].event_time > EVENT_VALID_MSEC {
            if imp.gentity(ent).s.event != 0 {
                imp.gentity_mut(ent).s.event = 0; // &= EV_EVENT_BITS;
                if let Some(c) = g.ents[ent].client {
                    imp.player_state_mut(c).external_event = 0;
                    // predicted events should never be set to zero
                    // ent->client->ps.events[0] = 0;
                    // ent->client->ps.events[1] = 0;
                }
            }
            if g.ents[ent].free_after_event {
                // tempEntities or dropped items completely go away after
                // their event
                g_free_entity(g, imp, ent);
                continue;
            } else if g.ents[ent].unlink_after_event {
                // items that will respawn will hide themselves after their
                // pickup event
                g.ents[ent].unlink_after_event = false;
                imp.unlink_entity(ent);
            }
        }

        // temporary entities don't think
        if g.ents[ent].free_after_event {
            continue;
        }

        if imp.gentity(ent).r.linked == 0 && g.ents[ent].never_free {
            continue;
        }

        let e_type = imp.gentity(ent).s.e_type;
        if e_type == ET_MISSILE {
            crate::missile::g_run_missile(g, imp, ent)?;
            continue;
        }

        if e_type == ET_ITEM || g.ents[ent].physics_object {
            crate::items::g_run_item(g, imp, ent)?;
            continue;
        }

        if e_type == ET_MOVER {
            crate::mover::g_run_mover(g, imp, ent)?;
            continue;
        }

        if ent < MAX_CLIENTS {
            crate::active::g_run_client(g, imp, ent)?;
            continue;
        }

        g_run_think(g, imp, ent)?;
    }
    let _end = imp.milliseconds();

    let _start = imp.milliseconds();
    // perform final fixups on the players
    for ent in 0..g.level.maxclients {
        if g.ents[ent].inuse {
            crate::active::client_end_frame(g, imp, ent)?;
        }
    }
    let _end = imp.milliseconds();

    // see if it is time to do a tournement restart
    check_tournament(g, imp)?;

    // see if it is time to end the level
    check_exit_rules(g, imp)?;

    // update to team status?
    crate::team::check_team_status(g, imp);

    // cancel vote if timed out
    check_vote(g, imp);

    // check team votes
    check_team_vote(g, imp, TEAM_RED)?;
    check_team_vote(g, imp, TEAM_BLUE)?;

    // for tracking changes
    check_cvars(g, imp);

    if g.cv.g_list_entity.integer != 0 {
        for i in 0..MAX_GENTITIES {
            let classname = &g.ents[i].classname;
            // a NULL classname prints as "(null)" in bg_lib's vsprintf
            let classname = if classname.is_empty() { "(null)" } else { classname.as_str() };
            g_printf(imp, &format!("{i:4}: {classname}\n"));
        }
        imp.cvar_set("g_listEntity", "0");
    }
    Ok(())
}

/// `vmMain`.
impl GameExport for Game {
    fn init(&mut self, imp: &mut dyn GameImport, level_time: i32, random_seed: i32, restart: bool) -> Q3Result<()> {
        g_init_game(self, imp, level_time, random_seed, restart)
    }

    fn shutdown(&mut self, imp: &mut dyn GameImport, restart: bool) -> Q3Result<()> {
        g_shutdown_game(self, imp, restart)
    }

    fn client_connect(
        &mut self,
        imp: &mut dyn GameImport,
        client: usize,
        first_time: bool,
        is_bot: bool,
    ) -> Q3Result<Option<String>> {
        crate::client::client_connect(self, imp, client, first_time, is_bot)
    }

    fn client_begin(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        crate::client::client_begin(self, imp, client)
    }

    fn client_userinfo_changed(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        crate::client::client_userinfo_changed(self, imp, client)
    }

    fn client_disconnect(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        crate::client::client_disconnect(self, imp, client)
    }

    fn client_command(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        crate::cmds::client_command(self, imp, client)
    }

    fn client_think(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        crate::active::client_think(self, imp, client)
    }

    fn run_frame(&mut self, imp: &mut dyn GameImport, level_time: i32) -> Q3Result<()> {
        g_run_frame(self, imp, level_time)
    }

    fn console_command(&mut self, imp: &mut dyn GameImport) -> Q3Result<bool> {
        crate::svcmds::console_command(self, imp)
    }

    fn botai_start_frame(&mut self, imp: &mut dyn GameImport, time: i32) -> Q3Result<i32> {
        Ok(crate::ai_main::bot_ai_start_frame(self, imp, time)? as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cvar_table() {
        assert_eq!(GAME_CVAR_TABLE.len(), 46);
        let mut cvars = Cvars::default();
        let e = GAME_CVAR_TABLE.iter().find(|e| e.cvar_name == "g_gametype").unwrap();
        (e.vm_cvar.unwrap())(&mut cvars).integer = 4;
        assert_eq!(cvars.g_gametype.integer, 4);
    }
}
