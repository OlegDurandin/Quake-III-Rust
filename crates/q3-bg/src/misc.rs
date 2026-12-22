//! Stateless helpers shared by both games (`bg_misc.c`).

use crate::items::GItem;
use crate::*;
use q3_common::{ComError, Q3Result};
use q3_shared::math::{PITCH, Vec3, YAW, angle_normalize_180_vm, vec_to_angles_vm};
use q3_shared::state::{EntityState, PlayerState, Trajectory, tr_type};
use q3_shared::{MAX_POWERUPS, MAX_PS_EVENTS};

/// `BG_FindItemForPowerup`. Also matches team and persistant powerups.
pub fn bg_find_item_for_powerup(pw: i32) -> Option<&'static GItem> {
    crate::items::item_list()[..crate::items::num_items()].iter().find(|it| {
        matches!(it.gi_type, IT_POWERUP | IT_TEAM | IT_PERSISTANT_POWERUP) && it.gi_tag == pw
    })
}

/// `BG_FindItemForHoldable`. `Com_Error(ERR_DROP)` when absent.
pub fn bg_find_item_for_holdable(pw: i32) -> Q3Result<&'static GItem> {
    crate::items::item_list()[..crate::items::num_items()]
        .iter()
        .find(|it| it.gi_type == IT_HOLDABLE && it.gi_tag == pw)
        .ok_or_else(|| ComError::drop("HoldableItem not found"))
}

/// Items from index 1 up to the end-of-list marker (the C loops
/// `for ( it = bg_itemlist + 1 ; it->classname ; it++ )`).
fn real_items() -> impl Iterator<Item = &'static GItem> {
    crate::items::item_list()[1..].iter().take_while(|it| it.classname.is_some())
}

/// `BG_FindItemForWeapon`. `Com_Error(ERR_DROP)` when absent.
pub fn bg_find_item_for_weapon(weapon: i32) -> Q3Result<&'static GItem> {
    real_items()
        .find(|it| it.gi_type == IT_WEAPON && it.gi_tag == weapon)
        .ok_or_else(|| ComError::drop(format!("Couldn't find item for weapon {weapon}")))
}

/// `BG_FindItem`: by pickup name, case-insensitive.
pub fn bg_find_item(pickup_name: &str) -> Option<&'static GItem> {
    real_items().find(|it| it.pickup_name.is_some_and(|n| q3_shared::strings::eq_nocase(n, pickup_name)))
}

/// `BG_FindItem` by spawn classname (`G_ItemSpawn`/`FinishSpawningItem`
/// loop over `bg_itemlist` comparing `classname`); provided here for both
/// games.
pub fn bg_find_item_by_classname(classname: &str) -> Option<&'static GItem> {
    real_items().find(|it| it.classname == Some(classname))
}

/// `BG_PlayerTouchesItem`: items can be picked up without actually
/// touching their physical bounds to make grabbing them easier.
pub fn bg_player_touches_item(ps: &PlayerState, item: &EntityState, at_time: i32) -> Q3Result<bool> {
    let origin = bg_evaluate_trajectory(&item.pos, at_time)?;
    let d = ps.origin - origin;
    // we are ignoring ducked differences here
    Ok(!(d[0] > 44.0 || d[0] < -50.0 || d[1] > 36.0 || d[1] < -36.0 || d[2] > 36.0 || d[2] < -36.0))
}

/// `BG_CanItemBeGrabbed`: returns false if the item should not be picked
/// up. This needs to be the same for client side prediction and server use.
/// (An ammo tag outside `ps.ammo` counts as "not full" instead of reading
/// out of bounds; the item table has none.)
pub fn bg_can_item_be_grabbed(gametype: i32, ent: &EntityState, ps: &PlayerState) -> Q3Result<bool> {
    if ent.modelindex < 1 || ent.modelindex as usize >= crate::items::num_items() {
        return Err(ComError::drop("BG_CanItemBeGrabbed: index out of range"));
    }
    let item = &crate::items::item_list()[ent.modelindex as usize];

    Ok(match item.gi_type {
        IT_WEAPON => true, // weapons are always picked up
        IT_AMMO => ps.ammo.get(item.gi_tag as usize).is_none_or(|&a| a < 200), // can't hold more than 200
        IT_ARMOR => ps.stats[STAT_ARMOR] < ps.stats[STAT_MAX_HEALTH] * 2,
        IT_HEALTH => {
            // small and mega healths will go over the max, otherwise
            // don't pick up if already at max
            if item.quantity == 5 || item.quantity == 100 {
                ps.stats[STAT_HEALTH] < ps.stats[STAT_MAX_HEALTH] * 2
            } else {
                ps.stats[STAT_HEALTH] < ps.stats[STAT_MAX_HEALTH]
            }
        }
        IT_POWERUP => true, // powerups are always picked up
        IT_TEAM => {
            // team items, such as flags
            if gametype == GT_CTF {
                // ent.modelindex2 is non-zero on items if they are dropped:
                // we can pick up our dropped flag (and return it) but we
                // can't pick up our flag at base
                let tag = item.gi_tag;
                let team = ps.persistant[PERS_TEAM];
                if team == TEAM_RED {
                    tag == PW_BLUEFLAG
                        || (tag == PW_REDFLAG && ent.modelindex2 != 0)
                        || (tag == PW_REDFLAG && ps.powerups[PW_BLUEFLAG as usize] != 0)
                } else if team == TEAM_BLUE {
                    tag == PW_REDFLAG
                        || (tag == PW_BLUEFLAG && ent.modelindex2 != 0)
                        || (tag == PW_BLUEFLAG && ps.powerups[PW_REDFLAG as usize] != 0)
                } else {
                    false
                }
            } else {
                false
            }
        }
        // can only hold one item at a time
        IT_HOLDABLE => ps.stats[STAT_HOLDABLE_ITEM] == 0,
        IT_BAD => return Err(ComError::drop("BG_CanItemBeGrabbed: IT_BAD")),
        _ => false, // IT_PERSISTANT_POWERUP is missionpack only
    })
}

/// `BG_EvaluateTrajectory`: the position at `at_time`.
///
/// Float math as in the QVM (single precision; `sin` in double).
/// ioq3 fix: the error message prints the bad `trType`, not `trTime`.
pub fn bg_evaluate_trajectory(tr: &Trajectory, mut at_time: i32) -> Q3Result<Vec3> {
    Ok(match tr.tr_type {
        tr_type::STATIONARY | tr_type::INTERPOLATE => tr.tr_base,
        tr_type::LINEAR => {
            let delta_time = (at_time - tr.tr_time) as f32 * 0.001; // milliseconds to seconds
            tr.tr_base.ma(delta_time, tr.tr_delta)
        }
        tr_type::SINE => {
            let delta_time = (at_time - tr.tr_time) as f32 / tr.tr_duration as f32;
            let phase = sin(delta_time * std::f32::consts::PI * 2.0);
            tr.tr_base.ma(phase, tr.tr_delta)
        }
        tr_type::LINEAR_STOP => {
            if at_time > tr.tr_time + tr.tr_duration {
                at_time = tr.tr_time + tr.tr_duration;
            }
            let mut delta_time = (at_time - tr.tr_time) as f32 * 0.001; // milliseconds to seconds
            if delta_time < 0.0 {
                delta_time = 0.0;
            }
            tr.tr_base.ma(delta_time, tr.tr_delta)
        }
        tr_type::GRAVITY => {
            let delta_time = (at_time - tr.tr_time) as f32 * 0.001; // milliseconds to seconds
            let mut result = tr.tr_base.ma(delta_time, tr.tr_delta);
            result[2] -= 0.5 * DEFAULT_GRAVITY as f32 * delta_time * delta_time; // FIXME: local gravity...
            result
        }
        t => return Err(ComError::drop(format!("BG_EvaluateTrajectory: unknown trType: {t}"))),
    })
}

/// `BG_EvaluateTrajectoryDelta`: the velocity at `at_time`.
///
/// ioq3 fix: the error message prints the bad `trType`, not `trTime`.
pub fn bg_evaluate_trajectory_delta(tr: &Trajectory, at_time: i32) -> Q3Result<Vec3> {
    Ok(match tr.tr_type {
        tr_type::STATIONARY | tr_type::INTERPOLATE => Vec3::ZERO,
        tr_type::LINEAR => tr.tr_delta,
        tr_type::SINE => {
            let delta_time = (at_time - tr.tr_time) as f32 / tr.tr_duration as f32;
            let mut phase = cos(delta_time * std::f32::consts::PI * 2.0); // derivative of sin = cos
            phase *= 0.5;
            tr.tr_delta * phase
        }
        tr_type::LINEAR_STOP => {
            if at_time > tr.tr_time + tr.tr_duration {
                Vec3::ZERO
            } else {
                tr.tr_delta
            }
        }
        tr_type::GRAVITY => {
            let delta_time = (at_time - tr.tr_time) as f32 * 0.001; // milliseconds to seconds
            let mut result = tr.tr_delta;
            result[2] -= DEFAULT_GRAVITY as f32 * delta_time; // FIXME: local gravity...
            result
        }
        t => return Err(ComError::drop(format!("BG_EvaluateTrajectoryDelta: unknown trType: {t}"))),
    })
}

/// `sin` as the QVM computes it: the engine's double `sin` on a float.
#[inline]
pub(crate) fn sin(x: f32) -> f32 {
    (x as f64).sin() as f32
}

/// `cos` as the QVM computes it.
#[inline]
pub(crate) fn cos(x: f32) -> f32 {
    (x as f64).cos() as f32
}

/// `eventnames`: names of the `EV_*` events, for debug output.
///
/// ioq3 fix: the list includes `EV_OBELISKPAIN` and the taunt events, so
/// every name lines up with its `entity_event_t` value (the original was
/// shifted by one after `EV_OBELISKEXPLODE`).
pub const EVENTNAMES: [&str; 83] = [
    "EV_NONE",
    "EV_FOOTSTEP",
    "EV_FOOTSTEP_METAL",
    "EV_FOOTSPLASH",
    "EV_FOOTWADE",
    "EV_SWIM",
    "EV_STEP_4",
    "EV_STEP_8",
    "EV_STEP_12",
    "EV_STEP_16",
    "EV_FALL_SHORT",
    "EV_FALL_MEDIUM",
    "EV_FALL_FAR",
    "EV_JUMP_PAD",
    "EV_JUMP",
    "EV_WATER_TOUCH",
    "EV_WATER_LEAVE",
    "EV_WATER_UNDER",
    "EV_WATER_CLEAR",
    "EV_ITEM_PICKUP",
    "EV_GLOBAL_ITEM_PICKUP",
    "EV_NOAMMO",
    "EV_CHANGE_WEAPON",
    "EV_FIRE_WEAPON",
    "EV_USE_ITEM0",
    "EV_USE_ITEM1",
    "EV_USE_ITEM2",
    "EV_USE_ITEM3",
    "EV_USE_ITEM4",
    "EV_USE_ITEM5",
    "EV_USE_ITEM6",
    "EV_USE_ITEM7",
    "EV_USE_ITEM8",
    "EV_USE_ITEM9",
    "EV_USE_ITEM10",
    "EV_USE_ITEM11",
    "EV_USE_ITEM12",
    "EV_USE_ITEM13",
    "EV_USE_ITEM14",
    "EV_USE_ITEM15",
    "EV_ITEM_RESPAWN",
    "EV_ITEM_POP",
    "EV_PLAYER_TELEPORT_IN",
    "EV_PLAYER_TELEPORT_OUT",
    "EV_GRENADE_BOUNCE",
    "EV_GENERAL_SOUND",
    "EV_GLOBAL_SOUND",
    "EV_GLOBAL_TEAM_SOUND",
    "EV_BULLET_HIT_FLESH",
    "EV_BULLET_HIT_WALL",
    "EV_MISSILE_HIT",
    "EV_MISSILE_MISS",
    "EV_MISSILE_MISS_METAL",
    "EV_RAILTRAIL",
    "EV_SHOTGUN",
    "EV_BULLET",
    "EV_PAIN",
    "EV_DEATH1",
    "EV_DEATH2",
    "EV_DEATH3",
    "EV_OBITUARY",
    "EV_POWERUP_QUAD",
    "EV_POWERUP_BATTLESUIT",
    "EV_POWERUP_REGEN",
    "EV_GIB_PLAYER",
    "EV_SCOREPLUM",
    "EV_PROXIMITY_MINE_STICK",
    "EV_PROXIMITY_MINE_TRIGGER",
    "EV_KAMIKAZE",
    "EV_OBELISKEXPLODE",
    "EV_OBELISKPAIN",
    "EV_INVUL_IMPACT",
    "EV_JUICED",
    "EV_LIGHTNINGBOLT",
    "EV_DEBUG_LINE",
    "EV_STOPLOOPINGSOUND",
    "EV_TAUNT",
    "EV_TAUNT_YES",
    "EV_TAUNT_NO",
    "EV_TAUNT_FOLLOWME",
    "EV_TAUNT_GETFLAG",
    "EV_TAUNT_GUARDBASE",
    "EV_TAUNT_PATROL",
];

/// The `eventnames` entry for an event number (event bits masked off).
pub fn event_name(event: i32) -> &'static str {
    EVENTNAMES.get((event & !EV_EVENT_BITS) as usize).copied().unwrap_or("EV_UNKNOWN")
}

/// `BG_AddPredictableEventToPlayerstate`: handles the sequence numbers.
///
/// The `_DEBUG`-only `showevents` printout is left to the callers.
pub fn bg_add_predictable_event_to_playerstate(new_event: i32, event_parm: i32, ps: &mut PlayerState) {
    let slot = (ps.event_sequence & (MAX_PS_EVENTS as i32 - 1)) as usize;
    ps.events[slot] = new_event;
    ps.event_parms[slot] = event_parm;
    ps.event_sequence = ps.event_sequence.wrapping_add(1);
}

/// `BG_TouchJumpPad`.
pub fn bg_touch_jump_pad(ps: &mut PlayerState, jumppad: &EntityState) {
    // spectators don't use jump pads
    if ps.pm_type != PM_NORMAL {
        return;
    }

    // flying characters don't hit bounce pads
    if ps.powerups[PW_FLIGHT as usize] != 0 {
        return;
    }

    // if we didn't hit this same jumppad the previous frame
    // then don't play the event sound again if we are in a fat trigger
    if ps.jumppad_ent != jumppad.number {
        let angles = vec_to_angles_vm(jumppad.origin2);
        let p = angle_normalize_180_vm(angles[PITCH]).abs();
        let effect_num = if p < 45.0 { 0 } else { 1 };
        bg_add_predictable_event_to_playerstate(EV_JUMP_PAD, effect_num, ps);
    }
    // remember hitting this jumppad this frame
    ps.jumppad_ent = jumppad.number;
    ps.jumppad_frame = ps.pmove_framecount;
    // give the player the velocity from the jumppad
    ps.velocity = jumppad.origin2;
}

/// `SnapVector` (the `q_shared.h` macro): truncates toward zero.
pub fn snap_vector(v: &mut Vec3) {
    for c in &mut v.0 {
        *c = *c as i32 as f32;
    }
}

/// The part of `BG_PlayerStateToEntityState` and
/// `BG_PlayerStateToEntityStateExtraPolate` that differs only in `pos`.
fn player_state_to_entity_state(ps: &mut PlayerState, s: &mut EntityState, snap: bool) {
    s.e_type = if ps.pm_type == PM_INTERMISSION || ps.pm_type == PM_SPECTATOR || ps.stats[STAT_HEALTH] <= GIB_HEALTH {
        ET_INVISIBLE
    } else {
        ET_PLAYER
    };

    s.number = ps.client_num;

    s.pos.tr_base = ps.origin;
    if snap {
        snap_vector(&mut s.pos.tr_base);
    }
    // set the trDelta for flag direction (and linear prediction)
    s.pos.tr_delta = ps.velocity;

    s.apos.tr_type = tr_type::INTERPOLATE;
    s.apos.tr_base = ps.viewangles;
    if snap {
        snap_vector(&mut s.apos.tr_base);
    }

    s.angles2[YAW] = ps.movement_dir as f32;
    s.legs_anim = ps.legs_anim;
    s.torso_anim = ps.torso_anim;
    // ET_PLAYER looks here instead of at number so corpses can also
    // reference the proper config
    s.client_num = ps.client_num;
    s.e_flags = ps.e_flags;
    if ps.stats[STAT_HEALTH] <= 0 {
        s.e_flags |= EF_DEAD;
    } else {
        s.e_flags &= !EF_DEAD;
    }

    if ps.external_event != 0 {
        s.event = ps.external_event;
        s.event_parm = ps.external_event_parm;
    } else if ps.entity_event_sequence < ps.event_sequence {
        if ps.entity_event_sequence < ps.event_sequence - MAX_PS_EVENTS as i32 {
            ps.entity_event_sequence = ps.event_sequence - MAX_PS_EVENTS as i32;
        }
        let seq = (ps.entity_event_sequence & (MAX_PS_EVENTS as i32 - 1)) as usize;
        s.event = ps.events[seq] | ((ps.entity_event_sequence & 3) << 8);
        s.event_parm = ps.event_parms[seq];
        ps.entity_event_sequence += 1;
    }

    s.weapon = ps.weapon;
    s.ground_entity_num = ps.ground_entity_num;

    s.powerups = 0;
    for (i, &p) in ps.powerups.iter().enumerate().take(MAX_POWERUPS) {
        if p != 0 {
            s.powerups |= 1 << i;
        }
    }

    s.loop_sound = ps.loop_sound;
    s.generic1 = ps.generic1;
}

/// `BG_PlayerStateToEntityState`: done after each set of usercmds on the
/// server, and after local prediction on the client.
pub fn bg_player_state_to_entity_state(ps: &mut PlayerState, s: &mut EntityState, snap: bool) {
    s.pos.tr_type = tr_type::INTERPOLATE;
    player_state_to_entity_state(ps, s, snap);
}

/// `BG_PlayerStateToEntityStateExtraPolate`: as above, but the position is
/// a `TR_LINEAR_STOP` trajectory starting at `time`.
pub fn bg_player_state_to_entity_state_extrapolate(ps: &mut PlayerState, s: &mut EntityState, time: i32, snap: bool) {
    s.pos.tr_type = tr_type::LINEAR_STOP;
    // set the time for linear prediction
    s.pos.tr_time = time;
    // set maximum extra polation time
    s.pos.tr_duration = 50; // 1000 / sv_fps (default = 20)
    player_state_to_entity_state(ps, s, snap);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::item_index;

    #[test]
    fn item_table() {
        assert_eq!(BG_NUM_ITEMS, 36);
        assert_eq!(BG_ITEMLIST.len(), 37);
        assert_eq!(BG_ITEMLIST[0], GItem::NULL);
        assert_eq!(BG_ITEMLIST[BG_NUM_ITEMS], GItem::NULL);
        assert_eq!(BG_ITEMLIST[1].classname, Some("item_armor_shard"));
        assert!(BG_ITEMLIST[1..BG_NUM_ITEMS].iter().all(|it| it.classname.is_some()));
        const { assert!(BG_NUM_ITEMS <= MAX_ITEMS) };
    }

    #[test]
    fn item_lookup() {
        let rl = bg_find_item_for_weapon(WP_ROCKET_LAUNCHER).unwrap();
        assert_eq!(rl.classname, Some("weapon_rocketlauncher"));
        assert_eq!(rl.pickup_name, Some("Rocket Launcher"));
        assert_eq!(rl.gi_type, IT_WEAPON);
        assert_eq!(bg_find_item("rocket LAUNCHER").map(item_index), Some(item_index(rl)));
        assert!(bg_find_item("no such item").is_none());
        assert!(bg_find_item_for_weapon(WP_NONE).is_err());

        let quad = bg_find_item_for_powerup(PW_QUAD).unwrap();
        assert_eq!(quad.classname, Some("item_quad"));
        assert_eq!(bg_find_item_for_powerup(PW_REDFLAG).unwrap().classname, Some("team_CTF_redflag"));
        assert!(bg_find_item_for_powerup(PW_SCOUT).is_none());

        assert_eq!(bg_find_item_for_holdable(HI_MEDKIT).unwrap().classname, Some("holdable_medkit"));
        assert!(bg_find_item_for_holdable(HI_KAMIKAZE).is_err());

        let mh = bg_find_item_by_classname("item_health_mega").unwrap();
        assert_eq!((mh.quantity, mh.gi_type), (100, IT_HEALTH));
        // every weapon has an item
        for w in WP_GAUNTLET..WP_NUM_WEAPONS {
            assert_eq!(bg_find_item_for_weapon(w).unwrap().gi_tag, w);
        }
    }

    #[test]
    fn can_grab() {
        let mut ps = PlayerState::default();
        ps.stats[STAT_HEALTH] = 100;
        ps.stats[STAT_MAX_HEALTH] = 100;
        let health = bg_find_item_by_classname("item_health").unwrap();
        let mega = bg_find_item_by_classname("item_health_mega").unwrap();
        let es = |it: &GItem| EntityState { modelindex: item_index(it) as i32, ..Default::default() };
        assert!(!bg_can_item_be_grabbed(GT_FFA, &es(health), &ps).unwrap());
        assert!(bg_can_item_be_grabbed(GT_FFA, &es(mega), &ps).unwrap());
        assert!(bg_can_item_be_grabbed(GT_FFA, &EntityState::default(), &ps).is_err());

        let blue = bg_find_item_for_powerup(PW_BLUEFLAG).unwrap();
        ps.persistant[PERS_TEAM] = TEAM_RED;
        assert!(bg_can_item_be_grabbed(GT_CTF, &es(blue), &ps).unwrap());
        assert!(!bg_can_item_be_grabbed(GT_FFA, &es(blue), &ps).unwrap());
    }

    #[test]
    fn trajectories() {
        let tr = Trajectory {
            tr_type: tr_type::GRAVITY,
            tr_time: 1000,
            tr_duration: 0,
            tr_base: Vec3::new(0.0, 0.0, 100.0),
            tr_delta: Vec3::new(100.0, 0.0, 400.0),
        };
        let p = bg_evaluate_trajectory(&tr, 1500).unwrap();
        assert_eq!(p, Vec3::new(50.0, 0.0, 100.0 + 200.0 - 100.0));
        let v = bg_evaluate_trajectory_delta(&tr, 1500).unwrap();
        assert_eq!(v, Vec3::new(100.0, 0.0, 0.0));

        let lin = Trajectory { tr_type: tr_type::LINEAR_STOP, tr_duration: 200, ..tr };
        assert_eq!(bg_evaluate_trajectory(&lin, 5000).unwrap(), Vec3::new(20.0, 0.0, 180.0));
        assert_eq!(bg_evaluate_trajectory(&lin, 0).unwrap(), tr.tr_base);
        assert_eq!(bg_evaluate_trajectory_delta(&lin, 5000).unwrap(), Vec3::ZERO);

        let sine = Trajectory { tr_type: tr_type::SINE, tr_duration: 4000, ..tr };
        let p = bg_evaluate_trajectory(&sine, 2000).unwrap(); // quarter period
        assert!((p[0] - 100.0).abs() < 1e-4 && (p[2] - 500.0).abs() < 1e-3);

        assert_eq!(bg_evaluate_trajectory(&Trajectory { tr_type: tr_type::STATIONARY, ..tr }, 9).unwrap(), tr.tr_base);
        assert!(bg_evaluate_trajectory(&Trajectory { tr_type: 99, ..tr }, 0).is_err());
    }

    #[test]
    fn events_and_entity_state() {
        assert_eq!(event_name(EV_TAUNT_PATROL), "EV_TAUNT_PATROL");
        assert_eq!(event_name(EV_JUMP | EV_EVENT_BIT1), "EV_JUMP");

        let mut ps = PlayerState { client_num: 3, ..Default::default() };
        ps.stats[STAT_HEALTH] = 100;
        ps.origin = Vec3::new(1.7, -2.7, 3.2);
        bg_add_predictable_event_to_playerstate(EV_JUMP, 0, &mut ps);
        bg_add_predictable_event_to_playerstate(EV_FALL_FAR, 5, &mut ps);
        bg_add_predictable_event_to_playerstate(EV_STEP_4, 7, &mut ps);
        assert_eq!(ps.event_sequence, 3);

        let mut s = EntityState::default();
        bg_player_state_to_entity_state(&mut ps, &mut s, true);
        assert_eq!(s.e_type, ET_PLAYER);
        assert_eq!(s.number, 3);
        assert_eq!(s.pos.tr_base, Vec3::new(1.0, -2.0, 3.0));
        // the oldest event was overwritten: skips to sequence 1
        assert_eq!(s.event, EV_FALL_FAR | (1 << 8));
        assert_eq!(s.event_parm, 5);
        assert_eq!(ps.entity_event_sequence, 2);

        let mut pad = EntityState { number: 9, ..Default::default() };
        pad.origin2 = Vec3::new(0.0, 0.0, 800.0);
        bg_touch_jump_pad(&mut ps, &pad);
        assert_eq!(ps.velocity, pad.origin2);
        assert_eq!(ps.events[(ps.event_sequence - 1) as usize & 1], EV_JUMP_PAD);
        assert_eq!(ps.event_parms[(ps.event_sequence - 1) as usize & 1], 1); // straight up
    }
}
