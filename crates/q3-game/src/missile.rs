//! Projectiles (port of `code/game/g_missile.c`).

use q3_shared::ENTITYNUM_NONE;
use q3_shared::math::Vec3;

use crate::game::Game;
use crate::{GameImport, Q3Result};
use q3_bg::*;

/// g_missile.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// Advance one server tick, including grenade bounces before the fuse expires.
pub fn g_run_missile(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    use q3_shared::surfaceflags::{SURF_METALSTEPS, SURF_NOIMPACT};
    let e = *imp.gentity(ent);
    let time = g.level.time;
    let end = bg_evaluate_trajectory(&e.s.pos, time)?;
    let start = e.r.current_origin;
    let mut tr = imp.trace(start, e.r.mins, e.r.maxs, end, e.r.owner_num, MASK_SHOT);
    if tr.startsolid || tr.allsolid {
        tr = imp.trace(start, e.r.mins, e.r.maxs, start, e.r.owner_num, MASK_SHOT);
        tr.fraction = 0.;
    }
    imp.gentity_mut(ent).r.current_origin = tr.endpos;
    imp.link_entity(ent);
    let mut impact = tr.fraction < 1.;
    let target = tr.entity_num as usize;
    if impact && tr.surface_flags & SURF_NOIMPACT != 0 {
        crate::utils::g_free_entity(g, imp, ent);
        return Ok(());
    }
    if impact && !g.ents[target].takedamage && e.s.e_flags & EF_BOUNCE_HALF != 0 {
        let when = g.level.previous_time + ((time - g.level.previous_time) as f32 * tr.fraction) as i32;
        let v = bg_evaluate_trajectory_delta(&e.s.pos, when)?;
        let normal = tr.plane.normal;
        let velocity = (v - normal * (2. * v.dot(normal))) * 0.65;
        if normal[2] > 0.2 && velocity.length() < 40. {
            crate::utils::g_set_origin(imp, ent, tr.endpos);
        } else {
            let missile = imp.gentity_mut(ent);
            missile.r.current_origin = tr.endpos + normal;
            missile.s.pos.tr_base = missile.r.current_origin;
            missile.s.pos.tr_delta = velocity;
            missile.s.pos.tr_time = time;
        }
        crate::utils::g_add_event(g, imp, ent, EV_GRENADE_BOUNCE, 0);
        impact = false;
    }
    if !impact && time < g.ents[ent].nextthink {
        return Ok(());
    }
    let owner = e.r.owner_num as usize;
    let direct = impact && g.ents[target].takedamage;
    let accurate = direct && crate::weapon::log_accuracy_hit(g, imp, target, owner);
    if direct {
        let mut velocity = bg_evaluate_trajectory_delta(&e.s.pos, time)?;
        if velocity == Vec3::ZERO {
            velocity[2] = 1.;
        }
        crate::combat::g_damage(
            g,
            imp,
            target,
            Some(ent),
            Some(owner),
            Some(velocity),
            Some(tr.endpos),
            g.ents[ent].damage,
            0,
            g.ents[ent].method_of_death,
        )?;
    }
    let event = if direct && g.ents[target].client.is_some() {
        EV_MISSILE_HIT
    } else if impact && tr.surface_flags & SURF_METALSTEPS != 0 {
        EV_MISSILE_MISS_METAL
    } else {
        EV_MISSILE_MISS
    };
    let (pos, normal) = if impact {
        let mut pos = tr.endpos;
        crate::weapon::snap_vector_towards(&mut pos, e.s.pos.tr_base);
        (pos, tr.plane.normal)
    } else {
        let mut pos = bg_evaluate_trajectory(&imp.gentity(ent).s.pos, time)?;
        snap_vector(&mut pos);
        (pos, Vec3([0., 0., 1.]))
    };
    crate::utils::g_add_event(g, imp, ent, event, q3_shared::math::dir_to_byte(normal));
    crate::utils::g_set_origin(imp, ent, pos);
    imp.gentity_mut(ent).s.e_type = ET_GENERAL;
    if event == EV_MISSILE_HIT {
        imp.gentity_mut(ent).s.other_entity_num = tr.entity_num;
    }
    g.ents[ent].free_after_event = true;
    g.ents[ent].nextthink = 0;
    let splash = crate::combat::g_radius_damage(
        g,
        imp,
        pos,
        Some(owner),
        g.ents[ent].splash_damage as f32,
        g.ents[ent].splash_radius as f32,
        impact.then_some(target),
        g.ents[ent].splash_method_of_death,
    )?;
    if (accurate || splash) && g.ents[owner].client.is_some() {
        g.clients[owner].accuracy_hits += 1;
    }
    imp.link_entity(ent);
    Ok(())
}

pub fn fire_projectile(
    g: &mut Game,
    imp: &mut dyn GameImport,
    owner: usize,
    start: Vec3,
    dir: Vec3,
    weapon: i32,
    scale: f32,
) -> Q3Result<()> {
    use q3_shared::state::tr_type;
    let (name, speed, lifetime, damage, splash, radius, method, splash_method) = match weapon {
        WP_GRENADE_LAUNCHER => ("grenade", 700., 2500, 100., 100., 150, MOD_GRENADE, MOD_GRENADE_SPLASH),
        WP_ROCKET_LAUNCHER => ("rocket", 900., 15000, 100., 100., 120, MOD_ROCKET, MOD_ROCKET_SPLASH),
        WP_PLASMAGUN => ("plasma", 2000., 10000, 20., 15., 20, MOD_PLASMA, MOD_PLASMA_SPLASH),
        WP_BFG => ("bfg", 2000., 10000, 100., 100., 120, MOD_BFG, MOD_BFG_SPLASH),
        _ => return Err(q3_common::error::ComError::drop("invalid projectile weapon")),
    };
    let n = crate::utils::g_spawn(g, imp)?;
    let missile = &mut g.ents[n];
    missile.classname = name.into();
    missile.parent = Some(owner);
    missile.damage = (damage * scale) as i32;
    missile.splash_damage = (splash * scale) as i32;
    missile.splash_radius = radius;
    missile.method_of_death = method;
    missile.splash_method_of_death = splash_method;
    missile.clipmask = MASK_SHOT;
    missile.nextthink = g.level.time + lifetime;
    let e = imp.gentity_mut(n);
    e.s.e_type = ET_MISSILE;
    e.s.weapon = weapon;
    e.r.sv_flags = q3_shared::game::SVF_USE_CURRENT_ORIGIN;
    e.r.owner_num = owner as i32;
    e.r.current_origin = start;
    e.s.pos.tr_type = tr_type::LINEAR;
    let mut dir = dir;
    if weapon == WP_GRENADE_LAUNCHER {
        dir[2] += 0.2;
        e.s.pos.tr_type = tr_type::GRAVITY;
        e.s.e_flags = EF_BOUNCE_HALF;
    }
    e.s.pos.tr_base = start;
    e.s.pos.tr_time = g.level.time - 50;
    e.s.pos.tr_delta = dir.normalized().0 * speed;
    snap_vector(&mut e.s.pos.tr_delta);
    Ok(())
}

/// `fire_grapple`.
pub fn fire_grapple(
    _g: &mut Game,
    _imp: &mut dyn GameImport,
    _self_: usize,
    _start: Vec3,
    _dir: Vec3,
) -> Q3Result<usize> {
    Ok(ENTITYNUM_NONE as usize) // TODO port
}
