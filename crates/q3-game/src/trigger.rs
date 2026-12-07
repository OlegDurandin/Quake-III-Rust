//! Triggers (port of `code/game/g_trigger.c`).

use q3_shared::state::Trace;

use crate::game::Game;
use crate::{GameImport, Q3Result};
use q3_bg::*;

/// g_trigger.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `trigger_teleporter_touch` (a `TouchFn`).
pub fn trigger_teleporter_touch(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    other: usize,
    _trace: &Trace,
) -> Q3Result<()> {
    if g.ents[self_].spawnflags & 1 != 0 && g.clients[other].sess.session_team != TEAM_SPECTATOR {
        return Ok(());
    }
    let name = g.ents[self_].target.clone();
    if let Some(dest) = crate::utils::g_pick_target(g, imp, name.as_deref()) {
        let s = imp.gentity(dest).s;
        crate::misc::teleport_player(g, imp, other, s.origin, s.angles)?;
    }
    Ok(())
}

/// `SP_trigger_multiple`.
pub fn sp_trigger_multiple(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].touch = Some(multiple_touch);
    if g.ents[ent].wait == 0. {
        g.ents[ent].wait = 0.5;
    }
    init_trigger(g, imp, ent, false);
    Ok(())
}

/// `SP_trigger_always`.
pub fn sp_trigger_always(g: &mut Game, _imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    g.ents[n].nextthink = g.level.time + 300;
    g.ents[n].think = Some(|g, imp, n| {
        crate::utils::g_use_targets(g, imp, Some(n), Some(n))?;
        crate::utils::g_free_entity(g, imp, n);
        Ok(())
    });
    Ok(())
}

/// `SP_trigger_push`.
pub fn sp_trigger_push(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].touch = Some(push_touch);
    g.ents[ent].think = Some(aim_at_target);
    g.ents[ent].nextthink = g.level.time + crate::local::FRAMETIME;
    imp.gentity_mut(ent).s.e_type = ET_PUSH_TRIGGER;
    crate::utils::g_sound_index(imp, "sound/world/jumppad.wav")?;
    init_trigger(g, imp, ent, true);
    Ok(())
}

/// `SP_target_push`.
pub fn sp_target_push(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    let e = &mut g.ents[n];
    if e.speed == 0. {
        e.speed = 1000.;
    }
    let s = &mut imp.gentity_mut(n).s;
    crate::utils::g_set_movedir(&mut s.angles, &mut s.origin2);
    s.origin2 = s.origin2 * e.speed;
    if e.target.is_some() {
        let origin = s.origin;
        let r = &mut imp.gentity_mut(n).r;
        r.absmin = origin;
        r.absmax = origin;
        e.think = Some(aim_at_target);
        e.nextthink = g.level.time + crate::local::FRAMETIME;
    }
    e.noise_index = crate::utils::g_sound_index(
        imp,
        if e.spawnflags & 1 != 0 {
            "sound/world/jumppad.wav"
        } else {
            "sound/misc/windfly.wav"
        },
    )?;
    e.use_ = Some(|g, imp, n, _, activator| {
        let Some(client) = activator.filter(|&c| g.ents[c].client.is_some()) else {
            return Ok(());
        };
        let velocity = imp.gentity(n).s.origin2;
        let ps = imp.player_state_mut(client);
        if ps.pm_type == PM_NORMAL && ps.powerups[PW_FLIGHT as usize] == 0 {
            ps.velocity = velocity;
            if g.ents[client].fly_sound_debounce_time < g.level.time {
                g.ents[client].fly_sound_debounce_time = g.level.time + 1500;
                crate::utils::g_sound(g, imp, client, 0, g.ents[n].noise_index)?;
            }
        }
        Ok(())
    });
    Ok(())
}

/// `SP_trigger_teleport`.
pub fn sp_trigger_teleport(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].touch = Some(trigger_teleporter_touch);
    imp.gentity_mut(ent).s.e_type = ET_TELEPORT_TRIGGER;
    init_trigger(g, imp, ent, g.ents[ent].spawnflags & 1 == 0);
    Ok(())
}

/// `SP_trigger_hurt`.
pub fn sp_trigger_hurt(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].touch = Some(hurt_touch);
    if g.ents[ent].damage == 0 {
        g.ents[ent].damage = 5;
    }
    init_trigger(g, imp, ent, false);
    Ok(())
}

/// `SP_func_timer`.
pub fn sp_func_timer(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    let wait = crate::spawn::g_spawn_float(g, "wait", "1").1.max(0.1);
    let random = crate::spawn::g_spawn_float(g, "random", "1")
        .1
        .clamp(0., (wait - 0.1).max(0.));
    let e = &mut g.ents[n];
    e.wait = wait;
    e.random = random;
    e.think = Some(timer_tick);
    e.use_ = Some(|g, imp, n, _, activator| {
        g.ents[n].activator = activator;
        if g.ents[n].nextthink != 0 {
            g.ents[n].nextthink = 0;
            Ok(())
        } else {
            timer_tick(g, imp, n)
        }
    });
    if e.spawnflags & 1 != 0 {
        e.nextthink = g.level.time + crate::local::FRAMETIME;
        e.activator = Some(n);
    }
    imp.gentity_mut(n).r.sv_flags = q3_shared::game::SVF_NOCLIENT;
    Ok(())
}

fn timer_tick(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    crate::utils::g_use_targets(g, imp, Some(n), g.ents[n].activator)?;
    g.ents[n].nextthink = g.level.time + ((g.ents[n].wait + g.crandom() * g.ents[n].random) * 1000.) as i32;
    Ok(())
}

fn init_trigger(g: &Game, imp: &mut dyn GameImport, ent: usize, visible: bool) {
    if let Some(model) = &g.ents[ent].model {
        imp.set_brush_model(ent, model);
    }
    let r = &mut imp.gentity_mut(ent).r;
    r.contents = q3_shared::surfaceflags::CONTENTS_TRIGGER;
    if !visible {
        r.sv_flags |= q3_shared::game::SVF_NOCLIENT;
    }
    imp.link_entity(ent);
}

/// `AimAtTarget`: aim the pad at its target after all targets have spawned.
fn aim_at_target(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let name = g.ents[ent].target.clone();
    let dest = crate::utils::g_pick_target(g, imp, name.as_deref());
    if let Some(dest) = dest {
        let r = imp.gentity(ent).r;
        let delta = imp.gentity(dest).s.origin - (r.absmin + r.absmax) * 0.5;
        let gravity = g.cv.g_gravity.value;
        let time = (2. * delta[2] / gravity).sqrt();
        if time.is_finite() && time > 0. {
            let mut velocity = delta * (1. / time);
            velocity[2] = time * gravity;
            imp.gentity_mut(ent).s.origin2 = velocity;
            return Ok(());
        }
    }
    crate::utils::g_free_entity(g, imp, ent);
    Ok(())
}

fn push_touch(_: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, _: &Trace) -> Q3Result<()> {
    let pad = imp.gentity(ent).s;
    bg_touch_jump_pad(imp.player_state_mut(other), &pad);
    Ok(())
}

fn hurt_touch(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, _: &Trace) -> Q3Result<()> {
    if g.ents[ent].timestamp > g.level.time {
        return Ok(());
    }
    let flags = g.ents[ent].spawnflags;
    g.ents[ent].timestamp = g.level.time + if flags & 16 != 0 { 1000 } else { crate::local::FRAMETIME };
    crate::combat::g_damage(
        g,
        imp,
        other,
        Some(ent),
        Some(ent),
        None,
        None,
        g.ents[ent].damage,
        if flags & 8 != 0 {
            crate::local::DAMAGE_NO_PROTECTION
        } else {
            0
        },
        MOD_TRIGGER_HURT,
    )
}

fn multiple_touch(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, _: &Trace) -> Q3Result<()> {
    if g.ents[ent].timestamp > g.level.time {
        return Ok(());
    }
    crate::utils::g_use_targets(g, imp, Some(ent), Some(other))?;
    if g.ents[ent].wait < 0. {
        g.ents[ent].touch = None;
    } else {
        g.ents[ent].timestamp = g.level.time + ((g.ents[ent].wait + g.crandom() * g.ents[ent].random) * 1000.) as i32;
    }
    Ok(())
}
