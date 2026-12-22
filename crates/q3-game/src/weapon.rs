//! Weapon firing: the server side effects of a weapon firing (port of
//! `code/game/g_weapon.c`).
//!
//! Retail baseq3 build: the MISSIONPACK nailgun, proximity launcher,
//! chaingun, kamikaze and invulnerability bounce code is not ported.

use q3_bg::*;
use q3_shared::ENTITYNUM_MAX_NORMAL;
use q3_shared::ENTITYNUM_NONE;
use q3_shared::math::{Vec3, angle_vectors_vm, dir_to_byte, perpendicular_vector, q_crandom};
use q3_shared::surfaceflags::{CONTENTS_SOLID, SURF_NOIMPACT};

use crate::game::Game;
use crate::local::*;
use crate::{GameImport, Q3Result};

/// g_weapon.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `s_quadFactor`.
    pub quad_factor: f32,
    /// `forward`, `right`, `up`: the aiming directions of the current shot.
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    /// `muzzle`.
    pub muzzle: Vec3,
}

/// `MACHINEGUN_SPREAD`.
const MACHINEGUN_SPREAD: f32 = 200.;
/// `MACHINEGUN_DAMAGE`.
const MACHINEGUN_DAMAGE: i32 = 7;
/// `MACHINEGUN_TEAM_DAMAGE`: wimpier MG in teamplay.
const MACHINEGUN_TEAM_DAMAGE: i32 = 5;
/// `DEFAULT_SHOTGUN_DAMAGE` (the spread and count are in q3-bg because
/// the client predicts the same spreads).
const DEFAULT_SHOTGUN_DAMAGE: i32 = 10;
/// `MAX_RAIL_HITS`.
const MAX_RAIL_HITS: usize = 4;

/// All the award sprite flags a new award clears.
const EF_AWARDS: i32 =
    EF_AWARD_IMPRESSIVE | EF_AWARD_EXCELLENT | EF_AWARD_GAUNTLET | EF_AWARD_ASSIST | EF_AWARD_DEFEND | EF_AWARD_CAP;

/// `G_BounceProjectile`: reflects a shot off an invulnerability sphere
/// (MISSIONPACK only): the new end point 8192 units along the reflection.
#[allow(dead_code)]
pub fn g_bounce_projectile(start: Vec3, impact: Vec3, dir: Vec3) -> Vec3 {
    let v = impact - start;
    let dot = v.dot(dir);
    let mut newv = v.ma(-2. * dot, dir);
    newv.normalize();
    impact.ma(8192., newv)
}

/// `Weapon_Gauntlet`: the gauntlet hits in `CheckGauntletAttack`.
pub fn weapon_gauntlet(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) {}

/// `CheckGauntletAttack`: true if the gauntlet hit something that takes
/// damage.
///
/// ioq3 fix: a client in noclip can't hit.
pub fn check_gauntlet_attack(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<bool> {
    let Some(client) = g.ents[ent].client else {
        return Ok(false);
    };
    if g.clients[client].noclip {
        return Ok(false);
    }

    // set aiming directions
    let ps = *imp.player_state(client);
    let (forward, right, up) = angle_vectors_vm(ps.viewangles);
    let w = &mut g.weapon;
    w.forward = forward;
    w.right = right;
    w.up = up;
    let muzzle = calc_muzzle_point(g, imp, ent, forward, right, up);
    g.weapon.muzzle = muzzle;

    let fv = q3_bg::profile::ferrovane();
    let reach = if fv { q3_bg::fv_items::FV_PUNCH_RANGE } else { 32. };
    let end = muzzle.ma(reach, forward);
    let ent_number = imp.gentity(ent).s.number;
    let tr = imp.trace(muzzle, Vec3::ZERO, Vec3::ZERO, end, ent_number, MASK_SHOT);
    if tr.surface_flags & SURF_NOIMPACT != 0 {
        return Ok(false);
    }

    let trace_ent = tr.entity_num as usize;

    // send blood impact
    if g.ents[trace_ent].takedamage && g.ents[trace_ent].client.is_some() {
        let tent = crate::utils::g_temp_entity(g, imp, tr.endpos, EV_MISSILE_HIT)?;
        let weapon = imp.gentity(ent).s.weapon;
        let trace_number = imp.gentity(trace_ent).s.number;
        let s = &mut imp.gentity_mut(tent).s;
        s.other_entity_num = trace_number;
        s.event_parm = dir_to_byte(tr.plane.normal);
        s.weapon = weapon;
    }

    if !g.ents[trace_ent].takedamage {
        return Ok(false);
    }

    if ps.powerups[PW_QUAD as usize] != 0 {
        crate::utils::g_add_event(g, imp, ent, EV_POWERUP_QUAD, 0);
        g.weapon.quad_factor = g.cv.g_quadfactor.value;
    } else {
        g.weapon.quad_factor = 1.;
    }

    let base = if fv { q3_bg::fv_items::FV_PUNCH_DAMAGE } else { 50 };
    let damage = (base as f32 * g.weapon.quad_factor) as i32;
    crate::combat::g_damage(
        g,
        imp,
        trace_ent,
        Some(ent),
        Some(ent),
        Some(forward),
        Some(tr.endpos),
        damage,
        0,
        MOD_GAUNTLET,
    )?;
    // Ferrovane's Rivet Punch also throws the target back and up
    if fv && let Some(c) = g.ents[trace_ent].client {
        let push = q3_bg::fv_items::FV_PUNCH_KNOCK;
        let ps = imp.player_state_mut(c);
        ps.velocity = ps.velocity.ma(push, forward);
        ps.velocity[2] += push * 0.4;
    }
    Ok(true)
}

/// `SnapVectorTowards`: round a vector to integers for more efficient
/// network transmission, but make sure that it rounds towards a given
/// point rather than blindly truncating. This prevents it from truncating
/// into a wall.
///
/// ioq3 fix: `floor` / `ceil` instead of an `int` cast, which rounded
/// negative coordinates the wrong way. `retail` keeps the cast
/// (`Game::retail_rules`).
pub fn snap_vector_towards(v: &mut Vec3, to: Vec3, retail: bool) {
    for i in 0..3 {
        v[i] = match (retail, to[i] <= v[i]) {
            (true, true) => v[i] as i32 as f32,
            (true, false) => (v[i] as i32 + 1) as f32,
            (false, true) => v[i].floor(),
            (false, false) => v[i].ceil(),
        };
    }
}

/// `Bullet_Fire`: one instant-hit bullet with a random spread.
///
/// ioq3: takes the means of death (`mod`) as a parameter (for the
/// MISSIONPACK chaingun); the C loop only repeats for the MISSIONPACK
/// invulnerability bounce, so a single trace is made here.
pub fn bullet_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize, spread: f32, damage: i32, mod_: i32) -> Q3Result<()> {
    let damage = (damage as f32 * g.weapon.quad_factor) as i32;

    let r = g.random() * std::f32::consts::PI * 2.0;
    let u = r.sin() * g.crandom() * spread * 16.;
    let r = r.cos() * g.crandom() * spread * 16.;
    let State { forward, right, up, muzzle, .. } = g.weapon;
    let end = muzzle.ma(8192. * 16., forward).ma(r, right).ma(u, up);

    let passent = imp.gentity(ent).s.number;
    let mut tr = imp.trace(muzzle, Vec3::ZERO, Vec3::ZERO, end, passent, MASK_SHOT);
    if tr.surface_flags & SURF_NOIMPACT != 0 {
        return Ok(());
    }

    let trace_ent = tr.entity_num as usize;

    // snap the endpos to integers, but nudged towards the line
    snap_vector_towards(&mut tr.endpos, muzzle, g.retail_rules);

    // send bullet impact
    let tent = if g.ents[trace_ent].takedamage && g.ents[trace_ent].client.is_some() {
        let tent = crate::utils::g_temp_entity(g, imp, tr.endpos, EV_BULLET_HIT_FLESH)?;
        imp.gentity_mut(tent).s.event_parm = imp.gentity(trace_ent).s.number;
        if log_accuracy_hit(g, imp, trace_ent, ent)
            && let Some(c) = g.ents[ent].client
        {
            g.clients[c].accuracy_hits += 1;
        }
        tent
    } else {
        let tent = crate::utils::g_temp_entity(g, imp, tr.endpos, EV_BULLET_HIT_WALL)?;
        imp.gentity_mut(tent).s.event_parm = dir_to_byte(tr.plane.normal);
        tent
    };
    imp.gentity_mut(tent).s.other_entity_num = passent;

    if g.ents[trace_ent].takedamage {
        crate::combat::g_damage(g, imp, trace_ent, Some(ent), Some(ent), Some(forward), Some(tr.endpos), damage, 0, mod_)?;
    }
    Ok(())
}

/// `BFG_Fire`.
pub fn bfg_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let m = crate::missile::fire_bfg(g, imp, ent, g.weapon.muzzle, g.weapon.forward)?;
    scale_missile_damage(g, m);
    Ok(())
}

/// `m->damage *= s_quadFactor; m->splashDamage *= s_quadFactor;` of the
/// projectile weapons.
pub(crate) fn scale_missile_damage(g: &mut Game, m: usize) {
    let q = g.weapon.quad_factor;
    let e = &mut g.ents[m];
    e.damage = (e.damage as f32 * q) as i32;
    e.splash_damage = (e.splash_damage as f32 * q) as i32;
}

/// `ShotgunPellet`: true if the pellet hit an enemy client (for accuracy).
///
/// ioq3 fix: the accuracy hit is decided before `G_Damage`, so the pellet
/// that kills still counts. The C loop only repeats for the MISSIONPACK
/// invulnerability bounce, so a single trace is made here.
pub fn shotgun_pellet(g: &mut Game, imp: &mut dyn GameImport, start: Vec3, end: Vec3, ent: usize) -> Q3Result<bool> {
    pellet_with_damage(g, imp, start, end, ent, DEFAULT_SHOTGUN_DAMAGE)
}

/// [`shotgun_pellet`] doing `base` damage (before the quad factor).
pub fn pellet_with_damage(g: &mut Game, imp: &mut dyn GameImport, start: Vec3, end: Vec3, ent: usize, base: i32) -> Q3Result<bool> {
    let passent = imp.gentity(ent).s.number;
    let tr = imp.trace(start, Vec3::ZERO, Vec3::ZERO, end, passent, MASK_SHOT);
    let trace_ent = tr.entity_num as usize;

    // send bullet impact
    if tr.surface_flags & SURF_NOIMPACT != 0 {
        return Ok(false);
    }

    if g.ents[trace_ent].takedamage {
        let damage = (base as f32 * g.weapon.quad_factor) as i32;
        let hit_client = log_accuracy_hit(g, imp, trace_ent, ent);
        let forward = g.weapon.forward;
        crate::combat::g_damage(
            g,
            imp,
            trace_ent,
            Some(ent),
            Some(ent),
            Some(forward),
            Some(tr.endpos),
            damage,
            0,
            MOD_SHOTGUN,
        )?;
        return Ok(hit_client);
    }
    Ok(false)
}

/// `ShotgunPattern`: this should match `CG_ShotgunPattern`.
pub fn shotgun_pattern(
    g: &mut Game,
    imp: &mut dyn GameImport,
    origin: Vec3,
    origin2: Vec3,
    seed: i32,
    ent: usize,
) -> Q3Result<()> {
    let mut seed = seed;
    let mut hit_client = false;

    // derive the right and up vectors from the forward vector, because
    // the client won't have any other information
    let (forward, _) = origin2.normalized();
    let right = perpendicular_vector(forward);
    let up = forward.cross(right);

    // generate the "random" spread pattern
    for _ in 0..DEFAULT_SHOTGUN_COUNT {
        let r = q_crandom(&mut seed) * DEFAULT_SHOTGUN_SPREAD as f32 * 16.;
        let u = q_crandom(&mut seed) * DEFAULT_SHOTGUN_SPREAD as f32 * 16.;
        let end = origin.ma(8192. * 16., forward).ma(r, right).ma(u, up);
        if shotgun_pellet(g, imp, origin, end, ent)? && !hit_client {
            hit_client = true;
            if let Some(c) = g.ents[ent].client {
                g.clients[c].accuracy_hits += 1;
            }
        }
    }
    Ok(())
}

/// `weapon_supershotgun_fire`.
pub fn weapon_supershotgun_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // send shotgun blast
    let tent = crate::utils::g_temp_entity(g, imp, g.weapon.muzzle, EV_SHOTGUN)?;
    let mut origin2 = g.weapon.forward * 4096.;
    snap_vector(&mut origin2);
    let seed = g.rand() & 255; // seed for spread pattern
    let number = imp.gentity(ent).s.number;
    let s = &mut imp.gentity_mut(tent).s;
    s.origin2 = origin2;
    s.event_parm = seed;
    s.other_entity_num = number;
    let base = s.pos.tr_base;
    shotgun_pattern(g, imp, base, origin2, seed, ent)
}

/// `weapon_grenadelauncher_fire`.
pub fn weapon_grenadelauncher_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // extra vertical velocity
    g.weapon.forward[2] += 0.2;
    g.weapon.forward.normalize();
    let m = crate::missile::fire_grenade(g, imp, ent, g.weapon.muzzle, g.weapon.forward)?;
    scale_missile_damage(g, m);
    Ok(())
}

/// `Weapon_RocketLauncher_Fire`.
pub fn weapon_rocket_launcher_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let m = crate::missile::fire_rocket(g, imp, ent, g.weapon.muzzle, g.weapon.forward)?;
    scale_missile_damage(g, m);
    Ok(())
}

/// `Weapon_Plasmagun_Fire`.
pub fn weapon_plasmagun_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let m = crate::missile::fire_plasma(g, imp, ent, g.weapon.muzzle, g.weapon.forward)?;
    scale_missile_damage(g, m);
    Ok(())
}

/// `weapon_railgun_fire`: goes through up to `MAX_RAIL_HITS` bodies; two
/// hits in a row give the "impressive" award.
pub fn weapon_railgun_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    rail_with_damage(g, imp, ent, 100)
}

/// [`weapon_railgun_fire`] doing `base` damage (before the quad factor).
pub fn rail_with_damage(g: &mut Game, imp: &mut dyn GameImport, ent: usize, base: i32) -> Q3Result<()> {
    let damage = (base as f32 * g.weapon.quad_factor) as i32;
    let State { forward, right, up, muzzle, .. } = g.weapon;
    let end = muzzle.ma(8192., forward);

    // trace only against the solids, so the railgun will go through people
    let mut unlinked_entities: Vec<usize> = Vec::with_capacity(MAX_RAIL_HITS);
    let mut hits = 0;
    let passent = imp.gentity(ent).s.number;
    let mut trace;
    loop {
        trace = imp.trace(muzzle, Vec3::ZERO, Vec3::ZERO, end, passent, MASK_SHOT);
        if trace.entity_num >= ENTITYNUM_MAX_NORMAL {
            break;
        }
        let trace_ent = trace.entity_num as usize;
        if g.ents[trace_ent].takedamage {
            if log_accuracy_hit(g, imp, trace_ent, ent) {
                hits += 1;
            }
            crate::combat::g_damage(
                g,
                imp,
                trace_ent,
                Some(ent),
                Some(ent),
                Some(forward),
                Some(trace.endpos),
                damage,
                0,
                MOD_RAILGUN,
            )?;
        }
        if trace.contents & CONTENTS_SOLID != 0 {
            break; // we hit something solid enough to stop the beam
        }
        // unlink this entity, so the next trace will go past it
        imp.unlink_entity(trace_ent);
        unlinked_entities.push(trace_ent);
        if unlinked_entities.len() >= MAX_RAIL_HITS {
            break;
        }
    }

    // link back in any entities we unlinked
    for &e in &unlinked_entities {
        imp.link_entity(e);
    }

    // the final trace endpos will be the terminal point of the rail trail

    // snap the endpos to integers to save net bandwidth, but nudged towards
    // the line
    snap_vector_towards(&mut trace.endpos, muzzle, g.retail_rules);

    // send railgun beam effect
    let tent = crate::utils::g_temp_entity(g, imp, trace.endpos, EV_RAILTRAIL)?;
    let client_num = imp.gentity(ent).s.client_num;
    let s = &mut imp.gentity_mut(tent).s;
    // set player number for custom colors on the railtrail
    s.client_num = client_num;
    // move origin a bit to come closer to the drawn gun muzzle
    s.origin2 = muzzle.ma(4., right).ma(-1., up);
    // no explosion at end if SURF_NOIMPACT, but still make the trail
    s.event_parm = if trace.surface_flags & SURF_NOIMPACT != 0 {
        255 // don't make the explosion at the end
    } else {
        dir_to_byte(trace.plane.normal)
    };

    // give the shooter a reward sound if they have made two railgun hits in
    // a row
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    if hits == 0 {
        // complete miss
        g.clients[c].accurate_count = 0;
    } else {
        // check for "impressive" reward sound
        g.clients[c].accurate_count += hits;
        if g.clients[c].accurate_count >= 2 {
            g.clients[c].accurate_count -= 2;
            let ps = imp.player_state_mut(c);
            ps.persistant[PERS_IMPRESSIVE_COUNT] += 1;
            // add the sprite over the player's head
            ps.e_flags &= !EF_AWARDS;
            ps.e_flags |= EF_AWARD_IMPRESSIVE;
            g.clients[c].reward_time = g.level.time + REWARD_SPRITE_TIME;
        }
        g.clients[c].accuracy_hits += 1;
    }
    Ok(())
}

/// `Weapon_GrapplingHook_Fire`.
pub fn weapon_grappling_hook_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    if !g.clients[c].fire_held && g.clients[c].hook.is_none() {
        crate::missile::fire_grapple(g, imp, ent, g.weapon.muzzle, g.weapon.forward)?;
    }
    g.clients[c].fire_held = true;
    Ok(())
}

/// `Weapon_HookFree` (also the hook's `ThinkFn`).
pub fn weapon_hook_free(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if let Some(parent) = g.ents[ent].parent
        && let Some(c) = g.ents[parent].client
    {
        g.clients[c].hook = None;
        imp.player_state_mut(c).pm_flags &= !PMF_GRAPPLE_PULL;
    }
    crate::utils::g_free_entity(g, imp, ent);
    Ok(())
}

/// `Weapon_HookThink` (a `ThinkFn`): follows the client the hook stuck in
/// and updates the owner's grapple point.
pub fn weapon_hook_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if let Some(enemy) = g.ents[ent].enemy {
        let oldorigin = imp.gentity(ent).r.current_origin;
        let er = imp.gentity(enemy).r;
        let mut v = er.current_origin + (er.mins + er.maxs) * 0.5;
        snap_vector_towards(&mut v, oldorigin, g.retail_rules); // save net bandwidth
        crate::utils::g_set_origin(imp, ent, v);
    }
    let origin = imp.gentity(ent).r.current_origin;
    if let Some(parent) = g.ents[ent].parent
        && let Some(c) = g.ents[parent].client
    {
        imp.player_state_mut(c).grapple_point = origin;
    }
    Ok(())
}

/// `Weapon_LightningFire`.
///
/// ioq3 fix: the accuracy hit is decided before `G_Damage`, so the bolt
/// that kills still counts. The C loop only repeats for the MISSIONPACK
/// invulnerability bounce, so a single trace is made here.
pub fn weapon_lightning_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    beam_fire(g, imp, ent, LIGHTNING_RANGE, 8)
}

/// [`weapon_lightning_fire`] with the beam's `range` and `base` damage
/// (before the quad factor).
pub fn beam_fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize, range: i32, base: i32) -> Q3Result<()> {
    let damage = (base as f32 * g.weapon.quad_factor) as i32;
    let State { forward, muzzle, .. } = g.weapon;

    let passent = imp.gentity(ent).s.number;
    let end = muzzle.ma(range as f32, forward);
    let tr = imp.trace(muzzle, Vec3::ZERO, Vec3::ZERO, end, passent, MASK_SHOT);

    if tr.entity_num == ENTITYNUM_NONE {
        return Ok(());
    }

    let trace_ent = tr.entity_num as usize;

    if g.ents[trace_ent].takedamage {
        if log_accuracy_hit(g, imp, trace_ent, ent)
            && let Some(c) = g.ents[ent].client
        {
            g.clients[c].accuracy_hits += 1;
        }
        crate::combat::g_damage(
            g,
            imp,
            trace_ent,
            Some(ent),
            Some(ent),
            Some(forward),
            Some(tr.endpos),
            damage,
            0,
            MOD_LIGHTNING,
        )?;
    }

    if g.ents[trace_ent].takedamage && g.ents[trace_ent].client.is_some() {
        let tent = crate::utils::g_temp_entity(g, imp, tr.endpos, EV_MISSILE_HIT)?;
        let trace_number = imp.gentity(trace_ent).s.number;
        let weapon = imp.gentity(ent).s.weapon;
        let s = &mut imp.gentity_mut(tent).s;
        s.other_entity_num = trace_number;
        s.event_parm = dir_to_byte(tr.plane.normal);
        s.weapon = weapon;
    } else if tr.surface_flags & SURF_NOIMPACT == 0 {
        let tent = crate::utils::g_temp_entity(g, imp, tr.endpos, EV_MISSILE_MISS)?;
        imp.gentity_mut(tent).s.event_parm = dir_to_byte(tr.plane.normal);
    }
    Ok(())
}

/// `LogAccuracyHit`: true if hitting `target` counts as an accurate shot
/// of `attacker` (a living enemy client).
pub fn log_accuracy_hit(g: &Game, imp: &dyn GameImport, target: usize, attacker: usize) -> bool {
    if !g.ents[target].takedamage {
        return false;
    }
    if target == attacker {
        return false;
    }
    let Some(tc) = g.ents[target].client else {
        return false;
    };
    if g.ents[attacker].client.is_none() {
        return false;
    }
    if imp.player_state(tc).stats[STAT_HEALTH] <= 0 {
        return false;
    }
    if crate::team::on_same_team(g, target, attacker) {
        return false;
    }
    true
}

/// `CalcMuzzlePoint`: set muzzle location relative to pivoting eye.
pub fn calc_muzzle_point(_g: &Game, imp: &dyn GameImport, ent: usize, forward: Vec3, _right: Vec3, _up: Vec3) -> Vec3 {
    let mut muzzle_point = imp.gentity(ent).s.pos.tr_base;
    muzzle_point[2] += imp.player_state(ent).viewheight as f32;
    muzzle_point = muzzle_point.ma(14., forward);
    // snap to integer coordinates for more efficient network bandwidth usage
    snap_vector(&mut muzzle_point);
    muzzle_point
}

/// `CalcMuzzlePointOrigin`: set muzzle location relative to pivoting eye
/// (`origin` is unused, as in C).
pub fn calc_muzzle_point_origin(
    _g: &Game,
    imp: &dyn GameImport,
    ent: usize,
    _origin: Vec3,
    forward: Vec3,
    _right: Vec3,
    _up: Vec3,
) -> Vec3 {
    let mut muzzle_point = imp.gentity(ent).s.pos.tr_base;
    muzzle_point[2] += imp.player_state(ent).viewheight as f32;
    muzzle_point = muzzle_point.ma(14., forward);
    // snap to integer coordinates for more efficient network bandwidth usage
    snap_vector(&mut muzzle_point);
    muzzle_point
}

/// `FireWeapon`.
pub fn fire_weapon(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(client) = g.ents[ent].client else {
        return Ok(());
    };
    let ps = *imp.player_state(client);
    g.weapon.quad_factor = if ps.powerups[PW_QUAD as usize] != 0 {
        g.cv.g_quadfactor.value
    } else {
        1.
    };

    // track shots taken for accuracy tracking. Grapple is not a weapon and
    // gauntet is just not tracked
    let weapon = imp.gentity(ent).s.weapon;
    if weapon != WP_GRAPPLING_HOOK && weapon != WP_GAUNTLET {
        g.clients[client].accuracy_shots += 1;
    }

    // set aiming directions
    let (forward, right, up) = angle_vectors_vm(ps.viewangles);
    g.weapon.forward = forward;
    g.weapon.right = right;
    g.weapon.up = up;
    let old_origin = g.clients[client].old_origin;
    g.weapon.muzzle = calc_muzzle_point_origin(g, imp, ent, old_origin, forward, right, up);

    // fire the specific weapon
    if q3_bg::profile::ferrovane() {
        return crate::fv_weapon::fire(g, imp, ent, weapon);
    }
    match weapon {
        WP_GAUNTLET => weapon_gauntlet(g, imp, ent),
        WP_LIGHTNING => weapon_lightning_fire(g, imp, ent)?,
        WP_SHOTGUN => weapon_supershotgun_fire(g, imp, ent)?,
        WP_MACHINEGUN => {
            if g.cv.g_gametype.integer != GT_TEAM {
                bullet_fire(g, imp, ent, MACHINEGUN_SPREAD, MACHINEGUN_DAMAGE, MOD_MACHINEGUN)?;
            } else {
                bullet_fire(g, imp, ent, MACHINEGUN_SPREAD, MACHINEGUN_TEAM_DAMAGE, MOD_MACHINEGUN)?;
            }
        }
        WP_GRENADE_LAUNCHER => weapon_grenadelauncher_fire(g, imp, ent)?,
        WP_ROCKET_LAUNCHER => weapon_rocket_launcher_fire(g, imp, ent)?,
        WP_PLASMAGUN => weapon_plasmagun_fire(g, imp, ent)?,
        WP_RAILGUN => weapon_railgun_fire(g, imp, ent)?,
        WP_BFG => bfg_fire(g, imp, ent)?,
        WP_GRAPPLING_HOOK => weapon_grappling_hook_fire(g, imp, ent)?,
        _ => {
            // FIXME G_Error( "Bad ent->s.weapon" );
        }
    }
    Ok(())
}
