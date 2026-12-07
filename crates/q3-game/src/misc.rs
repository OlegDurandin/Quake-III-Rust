//! Miscellaneous entities: lights, teleporters, models, portals, shooters
//! (port of `code/game/g_misc.c`).

use q3_shared::math::Vec3;

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_misc.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `SP_info_camp`.
pub fn sp_info_camp(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_info_null`.
pub fn sp_info_null(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_info_notnull`.
pub fn sp_info_notnull(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_light`.
pub fn sp_light(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `TeleportPlayer`.
pub fn teleport_player(
    g: &mut Game,
    imp: &mut dyn GameImport,
    player: usize,
    origin: Vec3,
    angles: Vec3,
) -> Q3Result<()> {
    let from = imp.player_state(player).origin;
    for (pos, event) in [
        (from, q3_bg::EV_PLAYER_TELEPORT_OUT),
        (origin, q3_bg::EV_PLAYER_TELEPORT_IN),
    ] {
        let n = crate::utils::g_temp_entity(g, imp, pos, event)?;
        imp.gentity_mut(n).s.client_num = player as i32;
    }
    imp.unlink_entity(player);
    let ps = imp.player_state_mut(player);
    ps.origin = origin + Vec3([0., 0., 1.]);
    ps.velocity = q3_shared::math::angle_vectors(angles).0 * 400.;
    ps.pm_time = 160;
    ps.pm_flags |= q3_bg::PMF_TIME_KNOCKBACK;
    ps.e_flags ^= q3_bg::EF_TELEPORT_BIT;
    crate::client::set_client_view_angle(g, imp, player, angles);
    crate::utils::g_kill_box(g, imp, player)?;
    let mut ps = *imp.player_state(player);
    q3_bg::bg_player_state_to_entity_state(&mut ps, &mut imp.gentity_mut(player).s, true);
    *imp.player_state_mut(player) = ps;
    imp.gentity_mut(player).r.current_origin = ps.origin;
    imp.link_entity(player);
    Ok(())
}

/// `SP_misc_teleporter_dest`.
pub fn sp_misc_teleporter_dest(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_misc_model`.
pub fn sp_misc_model(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_misc_portal_surface`.
pub fn sp_misc_portal_surface(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_misc_portal_camera`.
pub fn sp_misc_portal_camera(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_shooter_rocket`.
pub fn sp_shooter_rocket(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_shooter_plasma`.
pub fn sp_shooter_plasma(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_shooter_grenade`.
pub fn sp_shooter_grenade(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}
