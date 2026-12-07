//! Items: pickup, respawn, dropping (port of `code/game/g_items.c`).

use q3_bg::*;
use q3_shared::game::SVF_NOCLIENT;
use q3_shared::surfaceflags::CONTENTS_TRIGGER;

use q3_shared::math::Vec3;
use q3_shared::state::Trace;

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_items.c statics.
#[derive(Debug)]
pub struct State {
    /// `itemRegistered[MAX_ITEMS]`.
    pub item_registered: [bool; MAX_ITEMS],
}

impl Default for State {
    fn default() -> Self {
        State {
            item_registered: [false; MAX_ITEMS],
        }
    }
}

/// `Add_Ammo`.
pub fn add_ammo(_g: &mut Game, imp: &mut dyn GameImport, ent: usize, weapon: i32, count: i32) {
    let ammo = &mut imp.player_state_mut(ent).ammo[weapon as usize];
    *ammo = (*ammo + count).min(200);
}

/// `Pickup_Team` lives in `team.rs`.
///
/// `RespawnItem`.
pub fn respawn_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let e = imp.gentity_mut(ent);
    e.r.contents = CONTENTS_TRIGGER;
    e.r.sv_flags &= !SVF_NOCLIENT;
    e.s.e_flags &= !EF_NODRAW;
    imp.link_entity(ent);
    crate::utils::g_add_event(g, imp, ent, EV_ITEM_RESPAWN, 0);
    Ok(())
}

/// `Touch_Item` (a `TouchFn`).
pub fn touch_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, _trace: &Trace) -> Q3Result<()> {
    let Some(item) = g.ents[ent].item else {
        return Ok(());
    };
    if g.ents[other].client.is_none()
        || g.ents[other].health <= 0
        || !bg_can_item_be_grabbed(g.cv.g_gametype.integer, &imp.gentity(ent).s, imp.player_state(other))?
    {
        return Ok(());
    }
    let quantity = if g.ents[ent].count != 0 {
        g.ents[ent].count
    } else {
        item.quantity
    };
    let ps = imp.player_state_mut(other);
    let respawn = match item.gi_type {
        IT_HEALTH => {
            let max = ps.stats[STAT_MAX_HEALTH]
                * if item.quantity == 5 || item.quantity == 100 {
                    2
                } else {
                    1
                };
            g.ents[other].health = (g.ents[other].health + quantity).min(max);
            ps.stats[STAT_HEALTH] = g.ents[other].health;
            35
        }
        IT_ARMOR => {
            ps.stats[STAT_ARMOR] = (ps.stats[STAT_ARMOR] + quantity).min(ps.stats[STAT_MAX_HEALTH] * 2);
            25
        }
        IT_AMMO => {
            add_ammo(g, imp, other, item.gi_tag, quantity);
            40
        }
        IT_WEAPON => {
            ps.stats[STAT_WEAPONS] |= 1 << item.gi_tag;
            let ammo = ps.ammo[item.gi_tag as usize];
            let grant = if quantity < 0 {
                0
            } else if g.ents[ent].flags & crate::local::FL_DROPPED_ITEM != 0 {
                quantity
            } else {
                (quantity - ammo).max(1)
            };
            add_ammo(g, imp, other, item.gi_tag, grant);
            g.cv.g_weapon_respawn.integer
        }
        IT_POWERUP => {
            let end = &mut ps.powerups[item.gi_tag as usize];
            if *end == 0 {
                *end = g.level.time / 1000 * 1000;
            }
            *end += quantity * 1000;
            120
        }
        IT_HOLDABLE => {
            ps.stats[STAT_HOLDABLE_ITEM] = items::item_index(item) as i32;
            60
        }
        IT_TEAM => {
            let time = crate::team::pickup_team(g, imp, ent, other)?;
            if time == 0 {
                return Ok(());
            }
            time
        }
        _ => return Ok(()),
    };
    let index = items::item_index(item) as i32;
    if matches!(item.gi_type, IT_POWERUP | IT_TEAM) {
        let pos = imp.gentity(ent).s.pos.tr_base;
        let ev = crate::utils::g_temp_entity(g, imp, pos, EV_GLOBAL_ITEM_PICKUP)?;
        imp.gentity_mut(ev).s.event_parm = index;
        imp.gentity_mut(ev).r.sv_flags |= q3_shared::game::SVF_BROADCAST;
    }
    if g.clients[other].pers.predict_item_pickup && item.gi_type != IT_POWERUP {
        crate::utils::g_add_predictable_event(g, imp, other, EV_ITEM_PICKUP, index);
    } else {
        crate::utils::g_add_event(g, imp, other, EV_ITEM_PICKUP, index);
    }
    crate::utils::g_use_targets(g, imp, Some(ent), Some(other))?;
    let e = imp.gentity_mut(ent);
    e.r.contents = 0;
    e.s.e_flags |= EF_NODRAW;
    e.r.sv_flags |= SVF_NOCLIENT;
    imp.link_entity(ent);
    if g.ents[ent].flags & crate::local::FL_DROPPED_ITEM != 0 {
        g.ents[ent].free_after_event = true;
        g.ents[ent].event_time = g.level.time;
        return Ok(());
    }
    let wait = g.ents[ent].wait;
    let delay = if wait != 0. { wait } else { respawn as f32 };
    if delay > 0. {
        g.ents[ent].nextthink = g.level.time + (delay * 1000.) as i32;
        g.ents[ent].think = Some(respawn_item);
    }
    Ok(())
}

/// `LaunchItem`: spawns an item and tosses it forward.
pub fn launch_item(
    g: &mut Game,
    imp: &mut dyn GameImport,
    item: &'static GItem,
    origin: Vec3,
    velocity: Vec3,
) -> Q3Result<usize> {
    let ent = crate::utils::g_spawn(g, imp)?;
    let drop = &mut g.ents[ent];
    drop.classname = item.classname.unwrap_or("").into();
    drop.item = Some(item);
    drop.touch = Some(touch_item);
    drop.nextthink = g.level.time + 30000;
    drop.think = Some(|g, imp, i| {
        crate::utils::g_free_entity(g, imp, i);
        Ok(())
    });
    drop.flags = crate::local::FL_DROPPED_ITEM;
    crate::utils::g_set_origin(imp, ent, origin);
    let e = imp.gentity_mut(ent);
    e.s.e_type = ET_ITEM;
    e.s.modelindex = items::item_index(item) as i32;
    e.s.modelindex2 = 1;
    e.s.e_flags |= EF_BOUNCE_HALF;
    e.r.mins = Vec3([-15.; 3]);
    e.r.maxs = Vec3([15.; 3]);
    e.r.contents = CONTENTS_TRIGGER;
    e.s.pos.tr_type = q3_shared::state::tr_type::GRAVITY;
    e.s.pos.tr_time = g.level.time;
    e.s.pos.tr_delta = velocity;
    imp.link_entity(ent);
    crate::team::team_check_dropped_item(g, imp, ent);
    Ok(ent)
}

/// `Drop_Item`: spawns an item and tosses it forward.
pub fn drop_item(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    item: &'static GItem,
    angle: f32,
) -> Q3Result<usize> {
    let mut angles = imp.gentity(ent).s.apos.tr_base;
    angles[0] = 0.;
    angles[1] += angle;
    let mut velocity = q3_shared::math::angle_vectors(angles).0 * 150.;
    velocity[2] += 200. + g.crandom() * 50.;
    let origin = imp.gentity(ent).s.pos.tr_base;
    launch_item(g, imp, item, origin, velocity)
}

/// `Use_Item` (a `UseFn`): respawn the item.
pub fn use_item(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    _activator: Option<usize>,
) -> Q3Result<()> {
    respawn_item(g, imp, ent)
}

/// `FinishSpawningItem` (a `ThinkFn`): traces down to find where an item
/// should rest, instead of letting them free fall from their spawn points.
pub fn finish_spawning_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let item = g.ents[ent].item.unwrap();
    let e = imp.gentity_mut(ent);
    e.s.e_type = ET_ITEM;
    e.s.modelindex = items::item_index(item) as i32;
    e.r.mins = Vec3([-15.; 3]);
    e.r.maxs = Vec3([15.; 3]);
    let mut origin = e.s.origin;
    if g.ents[ent].spawnflags & 1 == 0 {
        let tr = imp.trace(
            origin,
            Vec3([-15.; 3]),
            Vec3([15.; 3]),
            origin + Vec3([0., 0., -4096.]),
            ent as i32,
            MASK_SOLID,
        );
        if tr.startsolid {
            crate::utils::g_free_entity(g, imp, ent);
            return Ok(());
        }
        origin = tr.endpos;
        imp.gentity_mut(ent).s.ground_entity_num = tr.entity_num;
    }
    crate::utils::g_set_origin(imp, ent, origin);
    g.ents[ent].touch = Some(touch_item);
    g.ents[ent].use_ = Some(use_item);
    if item.gi_type == IT_POWERUP {
        g.ents[ent].nextthink = g.level.time + ((45. + g.crandom() * 15.) * 1000.) as i32;
        g.ents[ent].think = Some(respawn_item);
    } else if g.ents[ent].targetname.is_none() {
        imp.gentity_mut(ent).r.contents = CONTENTS_TRIGGER;
        imp.link_entity(ent);
    }
    Ok(())
}

/// `G_CheckTeamItems`.
pub fn g_check_team_items(_g: &mut Game, _imp: &mut dyn GameImport) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `ClearRegisteredItems`.
pub fn clear_registered_items(g: &mut Game, _imp: &mut dyn GameImport) -> Q3Result<()> {
    g.items.item_registered.fill(false);
    for weapon in [WP_MACHINEGUN, WP_GAUNTLET] {
        register_item(g, bg_find_item_for_weapon(weapon)?);
    }
    Ok(())
}

/// `RegisterItem`: the item will be added to the precache list.
pub fn register_item(g: &mut Game, item: &'static GItem) {
    g.items.item_registered[q3_bg::items::item_index(item)] = true;
}

/// `SaveRegisteredItems`: write the needed items to a config string so the
/// client will know which ones to precache.
pub fn save_registered_items(g: &mut Game, imp: &mut dyn GameImport) {
    let list: String = g.items.item_registered[..BG_NUM_ITEMS]
        .iter()
        .map(|&used| if used { '1' } else { '0' })
        .collect();
    imp.set_configstring(CS_ITEMS, &list);
}

/// `G_ItemDisabled`.
pub fn g_item_disabled(imp: &mut dyn GameImport, item: &'static GItem) -> bool {
    imp.cvar_variable_integer_value(&format!("disable_{}", item.classname.unwrap_or(""))) != 0
}

/// `G_SpawnItem`: sets the clipping size and plants the object on the
/// floor. Items can't be immediately dropped to floor, because they might
/// be on an entity that hasn't spawned yet.
pub fn g_spawn_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize, item: &'static GItem) -> Q3Result<()> {
    register_item(g, item);
    if g_item_disabled(imp, item) {
        return Ok(());
    }
    g.ents[ent].item = Some(item);
    g.ents[ent].nextthink = g.level.time + 200;
    g.ents[ent].think = Some(finish_spawning_item);
    Ok(())
}

/// `G_BounceItem`.
pub fn g_bounce_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize, trace: &Trace) -> Q3Result<()> {
    let time = g.level.previous_time + ((g.level.time - g.level.previous_time) as f32 * trace.fraction) as i32;
    let velocity = bg_evaluate_trajectory_delta(&imp.gentity(ent).s.pos, time)?;
    let normal = trace.plane.normal;
    let reflected = (velocity - normal * (2. * velocity.dot(normal))) * g.ents[ent].physics_bounce;
    if normal[2] > 0. && reflected[2] < 40. {
        let mut origin = trace.endpos + Vec3([0., 0., 1.]);
        snap_vector(&mut origin);
        crate::utils::g_set_origin(imp, ent, origin);
        imp.gentity_mut(ent).s.ground_entity_num = trace.entity_num;
    } else {
        let e = imp.gentity_mut(ent);
        e.r.current_origin = trace.endpos + normal;
        e.s.pos.tr_time = g.level.time;
        e.s.pos.tr_base = e.r.current_origin;
        e.s.pos.tr_delta = reflected;
    }
    Ok(())
}

/// `G_RunItem`.
pub fn g_run_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let e = *imp.gentity(ent);
    if e.s.pos.tr_type == q3_shared::state::tr_type::STATIONARY {
        return crate::main::g_run_think(g, imp, ent);
    }
    let end = bg_evaluate_trajectory(&e.s.pos, g.level.time)?;
    let mask = if g.ents[ent].clipmask != 0 {
        g.ents[ent].clipmask
    } else {
        MASK_PLAYERSOLID & !q3_shared::surfaceflags::CONTENTS_BODY
    };
    let mut tr = imp.trace(e.r.current_origin, e.r.mins, e.r.maxs, end, e.r.owner_num, mask);
    imp.gentity_mut(ent).r.current_origin = tr.endpos;
    imp.link_entity(ent);
    crate::main::g_run_think(g, imp, ent)?;
    if tr.startsolid {
        tr.fraction = 0.;
    }
    if tr.fraction < 1. && g.ents[ent].inuse {
        if imp.point_contents(tr.endpos, -1) & q3_shared::surfaceflags::CONTENTS_NODROP != 0 {
            if g.ents[ent].item.is_some_and(|it| it.gi_type == IT_TEAM) {
                crate::team::team_dropped_flag_think(g, imp, ent)?;
            } else {
                crate::utils::g_free_entity(g, imp, ent);
            }
        } else {
            g_bounce_item(g, imp, ent, &tr)?;
        }
    }
    Ok(())
}
