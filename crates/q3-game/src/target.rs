//! Target entities (port of `code/game/g_target.c`).

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_target.c statics.
#[derive(Debug, Default)]
pub struct State {}

/// `SP_target_give`.
pub fn sp_target_give(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_remove_powerups`.
pub fn sp_target_remove_powerups(g: &mut Game, _imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g.ents[ent].use_ = Some(|g, imp, _, _, activator| {
        if let Some(i) = activator
            && g.ents[i].client.is_some()
        {
            imp.player_state_mut(i).powerups.fill(0);
        }
        Ok(())
    });
    Ok(())
}

/// `SP_target_delay`.
pub fn sp_target_delay(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_score`.
pub fn sp_target_score(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_print`.
pub fn sp_target_print(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_speaker`.
pub fn sp_target_speaker(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let (found, mut name) = crate::spawn::g_spawn_string(g, "noise", "");
    if !found {
        return Err(imp.error("target_speaker without a noise key"));
    }
    if name.starts_with('*') {
        g.ents[ent].spawnflags |= 8;
    }
    if !name.contains(".wav") {
        name.push_str(".wav");
    }
    let noise = crate::utils::g_sound_index(imp, &name)?;
    g.ents[ent].noise_index = noise;
    let flags = g.ents[ent].spawnflags;
    let e = imp.gentity_mut(ent);
    e.s.e_type = q3_bg::ET_SPEAKER;
    e.s.event_parm = noise;
    e.s.frame = (g.ents[ent].wait * 10.) as i32;
    e.s.client_num = (g.ents[ent].random * 10.) as i32;
    e.s.pos.tr_base = e.s.origin;
    if flags & 1 != 0 {
        e.s.loop_sound = noise;
    }
    if flags & 4 != 0 {
        e.r.sv_flags |= q3_shared::game::SVF_BROADCAST;
    }
    g.ents[ent].use_ = Some(|g, imp, n, _, activator| {
        let flags = g.ents[n].spawnflags;
        let noise = g.ents[n].noise_index;
        if flags & 3 != 0 {
            let s = &mut imp.gentity_mut(n).s;
            s.loop_sound = if s.loop_sound == 0 { noise } else { 0 };
        } else {
            let target = if flags & 8 != 0 { activator.unwrap_or(n) } else { n };
            let ev = if flags & 4 != 0 {
                q3_bg::EV_GLOBAL_SOUND
            } else {
                q3_bg::EV_GENERAL_SOUND
            };
            crate::utils::g_add_event(g, imp, target, ev, noise);
        }
        Ok(())
    });
    imp.link_entity(ent);
    Ok(())
}

/// `SP_target_laser`.
pub fn sp_target_laser(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_teleporter`.
pub fn sp_target_teleporter(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_relay`.
pub fn sp_target_relay(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_kill`.
pub fn sp_target_kill(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_position`.
pub fn sp_target_position(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `SP_target_location`.
pub fn sp_target_location(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let origin = imp.gentity(ent).s.origin;
    crate::utils::g_set_origin(imp, ent, origin);
    g.ents[ent].nextthink = g.level.time + 200;
    g.ents[ent].think = Some(link_locations);
    Ok(())
}

fn link_locations(g: &mut Game, imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    if g.level.location_linked {
        return Ok(());
    }
    g.level.location_linked = true;
    imp.set_configstring(q3_bg::CS_LOCATIONS, "unknown");
    let mut n = 1;
    for i in 0..g.level.num_entities {
        if g.ents[i].classname.eq_ignore_ascii_case("target_location") && n < q3_shared::MAX_LOCATIONS {
            g.ents[i].health = n as i32;
            imp.set_configstring(q3_bg::CS_LOCATIONS + n, g.ents[i].message.as_deref().unwrap_or(""));
            g.ents[i].next_train = g.level.location_head;
            g.level.location_head = Some(i);
            n += 1;
        }
    }
    Ok(())
}
