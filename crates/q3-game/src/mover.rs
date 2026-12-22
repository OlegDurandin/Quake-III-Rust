//! Doors, plats, buttons, trains and other movers (port of
//! `code/game/g_mover.c`).
//!
//! Push moves first, then the binary (two position) movers: doors, plats
//! and buttons rest at `pos1` and are activated to `pos2`. Trains follow
//! `path_corner` chains; static, rotating, bobbing and pendulum brushes
//! use `InitMover` for their common setup.
//!
//! Retail baseq3 build: the MISSIONPACK prox mine pushing
//! (`G_CheckProxMinePosition`, `G_TryPushingProxMine`) is left out.

use q3_bg::*;
use q3_shared::game::{SVF_NOCLIENT, SVF_USE_CURRENT_ORIGIN};
use q3_shared::math::{PITCH, ROLL, Vec3, YAW, add_point_to_bounds, angle_to_short, angle_vectors_vm, radius_from_bounds};
use q3_shared::state::{Trace, tr_type};
use q3_shared::surfaceflags::CONTENTS_TRIGGER;
use q3_shared::{ENTITYNUM_NONE, MAX_GENTITIES};

use crate::game::Game;
use crate::local::{FL_TEAMSLAVE, FRAMETIME, MoverState};
use crate::main::{g_printf, g_run_think};
use crate::spawn::{g_spawn_float, g_spawn_int, g_spawn_string, g_spawn_vector};
use crate::utils::{
    g_add_event, g_find, g_free_entity, g_model_index, g_set_movedir, g_sound_index, g_spawn, g_temp_entity,
    g_use_targets, targetname_field, vtos,
};
use crate::{GameImport, Q3Result};

/// `pushed_t`: an entity's position before a push, to back it out.
#[derive(Debug, Clone, Copy)]
pub struct Pushed {
    pub ent: usize,
    pub origin: Vec3,
    pub angles: Vec3,
    /// `deltayaw`: `ps.delta_angles[YAW]` of a client.
    pub deltayaw: i32,
}

/// g_mover.c statics: `pushed[MAX_GENTITIES]`, with `pushed_p` as its
/// length.
#[derive(Debug, Default)]
pub struct State {
    pub pushed: Vec<Pushed>,
}

/*
===============================================================================

PUSHMOVE

===============================================================================
*/

/// `G_TestEntityPosition`: the entity the given one is stuck in, if any.
pub fn g_test_entity_position(g: &Game, imp: &mut dyn GameImport, ent: usize) -> Option<usize> {
    let mask = if g.ents[ent].clipmask != 0 {
        g.ents[ent].clipmask
    } else {
        MASK_SOLID
    };
    let e = *imp.gentity(ent);
    let origin = match g.ents[ent].client {
        Some(c) => imp.player_state(c).origin,
        None => e.s.pos.tr_base,
    };
    let tr = imp.trace(origin, e.r.mins, e.r.maxs, origin, e.s.number, mask);
    if tr.startsolid {
        return Some(tr.entity_num as usize);
    }
    None
}

/// `G_CreateRotationMatrix`.
pub fn g_create_rotation_matrix(angles: Vec3) -> [Vec3; 3] {
    let (forward, right, up) = angle_vectors_vm(angles);
    [forward, -right, up]
}

/// `G_TransposeMatrix`.
pub fn g_transpose_matrix(matrix: &[Vec3; 3]) -> [Vec3; 3] {
    let mut transpose = [Vec3::ZERO; 3];
    for (i, row) in transpose.iter_mut().enumerate() {
        for j in 0..3 {
            row[j] = matrix[j][i];
        }
    }
    transpose
}

/// `G_RotatePoint`.
pub fn g_rotate_point(point: &mut Vec3, matrix: &[Vec3; 3]) {
    let tvec = *point;
    point[0] = matrix[0].dot(tvec);
    point[1] = matrix[1].dot(tvec);
    point[2] = matrix[2].dot(tvec);
}

/// `G_TryPushingEntity`: false if the move is blocked.
pub fn g_try_pushing_entity(
    g: &mut Game,
    imp: &mut dyn GameImport,
    check: usize,
    pusher: usize,
    move_: Vec3,
    amove: Vec3,
) -> Q3Result<bool> {
    let ps_ = *imp.gentity(pusher);
    let cs = *imp.gentity(check);
    let client = g.ents[check].client;

    // EF_MOVER_STOP will just stop when contacting another entity instead
    // of pushing it, but entities can still ride on top of it
    if ps_.s.e_flags & EF_MOVER_STOP != 0 && cs.s.ground_entity_num != ps_.s.number {
        return Ok(false);
    }

    // save off the old position
    if g.mover.pushed.len() > MAX_GENTITIES {
        return Err(imp.error("pushed_p > &pushed[MAX_GENTITIES]"));
    }
    let mut saved = Pushed {
        ent: check,
        origin: cs.s.pos.tr_base,
        angles: cs.s.apos.tr_base,
        deltayaw: 0,
    };
    if let Some(c) = client {
        let ps = imp.player_state(c);
        saved.deltayaw = ps.delta_angles[YAW];
        saved.origin = ps.origin;
    }
    g.mover.pushed.push(saved);

    // try moving the contacted entity; figure movement due to the
    // pusher's amove
    let transpose = g_create_rotation_matrix(amove);
    let matrix = g_transpose_matrix(&transpose);
    let org = match client {
        Some(c) => imp.player_state(c).origin - ps_.r.current_origin,
        None => cs.s.pos.tr_base - ps_.r.current_origin,
    };
    let mut org2 = org;
    g_rotate_point(&mut org2, &matrix);
    let move2 = org2 - org;

    // add movement
    {
        let e = imp.gentity_mut(check);
        e.s.pos.tr_base += move_;
        e.s.pos.tr_base += move2;
    }
    if let Some(c) = client {
        let ps = imp.player_state_mut(c);
        ps.origin += move_;
        ps.origin += move2;
        // make sure the client's view rotates when on a rotating mover
        ps.delta_angles[YAW] = ps.delta_angles[YAW].wrapping_add(angle_to_short(amove[YAW]));
    }

    // may have pushed them off an edge (ioq3: ENTITYNUM_NONE, not -1)
    if cs.s.ground_entity_num != ps_.s.number {
        imp.gentity_mut(check).s.ground_entity_num = ENTITYNUM_NONE;
    }

    let block = g_test_entity_position(g, imp, check);
    if block.is_none() {
        // pushed ok
        let origin = match client {
            Some(c) => imp.player_state(c).origin,
            None => imp.gentity(check).s.pos.tr_base,
        };
        imp.gentity_mut(check).r.current_origin = origin;
        imp.link_entity(check);
        return Ok(true);
    }

    // if it is ok to leave in the old position, do it; this is only
    // relevant for riding entities, not pushed ones (sliding trapdoors)
    {
        let e = imp.gentity_mut(check);
        e.s.pos.tr_base = saved.origin;
        e.s.apos.tr_base = saved.angles;
    }
    if let Some(c) = client {
        imp.player_state_mut(c).origin = saved.origin;
    }
    let block = g_test_entity_position(g, imp, check);
    if block.is_none() {
        imp.gentity_mut(check).s.ground_entity_num = ENTITYNUM_NONE;
        g.mover.pushed.pop();
        return Ok(true);
    }

    // blocked
    Ok(false)
}

/// `G_MoverPush`: objects need to be moved back on a failed push,
/// otherwise riders would continue to slide. If false is returned,
/// `obstacle` is the blocking entity.
pub fn g_mover_push(
    g: &mut Game,
    imp: &mut dyn GameImport,
    pusher: usize,
    move_: Vec3,
    amove: Vec3,
    obstacle: &mut Option<usize>,
) -> Q3Result<bool> {
    *obstacle = None;

    let p = *imp.gentity(pusher);
    let mut mins = Vec3::ZERO;
    let mut maxs = Vec3::ZERO;
    let mut total_mins = Vec3::ZERO;
    let mut total_maxs = Vec3::ZERO;

    // mins/maxs are the bounds at the destination, totalMins/totalMaxs the
    // bounds for the entire move
    if p.r.current_angles != Vec3::ZERO || amove != Vec3::ZERO {
        let radius = radius_from_bounds(p.r.mins, p.r.maxs);
        for i in 0..3 {
            mins[i] = p.r.current_origin[i] + move_[i] - radius;
            maxs[i] = p.r.current_origin[i] + move_[i] + radius;
            total_mins[i] = mins[i] - move_[i];
            total_maxs[i] = maxs[i] - move_[i];
        }
    } else {
        for i in 0..3 {
            mins[i] = p.r.absmin[i] + move_[i];
            maxs[i] = p.r.absmax[i] + move_[i];
        }
        total_mins = p.r.absmin;
        total_maxs = p.r.absmax;
        for i in 0..3 {
            if move_[i] > 0.0 {
                total_maxs[i] += move_[i];
            } else {
                total_mins[i] += move_[i];
            }
        }
    }

    // unlink the pusher so we don't get it in the entityList
    imp.unlink_entity(pusher);

    let entity_list = imp.entities_in_box(total_mins, total_maxs, MAX_GENTITIES);

    // move the pusher to its final position
    {
        let e = imp.gentity_mut(pusher);
        e.r.current_origin += move_;
        e.r.current_angles += amove;
    }
    imp.link_entity(pusher);

    // see if any solid entities are inside the final position
    for check in entity_list {
        let cs = *imp.gentity(check);
        // only push items and players
        if cs.s.e_type != ET_ITEM && cs.s.e_type != ET_PLAYER && !g.ents[check].physics_object {
            continue;
        }

        // if the entity is standing on the pusher, it will definitely be
        // moved
        if cs.s.ground_entity_num != imp.gentity(pusher).s.number {
            // see if the ent needs to be tested
            if cs.r.absmin[0] >= maxs[0]
                || cs.r.absmin[1] >= maxs[1]
                || cs.r.absmin[2] >= maxs[2]
                || cs.r.absmax[0] <= mins[0]
                || cs.r.absmax[1] <= mins[1]
                || cs.r.absmax[2] <= mins[2]
            {
                continue;
            }
            // see if the ent's bbox is inside the pusher's final position;
            // this does allow a fast moving object to pass through a thin
            // entity...
            if g_test_entity_position(g, imp, check).is_none() {
                continue;
            }
        }

        // the entity needs to be pushed
        if g_try_pushing_entity(g, imp, check, pusher, move_, amove)? {
            continue;
        }

        // the move was blocked by an entity

        // bobbing entities are instant-kill and never get blocked
        let ps_ = imp.gentity(pusher).s;
        if ps_.pos.tr_type == tr_type::SINE || ps_.apos.tr_type == tr_type::SINE {
            crate::combat::g_damage(g, imp, check, Some(pusher), Some(pusher), None, None, 99999, 0, MOD_CRUSH)?;
            continue;
        }

        // save off the obstacle so we can call the block function (crush,
        // etc)
        *obstacle = Some(check);

        // move back any entities we already moved; go backwards, so if the
        // same entity was pushed twice, it goes back to the original
        // position
        for i in (0..g.mover.pushed.len()).rev() {
            let p = g.mover.pushed[i];
            {
                let e = imp.gentity_mut(p.ent);
                e.s.pos.tr_base = p.origin;
                e.s.apos.tr_base = p.angles;
            }
            if let Some(c) = g.ents[p.ent].client {
                let ps = imp.player_state_mut(c);
                ps.delta_angles[YAW] = p.deltayaw;
                ps.origin = p.origin;
            }
            imp.link_entity(p.ent);
        }
        return Ok(false);
    }

    Ok(true)
}

/// `G_MoverTeam`.
pub fn g_mover_team(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let mut obstacle = None;

    // make sure all team slaves can move before committing any moves or
    // calling any think functions; if the move is blocked, all moved
    // objects will be backed out
    g.mover.pushed.clear();
    let mut part = Some(ent);
    while let Some(pn) = part {
        // get current position
        let e = *imp.gentity(pn);
        let origin = bg_evaluate_trajectory(&e.s.pos, g.level.time)?;
        let angles = bg_evaluate_trajectory(&e.s.apos, g.level.time)?;
        let move_ = origin - e.r.current_origin;
        let amove = angles - e.r.current_angles;
        if !g_mover_push(g, imp, pn, move_, amove, &mut obstacle)? {
            break; // move was blocked
        }
        part = g.ents[pn].teamchain;
    }

    if part.is_some() {
        // go back to the previous position
        let dt = g.level.time - g.level.previous_time;
        let mut part = Some(ent);
        while let Some(pn) = part {
            let mut e = *imp.gentity(pn);
            e.s.pos.tr_time += dt;
            e.s.apos.tr_time += dt;
            let origin = bg_evaluate_trajectory(&e.s.pos, g.level.time)?;
            let angles = bg_evaluate_trajectory(&e.s.apos, g.level.time)?;
            {
                let s = imp.gentity_mut(pn);
                s.s.pos.tr_time = e.s.pos.tr_time;
                s.s.apos.tr_time = e.s.apos.tr_time;
                s.r.current_origin = origin;
                s.r.current_angles = angles;
            }
            imp.link_entity(pn);
            part = g.ents[pn].teamchain;
        }

        // if the pusher has a "blocked" function, call it
        if let (Some(blocked), Some(obstacle)) = (g.ents[ent].blocked, obstacle) {
            blocked(g, imp, ent, obstacle)?;
        }
        return Ok(());
    }

    // the move succeeded
    let mut part = Some(ent);
    while let Some(pn) = part {
        // call the reached function if time is at or past end point
        let pos = imp.gentity(pn).s.pos;
        if pos.tr_type == tr_type::LINEAR_STOP
            && g.level.time >= pos.tr_time + pos.tr_duration
            && let Some(reached) = g.ents[pn].reached
        {
            reached(g, imp, pn)?;
        }
        part = g.ents[pn].teamchain;
    }
    Ok(())
}

/// `G_RunMover`.
pub fn g_run_mover(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // if not a team captain, don't do anything, because the captain will
    // handle everything
    if g.ents[ent].flags & FL_TEAMSLAVE != 0 {
        return Ok(());
    }

    // if stationary at one of the positions, don't move anything
    let s = imp.gentity(ent).s;
    if s.pos.tr_type != tr_type::STATIONARY || s.apos.tr_type != tr_type::STATIONARY {
        g_mover_team(g, imp, ent)?;
    }

    // check think function
    g_run_think(g, imp, ent)
}

/*
============================================================================

GENERAL MOVERS

Doors, plats, and buttons are all binary (two position) movers.
Pos1 is "at rest", pos2 is "activated".
============================================================================
*/

/// `SetMoverState`.
pub fn set_mover_state(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    mover_state: MoverState,
    time: i32,
) -> Q3Result<()> {
    g.ents[ent].mover_state = mover_state;
    let (pos1, pos2) = (g.ents[ent].pos1, g.ents[ent].pos2);
    let mut pos = imp.gentity(ent).s.pos;
    pos.tr_time = time;
    match mover_state {
        MoverState::Pos1 => {
            pos.tr_base = pos1;
            pos.tr_type = tr_type::STATIONARY;
        }
        MoverState::Pos2 => {
            pos.tr_base = pos2;
            pos.tr_type = tr_type::STATIONARY;
        }
        MoverState::OneToTwo => {
            pos.tr_base = pos1;
            let f = 1000.0 / pos.tr_duration as f32;
            pos.tr_delta = (pos2 - pos1) * f;
            pos.tr_type = tr_type::LINEAR_STOP;
        }
        MoverState::TwoToOne => {
            pos.tr_base = pos2;
            let f = 1000.0 / pos.tr_duration as f32;
            pos.tr_delta = (pos1 - pos2) * f;
            pos.tr_type = tr_type::LINEAR_STOP;
        }
    }
    let origin = bg_evaluate_trajectory(&pos, g.level.time)?;
    let e = imp.gentity_mut(ent);
    e.s.pos = pos;
    e.r.current_origin = origin;
    imp.link_entity(ent);
    Ok(())
}

/// `MatchTeam`: all entities in a mover team will move from pos1 to pos2
/// in the same amount of time.
pub fn match_team(
    g: &mut Game,
    imp: &mut dyn GameImport,
    team_leader: usize,
    mover_state: MoverState,
    time: i32,
) -> Q3Result<()> {
    let mut slave = Some(team_leader);
    while let Some(s) = slave {
        set_mover_state(g, imp, s, mover_state, time)?;
        slave = g.ents[s].teamchain;
    }
    Ok(())
}

/// `ReturnToPos1` (a `ThinkFn`).
pub fn return_to_pos1(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    match_team(g, imp, ent, MoverState::TwoToOne, g.level.time)?;

    // looping sound
    imp.gentity_mut(ent).s.loop_sound = g.ents[ent].sound_loop;

    // starting sound
    if g.ents[ent].sound2to1 != 0 {
        let sound = g.ents[ent].sound2to1;
        g_add_event(g, imp, ent, EV_GENERAL_SOUND, sound);
    }
    Ok(())
}

/// `Reached_BinaryMover` (a `ReachedFn`).
pub fn reached_binary_mover(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // stop the looping sound
    imp.gentity_mut(ent).s.loop_sound = g.ents[ent].sound_loop;

    match g.ents[ent].mover_state {
        MoverState::OneToTwo => {
            // reached pos2
            set_mover_state(g, imp, ent, MoverState::Pos2, g.level.time)?;

            // play sound
            if g.ents[ent].sound_pos2 != 0 {
                let sound = g.ents[ent].sound_pos2;
                g_add_event(g, imp, ent, EV_GENERAL_SOUND, sound);
            }

            // return to pos1 after a delay
            g.ents[ent].think = Some(return_to_pos1);
            g.ents[ent].nextthink = (g.level.time as f32 + g.ents[ent].wait) as i32;

            // fire targets
            if g.ents[ent].activator.is_none() {
                g.ents[ent].activator = Some(ent);
            }
            let activator = g.ents[ent].activator;
            g_use_targets(g, imp, Some(ent), activator)?;
        }
        MoverState::TwoToOne => {
            // reached pos1
            set_mover_state(g, imp, ent, MoverState::Pos1, g.level.time)?;

            // play sound
            if g.ents[ent].sound_pos1 != 0 {
                let sound = g.ents[ent].sound_pos1;
                g_add_event(g, imp, ent, EV_GENERAL_SOUND, sound);
            }

            // close areaportals
            if g.ents[ent].teammaster == Some(ent) || g.ents[ent].teammaster.is_none() {
                imp.adjust_area_portal_state(ent, false);
            }
        }
        _ => return Err(imp.error("Reached_BinaryMover: bad moverState")),
    }
    Ok(())
}

/// `Use_BinaryMover` (a `UseFn`).
#[allow(clippy::only_used_in_recursion)]
pub fn use_binary_mover(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    // only the master should be used
    if g.ents[ent].flags & FL_TEAMSLAVE != 0 {
        if let Some(master) = g.ents[ent].teammaster {
            return use_binary_mover(g, imp, master, other, activator);
        }
        return Ok(());
    }

    g.ents[ent].activator = activator;

    let mover_state = g.ents[ent].mover_state;
    if mover_state == MoverState::Pos1 {
        // start moving 50 msec later, because if this was player
        // triggered, level.time hasn't been advanced yet
        match_team(g, imp, ent, MoverState::OneToTwo, g.level.time + 50)?;

        // starting sound
        if g.ents[ent].sound1to2 != 0 {
            let sound = g.ents[ent].sound1to2;
            g_add_event(g, imp, ent, EV_GENERAL_SOUND, sound);
        }

        // looping sound
        imp.gentity_mut(ent).s.loop_sound = g.ents[ent].sound_loop;

        // open areaportal
        if g.ents[ent].teammaster == Some(ent) || g.ents[ent].teammaster.is_none() {
            imp.adjust_area_portal_state(ent, true);
        }
        return Ok(());
    }

    // if all the way up, just delay before coming down
    if mover_state == MoverState::Pos2 {
        g.ents[ent].nextthink = (g.level.time as f32 + g.ents[ent].wait) as i32;
        return Ok(());
    }

    // only partway down before reversing
    if mover_state == MoverState::TwoToOne {
        let pos = imp.gentity(ent).s.pos;
        let total = pos.tr_duration;
        let partial = (g.level.time - pos.tr_time).min(total);
        match_team(g, imp, ent, MoverState::OneToTwo, g.level.time - (total - partial))?;

        if g.ents[ent].sound1to2 != 0 {
            let sound = g.ents[ent].sound1to2;
            g_add_event(g, imp, ent, EV_GENERAL_SOUND, sound);
        }
        return Ok(());
    }

    // only partway up before reversing
    if mover_state == MoverState::OneToTwo {
        let pos = imp.gentity(ent).s.pos;
        let total = pos.tr_duration;
        let partial = (g.level.time - pos.tr_time).min(total);
        match_team(g, imp, ent, MoverState::TwoToOne, g.level.time - (total - partial))?;

        if g.ents[ent].sound2to1 != 0 {
            let sound = g.ents[ent].sound2to1;
            g_add_event(g, imp, ent, EV_GENERAL_SOUND, sound);
        }
    }
    Ok(())
}

/// `InitMover`: "pos1", "pos2", and "speed" should be set before calling,
/// so the movement delta can be calculated.
pub fn init_mover(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // if the "model2" key is set, use a separate model for drawing, but
    // clip against the brushes
    if let Some(model2) = g.ents[ent].model2.clone() {
        let index = g_model_index(imp, &model2)?;
        imp.gentity_mut(ent).s.modelindex2 = index;
    }

    // if the "noise" key is set, use a constant looping sound when moving
    let (has_noise, sound) = g_spawn_string(g, "noise", "100");
    if has_noise {
        let index = g_sound_index(imp, &sound)?;
        imp.gentity_mut(ent).s.loop_sound = index;
    }

    // if the "color" or "light" keys are set, setup constantLight
    let (light_set, light) = g_spawn_float(g, "light", "100");
    let (color_set, color) = g_spawn_vector(g, "color", "1 1 1");
    if light_set || color_set {
        let r = ((color[0] * 255.0) as i32).min(255);
        let gr = ((color[1] * 255.0) as i32).min(255);
        let b = ((color[2] * 255.0) as i32).min(255);
        let i = ((light / 4.0) as i32).min(255);
        imp.gentity_mut(ent).s.constant_light = r | (gr << 8) | (b << 16) | (i << 24);
    }

    g.ents[ent].use_ = Some(use_binary_mover);
    g.ents[ent].reached = Some(reached_binary_mover);

    g.ents[ent].mover_state = MoverState::Pos1;
    let pos1 = g.ents[ent].pos1;
    let pos2 = g.ents[ent].pos2;
    {
        let e = imp.gentity_mut(ent);
        e.r.sv_flags = SVF_USE_CURRENT_ORIGIN;
        e.s.e_type = ET_MOVER;
        e.r.current_origin = pos1;
    }
    imp.link_entity(ent);

    let move_ = pos2 - pos1;
    let distance = move_.length();
    if g.ents[ent].speed == 0.0 {
        g.ents[ent].speed = 100.0;
    }
    let speed = g.ents[ent].speed;
    let e = imp.gentity_mut(ent);
    e.s.pos.tr_type = tr_type::STATIONARY;
    e.s.pos.tr_base = pos1;
    e.s.pos.tr_delta = move_ * speed;
    e.s.pos.tr_duration = (distance * 1000.0 / speed) as i32;
    if e.s.pos.tr_duration <= 0 {
        e.s.pos.tr_duration = 1;
    }
    Ok(())
}

/*
===============================================================================

DOOR

A use can be triggered either by a touch function, by being shot, or by
being targeted by another entity.

===============================================================================
*/

/// `Blocked_Door` (a `BlockedFn`).
pub fn blocked_door(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<()> {
    // remove anything other than a client
    if g.ents[other].client.is_none() {
        // except CTF flags!!!!
        if imp.gentity(other).s.e_type == ET_ITEM && g.ents[other].item.is_some_and(|item| item.gi_type == IT_TEAM) {
            return crate::team::team_dropped_flag_think(g, imp, other);
        }
        let origin = imp.gentity(other).s.origin;
        g_temp_entity(g, imp, origin, EV_ITEM_POP)?;
        g_free_entity(g, imp, other);
        return Ok(());
    }

    if g.ents[ent].damage != 0 {
        let damage = g.ents[ent].damage;
        crate::combat::g_damage(g, imp, other, Some(ent), Some(ent), None, None, damage, 0, MOD_CRUSH)?;
    }
    if g.ents[ent].spawnflags & 4 != 0 {
        return Ok(()); // crushers don't reverse
    }

    // reverse direction
    use_binary_mover(g, imp, ent, Some(ent), Some(other))
}

/// `Touch_DoorTriggerSpectator`: moves a spectator through the door.
///
/// ioq3 fix: the spectator is only moved when inside the trigger's middle
/// part, to the far side of the door, and keeps its view angles (the
/// retail version teleported from anywhere and turned the view).
fn touch_door_trigger_spectator(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    other: usize,
    _trace: &Trace,
) -> Q3Result<()> {
    let Some(oc) = g.ents[other].client else {
        return Ok(());
    };
    let axis = g.ents[ent].count as usize;
    let r = imp.gentity(ent).r;
    // the constants relate to the ones in Think_SpawnNewDoorTrigger
    let door_min = r.absmin[axis] + 100.0;
    let door_max = r.absmax[axis] - 100.0;

    let mut origin = imp.player_state(oc).origin;

    if origin[axis] < door_min || origin[axis] > door_max {
        return Ok(());
    }

    if (origin[axis] - door_max).abs() < (origin[axis] - door_min).abs() {
        origin[axis] = door_min - 10.0;
    } else {
        origin[axis] = door_max + 10.0;
    }

    crate::misc::teleport_player(g, imp, other, origin, Vec3::new(10_000_000.0, 0.0, 0.0))
}

/// `Touch_DoorTrigger` (a `TouchFn`).
pub fn touch_door_trigger(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, trace: &Trace) -> Q3Result<()> {
    let Some(parent) = g.ents[ent].parent else {
        return Ok(());
    };
    let parent_state = g.ents[parent].mover_state;
    if let Some(oc) = g.ents[other].client
        && g.clients[oc].sess.session_team == TEAM_SPECTATOR
    {
        // if the door is not open and not opening
        if parent_state != MoverState::OneToTwo && parent_state != MoverState::Pos2 {
            touch_door_trigger_spectator(g, imp, ent, other, trace)?;
        }
    } else if parent_state != MoverState::OneToTwo {
        use_binary_mover(g, imp, parent, Some(ent), Some(other))?;
    }
    Ok(())
}

/// `Think_SpawnNewDoorTrigger`: all of the parts of a door have been
/// spawned, so create a trigger that encloses all of them.
pub fn think_spawn_new_door_trigger(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // set all of the slaves as shootable
    let mut other = Some(ent);
    while let Some(o) = other {
        g.ents[o].takedamage = true;
        other = g.ents[o].teamchain;
    }

    // find the bounds of everything on the team
    let r = imp.gentity(ent).r;
    let mut mins = r.absmin;
    let mut maxs = r.absmax;

    let mut other = g.ents[ent].teamchain;
    while let Some(o) = other {
        let or = imp.gentity(o).r;
        add_point_to_bounds(or.absmin, &mut mins, &mut maxs);
        add_point_to_bounds(or.absmax, &mut mins, &mut maxs);
        other = g.ents[o].teamchain;
    }

    // find the thinnest axis, which will be the one we expand
    let mut best = 0;
    for i in 1..3 {
        if maxs[i] - mins[i] < maxs[best] - mins[best] {
            best = i;
        }
    }
    maxs[best] += 120.0;
    mins[best] -= 120.0;

    // create a trigger with this size
    let trigger = g_spawn(g, imp)?;
    g.ents[trigger].classname = "door_trigger".to_owned();
    {
        let t = imp.gentity_mut(trigger);
        t.r.mins = mins;
        t.r.maxs = maxs;
        t.r.contents = CONTENTS_TRIGGER;
    }
    g.ents[trigger].parent = Some(ent);
    g.ents[trigger].touch = Some(touch_door_trigger);
    // remember the thinnest axis
    g.ents[trigger].count = best as i32;
    imp.link_entity(trigger);

    let state = g.ents[ent].mover_state;
    match_team(g, imp, ent, state, g.level.time)
}

/// `Think_MatchTeam` (a `ThinkFn`).
pub fn think_match_team(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let state = g.ents[ent].mover_state;
    match_team(g, imp, ent, state, g.level.time)
}

/// `trap_SetBrushModel( ent, ent->model )`: C passes NULL through to the
/// server, which errors.
fn set_brush_model(g: &Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(model) = g.ents[ent].model.clone() else {
        return Err(imp.error("SV_SetBrushModel: NULL"));
    };
    imp.set_brush_model(ent, &model);
    Ok(())
}

/// `fabs` of each component.
fn abs_vec(v: Vec3) -> Vec3 {
    Vec3::new(v[0].abs(), v[1].abs(), v[2].abs())
}

/// `SP_func_door`: START_OPEN (1), CRUSHER (4).
pub fn sp_func_door(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let start = g_sound_index(imp, "sound/movers/doors/dr1_strt.wav")?;
    g.ents[ent].sound1to2 = start;
    g.ents[ent].sound2to1 = start;
    let end = g_sound_index(imp, "sound/movers/doors/dr1_end.wav")?;
    g.ents[ent].sound_pos1 = end;
    g.ents[ent].sound_pos2 = end;

    g.ents[ent].blocked = Some(blocked_door);

    // default speed of 400
    if g.ents[ent].speed == 0.0 {
        g.ents[ent].speed = 400.0;
    }

    // default wait of 2 seconds
    if g.ents[ent].wait == 0.0 {
        g.ents[ent].wait = 2.0;
    }
    g.ents[ent].wait *= 1000.0;

    // default lip of 8 units
    let lip = g_spawn_float(g, "lip", "8").1;

    // default damage of 2 points
    g.ents[ent].damage = g_spawn_int(g, "dmg", "2").1;

    // first position at start
    g.ents[ent].pos1 = imp.gentity(ent).s.origin;

    // calculate second position
    set_brush_model(g, imp, ent)?;
    {
        let e = imp.gentity_mut(ent);
        g_set_movedir(&mut e.s.angles, &mut g.ents[ent].movedir);
    }
    let abs_movedir = abs_vec(g.ents[ent].movedir);
    let r = imp.gentity(ent).r;
    let size = r.maxs - r.mins;
    let distance = abs_movedir.dot(size) - lip;
    g.ents[ent].pos2 = g.ents[ent].pos1.ma(distance, g.ents[ent].movedir);

    // if "start_open", reverse position 1 and 2
    if g.ents[ent].spawnflags & 1 != 0 {
        let temp = g.ents[ent].pos2;
        g.ents[ent].pos2 = imp.gentity(ent).s.origin;
        g.ents[ent].pos1 = temp;
    }

    init_mover(g, imp, ent)?;

    g.ents[ent].nextthink = g.level.time + FRAMETIME;

    if g.ents[ent].flags & FL_TEAMSLAVE == 0 {
        let health = g_spawn_int(g, "health", "0").1;
        if health != 0 {
            g.ents[ent].takedamage = true;
        }
        if g.ents[ent].targetname.is_some() || health != 0 {
            // non touch/shoot doors
            g.ents[ent].think = Some(think_match_team);
        } else {
            g.ents[ent].think = Some(think_spawn_new_door_trigger);
        }
    }
    Ok(())
}

/*
===============================================================================

PLAT

===============================================================================
*/

/// `Touch_Plat` (a `TouchFn`): don't allow descent if a living player is
/// on it.
pub fn touch_plat(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, _trace: &Trace) -> Q3Result<()> {
    let Some(oc) = g.ents[other].client else {
        return Ok(());
    };
    if imp.player_state(oc).stats[STAT_HEALTH] <= 0 {
        return Ok(());
    }

    // delay return-to-pos1 by one second
    if g.ents[ent].mover_state == MoverState::Pos2 {
        g.ents[ent].nextthink = g.level.time + 1000;
    }
    Ok(())
}

/// `Touch_PlatCenterTrigger` (a `TouchFn`): if the plat is at the bottom
/// position, start it going up.
pub fn touch_plat_center_trigger(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    other: usize,
    _trace: &Trace,
) -> Q3Result<()> {
    if g.ents[other].client.is_none() {
        return Ok(());
    }
    let Some(parent) = g.ents[ent].parent else {
        return Ok(());
    };

    if g.ents[parent].mover_state == MoverState::Pos1 {
        use_binary_mover(g, imp, parent, Some(ent), Some(other))?;
    }
    Ok(())
}

/// `SpawnPlatTrigger`: spawns a trigger in the middle of the plat's low
/// position. Elevator cars require that the trigger extend through the
/// entire low position, not just sit on top of it.
pub fn spawn_plat_trigger(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // the middle trigger will be a thin trigger just above the starting
    // position
    let trigger = g_spawn(g, imp)?;
    g.ents[trigger].classname = "plat_trigger".to_owned();
    g.ents[trigger].touch = Some(touch_plat_center_trigger);
    imp.gentity_mut(trigger).r.contents = CONTENTS_TRIGGER;
    g.ents[trigger].parent = Some(ent);

    let pos1 = g.ents[ent].pos1;
    let r = imp.gentity(ent).r;
    let mut tmin = Vec3::new(
        pos1[0] + r.mins[0] + 33.0,
        pos1[1] + r.mins[1] + 33.0,
        pos1[2] + r.mins[2],
    );
    let mut tmax = Vec3::new(
        pos1[0] + r.maxs[0] - 33.0,
        pos1[1] + r.maxs[1] - 33.0,
        pos1[2] + r.maxs[2] + 8.0,
    );

    if tmax[0] <= tmin[0] {
        tmin[0] = pos1[0] + (r.mins[0] + r.maxs[0]) * 0.5;
        tmax[0] = tmin[0] + 1.0;
    }
    if tmax[1] <= tmin[1] {
        tmin[1] = pos1[1] + (r.mins[1] + r.maxs[1]) * 0.5;
        tmax[1] = tmin[1] + 1.0;
    }

    {
        let t = imp.gentity_mut(trigger);
        t.r.mins = tmin;
        t.r.maxs = tmax;
    }
    imp.link_entity(trigger);
    Ok(())
}

/// `SP_func_plat`: plats are always drawn in the extended position so they
/// will light correctly.
pub fn sp_func_plat(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let start = g_sound_index(imp, "sound/movers/plats/pt1_strt.wav")?;
    g.ents[ent].sound1to2 = start;
    g.ents[ent].sound2to1 = start;
    let end = g_sound_index(imp, "sound/movers/plats/pt1_end.wav")?;
    g.ents[ent].sound_pos1 = end;
    g.ents[ent].sound_pos2 = end;

    imp.gentity_mut(ent).s.angles = Vec3::ZERO;

    g.ents[ent].speed = g_spawn_float(g, "speed", "200").1;
    g.ents[ent].damage = g_spawn_int(g, "dmg", "2").1;
    g.ents[ent].wait = g_spawn_float(g, "wait", "1").1;
    let lip = g_spawn_float(g, "lip", "8").1;

    g.ents[ent].wait = 1000.0;

    // create second position
    set_brush_model(g, imp, ent)?;

    let (has_height, mut height) = g_spawn_float(g, "height", "0");
    if !has_height {
        let r = imp.gentity(ent).r;
        height = (r.maxs[2] - r.mins[2]) - lip;
    }

    // pos1 is the rest (bottom) position, pos2 is the top
    g.ents[ent].pos2 = imp.gentity(ent).s.origin;
    g.ents[ent].pos1 = g.ents[ent].pos2;
    g.ents[ent].pos1[2] -= height;

    init_mover(g, imp, ent)?;

    // touch function keeps the plat from returning while a live player is
    // standing on it
    g.ents[ent].touch = Some(touch_plat);

    g.ents[ent].blocked = Some(blocked_door);

    g.ents[ent].parent = Some(ent); // so it can be treated as a door

    // spawn the trigger if one hasn't been custom made
    if g.ents[ent].targetname.is_none() {
        spawn_plat_trigger(g, imp, ent)?;
    }
    Ok(())
}

/*
===============================================================================

BUTTON

===============================================================================
*/

/// `Touch_Button` (a `TouchFn`).
pub fn touch_button(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, _trace: &Trace) -> Q3Result<()> {
    if g.ents[other].client.is_none() {
        return Ok(());
    }

    if g.ents[ent].mover_state == MoverState::Pos1 {
        use_binary_mover(g, imp, ent, Some(other), Some(other))?;
    }
    Ok(())
}

/// `SP_func_button`: moves along its angle when touched (or shot, with
/// "health"), fires its targets, waits, and returns.
pub fn sp_func_button(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].sound1to2 = g_sound_index(imp, "sound/movers/switches/butn2.wav")?;

    if g.ents[ent].speed == 0.0 {
        g.ents[ent].speed = 40.0;
    }

    if g.ents[ent].wait == 0.0 {
        g.ents[ent].wait = 1.0;
    }
    g.ents[ent].wait *= 1000.0;

    // first position
    g.ents[ent].pos1 = imp.gentity(ent).s.origin;

    // calculate second position
    set_brush_model(g, imp, ent)?;

    let lip = g_spawn_float(g, "lip", "4").1;

    {
        let e = imp.gentity_mut(ent);
        g_set_movedir(&mut e.s.angles, &mut g.ents[ent].movedir);
    }
    let abs_movedir = abs_vec(g.ents[ent].movedir);
    let r = imp.gentity(ent).r;
    let size = r.maxs - r.mins;
    let distance = abs_movedir[0] * size[0] + abs_movedir[1] * size[1] + abs_movedir[2] * size[2] - lip;
    g.ents[ent].pos2 = g.ents[ent].pos1.ma(distance, g.ents[ent].movedir);

    if g.ents[ent].health != 0 {
        // shootable button
        g.ents[ent].takedamage = true;
    } else {
        // touchable button
        g.ents[ent].touch = Some(touch_button);
    }

    init_mover(g, imp, ent)
}

/*
===============================================================================

TRAIN

===============================================================================
*/

/// `TRAIN_START_ON` (unused in C too).
#[allow(dead_code)]
pub const TRAIN_START_ON: i32 = 1;
/// `TRAIN_TOGGLE` (unused in C too).
#[allow(dead_code)]
pub const TRAIN_TOGGLE: i32 = 2;
/// `TRAIN_BLOCK_STOPS`.
pub const TRAIN_BLOCK_STOPS: i32 = 4;

/// `Think_BeginMoving` (a `ThinkFn`): the wait time at a corner has
/// completed, so start moving again.
pub fn think_begin_moving(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let pos = &mut imp.gentity_mut(ent).s.pos;
    pos.tr_time = g.level.time;
    pos.tr_type = tr_type::LINEAR_STOP;
    Ok(())
}

/// `Reached_Train` (a `ReachedFn`).
///
/// ioq3 fix: a leg too short or a speed too high for a 1 msec duration is
/// made instant (duration 1) and the train is hidden from clients for it,
/// instead of dividing by a zero duration.
pub fn reached_train(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // copy the appropriate values
    let Some(next) = g.ents[ent].next_train else {
        return Ok(()); // just stop
    };
    let Some(next_next) = g.ents[next].next_train else {
        return Ok(()); // just stop
    };

    // fire all other targets
    g_use_targets(g, imp, Some(next), None)?;

    // set the new trajectory
    g.ents[ent].next_train = Some(next_next);
    g.ents[ent].pos1 = imp.gentity(next).s.origin;
    g.ents[ent].pos2 = imp.gentity(next_next).s.origin;

    // if the path_corner has a speed, use that, otherwise the train's
    let mut speed = if g.ents[next].speed != 0.0 {
        g.ents[next].speed
    } else {
        g.ents[ent].speed
    };
    if speed < 1.0 {
        speed = 1.0;
    }

    // calculate duration
    let move_ = g.ents[ent].pos2 - g.ents[ent].pos1;
    let length = move_.length();

    {
        let e = imp.gentity_mut(ent);
        e.s.pos.tr_duration = (length * 1000.0 / speed) as i32;

        // be sure to send to clients after any fast move case
        e.r.sv_flags &= !SVF_NOCLIENT;

        // fast move case
        if e.s.pos.tr_duration < 1 {
            e.s.pos.tr_duration = 1;
            // don't send the entity to clients so it becomes invisible
            e.r.sv_flags |= SVF_NOCLIENT;
        }

        // looping sound
        e.s.loop_sound = g.ents[next].sound_loop;
    }

    // start it going
    set_mover_state(g, imp, ent, MoverState::OneToTwo, g.level.time)?;

    // if there is a "wait" value on the target, don't start moving yet
    if g.ents[next].wait != 0.0 {
        g.ents[ent].nextthink = (g.level.time as f32 + g.ents[next].wait * 1000.0) as i32;
        g.ents[ent].think = Some(think_begin_moving);
        imp.gentity_mut(ent).s.pos.tr_type = tr_type::STATIONARY;
    }
    Ok(())
}

/// `Think_SetupTrainTargets` (a `ThinkFn`): links all the corners
/// together.
pub fn think_setup_train_targets(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let target = g.ents[ent].target.clone().unwrap_or_default();
    g.ents[ent].next_train = g_find(g, None, targetname_field, &target);
    let Some(first) = g.ents[ent].next_train else {
        let absmin = imp.gentity(ent).r.absmin;
        g_printf(imp, &format!("func_train at {} with an unfound target\n", vtos(absmin)));
        return Ok(());
    };

    let mut start = None;
    let mut path = first;
    while Some(path) != start {
        if start.is_none() {
            start = Some(path);
        }

        let Some(path_target) = g.ents[path].target.clone() else {
            let origin = imp.gentity(path).s.origin;
            g_printf(imp, &format!("Train corner at {} without a target\n", vtos(origin)));
            return Ok(());
        };

        // find a path_corner among the targets; there may also be other
        // targets that get fired when the corner is reached
        let mut next = None;
        loop {
            next = g_find(g, next, targetname_field, &path_target);
            let Some(n) = next else {
                let origin = imp.gentity(path).s.origin;
                g_printf(imp, &format!("Train corner at {} without a target path_corner\n", vtos(origin)));
                return Ok(());
            };
            if g.ents[n].classname == "path_corner" {
                break;
            }
        }
        let next = next.unwrap();

        g.ents[path].next_train = Some(next);
        path = next;
    }

    // start the train moving from the first corner
    reached_train(g, imp, ent)
}

/// `SP_path_corner`: train path corners ("speed" to the next corner,
/// "wait" before moving on).
pub fn sp_path_corner(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.ents[ent].targetname.is_none() {
        let origin = imp.gentity(ent).s.origin;
        g_printf(imp, &format!("path_corner with no targetname at {}\n", vtos(origin)));
        g_free_entity(g, imp, ent);
    }
    // path corners don't need to be linked in
    Ok(())
}

/// `SP_func_train`: a mover that moves between `path_corner` points
/// (START_ON 1, TOGGLE 2, BLOCK_STOPS 4).
pub fn sp_func_train(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    imp.gentity_mut(ent).s.angles = Vec3::ZERO;

    if g.ents[ent].spawnflags & TRAIN_BLOCK_STOPS != 0 {
        g.ents[ent].damage = 0;
    } else if g.ents[ent].damage == 0 {
        g.ents[ent].damage = 2;
    }

    if g.ents[ent].speed == 0.0 {
        g.ents[ent].speed = 100.0;
    }

    if g.ents[ent].target.is_none() {
        let absmin = imp.gentity(ent).r.absmin;
        g_printf(imp, &format!("func_train without a target at {}\n", vtos(absmin)));
        g_free_entity(g, imp, ent);
        return Ok(());
    }

    set_brush_model(g, imp, ent)?;
    init_mover(g, imp, ent)?;

    g.ents[ent].reached = Some(reached_train);

    // start trains on the second frame, to make sure their targets have
    // had a chance to spawn
    g.ents[ent].nextthink = g.level.time + FRAMETIME;
    g.ents[ent].think = Some(think_setup_train_targets);
    Ok(())
}

/*
===============================================================================

STATIC

===============================================================================
*/

/// `SP_func_static`: a brush model that just sits there.
pub fn sp_func_static(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    set_brush_model(g, imp, ent)?;
    init_mover(g, imp, ent)?;
    let e = imp.gentity_mut(ent);
    e.s.pos.tr_base = e.s.origin;
    e.r.current_origin = e.s.origin;
    Ok(())
}

/*
===============================================================================

ROTATING

===============================================================================
*/

/// `SP_func_rotating`: rotates around Z (or X_AXIS 4 / Y_AXIS 8) about its
/// origin brush.
pub fn sp_func_rotating(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.ents[ent].speed == 0.0 {
        g.ents[ent].speed = 100.0;
    }

    // set the axis of rotation
    let speed = g.ents[ent].speed;
    {
        let e = imp.gentity_mut(ent);
        e.s.apos.tr_type = tr_type::LINEAR;
        if g.ents[ent].spawnflags & 4 != 0 {
            e.s.apos.tr_delta[ROLL] = speed;
        } else if g.ents[ent].spawnflags & 8 != 0 {
            e.s.apos.tr_delta[PITCH] = speed;
        } else {
            e.s.apos.tr_delta[YAW] = speed;
        }
    }

    if g.ents[ent].damage == 0 {
        g.ents[ent].damage = 2;
    }

    set_brush_model(g, imp, ent)?;
    init_mover(g, imp, ent)?;

    let e = imp.gentity_mut(ent);
    e.s.pos.tr_base = e.s.origin;
    e.r.current_origin = e.s.pos.tr_base;
    e.r.current_angles = e.s.apos.tr_base;

    imp.link_entity(ent);
    Ok(())
}

/*
===============================================================================

BOBBING

===============================================================================
*/

/// `SP_func_bobbing`: bobs on Z (or X_AXIS 1 / Y_AXIS 2); "speed" is the
/// cycle time in seconds.
pub fn sp_func_bobbing(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].speed = g_spawn_float(g, "speed", "4").1;
    let height = g_spawn_float(g, "height", "32").1;
    g.ents[ent].damage = g_spawn_int(g, "dmg", "2").1;
    let phase = g_spawn_float(g, "phase", "0").1;

    set_brush_model(g, imp, ent)?;
    init_mover(g, imp, ent)?;

    let speed = g.ents[ent].speed;
    let spawnflags = g.ents[ent].spawnflags;
    let e = imp.gentity_mut(ent);
    e.s.pos.tr_base = e.s.origin;
    e.r.current_origin = e.s.origin;

    e.s.pos.tr_duration = (speed * 1000.0) as i32;
    e.s.pos.tr_time = (e.s.pos.tr_duration as f32 * phase) as i32;
    e.s.pos.tr_type = tr_type::SINE;

    // set the axis of bobbing
    if spawnflags & 1 != 0 {
        e.s.pos.tr_delta[0] = height;
    } else if spawnflags & 2 != 0 {
        e.s.pos.tr_delta[1] = height;
    } else {
        e.s.pos.tr_delta[2] = height;
    }
    Ok(())
}

/*
===============================================================================

PENDULUM

===============================================================================
*/

/// `SP_func_pendulum`: swings by "speed" degrees each way; the frequency
/// follows from the beam length and gravity.
pub fn sp_func_pendulum(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let speed = g_spawn_float(g, "speed", "30").1;
    g.ents[ent].damage = g_spawn_int(g, "dmg", "2").1;
    let phase = g_spawn_float(g, "phase", "0").1;

    set_brush_model(g, imp, ent)?;

    // find pendulum length
    let mut length = imp.gentity(ent).r.mins[2].abs();
    if length < 8.0 {
        length = 8.0;
    }

    let freq = 1.0 / (std::f32::consts::PI * 2.0) * (g.cv.g_gravity.value / (3.0 * length)).sqrt();

    imp.gentity_mut(ent).s.pos.tr_duration = (1000.0 / freq) as i32;

    init_mover(g, imp, ent)?;

    let e = imp.gentity_mut(ent);
    e.s.pos.tr_base = e.s.origin;
    e.r.current_origin = e.s.origin;

    e.s.apos.tr_base = e.s.angles;

    e.s.apos.tr_duration = (1000.0 / freq) as i32;
    e.s.apos.tr_time = (e.s.apos.tr_duration as f32 * phase) as i32;
    e.s.apos.tr_type = tr_type::SINE;

    e.s.apos.tr_delta[2] = speed;
    Ok(())
}
