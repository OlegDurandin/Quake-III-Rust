//! Baseq3 bot lifecycle, world updates, goal selection and user commands.
use crate::game::Game;
use crate::local::{BotSettings, ClientConnected};
use crate::{GameImport, Q3Result};
use q3_bg::*;
use q3_botlib::aas::{SOLID_BBOX, SOLID_BSP, TFL_DEFAULT, entity::BotEntityState};
use q3_botlib::ai::ea::*;
use q3_botlib::ai::movement::{BotInitMove, MFL_ONGROUND};
use q3_shared::math::{Vec3, angle_to_short, angle_vectors, vec_to_angles};
use q3_shared::state::{PlayerState, UserCmd};
use std::collections::BTreeMap;

#[derive(Debug, Default, Clone, Copy)]
struct Brain {
    character: i32,
    movement: i32,
    goal: i32,
    weapons: i32,
    goal_until: i32,
}

#[derive(Debug, Default)]
pub struct State {
    clients: BTreeMap<usize, Brain>,
    next_think: i32,
    initialized: bool,
    ready: bool,
}

fn free_brain(imp: &mut dyn GameImport, b: Brain) {
    if b.character != 0 {
        imp.bot_free_character(b.character);
    }
    if b.goal != 0 {
        imp.bot_free_goal_state(b.goal);
    }
    if b.movement != 0 {
        imp.bot_free_move_state(b.movement);
    }
    if b.weapons != 0 {
        imp.bot_free_weapon_state(b.weapons);
    }
}

pub fn bot_ai_setup_client(
    g: &mut Game,
    imp: &mut dyn GameImport,
    client: usize,
    settings: &BotSettings,
    _restart: bool,
) -> Q3Result<bool> {
    if !g.ai_main.ready {
        return Ok(false);
    }
    let character = imp.bot_load_character(&settings.characterfile, settings.skill);
    if character == 0 {
        return Ok(false);
    }
    let brain = Brain {
        character,
        movement: imp.bot_alloc_move_state(),
        goal: imp.bot_alloc_goal_state(client as i32),
        weapons: imp.bot_alloc_weapon_state(),
        goal_until: 0,
    };
    // CHARACTERISTIC_ITEMWEIGHTS and CHARACTERISTIC_WEAPONWEIGHTS in chars.h.
    let items = imp.characteristic_string(character, 40, 144).unwrap_or_default();
    let weapons = imp.characteristic_string(character, 3, 144).unwrap_or_default();
    if brain.movement == 0
        || brain.goal == 0
        || brain.weapons == 0
        || imp.bot_load_item_weights(brain.goal, &items) != 0
        || imp.bot_load_weapon_weights(brain.weapons, &weapons) != 0
    {
        free_brain(imp, brain);
        return Ok(false);
    }
    g.ai_main.clients.insert(client, brain);
    Ok(true)
}
pub fn bot_ai_shutdown_client(g: &mut Game, imp: &mut dyn GameImport, client: usize, _restart: bool) -> Q3Result<bool> {
    if let Some(b) = g.ai_main.clients.remove(&client) {
        free_brain(imp, b);
    }
    Ok(true)
}

pub fn bot_interbreed_end_match(_g: &mut Game, _imp: &mut dyn GameImport) {}

pub fn bot_ai_load_map(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<bool> {
    if !restart && g.ai_main.ready {
        let checksum = imp.cvar_variable_string("sv_mapChecksum");
        imp.bot_lib_var_set("sv_mapChecksum", &checksum);
        let map = imp.cvar_variable_string("mapname");
        g.ai_main.ready = imp.bot_lib_load_map(Some(&map)) == 0;
    }
    g.ai_main.next_think = 0;
    Ok(g.ai_main.ready)
}

fn update_world(g: &Game, imp: &mut dyn GameImport) {
    for i in 0..g.level.num_entities {
        let e = imp.gentity(i);
        let state =
            (g.ents[i].inuse && e.r.linked != 0 && e.r.sv_flags & q3_shared::game::SVF_NOCLIENT == 0).then(|| {
                BotEntityState {
                    kind: e.s.e_type,
                    flags: e.s.e_flags,
                    origin: e.r.current_origin,
                    angles: e.r.current_angles,
                    old_origin: e.s.origin2,
                    mins: e.r.mins,
                    maxs: e.r.maxs,
                    groundent: e.s.ground_entity_num,
                    solid: if e.r.bmodel != 0 { SOLID_BSP } else { SOLID_BBOX },
                    modelindex: e.s.modelindex,
                    modelindex2: e.s.modelindex2,
                    frame: e.s.frame,
                    event: e.s.event,
                    event_parm: e.s.event_parm,
                    powerups: e.s.powerups,
                    weapon: e.s.weapon,
                    legs_anim: e.s.legs_anim,
                    torso_anim: e.s.torso_anim,
                }
            });
        imp.bot_lib_update_entity(i as i32, state.as_ref());
    }
}

fn inventory(ps: &PlayerState) -> [i32; 256] {
    // Slots are fixed by botfiles/inv.h and the retail fuzzy weight scripts.
    let mut inv = [0; 256];
    inv[1] = ps.stats[STAT_ARMOR];
    inv[29] = ps.stats[STAT_HEALTH];
    for (weapon, slot, ammo) in [
        (WP_GAUNTLET, 4, 0),
        (WP_SHOTGUN, 5, 18),
        (WP_MACHINEGUN, 6, 19),
        (WP_GRENADE_LAUNCHER, 7, 20),
        (WP_ROCKET_LAUNCHER, 8, 23),
        (WP_LIGHTNING, 9, 22),
        (WP_RAILGUN, 10, 24),
        (WP_PLASMAGUN, 11, 21),
        (WP_BFG, 13, 25),
    ] {
        inv[slot] = i32::from(ps.stats[STAT_WEAPONS] & (1 << weapon) != 0);
        if ammo != 0 {
            inv[ammo] = ps.ammo[weapon as usize];
        }
    }
    for (slot, tag) in [
        (35, PW_QUAD),
        (36, PW_BATTLESUIT),
        (37, PW_HASTE),
        (38, PW_INVIS),
        (39, PW_REGEN),
        (40, PW_FLIGHT),
        (45, PW_REDFLAG),
        (46, PW_BLUEFLAG),
    ] {
        inv[slot] = i32::from(ps.powerups[tag as usize] != 0);
    }
    inv
}

fn input_command(input: BotInput, ps: &PlayerState, time: i32) -> UserCmd {
    let a = input.actionflags;
    let mut cmd = UserCmd {
        server_time: time,
        weapon: input.weapon as u8,
        ..Default::default()
    };
    for (action, button) in [
        (ACTION_ATTACK | ACTION_RESPAWN, BUTTON_ATTACK),
        (ACTION_USE, BUTTON_USE_HOLDABLE),
        (ACTION_TALK, BUTTON_TALK),
        (ACTION_GESTURE, BUTTON_GESTURE),
        (ACTION_WALK, BUTTON_WALKING),
        (ACTION_AFFIRMATIVE, BUTTON_AFFIRMATIVE),
        (ACTION_NEGATIVE, BUTTON_NEGATIVE),
        (ACTION_GETFLAG, BUTTON_GETFLAG),
        (ACTION_GUARDBASE, BUTTON_GUARDBASE),
        (ACTION_PATROL, BUTTON_PATROL),
        (ACTION_FOLLOWME, BUTTON_FOLLOWME),
    ] {
        if a & action != 0 {
            cmd.buttons |= button;
        }
    }
    for i in 0..3 {
        cmd.angles[i] = (angle_to_short(input.viewangles[i]) - ps.delta_angles[i]) as i16 as i32;
    }
    let mut angles = input.viewangles;
    angles[2] = 0.;
    if input.dir[2] == 0. {
        angles[0] = 0.;
    }
    let (forward, right, _) = angle_vectors(angles);
    let speed = input.speed * 127. / 400.;
    let axis = |v: f32, pos, neg| {
        (v * speed + 127. * ((a & pos != 0) as i32 - (a & neg != 0) as i32) as f32).clamp(-127., 127.) as i8
    };
    cmd.forwardmove = axis(forward.dot(input.dir), ACTION_MOVEFORWARD, ACTION_MOVEBACK);
    cmd.rightmove = axis(right.dot(input.dir), ACTION_MOVERIGHT, ACTION_MOVELEFT);
    cmd.upmove = axis(
        forward[2].abs() * input.dir[2],
        ACTION_JUMP | ACTION_DELAYEDJUMP | ACTION_MOVEUP,
        ACTION_CROUCH | ACTION_MOVEDOWN,
    );
    cmd
}

fn think(g: &Game, imp: &mut dyn GameImport, ci: usize, brain: &mut Brain, time: i32, dt: f32) {
    let id = ci as i32;
    while imp.bot_get_server_command(ci, 1024).is_some() {}
    let ps = *imp.player_state(ci);
    imp.ea_reset_input(id);
    imp.ea_view(id, ps.viewangles);
    imp.ea_select_weapon(id, ps.weapon);
    if ps.pm_type == PM_DEAD {
        imp.ea_respawn(id);
    }
    if ps.pm_type == PM_NORMAL {
        let mut inv = inventory(&ps);
        let eye = ps.origin + Vec3([0., 0., ps.viewheight as f32]);
        let mut enemy = None;
        let mut nearest = f32::MAX;
        for i in 0..g.level.maxclients {
            if i == ci
                || g.clients[i].pers.connected != ClientConnected::Connected
                || crate::team::on_same_team(g, ci, i)
                || imp.player_state(i).pm_type != PM_NORMAL
            {
                continue;
            }
            let target = imp.player_state(i);
            let point = target.origin + Vec3([0., 0., target.viewheight as f32]);
            let delta = point - eye;
            let dist = delta.length_squared();
            if dist < nearest && imp.trace(eye, Vec3::ZERO, Vec3::ZERO, point, id, MASK_SHOT).entity_num == i as i32 {
                enemy = Some(delta);
                nearest = dist;
            }
        }
        let mut goal = imp.bot_get_top_goal(brain.goal);
        if goal
            .as_ref()
            .is_none_or(|goal| time >= brain.goal_until || imp.bot_touching_goal(ps.origin, goal))
        {
            imp.bot_empty_goal_stack(brain.goal);
            imp.bot_choose_ltg_item(brain.goal, ps.origin, &inv, TFL_DEFAULT);
            goal = imp.bot_get_top_goal(brain.goal);
            brain.goal_until = time + 20000;
        }
        if g.cv.g_gametype.integer == GT_CTF
            && let Some(objective) = crate::ai_team::ctf_goal(g, imp, ci)
        {
            goal = Some(objective);
        }
        if let Some(goal) = goal {
            imp.bot_init_move_state(
                brain.movement,
                &BotInitMove {
                    origin: ps.origin,
                    velocity: ps.velocity,
                    viewoffset: eye - ps.origin,
                    entitynum: id,
                    client: id,
                    thinktime: dt,
                    presencetype: q3_botlib::aasfile::PRESENCE_NORMAL,
                    viewangles: ps.viewangles,
                    or_moveflags: if ps.ground_entity_num != q3_shared::ENTITYNUM_NONE {
                        MFL_ONGROUND
                    } else {
                        0
                    },
                },
            );
            let movement = imp.bot_move_to_goal(brain.movement, Some(&goal), TFL_DEFAULT);
            if movement.failure != 0 {
                brain.goal_until = time;
            }
            if movement.movedir.length_squared() > 0. {
                imp.ea_view(id, vec_to_angles(movement.movedir));
            }
        }
        if let Some(delta) = enemy {
            inv[200] = delta[0].hypot(delta[1]) as i32;
            inv[201] = delta[2] as i32;
            inv[202] = 1;
            let weapon = imp.bot_choose_best_fight_weapon(brain.weapons, &inv);
            if weapon > 0 {
                imp.ea_select_weapon(id, weapon);
            }
            imp.ea_view(id, vec_to_angles(delta));
            if ps.pm_flags & PMF_RESPAWNED == 0 {
                imp.ea_attack(id);
            }
        }
    }
    let input = imp.ea_get_input(id, dt);
    imp.bot_user_command(ci, &input_command(input, &ps, time));
}

pub fn bot_ai_start_frame(g: &mut Game, imp: &mut dyn GameImport, time: i32) -> Q3Result<bool> {
    crate::bot::g_check_bot_spawn(g, imp)?;
    if !g.ai_main.ready || time < g.ai_main.next_think {
        return Ok(true);
    }
    let interval = imp.cvar_variable_integer_value("bot_thinktime").clamp(1, 200);
    g.ai_main.next_think = time + interval;
    imp.bot_lib_start_frame(time as f32 / 1000.);
    if imp.aas_initialized() {
        update_world(g, imp);
        imp.bot_update_entity_items();
        let mut clients = std::mem::take(&mut g.ai_main.clients);
        for (&ci, brain) in &mut clients {
            if g.clients[ci].pers.connected == ClientConnected::Connected {
                think(g, imp, ci, brain, time, interval as f32 / 1000.);
            }
        }
        g.ai_main.clients = clients;
    }
    Ok(true)
}

pub fn bot_ai_setup(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<bool> {
    imp.cvar_register(None, "bot_thinktime", "100", 0);
    if !restart {
        imp.bot_lib_var_set("g_gametype", &g.cv.g_gametype.integer.to_string());
        imp.bot_lib_var_set("maxclients", &g.level.maxclients.to_string());
        imp.bot_lib_var_set("maxentities", &q3_shared::MAX_GENTITIES.to_string());
        g.ai_main.initialized = imp.bot_lib_setup() == 0;
        g.ai_main.ready = g.ai_main.initialized;
    }
    Ok(g.ai_main.ready)
}
pub fn bot_ai_shutdown(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<bool> {
    for (_, brain) in std::mem::take(&mut g.ai_main.clients) {
        free_brain(imp, brain);
    }
    if !restart && g.ai_main.initialized {
        imp.bot_lib_shutdown();
        g.ai_main.initialized = false;
        g.ai_main.ready = false;
    }
    Ok(true)
}
