//! Misc utility functions for the game module (port of
//! `code/game/g_utils.c`).

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use q3_bg::{CS_MODELS, CS_SHADERSTATE, CS_SOUNDS, ET_EVENTS, EV_EVENT_BIT1, EV_EVENT_BITS, EV_GENERAL_SOUND, MOD_TELEFRAG};
use q3_shared::math::{Vec3, PITCH, YAW, angle_vectors_vm};
use q3_shared::state::tr_type;
use q3_shared::{ENTITYNUM_MAX_NORMAL, ENTITYNUM_NONE, MAX_CLIENTS, MAX_GENTITIES, MAX_MODELS, MAX_QPATH, MAX_SOUNDS};

use crate::game::Game;
use crate::local::{ClientConnected, DAMAGE_NO_PROTECTION, GEntity};
use crate::{GameImport, Q3Result};

/// `MAX_SHADER_REMAPS`.
pub const MAX_SHADER_REMAPS: usize = 128;

/// `shaderRemap_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShaderRemap {
    pub old_shader: String,
    pub new_shader: String,
    pub time_offset: f32,
}

/// g_utils.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `remappedShaders[0..remapCount]`.
    pub remapped_shaders: Vec<ShaderRemap>,
}

/// `AddRemap`.
pub fn add_remap(g: &mut Game, old_shader: &str, new_shader: &str, time_offset: f32) {
    let remaps = &mut g.utils.remapped_shaders;
    if let Some(r) = remaps.iter_mut().find(|r| r.old_shader.eq_ignore_ascii_case(old_shader)) {
        // found it, just update this one
        r.new_shader = new_shader.to_owned();
        r.time_offset = time_offset;
        return;
    }
    if remaps.len() < MAX_SHADER_REMAPS {
        remaps.push(ShaderRemap {
            old_shader: old_shader.to_owned(),
            new_shader: new_shader.to_owned(),
            time_offset,
        });
    }
}

/// `BuildShaderStateConfig`: `old=new:time@` for every remap, each piece
/// limited to `MAX_QPATH * 2 + 4` characters and the whole to
/// `MAX_STRING_CHARS * 4 - 1` as in C.
pub fn build_shader_state_config(g: &Game) -> String {
    let mut buff = String::new();
    for r in &g.utils.remapped_shaders {
        let out = format!("{}={}:{:5.2}@", r.old_shader, r.new_shader, r.time_offset);
        let out = q3_shared::strings::truncate(&out, MAX_QPATH * 2 + 4);
        let room = (q3_shared::MAX_STRING_CHARS * 4 - 1).saturating_sub(buff.len());
        buff.push_str(q3_shared::strings::truncate(out, room));
    }
    buff
}

/// `G_FindConfigstringIndex`.
pub fn g_find_configstring_index(
    imp: &mut dyn GameImport,
    name: &str,
    start: usize,
    max: usize,
    create: bool,
) -> Q3Result<i32> {
    if name.is_empty() {
        return Ok(0);
    }

    let mut i = 1;
    while i < max {
        let s = imp.get_configstring(start + i);
        if s.is_empty() {
            break;
        }
        if s == name {
            return Ok(i as i32);
        }
        i += 1;
    }

    if !create {
        return Ok(0);
    }

    if i == max {
        return Err(imp.error("G_FindConfigstringIndex: overflow"));
    }

    imp.set_configstring(start + i, name);
    Ok(i as i32)
}

/// `G_ModelIndex`.
pub fn g_model_index(imp: &mut dyn GameImport, name: &str) -> Q3Result<i32> {
    g_find_configstring_index(imp, name, CS_MODELS, MAX_MODELS, true)
}

/// `G_SoundIndex`.
pub fn g_sound_index(imp: &mut dyn GameImport, name: &str) -> Q3Result<i32> {
    g_find_configstring_index(imp, name, CS_SOUNDS, MAX_SOUNDS, true)
}

/// `G_TeamCommand`: broadcasts a command to only a specific team.
pub fn g_team_command(g: &Game, imp: &mut dyn GameImport, team: i32, cmd: &str) {
    for i in 0..g.level.maxclients {
        let cl = &g.clients[i];
        if cl.pers.connected == ClientConnected::Connected && cl.sess.session_team == team {
            imp.send_server_command(Some(i), cmd);
        }
    }
}

/// `G_Find`: the next in-use entity after `from` (or from the start) whose
/// string `field` matches `m` case-insensitively.
///
/// `field` replaces C's `FOFS()` offset, e.g. `|e| e.targetname.as_deref()`;
/// see also [`classname_field`].
pub fn g_find(g: &Game, from: Option<usize>, field: impl Fn(&GEntity) -> Option<&str>, m: &str) -> Option<usize> {
    let start = from.map_or(0, |f| f + 1);
    (start..g.level.num_entities).find(|&i| {
        let e = &g.ents[i];
        e.inuse && field(e).is_some_and(|s| s.eq_ignore_ascii_case(m))
    })
}

/// `FOFS(classname)` for [`g_find`] (an empty classname is C NULL).
pub fn classname_field(e: &GEntity) -> Option<&str> {
    if e.classname.is_empty() { None } else { Some(&e.classname) }
}

/// `FOFS(targetname)` for [`g_find`].
pub fn targetname_field(e: &GEntity) -> Option<&str> {
    e.targetname.as_deref()
}

/// `MAXCHOICES` of `G_PickTarget`.
const MAXCHOICES: usize = 32;

/// `G_PickTarget`: selects a random entity from among the targets.
pub fn g_pick_target(g: &mut Game, imp: &mut dyn GameImport, targetname: Option<&str>) -> Option<usize> {
    let Some(targetname) = targetname else {
        imp.print("G_PickTarget called with NULL targetname\n");
        return None;
    };

    let mut choice = Vec::with_capacity(MAXCHOICES);
    let mut ent = None;
    while let Some(e) = g_find(g, ent, targetname_field, targetname) {
        ent = Some(e);
        choice.push(e);
        if choice.len() == MAXCHOICES {
            break;
        }
    }

    if choice.is_empty() {
        imp.print(&format!("G_PickTarget: target {targetname} not found\n"));
        return None;
    }

    let r = g.rand() as usize;
    Some(choice[r % choice.len()])
}

/// `G_UseTargets`: "activator" should be set to the entity that initiated
/// the firing. Calls the `use` function of every entity whose targetname
/// matches `ent`'s target.
pub fn g_use_targets(g: &mut Game, imp: &mut dyn GameImport, ent: Option<usize>, activator: Option<usize>) -> Q3Result<()> {
    let Some(ent) = ent else {
        return Ok(());
    };

    if let (Some(old), Some(new)) = (g.ents[ent].target_shader_name.clone(), g.ents[ent].target_shader_new_name.clone()) {
        let f = g.level.time as f32 * 0.001;
        add_remap(g, &old, &new, f);
        let cfg = build_shader_state_config(g);
        imp.set_configstring(CS_SHADERSTATE, &cfg);
    }

    let Some(target) = g.ents[ent].target.clone() else {
        return Ok(());
    };

    let mut t = None;
    while let Some(tn) = g_find(g, t, targetname_field, &target) {
        t = Some(tn);
        if tn == ent {
            imp.print("WARNING: Entity used itself.\n");
        } else if let Some(use_fn) = g.ents[tn].use_ {
            use_fn(g, imp, tn, Some(ent), activator)?;
        }
        if !g.ents[ent].inuse {
            imp.print("entity was removed while using targets\n");
            return Ok(());
        }
    }
    Ok(())
}

/// `tv` (TempVector): a convenience for making temporary vectors for
/// function calls. C rotates through 8 static vectors; a `Vec3` is a
/// value here.
#[allow(dead_code)] // unused in C as well
pub fn tv(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

/// `vtos`: `(x y z)` with the components truncated to integers.
pub fn vtos(v: Vec3) -> String {
    format!("({} {} {})", v[0] as i32, v[1] as i32, v[2] as i32)
}

/// `G_SetMovedir`: the editor only specifies a single value for angles
/// (yaw), but there are special constants for up and down. The angles
/// are cleared, because they now represent a direction.
pub fn g_set_movedir(angles: &mut Vec3, movedir: &mut Vec3) {
    const VEC_UP: Vec3 = Vec3::new(0.0, -1.0, 0.0);
    const MOVEDIR_UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);
    const VEC_DOWN: Vec3 = Vec3::new(0.0, -2.0, 0.0);
    const MOVEDIR_DOWN: Vec3 = Vec3::new(0.0, 0.0, -1.0);

    if *angles == VEC_UP {
        *movedir = MOVEDIR_UP;
    } else if *angles == VEC_DOWN {
        *movedir = MOVEDIR_DOWN;
    } else {
        *movedir = angle_vectors_vm(*angles).0;
    }
    *angles = Vec3::ZERO;
}

/// `vectoyaw`.
pub fn vectoyaw(vec: Vec3) -> f32 {
    if vec[YAW] == 0.0 && vec[PITCH] == 0.0 {
        return 0.0;
    }
    let mut yaw = if vec[PITCH] != 0.0 {
        vec[YAW].atan2(vec[PITCH]) * 180.0 / std::f32::consts::PI
    } else if vec[YAW] > 0.0 {
        90.0
    } else {
        270.0
    };
    if yaw < 0.0 {
        yaw += 360.0;
    }
    yaw
}

/// `G_InitGentity`.
pub fn g_init_gentity(g: &mut Game, imp: &mut dyn GameImport, e: usize) {
    g.ents[e].inuse = true;
    g.ents[e].classname = "noclass".to_owned();
    let s = imp.gentity_mut(e);
    s.s.number = e as i32;
    s.r.owner_num = ENTITYNUM_NONE;
}

/// `G_Spawn`: either finds a free entity, or allocates a new one.
///
/// The slots from 0 to `MAX_CLIENTS - 1` are always reserved for clients.
/// Recently freed slots are avoided so clients don't think the entity
/// morphed into something else.
pub fn g_spawn(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<usize> {
    let mut i = MAX_CLIENTS;
    for force in 0..2 {
        // if we go through all entities and can't find one to free,
        // override the normal minimum times before use
        i = MAX_CLIENTS;
        while i < g.level.num_entities {
            let e = &g.ents[i];
            if e.inuse {
                i += 1;
                continue;
            }
            // the first couple seconds of server time can involve a lot of
            // freeing and allocating, so relax the replacement policy
            if force == 0 && e.freetime > g.level.start_time + 2000 && g.level.time - e.freetime < 1000 {
                i += 1;
                continue;
            }
            // reuse this slot
            g_init_gentity(g, imp, i);
            return Ok(i);
        }
        // ioq3 fix: test num_entities (C tested `i != MAX_GENTITIES`,
        // which never held, so it always retried with force)
        if g.level.num_entities < ENTITYNUM_MAX_NORMAL as usize {
            break;
        }
    }
    if g.level.num_entities == ENTITYNUM_MAX_NORMAL as usize {
        for (n, e) in g.ents.iter().enumerate() {
            let classname = if e.classname.is_empty() { "(null)" } else { e.classname.as_str() };
            crate::main::g_printf(imp, &format!("{n:4}: {classname}\n"));
        }
        return Err(imp.error("G_Spawn: no free entities"));
    }

    // open up a new slot
    g.level.num_entities += 1;

    // let the server system know that there are more entities
    imp.locate_game_data(g.level.num_entities);

    g_init_gentity(g, imp, i);
    Ok(i)
}

/// `G_EntitiesFree`.
///
/// ioq3 fix: true while a new slot can still be opened.
pub fn g_entities_free(g: &Game) -> bool {
    if g.level.num_entities < ENTITYNUM_MAX_NORMAL as usize {
        // can open a new slot if needed
        return true;
    }
    (MAX_CLIENTS..g.level.num_entities).any(|i| !g.ents[i].inuse)
}

/// `G_FreeEntity`: marks the entity as free.
pub fn g_free_entity(g: &mut Game, imp: &mut dyn GameImport, ed: usize) {
    imp.unlink_entity(ed); // unlink from world

    if g.ents[ed].never_free {
        return;
    }

    // memset( ed, 0, sizeof( *ed ) ), shared part included
    *imp.gentity_mut(ed) = Default::default();
    g.ents[ed] = GEntity {
        classname: "freed".to_owned(),
        freetime: g.level.time,
        inuse: false,
        ..Default::default()
    };
}

/// `G_TempEntity`: spawns an event entity that will be auto-removed. The
/// origin is snapped to save net bandwidth.
pub fn g_temp_entity(g: &mut Game, imp: &mut dyn GameImport, origin: Vec3, event: i32) -> Q3Result<usize> {
    let e = g_spawn(g, imp)?;
    imp.gentity_mut(e).s.e_type = ET_EVENTS + event;

    g.ents[e].classname = "tempEntity".to_owned();
    g.ents[e].event_time = g.level.time;
    g.ents[e].free_after_event = true;

    let mut snapped = origin;
    q3_bg::snap_vector(&mut snapped); // save network bandwidth
    g_set_origin(imp, e, snapped);

    // find cluster for PVS
    imp.link_entity(e);

    Ok(e)
}

/// `G_KillBox`: kills all entities that would touch the proposed new
/// positioning of `ent`, which should be unlinked before calling this.
pub fn g_kill_box(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    let origin = imp.player_state(c).origin;
    let r = imp.gentity(ent).r;
    let mins = origin + r.mins;
    let maxs = origin + r.maxs;
    let touch = imp.entities_in_box(mins, maxs, MAX_GENTITIES);

    for hit in touch {
        if g.ents[hit].client.is_none() {
            continue;
        }
        // nail it
        crate::combat::g_damage(g, imp, hit, Some(ent), Some(ent), None, None, 100000, DAMAGE_NO_PROTECTION, MOD_TELEFRAG)?;
    }
    Ok(())
}

/// `G_AddPredictableEvent`: for non-pmove events that would also be
/// predicted on the client side (jumppads and item pickups).
pub fn g_add_predictable_event(g: &Game, imp: &mut dyn GameImport, ent: usize, event: i32, event_parm: i32) {
    let Some(c) = g.ents[ent].client else {
        return;
    };
    q3_bg::bg_add_predictable_event_to_playerstate(event, event_parm, imp.player_state_mut(c));
}

/// `G_AddEvent`: adds an event + parm and twiddles the event counter.
pub fn g_add_event(g: &mut Game, imp: &mut dyn GameImport, ent: usize, event: i32, event_parm: i32) {
    if event == 0 {
        let num = imp.gentity(ent).s.number;
        imp.print(&format!("G_AddEvent: zero event added for entity {num}\n"));
        return;
    }

    // clients need to add the event in playerState_t instead of entityState_t
    if let Some(c) = g.ents[ent].client {
        let time = g.level.time;
        let ps = imp.player_state_mut(c);
        let mut bits = ps.external_event & EV_EVENT_BITS;
        bits = (bits + EV_EVENT_BIT1) & EV_EVENT_BITS;
        ps.external_event = event | bits;
        ps.external_event_parm = event_parm;
        ps.external_event_time = time;
    } else {
        let s = &mut imp.gentity_mut(ent).s;
        let mut bits = s.event & EV_EVENT_BITS;
        bits = (bits + EV_EVENT_BIT1) & EV_EVENT_BITS;
        s.event = event | bits;
        s.event_parm = event_parm;
    }
    g.ents[ent].event_time = g.level.time;
}

/// `G_Sound`.
pub fn g_sound(g: &mut Game, imp: &mut dyn GameImport, ent: usize, _channel: i32, sound_index: i32) -> Q3Result<()> {
    let origin = imp.gentity(ent).r.current_origin;
    let te = g_temp_entity(g, imp, origin, EV_GENERAL_SOUND)?;
    imp.gentity_mut(te).s.event_parm = sound_index;
    Ok(())
}

/// `G_SetOrigin`: sets the pos trajectory for a fixed position.
pub fn g_set_origin(imp: &mut dyn GameImport, ent: usize, origin: Vec3) {
    let e = imp.gentity_mut(ent);
    e.s.pos.tr_base = origin;
    e.s.pos.tr_type = tr_type::STATIONARY;
    e.s.pos.tr_time = 0;
    e.s.pos.tr_duration = 0;
    e.s.pos.tr_delta = Vec3::ZERO;
    e.r.current_origin = origin;
}

/// `DebugLine`: debug polygons only work when running a local game with
/// `r_debugSurface 2`.
#[allow(dead_code)] // unused in C as well
pub fn debug_line(imp: &mut dyn GameImport, start: Vec3, end: Vec3, color: i32) -> i32 {
    let up = Vec3::new(0.0, 0.0, 1.0);
    let mut points = [start, start, end, end];

    let mut dir = end - start;
    dir.normalize();
    let dot = dir.dot(up);
    let mut cross = if !(-0.99..=0.99).contains(&dot) { Vec3::new(1.0, 0.0, 0.0) } else { dir.cross(up) };
    cross.normalize();

    points[0] = points[0].ma(2.0, cross);
    points[1] = points[1].ma(-2.0, cross);
    points[2] = points[2].ma(-2.0, cross);
    points[3] = points[3].ma(2.0, cross);

    imp.debug_polygon_create(color, &points)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaps() {
        let mut g = Game::new();
        add_remap(&mut g, "a", "b", 1.5);
        add_remap(&mut g, "A", "c", 2.0);
        add_remap(&mut g, "x", "y", 0.0);
        assert_eq!(build_shader_state_config(&g), "a=c: 2.00@x=y: 0.00@");
    }

    #[test]
    fn movedir_and_yaw() {
        let mut a = Vec3::new(0.0, -1.0, 0.0);
        let mut d = Vec3::ZERO;
        g_set_movedir(&mut a, &mut d);
        assert_eq!((a, d), (Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0)));
        assert_eq!(vectoyaw(Vec3::new(0.0, 1.0, 0.0)), 90.0);
        assert_eq!(vectoyaw(Vec3::new(0.0, -1.0, 0.0)), 270.0);
        assert_eq!(vtos(Vec3::new(1.9, -2.5, 0.0)), "(1 -2 0)");
    }
}
