//! Doors, plats, buttons, trains and other movers (port of
//! `code/game/g_mover.c`).
//!
//! Translating binary movers share the same trajectory and target activation code.

use q3_shared::state::Trace;

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_mover.c statics (`pushed[]`, `pushed_p`).
#[derive(Debug, Default)]
pub struct State {}

use crate::local::MoverState;
use q3_bg::{ET_MOVER, EV_GENERAL_SOUND, bg_evaluate_trajectory};
use q3_shared::{math::Vec3, state::tr_type};

fn start_move(g: &mut Game, imp: &mut dyn GameImport, n: usize, opening: bool, start: i32) {
    let e = &mut g.ents[n];
    let (a, b) = if opening { (e.pos1, e.pos2) } else { (e.pos2, e.pos1) };
    e.mover_state = if opening {
        MoverState::OneToTwo
    } else {
        MoverState::TwoToOne
    };
    let duration = (((b - a).length() * 1000. / e.speed) as i32).max(1);
    let pos = &mut imp.gentity_mut(n).s.pos;
    pos.tr_base = a;
    pos.tr_delta = (b - a) * (1000. / duration as f32);
    pos.tr_type = tr_type::LINEAR_STOP;
    pos.tr_time = start;
    pos.tr_duration = duration;
    e.nextthink = 0;
    let sound = if opening { e.sound1to2 } else { e.sound2to1 };
    if sound != 0 {
        crate::utils::g_add_event(g, imp, n, EV_GENERAL_SOUND, sound);
    }
}

fn parts(g: &Game, master: usize) -> Vec<usize> {
    let mut group = Vec::new();
    let mut next = Some(master);
    while let Some(i) = next {
        group.push(i);
        next = g.ents[i].teamchain;
    }
    group
}

fn start_group(g: &mut Game, imp: &mut dyn GameImport, n: usize, opening: bool, start: i32) {
    for i in parts(g, n) {
        start_move(g, imp, i, opening, start);
    }
}

fn return_to_start(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    start_group(g, imp, n, false, g.level.time);
    Ok(())
}

fn use_mover(
    g: &mut Game,
    imp: &mut dyn GameImport,
    n: usize,
    _other: Option<usize>,
    activator: Option<usize>,
) -> Q3Result<()> {
    let n = g.ents[n].teammaster.unwrap_or(n);
    let e = &mut g.ents[n];
    e.activator = activator;
    match e.mover_state {
        MoverState::Pos1 => {
            if e.classname == "func_door" {
                imp.adjust_area_portal_state(n, true);
            }
            start_group(g, imp, n, true, g.level.time + 50);
        }
        MoverState::Pos2 => {
            if e.wait >= 0. {
                e.nextthink = g.level.time + (1000. * e.wait) as i32;
            }
        }
        moving => {
            let pos = imp.gentity(n).s.pos;
            let elapsed = (g.level.time - pos.tr_time).clamp(0, pos.tr_duration);
            start_group(
                g,
                imp,
                n,
                moving == MoverState::TwoToOne,
                g.level.time - pos.tr_duration + elapsed,
            );
        }
    }
    Ok(())
}

/// A group can push a rider twice in one frame. Undo each step in reverse order.
struct Pushed {
    id: usize,
    origin: Vec3,
    angles: Vec3,
    base: Vec3,
    ground: i32,
    player: Option<(Vec3, i32)>,
}
impl Pushed {
    fn save(imp: &dyn GameImport, id: usize, player: bool) -> Self {
        let e = imp.gentity(id);
        Self {
            id,
            origin: e.r.current_origin,
            angles: e.r.current_angles,
            base: e.s.pos.tr_base,
            ground: e.s.ground_entity_num,
            player: player.then(|| (imp.player_state(id).origin, imp.player_state(id).delta_angles[1])),
        }
    }
    fn restore(self, imp: &mut dyn GameImport) {
        let e = imp.gentity_mut(self.id);
        e.r.current_origin = self.origin;
        e.r.current_angles = self.angles;
        e.s.pos.tr_base = self.base;
        e.s.ground_entity_num = self.ground;
        if let Some((origin, yaw)) = self.player {
            let ps = imp.player_state_mut(self.id);
            ps.origin = origin;
            ps.delta_angles[1] = yaw;
        }
        imp.link_entity(self.id);
    }
}

fn push(
    g: &mut Game,
    imp: &mut dyn GameImport,
    n: usize,
    dest: Vec3,
    angles: Vec3,
    moved: &mut Vec<Pushed>,
) -> Q3Result<Option<usize>> {
    let old = imp.gentity(n).r;
    let delta = dest - old.current_origin;
    let rotation = angles - old.current_angles;
    if delta == Vec3::ZERO && rotation == Vec3::ZERO {
        return Ok(None);
    }
    let (min, max) = if rotation == Vec3::ZERO {
        (old.absmin, old.absmax)
    } else {
        let ext = Vec3([q3_shared::math::radius_from_bounds(old.mins, old.maxs); 3]);
        (old.current_origin - ext, old.current_origin + ext)
    };
    let low = Vec3(std::array::from_fn(|i| min[i] + delta[i].min(0.)));
    let high = Vec3(std::array::from_fn(|i| max[i] + delta[i].max(0.)));
    let candidates = imp.entities_in_box(low, high, q3_shared::MAX_GENTITIES);
    moved.push(Pushed::save(imp, n, false));
    let brush = imp.gentity_mut(n);
    brush.r.current_origin = dest;
    brush.r.current_angles = angles;
    imp.link_entity(n);
    let matrix = q3_shared::math::angles_to_axis(rotation);
    for other in candidates {
        let e = *imp.gentity(other);
        let client = g.ents[other].client.is_some();
        if !client && e.s.e_type != q3_bg::ET_ITEM && !g.ents[other].physics_object {
            continue;
        }
        let origin = if client {
            imp.player_state(other).origin
        } else {
            e.s.pos.tr_base
        };
        let mask = if g.ents[other].clipmask == 0 {
            q3_shared::surfaceflags::MASK_SOLID
        } else {
            g.ents[other].clipmask
        };
        let blocked = |imp: &mut dyn GameImport, p| imp.trace(p, e.r.mins, e.r.maxs, p, other as i32, mask).startsolid;
        let rider = e.s.ground_entity_num == n as i32;
        if !rider && !blocked(imp, origin) {
            continue;
        }
        let rel = origin - dest;
        let rotated = matrix[0] * rel[0] + matrix[1] * rel[1] + matrix[2] * rel[2];
        let offset = if rotation == Vec3::ZERO {
            delta
        } else {
            delta + rotated - rel
        };
        let new = origin + offset;
        if blocked(imp, new) {
            if !blocked(imp, origin) {
                moved.push(Pushed::save(imp, other, client));
                imp.gentity_mut(other).s.ground_entity_num = q3_shared::ENTITYNUM_NONE;
                continue;
            }
            if imp.gentity(n).s.pos.tr_type == tr_type::SINE || imp.gentity(n).s.apos.tr_type == tr_type::SINE {
                crate::combat::g_damage(g, imp, other, Some(n), Some(n), None, None, 99999, 0, q3_bg::MOD_CRUSH)?;
                continue;
            }
            return Ok(Some(other));
        }
        moved.push(Pushed::save(imp, other, client));
        if client {
            let ps = imp.player_state_mut(other);
            ps.origin = new;
            ps.delta_angles[1] = ps.delta_angles[1].wrapping_add(q3_shared::math::angle_to_short(rotation[1]));
        }
        let e = imp.gentity_mut(other);
        e.s.pos.tr_base += offset;
        e.r.current_origin = new;
        if !rider {
            e.s.ground_entity_num = q3_shared::ENTITYNUM_NONE;
        }
        imp.link_entity(other);
    }
    Ok(None)
}

pub fn g_run_mover(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    if g.ents[n].flags & crate::local::FL_TEAMSLAVE != 0 {
        return Ok(());
    }
    let group = parts(g, n);
    let mut moved = Vec::new();
    for &i in &group {
        let s = imp.gentity(i).s;
        if s.pos.tr_type == tr_type::STATIONARY && s.apos.tr_type == tr_type::STATIONARY {
            continue;
        }
        let dest = bg_evaluate_trajectory(&s.pos, g.level.time)?;
        let angles = bg_evaluate_trajectory(&s.apos, g.level.time)?;
        if let Some(other) = push(g, imp, i, dest, angles, &mut moved)? {
            for step in moved.into_iter().rev() {
                step.restore(imp);
            }
            for &part in &group {
                let s = &mut imp.gentity_mut(part).s;
                s.pos.tr_time += g.level.time - g.level.previous_time;
                s.apos.tr_time += g.level.time - g.level.previous_time;
            }
            if g.ents[n].damage > 0 {
                crate::combat::g_damage(
                    g,
                    imp,
                    other,
                    Some(n),
                    Some(n),
                    None,
                    None,
                    g.ents[n].damage,
                    0,
                    q3_bg::MOD_CRUSH,
                )?;
            }
            if g.ents[n].classname == "func_door" && g.ents[n].spawnflags & 4 == 0 {
                use_mover(g, imp, n, None, g.ents[n].activator)?;
            }
            return Ok(());
        }
    }
    for i in group {
        let pos = imp.gentity(i).s.pos;
        if pos.tr_type == tr_type::LINEAR_STOP && g.level.time >= pos.tr_time + pos.tr_duration {
            let opening = g.ents[i].mover_state == MoverState::OneToTwo;
            let dest = if opening { g.ents[i].pos2 } else { g.ents[i].pos1 };
            crate::utils::g_set_origin(imp, i, dest);
            if let Some(reached) = g.ents[i].reached {
                reached(g, imp, i)?;
                continue;
            }
            let e = &mut g.ents[i];
            e.mover_state = if opening { MoverState::Pos2 } else { MoverState::Pos1 };
            let sound = if opening { e.sound_pos2 } else { e.sound_pos1 };
            if sound != 0 {
                crate::utils::g_add_event(g, imp, i, EV_GENERAL_SOUND, sound);
            }
            if opening {
                if i == n && g.ents[i].wait >= 0. {
                    g.ents[i].think = Some(return_to_start);
                    g.ents[i].nextthink = g.level.time + (g.ents[i].wait * 1000.) as i32;
                }
                crate::utils::g_use_targets(g, imp, Some(i), g.ents[n].activator.or(Some(n)))?;
            } else if i == n && g.ents[n].classname == "func_door" {
                imp.adjust_area_portal_state(n, false);
            }
        }
    }
    crate::main::g_run_think(g, imp, n)
}

pub fn touch_door_trigger(g: &mut Game, imp: &mut dyn GameImport, n: usize, other: usize, _: &Trace) -> Q3Result<()> {
    if g.ents[other].client.is_none() {
        return Ok(());
    }
    let mover = g.ents[n].parent.unwrap_or(n);
    let state = g.ents[mover].mover_state;
    let kind = g.ents[mover].classname.as_str();
    if state == MoverState::Pos1
        || kind == "func_door" && state != MoverState::OneToTwo
        || kind == "func_plat" && state == MoverState::Pos2
    {
        use_mover(g, imp, mover, Some(n), Some(other))?;
    }
    Ok(())
}

fn register_brush(g: &Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    let model = g.ents[n]
        .model
        .as_deref()
        .ok_or_else(|| imp.error("mover without brush model"))?;
    imp.set_brush_model(n, model);
    if let Some(name) = g.ents[n].model2.as_deref() {
        let handle = crate::utils::g_model_index(imp, name)?;
        imp.gentity_mut(n).s.modelindex2 = handle;
    }
    let (has_noise, noise) = crate::spawn::g_spawn_string(g, "noise", "");
    if has_noise {
        let sound = crate::utils::g_sound_index(imp, &noise)?;
        imp.gentity_mut(n).s.loop_sound = sound;
    }
    let (lit, light) = crate::spawn::g_spawn_float(g, "light", "100");
    let (colored, color) = crate::spawn::g_spawn_vector(g, "color", "1 1 1");
    if lit || colored {
        imp.gentity_mut(n).s.constant_light = i32::from_le_bytes([
            (color[0] * 255.) as u8,
            (color[1] * 255.) as u8,
            (color[2] * 255.) as u8,
            (light / 4.) as u8,
        ]);
    }
    Ok(())
}

pub fn spawn_binary(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    let door = g.ents[n].classname == "func_door";
    let plat = g.ents[n].classname == "func_plat";
    register_brush(g, imp, n)?;
    let r = imp.gentity(n).r;
    let size = r.maxs - r.mins;
    let (_, lip) = crate::spawn::g_spawn_float(g, "lip", if door || plat { "8" } else { "4" });
    let (has_height, height) = crate::spawn::g_spawn_float(g, "height", "0");
    let e = &mut g.ents[n];
    if e.speed <= 0. {
        e.speed = if door {
            400.
        } else if plat {
            200.
        } else {
            40.
        };
    }
    if e.wait == 0. {
        e.wait = if door { 2. } else { 1. };
    }
    if (door || plat) && e.damage == 0 {
        e.damage = 2;
    }
    let s = &mut imp.gentity_mut(n).s;
    s.e_type = ET_MOVER;
    e.pos1 = s.origin;
    if plat {
        e.pos2 = e.pos1;
        e.pos1[2] -= if has_height { height } else { size[2] - lip };
        s.angles = Vec3::ZERO;
    } else {
        crate::utils::g_set_movedir(&mut s.angles, &mut e.movedir);
        let d = e.movedir;
        e.pos2 = e.pos1 + d * (d[0].abs() * size[0] + d[1].abs() * size[1] + d[2].abs() * size[2] - lip);
        if door && e.spawnflags & 1 != 0 {
            std::mem::swap(&mut e.pos1, &mut e.pos2);
        }
    }
    e.use_ = Some(use_mover);
    e.takedamage = e.health > 0;
    let (start, end) = if door {
        ("sound/movers/doors/dr1_strt.wav", "sound/movers/doors/dr1_end.wav")
    } else if plat {
        ("sound/movers/plats/pt1_strt.wav", "sound/movers/plats/pt1_end.wav")
    } else {
        ("sound/movers/switches/butn2.wav", "")
    };
    e.sound1to2 = crate::utils::g_sound_index(imp, start)?;
    if !end.is_empty() {
        e.sound2to1 = e.sound1to2;
        e.sound_pos1 = crate::utils::g_sound_index(imp, end)?;
        e.sound_pos2 = e.sound_pos1;
    }
    crate::utils::g_set_origin(imp, n, e.pos1);
    imp.gentity_mut(n).r.sv_flags |= q3_shared::game::SVF_USE_CURRENT_ORIGIN;
    imp.link_entity(n);
    if !door && !e.takedamage {
        e.touch = Some(touch_door_trigger);
    }
    if (door || plat) && e.targetname.is_none() && !e.takedamage {
        let mut min = e.pos1 + r.mins;
        let mut max = e.pos1 + r.maxs;
        if door {
            let axis = (0..3).min_by(|&a, &b| size[a].total_cmp(&size[b])).unwrap();
            min[axis] -= 120.;
            max[axis] += 120.;
        } else {
            for axis in 0..2 {
                let mid = (min[axis] + max[axis]) * 0.5;
                min[axis] += 33.;
                max[axis] -= 33.;
                if max[axis] <= min[axis] {
                    min[axis] = mid;
                    max[axis] = mid + 1.;
                }
            }
            max[2] += 8.;
        }
        let trigger = crate::utils::g_spawn(g, imp)?;
        let t = &mut g.ents[trigger];
        t.classname = if door { "door_trigger" } else { "plat_trigger" }.into();
        t.parent = Some(n);
        t.touch = Some(touch_door_trigger);
        let r = &mut imp.gentity_mut(trigger).r;
        r.mins = min;
        r.maxs = max;
        r.contents = q3_shared::surfaceflags::CONTENTS_TRIGGER;
        r.sv_flags = q3_shared::game::SVF_NOCLIENT;
        imp.link_entity(trigger);
    }
    Ok(())
}

pub use spawn_binary as sp_func_button;
pub use spawn_binary as sp_func_door;
pub use spawn_binary as sp_func_plat;

/// `SP_path_corner`.
pub fn sp_path_corner(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.ents[ent].targetname.is_none() {
        crate::utils::g_free_entity(g, imp, ent);
    }
    Ok(())
}

fn train_leg(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    let Some(corner) = g.ents[n].next_train else {
        return Ok(());
    };
    let Some(next) = g.ents[corner].next_train else {
        return Ok(());
    };
    crate::utils::g_use_targets(g, imp, Some(corner), None)?;
    let start = imp.gentity(corner).s.origin;
    let end = imp.gentity(next).s.origin;
    let speed = if g.ents[corner].speed != 0. {
        g.ents[corner].speed
    } else {
        g.ents[n].speed
    };
    let duration = (((end - start).length() * 1000. / speed.max(1.)) as i32).max(1);
    let wait = g.ents[corner].wait;
    let e = imp.gentity_mut(n);
    e.s.pos.tr_duration = duration;
    e.s.pos.tr_time = g.level.time;
    e.s.pos.tr_base = start;
    e.s.pos.tr_delta = (end - start) * (1000. / duration as f32);
    e.s.pos.tr_type = if wait > 0. {
        tr_type::STATIONARY
    } else {
        tr_type::LINEAR_STOP
    };
    e.r.current_origin = start;
    e.s.loop_sound = g.ents[corner].sound_loop;
    imp.link_entity(n);
    let train = &mut g.ents[n];
    train.mover_state = MoverState::OneToTwo;
    train.pos1 = start;
    train.pos2 = end;
    train.next_train = Some(next);
    if wait > 0. {
        train.nextthink = g.level.time + (1000. * wait) as i32;
        train.think = Some(|g, imp, i| {
            let pos = &mut imp.gentity_mut(i).s.pos;
            pos.tr_time = g.level.time;
            pos.tr_type = tr_type::LINEAR_STOP;
            Ok(())
        });
    }
    Ok(())
}

fn setup_train(g: &mut Game, imp: &mut dyn GameImport, n: usize) -> Q3Result<()> {
    let corner = |g: &Game, ent: usize| {
        let name = g.ents[ent].target.as_deref()?;
        g.ents[..g.level.num_entities].iter().position(|e| {
            e.inuse
                && e.classname == "path_corner"
                && e.targetname.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(name))
        })
    };
    let Some(first) = corner(g, n) else {
        imp.print("func_train has no starting path_corner\n");
        return Ok(());
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut cur = first;
    while seen.insert(cur) {
        let Some(next) = corner(g, cur) else {
            imp.print("Incomplete func_train path\n");
            return Ok(());
        };
        g.ents[cur].next_train = Some(next);
        cur = next;
    }
    g.ents[n].next_train = Some(first);
    train_leg(g, imp, n)
}

pub fn sp_func_train(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if g.ents[ent].target.is_none() {
        crate::utils::g_free_entity(g, imp, ent);
        return Ok(());
    }
    sp_func_static(g, imp, ent)?;
    let train = &mut g.ents[ent];
    if train.speed == 0. {
        train.speed = 100.;
    }
    if train.spawnflags & 4 != 0 {
        train.damage = 0;
    } else if train.damage == 0 {
        train.damage = 2;
    }
    train.reached = Some(train_leg);
    train.think = Some(setup_train);
    train.nextthink = g.level.time + crate::local::FRAMETIME;
    Ok(())
}

/// `SP_func_static`.
pub fn sp_func_static(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    register_brush(g, imp, ent)?;
    let origin = imp.gentity(ent).s.origin;
    crate::utils::g_set_origin(imp, ent, origin);
    let e = imp.gentity_mut(ent);
    e.s.e_type = ET_MOVER;
    e.r.sv_flags |= q3_shared::game::SVF_USE_CURRENT_ORIGIN;
    imp.link_entity(ent);
    Ok(())
}

/// `SP_func_rotating`.
pub fn sp_func_rotating(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    sp_func_static(g, imp, ent)?;
    let e = &mut g.ents[ent];
    if e.speed == 0. {
        e.speed = 100.;
    }
    if e.damage == 0 {
        e.damage = 2;
    }
    let axis = if e.spawnflags & 4 != 0 {
        2
    } else if e.spawnflags & 8 != 0 {
        0
    } else {
        1
    };
    let s = &mut imp.gentity_mut(ent).s;
    s.apos.tr_type = tr_type::LINEAR;
    s.apos.tr_delta[axis] = e.speed;
    Ok(())
}

/// `SP_func_bobbing`.
pub fn sp_func_bobbing(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    sp_func_static(g, imp, ent)?;
    let period = crate::spawn::g_spawn_float(g, "speed", "4").1;
    let height = crate::spawn::g_spawn_float(g, "height", "32").1;
    let phase = crate::spawn::g_spawn_float(g, "phase", "0").1;
    let axis = if g.ents[ent].spawnflags & 1 != 0 {
        0
    } else if g.ents[ent].spawnflags & 2 != 0 {
        1
    } else {
        2
    };
    let pos = &mut imp.gentity_mut(ent).s.pos;
    pos.tr_type = tr_type::SINE;
    pos.tr_duration = ((period * 1000.) as i32).max(1);
    pos.tr_time = (pos.tr_duration as f32 * phase) as i32;
    pos.tr_delta[axis] = height;
    Ok(())
}

/// `SP_func_pendulum`.
pub fn sp_func_pendulum(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    sp_func_static(g, imp, ent)?;
    let phase = crate::spawn::g_spawn_float(g, "phase", "0").1;
    let amplitude = crate::spawn::g_spawn_float(g, "speed", "30").1;
    let length = imp.gentity(ent).r.mins[2].abs().max(8.);
    let duration = (1000. * std::f32::consts::TAU * (3. * length / g.cv.g_gravity.value.max(1.)).sqrt()) as i32;
    let s = &mut imp.gentity_mut(ent).s;
    s.apos.tr_base = s.angles;
    s.apos.tr_type = tr_type::SINE;
    s.apos.tr_duration = duration.max(1);
    s.apos.tr_time = (duration as f32 * phase) as i32;
    s.apos.tr_delta[2] = amplitude;
    Ok(())
}
