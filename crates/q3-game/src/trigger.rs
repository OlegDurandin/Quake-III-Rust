//! Triggers (port of `code/game/g_trigger.c`): trigger_multiple,
//! trigger_always, trigger_push / target_push, trigger_teleport,
//! trigger_hurt and func_timer.

use q3_bg::*;
use q3_shared::game::SVF_NOCLIENT;
use q3_shared::math::Vec3;
use q3_shared::state::Trace;
use q3_shared::surfaceflags::CONTENTS_TRIGGER;

use crate::game::Game;
use crate::local::{DAMAGE_NO_PROTECTION, FRAMETIME};
use crate::main::g_printf;
use crate::spawn::g_spawn_float;
use crate::utils::{g_free_entity, g_pick_target, g_set_movedir, g_sound, g_sound_index, g_use_targets, vtos};
use crate::{GameImport, Q3Result};

/// `CHAN_AUTO`.
const CHAN_AUTO: i32 = 0;

/// g_trigger.c statics (none).
#[derive(Debug, Default)]
pub struct State {}

/// `InitTrigger`.
pub fn init_trigger(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    {
        let e = imp.gentity_mut(self_);
        if e.s.angles != Vec3::ZERO {
            g_set_movedir(&mut e.s.angles, &mut g.ents[self_].movedir);
        }
    }

    let Some(model) = g.ents[self_].model.clone() else {
        return Err(imp.error("SV_SetBrushModel: NULL"));
    };
    imp.set_brush_model(self_, &model);
    let e = imp.gentity_mut(self_);
    e.r.contents = CONTENTS_TRIGGER; // replaces the -1 from trap_SetBrushModel
    e.r.sv_flags = SVF_NOCLIENT;
    Ok(())
}

/// `multi_wait` (a `ThinkFn`): the wait time has passed, so set back up
/// for another activation.
pub fn multi_wait(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].nextthink = 0;
    Ok(())
}

/// `G_FreeEntity` as a `ThinkFn`.
fn g_free_entity_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g_free_entity(g, imp, ent);
    Ok(())
}

/// `multi_trigger`: the trigger was just activated. `ent->activator`
/// should be set to the activator so it can be held through a delay; so
/// wait for the delay time before firing.
pub fn multi_trigger(g: &mut Game, imp: &mut dyn GameImport, ent: usize, activator: Option<usize>) -> Q3Result<()> {
    g.ents[ent].activator = activator;
    if g.ents[ent].nextthink != 0 {
        return Ok(()); // can't retrigger until the wait is over
    }

    if let Some(c) = activator.and_then(|a| g.ents[a].client) {
        let team = g.clients[c].sess.session_team;
        if g.ents[ent].spawnflags & 1 != 0 && team != TEAM_RED {
            return Ok(());
        }
        if g.ents[ent].spawnflags & 2 != 0 && team != TEAM_BLUE {
            return Ok(());
        }
    }

    let act = g.ents[ent].activator;
    g_use_targets(g, imp, Some(ent), act)?;

    if g.ents[ent].wait > 0.0 {
        g.ents[ent].think = Some(multi_wait);
        let delay = g.ents[ent].wait + g.ents[ent].random * g.crandom();
        g.ents[ent].nextthink = (g.level.time as f32 + delay * 1000.0) as i32;
    } else {
        // we can't just remove (self) here, because this is a touch
        // function called while looping through area links...
        g.ents[ent].touch = None;
        g.ents[ent].nextthink = g.level.time + FRAMETIME;
        g.ents[ent].think = Some(g_free_entity_think);
    }
    Ok(())
}

/// `Use_Multi` (a `UseFn`).
pub fn use_multi(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    multi_trigger(g, imp, ent, activator)
}

/// `Touch_Multi` (a `TouchFn`).
pub fn touch_multi(g: &mut Game, imp: &mut dyn GameImport, self_: usize, other: usize, _trace: &Trace) -> Q3Result<()> {
    if g.ents[other].client.is_none() {
        return Ok(());
    }
    multi_trigger(g, imp, self_, Some(other))
}

/// `SP_trigger_multiple`: fires its targets when touched ("wait" between
/// firings, -1 = once; RED_ONLY 1 / BLUE_ONLY 2).
pub fn sp_trigger_multiple(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].wait = g_spawn_float(g, "wait", "0.5").1;
    g.ents[ent].random = g_spawn_float(g, "random", "0").1;

    if g.ents[ent].random >= g.ents[ent].wait && g.ents[ent].wait >= 0.0 {
        g.ents[ent].random = g.ents[ent].wait - FRAMETIME as f32;
        g_printf(imp, "trigger_multiple has random >= wait\n");
    }

    g.ents[ent].touch = Some(touch_multi);
    g.ents[ent].use_ = Some(use_multi);

    init_trigger(g, imp, ent)?;
    imp.link_entity(ent);
    Ok(())
}

/*
==============================================================================

trigger_always

==============================================================================
*/

/// `trigger_always_think` (a `ThinkFn`).
pub fn trigger_always_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g_use_targets(g, imp, Some(ent), Some(ent))?;
    g_free_entity(g, imp, ent);
    Ok(())
}

/// `SP_trigger_always`: fires its targets once at level start.
pub fn sp_trigger_always(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // we must have some delay to make sure our use targets are present
    g.ents[ent].nextthink = g.level.time + 300;
    g.ents[ent].think = Some(trigger_always_think);
    Ok(())
}

/*
==============================================================================

trigger_push

==============================================================================
*/

/// `trigger_push_touch` (a `TouchFn`).
pub fn trigger_push_touch(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    other: usize,
    _trace: &Trace,
) -> Q3Result<()> {
    let Some(c) = g.ents[other].client else {
        return Ok(());
    };
    let pad = imp.gentity(self_).s;
    bg_touch_jump_pad(imp.player_state_mut(c), &pad);
    Ok(())
}

/// `AimAtTarget` (a `ThinkFn`): calculate `origin2` so the target apogee
/// will be hit.
pub fn aim_at_target(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let r = imp.gentity(self_).r;
    let origin = (r.absmin + r.absmax) * 0.5;

    let target = g.ents[self_].target.clone();
    let Some(ent) = g_pick_target(g, imp, target.as_deref()) else {
        g_free_entity(g, imp, self_);
        return Ok(());
    };

    let dest = imp.gentity(ent).s.origin;
    let height = dest[2] - origin[2];
    let gravity = g.cv.g_gravity.value;
    let time = (height / (0.5 * gravity)).sqrt();
    if time == 0.0 {
        g_free_entity(g, imp, self_);
        return Ok(());
    }

    // set s.origin2 to the push velocity
    let mut origin2 = dest - origin;
    origin2[2] = 0.0;
    let dist = origin2.normalize();

    let forward = dist / time;
    origin2 *= forward;

    origin2[2] = time * gravity;
    imp.gentity_mut(self_).s.origin2 = origin2;
    Ok(())
}

/// `SP_trigger_push`: must point at a target_position, which will be the
/// apex of the leap. This will be client side predicted, unlike
/// target_push.
pub fn sp_trigger_push(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    init_trigger(g, imp, self_)?;

    // unlike other triggers, we need to send this one to the client
    imp.gentity_mut(self_).r.sv_flags &= !SVF_NOCLIENT;

    // make sure the client precaches this sound
    g_sound_index(imp, "sound/world/jumppad.wav")?;

    imp.gentity_mut(self_).s.e_type = ET_PUSH_TRIGGER;
    g.ents[self_].touch = Some(trigger_push_touch);
    g.ents[self_].think = Some(aim_at_target);
    g.ents[self_].nextthink = g.level.time + FRAMETIME;
    imp.link_entity(self_);
    Ok(())
}

/// `Use_target_push` (a `UseFn`).
pub fn use_target_push(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let Some(activator) = activator else {
        return Ok(());
    };
    let Some(c) = g.ents[activator].client else {
        return Ok(());
    };

    let ps = *imp.player_state(c);
    if ps.pm_type != PM_NORMAL {
        return Ok(());
    }
    if ps.powerups[PW_FLIGHT as usize] != 0 {
        return Ok(());
    }

    let velocity = imp.gentity(self_).s.origin2;
    imp.player_state_mut(c).velocity = velocity;

    // play fly sound every 1.5 seconds
    if g.ents[activator].fly_sound_debounce_time < g.level.time {
        g.ents[activator].fly_sound_debounce_time = g.level.time + 1500;
        let noise = g.ents[self_].noise_index;
        g_sound(g, imp, activator, CHAN_AUTO, noise)?;
    }
    Ok(())
}

/// `SP_target_push`: pushes the activator along its angle at "speed", or
/// toward its target's apex (bouncepad 1 uses the jump pad sound).
pub fn sp_target_push(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    if g.ents[self_].speed == 0.0 {
        g.ents[self_].speed = 1000.0;
    }
    let speed = g.ents[self_].speed;
    {
        let e = imp.gentity_mut(self_);
        let mut origin2 = e.s.origin2;
        g_set_movedir(&mut e.s.angles, &mut origin2);
        e.s.origin2 = origin2 * speed;
    }

    g.ents[self_].noise_index = if g.ents[self_].spawnflags & 1 != 0 {
        g_sound_index(imp, "sound/world/jumppad.wav")?
    } else {
        g_sound_index(imp, "sound/misc/windfly.wav")?
    };
    if g.ents[self_].target.is_some() {
        let e = imp.gentity_mut(self_);
        e.r.absmin = e.s.origin;
        e.r.absmax = e.s.origin;
        g.ents[self_].think = Some(aim_at_target);
        g.ents[self_].nextthink = g.level.time + FRAMETIME;
    }
    g.ents[self_].use_ = Some(use_target_push);
    Ok(())
}

/*
==============================================================================

trigger_teleport

==============================================================================
*/

/// `trigger_teleporter_touch` (a `TouchFn`).
pub fn trigger_teleporter_touch(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    other: usize,
    _trace: &Trace,
) -> Q3Result<()> {
    let Some(c) = g.ents[other].client else {
        return Ok(());
    };
    if imp.player_state(c).pm_type == PM_DEAD {
        return Ok(());
    }
    // spectators only?
    if g.ents[self_].spawnflags & 1 != 0 && g.clients[c].sess.session_team != TEAM_SPECTATOR {
        return Ok(());
    }

    let target = g.ents[self_].target.clone();
    let Some(dest) = g_pick_target(g, imp, target.as_deref()) else {
        g_printf(imp, "Couldn't find teleporter destination\n");
        return Ok(());
    };

    let s = imp.gentity(dest).s;
    crate::misc::teleport_player(g, imp, other, s.origin, s.angles)
}

/// `SP_trigger_teleport`: teleports to its target (SPECTATOR 1: only
/// spectators, and not drawn).
pub fn sp_trigger_teleport(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    init_trigger(g, imp, self_)?;

    // unlike other triggers, we need to send this one to the client unless
    // it is a spectator trigger
    {
        let e = imp.gentity_mut(self_);
        if g.ents[self_].spawnflags & 1 != 0 {
            e.r.sv_flags |= SVF_NOCLIENT;
        } else {
            e.r.sv_flags &= !SVF_NOCLIENT;
        }
    }

    // make sure the client precaches this sound
    g_sound_index(imp, "sound/world/jumppad.wav")?;

    imp.gentity_mut(self_).s.e_type = ET_TELEPORT_TRIGGER;
    g.ents[self_].touch = Some(trigger_teleporter_touch);

    imp.link_entity(self_);
    Ok(())
}

/*
==============================================================================

trigger_hurt

==============================================================================
*/

/// `hurt_use` (a `UseFn`): toggles the trigger on and off.
pub fn hurt_use(
    _g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _other: Option<usize>,
    _activator: Option<usize>,
) -> Q3Result<()> {
    if imp.gentity(self_).r.linked != 0 {
        imp.unlink_entity(self_);
    } else {
        imp.link_entity(self_);
    }
    Ok(())
}

/// `hurt_touch` (a `TouchFn`).
pub fn hurt_touch(g: &mut Game, imp: &mut dyn GameImport, self_: usize, other: usize, _trace: &Trace) -> Q3Result<()> {
    if !g.ents[other].takedamage {
        return Ok(());
    }

    if g.ents[self_].timestamp > g.level.time {
        return Ok(());
    }

    if g.ents[self_].spawnflags & 16 != 0 {
        g.ents[self_].timestamp = g.level.time + 1000;
    } else {
        g.ents[self_].timestamp = g.level.time + FRAMETIME;
    }

    // play sound
    if g.ents[self_].spawnflags & 4 == 0 {
        let noise = g.ents[self_].noise_index;
        g_sound(g, imp, other, CHAN_AUTO, noise)?;
    }

    let dflags = if g.ents[self_].spawnflags & 8 != 0 {
        DAMAGE_NO_PROTECTION
    } else {
        0
    };
    let damage = g.ents[self_].damage;
    crate::combat::g_damage(g, imp, other, Some(self_), Some(self_), None, None, damage, dflags, MOD_TRIGGER_HURT)
}

/// `SP_trigger_hurt`: hurts anything that touches it (START_OFF 1,
/// TOGGLE 2, SILENT 4, NO_PROTECTION 8, SLOW 16; "dmg" default 5).
///
/// ioq3 fix: `use` toggles every trigger_hurt (retail only set it with
/// TOGGLE, so a START_OFF trigger without it could never be turned on),
/// and a START_OFF trigger is explicitly unlinked.
pub fn sp_trigger_hurt(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    init_trigger(g, imp, self_)?;

    g.ents[self_].noise_index = g_sound_index(imp, "sound/world/electro.wav")?;
    g.ents[self_].touch = Some(hurt_touch);

    if g.ents[self_].damage == 0 {
        g.ents[self_].damage = 5;
    }

    g.ents[self_].use_ = Some(hurt_use);

    // link in to the world if starting active
    if g.ents[self_].spawnflags & 1 != 0 {
        imp.unlink_entity(self_);
    } else {
        imp.link_entity(self_);
    }
    Ok(())
}

/*
==============================================================================

timer

==============================================================================
*/

/// `func_timer_think` (a `ThinkFn`).
pub fn func_timer_think(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let activator = g.ents[self_].activator;
    g_use_targets(g, imp, Some(self_), activator)?;
    // set time before next firing
    let delay = g.ents[self_].wait + g.crandom() * g.ents[self_].random;
    g.ents[self_].nextthink = (g.level.time as f32 + 1000.0 * delay) as i32;
    Ok(())
}

/// `func_timer_use` (a `UseFn`).
pub fn func_timer_use(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    g.ents[self_].activator = activator;

    // if on, turn it off
    if g.ents[self_].nextthink != 0 {
        g.ents[self_].nextthink = 0;
        return Ok(());
    }

    // turn it on
    func_timer_think(g, imp, self_)
}

/// `SP_func_timer`: fires its targets every "wait" ± "random" seconds
/// (START_ON 1).
pub fn sp_func_timer(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    g.ents[self_].random = g_spawn_float(g, "random", "1").1;
    g.ents[self_].wait = g_spawn_float(g, "wait", "1").1;

    g.ents[self_].use_ = Some(func_timer_use);
    g.ents[self_].think = Some(func_timer_think);

    if g.ents[self_].random >= g.ents[self_].wait {
        g.ents[self_].random = g.ents[self_].wait - FRAMETIME as f32;
        let origin = imp.gentity(self_).s.origin;
        g_printf(imp, &format!("func_timer at {} has random >= wait\n", vtos(origin)));
    }

    if g.ents[self_].spawnflags & 1 != 0 {
        g.ents[self_].nextthink = g.level.time + FRAMETIME;
        g.ents[self_].activator = Some(self_);
    }

    imp.gentity_mut(self_).r.sv_flags = SVF_NOCLIENT;
    Ok(())
}
