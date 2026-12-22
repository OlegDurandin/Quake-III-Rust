//! Projectiles (port of `code/game/g_missile.c`).
//!
//! Retail baseq3 build: the MISSIONPACK proximity mine (`ProximityMine_*`,
//! `fire_prox`), nails (`fire_nail`) and the invulnerability sphere bounce
//! are not ported.

use q3_bg::*;
use q3_shared::game::SVF_USE_CURRENT_ORIGIN;
use q3_shared::math::{Vec3, dir_to_byte};
use q3_shared::state::{Trace, tr_type};
use q3_shared::surfaceflags::{SURF_METALSTEPS, SURF_NOIMPACT};

use crate::game::Game;
use crate::local::*;
use crate::weapon::snap_vector_towards;
use crate::{GameImport, Q3Result};

/// g_missile.c statics (none).
#[derive(Debug, Default)]
pub struct State {}

/// `MISSILE_PRESTEP_TIME`: move a bit on the very first frame.
const MISSILE_PRESTEP_TIME: i32 = 50;

/// `G_BounceMissile`: reflects the velocity on the trace plane.
///
/// ioq3: a grenade that comes to rest stores `level.time / 4` in `s.time`.
pub fn g_bounce_missile(g: &mut Game, imp: &mut dyn GameImport, ent: usize, trace: &Trace) -> Q3Result<()> {
    // reflect the velocity on the trace plane
    let hit_time =
        g.level.previous_time + ((g.level.time - g.level.previous_time) as f32 * trace.fraction) as i32;
    let pos = imp.gentity(ent).s.pos;
    let velocity = bg_evaluate_trajectory_delta(&pos, hit_time)?;
    let normal = trace.plane.normal;
    let dot = velocity.dot(normal);
    let level_time = g.level.time;
    let e = imp.gentity_mut(ent);
    e.s.pos.tr_delta = velocity.ma(-2. * dot, normal);

    if e.s.e_flags & EF_BOUNCE_HALF != 0 {
        e.s.pos.tr_delta *= 0.65;
        // check for stop
        if normal[2] > 0.2 && e.s.pos.tr_delta.length() < 40. {
            crate::utils::g_set_origin(imp, ent, trace.endpos);
            imp.gentity_mut(ent).s.time = level_time / 4;
            return Ok(());
        }
    }

    e.r.current_origin += normal;
    e.s.pos.tr_base = e.r.current_origin;
    e.s.pos.tr_time = level_time;
    Ok(())
}

/// `G_ExplodeMissile` (the missiles' `ThinkFn`): explode a missile without
/// an impact.
pub fn g_explode_missile(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let pos = imp.gentity(ent).s.pos;
    let mut origin = bg_evaluate_trajectory(&pos, g.level.time)?;
    snap_vector(&mut origin);
    crate::utils::g_set_origin(imp, ent, origin);

    // we don't have a valid direction, so just point straight up
    let dir = Vec3([0., 0., 1.]);

    imp.gentity_mut(ent).s.e_type = ET_GENERAL;
    crate::utils::g_add_event(g, imp, ent, EV_MISSILE_MISS, dir_to_byte(dir));

    g.ents[ent].free_after_event = true;

    // splash damage
    if g.ents[ent].splash_damage != 0 {
        let e = &g.ents[ent];
        let (parent, splash, radius, mod_) =
            (e.parent, e.splash_damage as f32, e.splash_radius as f32, e.splash_method_of_death);
        let current_origin = imp.gentity(ent).r.current_origin;
        if crate::combat::g_radius_damage(g, imp, current_origin, parent, splash, radius, Some(ent), mod_)? {
            let owner = imp.gentity(ent).r.owner_num as usize;
            if let Some(c) = g.ents[owner].client {
                g.clients[c].accuracy_hits += 1;
            }
        }
    }

    imp.link_entity(ent);
    Ok(())
}

/// `G_MissileImpact`.
pub fn g_missile_impact(g: &mut Game, imp: &mut dyn GameImport, ent: usize, trace: &Trace) -> Q3Result<()> {
    let mut trace = *trace;
    let mut hit_client = false;
    let other = trace.entity_num as usize;

    // Ferrovane's slag sticks where it lands and bursts on its fuse
    if !g.ents[other].takedamage && g.ents[ent].classname == "slag" {
        return stick_slag(g, imp, ent, &trace);
    }

    // check for bounce
    if !g.ents[other].takedamage && imp.gentity(ent).s.e_flags & (EF_BOUNCE | EF_BOUNCE_HALF) != 0 {
        g_bounce_missile(g, imp, ent, &trace)?;
        crate::utils::g_add_event(g, imp, ent, EV_GRENADE_BOUNCE, 0);
        return Ok(());
    }

    let owner = imp.gentity(ent).r.owner_num as usize;

    // impact damage
    if g.ents[other].takedamage {
        // FIXME: wrong damage direction?
        if g.ents[ent].damage != 0 {
            if crate::weapon::log_accuracy_hit(g, imp, other, owner) {
                if let Some(c) = g.ents[owner].client {
                    g.clients[c].accuracy_hits += 1;
                }
                hit_client = true;
            }
            let s = imp.gentity(ent).s;
            let mut velocity = bg_evaluate_trajectory_delta(&s.pos, g.level.time)?;
            if velocity.length() == 0. {
                velocity[2] = 1.; // stepped on a grenade
            }
            let (damage, mod_) = (g.ents[ent].damage, g.ents[ent].method_of_death);
            crate::combat::g_damage(g, imp, other, Some(ent), Some(owner), Some(velocity), Some(s.origin), damage, 0, mod_)?;
        }
    }

    if g.ents[ent].classname == "hook" {
        let nent = crate::utils::g_spawn(g, imp)?;
        let tr_base = imp.gentity(ent).s.pos.tr_base;
        let mut v;
        if g.ents[other].takedamage && g.ents[other].client.is_some() {
            crate::utils::g_add_event(g, imp, nent, EV_MISSILE_HIT, dir_to_byte(trace.plane.normal));
            let other_number = imp.gentity(other).s.number;
            imp.gentity_mut(nent).s.other_entity_num = other_number;

            g.ents[ent].enemy = Some(other);

            let or = imp.gentity(other).r;
            v = or.current_origin + (or.mins + or.maxs) * 0.5;

            snap_vector_towards(&mut v, tr_base, g.retail_rules); // save net bandwidth
        } else {
            v = trace.endpos;
            crate::utils::g_add_event(g, imp, nent, EV_MISSILE_MISS, dir_to_byte(trace.plane.normal));
            g.ents[ent].enemy = None;
        }

        snap_vector_towards(&mut v, tr_base, g.retail_rules); // save net bandwidth

        g.ents[nent].free_after_event = true;
        // change over to a normal entity right at the point of impact
        imp.gentity_mut(nent).s.e_type = ET_GENERAL;
        imp.gentity_mut(ent).s.e_type = ET_GRAPPLE;

        crate::utils::g_set_origin(imp, ent, v);
        crate::utils::g_set_origin(imp, nent, v);

        g.ents[ent].think = Some(crate::weapon::weapon_hook_think);
        g.ents[ent].nextthink = g.level.time + FRAMETIME;

        let current_origin = imp.gentity(ent).r.current_origin;
        if let Some(parent) = g.ents[ent].parent
            && let Some(c) = g.ents[parent].client
        {
            let ps = imp.player_state_mut(c);
            ps.pm_flags |= PMF_GRAPPLE_PULL;
            ps.grapple_point = current_origin;
        }

        imp.link_entity(ent);
        imp.link_entity(nent);

        return Ok(());
    }

    // is it cheaper in bandwidth to just remove this ent and create a new
    // one, rather than changing the missile into the explosion?

    if g.ents[other].takedamage && g.ents[other].client.is_some() {
        crate::utils::g_add_event(g, imp, ent, EV_MISSILE_HIT, dir_to_byte(trace.plane.normal));
        let other_number = imp.gentity(other).s.number;
        imp.gentity_mut(ent).s.other_entity_num = other_number;
    } else if trace.surface_flags & SURF_METALSTEPS != 0 {
        crate::utils::g_add_event(g, imp, ent, EV_MISSILE_MISS_METAL, dir_to_byte(trace.plane.normal));
    } else {
        crate::utils::g_add_event(g, imp, ent, EV_MISSILE_MISS, dir_to_byte(trace.plane.normal));
    }

    g.ents[ent].free_after_event = true;

    // change over to a normal entity right at the point of impact
    imp.gentity_mut(ent).s.e_type = ET_GENERAL;

    let tr_base = imp.gentity(ent).s.pos.tr_base;
    snap_vector_towards(&mut trace.endpos, tr_base, g.retail_rules); // save net bandwidth

    crate::utils::g_set_origin(imp, ent, trace.endpos);

    // splash damage (doesn't apply to person directly hit)
    if g.ents[ent].splash_damage != 0 {
        let e = &g.ents[ent];
        let (parent, splash, radius, mod_) =
            (e.parent, e.splash_damage as f32, e.splash_radius as f32, e.splash_method_of_death);
        if crate::combat::g_radius_damage(g, imp, trace.endpos, parent, splash, radius, Some(other), mod_)?
            && !hit_client
            && let Some(c) = g.ents[owner].client
        {
            g.clients[c].accuracy_hits += 1;
        }
    }

    imp.link_entity(ent);
    Ok(())
}

/// `G_RunMissile`.
pub fn g_run_missile(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // get current position
    let e = *imp.gentity(ent);
    let origin = bg_evaluate_trajectory(&e.s.pos, g.level.time)?;

    // if this missile bounced off an invulnerability sphere
    let passent = match g.ents[ent].target_ent {
        Some(t) => imp.gentity(t).s.number,
        // ignore interactions with the missile owner
        None => e.r.owner_num,
    };

    // trace a line from the previous position to the current position
    let clipmask = g.ents[ent].clipmask;
    let mut tr = imp.trace(e.r.current_origin, e.r.mins, e.r.maxs, origin, passent, clipmask);

    if tr.startsolid || tr.allsolid {
        // make sure the tr.entityNum is set to the entity we're stuck in
        tr = imp.trace(e.r.current_origin, e.r.mins, e.r.maxs, e.r.current_origin, passent, clipmask);
        tr.fraction = 0.;
    } else {
        imp.gentity_mut(ent).r.current_origin = tr.endpos;
    }

    imp.link_entity(ent);

    if tr.fraction != 1. {
        // never explode or bounce on sky
        if tr.surface_flags & SURF_NOIMPACT != 0 {
            // If grapple, reset owner
            if let Some(parent) = g.ents[ent].parent
                && let Some(c) = g.ents[parent].client
                && g.clients[c].hook == Some(ent)
            {
                g.clients[c].hook = None;
            }
            crate::utils::g_free_entity(g, imp, ent);
            return Ok(());
        }
        g_missile_impact(g, imp, ent, &tr)?;
        if imp.gentity(ent).s.e_type != ET_MISSILE {
            return Ok(()); // exploded
        }
    }

    // check think function after bouncing
    crate::main::g_run_think(g, imp, ent)
}

//=============================================================================

/// The common part of the `fire_*` functions: spawns the projectile with
/// the given classname, weapon, trajectory type and speed.
#[allow(clippy::too_many_arguments)]
fn spawn_bolt(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    start: Vec3,
    dir: Vec3,
    classname: &str,
    weapon: i32,
    tr_type: i32,
    speed: f32,
) -> Q3Result<usize> {
    let mut dir = dir;
    dir.normalize();

    let bolt = crate::utils::g_spawn(g, imp)?;
    g.ents[bolt].classname = classname.into();
    let owner = imp.gentity(self_).s.number;
    let b = imp.gentity_mut(bolt);
    b.s.e_type = ET_MISSILE;
    b.r.sv_flags = SVF_USE_CURRENT_ORIGIN;
    b.s.weapon = weapon;
    b.r.owner_num = owner;
    b.s.pos.tr_type = tr_type;
    b.s.pos.tr_time = g.level.time - MISSILE_PRESTEP_TIME; // move a bit on the very first frame
    b.s.pos.tr_base = start;
    b.s.pos.tr_delta = dir * speed;
    snap_vector(&mut b.s.pos.tr_delta); // save net bandwidth
    b.r.current_origin = start;

    let e = &mut g.ents[bolt];
    e.parent = Some(self_);
    e.clipmask = MASK_SHOT;
    e.target_ent = None;
    Ok(bolt)
}

/// Sets the damage fields of a projectile.
fn set_bolt_damage(g: &mut Game, bolt: usize, damage: i32, splash: i32, radius: i32, mod_: i32, splash_mod: i32) {
    let e = &mut g.ents[bolt];
    e.damage = damage;
    e.splash_damage = splash;
    e.splash_radius = radius;
    e.method_of_death = mod_;
    e.splash_method_of_death = splash_mod;
}

/// `fire_plasma`.
pub fn fire_plasma(g: &mut Game, imp: &mut dyn GameImport, self_: usize, start: Vec3, dir: Vec3) -> Q3Result<usize> {
    let bolt = spawn_bolt(g, imp, self_, start, dir, "plasma", WP_PLASMAGUN, tr_type::LINEAR, 2000.)?;
    g.ents[bolt].nextthink = g.level.time + 10000;
    g.ents[bolt].think = Some(g_explode_missile);
    set_bolt_damage(g, bolt, 20, 15, 20, MOD_PLASMA, MOD_PLASMA_SPLASH);
    Ok(bolt)
}

/// `fire_grenade`.
pub fn fire_grenade(g: &mut Game, imp: &mut dyn GameImport, self_: usize, start: Vec3, dir: Vec3) -> Q3Result<usize> {
    let bolt = spawn_bolt(g, imp, self_, start, dir, "grenade", WP_GRENADE_LAUNCHER, tr_type::GRAVITY, 700.)?;
    g.ents[bolt].nextthink = g.level.time + 2500;
    g.ents[bolt].think = Some(g_explode_missile);
    imp.gentity_mut(bolt).s.e_flags = EF_BOUNCE_HALF;
    set_bolt_damage(g, bolt, 100, 100, 150, MOD_GRENADE, MOD_GRENADE_SPLASH);
    Ok(bolt)
}

/// Ferrovane's Slag Lobber: a slow glob of molten metal under gravity. It
/// bursts on a drone; on anything else it sticks ([`stick_slag`]) and
/// bursts when its fuse runs out.
pub fn fire_slag(g: &mut Game, imp: &mut dyn GameImport, self_: usize, start: Vec3, dir: Vec3) -> Q3Result<usize> {
    let bolt = spawn_bolt(g, imp, self_, start, dir, "slag", WP_GRENADE_LAUNCHER, tr_type::GRAVITY, 650.)?;
    g.ents[bolt].nextthink = g.level.time + SLAG_FUSE;
    g.ents[bolt].think = Some(g_explode_missile);
    set_bolt_damage(g, bolt, 90, 80, 140, MOD_GRENADE, MOD_GRENADE_SPLASH);
    Ok(bolt)
}

/// How long a slag glob lasts, in milliseconds.
pub const SLAG_FUSE: i32 = 1600;

/// A slag glob lands on a surface: it stops there, a little off it, and
/// waits for its fuse.
fn stick_slag(g: &mut Game, imp: &mut dyn GameImport, ent: usize, trace: &Trace) -> Q3Result<()> {
    let at = trace.endpos.ma(1., trace.plane.normal);
    let time = g.level.time;
    let e = imp.gentity_mut(ent);
    e.s.pos.tr_type = tr_type::STATIONARY;
    e.s.pos.tr_base = at;
    e.s.pos.tr_delta = Vec3::ZERO;
    e.s.pos.tr_time = time;
    e.r.current_origin = at;
    crate::utils::g_add_event(g, imp, ent, EV_GRENADE_BOUNCE, 0);
    imp.link_entity(ent);
    Ok(())
}

/// `fire_bfg`.
pub fn fire_bfg(g: &mut Game, imp: &mut dyn GameImport, self_: usize, start: Vec3, dir: Vec3) -> Q3Result<usize> {
    let bolt = spawn_bolt(g, imp, self_, start, dir, "bfg", WP_BFG, tr_type::LINEAR, 2000.)?;
    g.ents[bolt].nextthink = g.level.time + 10000;
    g.ents[bolt].think = Some(g_explode_missile);
    set_bolt_damage(g, bolt, 100, 100, 120, MOD_BFG, MOD_BFG_SPLASH);
    Ok(bolt)
}

/// `fire_rocket`.
pub fn fire_rocket(g: &mut Game, imp: &mut dyn GameImport, self_: usize, start: Vec3, dir: Vec3) -> Q3Result<usize> {
    let bolt = spawn_bolt(g, imp, self_, start, dir, "rocket", WP_ROCKET_LAUNCHER, tr_type::LINEAR, 900.)?;
    g.ents[bolt].nextthink = g.level.time + 15000;
    g.ents[bolt].think = Some(g_explode_missile);
    set_bolt_damage(g, bolt, 100, 100, 120, MOD_ROCKET, MOD_ROCKET_SPLASH);
    Ok(bolt)
}

/// `fire_grapple`.
pub fn fire_grapple(g: &mut Game, imp: &mut dyn GameImport, self_: usize, start: Vec3, dir: Vec3) -> Q3Result<usize> {
    let hook = spawn_bolt(g, imp, self_, start, dir, "hook", WP_GRAPPLING_HOOK, tr_type::LINEAR, 800.)?;
    g.ents[hook].nextthink = g.level.time + 10000;
    g.ents[hook].think = Some(crate::weapon::weapon_hook_free);
    g.ents[hook].method_of_death = MOD_GRAPPLE;
    let owner = imp.gentity(self_).s.number;
    imp.gentity_mut(hook).s.other_entity_num = owner; // use to match beam in client
    if let Some(c) = g.ents[self_].client {
        g.clients[c].hook = Some(hook);
    }
    Ok(hook)
}
