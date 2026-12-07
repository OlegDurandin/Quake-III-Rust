//! Damage, death and scoring (port of `code/game/g_combat.c`).

use crate::local::*;
use q3_bg::*;
use q3_shared::math::Vec3;

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_combat.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `ScorePlum`.
pub fn score_plum(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize, _origin: Vec3, _score: i32) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `AddScore`: adds score to both the client and his team.
pub fn add_score(g: &mut Game, imp: &mut dyn GameImport, ent: usize, _origin: Vec3, score: i32) -> Q3Result<()> {
    if g.ents[ent].client.is_some() && g.level.warmup_time == 0 {
        imp.player_state_mut(ent).persistant[PERS_SCORE] += score;
        let team = g.clients[ent].sess.session_team;
        if g.cv.g_gametype.integer == GT_TEAM && matches!(team, TEAM_RED | TEAM_BLUE) {
            g.level.team_scores[team as usize] += score;
        }
        crate::main::calculate_ranks(g, imp)?;
    }
    Ok(())
}

/// `TossClientItems`: toss the weapon and powerups for the killed player.
pub fn toss_client_items(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let ps = *imp.player_state(self_);
    let weapon = ps.weapon;
    if weapon > WP_MACHINEGUN && weapon < WP_NUM_WEAPONS && ps.ammo[weapon as usize] != 0 {
        crate::items::drop_item(g, imp, self_, bg_find_item_for_weapon(weapon)?, 0.)?;
    }
    let mut angle = 45.;
    for i in 1..PW_NUM_POWERUPS {
        let end = ps.powerups[i as usize];
        if end > g.level.time
            && let Some(item) = bg_find_item_for_powerup(i)
        {
            let drop = crate::items::drop_item(g, imp, self_, item, angle)?;
            g.ents[drop].count = ((end - g.level.time) / 1000).max(1);
            angle += 45.;
        }
    }
    Ok(())
}

/// `body_die` (a `DieFn`).
pub fn body_die(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _inflictor: usize,
    attacker: usize,
    _damage: i32,
    _mod_: i32,
) -> Q3Result<()> {
    if g.ents[self_].health <= GIB_HEALTH {
        crate::utils::g_add_event(g, imp, self_, EV_GIB_PLAYER, attacker as i32);
        g.ents[self_].takedamage = false;
        let e = imp.gentity_mut(self_);
        e.s.e_type = ET_INVISIBLE;
        e.r.contents = 0;
        imp.link_entity(self_);
    }
    Ok(())
}

/// `player_die` (a `DieFn`).
pub fn player_die(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _inflictor: usize,
    attacker: usize,
    _damage: i32,
    mod_: i32,
) -> Q3Result<()> {
    if imp.player_state(self_).pm_type == PM_DEAD || g.level.intermissiontime != 0 {
        return Ok(());
    }
    let position = imp.player_state(self_).origin;
    crate::team::team_frag_bonuses(g, imp, self_, attacker)?;
    let nodrop = imp.point_contents(position, self_ as i32) & q3_shared::surfaceflags::CONTENTS_NODROP != 0;
    if nodrop || mod_ == MOD_SUICIDE {
        crate::team::return_carried_flags(g, imp, self_)?;
    }
    if !nodrop {
        toss_client_items(g, imp, self_)?;
    }
    let ps = imp.player_state_mut(self_);
    ps.pm_type = PM_DEAD;
    ps.persistant[PERS_KILLED] += 1;
    ps.weapon = WP_NONE;
    ps.legs_anim = (ps.legs_anim ^ ANIM_TOGGLEBIT) & ANIM_TOGGLEBIT | BOTH_DEATH1;
    ps.torso_anim = (ps.torso_anim ^ ANIM_TOGGLEBIT) & ANIM_TOGGLEBIT | BOTH_DEATH1;
    ps.powerups.fill(0);
    let origin = ps.origin;
    g.clients[self_].respawn_time = g.level.time + 1700;
    imp.gentity_mut(self_).r.contents = q3_shared::surfaceflags::CONTENTS_CORPSE;
    let obituary = crate::utils::g_temp_entity(g, imp, origin, EV_OBITUARY)?;
    let e = imp.gentity_mut(obituary);
    e.s.other_entity_num = self_ as i32;
    e.s.other_entity_num2 = attacker as i32;
    e.s.event_parm = mod_;
    e.r.sv_flags |= q3_shared::game::SVF_BROADCAST;
    crate::utils::g_add_event(g, imp, self_, EV_DEATH1, 0);
    if attacker != self_ && g.ents[attacker].client.is_some() {
        let score = if crate::team::on_same_team(g, self_, attacker) {
            -1
        } else {
            1
        };
        add_score(g, imp, attacker, origin, score)?;
    } else {
        add_score(g, imp, self_, origin, -1)?;
    }
    imp.link_entity(self_);
    Ok(())
}

/// `CheckArmor`.
pub fn check_armor(g: &mut Game, imp: &mut dyn GameImport, ent: usize, damage: i32, dflags: i32) -> i32 {
    if dflags & DAMAGE_NO_ARMOR != 0 || g.ents[ent].client.is_none() {
        return 0;
    }
    let armor = &mut imp.player_state_mut(ent).stats[STAT_ARMOR];
    let saved = ((damage as f32 * ARMOR_PROTECTION).ceil() as i32).min(*armor);
    *armor -= saved;
    saved
}

/// `G_Damage`.
///
/// `inflictor` and `attacker` may be `None` (C NULL: the world); `dir`
/// `None` means no knockback direction, `point` `None` no impact point.
#[allow(clippy::too_many_arguments)]
pub fn g_damage(
    g: &mut Game,
    imp: &mut dyn GameImport,
    targ: usize,
    inflictor: Option<usize>,
    attacker: Option<usize>,
    dir: Option<Vec3>,
    _point: Option<Vec3>,
    damage: i32,
    dflags: i32,
    mod_: i32,
) -> Q3Result<()> {
    if !g.ents[targ].takedamage || g.level.intermission_queued != 0 {
        return Ok(());
    }
    if imp.gentity(targ).s.e_type == ET_MOVER {
        if g.ents[targ].mover_state == crate::local::MoverState::Pos1
            && let Some(use_) = g.ents[targ].use_
        {
            use_(g, imp, targ, inflictor, attacker)?;
        }
        return Ok(());
    }
    if dflags & DAMAGE_NO_PROTECTION == 0 && g.ents[targ].flags & FL_GODMODE != 0 {
        return Ok(());
    }
    if let Some(dir) = dir
        && g.ents[targ].client.is_some()
        && dflags & DAMAGE_NO_KNOCKBACK == 0
    {
        let knockback = damage.clamp(0, 200);
        let ps = imp.player_state_mut(targ);
        ps.velocity += dir.normalized().0 * (g.cv.g_knockback.value * knockback as f32 / 200.);
        if ps.pm_time == 0 && knockback > 0 {
            ps.pm_time = (knockback * 2).clamp(50, 200);
            ps.pm_flags |= PMF_TIME_KNOCKBACK;
        }
    }
    if dflags & DAMAGE_NO_PROTECTION == 0
        && g.cv.g_friendly_fire.integer == 0
        && attacker.is_some_and(|a| a != targ && crate::team::on_same_team(g, a, targ))
    {
        return Ok(());
    }
    let take = (if attacker == Some(targ) { damage / 2 } else { damage }).max(1);
    crate::team::team_check_hurt_carrier(g, imp, targ, attacker);
    let take = take - check_armor(g, imp, targ, take, dflags);
    if take == 0 {
        return Ok(());
    }
    g.ents[targ].health = (g.ents[targ].health - take).max(-999);
    if g.ents[targ].client.is_some() {
        let ps = imp.player_state_mut(targ);
        ps.stats[STAT_HEALTH] = g.ents[targ].health;
        ps.persistant[PERS_ATTACKER] = attacker.unwrap_or(q3_shared::ENTITYNUM_WORLD as usize) as i32;
    }
    if g.ents[targ].health <= 0
        && let Some(die) = g.ents[targ].die
    {
        let world = q3_shared::ENTITYNUM_WORLD as usize;
        die(
            g,
            imp,
            targ,
            inflictor.unwrap_or(world),
            attacker.unwrap_or(world),
            take,
            mod_,
        )?;
    }
    Ok(())
}

/// `CanDamage`: true if the inflictor can directly damage the target.
pub fn can_damage(_g: &mut Game, imp: &mut dyn GameImport, targ: usize, origin: Vec3) -> bool {
    let r = imp.gentity(targ).r;
    let mid = (r.absmin + r.absmax) * 0.5;
    for offset in [
        Vec3::ZERO,
        Vec3([15., 15., 0.]),
        Vec3([15., -15., 0.]),
        Vec3([-15., 15., 0.]),
        Vec3([-15., -15., 0.]),
    ] {
        let tr = imp.trace(
            origin,
            Vec3::ZERO,
            Vec3::ZERO,
            mid + offset,
            q3_shared::ENTITYNUM_NONE,
            MASK_SOLID,
        );
        if tr.fraction == 1. || tr.entity_num == targ as i32 {
            return true;
        }
    }
    false
}

/// `G_RadiusDamage`.
#[allow(clippy::too_many_arguments)]
pub fn g_radius_damage(
    g: &mut Game,
    imp: &mut dyn GameImport,
    origin: Vec3,
    attacker: Option<usize>,
    damage: f32,
    radius: f32,
    ignore: Option<usize>,
    mod_: i32,
) -> Q3Result<bool> {
    let radius = radius.max(1.);
    let range = Vec3([radius; 3]);
    let mut hit = false;
    for i in imp.entities_in_box(origin - range, origin + range, q3_shared::MAX_GENTITIES) {
        if Some(i) == ignore || !g.ents[i].takedamage {
            continue;
        }
        let r = imp.gentity(i).r;
        let mut delta = Vec3::ZERO;
        for axis in 0..3 {
            delta[axis] = origin[axis] - origin[axis].clamp(r.absmin[axis], r.absmax[axis]);
        }
        let dist = delta.length();
        if dist >= radius || !can_damage(g, imp, i, origin) {
            continue;
        }
        let dir = r.current_origin - origin + Vec3([0., 0., 24.]);
        hit |= g.ents[i].client.is_some() && Some(i) != attacker;
        g_damage(
            g,
            imp,
            i,
            None,
            attacker,
            Some(dir),
            Some(origin),
            (damage * (1. - dist / radius)) as i32,
            DAMAGE_RADIUS,
            mod_,
        )?;
    }
    Ok(hit)
}
