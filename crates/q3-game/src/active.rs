//! Per-frame client logic (port of `code/game/g_active.c`).
//!
//! Retail baseq3 build: the `MISSIONPACK` branches (persistant powerups,
//! ammo regen, kamikaze, portal, invulnerability) are not ported.
//!
//! `client->ps` lives in the server ([`GameImport::player_state_mut`]);
//! functions that run `Pmove` copy it out, move, and write it back before
//! any other import call.

// C-faithful index loops over level.clients / entity slots.
#![allow(clippy::needless_range_loop)]

use q3_bg::*;
use q3_shared::game::{SVF_BOT, SVF_NOTSINGLECLIENT};
use q3_shared::math::Vec3;
use q3_shared::state::{PlayerState, Trace, UserCmd};
use q3_shared::surfaceflags::{CONTENTS_BODY, CONTENTS_BOTCLIP, CONTENTS_LAVA, CONTENTS_SLIME, CONTENTS_TRIGGER};
use q3_shared::{MAX_GENTITIES, MAX_POWERUPS, MAX_PS_EVENTS};

use crate::game::Game;
use crate::q_math::vec_to_angles;
use crate::local::{ClientConnected, DAMAGE_NO_ARMOR, FL_FORCE_GESTURE, FL_GODMODE, SpectatorState};
use crate::{GameImport, Q3Result};

/// g_active.c statics (none).
#[derive(Debug, Default)]
pub struct State {}

/// The collision world `Pmove` runs against (`pm.trace = trap_Trace`,
/// `pm.pointcontents = trap_PointContents`).
struct World<'a>(&'a mut dyn GameImport);

impl q3_bg::PmoveEnv for World<'_> {
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, pass: i32, mask: i32) -> Trace {
        self.0.trace(start, mins, maxs, end, pass, mask)
    }

    fn point_contents(&mut self, point: Vec3, pass: i32) -> i32 {
        self.0.point_contents(point, pass)
    }
}

/// `P_DamageFeedback`: called just before a snapshot is sent to the given
/// player. Totals up all damage and generates both the `playerState_t`
/// damage values to that client for pain blends and kicks, and global pain
/// sound events for all clients.
pub fn p_damage_feedback(g: &mut Game, imp: &mut dyn GameImport, player: usize) {
    let Some(c) = g.ents[player].client else {
        return;
    };
    if imp.player_state(c).pm_type == PM_DEAD {
        return;
    }

    // total points of damage shot at the player this frame
    let mut count = g.clients[c].damage_blood + g.clients[c].damage_armor;
    if count == 0 {
        return; // didn't take any damage
    }
    if count > 255 {
        count = 255;
    }

    // send the information to the client

    // world damage (falling, slime, etc) uses a special code to make the
    // blend blob centered instead of positional
    if g.clients[c].damage_from_world {
        let ps = imp.player_state_mut(c);
        ps.damage_pitch = 255;
        ps.damage_yaw = 255;
        g.clients[c].damage_from_world = false;
    } else {
        let angles = vec_to_angles(g.clients[c].damage_from);
        let ps = imp.player_state_mut(c);
        ps.damage_pitch = (angles[0] / 360.0 * 256.0) as i32;
        ps.damage_yaw = (angles[1] / 360.0 * 256.0) as i32;
    }

    // play an appropriate pain sound
    if g.level.time > g.ents[player].pain_debounce_time && g.ents[player].flags & FL_GODMODE == 0 {
        g.ents[player].pain_debounce_time = g.level.time + 700;
        let health = g.ents[player].health;
        crate::utils::g_add_event(g, imp, player, EV_PAIN, health);
        imp.player_state_mut(c).damage_event += 1;
    }

    imp.player_state_mut(c).damage_count = count;

    // clear totals
    let cl = &mut g.clients[c];
    cl.damage_blood = 0;
    cl.damage_armor = 0;
    cl.damage_knockback = 0;
}

/// `P_WorldEffects`: check for lava / slime contents and drowning.
///
/// ioq3 fix: no gurp / drown sound here, the cgame already plays it for
/// the `EV_PAIN` an underwater player gets, so retail played it twice.
pub fn p_world_effects(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    if g.clients[c].noclip {
        g.clients[c].air_out_time = g.level.time + 12000; // don't need air
        return Ok(());
    }

    let waterlevel = g.ents[ent].waterlevel;
    let envirosuit = imp.player_state(c).powerups[PW_BATTLESUIT as usize] > g.level.time;

    // check for drowning
    if waterlevel == 3 {
        // envirosuit give air
        if envirosuit {
            g.clients[c].air_out_time = g.level.time + 10000;
        }

        // if out of air, start drowning
        if g.clients[c].air_out_time < g.level.time {
            // drown!
            g.clients[c].air_out_time += 1000;
            if g.ents[ent].health > 0 {
                // take more damage the longer underwater
                g.ents[ent].damage += 2;
                if g.ents[ent].damage > 15 {
                    g.ents[ent].damage = 15;
                }

                // don't play a normal pain sound
                g.ents[ent].pain_debounce_time = g.level.time + 200;

                let damage = g.ents[ent].damage;
                crate::combat::g_damage(g, imp, ent, None, None, None, None, damage, DAMAGE_NO_ARMOR, MOD_WATER)?;
            }
        }
    } else {
        g.clients[c].air_out_time = g.level.time + 12000;
        g.ents[ent].damage = 2;
    }

    // check for sizzle damage (move to pmove?)
    let watertype = g.ents[ent].watertype;
    if waterlevel != 0
        && watertype & (CONTENTS_LAVA | CONTENTS_SLIME) != 0
        && g.ents[ent].health > 0
        && g.ents[ent].pain_debounce_time <= g.level.time
    {
        if envirosuit {
            crate::utils::g_add_event(g, imp, ent, EV_POWERUP_BATTLESUIT, 0);
        } else {
            if watertype & CONTENTS_LAVA != 0 {
                crate::combat::g_damage(g, imp, ent, None, None, None, None, 30 * waterlevel, 0, MOD_LAVA)?;
            }
            if watertype & CONTENTS_SLIME != 0 {
                crate::combat::g_damage(g, imp, ent, None, None, None, None, 10 * waterlevel, 0, MOD_SLIME)?;
            }
        }
    }
    Ok(())
}

/// `G_SetClientSound`.
pub fn g_set_client_sound(g: &mut Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else {
        return;
    };
    let e = &g.ents[ent];
    imp.player_state_mut(c).loop_sound =
        if e.waterlevel != 0 && e.watertype & (CONTENTS_LAVA | CONTENTS_SLIME) != 0 {
            g.level.snd_fry
        } else {
            0
        };
}

//==============================================================

/// `ClientImpacts`: run the touch functions of the entities `Pmove` ran
/// into (`touchents`), each once.
pub fn client_impacts(g: &mut Game, imp: &mut dyn GameImport, ent: usize, touchents: &[i32]) -> Q3Result<()> {
    let trace = Trace::default();
    for (i, &num) in touchents.iter().enumerate() {
        if touchents[..i].contains(&num) {
            continue; // duplicated
        }
        let other = num as usize;

        if imp.gentity(ent).r.sv_flags & SVF_BOT != 0
            && let Some(touch) = g.ents[ent].touch
        {
            touch(g, imp, ent, other, &trace)?;
        }

        let Some(touch) = g.ents[other].touch else {
            continue;
        };
        touch(g, imp, other, ent, &trace)?;
    }
    Ok(())
}

/// `G_TouchTriggers`: find all trigger entities that `ent`'s current
/// position touches. Spectators will only interact with teleporters.
pub fn g_touch_triggers(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    const RANGE: Vec3 = Vec3([40., 40., 52.]);

    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };

    // dead clients don't activate triggers!
    if imp.player_state(c).stats[STAT_HEALTH] <= 0 {
        return Ok(());
    }

    let origin = imp.player_state(c).origin;
    let touch = imp.entities_in_box(origin - RANGE, origin + RANGE, MAX_GENTITIES);

    // can't use ent->absmin, because that has a one unit pad
    let mins = origin + imp.gentity(ent).r.mins;
    let maxs = origin + imp.gentity(ent).r.maxs;

    for hit in touch {
        if g.ents[hit].touch.is_none() && g.ents[ent].touch.is_none() {
            continue;
        }
        if imp.gentity(hit).r.contents & CONTENTS_TRIGGER == 0 {
            continue;
        }

        // ignore most entities if a spectator
        if g.clients[c].sess.session_team == TEAM_SPECTATOR {
            // this is ugly but adding a new ET_? type will most likely cause
            // network incompatibilities
            let door_trigger = g.ents[hit]
                .touch
                .is_some_and(|t| std::ptr::fn_addr_eq(t, crate::mover::touch_door_trigger as crate::local::TouchFn));
            if imp.gentity(hit).s.e_type != ET_TELEPORT_TRIGGER && !door_trigger {
                continue;
            }
        }

        // use separate code for determining if an item is picked up so you
        // don't have to actually contact its bounding box
        if imp.gentity(hit).s.e_type == ET_ITEM {
            let ps = *imp.player_state(c);
            let s = imp.gentity(hit).s;
            if !bg_player_touches_item(&ps, &s, g.level.time)? {
                continue;
            }
        } else if !imp.entity_contact(mins, maxs, hit) {
            continue;
        }

        let trace = Trace::default();

        if let Some(touch) = g.ents[hit].touch {
            touch(g, imp, hit, ent, &trace)?;
        }

        if imp.gentity(ent).r.sv_flags & SVF_BOT != 0
            && let Some(touch) = g.ents[ent].touch
        {
            touch(g, imp, ent, hit, &trace)?;
        }
    }

    // if we didn't touch a jump pad this pmove frame
    let ps = imp.player_state_mut(c);
    if ps.jumppad_frame != ps.pmove_framecount {
        ps.jumppad_frame = 0;
        ps.jumppad_ent = 0;
    }
    Ok(())
}

/// `SpectatorThink`.
///
/// ioq3 fix: a follow spectator whose `PMF_FOLLOW` view was not set up
/// yet moves freely, a free spectator with noclip uses `PM_NOCLIP`, and
/// scoreboard spectators are frozen (`PM_FREEZE`).
pub fn spectator_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize, ucmd: &UserCmd) -> Q3Result<()> {
    let c = g.ents[ent].client.unwrap_or(ent);

    let following = imp.player_state(c).pm_flags & PMF_FOLLOW != 0;
    if g.clients[c].sess.spectator_state != SpectatorState::Follow || !following {
        let mut ps = *imp.player_state(c);
        ps.pm_type = if g.clients[c].sess.spectator_state == SpectatorState::Free {
            if g.clients[c].noclip { PM_NOCLIP } else { PM_SPECTATOR }
        } else {
            PM_FREEZE
        };
        ps.speed = 400; // faster than normal

        // set up for pmove
        let mut pm = Pmove::new(&mut ps);
        pm.cmd = *ucmd;
        pm.tracemask = MASK_PLAYERSOLID & !CONTENTS_BODY; // spectators can fly through bodies

        // perform a pmove
        pmove(&mut pm, &mut World(imp));
        *imp.player_state_mut(c) = ps;

        // save results of pmove
        imp.gentity_mut(ent).s.origin = ps.origin;

        g_touch_triggers(g, imp, ent)?;
        imp.unlink_entity(ent);
    }

    let cl = &mut g.clients[c];
    cl.oldbuttons = cl.buttons;
    cl.buttons = ucmd.buttons;

    // attack button cycles through spectators
    if cl.buttons & BUTTON_ATTACK != 0 && cl.oldbuttons & BUTTON_ATTACK == 0 {
        crate::cmds::cmd_follow_cycle_f(g, imp, ent, 1)?;
    }
    Ok(())
}

/// `ClientInactivityTimer`: false if the client is dropped.
pub fn client_inactivity_timer(g: &mut Game, imp: &mut dyn GameImport, client: usize) -> bool {
    let time = g.level.time;
    let inactivity = g.cv.g_inactivity.integer;
    let cl = &mut g.clients[client];
    if inactivity == 0 {
        // give everyone some time, so if the operator sets g_inactivity
        // during gameplay, everyone isn't kicked
        cl.inactivity_time = time + 60 * 1000;
        cl.inactivity_warning = false;
    } else if cl.pers.cmd.forwardmove != 0
        || cl.pers.cmd.rightmove != 0
        || cl.pers.cmd.upmove != 0
        || cl.pers.cmd.buttons & BUTTON_ATTACK != 0
    {
        cl.inactivity_time = time + inactivity * 1000;
        cl.inactivity_warning = false;
    } else if !cl.pers.local_client {
        if time > cl.inactivity_time {
            // the drop runs after this export returns (see GameImport)
            imp.drop_client(client, "Dropped due to inactivity");
            return false;
        }
        if time > cl.inactivity_time - 10000 && !cl.inactivity_warning {
            cl.inactivity_warning = true;
            imp.send_server_command(Some(client), "cp \"Ten seconds until inactivity drop!\n\"");
        }
    }
    true
}

/// `ClientTimerActions`: actions that happen once a second.
pub fn client_timer_actions(g: &mut Game, imp: &mut dyn GameImport, ent: usize, msec: i32) {
    let Some(c) = g.ents[ent].client else {
        return;
    };
    g.clients[c].time_residual += msec;

    while g.clients[c].time_residual >= 1000 {
        g.clients[c].time_residual -= 1000;

        let ps = *imp.player_state(c);
        let max_health = ps.stats[STAT_MAX_HEALTH];

        // regenerate
        if ps.powerups[PW_REGEN as usize] != 0 {
            if g.ents[ent].health < max_health {
                g.ents[ent].health += 15;
                if g.ents[ent].health as f32 > max_health as f32 * 1.1 {
                    g.ents[ent].health = (max_health as f32 * 1.1) as i32;
                }
                crate::utils::g_add_event(g, imp, ent, EV_POWERUP_REGEN, 0);
            } else if g.ents[ent].health < max_health * 2 {
                g.ents[ent].health += 5;
                if g.ents[ent].health > max_health * 2 {
                    g.ents[ent].health = max_health * 2;
                }
                crate::utils::g_add_event(g, imp, ent, EV_POWERUP_REGEN, 0);
            }
        } else {
            // count down health when over max
            if g.ents[ent].health > max_health {
                g.ents[ent].health -= 1;
            }
        }

        // count down armor when over max
        let ps = imp.player_state_mut(c);
        if ps.stats[STAT_ARMOR] > ps.stats[STAT_MAX_HEALTH] {
            ps.stats[STAT_ARMOR] -= 1;
        }
    }
}

/// `ClientIntermissionThink`.
pub fn client_intermission_think(g: &mut Game, imp: &mut dyn GameImport, client: usize) {
    let ps = imp.player_state_mut(client);
    ps.e_flags &= !EF_TALK;
    ps.e_flags &= !EF_FIRING;

    // the level will exit when everyone wants to or after timeouts

    // swap and latch button actions
    let cl = &mut g.clients[client];
    cl.oldbuttons = cl.buttons;
    cl.buttons = cl.pers.cmd.buttons;
    if cl.buttons & (BUTTON_ATTACK | BUTTON_USE_HOLDABLE) & (cl.oldbuttons ^ cl.buttons) != 0 {
        // this used to be an ^1 but once a player says ready, it should stick
        cl.ready_to_exit = true;
    }
}

/// `ClientEvents`: events will be passed on to the clients for
/// presentation, but any server game effects are handled here.
pub fn client_events(g: &mut Game, imp: &mut dyn GameImport, ent: usize, mut old_event_sequence: i32) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };

    let event_sequence = imp.player_state(c).event_sequence;
    if old_event_sequence < event_sequence - MAX_PS_EVENTS as i32 {
        old_event_sequence = event_sequence - MAX_PS_EVENTS as i32;
    }
    for i in old_event_sequence..event_sequence {
        let event = imp.player_state(c).events[(i & (MAX_PS_EVENTS as i32 - 1)) as usize];

        match event {
            EV_FALL_MEDIUM | EV_FALL_FAR => {
                if imp.gentity(ent).s.e_type != ET_PLAYER {
                    continue; // not in the player model
                }
                if g.cv.g_dmflags.integer & DF_NO_FALLING != 0 {
                    continue;
                }
                let damage = if event == EV_FALL_FAR { 10 } else { 5 };
                g.ents[ent].pain_debounce_time = g.level.time + 200; // no normal pain sound
                crate::combat::g_damage(g, imp, ent, None, None, None, None, damage, 0, MOD_FALLING)?;
            }

            EV_FIRE_WEAPON => crate::weapon::fire_weapon(g, imp, ent)?,

            EV_USE_ITEM1 => {
                // teleporter
                // drop flags in CTF
                let powerups = imp.player_state(c).powerups;
                let flag = [PW_REDFLAG, PW_BLUEFLAG, PW_NEUTRALFLAG]
                    .into_iter()
                    .find(|&pw| powerups[pw as usize] != 0);
                if let Some(j) = flag
                    && let Some(item) = bg_find_item_for_powerup(j)
                {
                    let drop = crate::items::drop_item(g, imp, ent, item, 0.)?;
                    // decide how many seconds it has left
                    let left = (powerups[j as usize] - g.level.time) / 1000;
                    g.ents[drop].count = left.max(1);
                    imp.player_state_mut(c).powerups[j as usize] = 0;
                }

                let origin = imp.player_state(c).origin;
                let (_, origin, angles) = crate::client::select_spawn_point(g, imp, origin)?;
                crate::misc::teleport_player(g, imp, ent, origin, angles)?;
            }

            EV_USE_ITEM2 => {
                // medkit
                g.ents[ent].health = imp.player_state(c).stats[STAT_MAX_HEALTH] + 25;
            }

            _ => {}
        }
    }
    Ok(())
}

/// `SendPendingPredictableEvents`: if there are predictable events the
/// client has not been sent as an entity event yet, send the next one to
/// everyone else in a temporary entity.
pub fn send_pending_predictable_events(g: &mut Game, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
    let mut ps = *imp.player_state(client);
    // if there are still events pending
    if ps.entity_event_sequence < ps.event_sequence {
        // create a temporary entity for this event which is sent to
        // everyone except the client who generated the event
        let seq = (ps.entity_event_sequence & (MAX_PS_EVENTS as i32 - 1)) as usize;
        let event = ps.events[seq] | ((ps.entity_event_sequence & 3) << 8);
        // set external event to zero before calling
        // BG_PlayerStateToEntityState
        let ext_event = ps.external_event;
        ps.external_event = 0;
        // create temporary entity for event
        let t = crate::utils::g_temp_entity(g, imp, ps.origin, event)?;
        let te = imp.gentity_mut(t);
        let number = te.s.number;
        bg_player_state_to_entity_state(&mut ps, &mut te.s, true);
        te.s.number = number;
        te.s.e_type = ET_EVENTS + event;
        te.s.e_flags |= EF_PLAYER_EVENT;
        te.s.other_entity_num = ps.client_num;
        // send to everyone except the client who generated the event
        te.r.sv_flags |= SVF_NOTSINGLECLIENT;
        te.r.single_client = ps.client_num;
        // set back external event
        ps.external_event = ext_event;
        *imp.player_state_mut(client) = ps;
    }
    Ok(())
}

/// `BG_PlayerStateToEntityState` or, with `g_smoothClients`,
/// `BG_PlayerStateToEntityStateExtraPolate` of client `c` into entity
/// `ent`'s state (the shared tail of `ClientThink_real` and
/// `ClientEndFrame`).
fn player_state_to_entity_state(g: &Game, imp: &mut dyn GameImport, ent: usize, c: usize) {
    let smooth = g.cv.g_smooth_clients.integer != 0;
    let shared = imp.shared_mut();
    let ps = &mut shared.clients[c];
    let s = &mut shared.entities[ent].s;
    if smooth {
        let time = ps.command_time;
        bg_player_state_to_entity_state_extrapolate(ps, s, time, true);
    } else {
        bg_player_state_to_entity_state(ps, s, true);
    }
}

/// `ClientThink_real`: this will be called once for each client frame,
/// which will usually be a couple times for each server frame on fast
/// clients. If `g_synchronousClients 1` is set, this will be called
/// exactly once for each server frame, which makes for smooth demo
/// recording.
pub fn client_think_real(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };

    // don't think if the client is not yet connected (and thus not yet
    // spawned in)
    if g.clients[c].pers.connected != ClientConnected::Connected {
        return Ok(());
    }

    // sanity check the command time to prevent speedup cheating
    let time = g.level.time;
    {
        let ucmd = &mut g.clients[c].pers.cmd;
        if ucmd.server_time > time + 200 {
            ucmd.server_time = time + 200;
        }
        if ucmd.server_time < time - 1000 {
            ucmd.server_time = time - 1000;
        }
    }

    let mut msec = g.clients[c].pers.cmd.server_time - imp.player_state(c).command_time;
    // following others may result in bad times, but we still want to check
    // for follow toggles
    if msec < 1 && g.clients[c].sess.spectator_state != SpectatorState::Follow {
        return Ok(());
    }
    if msec > 200 {
        msec = 200;
    }

    // ioq3 fix: update the cvar after clamping it, or pmove_msec stays
    // out of range until the next G_UpdateCvars
    if g.cv.pmove_msec.integer < 8 {
        imp.cvar_set("pmove_msec", "8");
        imp.cvar_update(&mut g.cv.pmove_msec);
    } else if g.cv.pmove_msec.integer > 33 {
        imp.cvar_set("pmove_msec", "33");
        imp.cvar_update(&mut g.cv.pmove_msec);
    }

    if g.cv.pmove_fixed.integer != 0 || g.clients[c].pers.pmove_fixed {
        let pm_msec = g.cv.pmove_msec.integer;
        let ucmd = &mut g.clients[c].pers.cmd;
        ucmd.server_time = ((ucmd.server_time + pm_msec - 1) / pm_msec) * pm_msec;
    }

    // check for exiting intermission
    if g.level.intermissiontime != 0 {
        client_intermission_think(g, imp, c);
        return Ok(());
    }

    // spectators don't do much
    if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        if g.clients[c].sess.spectator_state == SpectatorState::Scoreboard {
            return Ok(());
        }
        let ucmd = g.clients[c].pers.cmd;
        return spectator_think(g, imp, ent, &ucmd);
    }

    // check for inactivity timer, but never drop the local client of a
    // non-dedicated server
    if !client_inactivity_timer(g, imp, c) {
        return Ok(());
    }

    // clear the rewards if time
    {
        let noclip = g.clients[c].noclip;
        let reward_time = g.clients[c].reward_time;
        let ps = imp.player_state_mut(c);
        if time > reward_time {
            ps.e_flags &= !(EF_AWARD_IMPRESSIVE
                | EF_AWARD_EXCELLENT
                | EF_AWARD_GAUNTLET
                | EF_AWARD_ASSIST
                | EF_AWARD_DEFEND
                | EF_AWARD_CAP);
        }

        ps.pm_type = if noclip {
            PM_NOCLIP
        } else if ps.stats[STAT_HEALTH] <= 0 {
            PM_DEAD
        } else {
            PM_NORMAL
        };

        ps.gravity = g.cv.g_gravity.value as i32;

        // set speed
        ps.speed = g.cv.g_speed.value as i32;
        if ps.powerups[PW_HASTE as usize] != 0 {
            ps.speed = (ps.speed as f32 * 1.3) as i32;
        }
    }

    // Let go of the hook if we aren't firing
    if imp.player_state(c).weapon == WP_GRAPPLING_HOOK
        && g.clients[c].pers.cmd.buttons & BUTTON_ATTACK == 0
        && let Some(hook) = g.clients[c].hook
    {
        crate::weapon::weapon_hook_free(g, imp, hook)?;
    }

    // set up for pmove
    let old_event_sequence = imp.player_state(c).event_sequence;

    // check for the hit-scan gauntlet, don't let the action go through as
    // an attack unless it actually hits something
    let mut gauntlet_hit = false;
    {
        let ps = imp.player_state(c);
        let buttons = g.clients[c].pers.cmd.buttons;
        if ps.weapon == WP_GAUNTLET
            && buttons & BUTTON_TALK == 0
            && buttons & BUTTON_ATTACK != 0
            && ps.weapon_time <= 0
        {
            gauntlet_hit = crate::weapon::check_gauntlet_attack(g, imp, ent)?;
        }
    }

    if g.ents[ent].flags & FL_FORCE_GESTURE != 0 {
        g.ents[ent].flags &= !FL_FORCE_GESTURE;
        g.clients[c].pers.cmd.buttons |= BUTTON_GESTURE;
    }

    let ucmd = g.clients[c].pers.cmd;
    let mut ps = *imp.player_state(c);
    let mut pm = Pmove::new(&mut ps);
    pm.gauntlet_hit = gauntlet_hit;
    pm.cmd = ucmd;
    pm.tracemask = if pm.ps.pm_type == PM_DEAD {
        MASK_PLAYERSOLID & !CONTENTS_BODY
    } else if imp.gentity(ent).r.sv_flags & SVF_BOT != 0 {
        MASK_PLAYERSOLID | CONTENTS_BOTCLIP
    } else {
        MASK_PLAYERSOLID
    };
    pm.debug_level = g.cv.g_debug_move.integer;
    pm.no_footsteps = g.cv.g_dmflags.integer & DF_NO_FOOTSTEPS > 0;
    pm.pmove_fixed = g.cv.pmove_fixed.integer != 0 || g.clients[c].pers.pmove_fixed;
    pm.pmove_msec = g.cv.pmove_msec.integer;

    g.clients[c].old_origin = pm.ps.origin;

    pmove(&mut pm, &mut World(imp));
    let (pm_mins, pm_maxs, waterlevel, watertype) = (pm.mins, pm.maxs, pm.waterlevel, pm.watertype);
    let touchents: Vec<i32> = pm.touched().to_vec();
    *imp.player_state_mut(c) = ps;

    // save results of pmove
    if imp.player_state(c).event_sequence != old_event_sequence {
        g.ents[ent].event_time = g.level.time;
    }
    player_state_to_entity_state(g, imp, ent, c);
    send_pending_predictable_events(g, imp, c)?;

    if imp.player_state(c).e_flags & EF_FIRING == 0 {
        g.clients[c].fire_held = false; // for grapple
    }

    // use the snapped origin for linking so it matches client predicted
    // versions
    {
        let e = imp.gentity_mut(ent);
        e.r.current_origin = e.s.pos.tr_base;
        e.r.mins = pm_mins;
        e.r.maxs = pm_maxs;
    }
    g.ents[ent].waterlevel = waterlevel;
    g.ents[ent].watertype = watertype;

    // execute client events
    client_events(g, imp, ent, old_event_sequence)?;

    // link entity now, after any personal teleporters have been used
    imp.link_entity(ent);
    if !g.clients[c].noclip {
        g_touch_triggers(g, imp, ent)?;
    }

    // NOTE: now copy the exact origin over otherwise clients can be snapped
    // into solid
    let origin = imp.player_state(c).origin;
    imp.gentity_mut(ent).r.current_origin = origin;

    // test for solid areas in the AAS file
    crate::ai_main::bot_test_aas(g, imp, origin);

    // touch other objects
    client_impacts(g, imp, ent, &touchents)?;

    // save results of triggers and client events
    if imp.player_state(c).event_sequence != old_event_sequence {
        g.ents[ent].event_time = g.level.time;
    }

    // swap and latch button actions
    {
        let cl = &mut g.clients[c];
        cl.oldbuttons = cl.buttons;
        cl.buttons = ucmd.buttons;
        cl.latched_buttons |= cl.buttons & !cl.oldbuttons;
    }

    // check for respawning
    if imp.player_state(c).stats[STAT_HEALTH] <= 0 {
        // wait for the attack button to be pressed
        let respawn_time = g.clients[c].respawn_time;
        if g.level.time > respawn_time {
            // forcerespawn is to prevent users from waiting out powerups
            let force = g.cv.g_forcerespawn.integer;
            if force > 0 && (g.level.time - respawn_time) > force * 1000 {
                return crate::client::respawn(g, imp, ent);
            }

            // pressing attack or use is the normal respawn method
            if ucmd.buttons & (BUTTON_ATTACK | BUTTON_USE_HOLDABLE) != 0 {
                crate::client::respawn(g, imp, ent)?;
            }
        }
        return Ok(());
    }

    // perform once-a-second actions
    client_timer_actions(g, imp, ent, msec);
    Ok(())
}

/// `ClientThink`: a new command has arrived from the client.
pub fn client_think(g: &mut Game, imp: &mut dyn GameImport, client_num: usize) -> Q3Result<()> {
    let ent = client_num;
    g.clients[client_num].pers.cmd = imp.get_usercmd(client_num);

    // mark the time we got info, so we can display the phone jack if they
    // don't get any for a while
    g.clients[client_num].last_cmd_time = g.level.time;

    if imp.gentity(ent).r.sv_flags & SVF_BOT == 0 && g.cv.g_synchronous_clients.integer == 0 {
        client_think_real(g, imp, ent)?;
    }
    Ok(())
}

/// `G_RunClient`.
pub fn g_run_client(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    if imp.gentity(ent).r.sv_flags & SVF_BOT == 0 && g.cv.g_synchronous_clients.integer == 0 {
        return Ok(());
    }
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };
    g.clients[c].pers.cmd.server_time = g.level.time;
    client_think_real(g, imp, ent)
}

/// `SpectatorClientEndFrame`.
///
/// ioq3 fix: a follower whose target went away is only reset (and
/// `ClientBegin` run) while it actually shows a followed view
/// (`PMF_FOLLOW`); dedicated `follow1` / `follow2` cameras stay in follow
/// mode.
pub fn spectator_client_end_frame(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };

    // if we are doing a chase cam or a remote view, grab the latest info
    if g.clients[c].sess.spectator_state == SpectatorState::Follow {
        let mut client_num = g.clients[c].sess.spectator_client;

        // team follow1 and team follow2 go to whatever clients are playing
        if client_num == -1 {
            client_num = g.level.follow1;
        } else if client_num == -2 {
            client_num = g.level.follow2;
        }
        if client_num >= 0 {
            let cl = client_num as usize;
            if g.clients[cl].pers.connected == ClientConnected::Connected
                && g.clients[cl].sess.session_team != TEAM_SPECTATOR
            {
                let followed: PlayerState = *imp.player_state(cl);
                let own = imp.player_state(c).e_flags;
                let flags = (followed.e_flags & !(EF_VOTED | EF_TEAMVOTED)) | (own & (EF_VOTED | EF_TEAMVOTED));
                let ps = imp.player_state_mut(c);
                *ps = followed;
                ps.pm_flags |= PMF_FOLLOW;
                ps.e_flags = flags;
                return Ok(());
            }

            if imp.player_state(c).pm_flags & PMF_FOLLOW != 0 {
                // drop them to free spectators unless they are dedicated
                // camera followers
                if g.clients[c].sess.spectator_client >= 0 {
                    g.clients[c].sess.spectator_state = SpectatorState::Free;
                }
                crate::client::client_begin(g, imp, c)?;
            }
        }
    }

    let scoreboard = g.clients[c].sess.spectator_state == SpectatorState::Scoreboard;
    let ps = imp.player_state_mut(c);
    if scoreboard {
        ps.pm_flags |= PMF_SCOREBOARD;
    } else {
        ps.pm_flags &= !PMF_SCOREBOARD;
    }
    Ok(())
}

/// `ClientEndFrame`: called at the end of each server frame for each
/// connected client. A fast client will have multiple `ClientThink` for
/// each `ClientEndFrame`, while a slow client may have multiple
/// `ClientEndFrame` between `ClientThink`.
///
/// ioq3 fix: `EF_CONNECTION` goes into `ps.eFlags` (C set it in `ent->s`,
/// which the `BG_PlayerStateToEntityState` right after overwrote, so the
/// flag never reached anyone).
pub fn client_end_frame(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(c) = g.ents[ent].client else {
        return Ok(());
    };

    if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        return spectator_client_end_frame(g, imp, ent);
    }

    // turn off any expired powerups
    {
        let time = g.level.time;
        let ps = imp.player_state_mut(c);
        for p in ps.powerups.iter_mut().take(MAX_POWERUPS) {
            if *p < time {
                *p = 0;
            }
        }
    }

    // If the end of unit layout is displayed, don't give the player any
    // normal movement attributes
    if g.level.intermissiontime != 0 {
        return Ok(());
    }

    // burn from lava, etc
    p_world_effects(g, imp, ent)?;

    // apply all the damage taken this frame
    p_damage_feedback(g, imp, ent);

    // add the EF_CONNECTION flag if we haven't gotten commands recently
    let lagged = g.level.time - g.clients[c].last_cmd_time > 1000;
    let health = g.ents[ent].health;
    {
        let ps = imp.player_state_mut(c);
        if lagged {
            ps.e_flags |= EF_CONNECTION;
        } else {
            ps.e_flags &= !EF_CONNECTION;
        }
        ps.stats[STAT_HEALTH] = health; // FIXME: get rid of ent->health...
    }

    g_set_client_sound(g, imp, ent);

    // set the latest infor
    player_state_to_entity_state(g, imp, ent, c);
    send_pending_predictable_events(g, imp, c)
}
