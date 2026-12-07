//! Team play: CTF flags, team scores, locations, team overlay (port of
//! `code/game/g_team.c`).

use crate::local::*;
use q3_bg::*;
use q3_shared::math::Vec3;

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_team.c statics (`teamgame_t teamgame`).
#[derive(Debug, Default)]
pub struct State {
    status: [u8; 2],
}

/// `OtherTeam`.
pub fn other_team(team: i32) -> i32 {
    if team == TEAM_RED {
        TEAM_BLUE
    } else if team == TEAM_BLUE {
        TEAM_RED
    } else {
        team
    }
}

/// `TeamName`.
pub fn team_name(team: i32) -> &'static str {
    match team {
        TEAM_RED => "RED",
        TEAM_BLUE => "BLUE",
        q3_bg::TEAM_SPECTATOR => "SPECTATOR",
        _ => "FREE",
    }
}

/// `OtherTeamName`.
pub fn other_team_name(team: i32) -> &'static str {
    match team {
        TEAM_RED => "BLUE",
        TEAM_BLUE => "RED",
        q3_bg::TEAM_SPECTATOR => "SPECTATOR",
        _ => "FREE",
    }
}

/// `TeamColorString`.
pub fn team_color_string(team: i32) -> &'static str {
    use q3_shared::strings::{S_COLOR_BLUE, S_COLOR_RED, S_COLOR_WHITE, S_COLOR_YELLOW};
    match team {
        TEAM_RED => S_COLOR_RED,
        TEAM_BLUE => S_COLOR_BLUE,
        q3_bg::TEAM_SPECTATOR => S_COLOR_YELLOW,
        _ => S_COLOR_WHITE,
    }
}

/// `AddTeamScore`.
pub fn add_team_score(g: &mut Game, imp: &mut dyn GameImport, origin: Vec3, team: i32, score: i32) -> Q3Result<()> {
    let own = g.level.team_scores[team as usize];
    let other = g.level.team_scores[other_team(team) as usize];
    let sound = if own + score == other {
        GTS_TEAMS_ARE_TIED
    } else if own <= other && own + score > other {
        if team == TEAM_RED {
            GTS_REDTEAM_TOOK_LEAD
        } else {
            GTS_BLUETEAM_TOOK_LEAD
        }
    } else if team == TEAM_RED {
        GTS_REDTEAM_SCORED
    } else {
        GTS_BLUETEAM_SCORED
    };
    flag_sound(g, imp, origin, sound)?;
    g.level.team_scores[team as usize] += score;
    Ok(())
}

/// `OnSameTeam`.
pub fn on_same_team(g: &Game, ent1: usize, ent2: usize) -> bool {
    g.cv.g_gametype.integer >= GT_TEAM
        && g.ents[ent1].client.is_some()
        && g.ents[ent2].client.is_some()
        && g.clients[ent1].sess.session_team == g.clients[ent2].sess.session_team
}

/// `Team_InitGame`.
pub fn team_init_game(g: &mut Game, imp: &mut dyn GameImport) {
    if g.cv.g_gametype.integer == GT_CTF {
        g.team.status = [0; 2];
        imp.set_configstring(CS_FLAGSTATUS, "00");
    }
}

fn flag_tag(team: i32) -> i32 {
    if team == TEAM_RED { PW_REDFLAG } else { PW_BLUEFLAG }
}

fn flag_team(tag: i32) -> i32 {
    if tag == PW_REDFLAG { TEAM_RED } else { TEAM_BLUE }
}

fn flag_status(g: &mut Game, imp: &mut dyn GameImport, team: i32, status: u8) {
    g.team.status[usize::from(team == TEAM_BLUE)] = status;
    let [red, blue] = g.team.status;
    imp.set_configstring(CS_FLAGSTATUS, &format!("{red}{blue}"));
}

fn flag_sound(g: &mut Game, imp: &mut dyn GameImport, origin: Vec3, sound: i32) -> Q3Result<()> {
    let ev = crate::utils::g_temp_entity(g, imp, origin, EV_GLOBAL_TEAM_SOUND)?;
    imp.gentity_mut(ev).s.event_parm = sound;
    imp.gentity_mut(ev).r.sv_flags |= q3_shared::game::SVF_BROADCAST;
    Ok(())
}

pub fn team_check_dropped_item(g: &mut Game, imp: &mut dyn GameImport, dropped: usize) {
    if let Some(item) = g.ents[dropped].item.filter(|i| i.gi_type == IT_TEAM) {
        flag_status(g, imp, flag_team(item.gi_tag), 2);
        g.ents[dropped].nextthink = g.level.time + CTF_FLAG_RETURN_TIME;
        g.ents[dropped].think = Some(team_dropped_flag_think);
    }
}

/// `Team_FragBonuses`.
pub fn team_frag_bonuses(g: &mut Game, imp: &mut dyn GameImport, targ: usize, attacker: usize) -> Q3Result<()> {
    if g.cv.g_gametype.integer != GT_CTF
        || g.ents[attacker].client.is_none()
        || attacker == targ
        || on_same_team(g, targ, attacker)
    {
        return Ok(());
    }
    let team = g.clients[attacker].sess.session_team;
    let origin = imp.gentity(targ).r.current_origin;
    if imp.player_state(targ).powerups[flag_tag(team) as usize] != 0 {
        let ts = &mut g.clients[attacker].pers.team_state;
        ts.lastfraggedcarrier = g.level.time as f32;
        ts.fragcarrier += 1;
        for c in &mut g.clients[..g.level.maxclients] {
            if c.sess.session_team == team {
                c.pers.team_state.lasthurtcarrier = 0.;
            }
        }
        return crate::combat::add_score(g, imp, attacker, origin, CTF_FRAG_CARRIER_BONUS);
    }
    let hurt = g.clients[targ].pers.team_state.lasthurtcarrier;
    let near = |imp: &mut dyn GameImport, at: Vec3, radius: f32| {
        [origin, imp.gentity(attacker).r.current_origin]
            .into_iter()
            .any(|p| (p - at).length_squared() < radius * radius && imp.in_pvs(at, p))
    };
    let flag = g.ents[..g.level.num_entities].iter().position(|e| {
        e.inuse
            && e.flags & FL_DROPPED_ITEM == 0
            && e.item
                .is_some_and(|it| it.gi_type == IT_TEAM && it.gi_tag == flag_tag(team))
    });
    let carrier = (0..g.level.maxclients).find(|&i| {
        i != attacker
            && g.clients[i].sess.session_team == team
            && imp.player_state(i).powerups[flag_tag(other_team(team)) as usize] != 0
    });
    let flag = flag.map(|i| imp.gentity(i).r.current_origin);
    let carrier = carrier.map(|i| imp.gentity(i).r.current_origin);
    let score = if hurt > 0.
        && (g.level.time as f32 - hurt) < CTF_CARRIER_DANGER_PROTECT_TIMEOUT as f32
        && imp.player_state(attacker).powerups[flag_tag(other_team(team)) as usize] == 0
    {
        g.clients[targ].pers.team_state.lasthurtcarrier = 0.;
        g.clients[attacker].pers.team_state.carrierdefense += 1;
        CTF_CARRIER_DANGER_PROTECT_BONUS
    } else if flag.is_some_and(|p| near(imp, p, CTF_TARGET_PROTECT_RADIUS)) {
        g.clients[attacker].pers.team_state.basedefense += 1;
        CTF_FLAG_DEFENSE_BONUS
    } else if carrier.is_some_and(|p| near(imp, p, CTF_ATTACKER_PROTECT_RADIUS)) {
        g.clients[attacker].pers.team_state.carrierdefense += 1;
        CTF_CARRIER_PROTECT_BONUS
    } else {
        return Ok(());
    };
    award(g, imp, attacker, EF_AWARD_DEFEND, PERS_DEFEND_COUNT);
    crate::combat::add_score(g, imp, attacker, origin, score)
}

pub const AWARDS: i32 =
    EF_AWARD_IMPRESSIVE | EF_AWARD_EXCELLENT | EF_AWARD_GAUNTLET | EF_AWARD_ASSIST | EF_AWARD_DEFEND | EF_AWARD_CAP;
fn award(g: &mut Game, imp: &mut dyn GameImport, client: usize, sprite: i32, counter: usize) {
    let ps = imp.player_state_mut(client);
    ps.persistant[counter] += 1;
    ps.e_flags = ps.e_flags & !AWARDS | sprite;
    g.clients[client].reward_time = g.level.time + REWARD_SPRITE_TIME;
}

pub fn team_check_hurt_carrier(g: &mut Game, imp: &dyn GameImport, targ: usize, attacker: Option<usize>) {
    if let Some(i) = attacker
        && g.cv.g_gametype.integer == GT_CTF
        && g.ents[targ].client.is_some()
        && g.ents[i].client.is_some()
        && !on_same_team(g, targ, i)
        && imp.player_state(targ).powerups[flag_tag(g.clients[i].sess.session_team) as usize] != 0
    {
        g.clients[i].pers.team_state.lasthurtcarrier = g.level.time as f32;
    }
}

/// `Team_ReturnFlag`.
fn reset_flag(g: &mut Game, imp: &mut dyn GameImport, team: i32) -> Q3Result<Option<Vec3>> {
    let mut origin = None;
    for i in 0..g.level.num_entities {
        if g.ents[i].inuse
            && g.ents[i]
                .item
                .is_some_and(|it| it.gi_type == IT_TEAM && it.gi_tag == flag_tag(team))
        {
            if g.ents[i].flags & FL_DROPPED_ITEM != 0 {
                crate::utils::g_free_entity(g, imp, i);
            } else {
                crate::items::respawn_item(g, imp, i)?;
                origin = Some(imp.gentity(i).r.current_origin);
            }
        }
    }
    flag_status(g, imp, team, 0);
    Ok(origin)
}

pub fn team_return_flag(g: &mut Game, imp: &mut dyn GameImport, team: i32) -> Q3Result<()> {
    if let Some(origin) = reset_flag(g, imp, team)? {
        flag_sound(
            g,
            imp,
            origin,
            if team == TEAM_RED {
                GTS_BLUE_RETURN
            } else {
                GTS_RED_RETURN
            },
        )?;
    }
    Ok(())
}

pub fn return_carried_flags(g: &mut Game, imp: &mut dyn GameImport, player: usize) -> Q3Result<()> {
    for team in [TEAM_RED, TEAM_BLUE] {
        let slot = flag_tag(team) as usize;
        if imp.player_state(player).powerups[slot] != 0 {
            imp.player_state_mut(player).powerups[slot] = 0;
            team_return_flag(g, imp, team)?;
        }
    }
    Ok(())
}

pub fn team_dropped_flag_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if let Some(item) = g.ents[ent].item {
        team_return_flag(g, imp, flag_team(item.gi_tag))?;
    }
    Ok(())
}

pub fn pickup_team(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let tag = g.ents[ent].item.unwrap().gi_tag;
    let team = flag_team(tag);
    let origin = imp.gentity(ent).r.current_origin;
    if g.clients[other].sess.session_team != team {
        imp.player_state_mut(other).powerups[tag as usize] = i32::MAX;
        g.clients[other].pers.team_state.flagsince = g.level.time as f32;
        flag_status(g, imp, team, 1);
        flag_sound(
            g,
            imp,
            origin,
            if team == TEAM_RED {
                GTS_BLUE_TAKEN
            } else {
                GTS_RED_TAKEN
            },
        )?;
        return Ok(-1);
    }
    if g.ents[ent].flags & FL_DROPPED_ITEM != 0 {
        g.clients[other].pers.team_state.flagrecovery += 1;
        g.clients[other].pers.team_state.lastreturnedflag = g.level.time as f32;
        crate::combat::add_score(g, imp, other, origin, CTF_RECOVERY_BONUS)?;
        team_return_flag(g, imp, team)?;
    } else {
        let enemy = other_team(team);
        let ps = imp.player_state_mut(other);
        if ps.powerups[flag_tag(enemy) as usize] == 0 {
            return Ok(0);
        }
        ps.powerups[flag_tag(enemy) as usize] = 0;
        award(g, imp, other, EF_AWARD_CAP, PERS_CAPTURES);
        g.clients[other].pers.team_state.captures += 1;
        add_team_score(g, imp, origin, team, 1)?;
        reset_flag(g, imp, enemy)?;
        flag_sound(
            g,
            imp,
            origin,
            if team == TEAM_RED {
                GTS_RED_CAPTURE
            } else {
                GTS_BLUE_CAPTURE
            },
        )?;
        crate::combat::add_score(g, imp, other, origin, CTF_CAPTURE_BONUS)?;
        for i in 0..g.level.maxclients {
            if g.clients[i].pers.connected != ClientConnected::Connected {
                continue;
            }
            if g.clients[i].sess.session_team != team {
                g.clients[i].pers.team_state.lasthurtcarrier = 0.;
                continue;
            }
            let ts = g.clients[i].pers.team_state;
            let recent = |time: f32, limit: i32| time > 0. && time + limit as f32 > g.level.time as f32;
            let bonus = if recent(ts.lastreturnedflag, CTF_RETURN_FLAG_ASSIST_TIMEOUT) {
                CTF_RETURN_FLAG_ASSIST_BONUS
            } else if recent(ts.lastfraggedcarrier, CTF_FRAG_CARRIER_ASSIST_TIMEOUT) {
                CTF_FRAG_CARRIER_ASSIST_BONUS
            } else {
                continue;
            };
            award(g, imp, i, EF_AWARD_ASSIST, PERS_ASSIST_COUNT);
            g.clients[i].pers.team_state.assists += 1;
            crate::combat::add_score(g, imp, i, origin, bonus)?;
        }
    }
    Ok(0)
}

/// `Team_GetLocation`: the `target_location` entity closest to `ent` that
/// it can see.
pub fn team_get_location(g: &Game, imp: &mut dyn GameImport, ent: usize) -> Option<usize> {
    let origin = imp.gentity(ent).r.current_origin;
    let mut loc = g.level.location_head;
    let mut nearest = None;
    let mut distance = 3. * 8192. * 8192.;
    while let Some(i) = loc {
        let p = imp.gentity(i).r.current_origin;
        let d = (origin - p).length_squared();
        if d <= distance && imp.in_pvs(origin, p) {
            nearest = Some(i);
            distance = d;
        }
        loc = g.ents[i].next_train;
    }
    nearest
}

/// `SelectCTFSpawnPoint`: the spot and the `(origin, angles)` to spawn at.
pub fn select_ctf_spawn_point(
    g: &mut Game,
    imp: &mut dyn GameImport,
    team: i32,
    state: PlayerTeamStateState,
) -> Q3Result<(usize, Vec3, Vec3)> {
    let classname = match (team, state) {
        (TEAM_RED, PlayerTeamStateState::Begin) => "team_CTF_redplayer",
        (TEAM_RED, _) => "team_CTF_redspawn",
        (TEAM_BLUE, PlayerTeamStateState::Begin) => "team_CTF_blueplayer",
        _ => "team_CTF_bluespawn",
    };
    let mut first = None;
    let mut spots = Vec::new();
    for i in 0..g.level.num_entities {
        if g.ents[i].inuse && g.ents[i].classname == classname {
            first.get_or_insert(i);
            if !crate::client::spot_would_telefrag(g, imp, i) {
                spots.push(i);
            }
        }
    }
    let i = if !spots.is_empty() {
        spots[g.rand() as usize % spots.len()]
    } else if let Some(i) = first {
        i
    } else {
        return crate::client::select_spawn_point(g, imp, Vec3::ZERO);
    };
    let s = imp.gentity(i).s;
    Ok((i, s.origin + Vec3([0., 0., 9.]), s.angles))
}

/// `TeamplayInfoMessage`: format is `tinfo numplayers (clientnum location
/// health armor weapon powerups)*`.
pub fn teamplay_info_message(g: &Game, imp: &mut dyn GameImport, ent: usize) {
    if !g.clients[ent].pers.team_info {
        return;
    }
    let team = g.clients[ent].sess.session_team;
    let mut count = 0;
    let mut rows = String::new();
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected != ClientConnected::Connected || g.clients[i].sess.session_team != team {
            continue;
        }
        let ps = imp.player_state(i);
        let row = format!(
            " {i} {} {} {} {} {}",
            g.clients[i].pers.team_state.location,
            ps.stats[STAT_HEALTH].max(0),
            ps.stats[STAT_ARMOR].max(0),
            ps.weapon,
            imp.gentity(i).s.powerups
        );
        if count == TEAM_MAXOVERLAY || rows.len() + row.len() > 1000 {
            break;
        }
        rows.push_str(&row);
        count += 1;
    }
    imp.send_server_command(Some(ent), &format!("tinfo {count}{rows}"));
}

pub fn check_team_status(g: &mut Game, imp: &mut dyn GameImport) {
    if g.cv.g_gametype.integer < GT_TEAM || g.level.time - g.level.last_team_location_time <= TEAM_LOCATION_UPDATE_TIME
    {
        return;
    }
    g.level.last_team_location_time = g.level.time;
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected == ClientConnected::Connected
            && matches!(g.clients[i].sess.session_team, TEAM_RED | TEAM_BLUE)
        {
            g.clients[i].pers.team_state.location = team_get_location(g, imp, i).map_or(0, |n| g.ents[n].health);
        }
    }
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected == ClientConnected::Connected
            && matches!(g.clients[i].sess.session_team, TEAM_RED | TEAM_BLUE)
        {
            teamplay_info_message(g, imp, i);
        }
    }
}

/// `SP_team_CTF_redplayer`.
pub fn sp_team_ctf_redplayer(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `SP_team_CTF_blueplayer`.
pub fn sp_team_ctf_blueplayer(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `SP_team_CTF_redspawn`.
pub fn sp_team_ctf_redspawn(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `SP_team_CTF_bluespawn`.
pub fn sp_team_ctf_bluespawn(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}
