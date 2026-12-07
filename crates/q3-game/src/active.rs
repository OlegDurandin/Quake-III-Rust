//! Per-frame client logic: `ClientThink` with `Pmove` (port of
//! `code/game/g_active.c`).

use crate::game::Game;
use crate::{GameImport, Q3Result};
use q3_shared::math::Vec3;

/// g_active.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `G_TouchTriggers`: find all trigger entities that `ent`'s current
/// position touches. Spectators will only interact with teleporters.
pub fn g_touch_triggers(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let ps = *imp.player_state(ent);
    if ps.stats[q3_bg::STAT_HEALTH] <= 0 {
        return Ok(());
    }
    let range = Vec3([40., 40., 52.]);
    let bounds = imp.gentity(ent).r;
    for hit in imp.entities_in_box(ps.origin - range, ps.origin + range, q3_shared::MAX_GENTITIES) {
        let Some(touch) = g.ents[hit].touch else {
            continue;
        };
        let e = imp.gentity(hit);
        if e.r.contents & q3_shared::surfaceflags::CONTENTS_TRIGGER == 0 {
            continue;
        }
        let contact = if e.s.e_type == q3_bg::ET_ITEM {
            q3_bg::bg_player_touches_item(&ps, &e.s, g.level.time)?
        } else {
            imp.entity_contact(ps.origin + bounds.mins, ps.origin + bounds.maxs, hit)
        };
        if contact {
            touch(g, imp, hit, ent, &crate::Trace::default())?;
        }
    }
    Ok(())
}

struct World<'a>(&'a mut dyn GameImport);

impl q3_bg::PmoveEnv for World<'_> {
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, pass: i32, mask: i32) -> crate::Trace {
        self.0.trace(start, mins, maxs, end, pass, mask)
    }

    fn point_contents(&mut self, point: Vec3, pass: i32) -> i32 {
        self.0.point_contents(point, pass)
    }
}

/// `ClientThink_real`: simulate against the server collision world and publish the resulting state.
pub fn move_client(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.clients[ent].pers.connected != crate::local::ClientConnected::Connected {
        return Ok(());
    }
    let mut cmd = g.clients[ent].pers.cmd;
    cmd.server_time = cmd.server_time.clamp(g.level.time - 1000, g.level.time + 200);
    let ps = imp.player_state(ent);
    if cmd.server_time <= ps.command_time {
        return Ok(());
    }
    if g.level.intermissiontime != 0 {
        let cl = &mut g.clients[ent];
        let buttons = cmd.buttons;
        if buttons & !cl.buttons & (q3_bg::BUTTON_ATTACK | q3_bg::BUTTON_USE_HOLDABLE) != 0 {
            cl.ready_to_exit = true;
        }
        cl.buttons = buttons;
        return Ok(());
    }
    if g.clients[ent].sess.session_team == q3_bg::TEAM_SPECTATOR {
        let pressed = cmd.buttons & !g.clients[ent].buttons;
        g.clients[ent].buttons = cmd.buttons;
        if pressed & q3_bg::BUTTON_ATTACK != 0 {
            return crate::cmds::cmd_follow_cycle_f(g, imp, ent, 1);
        }
        if g.clients[ent].sess.spectator_state == crate::local::SpectatorState::Follow {
            return Ok(());
        }
    }
    let ps = imp.player_state(ent);
    let old_events = ps.event_sequence;
    let msec = (cmd.server_time - ps.command_time).min(200);
    let gauntlet = ps.weapon == q3_bg::WP_GAUNTLET
        && ps.pm_type == q3_bg::PM_NORMAL
        && ps.weapon_time <= 0
        && cmd.buttons & (q3_bg::BUTTON_TALK | q3_bg::BUTTON_ATTACK) == q3_bg::BUTTON_ATTACK
        && crate::weapon::check_gauntlet_attack(g, imp, ent)?;
    let mut ps = *imp.player_state(ent);
    ps.gravity = g.cv.g_gravity.integer;
    ps.speed = g.cv.g_speed.integer;
    let mut pm = q3_bg::Pmove::new(&mut ps);
    pm.gauntlet_hit = gauntlet;
    pm.cmd = cmd;
    pm.tracemask = if pm.ps.pm_type == q3_bg::PM_DEAD {
        q3_bg::MASK_PLAYERSOLID & !q3_shared::surfaceflags::CONTENTS_BODY
    } else {
        q3_bg::MASK_PLAYERSOLID
    };
    pm.pmove_fixed = g.cv.pmove_fixed.integer != 0 || g.clients[ent].pers.pmove_fixed;
    pm.pmove_msec = g.cv.pmove_msec.integer.clamp(8, 33);
    q3_bg::pmove(&mut pm, &mut World(imp));
    let contacts = pm.touchents;
    let contact_count = pm.numtouch;
    let entity = imp.gentity_mut(ent);
    entity.r.mins = pm.mins;
    entity.r.maxs = pm.maxs;
    g.ents[ent].watertype = pm.watertype;
    g.ents[ent].waterlevel = pm.waterlevel;
    q3_bg::bg_player_state_to_entity_state(&mut ps, &mut entity.s, true);
    entity.r.current_origin = entity.s.pos.tr_base;
    *imp.player_state_mut(ent) = ps;
    if ps.pm_type == q3_bg::PM_SPECTATOR {
        imp.unlink_entity(ent);
        return Ok(());
    }
    imp.link_entity(ent);
    imp.gentity_mut(ent).r.current_origin = ps.origin;
    if ps.pm_type == q3_bg::PM_DEAD {
        let delay = g.cv.g_forcerespawn.integer;
        if g.level.time > g.clients[ent].respawn_time
            && (cmd.buttons & (q3_bg::BUTTON_ATTACK | q3_bg::BUTTON_USE_HOLDABLE) != 0
                || delay > 0 && g.level.time - g.clients[ent].respawn_time > delay * 1000)
        {
            return crate::client::respawn(g, imp, ent);
        }
        return Ok(());
    }
    for seq in old_events.max(ps.event_sequence - q3_shared::MAX_PS_EVENTS as i32)..ps.event_sequence {
        let event = ps.events[seq as usize % q3_shared::MAX_PS_EVENTS];
        match event {
            q3_bg::EV_FIRE_WEAPON => crate::weapon::fire_weapon(g, imp, ent)?,
            q3_bg::EV_FALL_MEDIUM | q3_bg::EV_FALL_FAR if g.cv.g_dmflags.integer & q3_bg::DF_NO_FALLING == 0 => {
                let damage = if event == q3_bg::EV_FALL_FAR { 10 } else { 5 };
                crate::combat::g_damage(g, imp, ent, None, None, None, None, damage, 0, q3_bg::MOD_FALLING)?;
            }
            _ => {}
        }
    }
    g.clients[ent].time_residual += msec;
    if g.clients[ent].time_residual >= 1000 {
        g.clients[ent].time_residual -= 1000;
        let stats = &mut imp.player_state_mut(ent).stats;
        if g.ents[ent].health > stats[q3_bg::STAT_MAX_HEALTH] {
            g.ents[ent].health -= 1;
        }
        if stats[q3_bg::STAT_ARMOR] > stats[q3_bg::STAT_MAX_HEALTH] {
            stats[q3_bg::STAT_ARMOR] -= 1;
        }
    }
    g_touch_triggers(g, imp, ent)?;
    for &id in &contacts[..contact_count] {
        let id = id as usize;
        if let Some(touch) = g.ents.get(id).and_then(|e| e.touch) {
            touch(g, imp, id, ent, &crate::Trace::default())?;
        }
    }
    Ok(())
}

/// `ClientThink`.
pub fn client_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.clients[ent].pers.cmd = imp.get_usercmd(ent);
    g.clients[ent].last_cmd_time = g.level.time;
    if g.cv.g_synchronous_clients.integer == 0 {
        move_client(g, imp, ent)?;
    }
    Ok(())
}

/// `G_RunClient`.
pub fn g_run_client(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.cv.g_synchronous_clients.integer != 0 {
        g.clients[ent].pers.cmd.server_time = g.level.time;
        move_client(g, imp, ent)?;
    }
    Ok(())
}

/// `ClientEndFrame`.
pub fn client_end_frame(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.clients[ent].pers.connected != crate::local::ClientConnected::Connected {
        return Ok(());
    }
    if g.level.intermissiontime == 0 && g.clients[ent].sess.spectator_state == crate::local::SpectatorState::Follow {
        let target = g.clients[ent].sess.spectator_client;
        if let Ok(i) = usize::try_from(target)
            && i < g.level.maxclients
            && g.clients[i].pers.connected == crate::local::ClientConnected::Connected
            && g.clients[i].sess.session_team != q3_bg::TEAM_SPECTATOR
        {
            let ps = *imp.player_state(i);
            *imp.player_state_mut(ent) = ps;
            imp.player_state_mut(ent).pm_flags |= q3_bg::PMF_FOLLOW;
            return Ok(());
        }
        crate::cmds::stop_following(g, imp, ent);
    }
    let mut ps = *imp.player_state(ent);
    if g.level.time > g.clients[ent].reward_time {
        ps.e_flags &= !crate::team::AWARDS;
    }
    for expiry in &mut ps.powerups {
        if *expiry < g.level.time {
            *expiry = 0;
        }
    }
    ps.stats[q3_bg::STAT_HEALTH] = g.ents[ent].health;
    q3_bg::bg_player_state_to_entity_state(&mut ps, &mut imp.gentity_mut(ent).s, true);
    *imp.player_state_mut(ent) = ps;
    Ok(())
}
