//! Client connection, spawning and spawn points (port of
//! `code/game/g_client.c`).

use q3_shared::math::Vec3;

use crate::game::Game;
use crate::local::ClientConnected;
use crate::{GameImport, Q3Result};
use q3_bg::*;
use q3_shared::info::{set_value_for_key, value_for_key};

/// g_client.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `SP_info_player_deathmatch`.
pub fn sp_info_player_deathmatch(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if crate::spawn::g_spawn_int(g, "nobots", "0").1 != 0 {
        g.ents[ent].flags |= crate::local::FL_NO_BOTS;
    }
    if crate::spawn::g_spawn_int(g, "nohumans", "0").1 != 0 {
        g.ents[ent].flags |= crate::local::FL_NO_HUMANS;
    }
    Ok(())
}

/// `SP_info_player_start`.
pub fn sp_info_player_start(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].classname = "info_player_deathmatch".into();
    sp_info_player_deathmatch(g, imp, ent)
}

/// `SP_info_player_intermission`.
pub fn sp_info_player_intermission(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `SpotWouldTelefrag`.
pub fn spot_would_telefrag(g: &Game, imp: &mut dyn GameImport, spot: usize) -> bool {
    let origin = imp.gentity(spot).s.origin;
    imp.entities_in_box(
        origin + Vec3([-15., -15., -24.]),
        origin + Vec3([15., 15., 32.]),
        q3_shared::MAX_GENTITIES,
    )
    .into_iter()
    .any(|i| g.ents[i].client.is_some())
}

/// `SelectSpawnPoint`: the spot and the `(origin, angles)` to spawn at.
pub fn select_spawn_point(g: &mut Game, imp: &mut dyn GameImport, avoid_point: Vec3) -> Q3Result<(usize, Vec3, Vec3)> {
    select_ffa_spawn(g, imp, avoid_point, false, false)
}

/// ioquake3 filters spawns reserved for humans or bots while building the candidate list.
fn select_ffa_spawn(
    g: &mut Game,
    imp: &mut dyn GameImport,
    avoid_point: Vec3,
    bot: bool,
    initial: bool,
) -> Q3Result<(usize, Vec3, Vec3)> {
    let excluded = if bot {
        crate::local::FL_NO_BOTS
    } else {
        crate::local::FL_NO_HUMANS
    };
    let mut spots = Vec::new();
    let mut first = None;
    for i in 0..g.level.num_entities as usize {
        if g.ents[i].flags & excluded == 0
            && g.ents[i].inuse
            && g.ents[i].classname.eq_ignore_ascii_case("info_player_deathmatch")
        {
            first.get_or_insert(i);
            if !spot_would_telefrag(g, imp, i) {
                if initial && g.ents[i].spawnflags & 1 != 0 {
                    let s = imp.gentity(i).s;
                    return Ok((i, s.origin + Vec3([0., 0., 9.]), s.angles));
                }
                spots.push((i, (imp.gentity(i).s.origin - avoid_point).length_squared()));
            }
        }
    }
    spots.sort_by(|a, b| b.1.total_cmp(&a.1));
    let i = if spots.is_empty() {
        first.ok_or_else(|| imp.error("Couldn't find a spawn point"))?
    } else {
        let half = spots.len().min(64) / 2;
        spots[(g.random() * half as f32) as usize].0
    };
    let s = imp.gentity(i).s;
    Ok((i, s.origin + Vec3([0., 0., 9.]), s.angles))
}

/// `InitBodyQue`.
pub fn init_body_que(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    for i in 0..crate::local::BODY_QUEUE_SIZE {
        let n = crate::utils::g_spawn(g, imp)?;
        g.ents[n].classname = "bodyque".into();
        g.ents[n].never_free = true;
        g.level.body_que[i] = n;
    }
    Ok(())
}

/// `CopyToBodyQue`.
pub fn copy_to_body_que(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    imp.unlink_entity(ent);
    let player = *imp.gentity(ent);
    if imp.point_contents(player.r.current_origin, -1) & q3_shared::surfaceflags::CONTENTS_NODROP != 0 {
        return Ok(());
    }
    let n = g.level.body_que[g.level.body_que_index];
    g.level.body_que_index = (g.level.body_que_index + 1) % crate::local::BODY_QUEUE_SIZE;
    imp.unlink_entity(n);
    let velocity = imp.player_state(ent).velocity;
    let body = imp.gentity_mut(n);
    body.s = player.s;
    body.s.e_flags = EF_DEAD;
    body.s.number = n as i32;
    body.s.event = 0;
    body.s.loop_sound = 0;
    body.s.powerups = 0;
    body.s.legs_anim = match body.s.legs_anim & !ANIM_TOGGLEBIT {
        BOTH_DEATH1 | BOTH_DEAD1 => BOTH_DEAD1,
        BOTH_DEATH2 | BOTH_DEAD2 => BOTH_DEAD2,
        _ => BOTH_DEAD3,
    };
    body.s.torso_anim = body.s.legs_anim;
    if body.s.ground_entity_num == q3_shared::ENTITYNUM_NONE {
        body.s.pos.tr_type = q3_shared::state::tr_type::GRAVITY;
        body.s.pos.tr_time = g.level.time;
        body.s.pos.tr_delta = velocity;
    } else {
        body.s.pos.tr_type = q3_shared::state::tr_type::STATIONARY;
    }
    body.r.current_origin = body.s.pos.tr_base;
    body.r.owner_num = ent as i32;
    body.r.contents = q3_shared::surfaceflags::CONTENTS_CORPSE;
    body.r.sv_flags = player.r.sv_flags;
    body.r.mins = player.r.mins;
    body.r.maxs = player.r.maxs;
    let health = g.ents[ent].health;
    let corpse = &mut g.ents[n];
    corpse.timestamp = g.level.time;
    corpse.physics_object = true;
    corpse.clipmask = q3_shared::surfaceflags::CONTENTS_SOLID | q3_shared::surfaceflags::CONTENTS_PLAYERCLIP;
    corpse.health = health;
    corpse.takedamage = health > GIB_HEALTH;
    corpse.die = Some(crate::combat::body_die);
    corpse.nextthink = g.level.time + 5000;
    corpse.think = Some(|g, imp, i| {
        if g.level.time - g.ents[i].timestamp > 6500 {
            imp.unlink_entity(i);
            g.ents[i].physics_object = false;
        } else {
            g.ents[i].nextthink = g.level.time + 100;
            imp.gentity_mut(i).s.pos.tr_base[2] -= 1.;
        }
        Ok(())
    });
    imp.link_entity(n);
    Ok(())
}

/// `SetClientViewAngle`.
pub fn set_client_view_angle(g: &mut Game, imp: &mut dyn GameImport, ent: usize, angle: Vec3) {
    let cmd = g.clients[ent].pers.cmd;
    let ps = imp.player_state_mut(ent);
    for i in 0..3 {
        ps.delta_angles[i] = q3_shared::math::angle_to_short(angle[i]).wrapping_sub(cmd.angles[i]);
    }
    ps.viewangles = angle;
    imp.gentity_mut(ent).s.angles = angle;
}

/// `respawn`.
pub fn respawn(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    copy_to_body_que(g, imp, ent)?;
    client_spawn(g, imp, ent)?;
    let position = imp.player_state(ent).origin;
    let effect = crate::utils::g_temp_entity(g, imp, position, EV_PLAYER_TELEPORT_IN)?;
    imp.gentity_mut(effect).s.client_num = ent as i32;
    Ok(())
}

/// `TeamCount`: number of clients on `team`, not counting
/// `ignore_client_num` (-1 for none).
pub fn team_count(g: &Game, ignore_client_num: i32, team: i32) -> i32 {
    g.clients
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            *i as i32 != ignore_client_num
                && c.pers.connected != ClientConnected::Disconnected
                && c.sess.session_team == team
        })
        .count() as i32
}

/// `TeamLeader`.
pub fn team_leader(g: &Game, team: i32) -> i32 {
    g.clients[..g.level.maxclients]
        .iter()
        .position(|c| {
            c.pers.connected != ClientConnected::Disconnected && c.sess.session_team == team && c.sess.team_leader
        })
        .map_or(-1, |i| i as i32)
}

/// `PickTeam`.
pub fn pick_team(g: &Game, ignore_client_num: i32) -> i32 {
    let red = team_count(g, ignore_client_num, TEAM_RED);
    let blue = team_count(g, ignore_client_num, TEAM_BLUE);
    if (blue, g.level.team_scores[TEAM_BLUE as usize]) > (red, g.level.team_scores[TEAM_RED as usize]) {
        TEAM_RED
    } else {
        TEAM_BLUE
    }
}

/// `ClientUserinfoChanged`.
pub fn client_userinfo_changed(g: &mut Game, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
    let info = imp.get_userinfo(client);
    let mut config = String::new();
    let p = &mut g.clients[client].pers;
    let overlay = value_for_key(&info, "teamoverlay");
    p.team_info = overlay.is_empty() || q3_shared::strings::atoi(overlay) != 0;
    p.predict_item_pickup = q3_shared::strings::atoi(value_for_key(&info, "cg_predictItems")) != 0;
    p.netname = value_for_key(&info, "name").chars().take(35).collect();
    if p.netname.trim().is_empty() {
        p.netname = "UnnamedPlayer".into();
    }
    p.max_health = value_for_key(&info, "handicap")
        .parse()
        .ok()
        .filter(|v| (1..=100).contains(v))
        .unwrap_or(100);
    for (key, source, default) in [
        ("model", "model", "sarge"),
        ("hmodel", "headmodel", "sarge"),
        ("c1", "color1", "4"),
        ("c2", "color2", "5"),
    ] {
        let v = value_for_key(&info, source);
        let _ = set_value_for_key(&mut config, key, if v.is_empty() { default } else { v });
    }
    for (key, value) in [
        ("n", p.netname.clone()),
        ("hc", p.max_health.to_string()),
        ("w", g.clients[client].sess.wins.to_string()),
        ("l", g.clients[client].sess.losses.to_string()),
        ("tl", i32::from(g.clients[client].sess.team_leader).to_string()),
        ("t", g.clients[client].sess.session_team.to_string()),
    ] {
        let _ = set_value_for_key(&mut config, key, &value);
    }
    imp.set_configstring(CS_PLAYERS + client, &config);
    Ok(())
}

/// `ClientConnect`: `Some(reason)` denies the connection.
pub fn client_connect(
    g: &mut Game,
    imp: &mut dyn GameImport,
    client: usize,
    first_time: bool,
    is_bot: bool,
) -> Q3Result<Option<String>> {
    let info = imp.get_userinfo(client);
    let local = value_for_key(&info, "ip") == "localhost";
    let password = &g.cv.g_password.string;
    if !local
        && !is_bot
        && !password.is_empty()
        && !password.eq_ignore_ascii_case("none")
        && password != value_for_key(&info, "password")
    {
        return Ok(Some("Invalid password".into()));
    }
    g.clients[client] = Default::default();
    g.clients[client].pers.connected = ClientConnected::Connecting;
    g.clients[client].pers.local_client = local;
    *imp.player_state_mut(client) = Default::default();
    if is_bot {
        let settings = crate::local::BotSettings {
            characterfile: value_for_key(&info, "characterfile").into(),
            skill: value_for_key(&info, "skill").parse().unwrap_or(4.),
            team: value_for_key(&info, "team").into(),
        };
        if !crate::ai_main::bot_ai_setup_client(g, imp, client, &settings, !first_time)? {
            g.clients[client] = Default::default();
            return Ok(Some("Bot AI setup failed".into()));
        }
        imp.gentity_mut(client).r.sv_flags |= q3_shared::game::SVF_BOT;
    }
    g.ents[client].client = Some(client);
    if first_time || g.level.new_session || !crate::session::g_read_session_data(g, imp, client) {
        crate::session::g_init_session_data(g, imp, client, &info, is_bot);
    }
    client_userinfo_changed(g, imp, client)?;
    crate::main::calculate_ranks(g, imp)?;
    Ok(None)
}

/// `ClientBegin`.
pub fn client_begin(g: &mut Game, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
    crate::utils::g_init_gentity(g, imp, client);
    g.clients[client].pers.connected = ClientConnected::Connected;
    g.clients[client].pers.enter_time = g.level.time;
    g.clients[client].pers.team_state.state = crate::local::PlayerTeamStateState::Begin;
    let flags = imp.player_state(client).e_flags;
    *imp.player_state_mut(client) = Default::default();
    imp.player_state_mut(client).e_flags = flags;
    client_spawn(g, imp, client)?;
    if g.level.intermissiontime != 0 {
        crate::main::move_client_to_intermission(g, imp, client);
    }
    crate::main::calculate_ranks(g, imp)
}

/// `ClientSpawn`.
pub fn client_spawn(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let old = *imp.player_state(ent);
    let initial = g.clients[ent].pers.local_client && !g.clients[ent].pers.initial_spawn;
    let bot = imp.gentity(ent).r.sv_flags & q3_shared::game::SVF_BOT != 0;
    let team = g.clients[ent].sess.session_team;
    let (spot, origin, angles) = if team == TEAM_SPECTATOR {
        crate::main::find_intermission_point(g, imp)?;
        (0, g.level.intermission_origin, g.level.intermission_angle)
    } else if g.cv.g_gametype.integer == GT_CTF {
        crate::team::select_ctf_spawn_point(g, imp, team, g.clients[ent].pers.team_state.state)?
    } else {
        select_ffa_spawn(g, imp, old.origin, bot, initial)?
    };
    g.clients[ent].pers.team_state.state = crate::local::PlayerTeamStateState::Active;
    g.clients[ent].pers.initial_spawn = true;
    g.clients[ent].time_residual = 0;
    g.clients[ent].respawn_time = g.level.time;
    imp.unlink_entity(ent);
    let health = g.clients[ent].pers.max_health;
    let ps = imp.player_state_mut(ent);
    *ps = Default::default();
    ps.persistant = old.persistant;
    ps.persistant[PERS_TEAM] = team;
    ps.persistant[PERS_SPAWN_COUNT] += 1;
    ps.event_sequence = old.event_sequence;
    ps.e_flags = (old.e_flags & (EF_TELEPORT_BIT | EF_VOTED | EF_TEAMVOTED)) ^ EF_TELEPORT_BIT;
    ps.client_num = ent as i32;
    ps.origin = origin;
    ps.command_time = g.level.time - 100;
    ps.stats[STAT_MAX_HEALTH] = health;
    ps.stats[STAT_HEALTH] = health + 25;
    ps.stats[STAT_WEAPONS] = (1 << WP_MACHINEGUN) | (1 << WP_GAUNTLET);
    ps.ammo[WP_MACHINEGUN as usize] = if g.cv.g_gametype.integer == GT_TEAM { 50 } else { 100 };
    ps.ammo[WP_GAUNTLET as usize] = -1;
    ps.weapon = WP_MACHINEGUN;
    ps.pm_flags = PMF_RESPAWNED | PMF_TIME_KNOCKBACK;
    ps.pm_time = 100;
    ps.torso_anim = TORSO_STAND;
    ps.legs_anim = LEGS_IDLE;
    ps.ping = old.ping;
    g.ents[ent].inuse = true;
    g.ents[ent].classname = "player".into();
    g.ents[ent].health = health + 25;
    g.ents[ent].takedamage = true;
    g.ents[ent].die = Some(crate::combat::player_die);
    imp.gentity_mut(ent).r.contents = q3_shared::surfaceflags::CONTENTS_BODY;
    imp.gentity_mut(ent).r.mins = Vec3([-15., -15., -24.]);
    imp.gentity_mut(ent).r.maxs = Vec3([15., 15., 32.]);
    crate::utils::g_set_origin(imp, ent, origin);
    if team == TEAM_SPECTATOR {
        imp.player_state_mut(ent).pm_type = PM_SPECTATOR;
        imp.gentity_mut(ent).r.contents = 0;
        g.ents[ent].takedamage = false;
        set_client_view_angle(g, imp, ent, angles);
        return Ok(());
    }
    crate::utils::g_kill_box(g, imp, ent)?;
    crate::utils::g_use_targets(g, imp, Some(spot), Some(ent))?;
    g.clients[ent].pers.cmd = imp.get_usercmd(ent);
    set_client_view_angle(g, imp, ent, angles);
    g.clients[ent].pers.cmd.server_time = g.level.time;
    crate::active::move_client(g, imp, ent)
}

/// `ClientDisconnect`.
pub fn client_disconnect(g: &mut Game, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
    if g.clients[client].pers.connected == ClientConnected::Connected
        && g.clients[client].sess.session_team != TEAM_SPECTATOR
    {
        crate::combat::toss_client_items(g, imp, client)?;
    }
    crate::bot::g_remove_queued_bot_begin(g, client);
    crate::ai_main::bot_ai_shutdown_client(g, imp, client, false)?;
    imp.unlink_entity(client);
    *imp.gentity_mut(client) = Default::default();
    g.ents[client] = Default::default();
    let old_team = g.clients[client].sess.session_team;
    g.clients[client] = Default::default();
    if matches!(old_team, TEAM_RED | TEAM_BLUE) {
        crate::main::check_team_leader(g, imp, old_team)?;
    }
    *imp.player_state_mut(client) = Default::default();
    imp.set_configstring(CS_PLAYERS + client, "");
    crate::main::calculate_ranks(g, imp)
}
