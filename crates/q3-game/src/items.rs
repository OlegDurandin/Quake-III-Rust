//! Items: pickup, respawn, dropping (port of `code/game/g_items.c`).
//!
//! Items are objects a player touches to gain some effect. A pickup
//! function returns the number of seconds until the item respawns.
//! Respawnable items are never freed when picked up, only hidden and made
//! untouchable, so they can ride movers and respawn in the right place.
//!
//! Retail baseq3 build: the MISSIONPACK parts (`Pickup_PersistantPowerup`,
//! the guard health caps, harvester cubes, obelisk checks) are left out.

use q3_bg::*;
use q3_shared::game::{SVF_BROADCAST, SVF_NOCLIENT, SVF_SINGLECLIENT};
use q3_shared::math::{Vec3, angle_vectors_vm};
use q3_shared::state::{Trace, tr_type};
use q3_shared::strings::S_COLOR_YELLOW;
use q3_shared::surfaceflags::{CONTENTS_BODY, CONTENTS_NODROP, CONTENTS_SOLID, CONTENTS_TRIGGER};
use q3_shared::ENTITYNUM_NONE;

use crate::game::Game;
use crate::local::{ClientConnected, FL_DROPPED_ITEM, FL_TEAMSLAVE, FRAMETIME};
use crate::main::{g_log_printf, g_printf, g_run_think};
use crate::utils::{
    g_add_event, g_add_predictable_event, g_free_entity, g_set_origin, g_sound_index, g_spawn, g_temp_entity,
    g_use_targets, vtos,
};
use crate::{GameImport, Q3Result};

/// `RESPAWN_ARMOR`.
pub const RESPAWN_ARMOR: i32 = 25;
/// `RESPAWN_HEALTH`.
pub const RESPAWN_HEALTH: i32 = 35;
/// `RESPAWN_AMMO`.
pub const RESPAWN_AMMO: i32 = 40;
/// `RESPAWN_HOLDABLE`.
pub const RESPAWN_HOLDABLE: i32 = 60;
/// `RESPAWN_MEGAHEALTH` (35 in 1.32; was 120).
pub const RESPAWN_MEGAHEALTH: i32 = 35;
/// `RESPAWN_POWERUP`.
pub const RESPAWN_POWERUP: i32 = 120;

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

/// `ent->item`: the item of an item entity (C dereferences it unchecked).
fn item_of(g: &Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<&'static GItem> {
    match g.ents[ent].item {
        Some(item) => Ok(item),
        None => Err(imp.error(&format!("entity {ent} ({}) has no item", g.ents[ent].classname))),
    }
}

/// `ent->count ? ent->count : ent->item->quantity`.
fn quantity_of(g: &Game, ent: usize, item: &GItem) -> i32 {
    if g.ents[ent].count != 0 {
        g.ents[ent].count
    } else {
        item.quantity
    }
}

/// `other->client` as a client number (the pickup functions are only
/// called for clients).
fn client_of(g: &Game, imp: &mut dyn GameImport, other: usize) -> Q3Result<usize> {
    g.ents[other]
        .client
        .ok_or_else(|| imp.error(&format!("entity {other} is not a client")))
}

//======================================================================

/// `Pickup_Powerup`.
pub fn pickup_powerup(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let item = item_of(g, imp, ent)?;
    let oc = client_of(g, imp, other)?;
    let tag = item.gi_tag as usize;
    let time = g.level.time;
    if imp.player_state(oc).powerups[tag] == 0 {
        // round timing to seconds to make multiple powerup timers count
        // in sync
        imp.player_state_mut(oc).powerups[tag] = time - (time % 1000);
    }
    let quantity = quantity_of(g, ent, item);
    imp.player_state_mut(oc).powerups[tag] += quantity * 1000;

    // give any nearby players a "denied" anti-reward
    let base = imp.gentity(ent).s.pos.tr_base;
    for i in 0..g.level.maxclients {
        if i == oc {
            continue;
        }
        if g.clients[i].pers.connected == ClientConnected::Disconnected {
            continue;
        }
        let ps = *imp.player_state(i);
        if ps.stats[STAT_HEALTH] <= 0 {
            continue;
        }
        // same team in a team game: no sound (OnSameTeam needs entities)
        if g.cv.g_gametype.integer >= GT_TEAM && g.clients[oc].sess.session_team == g.clients[i].sess.session_team {
            continue;
        }
        // too far away
        let mut delta = base - ps.origin;
        let len = delta.normalize();
        if len > 192.0 {
            continue;
        }
        // not facing
        let (forward, _, _) = angle_vectors_vm(ps.viewangles);
        if delta.dot(forward) < 0.4 {
            continue;
        }
        // not in line of sight
        let tr = imp.trace(ps.origin, Vec3::ZERO, Vec3::ZERO, base, ENTITYNUM_NONE, CONTENTS_SOLID);
        if tr.fraction != 1.0 {
            continue;
        }
        // anti-reward
        imp.player_state_mut(i).persistant[PERS_PLAYEREVENTS] ^= PLAYEREVENT_DENIEDREWARD;
    }
    Ok(RESPAWN_POWERUP)
}

//======================================================================

/// `Pickup_Holdable`.
pub fn pickup_holdable(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let item = item_of(g, imp, ent)?;
    let oc = client_of(g, imp, other)?;
    let ps = imp.player_state_mut(oc);
    ps.stats[STAT_HOLDABLE_ITEM] = items::item_index(item) as i32;
    if item.gi_tag == HI_KAMIKAZE {
        ps.e_flags |= EF_KAMIKAZE;
    }
    Ok(RESPAWN_HOLDABLE)
}

//======================================================================

/// `Add_Ammo`: adds ammo, capped at 200.
pub fn add_ammo(g: &mut Game, imp: &mut dyn GameImport, ent: usize, weapon: i32, count: i32) {
    let Some(c) = g.ents[ent].client else {
        return;
    };
    let ammo = &mut imp.player_state_mut(c).ammo[weapon as usize];
    *ammo += count;
    if *ammo > 200 {
        *ammo = 200;
    }
}

/// `Pickup_Ammo`.
pub fn pickup_ammo(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let item = item_of(g, imp, ent)?;
    let quantity = quantity_of(g, ent, item);
    add_ammo(g, imp, other, item.gi_tag, quantity);
    Ok(RESPAWN_AMMO)
}

//======================================================================

/// `Pickup_Weapon`.
pub fn pickup_weapon(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let item = item_of(g, imp, ent)?;
    let oc = client_of(g, imp, other)?;
    let tag = item.gi_tag;
    let quantity = if g.ents[ent].count < 0 {
        0 // none for you, sir
    } else {
        let mut quantity = quantity_of(g, ent, item);
        // dropped items and teamplay weapons always have full ammo
        if g.ents[ent].flags & FL_DROPPED_ITEM == 0 && g.cv.g_gametype.integer != GT_TEAM {
            // respawning rules: only top up to the item's quantity, or a
            // single shot if already above it
            let have = imp.player_state(oc).ammo[tag as usize];
            if have < quantity {
                quantity -= have;
            } else {
                quantity = 1;
            }
        }
        quantity
    };

    // add the weapon
    imp.player_state_mut(oc).stats[STAT_WEAPONS] |= 1 << tag;
    add_ammo(g, imp, other, tag, quantity);

    if tag == WP_GRAPPLING_HOOK {
        imp.player_state_mut(oc).ammo[tag as usize] = -1; // unlimited ammo
    }

    // team deathmatch has slow weapon respawns
    if g.cv.g_gametype.integer == GT_TEAM {
        return Ok(g.cv.g_weapon_team_respawn.integer);
    }
    Ok(g.cv.g_weapon_respawn.integer)
}

//======================================================================

/// `Pickup_Health`: the small and mega healths go over the maximum.
pub fn pickup_health(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let item = item_of(g, imp, ent)?;
    let oc = client_of(g, imp, other)?;
    let max_health = imp.player_state(oc).stats[STAT_MAX_HEALTH];
    let max = if item.quantity != 5 && item.quantity != 100 {
        max_health
    } else {
        max_health * 2
    };
    let quantity = quantity_of(g, ent, item);
    g.ents[other].health += quantity;
    if g.ents[other].health > max {
        g.ents[other].health = max;
    }
    imp.player_state_mut(oc).stats[STAT_HEALTH] = g.ents[other].health;

    if item.quantity == 100 {
        // mega health respawns slow
        return Ok(RESPAWN_MEGAHEALTH);
    }
    Ok(RESPAWN_HEALTH)
}

//======================================================================

/// `Pickup_Armor`.
pub fn pickup_armor(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let item = item_of(g, imp, ent)?;
    let oc = client_of(g, imp, other)?;
    let ps = imp.player_state_mut(oc);
    ps.stats[STAT_ARMOR] += item.quantity;
    if ps.stats[STAT_ARMOR] > ps.stats[STAT_MAX_HEALTH] * 2 {
        ps.stats[STAT_ARMOR] = ps.stats[STAT_MAX_HEALTH] * 2;
    }
    Ok(RESPAWN_ARMOR)
}

//======================================================================

/// `RespawnItem` (also a `ThinkFn`).
///
/// ioq3 fix: a broken team chain stops the respawn instead of
/// dereferencing NULL.
pub fn respawn_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let mut ent = ent;
    // randomly select from teamed entities
    if g.ents[ent].team.is_some() {
        let Some(master) = g.ents[ent].teammaster else {
            return Err(imp.error("RespawnItem: bad teammaster"));
        };
        let mut count = 0;
        let mut e = Some(master);
        while let Some(n) = e {
            count += 1;
            e = g.ents[n].teamchain;
        }
        let choice = g.rand() % count;
        let mut e = Some(master);
        let mut count = 0;
        while let Some(n) = e
            && count < choice
        {
            e = g.ents[n].teamchain;
            count += 1;
        }
        let Some(n) = e else {
            return Ok(());
        };
        ent = n;
    }

    let e = imp.gentity_mut(ent);
    e.r.contents = CONTENTS_TRIGGER;
    e.s.e_flags &= !EF_NODRAW;
    e.r.sv_flags &= !SVF_NOCLIENT;
    imp.link_entity(ent);

    let item = item_of(g, imp, ent)?;
    let respawn_sound = if item.gi_type == IT_POWERUP {
        Some("sound/items/poweruprespawn.wav")
    } else if item.gi_type == IT_HOLDABLE && item.gi_tag == HI_KAMIKAZE {
        Some("sound/items/kamikazerespawn.wav")
    } else {
        None
    };
    if let Some(sound) = respawn_sound {
        // play the powerup spawn sound to all clients, unless the item
        // asked for a local sound ("noglobalsound" is kept in speed)
        let base = imp.gentity(ent).s.pos.tr_base;
        let event = if g.ents[ent].speed != 0.0 {
            EV_GENERAL_SOUND
        } else {
            EV_GLOBAL_SOUND
        };
        let te = g_temp_entity(g, imp, base, event)?;
        let index = g_sound_index(imp, sound)?;
        let t = imp.gentity_mut(te);
        t.s.event_parm = index;
        t.r.sv_flags |= SVF_BROADCAST;
    }

    // play the normal respawn sound only to nearby clients
    g_add_event(g, imp, ent, EV_ITEM_RESPAWN, 0);

    g.ents[ent].nextthink = 0;
    Ok(())
}

/// `Touch_Item` (a `TouchFn`).
pub fn touch_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, _trace: &Trace) -> Q3Result<()> {
    let Some(oc) = g.ents[other].client else {
        return Ok(());
    };
    if g.ents[other].health < 1 {
        return Ok(()); // dead people can't pickup
    }

    // the same pickup rules are used for client side and server side
    let s = imp.gentity(ent).s;
    if !bg_can_item_be_grabbed(g.cv.g_gametype.integer, &s, imp.player_state(oc))? {
        return Ok(());
    }

    let item = item_of(g, imp, ent)?;
    let number = imp.gentity(other).s.number;
    g_log_printf(g, imp, &format!("Item: {number} {}\n", item.classname.unwrap_or("")));

    let mut predict = g.clients[oc].pers.predict_item_pickup;

    // call the item-specific pickup function
    let mut respawn = match item.gi_type {
        IT_WEAPON => pickup_weapon(g, imp, ent, other)?,
        IT_AMMO => pickup_ammo(g, imp, ent, other)?,
        IT_ARMOR => pickup_armor(g, imp, ent, other)?,
        IT_HEALTH => pickup_health(g, imp, ent, other)?,
        IT_POWERUP => {
            predict = false;
            pickup_powerup(g, imp, ent, other)?
        }
        IT_TEAM => crate::team::pickup_team(g, imp, ent, other)?,
        IT_HOLDABLE => pickup_holdable(g, imp, ent, other)?,
        _ => return Ok(()),
    };

    if respawn == 0 {
        return Ok(());
    }

    // play the normal pickup sound
    let modelindex = imp.gentity(ent).s.modelindex;
    if predict {
        g_add_predictable_event(g, imp, other, EV_ITEM_PICKUP, modelindex);
    } else {
        g_add_event(g, imp, other, EV_ITEM_PICKUP, modelindex);
    }

    // powerup pickups are global broadcasts
    if item.gi_type == IT_POWERUP || item.gi_type == IT_TEAM {
        let base = imp.gentity(ent).s.pos.tr_base;
        let te = g_temp_entity(g, imp, base, EV_GLOBAL_ITEM_PICKUP)?;
        let t = imp.gentity_mut(te);
        t.s.event_parm = modelindex;
        if g.ents[ent].speed == 0.0 {
            // the global sound is wanted
            t.r.sv_flags |= SVF_BROADCAST;
        } else {
            // only send this temp entity to a single client
            t.r.sv_flags |= SVF_SINGLECLIENT;
            t.r.single_client = number;
        }
    }

    // fire item targets
    g_use_targets(g, imp, Some(ent), Some(other))?;

    // wait of -1 will not respawn
    if g.ents[ent].wait == -1.0 {
        let e = imp.gentity_mut(ent);
        e.r.sv_flags |= SVF_NOCLIENT;
        e.s.e_flags |= EF_NODRAW;
        e.r.contents = 0;
        g.ents[ent].unlink_after_event = true;
        return Ok(());
    }

    // non zero wait overrides respawn time
    if g.ents[ent].wait != 0.0 {
        respawn = g.ents[ent].wait as i32;
    }

    // random can be used to vary the respawn time
    if g.ents[ent].random != 0.0 {
        let r = g.crandom() * g.ents[ent].random;
        respawn = (respawn as f32 + r) as i32;
        if respawn < 1 {
            respawn = 1;
        }
    }

    // dropped items will not respawn
    if g.ents[ent].flags & FL_DROPPED_ITEM != 0 {
        g.ents[ent].free_after_event = true;
    }

    // picked up items stay around without drawing anything, so that
    // respawnable items can be placed on movers
    let e = imp.gentity_mut(ent);
    e.r.sv_flags |= SVF_NOCLIENT;
    e.s.e_flags |= EF_NODRAW;
    e.r.contents = 0;

    // a negative respawn time means never respawn (but don't delete):
    // items respawned by third party events such as ctf flags
    if respawn <= 0 {
        g.ents[ent].nextthink = 0;
        g.ents[ent].think = None;
    } else {
        g.ents[ent].nextthink = g.level.time + respawn * 1000;
        g.ents[ent].think = Some(respawn_item);
    }
    imp.link_entity(ent);
    Ok(())
}

//======================================================================

/// `G_FreeEntity` as a `ThinkFn` (C assigns it to `think` directly).
fn g_free_entity_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    g_free_entity(g, imp, ent);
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
    let dropped = g_spawn(g, imp)?;

    let r = ITEM_RADIUS as f32;
    {
        let e = imp.gentity_mut(dropped);
        e.s.e_type = ET_ITEM;
        e.s.modelindex = items::item_index(item) as i32; // store item number in modelindex
        e.s.modelindex2 = 1; // non-zero means a dropped item
        e.r.mins = Vec3::new(-r, -r, -r);
        e.r.maxs = Vec3::new(r, r, r);
        e.r.contents = CONTENTS_TRIGGER;
    }
    g.ents[dropped].classname = item.classname.unwrap_or("").to_owned();
    g.ents[dropped].item = Some(item);
    g.ents[dropped].touch = Some(touch_item);

    g_set_origin(imp, dropped, origin);
    {
        let e = imp.gentity_mut(dropped);
        e.s.pos.tr_type = tr_type::GRAVITY;
        e.s.pos.tr_time = g.level.time;
        e.s.pos.tr_delta = velocity;
        e.s.e_flags |= EF_BOUNCE_HALF;
    }

    if g.cv.g_gametype.integer == GT_CTF && item.gi_type == IT_TEAM {
        // special case for CTF flags
        g.ents[dropped].think = Some(crate::team::team_dropped_flag_think);
        g.ents[dropped].nextthink = g.level.time + 30000;
        crate::team::team_check_dropped_item(g, imp, dropped);
    } else {
        // auto-remove after 30 seconds
        g.ents[dropped].think = Some(g_free_entity_think);
        g.ents[dropped].nextthink = g.level.time + 30000;
    }

    g.ents[dropped].flags = FL_DROPPED_ITEM;

    imp.link_entity(dropped);

    Ok(dropped)
}

/// `Drop_Item`: spawns an item and tosses it forward.
pub fn drop_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize, item: &'static GItem, angle: f32) -> Q3Result<usize> {
    let s = imp.gentity(ent).s;
    let mut angles = s.apos.tr_base;
    angles[q3_shared::math::YAW] += angle;
    angles[q3_shared::math::PITCH] = 0.0; // always forward

    let (forward, _, _) = angle_vectors_vm(angles);
    let mut velocity = forward * 150.0;
    velocity[2] += 200.0 + g.crandom() * 50.0;

    launch_item(g, imp, item, s.pos.tr_base, velocity)
}

/// `Use_Item` (a `UseFn`): using an item respawns it.
pub fn use_item(
    g: &mut Game,
    imp: &mut dyn GameImport,
    ent: usize,
    _other: Option<usize>,
    _activator: Option<usize>,
) -> Q3Result<()> {
    respawn_item(g, imp, ent)
}

//======================================================================

/// `FinishSpawningItem` (a `ThinkFn`): traces down to find where an item
/// should rest, instead of letting it fall from its spawn point.
pub fn finish_spawning_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let item = item_of(g, imp, ent)?;
    let r = ITEM_RADIUS as f32;
    {
        let e = imp.gentity_mut(ent);
        e.r.mins = Vec3::new(-r, -r, -r);
        e.r.maxs = Vec3::new(r, r, r);
        e.s.e_type = ET_ITEM;
        e.s.modelindex = items::item_index(item) as i32; // store item number in modelindex
        e.s.modelindex2 = 0; // zero: not a dropped item
        e.r.contents = CONTENTS_TRIGGER;
    }
    g.ents[ent].touch = Some(touch_item);
    // using an item causes it to respawn
    g.ents[ent].use_ = Some(use_item);

    let origin = imp.gentity(ent).s.origin;
    if g.ents[ent].spawnflags & 1 != 0 {
        // suspended
        g_set_origin(imp, ent, origin);
    } else {
        // drop to floor
        let dest = Vec3::new(origin[0], origin[1], origin[2] - 4096.0);
        let e = *imp.gentity(ent);
        let tr = imp.trace(origin, e.r.mins, e.r.maxs, dest, e.s.number, MASK_SOLID);
        if tr.startsolid {
            g_printf(
                imp,
                &format!("FinishSpawningItem: {} startsolid at {}\n", g.ents[ent].classname, vtos(origin)),
            );
            g_free_entity(g, imp, ent);
            return Ok(());
        }

        // allow to ride movers
        imp.gentity_mut(ent).s.ground_entity_num = tr.entity_num;

        g_set_origin(imp, ent, tr.endpos);
    }

    // team slaves and targeted items aren't present at start
    if g.ents[ent].flags & FL_TEAMSLAVE != 0 || g.ents[ent].targetname.is_some() {
        let e = imp.gentity_mut(ent);
        e.s.e_flags |= EF_NODRAW;
        e.r.contents = 0;
        return Ok(());
    }

    // powerups don't spawn in for a while
    if item.gi_type == IT_POWERUP {
        let respawn = 45.0 + g.crandom() * 15.0;
        let e = imp.gentity_mut(ent);
        e.s.e_flags |= EF_NODRAW;
        e.r.contents = 0;
        g.ents[ent].nextthink = g.level.time + (respawn * 1000.0) as i32;
        g.ents[ent].think = Some(respawn_item);
        return Ok(());
    }

    imp.link_entity(ent);
    Ok(())
}

/// `G_CheckTeamItems`.
///
/// ioq3 fix: the warnings end with a newline.
pub fn g_check_team_items(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // set up team stuff
    crate::team::team_init_game(g, imp);

    if g.cv.g_gametype.integer == GT_CTF {
        // check for the two flags
        for (name, class) in [("Red Flag", "team_CTF_redflag"), ("Blue Flag", "team_CTF_blueflag")] {
            let registered = bg_find_item(name).is_some_and(|item| g.items.item_registered[items::item_index(item)]);
            if !registered {
                g_printf(imp, &format!("{S_COLOR_YELLOW}WARNING: No {class} in map\n"));
            }
        }
    }
    Ok(())
}

/// `ClearRegisteredItems`.
pub fn clear_registered_items(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    g.items.item_registered.fill(false);

    // players always start with the base weapon
    let mg = bg_find_item_for_weapon(WP_MACHINEGUN).ok();
    register_item(g, imp, mg)?;
    let gauntlet = bg_find_item_for_weapon(WP_GAUNTLET).ok();
    register_item(g, imp, gauntlet)?;
    Ok(())
}

/// `RegisterItem`: the item will be added to the precache list.
pub fn register_item(g: &mut Game, imp: &mut dyn GameImport, item: Option<&'static GItem>) -> Q3Result<()> {
    let Some(item) = item else {
        return Err(imp.error("RegisterItem: NULL"));
    };
    g.items.item_registered[items::item_index(item)] = true;
    Ok(())
}

/// `SaveRegisteredItems`: writes the needed items to a config string so
/// the client will know which ones to precache.
pub fn save_registered_items(g: &mut Game, imp: &mut dyn GameImport) {
    let mut count = 0;
    let list: String = g.items.item_registered[..q3_bg::num_items()]
        .iter()
        .map(|&used| {
            if used {
                count += 1;
                '1'
            } else {
                '0'
            }
        })
        .collect();
    g_printf(imp, &format!("{count} items registered\n"));
    imp.set_configstring(CS_ITEMS, &list);
}

/// `G_ItemDisabled`.
pub fn g_item_disabled(imp: &mut dyn GameImport, item: &'static GItem) -> i32 {
    let mut name = format!("disable_{}", item.classname.unwrap_or("(null)"));
    // Com_sprintf into name[128]
    while name.len() > 127 {
        name.pop();
    }
    imp.cvar_variable_integer_value(&name)
}

/// `G_SpawnItem`: sets the clipping size and plants the object on the
/// floor. Items can't be dropped to the floor right away, because they
/// might be on an entity that hasn't spawned yet.
pub fn g_spawn_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize, item: &'static GItem) -> Q3Result<()> {
    g.ents[ent].random = crate::spawn::g_spawn_float(g, "random", "0").1;
    g.ents[ent].wait = crate::spawn::g_spawn_float(g, "wait", "0").1;

    register_item(g, imp, Some(item))?;
    if g_item_disabled(imp, item) != 0 {
        return Ok(());
    }

    g.ents[ent].item = Some(item);
    // some movers spawn on the second frame, so delay item spawns until
    // the third frame so they can ride trains
    g.ents[ent].nextthink = g.level.time + FRAMETIME * 2;
    g.ents[ent].think = Some(finish_spawning_item);

    g.ents[ent].physics_bounce = 0.50; // items are bouncy

    if item.gi_type == IT_POWERUP {
        g_sound_index(imp, "sound/items/poweruprespawn.wav")?;
        g.ents[ent].speed = crate::spawn::g_spawn_float(g, "noglobalsound", "0").1;
    }
    Ok(())
}

/// `G_BounceItem`.
pub fn g_bounce_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize, trace: &Trace) -> Q3Result<()> {
    let mut trace = *trace;

    // reflect the velocity on the trace plane
    let hit_time =
        (g.level.previous_time as f32 + (g.level.time - g.level.previous_time) as f32 * trace.fraction) as i32;
    let velocity = bg_evaluate_trajectory_delta(&imp.gentity(ent).s.pos, hit_time)?;
    let normal = trace.plane.normal;
    let dot = velocity.dot(normal);
    // cut the velocity to keep from bouncing forever
    let delta = velocity.ma(-2.0 * dot, normal) * g.ents[ent].physics_bounce;
    imp.gentity_mut(ent).s.pos.tr_delta = delta;

    // check for stop
    if normal[2] > 0.0 && delta[2] < 40.0 {
        trace.endpos[2] += 1.0; // make sure it is off ground
        snap_vector(&mut trace.endpos);
        g_set_origin(imp, ent, trace.endpos);
        imp.gentity_mut(ent).s.ground_entity_num = trace.entity_num;
        return Ok(());
    }

    let e = imp.gentity_mut(ent);
    e.r.current_origin += normal;
    e.s.pos.tr_base = e.r.current_origin;
    e.s.pos.tr_time = g.level.time;
    Ok(())
}

/// `G_RunItem`.
///
/// ioq3 fix: an item pushed off an edge is detected by `ENTITYNUM_NONE`
/// (the mover code writes that instead of -1).
pub fn g_run_item(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    // if its groundentity has been set to none, it may have been pushed
    // off an edge
    {
        let time = g.level.time;
        let e = imp.gentity_mut(ent);
        if e.s.ground_entity_num == ENTITYNUM_NONE && e.s.pos.tr_type != tr_type::GRAVITY {
            e.s.pos.tr_type = tr_type::GRAVITY;
            e.s.pos.tr_time = time;
        }
    }

    if imp.gentity(ent).s.pos.tr_type == tr_type::STATIONARY {
        // check think function
        return g_run_think(g, imp, ent);
    }

    // get current position
    let e = *imp.gentity(ent);
    let origin = bg_evaluate_trajectory(&e.s.pos, g.level.time)?;

    // trace a line from the previous position to the current position
    let mask = if g.ents[ent].clipmask != 0 {
        g.ents[ent].clipmask
    } else {
        MASK_PLAYERSOLID & !CONTENTS_BODY
    };
    let mut tr = imp.trace(e.r.current_origin, e.r.mins, e.r.maxs, origin, e.r.owner_num, mask);

    imp.gentity_mut(ent).r.current_origin = tr.endpos;

    if tr.startsolid {
        tr.fraction = 0.0;
    }

    imp.link_entity(ent); // FIXME: avoid this for stationary?

    // check think function
    g_run_think(g, imp, ent)?;

    if tr.fraction == 1.0 {
        return Ok(());
    }
    // the think may have freed it (C goes on with the freed slot)
    if !g.ents[ent].inuse {
        return Ok(());
    }

    // if it is in a nodrop volume, remove it
    let current = imp.gentity(ent).r.current_origin;
    let contents = imp.point_contents(current, -1);
    if contents & CONTENTS_NODROP != 0 {
        if g.ents[ent].item.is_some_and(|item| item.gi_type == IT_TEAM) {
            crate::team::team_free_entity(g, imp, ent)?;
        } else {
            g_free_entity(g, imp, ent);
        }
        return Ok(());
    }

    g_bounce_item(g, imp, ent, &tr)
}

