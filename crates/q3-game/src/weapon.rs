//! Weapon firing (port of `code/game/g_weapon.c`).

use q3_shared::math::Vec3;

use crate::game::Game;
use crate::{GameImport, Q3Result};
use q3_bg::*;

/// g_weapon.c statics (`s_quadFactor`, `forward`, `right`, `up`,
/// `muzzle`).
#[derive(Debug, Default)]
pub struct State {}

/// `LogAccuracyHit`.
pub fn log_accuracy_hit(g: &Game, imp: &mut dyn GameImport, target: usize, attacker: usize) -> bool {
    target != attacker
        && g.ents[target].takedamage
        && g.ents[target].client.is_some()
        && g.ents[attacker].client.is_some()
        && imp.player_state(target).stats[STAT_HEALTH] > 0
}

/// `CalcMuzzlePoint`: the muzzle point for `ent` given its view vectors.
pub fn calc_muzzle_point(
    _g: &Game,
    imp: &mut dyn GameImport,
    ent: usize,
    forward: Vec3,
    _right: Vec3,
    _up: Vec3,
) -> Vec3 {
    let mut origin = imp.gentity(ent).s.pos.tr_base + forward * 14.;
    origin[2] += imp.player_state(ent).viewheight as f32;
    snap_vector(&mut origin);
    origin
}

/// `SnapVectorTowards`: round a vector to integers for more efficient
/// network transmission, but make sure that it rounds towards a given
/// point rather than blindly truncating.
pub fn snap_vector_towards(v: &mut Vec3, to: Vec3) {
    for i in 0..3 {
        v[i] = if to[i] <= v[i] { v[i].floor() } else { v[i].ceil() };
    }
}

/// `CheckGauntletAttack`.
pub fn check_gauntlet_attack(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<bool> {
    let ps = *imp.player_state(ent);
    let (forward, right, up) = q3_shared::math::angle_vectors(ps.viewangles);
    let start = calc_muzzle_point(g, imp, ent, forward, right, up);
    let tr = imp.trace(
        start,
        Vec3::ZERO,
        Vec3::ZERO,
        start + forward * 32.,
        ent as i32,
        MASK_SHOT,
    );
    let target = tr.entity_num as usize;
    if !g.ents[target].takedamage || tr.surface_flags & q3_shared::surfaceflags::SURF_NOIMPACT != 0 {
        return Ok(false);
    }
    if g.ents[target].client.is_some() {
        let n = crate::utils::g_temp_entity(g, imp, tr.endpos, EV_MISSILE_HIT)?;
        let s = &mut imp.gentity_mut(n).s;
        s.other_entity_num = tr.entity_num;
        s.event_parm = q3_shared::math::dir_to_byte(tr.plane.normal);
        s.weapon = WP_GAUNTLET;
    }
    let scale = if ps.powerups[PW_QUAD as usize] > g.level.time {
        g.cv.g_quadfactor.value
    } else {
        1.
    };
    crate::combat::g_damage(
        g,
        imp,
        target,
        Some(ent),
        Some(ent),
        Some(forward),
        Some(tr.endpos),
        (50. * scale) as i32,
        0,
        MOD_GAUNTLET,
    )?;
    Ok(true)
}

/// `Weapon_HookFree`.
pub fn weapon_hook_free(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) {
    // TODO port
}

/// `Weapon_HookThink` (a `ThinkFn`).
pub fn weapon_hook_think(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `FireWeapon`.
pub fn fire_weapon(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    use q3_shared::math::{angle_vectors, dir_to_byte, perpendicular_vector, q_crandom};
    let ps = *imp.player_state(ent);
    let (forward, right, up) = angle_vectors(ps.viewangles);
    let muzzle = calc_muzzle_point(g, imp, ent, forward, right, up);
    let scale = if ps.powerups[PW_QUAD as usize] > g.level.time {
        g.cv.g_quadfactor.value
    } else {
        1.
    };
    if ps.weapon == WP_GAUNTLET {
        return Ok(());
    }
    g.clients[ent].accuracy_shots += 1;
    if matches!(
        ps.weapon,
        WP_ROCKET_LAUNCHER | WP_GRENADE_LAUNCHER | WP_PLASMAGUN | WP_BFG
    ) {
        return crate::missile::fire_projectile(g, imp, ent, muzzle, forward, ps.weapon, scale);
    }
    if ps.weapon == WP_LIGHTNING {
        let tr = imp.trace(
            muzzle,
            Vec3::ZERO,
            Vec3::ZERO,
            muzzle + forward * LIGHTNING_RANGE as f32,
            ent as i32,
            MASK_SHOT,
        );
        if tr.entity_num == q3_shared::ENTITYNUM_NONE {
            return Ok(());
        }
        let target = tr.entity_num as usize;
        let flesh = g.ents[target].takedamage && g.ents[target].client.is_some();
        if log_accuracy_hit(g, imp, target, ent) {
            g.clients[ent].accuracy_hits += 1;
        }
        if g.ents[target].takedamage {
            crate::combat::g_damage(
                g,
                imp,
                target,
                Some(ent),
                Some(ent),
                Some(forward),
                Some(tr.endpos),
                (8. * scale) as i32,
                0,
                MOD_LIGHTNING,
            )?;
        }
        if flesh || tr.surface_flags & q3_shared::surfaceflags::SURF_NOIMPACT == 0 {
            let n =
                crate::utils::g_temp_entity(g, imp, tr.endpos, if flesh { EV_MISSILE_HIT } else { EV_MISSILE_MISS })?;
            let s = &mut imp.gentity_mut(n).s;
            s.event_parm = dir_to_byte(tr.plane.normal);
            if flesh {
                s.weapon = WP_LIGHTNING;
                s.other_entity_num = tr.entity_num;
            }
        }
        return Ok(());
    }
    if ps.weapon == WP_RAILGUN {
        // Trace through at most four bodies and restore all links before calling game callbacks.
        let end = muzzle + forward * 8192.;
        let mut hits = Vec::new();
        let mut tr = imp.trace(muzzle, Vec3::ZERO, Vec3::ZERO, end, ent as i32, MASK_SHOT);
        while tr.entity_num < q3_shared::ENTITYNUM_WORLD {
            hits.push(tr);
            if tr.contents & q3_shared::surfaceflags::CONTENTS_SOLID != 0 {
                break;
            }
            imp.unlink_entity(tr.entity_num as usize);
            if hits.len() == 4 {
                break;
            }
            tr = imp.trace(muzzle, Vec3::ZERO, Vec3::ZERO, end, ent as i32, MASK_SHOT);
        }
        for h in &hits {
            if h.contents & q3_shared::surfaceflags::CONTENTS_SOLID == 0 {
                imp.link_entity(h.entity_num as usize);
            }
        }
        let mut accurate = false;
        for h in hits {
            let target = h.entity_num as usize;
            accurate |= log_accuracy_hit(g, imp, target, ent);
            crate::combat::g_damage(
                g,
                imp,
                target,
                Some(ent),
                Some(ent),
                Some(forward),
                Some(h.endpos),
                (100. * scale) as i32,
                0,
                MOD_RAILGUN,
            )?;
        }
        if accurate {
            g.clients[ent].accuracy_hits += 1;
        }
        snap_vector_towards(&mut tr.endpos, muzzle);
        let ev = crate::utils::g_temp_entity(g, imp, tr.endpos, EV_RAILTRAIL)?;
        let s = &mut imp.gentity_mut(ev).s;
        s.client_num = ent as i32;
        s.origin2 = muzzle + right * 4. - up;
        s.event_parm = if tr.surface_flags & q3_shared::surfaceflags::SURF_NOIMPACT != 0 {
            255
        } else {
            dir_to_byte(tr.plane.normal)
        };
        return Ok(());
    }
    let (damage, mode, count) = match ps.weapon {
        WP_MACHINEGUN => (7, MOD_MACHINEGUN, 1),
        WP_SHOTGUN => (10, MOD_SHOTGUN, DEFAULT_SHOTGUN_COUNT),
        _ => return Ok(()),
    };
    let mut seed = 0;
    let mut shot_dir = forward;
    let mut shot_right = right;
    let mut shot_up = up;
    if ps.weapon == WP_SHOTGUN {
        seed = g.rand() & 255;
        let ev = crate::utils::g_temp_entity(g, imp, muzzle, EV_SHOTGUN)?;
        let s = &mut imp.gentity_mut(ev).s;
        s.origin2 = forward * 4096.;
        snap_vector(&mut s.origin2);
        s.event_parm = seed;
        s.other_entity_num = ent as i32;
        shot_dir = s.origin2.normalized().0;
        shot_right = perpendicular_vector(shot_dir);
        shot_up = shot_dir.cross(shot_right);
    }
    let mut hit = false;
    for _ in 0..count {
        let end = match ps.weapon {
            WP_SHOTGUN => {
                muzzle
                    + shot_dir * 131072.
                    + shot_right * (q_crandom(&mut seed) * 11200.)
                    + shot_up * (q_crandom(&mut seed) * 11200.)
            }
            _ => {
                let angle = g.random() * std::f32::consts::TAU;
                let u = angle.sin() * g.crandom() * 3200.;
                muzzle + forward * 131072. + right * (angle.cos() * g.crandom() * 3200.) + up * u
            }
        };
        let tr = imp.trace(muzzle, Vec3::ZERO, Vec3::ZERO, end, ent as i32, MASK_SHOT);
        let target = tr.entity_num as usize;
        if tr.surface_flags & q3_shared::surfaceflags::SURF_NOIMPACT != 0 {
            continue;
        }
        let flesh = g.ents[target].takedamage && g.ents[target].client.is_some();
        if ps.weapon == WP_MACHINEGUN {
            let ev = crate::utils::g_temp_entity(
                g,
                imp,
                tr.endpos,
                if flesh { EV_BULLET_HIT_FLESH } else { EV_BULLET_HIT_WALL },
            )?;
            let s = &mut imp.gentity_mut(ev).s;
            s.other_entity_num = ent as i32;
            s.event_parm = if flesh {
                tr.entity_num
            } else {
                dir_to_byte(tr.plane.normal)
            };
        }
        hit |= log_accuracy_hit(g, imp, target, ent);
        crate::combat::g_damage(
            g,
            imp,
            target,
            Some(ent),
            Some(ent),
            Some(forward),
            Some(tr.endpos),
            (damage as f32 * scale) as i32,
            0,
            mode,
        )?;
    }
    if hit {
        g.clients[ent].accuracy_hits += 1;
    }
    Ok(())
}
