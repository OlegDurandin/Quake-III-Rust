//! Client functions that don't happen every frame: spawn points, the body
//! queue, connecting, spawning and disconnecting (port of
//! `code/game/g_client.c`).
//!
//! Retail baseq3 build: the `MISSIONPACK` branches (kamikaze body timer,
//! guard health, persistant powerups, harvester cubes) are not ported.

// C-faithful index loops over level.clients / entity slots.
#![allow(clippy::needless_range_loop)]

use q3_bg::*;
use q3_shared::ENTITYNUM_NONE;
use q3_shared::game::SVF_BOT;
use q3_shared::info::{validate, value_for_key};
use q3_shared::math::{Vec3, angle_to_short};
use q3_shared::state::tr_type;
use q3_shared::strings::{atoi, color_index};
use q3_shared::surfaceflags::{CONTENTS_BODY, CONTENTS_CORPSE, CONTENTS_NODROP, CONTENTS_PLAYERCLIP, CONTENTS_SOLID};
use q3_shared::{ExecWhen, MAX_GENTITIES};

use crate::game::Game;
use crate::local::{
    BODY_QUEUE_SIZE, ClientConnected, FL_NO_BOTS, FL_NO_HUMANS, GClient, MAX_NETNAME, PlayerTeamStateState,
    SpectatorState,
};
use crate::utils::{classname_field, g_find};
use crate::{GameImport, Q3Result};

/// g_client.c statics (none besides the constant player box).
#[derive(Debug, Default)]
pub struct State {}

/// `playerMins`.
const PLAYER_MINS: Vec3 = Vec3([-15., -15., -24.]);
/// `playerMaxs`.
const PLAYER_MAXS: Vec3 = Vec3([15., 15., 32.]);

/// `MAX_SPAWN_POINTS`.
const MAX_SPAWN_POINTS: usize = 128;

/// `QUAKED info_player_deathmatch (1 0 1) (-16 -16 -24) (16 16 32)
/// initial`: potential spawning position for deathmatch games. The first
/// time a player enters the game, they will be at an 'initial' spot.
/// Targets will be fired when someone spawns in on them. "nobots" will
/// prevent bots from using this spot. "nohumans" will prevent non-bots
/// from using this spot.
///
/// `SP_info_player_deathmatch`.
pub fn sp_info_player_deathmatch(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let (_, i) = crate::spawn::g_spawn_int(g, "nobots", "0");
    if i != 0 {
        g.ents[ent].flags |= FL_NO_BOTS;
    }
    let (_, i) = crate::spawn::g_spawn_int(g, "nohumans", "0");
    if i != 0 {
        g.ents[ent].flags |= FL_NO_HUMANS;
    }
    Ok(())
}

/// `SP_info_player_start`: equivalent to `info_player_deathmatch`.
pub fn sp_info_player_start(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].classname = "info_player_deathmatch".into();
    sp_info_player_deathmatch(g, imp, ent)
}

/// `SP_info_player_intermission`: the intermission will be viewed from
/// this point. Target an `info_notnull` for the view direction.
pub fn sp_info_player_intermission(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/*
=======================================================================

  SelectSpawnPoint

=======================================================================
*/

/// `SpotWouldTelefrag`.
pub fn spot_would_telefrag(g: &Game, imp: &mut dyn GameImport, spot: usize) -> bool {
    let origin = imp.gentity(spot).s.origin;
    let touch = imp.entities_in_box(origin + PLAYER_MINS, origin + PLAYER_MAXS, MAX_GENTITIES);
    touch.into_iter().any(|hit| g.ents[hit].client.is_some())
}

/// True if spot `spot` is reserved for the other kind of player (ioq3:
/// `FL_NO_BOTS` / `FL_NO_HUMANS` filtering in the spawn selection).
fn spot_excluded(g: &Game, spot: usize, isbot: bool) -> bool {
    let flags = g.ents[spot].flags;
    (flags & FL_NO_BOTS != 0 && isbot) || (flags & FL_NO_HUMANS != 0 && !isbot)
}

/// The `(origin, angles)` a client spawns at on `spot` (9 units up).
fn spot_origin_angles(imp: &mut dyn GameImport, spot: usize) -> (Vec3, Vec3) {
    let s = imp.gentity(spot).s;
    let mut origin = s.origin;
    origin[2] += 9.;
    (origin, s.angles)
}

/// `SelectNearestDeathmatchSpawnPoint`: find the spot that we DON'T want
/// to use. Unused in C too (`SelectSpawnPoint`'s old body).
#[allow(dead_code)]
pub fn select_nearest_deathmatch_spawn_point(g: &Game, imp: &mut dyn GameImport, from: Vec3) -> Option<usize> {
    let mut nearest_dist = 999999.0f32;
    let mut nearest_spot = None;
    let mut spot = None;
    while let Some(s) = g_find(g, spot, classname_field, "info_player_deathmatch") {
        spot = Some(s);
        let dist = (imp.gentity(s).s.origin - from).length();
        if dist < nearest_dist {
            nearest_dist = dist;
            nearest_spot = Some(s);
        }
    }
    nearest_spot
}

/// `SelectRandomDeathmatchSpawnPoint`: go to a random point that doesn't
/// telefrag.
///
/// ioq3 fix: at most `MAX_SPAWN_POINTS` candidates (C overflowed its
/// array), and spots reserved for the other kind of player are skipped.
#[allow(dead_code)]
pub fn select_random_deathmatch_spawn_point(g: &mut Game, imp: &mut dyn GameImport, isbot: bool) -> Option<usize> {
    let mut spots = Vec::new();
    let mut spot = None;
    while let Some(s) = g_find(g, spot, classname_field, "info_player_deathmatch") {
        if spots.len() >= MAX_SPAWN_POINTS {
            break;
        }
        spot = Some(s);
        if spot_would_telefrag(g, imp, s) {
            continue;
        }
        if spot_excluded(g, s, isbot) {
            // spot is not for this human/bot player
            continue;
        }
        spots.push(s);
    }

    if spots.is_empty() {
        // no spots that won't telefrag
        return g_find(g, None, classname_field, "info_player_deathmatch");
    }

    let selection = g.rand() as usize % spots.len();
    Some(spots[selection])
}

/// `SelectRandomFurthestSpawnPoint`: chooses a player start, deathmatch
/// start, etc. Returns the spot and the `(origin, angles)` to spawn at.
///
/// ioq3 fix: the distance list holds `MAX_SPAWN_POINTS` entries and its
/// insertion no longer lets `numSpots` run past the array (C could write
/// one past the end), and spots reserved for the other kind of player are
/// skipped.
pub fn select_random_furthest_spawn_point(
    g: &mut Game,
    imp: &mut dyn GameImport,
    avoid_point: Vec3,
    isbot: bool,
) -> Q3Result<(usize, Vec3, Vec3)> {
    // (distance, spot), sorted by decreasing distance
    let mut list: Vec<(f32, usize)> = Vec::with_capacity(MAX_SPAWN_POINTS);

    let mut spot = None;
    while let Some(s) = g_find(g, spot, classname_field, "info_player_deathmatch") {
        spot = Some(s);
        if spot_would_telefrag(g, imp, s) {
            continue;
        }
        if spot_excluded(g, s, isbot) {
            // spot is not for this human/bot player
            continue;
        }

        let dist = (imp.gentity(s).s.origin - avoid_point).length();

        match list.iter().position(|&(d, _)| dist > d) {
            Some(i) => {
                if list.len() >= MAX_SPAWN_POINTS {
                    list.truncate(MAX_SPAWN_POINTS - 1);
                }
                list.insert(i, (dist, s));
            }
            None if list.len() < MAX_SPAWN_POINTS => list.push((dist, s)),
            None => {}
        }
    }

    if list.is_empty() {
        let Some(s) = g_find(g, None, classname_field, "info_player_deathmatch") else {
            return Err(imp.error("Couldn't find a spawn point"));
        };
        let (origin, angles) = spot_origin_angles(imp, s);
        return Ok((s, origin, angles));
    }

    // select a random spot from the spawn points furthest away
    let rnd = (g.random() * (list.len() / 2) as f32) as usize;
    let s = list[rnd].1;
    let (origin, angles) = spot_origin_angles(imp, s);
    Ok((s, origin, angles))
}

/// `SelectSpawnPoint`: chooses a player start, deathmatch start, etc.
///
/// ioq3 adds an `isbot` argument; the callers outside this file (the
/// intermission point, the personal teleporter) pass false there, which is
/// what this keeps. `ClientSpawn` and the CTF fallback call
/// [`select_random_furthest_spawn_point`] with the real flag.
pub fn select_spawn_point(g: &mut Game, imp: &mut dyn GameImport, avoid_point: Vec3) -> Q3Result<(usize, Vec3, Vec3)> {
    select_random_furthest_spawn_point(g, imp, avoid_point, false)
}

/// `SelectInitialSpawnPoint`: try to find a spawn point marked 'initial',
/// otherwise use normal spawn selection.
///
/// ioq3 fix: spots reserved for the other kind of player are skipped.
pub fn select_initial_spawn_point(g: &mut Game, imp: &mut dyn GameImport, isbot: bool) -> Q3Result<(usize, Vec3, Vec3)> {
    let mut spot = None;
    while let Some(s) = g_find(g, spot, classname_field, "info_player_deathmatch") {
        spot = Some(s);
        if spot_excluded(g, s, isbot) {
            continue;
        }
        if g.ents[s].spawnflags & 0x01 != 0 {
            break;
        }
    }

    // C leaves `spot` NULL when the loop runs out
    let found = spot.filter(|&s| !spot_excluded(g, s, isbot) && g.ents[s].spawnflags & 0x01 != 0);
    match found {
        Some(s) if !spot_would_telefrag(g, imp, s) => {
            let (origin, angles) = spot_origin_angles(imp, s);
            Ok((s, origin, angles))
        }
        _ => select_random_furthest_spawn_point(g, imp, Vec3::ZERO, isbot),
    }
}

/// `SelectSpectatorSpawnPoint`: the intermission point. C returns a NULL
/// spot.
pub fn select_spectator_spawn_point(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<(Option<usize>, Vec3, Vec3)> {
    crate::main::find_intermission_point(g, imp)?;
    Ok((None, g.level.intermission_origin, g.level.intermission_angle))
}

/*
=======================================================================

BODYQUE

=======================================================================
*/

/// `InitBodyQue`.
pub fn init_body_que(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    g.level.body_que_index = 0;
    for i in 0..BODY_QUEUE_SIZE {
        let ent = crate::utils::g_spawn(g, imp)?;
        g.ents[ent].classname = "bodyque".into();
        g.ents[ent].never_free = true;
        g.level.body_que[i] = ent;
    }
    Ok(())
}

/// `BodySink`: after sitting around for five seconds, fall into the ground
/// and disappear.
pub fn body_sink(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.level.time - g.ents[ent].timestamp > 6500 {
        // the body ques are never actually freed, they are just unlinked
        imp.unlink_entity(ent);
        g.ents[ent].physics_object = false;
        return Ok(());
    }
    g.ents[ent].nextthink = g.level.time + 100;
    imp.gentity_mut(ent).s.pos.tr_base[2] -= 1.;
    Ok(())
}

/// `CopyToBodyQue`: a player is respawning, so make an entity that looks
/// just like the existing corpse to leave behind.
pub fn copy_to_body_que(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    imp.unlink_entity(ent);

    // if client is in a nodrop area, don't leave the body
    let origin = imp.gentity(ent).s.origin;
    let contents = imp.point_contents(origin, -1);
    if contents & CONTENTS_NODROP != 0 {
        return Ok(());
    }

    // grab a body que and cycle to the next one
    let body = g.level.body_que[g.level.body_que_index];
    g.level.body_que_index = (g.level.body_que_index + 1) % BODY_QUEUE_SIZE;

    imp.unlink_entity(body);

    let player = *imp.gentity(ent);
    let velocity = g.ents[ent].client.map(|c| imp.player_state(c).velocity).unwrap_or_default();
    let time = g.level.time;
    {
        let b = imp.gentity_mut(body);
        b.s = player.s;
        b.s.e_flags = EF_DEAD; // clear EF_TALK, etc
        b.s.powerups = 0; // clear powerups
        b.s.loop_sound = 0; // clear lava burning
        b.s.number = body as i32;
        if b.s.ground_entity_num == ENTITYNUM_NONE {
            b.s.pos.tr_type = tr_type::GRAVITY;
            b.s.pos.tr_time = time;
            b.s.pos.tr_delta = velocity;
        } else {
            b.s.pos.tr_type = tr_type::STATIONARY;
        }
        b.s.event = 0;

        // change the animation to the last-frame only, so the sequence
        // doesn't repeat anew for the body
        let anim = match b.s.legs_anim & !ANIM_TOGGLEBIT {
            BOTH_DEATH1 | BOTH_DEAD1 => BOTH_DEAD1,
            BOTH_DEATH2 | BOTH_DEAD2 => BOTH_DEAD2,
            _ => BOTH_DEAD3,
        };
        b.s.torso_anim = anim;
        b.s.legs_anim = anim;

        b.r.sv_flags = player.r.sv_flags;
        b.r.mins = player.r.mins;
        b.r.maxs = player.r.maxs;
        b.r.absmin = player.r.absmin;
        b.r.absmax = player.r.absmax;

        b.r.contents = CONTENTS_CORPSE;
        b.r.owner_num = player.s.number;
        b.r.current_origin = b.s.pos.tr_base;
    }

    let health = g.ents[ent].health;
    let e = &mut g.ents[body];
    e.timestamp = time;
    e.physics_object = true;
    e.physics_bounce = 0.; // don't bounce
    e.clipmask = CONTENTS_SOLID | CONTENTS_PLAYERCLIP;
    e.nextthink = time + 5000;
    e.think = Some(body_sink);
    e.die = Some(crate::combat::body_die);

    // don't take more damage if already gibbed
    e.takedamage = health > GIB_HEALTH;

    imp.link_entity(body);
    Ok(())
}

//======================================================================

/// `SetClientViewAngle`.
pub fn set_client_view_angle(g: &mut Game, imp: &mut dyn GameImport, ent: usize, angle: Vec3) {
    let Some(c) = g.ents[ent].client else {
        return;
    };
    // set the delta angle
    let cmd_angles = g.clients[c].pers.cmd.angles;
    let ps = imp.player_state_mut(c);
    for i in 0..3 {
        let cmd_angle = angle_to_short(angle[i]);
        ps.delta_angles[i] = cmd_angle.wrapping_sub(cmd_angles[i]);
    }
    ps.viewangles = angle;
    imp.gentity_mut(ent).s.angles = angle;
}

/// `respawn` (ioq3 `ClientRespawn`).
///
/// ioq3 fix: the teleport-in effect is made by `ClientSpawn` (only when
/// the client really enters the world), not here; `Game::retail_rules`
/// keeps the retail event after `ClientSpawn`.
pub fn respawn(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    copy_to_body_que(g, imp, ent)?;
    client_spawn(g, imp, ent)?;
    if g.retail_rules {
        retail_teleport_in(g, imp, ent)?;
    }
    Ok(())
}

/// The retail teleport-in effect after `ClientSpawn` in `respawn` and
/// `ClientBegin` (`Game::retail_rules`).
fn retail_teleport_in(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let client = imp.gentity(ent).s.client_num;
    let origin = imp.player_state(client as usize).origin;
    let tent = crate::utils::g_temp_entity(g, imp, origin, EV_PLAYER_TELEPORT_IN)?;
    imp.gentity_mut(tent).s.client_num = client;
    Ok(())
}

/// `TeamCount`: number of players on a team.
pub fn team_count(g: &Game, ignore_client_num: i32, team: i32) -> i32 {
    let mut count = 0;
    for i in 0..g.level.maxclients {
        if i as i32 == ignore_client_num {
            continue;
        }
        if g.clients[i].pers.connected == ClientConnected::Disconnected {
            continue;
        }
        if g.clients[i].sess.session_team == team {
            count += 1;
        }
    }
    count
}

/// `TeamLeader`: the client number of the team leader, -1 if none.
pub fn team_leader(g: &Game, team: i32) -> i32 {
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected == ClientConnected::Disconnected {
            continue;
        }
        if g.clients[i].sess.session_team == team && g.clients[i].sess.team_leader {
            return i as i32;
        }
    }
    -1
}

/// `PickTeam`.
pub fn pick_team(g: &Game, ignore_client_num: i32) -> i32 {
    let blue = team_count(g, ignore_client_num, TEAM_BLUE);
    let red = team_count(g, ignore_client_num, TEAM_RED);

    if blue > red {
        return TEAM_RED;
    }
    if red > blue {
        return TEAM_BLUE;
    }
    // equal team count, so join the team with the lowest score
    if g.level.team_scores[TEAM_BLUE as usize] > g.level.team_scores[TEAM_RED as usize] {
        return TEAM_RED;
    }
    TEAM_BLUE
}

/// ioq3's `Q_IsColorString`: `^` followed by `[0-9a-zA-Z]`.
fn is_color_string(p: &[char]) -> bool {
    p.len() >= 2 && p[0] == q3_shared::strings::COLOR_ESCAPE && p[1].is_ascii_alphanumeric()
}

/// `ClientCleanName`: at most `out_size - 1` characters, no leading
/// spaces, at most three spaces in a row, no black.
///
/// ioq3 fix: rewritten so that it never writes past the buffer, a lone
/// trailing `^` doesn't end the name, colour codes aren't counted as
/// visible characters, and black (`^0`) codes are dropped everywhere.
fn client_clean_name(input: &str, out_size: usize) -> String {
    let mut out: Vec<char> = Vec::with_capacity(out_size);
    let mut colorless_len = 0i32;
    let mut spaces = 0;

    // discard leading spaces
    let mut chars = input.chars().skip_while(|&c| c == ' ').peekable();

    while let Some(&ch) = chars.peek() {
        if out.len() >= out_size - 1 {
            break;
        }
        chars.next();
        out.push(ch);

        if ch == ' ' {
            // don't allow too many consecutive spaces
            if spaces > 2 {
                out.pop();
                continue;
            }
            spaces += 1;
        } else if out.len() > 1 && out[out.len() - 2] == q3_shared::strings::COLOR_ESCAPE {
            if is_color_string(&out[out.len() - 2..]) {
                colorless_len -= 1;

                if color_index(ch) == 0 {
                    // Disallow color black in names to prevent players from
                    // getting advantage playing in front of black
                    // backgrounds
                    out.pop();
                    out.pop();
                    continue;
                }
            } else {
                spaces = 0;
                colorless_len += 1;
            }
        } else {
            spaces = 0;
            colorless_len += 1;
        }
    }

    // don't allow empty names
    if out.is_empty() || colorless_len == 0 {
        return "UnnamedPlayer".into();
    }
    out.into_iter().collect()
}

/// `ClientUserinfoChanged`: called from `ClientConnect` when the player
/// first connects and directly by the server system when the player
/// updates a userinfo variable.
///
/// The game can override any of the settings and call `trap_SetUserinfo`
/// if desired.
///
/// ioq3 fixes: a malformed userinfo drops the client; the "ip" check for
/// the local client moved to `ClientConnect`; bots announce their session
/// team like everyone else (retail re-picked a team from the "team" key
/// every time, which could disagree with the real one); bounded copies of
/// the colour and team name keys.
pub fn client_userinfo_changed(g: &mut Game, imp: &mut dyn GameImport, client_num: usize) -> Q3Result<()> {
    let ent = client_num;
    let Some(client) = g.ents[ent].client else {
        return Ok(());
    };

    let mut userinfo = imp.get_userinfo(client_num);

    // check for malformed or illegal info strings
    if !validate(&userinfo) {
        userinfo = "\\name\\badinfo".into();
        // don't keep those clients and userinfo
        imp.drop_client(client_num, "Invalid userinfo");
    }

    // check the item prediction
    let s = value_for_key(&userinfo, "cg_predictItems");
    g.clients[client].pers.predict_item_pickup = atoi(s) != 0;

    // set name
    let oldname = g.clients[client].pers.netname.clone();
    let s = value_for_key(&userinfo, "name");
    g.clients[client].pers.netname = client_clean_name(s, MAX_NETNAME);

    if g.clients[client].sess.session_team == TEAM_SPECTATOR
        && g.clients[client].sess.spectator_state == SpectatorState::Scoreboard
    {
        g.clients[client].pers.netname = "scoreboard".into();
    }

    if g.clients[client].pers.connected == ClientConnected::Connected && oldname != g.clients[client].pers.netname {
        let msg = format!("print \"{oldname}^7 renamed to {}\n\"", g.clients[client].pers.netname);
        imp.send_server_command(None, &msg);
    }

    // set max health
    let health = atoi(value_for_key(&userinfo, "handicap"));
    let mut max_health = health;
    if !(1..=100).contains(&max_health) {
        max_health = 100;
    }
    g.clients[client].pers.max_health = max_health;
    imp.player_state_mut(client).stats[STAT_MAX_HEALTH] = max_health;

    // set model
    let (model, head_model) = if g.cv.g_gametype.integer >= GT_TEAM {
        (value_for_key(&userinfo, "team_model"), value_for_key(&userinfo, "team_headmodel"))
    } else {
        (value_for_key(&userinfo, "model"), value_for_key(&userinfo, "headmodel"))
    };
    let model = q3_shared::strings::truncate(model, q3_shared::MAX_QPATH - 1).to_owned();
    let head_model = q3_shared::strings::truncate(head_model, q3_shared::MAX_QPATH - 1).to_owned();

    // teamInfo
    let s = value_for_key(&userinfo, "teamoverlay");
    g.clients[client].pers.team_info = s.is_empty() || atoi(s) != 0;

    // team task (0 = none, 1 = offence, 2 = defence)
    let team_task = atoi(value_for_key(&userinfo, "teamtask"));
    // team Leader (1 = leader, 0 is normal player)
    let team_leader = i32::from(g.clients[client].sess.team_leader);

    // colors
    let c1 = value_for_key(&userinfo, "color1");
    let c2 = value_for_key(&userinfo, "color2");

    let red_team = value_for_key(&userinfo, "g_redteam");
    let blue_team = value_for_key(&userinfo, "g_blueteam");

    // send over a subset of the userinfo keys so other clients can print
    // scoreboards, display models, and play custom sounds
    let cl = &g.clients[client];
    let s = if imp.gentity(ent).r.sv_flags & SVF_BOT != 0 {
        format!(
            "n\\{}\\t\\{}\\model\\{model}\\hmodel\\{head_model}\\c1\\{c1}\\c2\\{c2}\\hc\\{}\\w\\{}\\l\\{}\\skill\\{}\\tt\\{team_task}\\tl\\{team_leader}",
            cl.pers.netname,
            cl.sess.session_team,
            cl.pers.max_health,
            cl.sess.wins,
            cl.sess.losses,
            value_for_key(&userinfo, "skill"),
        )
    } else {
        format!(
            "n\\{}\\t\\{}\\model\\{model}\\hmodel\\{head_model}\\g_redteam\\{red_team}\\g_blueteam\\{blue_team}\\c1\\{c1}\\c2\\{c2}\\hc\\{}\\w\\{}\\l\\{}\\tt\\{team_task}\\tl\\{team_leader}",
            cl.pers.netname, cl.sess.session_team, cl.pers.max_health, cl.sess.wins, cl.sess.losses,
        )
    };

    imp.set_configstring(CS_PLAYERS + client_num, &s);

    // this is not the userinfo, more like the configstring actually
    crate::main::g_log_printf(g, imp, &format!("ClientUserinfoChanged: {client_num} {s}\n"));
    Ok(())
}

/// `ClientConnect`: called when a player begins connecting to the server.
/// Called again for every map change or tournament restart.
///
/// The session information will be valid after exit. `None` admits the
/// client, otherwise the reason for denial is returned. Otherwise, the
/// client will be sent the current gamestate and will eventually get to
/// `ClientBegin`. `first_time` is true the very first time a client
/// connects to the server machine, but false on map changes and tournament
/// restarts.
///
/// ioq3 fixes: no password check for bots by `isBot` (the entity flag was
/// not set yet); a still active entity in the slot (a quick reconnect that
/// never got its `ClientDisconnect`) is disconnected first, so carried
/// flags aren't lost; the local client is detected here, and the session
/// is read after the bot is set up.
pub fn client_connect(
    g: &mut Game,
    imp: &mut dyn GameImport,
    client_num: usize,
    first_time: bool,
    is_bot: bool,
) -> Q3Result<Option<String>> {
    let ent = client_num;

    let userinfo = imp.get_userinfo(client_num);

    // IP filtering
    // https://zerowing.idsoftware.com/bugzilla/show_bug.cgi?id=500
    // recommanding PB based IP / GUID banning, the builtin system is pretty
    // limited; check to see if they are on the banned IP list
    let ip = value_for_key(&userinfo, "ip");
    if crate::svcmds::g_filter_packet(g, ip) {
        return Ok(Some("You are banned from this server.".into()));
    }

    // we don't check password for bots and local client
    // NOTE: local client <-> "ip" "localhost"
    //   this means this client is not running in our current process
    if !is_bot && ip != "localhost" {
        // check for a password
        let value = value_for_key(&userinfo, "password");
        let password = &g.cv.g_password.string;
        if !password.is_empty() && !password.eq_ignore_ascii_case("none") && password != value {
            return Ok(Some("Invalid password".into()));
        }
    }

    // if a player reconnects quickly after a disconnect, the client
    // disconnect may never be called, thus flag can get lost in the ether
    if g.ents[ent].inuse {
        crate::main::g_log_printf(g, imp, &format!("Forcing disconnect on active client: {client_num}\n"));
        // so lets just fix up anything that should happen on a disconnect
        client_disconnect(g, imp, client_num)?;
    }

    // they can connect
    g.ents[ent].client = Some(client_num);
    let client = client_num;
    g.clients[client] = GClient::default();
    *imp.player_state_mut(client) = Default::default();

    g.clients[client].pers.connected = ClientConnected::Connecting;

    // check for local client
    if value_for_key(&userinfo, "ip") == "localhost" {
        g.clients[client].pers.local_client = true;
    }

    if is_bot {
        imp.gentity_mut(ent).r.sv_flags |= SVF_BOT;
        g.ents[ent].inuse = true;
        if !crate::bot::g_bot_connect(g, imp, client_num, !first_time)? {
            return Ok(Some("BotConnectfailed".into()));
        }
    }

    // read or initialize the session data
    if first_time || g.level.new_session {
        crate::session::g_init_session_data(g, imp, client, &userinfo);
    }
    crate::session::g_read_session_data(g, imp, client);

    // get and distribute relevant parameters
    crate::main::g_log_printf(g, imp, &format!("ClientConnect: {client_num}\n"));
    client_userinfo_changed(g, imp, client_num)?;

    // don't do the "xxx connected" messages if they were caried over from
    // previous level
    if first_time {
        let msg = format!("print \"{}^7 connected\n\"", g.clients[client].pers.netname);
        imp.send_server_command(None, &msg);
    }

    if g.cv.g_gametype.integer >= GT_TEAM && g.clients[client].sess.session_team != TEAM_SPECTATOR {
        crate::cmds::broadcast_team_change(g, imp, client, -1);
    }

    // count current clients and rank for scoreboard
    crate::main::calculate_ranks(g, imp)?;

    Ok(None)
}

/// `ClientBegin`: called when a client has finished connecting, and is
/// ready to be placed into the level. This will happen every level load,
/// and on transition between teams, but doesn't happen on respawns.
///
/// ioq3 fix: the teleport-in effect moved to `ClientSpawn`, except under
/// `Game::retail_rules`.
pub fn client_begin(g: &mut Game, imp: &mut dyn GameImport, client_num: usize) -> Q3Result<()> {
    let ent = client_num;
    let client = client_num;

    if imp.gentity(ent).r.linked != 0 {
        imp.unlink_entity(ent);
    }
    crate::utils::g_init_gentity(g, imp, ent);
    g.ents[ent].touch = None;
    g.ents[ent].pain = None;
    g.ents[ent].client = Some(client);

    g.clients[client].pers.connected = ClientConnected::Connected;
    g.clients[client].pers.enter_time = g.level.time;
    g.clients[client].pers.team_state.state = PlayerTeamStateState::Begin;

    // save eflags around this, because changing teams will cause this to
    // happen with a valid entity, and we want to make sure the teleport bit
    // is set right so the viewpoint doesn't interpolate through the world
    // to the new position
    let flags = imp.player_state(client).e_flags;
    let ps = imp.player_state_mut(client);
    *ps = Default::default();
    ps.e_flags = flags;

    // locate ent at a spawn point
    client_spawn(g, imp, ent)?;

    if g.retail_rules && g.clients[client].sess.session_team != TEAM_SPECTATOR {
        retail_teleport_in(g, imp, ent)?;
    }
    if g.clients[client].sess.session_team != TEAM_SPECTATOR && g.cv.g_gametype.integer != GT_TOURNAMENT {
        let msg = format!("print \"{}^7 entered the game\n\"", g.clients[client].pers.netname);
        imp.send_server_command(None, &msg);
    }
    crate::main::g_log_printf(g, imp, &format!("ClientBegin: {client_num}\n"));

    // count current clients and rank for scoreboard
    crate::main::calculate_ranks(g, imp)
}

/// `ClientSpawn`: called every time a client is placed fresh in the world:
/// after the first `ClientBegin`, and after each respawn. Initializes all
/// non-persistant parts of `playerState`.
///
/// ioq3 fixes: bots and humans only get spots meant for them without the
/// retail retry loop (which never ended on a map whose spots were all
/// reserved); the kill box, spawn targets, base weapon and teleport-in
/// effect only happen when not at intermission and not a spectator, and
/// the client is linked at its spawn spot before the first think; follow
/// spectators skip the end frame until all clients are back after a
/// `map_restart`.
pub fn client_spawn(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let index = ent;
    let client = g.ents[ent].client.unwrap_or(index);
    let isbot = imp.gentity(ent).r.sv_flags & SVF_BOT != 0;

    // find a spawn point; do it before setting health back up, so farthest
    // ranging doesn't count this client
    let (spawn_point, spawn_origin, spawn_angles) = if g.clients[client].sess.session_team == TEAM_SPECTATOR {
        select_spectator_spawn_point(g, imp)?
    } else if g.cv.g_gametype.integer >= GT_CTF {
        // all base oriented team games use the CTF spawn points
        let team = g.clients[client].sess.session_team;
        let state = g.clients[client].pers.team_state.state;
        let (spot, origin, angles) = crate::team::select_ctf_spawn_point(g, imp, team, state)?;
        (Some(spot), origin, angles)
    } else {
        // the first spawn should be at a good looking spot
        let (spot, origin, angles) = if !g.clients[client].pers.initial_spawn && g.clients[client].pers.local_client {
            g.clients[client].pers.initial_spawn = true;
            select_initial_spawn_point(g, imp, isbot)?
        } else {
            // don't spawn near existing origin if possible
            let avoid = imp.player_state(client).origin;
            select_random_furthest_spawn_point(g, imp, avoid, isbot)?
        };
        (Some(spot), origin, angles)
    };
    g.clients[client].pers.team_state.state = PlayerTeamStateState::Active;

    // always clear the kamikaze flag
    imp.gentity_mut(ent).s.e_flags &= !EF_KAMIKAZE;

    // toggle the teleport bit so the client knows to not lerp and never
    // clear the voted flag
    let old_ps = *imp.player_state(client);
    let mut flags = old_ps.e_flags & (EF_TELEPORT_BIT | EF_VOTED | EF_TEAMVOTED);
    flags ^= EF_TELEPORT_BIT;

    // clear everything but the persistant data
    let saved = g.clients[client].pers.clone();
    let saved_sess = g.clients[client].sess;
    let saved_ping = old_ps.ping;
    let accuracy_hits = g.clients[client].accuracy_hits;
    let accuracy_shots = g.clients[client].accuracy_shots;
    let persistant = old_ps.persistant;
    let event_sequence = old_ps.event_sequence;

    g.clients[client] = GClient::default();
    let cl = &mut g.clients[client];
    cl.pers = saved;
    cl.sess = saved_sess;
    cl.accuracy_hits = accuracy_hits;
    cl.accuracy_shots = accuracy_shots;
    cl.lastkilled_client = -1;
    cl.air_out_time = g.level.time + 12000;
    let session_team = cl.sess.session_team;

    {
        let ps = imp.player_state_mut(client);
        *ps = Default::default();
        ps.ping = saved_ping;
        ps.persistant = persistant;
        ps.event_sequence = event_sequence;
        // increment the spawncount so the client will detect the respawn
        ps.persistant[PERS_SPAWN_COUNT] += 1;
        ps.persistant[PERS_TEAM] = session_team;
    }

    let userinfo = imp.get_userinfo(index);
    // set max health
    let mut max_health = atoi(value_for_key(&userinfo, "handicap"));
    if !(1..=100).contains(&max_health) {
        max_health = 100;
    }
    g.clients[client].pers.max_health = max_health;

    // clear entity values
    {
        let ps = imp.player_state_mut(client);
        ps.stats[STAT_MAX_HEALTH] = max_health;
        ps.e_flags = flags;
    }

    imp.gentity_mut(ent).s.ground_entity_num = ENTITYNUM_NONE;
    {
        let e = &mut g.ents[ent];
        e.client = Some(client);
        e.takedamage = true;
        e.inuse = true;
        e.classname = "player".into();
        e.clipmask = MASK_PLAYERSOLID;
        e.die = Some(crate::combat::player_die);
        e.waterlevel = 0;
        e.watertype = 0;
        e.flags = 0;
    }
    {
        let e = imp.gentity_mut(ent);
        e.r.contents = CONTENTS_BODY;
        e.r.mins = PLAYER_MINS;
        e.r.maxs = PLAYER_MAXS;
    }

    let health = {
        let gametype = g.cv.g_gametype.integer;
        let ps = imp.player_state_mut(client);
        ps.client_num = index as i32;

        ps.stats[STAT_WEAPONS] = 1 << WP_MACHINEGUN;
        ps.ammo[WP_MACHINEGUN as usize] = if gametype == GT_TEAM { 50 } else { 100 };

        ps.stats[STAT_WEAPONS] |= 1 << WP_GAUNTLET;
        ps.ammo[WP_GAUNTLET as usize] = -1;
        ps.ammo[WP_GRAPPLING_HOOK as usize] = -1;

        // health will count down towards max_health
        ps.stats[STAT_HEALTH] = ps.stats[STAT_MAX_HEALTH] + 25;
        ps.stats[STAT_HEALTH]
    };
    g.ents[ent].health = health;

    crate::utils::g_set_origin(imp, ent, spawn_origin);
    imp.player_state_mut(client).origin = spawn_origin;

    // the respawned flag will be cleared after the attack and jump keys
    // come up
    imp.player_state_mut(client).pm_flags |= PMF_RESPAWNED;

    g.clients[client].pers.cmd = imp.get_usercmd(client);
    set_client_view_angle(g, imp, ent, spawn_angles);

    // don't allow full run speed for a bit
    {
        let ps = imp.player_state_mut(client);
        ps.pm_flags |= PMF_TIME_KNOCKBACK;
        ps.pm_time = 100;
    }

    g.clients[client].respawn_time = g.level.time;
    g.clients[client].inactivity_time = g.level.time + g.cv.g_inactivity.integer * 1000;
    g.clients[client].latched_buttons = 0;

    // set default animations
    {
        let ps = imp.player_state_mut(client);
        ps.torso_anim = TORSO_STAND;
        ps.legs_anim = LEGS_IDLE;
    }

    if g.level.intermissiontime == 0 {
        let spectator = g.clients[client].sess.session_team == TEAM_SPECTATOR;
        if !spectator {
            crate::utils::g_kill_box(g, imp, ent)?;
            // force the base weapon up
            {
                let ps = imp.player_state_mut(client);
                ps.weapon = WP_MACHINEGUN;
                ps.weaponstate = WEAPON_READY;
            }
            // fire the targets of the spawn point
            crate::utils::g_use_targets(g, imp, spawn_point, Some(ent))?;
        }
        // select the highest weapon number available, after any spawn given
        // items have fired
        //
        // Deviation from ioq3, which does this only for non-spectators:
        // retail does it for spectators too, and the retail cgame relies on
        // it. ClientBegin resets PERS_SPAWN_COUNT, so joining a team from
        // spectator doesn't trigger CG_Respawn, and the cgame keeps the
        // weapon it selected for the spectator spawn (0 under ioq3: the
        // player can't fire until switching weapons).
        {
            let ps = imp.player_state_mut(client);
            ps.weapon = 1;
            for i in (1..WP_NUM_WEAPONS).rev() {
                if ps.stats[STAT_WEAPONS] & (1 << i) != 0 {
                    ps.weapon = i;
                    break;
                }
            }
        }
        if !spectator {
            // positively link the client, even if the command times are
            // weird
            let origin = imp.player_state(client).origin;
            imp.gentity_mut(ent).r.current_origin = origin;

            if !g.retail_rules {
                let tent = crate::utils::g_temp_entity(g, imp, origin, EV_PLAYER_TELEPORT_IN)?;
                // ClientSpawn emits the ioq3 event before the first conversion of
                // playerState to entityState. The latter still holds zero on first join.
                imp.gentity_mut(tent).s.client_num = index as i32;
            }

            imp.link_entity(ent);
        }
    } else {
        // move players to intermission
        crate::main::move_client_to_intermission(g, imp, ent);
    }

    // run a client frame to drop exactly to the floor, initialize
    // animations and other things
    imp.player_state_mut(client).command_time = g.level.time - 100;
    g.clients[client].pers.cmd.server_time = g.level.time;
    crate::active::client_think(g, imp, index)?;

    // run the presend to set anything else, follow spectators wait until
    // all clients have been reconnected after map_restart
    if g.clients[client].sess.spectator_state != SpectatorState::Follow {
        crate::active::client_end_frame(g, imp, ent)?;
    }

    // clear entity state values
    let shared = imp.shared_mut();
    bg_player_state_to_entity_state(&mut shared.clients[client], &mut shared.entities[ent].s, true);
    Ok(())
}

/// `ClientDisconnect`: called when a player drops from the server. Will
/// not be called between levels.
///
/// This should NOT be called directly by any game logic, call
/// `trap_DropClient()`, which will call this and do server system
/// housekeeping.
///
/// ioq3 fixes: nothing happens for a slot that is already disconnected;
/// when a tournament player leaves during the intermission the match is
/// restarted instead of waiting for a level change that never comes.
pub fn client_disconnect(g: &mut Game, imp: &mut dyn GameImport, client_num: usize) -> Q3Result<()> {
    // cleanup if we are kicking a bot that hasn't spawned yet
    crate::bot::g_remove_queued_bot_begin(g, client_num);

    let ent = client_num;
    let Some(client) = g.ents[ent].client else {
        return Ok(());
    };
    if g.clients[client].pers.connected == ClientConnected::Disconnected {
        return Ok(());
    }

    // stop any following clients
    for i in 0..g.level.maxclients {
        if g.clients[i].sess.session_team == TEAM_SPECTATOR
            && g.clients[i].sess.spectator_state == SpectatorState::Follow
            && g.clients[i].sess.spectator_client == client_num as i32
        {
            crate::cmds::stop_following(g, imp, i);
        }
    }

    // send effect if they were completely connected
    if g.clients[client].pers.connected == ClientConnected::Connected
        && g.clients[client].sess.session_team != TEAM_SPECTATOR
    {
        let origin = imp.player_state(client).origin;
        let tent = crate::utils::g_temp_entity(g, imp, origin, EV_PLAYER_TELEPORT_OUT)?;
        let cn = imp.gentity(ent).s.client_num;
        imp.gentity_mut(tent).s.client_num = cn;

        // They don't get to take powerups with them! Especially important
        // for stuff like CTF flags
        crate::combat::toss_client_items(g, imp, ent)?;
    }

    crate::main::g_log_printf(g, imp, &format!("ClientDisconnect: {client_num}\n"));

    // if we are playing in tourney mode and losing, give a win to the other
    // player
    if g.cv.g_gametype.integer == GT_TOURNAMENT
        && g.level.intermissiontime == 0
        && g.level.warmup_time == 0
        && g.level.sorted_clients[1] == client_num
    {
        let winner = g.level.sorted_clients[0];
        g.clients[winner].sess.wins += 1;
        client_userinfo_changed(g, imp, winner)?;
    }

    if g.cv.g_gametype.integer == GT_TOURNAMENT
        && g.clients[client].sess.session_team == TEAM_FREE
        && g.level.intermissiontime != 0
    {
        imp.send_console_command(ExecWhen::Append, "map_restart 0\n");
        g.level.restarted = true;
        g.level.changemap = None;
        g.level.intermissiontime = 0;
    }

    imp.unlink_entity(ent);
    imp.gentity_mut(ent).s.modelindex = 0;
    g.ents[ent].inuse = false;
    g.ents[ent].classname = "disconnected".into();
    g.clients[client].pers.connected = ClientConnected::Disconnected;
    imp.player_state_mut(client).persistant[PERS_TEAM] = TEAM_FREE;
    g.clients[client].sess.session_team = TEAM_FREE;

    imp.set_configstring(CS_PLAYERS + client_num, "");

    crate::main::calculate_ranks(g, imp)?;

    if imp.gentity(ent).r.sv_flags & SVF_BOT != 0 {
        crate::ai_main::bot_ai_shutdown_client(g, imp, client_num, false)?;
    }
    Ok(())
}
