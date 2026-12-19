//! Ferrovane's weapons (GAME.md, stage 5): how each fires when the
//! Ferrovane profile runs. They share the engine's weapon code paths
//! (hitscan, pellets, projectile, beam, melee) with their own tuning and a
//! few behaviours of their own: the Scatter Coil's flat fan, the Slag
//! Lobber's sticking glob, the Arc Welder's short beam and the Rivet
//! Punch's knock-back (in `check_gauntlet_attack`).

use q3_bg::fv_items::*;
use q3_bg::*;

use crate::game::Game;
use crate::weapon::{beam_fire, bullet_fire, pellet_with_damage, rail_with_damage, scale_missile_damage};
use crate::{GameImport, Q3Result};

/// `FireWeapon`'s dispatch for the Ferrovane weapons.
pub fn fire(g: &mut Game, imp: &mut dyn GameImport, ent: usize, weapon: i32) -> Q3Result<()> {
    match weapon {
        // the Rivet Punch hits in check_gauntlet_attack
        WP_GAUNTLET => Ok(()),
        WP_MACHINEGUN => bullet_fire(g, imp, ent, FV_CARBINE_SPREAD, FV_CARBINE_DAMAGE, MOD_MACHINEGUN),
        WP_SHOTGUN => scatter_coil(g, imp, ent),
        WP_GRENADE_LAUNCHER => slag_lobber(g, imp, ent),
        WP_LIGHTNING => beam_fire(g, imp, ent, FV_ARC_RANGE, FV_ARC_DAMAGE),
        WP_RAILGUN => rail_with_damage(g, imp, ent, FV_LANCE_DAMAGE),
        _ => Ok(()),
    }
}

/// The Scatter Coil: the blast event the cgame draws (as the shotgun's),
/// then a flat fan of pellets ([`fv_scatter_ends`], the cgame's too).
fn scatter_coil(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let tent = crate::utils::g_temp_entity(g, imp, g.weapon.muzzle, EV_SHOTGUN)?;
    let mut origin2 = g.weapon.forward * 4096.;
    snap_vector(&mut origin2);
    let seed = g.rand() & 255;
    let number = imp.gentity(ent).s.number;
    let s = &mut imp.gentity_mut(tent).s;
    s.origin2 = origin2;
    s.event_parm = seed;
    s.other_entity_num = number;
    let origin = s.pos.tr_base;
    let mut hit_client = false;
    for end in fv_scatter_ends(origin, origin2, seed) {
        if pellet_with_damage(g, imp, origin, end, ent, FV_SCATTER_DAMAGE)? && !hit_client {
            hit_client = true;
            if let Some(c) = g.ents[ent].client {
                g.clients[c].accuracy_hits += 1;
            }
        }
    }
    Ok(())
}

/// The Slag Lobber: a glob lobbed a little upwards.
fn slag_lobber(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.weapon.forward[2] += 0.15;
    g.weapon.forward.normalize();
    let m = crate::missile::fire_slag(g, imp, ent, g.weapon.muzzle, g.weapon.forward)?;
    scale_missile_damage(g, m);
    Ok(())
}
