//! Target entities (port of `code/game/g_target.c`): entities that do
//! nothing by themselves but act when used by another entity.

use q3_bg::*;
use q3_shared::game::SVF_BROADCAST;
use q3_shared::math::Vec3;
use q3_shared::state::Trace;
use q3_shared::surfaceflags::{CONTENTS_BODY, CONTENTS_CORPSE, CONTENTS_SOLID};
use q3_shared::{MAX_LOCATIONS, MAX_QPATH};

use crate::game::Game;
use crate::local::{DAMAGE_NO_KNOCKBACK, DAMAGE_NO_PROTECTION, FRAMETIME};
use crate::main::g_printf;
use crate::spawn::{g_spawn_float, g_spawn_string};
use crate::utils::{
    g_add_event, g_find, g_pick_target, g_set_movedir, g_set_origin, g_sound_index, g_team_command, g_use_targets,
    targetname_field, vtos,
};
use crate::{GameImport, Q3Result};

/// g_target.c statics (none).
#[derive(Debug, Default)]
pub struct State {}

//==========================================================

/// `Use_Target_Give` (a `UseFn`): gives the activator all the items this
/// entity targets.
pub fn use_target_give(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let Some(activator) = activator.filter(|&a| g.ents[a].client.is_some()) else {
        return Ok(());
    };

    let Some(target) = g.ents[ent].target.clone() else {
        return Ok(());
    };

    let trace = Trace::default();
    let mut t = None;
    while let Some(tn) = g_find(g, t, targetname_field, &target) {
        t = Some(tn);
        if g.ents[tn].item.is_none() {
            continue;
        }
        crate::items::touch_item(g, imp, tn, activator, &trace)?;

        // make sure it isn't going to respawn or show any events
        g.ents[tn].nextthink = 0;
        imp.unlink_entity(tn);
    }
    Ok(())
}

/// `SP_target_give`: gives the activator all the items pointed to.
pub fn sp_target_give(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].use_ = Some(use_target_give);
    Ok(())
}

//==========================================================

/// `Use_target_remove_powerups` (a `UseFn`).
pub fn use_target_remove_powerups(
    g: &mut Game,
    imp: &mut dyn GameImport,
    _ent: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let Some(c) = activator.and_then(|a| g.ents[a].client) else {
        return Ok(());
    };

    let powerups = imp.player_state(c).powerups;
    if powerups[PW_REDFLAG as usize] != 0 {
        crate::team::team_return_flag(g, imp, TEAM_RED)?;
    } else if powerups[PW_BLUEFLAG as usize] != 0 {
        crate::team::team_return_flag(g, imp, TEAM_BLUE)?;
    } else if powerups[PW_NEUTRALFLAG as usize] != 0 {
        crate::team::team_return_flag(g, imp, TEAM_FREE)?;
    }

    imp.player_state_mut(c).powerups.fill(0);
    Ok(())
}

/// `SP_target_remove_powerups`: takes away all the activator's powerups
/// (returning carried flags).
pub fn sp_target_remove_powerups(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].use_ = Some(use_target_remove_powerups);
    Ok(())
}

//==========================================================

/// `Think_Target_Delay` (a `ThinkFn`).
pub fn think_target_delay(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let activator = g.ents[ent].activator;
    g_use_targets(g, imp, Some(ent), activator)
}

/// `Use_Target_Delay` (a `UseFn`).
pub fn use_target_delay(
    g: &mut Game,
    _imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let delay = g.ents[ent].wait + g.ents[ent].random * g.crandom();
    g.ents[ent].nextthink = (g.level.time as f32 + delay * 1000.0) as i32;
    g.ents[ent].think = Some(think_target_delay);
    g.ents[ent].activator = activator;
    Ok(())
}

/// `SP_target_delay`: fires its targets "wait" ± "random" seconds after
/// being used.
pub fn sp_target_delay(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // check delay for backwards compatibility
    let (has_delay, delay) = g_spawn_float(g, "delay", "0");
    g.ents[ent].wait = delay;
    if !has_delay {
        g.ents[ent].wait = g_spawn_float(g, "wait", "1").1;
    }

    if g.ents[ent].wait == 0.0 {
        g.ents[ent].wait = 1.0;
    }
    g.ents[ent].use_ = Some(use_target_delay);
    Ok(())
}

//==========================================================

/// `Use_Target_Score` (a `UseFn`).
pub fn use_target_score(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let Some(activator) = activator else {
        return Ok(());
    };
    let origin = imp.gentity(ent).r.current_origin;
    let count = g.ents[ent].count;
    crate::combat::add_score(g, imp, activator, origin, count)
}

/// `SP_target_score`: gives "count" points (default 1) to the activator.
pub fn sp_target_score(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.ents[ent].count == 0 {
        g.ents[ent].count = 1;
    }
    g.ents[ent].use_ = Some(use_target_score);
    Ok(())
}

//==========================================================

/// `Use_Target_Print` (a `UseFn`).
pub fn use_target_print(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    // C's va("%s", NULL) prints "(null)"
    let message = g.ents[ent].message.clone().unwrap_or_else(|| "(null)".to_owned());
    let cmd = format!("cp \"{message}\"");
    let spawnflags = g.ents[ent].spawnflags;

    if let Some(a) = activator
        && g.ents[a].client.is_some()
        && spawnflags & 4 != 0
    {
        imp.send_server_command(Some(a), &cmd);
        return Ok(());
    }

    if spawnflags & 3 != 0 {
        if spawnflags & 1 != 0 {
            g_team_command(g, imp, TEAM_RED, &cmd);
        }
        if spawnflags & 2 != 0 {
            g_team_command(g, imp, TEAM_BLUE, &cmd);
        }
        return Ok(());
    }

    imp.send_server_command(None, &cmd);
    Ok(())
}

/// `SP_target_print`: centerprints "message" to everyone, a team
/// (redteam 1 / blueteam 2) or the activator (private 4).
pub fn sp_target_print(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].use_ = Some(use_target_print);
    Ok(())
}

//==========================================================

/// `Use_Target_Speaker` (a `UseFn`).
pub fn use_target_speaker(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let spawnflags = g.ents[ent].spawnflags;
    let noise = g.ents[ent].noise_index;
    if spawnflags & 3 != 0 {
        // looping sound toggles
        let s = &mut imp.gentity_mut(ent).s;
        if s.loop_sound != 0 {
            s.loop_sound = 0; // turn it off
        } else {
            s.loop_sound = noise; // start it
        }
    } else {
        // normal sound
        if spawnflags & 8 != 0 {
            if let Some(a) = activator {
                g_add_event(g, imp, a, EV_GENERAL_SOUND, noise);
            }
        } else if spawnflags & 4 != 0 {
            g_add_event(g, imp, ent, EV_GLOBAL_SOUND, noise);
        } else {
            g_add_event(g, imp, ent, EV_GENERAL_SOUND, noise);
        }
    }
    Ok(())
}

/// `SP_target_speaker`: plays "noise" when used (looped-on 1, looped-off 2,
/// global 4, activator 8).
pub fn sp_target_speaker(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].wait = g_spawn_float(g, "wait", "0").1;
    g.ents[ent].random = g_spawn_float(g, "random", "0").1;

    let (has_noise, s) = g_spawn_string(g, "noise", "NOSOUND");
    if !has_noise {
        let origin = imp.gentity(ent).s.origin;
        return Err(imp.error(&format!("target_speaker without a noise key at {}", vtos(origin))));
    }

    // force all client relative sounds to be "activator" speakers that
    // play on the entity that activates it
    if s.starts_with('*') {
        g.ents[ent].spawnflags |= 8;
    }

    let mut buffer = if !s.contains(".wav") { format!("{s}.wav") } else { s };
    // Com_sprintf / Q_strncpyz into buffer[MAX_QPATH]
    while buffer.len() > MAX_QPATH - 1 {
        buffer.pop();
    }
    g.ents[ent].noise_index = g_sound_index(imp, &buffer)?;

    // a repeating speaker can be done completely client side
    let noise = g.ents[ent].noise_index;
    let wait = g.ents[ent].wait;
    let random = g.ents[ent].random;
    let spawnflags = g.ents[ent].spawnflags;
    {
        let e = imp.gentity_mut(ent);
        e.s.e_type = ET_SPEAKER;
        e.s.event_parm = noise;
        e.s.frame = (wait * 10.0) as i32;
        e.s.client_num = (random * 10.0) as i32;

        // check for prestarted looping sound
        if spawnflags & 1 != 0 {
            e.s.loop_sound = noise;
        }
    }

    g.ents[ent].use_ = Some(use_target_speaker);

    let e = imp.gentity_mut(ent);
    if spawnflags & 4 != 0 {
        e.r.sv_flags |= SVF_BROADCAST;
    }

    e.s.pos.tr_base = e.s.origin;

    // must link the entity so we get areas and clusters so the server can
    // determine who to send updates to
    imp.link_entity(ent);
    Ok(())
}

//==========================================================

/// `target_laser_think` (a `ThinkFn`).
pub fn target_laser_think(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let origin = imp.gentity(self_).s.origin;

    // if pointed at another entity, set movedir to point at it
    if let Some(enemy) = g.ents[self_].enemy {
        let en = *imp.gentity(enemy);
        let point = en.s.origin.ma(0.5, en.r.mins).ma(0.5, en.r.maxs);
        let mut movedir = point - origin;
        movedir.normalize();
        g.ents[self_].movedir = movedir;
    }

    // fire forward and see what we hit
    let movedir = g.ents[self_].movedir;
    let end = origin.ma(2048.0, movedir);

    let number = imp.gentity(self_).s.number;
    let tr = imp.trace(
        origin,
        Vec3::ZERO,
        Vec3::ZERO,
        end,
        number,
        CONTENTS_SOLID | CONTENTS_BODY | CONTENTS_CORPSE,
    );

    if tr.entity_num != 0 {
        // hurt it if we can
        let activator = g.ents[self_].activator;
        let damage = g.ents[self_].damage;
        crate::combat::g_damage(
            g,
            imp,
            tr.entity_num as usize,
            Some(self_),
            activator,
            Some(movedir),
            Some(tr.endpos),
            damage,
            DAMAGE_NO_KNOCKBACK,
            MOD_TARGET_LASER,
        )?;
    }

    imp.gentity_mut(self_).s.origin2 = tr.endpos;

    imp.link_entity(self_);
    g.ents[self_].nextthink = g.level.time + FRAMETIME;
    Ok(())
}

/// `target_laser_on`.
pub fn target_laser_on(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    if g.ents[self_].activator.is_none() {
        g.ents[self_].activator = Some(self_);
    }
    target_laser_think(g, imp, self_)
}

/// `target_laser_off`.
pub fn target_laser_off(g: &mut Game, imp: &mut dyn GameImport, self_: usize) {
    imp.unlink_entity(self_);
    g.ents[self_].nextthink = 0;
}

/// `target_laser_use` (a `UseFn`).
pub fn target_laser_use(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    g.ents[self_].activator = activator;
    if g.ents[self_].nextthink > 0 {
        target_laser_off(g, imp, self_);
        Ok(())
    } else {
        target_laser_on(g, imp, self_)
    }
}

/// `target_laser_start` (a `ThinkFn`).
pub fn target_laser_start(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    imp.gentity_mut(self_).s.e_type = ET_BEAM;

    if let Some(target) = g.ents[self_].target.clone() {
        let ent = g_find(g, None, targetname_field, &target);
        if ent.is_none() {
            let origin = imp.gentity(self_).s.origin;
            g_printf(
                imp,
                &format!("{} at {}: {} is a bad target\n", g.ents[self_].classname, vtos(origin), target),
            );
        }
        g.ents[self_].enemy = ent;
    } else {
        let e = imp.gentity_mut(self_);
        g_set_movedir(&mut e.s.angles, &mut g.ents[self_].movedir);
    }

    g.ents[self_].use_ = Some(target_laser_use);
    g.ents[self_].think = Some(target_laser_think);

    if g.ents[self_].damage == 0 {
        g.ents[self_].damage = 1;
    }

    if g.ents[self_].spawnflags & 1 != 0 {
        target_laser_on(g, imp, self_)
    } else {
        target_laser_off(g, imp, self_);
        Ok(())
    }
}

/// `SP_target_laser`: a laser that hurts what it touches (START_ON 1),
/// aimed at its target or along its angles.
pub fn sp_target_laser(g: &mut Game, _imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    // let everything else get spawned before we start firing
    g.ents[self_].think = Some(target_laser_start);
    g.ents[self_].nextthink = g.level.time + FRAMETIME;
    Ok(())
}

//==========================================================

/// `target_teleporter_use` (a `UseFn`).
pub fn target_teleporter_use(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let Some(activator) = activator.filter(|&a| g.ents[a].client.is_some()) else {
        return Ok(());
    };

    let target = g.ents[self_].target.clone();
    let Some(dest) = g_pick_target(g, imp, target.as_deref()) else {
        g_printf(imp, "Couldn't find teleporter destination\n");
        return Ok(());
    };

    let s = imp.gentity(dest).s;
    crate::misc::teleport_player(g, imp, activator, s.origin, s.angles)
}

/// `SP_target_teleporter`: teleports the activator to its target.
pub fn sp_target_teleporter(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    if g.ents[self_].targetname.is_none() {
        let origin = imp.gentity(self_).s.origin;
        g_printf(imp, &format!("untargeted {} at {}\n", g.ents[self_].classname, vtos(origin)));
    }

    g.ents[self_].use_ = Some(target_teleporter_use);
    Ok(())
}

//==========================================================

/// `target_relay_use` (a `UseFn`).
pub fn target_relay_use(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let spawnflags = g.ents[self_].spawnflags;
    let team = activator.and_then(|a| g.ents[a].client).map(|c| g.clients[c].sess.session_team);
    if spawnflags & 1 != 0 && team.is_some_and(|t| t != TEAM_RED) {
        return Ok(());
    }
    if spawnflags & 2 != 0 && team.is_some_and(|t| t != TEAM_BLUE) {
        return Ok(());
    }
    if spawnflags & 4 != 0 {
        let target = g.ents[self_].target.clone();
        if let Some(ent) = g_pick_target(g, imp, target.as_deref())
            && let Some(use_fn) = g.ents[ent].use_
        {
            use_fn(g, imp, ent, Some(self_), activator)?;
        }
        return Ok(());
    }
    g_use_targets(g, imp, Some(self_), activator)
}

/// `SP_target_relay`: passes use on to its targets (RED_ONLY 1, BLUE_ONLY
/// 2, RANDOM 4: only one random target).
pub fn sp_target_relay(g: &mut Game, _imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    g.ents[self_].use_ = Some(target_relay_use);
    Ok(())
}

//==========================================================

/// `target_kill_use` (a `UseFn`).
pub fn target_kill_use(
    g: &mut Game,
    imp: &mut dyn GameImport,
    _self: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let Some(activator) = activator else {
        return Ok(());
    };
    crate::combat::g_damage(g, imp, activator, None, None, None, None, 100000, DAMAGE_NO_PROTECTION, MOD_TELEFRAG)
}

/// `SP_target_kill`: kills the activator.
pub fn sp_target_kill(g: &mut Game, _imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    g.ents[self_].use_ = Some(target_kill_use);
    Ok(())
}

/// `SP_target_position`: a positional target for spotlights, etc.
pub fn sp_target_position(_g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let origin = imp.gentity(self_).s.origin;
    g_set_origin(imp, self_, origin);
    Ok(())
}

/// `target_location_linkup` (a `ThinkFn`).
fn target_location_linkup(g: &mut Game, imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    if g.level.location_linked {
        return Ok(());
    }

    g.level.location_linked = true;

    g.level.location_head = None;

    imp.set_configstring(CS_LOCATIONS, "unknown");

    let mut n = 1;
    for i in 0..g.level.num_entities {
        if !g.ents[i].classname.is_empty() && g.ents[i].classname.eq_ignore_ascii_case("target_location") {
            // lets overload some variables!
            g.ents[i].health = n as i32; // use for location marking
            let message = g.ents[i].message.clone().unwrap_or_default();
            // C writes past MAX_LOCATIONS into the following configstrings
            if n < MAX_LOCATIONS {
                imp.set_configstring(CS_LOCATIONS + n, &message);
            }
            n += 1;
            g.ents[i].next_train = g.level.location_head;
            g.level.location_head = Some(i);
        }
    }
    // all linked together now
    Ok(())
}

/// `SP_target_location`: names the area for team overlays ("message",
/// "count" colour).
pub fn sp_target_location(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    g.ents[self_].think = Some(target_location_linkup);
    g.ents[self_].nextthink = g.level.time + 200; // let them all spawn first

    let origin = imp.gentity(self_).s.origin;
    g_set_origin(imp, self_, origin);
    Ok(())
}
