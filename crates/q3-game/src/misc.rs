//! Miscellaneous entities: info points, lights, teleporters, models,
//! portals and shooters (port of `code/game/g_misc.c`).
//!
//! Retail baseq3 build: the MISSIONPACK portal holdable
//! (`DropPortalDestination`, `DropPortalSource` and helpers) is left out.

use q3_bg::*;
use q3_shared::game::SVF_PORTAL;
use q3_shared::math::{Vec3, angle_vectors_vm, dir_to_byte, perpendicular_vector};

use crate::game::Game;
use crate::main::g_printf;
use crate::spawn::g_spawn_float;
use crate::utils::{g_add_event, g_free_entity, g_kill_box, g_pick_target, g_set_movedir, g_set_origin, g_temp_entity};
use crate::{GameImport, Q3Result};

/// g_misc.c statics (none).
#[derive(Debug, Default)]
pub struct State {}

/// `SP_info_camp`: used as a positional target for calculations in the
/// utilities (spotlights, etc), but removed during gameplay.
pub fn sp_info_camp(_g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let origin = imp.gentity(self_).s.origin;
    g_set_origin(imp, self_, origin);
    Ok(())
}

/// `SP_info_null`: a positional target for the tools only; removed.
pub fn sp_info_null(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    g_free_entity(g, imp, self_);
    Ok(())
}

/// `SP_info_notnull`: a positional target for in-game calculation, like
/// jumppad targets (target_position does the same).
pub fn sp_info_notnull(_g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let origin = imp.gentity(self_).s.origin;
    g_set_origin(imp, self_, origin);
    Ok(())
}

/// `SP_light`: lights are only for the map compiler; removed.
pub fn sp_light(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    g_free_entity(g, imp, self_);
    Ok(())
}

/*
=================================================================================

TELEPORTERS

=================================================================================
*/

/// `TeleportPlayer`.
///
/// ioq3 fix: `angles[0] > 999999` means "keep the view angles and
/// velocity" (used by the spectator door trigger).
pub fn teleport_player(g: &mut Game, imp: &mut dyn GameImport, player: usize, origin: Vec3, angles: Vec3) -> Q3Result<()> {
    let Some(c) = g.ents[player].client else {
        return Ok(());
    };
    let no_angles = angles[0] > 999999.0;
    let spectator = g.clients[c].sess.session_team == TEAM_SPECTATOR;

    // use temp events at source and destination to prevent the effect from
    // getting dropped by a second player event
    if !spectator {
        let client_num = imp.gentity(player).s.client_num;
        let from = imp.player_state(c).origin;
        let tent = g_temp_entity(g, imp, from, EV_PLAYER_TELEPORT_OUT)?;
        imp.gentity_mut(tent).s.client_num = client_num;

        let tent = g_temp_entity(g, imp, origin, EV_PLAYER_TELEPORT_IN)?;
        imp.gentity_mut(tent).s.client_num = client_num;
    }

    // unlink to make sure it can't possibly interfere with G_KillBox
    imp.unlink_entity(player);

    {
        let ps = imp.player_state_mut(c);
        ps.origin = origin;
        ps.origin[2] += 1.0;
    }
    if !no_angles {
        // spit the player out
        let (forward, _, _) = angle_vectors_vm(angles);
        let ps = imp.player_state_mut(c);
        ps.velocity = forward * 400.0;
        ps.pm_time = 160; // hold time
        ps.pm_flags |= PMF_TIME_KNOCKBACK;

        // set angles
        crate::client::set_client_view_angle(g, imp, player, angles);
    }

    // toggle the teleport bit so the client knows to not lerp
    imp.player_state_mut(c).e_flags ^= EF_TELEPORT_BIT;

    // kill anything at the destination
    if !spectator {
        g_kill_box(g, imp, player)?;
    }

    // save results of pmove
    let mut ps = *imp.player_state(c);
    q3_bg::bg_player_state_to_entity_state(&mut ps, &mut imp.gentity_mut(player).s, true);
    *imp.player_state_mut(c) = ps;

    // use the precise origin for linking
    imp.gentity_mut(player).r.current_origin = ps.origin;

    if !spectator {
        imp.link_entity(player);
    }
    Ok(())
}

/// `SP_misc_teleporter_dest`: point teleporters at these. Nothing to do;
/// the angles set the exit direction.
pub fn sp_misc_teleporter_dest(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

//===========================================================

/// `SP_misc_model`: models are baked into the map by the compiler; the
/// entity is removed (the C file keeps the in-game version under `#if 0`).
pub fn sp_misc_model(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g_free_entity(g, imp, ent);
    Ok(())
}

//===========================================================

/// `locateCamera` (a `ThinkFn`).
pub fn locate_camera(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let target = g.ents[ent].target.clone();
    let Some(owner) = g_pick_target(g, imp, target.as_deref()) else {
        g_printf(imp, "Couldn't find target for misc_partal_surface\n");
        g_free_entity(g, imp, ent);
        return Ok(());
    };
    let os = imp.gentity(owner).s;
    let owner_flags = g.ents[owner].spawnflags;
    {
        let e = imp.gentity_mut(ent);
        e.r.owner_num = os.number;

        // frame holds the rotate speed
        if owner_flags & 1 != 0 {
            e.s.frame = 25;
        } else if owner_flags & 2 != 0 {
            e.s.frame = 75;
        }

        // swing camera ?
        if owner_flags & 4 != 0 {
            // set to 0 for no rotation at all
            e.s.powerups = 0;
        } else {
            e.s.powerups = 1;
        }

        // clientNum holds the rotate offset
        e.s.client_num = os.client_num;

        e.s.origin2 = os.origin;
    }

    // see if the portal_camera has a target
    let owner_target = g.ents[owner].target.clone();
    let target = g_pick_target(g, imp, owner_target.as_deref());
    let dir = if let Some(target) = target {
        let mut dir = imp.gentity(target).s.origin - os.origin;
        dir.normalize();
        dir
    } else {
        let mut angles = imp.gentity(owner).s.angles;
        let mut dir = Vec3::ZERO;
        g_set_movedir(&mut angles, &mut dir);
        imp.gentity_mut(owner).s.angles = angles;
        dir
    };

    imp.gentity_mut(ent).s.event_parm = dir_to_byte(dir);
    Ok(())
}

/// `SP_misc_portal_surface`: the portal surface nearest this entity will
/// show a view from the targeted misc_portal_camera, or a mirror view if
/// untargeted.
pub fn sp_misc_portal_surface(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    {
        let e = imp.gentity_mut(ent);
        e.r.mins = Vec3::ZERO;
        e.r.maxs = Vec3::ZERO;
    }
    imp.link_entity(ent);

    let e = imp.gentity_mut(ent);
    e.r.sv_flags = SVF_PORTAL;
    e.s.e_type = ET_PORTAL;

    if g.ents[ent].target.is_none() {
        e.s.origin2 = e.s.origin;
    } else {
        g.ents[ent].think = Some(locate_camera);
        g.ents[ent].nextthink = g.level.time + 100;
    }
    Ok(())
}

/// `SP_misc_portal_camera`: the target for a misc_portal_surface ("roll"
/// orients the camera; slowrotate 1, fastrotate 2, noswing 4).
pub fn sp_misc_portal_camera(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    {
        let e = imp.gentity_mut(ent);
        e.r.mins = Vec3::ZERO;
        e.r.maxs = Vec3::ZERO;
    }
    imp.link_entity(ent);

    let roll = g_spawn_float(g, "roll", "0").1;

    imp.gentity_mut(ent).s.client_num = (roll / 360.0 * 256.0) as i32;
    Ok(())
}

/*
======================================================================

  SHOOTERS

======================================================================
*/

/// `Use_Shooter` (a `UseFn`).
pub fn use_shooter(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    _activator: Option<usize>,
) -> Q3Result<()> {
    let s = imp.gentity(ent).s;

    // see if we have a target
    let mut dir = if let Some(enemy) = g.ents[ent].enemy {
        let mut dir = imp.gentity(enemy).r.current_origin - s.origin;
        dir.normalize();
        dir
    } else {
        g.ents[ent].movedir
    };

    // randomize a bit
    let up = perpendicular_vector(dir);
    let right = up.cross(dir);

    let deg = g.crandom() * g.ents[ent].random;
    dir = dir.ma(deg, up);

    let deg = g.crandom() * g.ents[ent].random;
    dir = dir.ma(deg, right);

    dir.normalize();

    match s.weapon {
        WP_GRENADE_LAUNCHER => {
            crate::missile::fire_grenade(g, imp, ent, s.origin, dir)?;
        }
        WP_ROCKET_LAUNCHER => {
            crate::missile::fire_rocket(g, imp, ent, s.origin, dir)?;
        }
        WP_PLASMAGUN => {
            crate::missile::fire_plasma(g, imp, ent, s.origin, dir)?;
        }
        _ => {}
    }

    g_add_event(g, imp, ent, EV_FIRE_WEAPON, 0);
    Ok(())
}

/// `InitShooter_Finish` (a `ThinkFn`).
fn init_shooter_finish(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let target = g.ents[ent].target.clone();
    g.ents[ent].enemy = g_pick_target(g, imp, target.as_deref());
    g.ents[ent].think = None;
    g.ents[ent].nextthink = 0;
    Ok(())
}

/// `InitShooter`.
pub fn init_shooter(g: &mut Game, imp: &mut dyn GameImport, ent: usize, weapon: i32) -> Q3Result<()> {
    g.ents[ent].use_ = Some(use_shooter);
    imp.gentity_mut(ent).s.weapon = weapon;

    let item = bg_find_item_for_weapon(weapon).ok();
    crate::items::register_item(g, imp, item)?;

    {
        let e = imp.gentity_mut(ent);
        g_set_movedir(&mut e.s.angles, &mut g.ents[ent].movedir);
    }

    if g.ents[ent].random == 0.0 {
        g.ents[ent].random = 1.0;
    }
    g.ents[ent].random = (std::f32::consts::PI * g.ents[ent].random / 180.0).sin();
    // target might be a moving object, so we can't set movedir for it
    if g.ents[ent].target.is_some() {
        g.ents[ent].think = Some(init_shooter_finish);
        g.ents[ent].nextthink = g.level.time + 500;
    }
    imp.link_entity(ent);
    Ok(())
}

/// `SP_shooter_rocket`: fires at its target or along its angles when
/// used; "random" is the deviance in degrees (default 1).
pub fn sp_shooter_rocket(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    init_shooter(g, imp, ent, WP_ROCKET_LAUNCHER)
}

/// `SP_shooter_plasma`: as shooter_rocket.
pub fn sp_shooter_plasma(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    init_shooter(g, imp, ent, WP_PLASMAGUN)
}

/// `SP_shooter_grenade`: as shooter_rocket.
pub fn sp_shooter_grenade(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    init_shooter(g, imp, ent, WP_GRENADE_LAUNCHER)
}
