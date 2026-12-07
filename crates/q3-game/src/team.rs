//! Team play: CTF flags, team scores and bonuses, locations, team spawn
//! points and the team overlay (port of `code/game/g_team.c`, retail: no
//! MISSIONPACK, so no one flag CTF, obelisks or harvester skulls).

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use q3_bg::*;
use q3_shared::game::SVF_BROADCAST;
use q3_shared::math::Vec3;
use q3_shared::strings::{S_COLOR_BLUE, S_COLOR_RED, S_COLOR_WHITE, S_COLOR_YELLOW};
use q3_shared::MAX_CLIENTS;

/// `Q_COLOR_ESCAPE`.
const Q_COLOR_ESCAPE: char = '^';

use crate::combat::add_score;
use crate::game::Game;
use crate::local::*;
use crate::main::{calculate_ranks, g_printf};
use crate::utils::{classname_field, g_find, g_free_entity, g_temp_entity};
use crate::{GameImport, Q3Result};

// flagStatus_t (q_shared.h)
pub const FLAG_ATBASE: i32 = 0;
/// CTF.
pub const FLAG_TAKEN: i32 = 1;
/// One Flag CTF.
#[allow(dead_code)] // MISSIONPACK only
pub const FLAG_TAKEN_RED: i32 = 2;
/// One Flag CTF.
#[allow(dead_code)] // MISSIONPACK only
pub const FLAG_TAKEN_BLUE: i32 = 3;
pub const FLAG_DROPPED: i32 = 4;

/// The award sprites cleared before setting a new one
/// (`EF_AWARD_IMPRESSIVE | ... | EF_AWARD_CAP`, written out at every use
/// in C).
pub const AWARDS: i32 =
    EF_AWARD_IMPRESSIVE | EF_AWARD_EXCELLENT | EF_AWARD_GAUNTLET | EF_AWARD_ASSIST | EF_AWARD_DEFEND | EF_AWARD_CAP;

/// `teamgame_t teamgame`.
#[derive(Debug, Default)]
pub struct State {
    pub last_flag_capture: f32,
    pub last_capture_team: i32,
    /// CTF (`flagStatus_t`).
    pub red_status: i32,
    /// CTF.
    pub blue_status: i32,
    /// One Flag CTF.
    pub flag_status: i32,
    pub red_taken_time: i32,
    pub blue_taken_time: i32,
    pub red_obelisk_attacked_time: i32,
    pub blue_obelisk_attacked_time: i32,
}

/// `Team_InitGame`.
pub fn team_init_game(g: &mut Game, imp: &mut dyn GameImport) {
    g.team = State::default();

    if g.cv.g_gametype.integer == GT_CTF {
        // ioq3: set separately, same values
        g.team.red_status = -1; // Invalid to force update
        g.team.blue_status = -1; // Invalid to force update
        team_set_flag_status(g, imp, TEAM_RED, FLAG_ATBASE);
        team_set_flag_status(g, imp, TEAM_BLUE, FLAG_ATBASE);
    }
}

/// `OtherTeam`.
pub fn other_team(team: i32) -> i32 {
    if team == TEAM_RED {
        TEAM_BLUE
    } else if team == TEAM_BLUE {
        TEAM_RED
    } else {
        team
    }
}

/// `TeamName`.
pub fn team_name(team: i32) -> &'static str {
    if team == TEAM_RED {
        "RED"
    } else if team == TEAM_BLUE {
        "BLUE"
    } else if team == TEAM_SPECTATOR {
        "SPECTATOR"
    } else {
        "FREE"
    }
}

/// `OtherTeamName` (unused in the game, removed in ioq3).
#[allow(dead_code)] // unused in C as well
pub fn other_team_name(team: i32) -> &'static str {
    if team == TEAM_RED {
        "BLUE"
    } else if team == TEAM_BLUE {
        "RED"
    } else if team == TEAM_SPECTATOR {
        "SPECTATOR"
    } else {
        "FREE"
    }
}

/// `TeamColorString`.
#[allow(dead_code)] // unused in C as well
pub fn team_color_string(team: i32) -> &'static str {
    if team == TEAM_RED {
        S_COLOR_RED
    } else if team == TEAM_BLUE {
        S_COLOR_BLUE
    } else if team == TEAM_SPECTATOR {
        S_COLOR_YELLOW
    } else {
        S_COLOR_WHITE
    }
}

/// `PrintMsg`: print to client `ent`, `None` for everyone. Double quotes
/// become single quotes.
///
/// ioq3 fix: `G_Error` when the message doesn't fit the 1024 byte buffer
/// (`>=`, C checked `>` after already overflowing it).
pub fn print_msg(imp: &mut dyn GameImport, ent: Option<usize>, msg: &str) -> Q3Result<()> {
    if msg.len() >= 1024 {
        return Err(imp.error("PrintMsg overrun"));
    }

    // double quotes are bad
    let msg = msg.replace('"', "'");

    imp.send_server_command(ent, &format!("print \"{msg}\""));
    Ok(())
}

/// `AddTeamScore`: used for gametype > GT_TEAM; for GT_TEAM
/// `level.teamScores` is updated in `AddScore` in g_combat.c.
pub fn add_team_score(g: &mut Game, imp: &mut dyn GameImport, origin: Vec3, team: i32, score: i32) -> Q3Result<()> {
    let te = g_temp_entity(g, imp, origin, EV_GLOBAL_TEAM_SOUND)?;
    imp.gentity_mut(te).r.sv_flags |= SVF_BROADCAST;

    let red = g.level.team_scores[TEAM_RED as usize];
    let blue = g.level.team_scores[TEAM_BLUE as usize];
    let parm = if team == TEAM_RED {
        if red + score == blue {
            // teams are tied sound
            GTS_TEAMS_ARE_TIED
        } else if red <= blue && red + score > blue {
            // red took the lead sound
            GTS_REDTEAM_TOOK_LEAD
        } else {
            // red scored sound
            GTS_REDTEAM_SCORED
        }
    } else if blue + score == red {
        // teams are tied sound
        GTS_TEAMS_ARE_TIED
    } else if blue <= red && blue + score > red {
        // blue took the lead sound
        GTS_BLUETEAM_TOOK_LEAD
    } else {
        // blue scored sound
        GTS_BLUETEAM_SCORED
    };
    imp.gentity_mut(te).s.event_parm = parm;
    g.level.team_scores[team as usize] += score;
    Ok(())
}

/// `OnSameTeam`.
pub fn on_same_team(g: &Game, ent1: usize, ent2: usize) -> bool {
    let (Some(c1), Some(c2)) = (g.ents[ent1].client, g.ents[ent2].client) else {
        return false;
    };

    if g.cv.g_gametype.integer < GT_TEAM {
        return false;
    }

    g.clients[c1].sess.session_team == g.clients[c2].sess.session_team
}

/// `ctfFlagStatusRemap`.
const CTF_FLAG_STATUS_REMAP: [u8; 5] = *b"01**2";
/// `oneFlagStatusRemap`.
const ONE_FLAG_STATUS_REMAP: [u8; 5] = *b"01234";

/// `Team_SetFlagStatus`: update `CS_FLAGSTATUS` when the status changes.
pub fn team_set_flag_status(g: &mut Game, imp: &mut dyn GameImport, team: i32, status: i32) {
    let mut modified = false;

    match team {
        TEAM_RED => {
            // CTF
            if g.team.red_status != status {
                g.team.red_status = status;
                modified = true;
            }
        }
        TEAM_BLUE => {
            // CTF
            if g.team.blue_status != status {
                g.team.blue_status = status;
                modified = true;
            }
        }
        TEAM_FREE => {
            // One Flag CTF
            if g.team.flag_status != status {
                g.team.flag_status = status;
                modified = true;
            }
        }
        _ => {}
    }

    if modified {
        let remap = |table: &[u8; 5], s: i32| char::from(table[s.clamp(0, 4) as usize]);
        let st: String = if g.cv.g_gametype.integer == GT_CTF {
            [remap(&CTF_FLAG_STATUS_REMAP, g.team.red_status), remap(&CTF_FLAG_STATUS_REMAP, g.team.blue_status)]
                .into_iter()
                .collect()
        } else {
            // GT_1FCTF
            remap(&ONE_FLAG_STATUS_REMAP, g.team.flag_status).to_string()
        };

        imp.set_configstring(CS_FLAGSTATUS, &st);
    }
}

/// `Team_CheckDroppedItem`: a flag was dropped.
pub fn team_check_dropped_item(g: &mut Game, imp: &mut dyn GameImport, dropped: usize) {
    let Some(item) = g.ents[dropped].item else { return };
    if item.gi_tag == PW_REDFLAG {
        team_set_flag_status(g, imp, TEAM_RED, FLAG_DROPPED);
    } else if item.gi_tag == PW_BLUEFLAG {
        team_set_flag_status(g, imp, TEAM_BLUE, FLAG_DROPPED);
    } else if item.gi_tag == PW_NEUTRALFLAG {
        team_set_flag_status(g, imp, TEAM_FREE, FLAG_DROPPED);
    }
}

/// `Team_ForceGesture`: make every player of `team` do the gesture
/// animation.
pub fn team_force_gesture(g: &mut Game, team: i32) {
    for i in 0..MAX_CLIENTS {
        let ent = &g.ents[i];
        if !ent.inuse {
            continue;
        }
        let Some(c) = ent.client else { continue };
        if g.clients[c].sess.session_team != team {
            continue;
        }

        g.ents[i].flags |= FL_FORCE_GESTURE;
    }
}

/// Set the award sprite over a player's head: the `eFlags` /
/// `rewardTime` lines repeated at every award in g_team.c.
fn set_award(g: &mut Game, imp: &mut dyn GameImport, client: usize, award: i32) {
    let ps = imp.player_state_mut(client);
    ps.e_flags &= !AWARDS;
    ps.e_flags |= award;
    g.clients[client].reward_time = g.level.time + REWARD_SPRITE_TIME;
}

/// `Team_FragBonuses`: calculate the bonuses for flag defense, flag
/// carrier defense, etc. Bonuses are not cumulative: you get one, they
/// are in importance order.
///
/// ioq3 fixes: the second "hurt the carrier" bonus (meant for skull
/// carriers, and granting the bonus to a flag carrier as well) is gone,
/// and the carrier defense test uses the attacker's distance to the
/// carrier (C overwrote `v1` with it and tested the stale distance to the
/// flag as `v2`).
pub fn team_frag_bonuses(
    g: &mut Game,
    imp: &mut dyn GameImport,
    targ: usize,
    _inflictor: Option<usize>,
    attacker: usize,
) -> Q3Result<()> {
    // no bonus for fragging yourself or team mates
    let (Some(tc), Some(ac)) = (g.ents[targ].client, g.ents[attacker].client) else {
        return Ok(());
    };
    if targ == attacker || on_same_team(g, targ, attacker) {
        return Ok(());
    }

    let team = g.clients[tc].sess.session_team;
    let otherteam = other_team(team);
    if otherteam < 0 {
        return Ok(()); // whoever died isn't on a team
    }

    // same team, if the flag at base, check to he has the enemy flag
    let (flag_pw, enemy_flag_pw) = if team == TEAM_RED {
        (PW_REDFLAG, PW_BLUEFLAG)
    } else {
        (PW_BLUEFLAG, PW_REDFLAG)
    };

    let targ_origin = imp.gentity(targ).r.current_origin;

    // did the attacker frag the flag carrier?
    if imp.player_state(tc).powerups[enemy_flag_pw as usize] != 0 {
        g.clients[ac].pers.team_state.lastfraggedcarrier = g.level.time as f32;
        add_score(g, imp, attacker, targ_origin, CTF_FRAG_CARRIER_BONUS)?;
        g.clients[ac].pers.team_state.fragcarrier += 1;
        let netname = g.clients[ac].pers.netname.clone();
        print_msg(
            imp,
            None,
            &format!("{netname}{S_COLOR_WHITE} fragged {}'s flag carrier!\n", team_name(team)),
        )?;

        // the target had the flag, clear the hurt carrier field on the
        // other team
        for i in 0..g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize {
            if g.ents[i].inuse && g.clients[i].sess.session_team == otherteam {
                g.clients[i].pers.team_state.lasthurtcarrier = 0.0;
            }
        }
        return Ok(());
    }

    // (retail: harvester skull carriers, generic1 tokens; MISSIONPACK only)

    let lasthurtcarrier = g.clients[tc].pers.team_state.lasthurtcarrier;
    if lasthurtcarrier != 0.0
        && (g.level.time as f32 - lasthurtcarrier) < CTF_CARRIER_DANGER_PROTECT_TIMEOUT as f32
        && imp.player_state(ac).powerups[flag_pw as usize] == 0
    {
        // attacker is on the same team as the flag carrier and fragged a
        // guy who hurt our flag carrier
        add_score(g, imp, attacker, targ_origin, CTF_CARRIER_DANGER_PROTECT_BONUS)?;

        g.clients[ac].pers.team_state.carrierdefense += 1;
        g.clients[tc].pers.team_state.lasthurtcarrier = 0.0;

        imp.player_state_mut(ac).persistant[PERS_DEFEND_COUNT] += 1;
        // add the sprite over the player's head
        set_award(g, imp, ac, EF_AWARD_DEFEND);

        return Ok(());
    }

    // flag and flag carrier area defense bonuses

    // we have to find the flag and carrier entities

    // find the flag
    let c = match g.clients[ac].sess.session_team {
        TEAM_RED => "team_CTF_redflag",
        TEAM_BLUE => "team_CTF_blueflag",
        _ => return Ok(()),
    };
    // find attacker's team's flag carrier
    let mut carrier = None;
    for i in 0..g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize {
        if g.ents[i].inuse && imp.player_state(i).powerups[flag_pw as usize] != 0 {
            carrier = Some(i);
            break;
        }
    }

    let mut flag = None;
    while let Some(f) = g_find(g, flag, classname_field, c) {
        flag = Some(f);
        if g.ents[f].flags & FL_DROPPED_ITEM == 0 {
            break;
        }
    }
    // G_Find ends with NULL when only dropped flags were found
    let flag = flag.filter(|&f| g.ents[f].flags & FL_DROPPED_ITEM == 0);

    let Some(flag) = flag else {
        return Ok(()); // can't find attacker's flag
    };

    // ok we have the attackers flag and a pointer to the carrier

    // check to see if we are defending the base's flag
    let flag_origin = imp.gentity(flag).r.current_origin;
    let attacker_origin = imp.gentity(attacker).r.current_origin;
    let v1 = targ_origin - flag_origin;
    let v2 = attacker_origin - flag_origin;

    let targ_team = g.clients[tc].sess.session_team;
    let attacker_team = g.clients[ac].sess.session_team;
    if ((v1.length() < CTF_TARGET_PROTECT_RADIUS && imp.in_pvs(flag_origin, targ_origin))
        || (v2.length() < CTF_TARGET_PROTECT_RADIUS && imp.in_pvs(flag_origin, attacker_origin)))
        && attacker_team != targ_team
    {
        // we defended the base flag
        add_score(g, imp, attacker, targ_origin, CTF_FLAG_DEFENSE_BONUS)?;
        g.clients[ac].pers.team_state.basedefense += 1;

        imp.player_state_mut(ac).persistant[PERS_DEFEND_COUNT] += 1;
        // add the sprite over the player's head
        set_award(g, imp, ac, EF_AWARD_DEFEND);

        return Ok(());
    }

    if let Some(carrier) = carrier.filter(|&c| c != attacker) {
        let carrier_origin = imp.gentity(carrier).r.current_origin;
        let v1 = targ_origin - carrier_origin;
        // ioq3 fix: v2, C wrote the attacker's distance into v1
        let v2 = attacker_origin - carrier_origin;

        if ((v1.length() < CTF_ATTACKER_PROTECT_RADIUS && imp.in_pvs(carrier_origin, targ_origin))
            || (v2.length() < CTF_ATTACKER_PROTECT_RADIUS && imp.in_pvs(carrier_origin, attacker_origin)))
            && attacker_team != targ_team
        {
            add_score(g, imp, attacker, targ_origin, CTF_CARRIER_PROTECT_BONUS)?;
            g.clients[ac].pers.team_state.carrierdefense += 1;

            imp.player_state_mut(ac).persistant[PERS_DEFEND_COUNT] += 1;
            // add the sprite over the player's head
            set_award(g, imp, ac, EF_AWARD_DEFEND);

            return Ok(());
        }
    }
    Ok(())
}

/// `Team_CheckHurtCarrier`: check to see if attacker hurt the flag
/// carrier. Needed when handing out bonuses for assistance to flag carrier
/// defense.
pub fn team_check_hurt_carrier(g: &mut Game, imp: &mut dyn GameImport, targ: usize, attacker: usize) {
    let (Some(tc), Some(ac)) = (g.ents[targ].client, g.ents[attacker].client) else {
        return;
    };

    let flag_pw = if g.clients[tc].sess.session_team == TEAM_RED {
        PW_BLUEFLAG
    } else {
        PW_REDFLAG
    };

    let different_teams = g.clients[tc].sess.session_team != g.clients[ac].sess.session_team;

    // flags
    if imp.player_state(tc).powerups[flag_pw as usize] != 0 && different_teams {
        g.clients[ac].pers.team_state.lasthurtcarrier = g.level.time as f32;
    }

    // skulls
    if imp.player_state(tc).generic1 != 0 && different_teams {
        g.clients[ac].pers.team_state.lasthurtcarrier = g.level.time as f32;
    }
}

/// `Team_ResetFlag`: respawn the base flag of `team` and remove its dropped
/// copies. Returns the base flag.
pub fn team_reset_flag(g: &mut Game, imp: &mut dyn GameImport, team: i32) -> Q3Result<Option<usize>> {
    let c = match team {
        TEAM_RED => "team_CTF_redflag",
        TEAM_BLUE => "team_CTF_blueflag",
        TEAM_FREE => "team_CTF_neutralflag",
        _ => return Ok(None),
    };

    let mut rent = None;
    let mut ent = None;
    while let Some(e) = g_find(g, ent, classname_field, c) {
        ent = Some(e);
        if g.ents[e].flags & FL_DROPPED_ITEM != 0 {
            g_free_entity(g, imp, e);
        } else {
            rent = Some(e);
            crate::items::respawn_item(g, imp, e)?;
        }
    }

    team_set_flag_status(g, imp, team, FLAG_ATBASE);

    Ok(rent)
}

/// `Team_ResetFlags`.
pub fn team_reset_flags(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    if g.cv.g_gametype.integer == GT_CTF {
        team_reset_flag(g, imp, TEAM_RED)?;
        team_reset_flag(g, imp, TEAM_BLUE)?;
    }
    Ok(())
}

/// A broadcast `EV_GLOBAL_TEAM_SOUND` at `ent`'s `pos.trBase`.
fn global_team_sound(g: &mut Game, imp: &mut dyn GameImport, ent: usize, parm: i32) -> Q3Result<()> {
    let origin = imp.gentity(ent).s.pos.tr_base;
    let te = g_temp_entity(g, imp, origin, EV_GLOBAL_TEAM_SOUND)?;
    let t = imp.gentity_mut(te);
    t.s.event_parm = parm;
    t.r.sv_flags |= SVF_BROADCAST;
    Ok(())
}

/// `Team_ReturnFlagSound`.
pub fn team_return_flag_sound(g: &mut Game, imp: &mut dyn GameImport, ent: Option<usize>, team: i32) -> Q3Result<()> {
    let Some(ent) = ent else {
        g_printf(imp, "Warning:  NULL passed to Team_ReturnFlagSound\n");
        return Ok(());
    };

    global_team_sound(g, imp, ent, if team == TEAM_BLUE { GTS_RED_RETURN } else { GTS_BLUE_RETURN })
}

/// `Team_TakeFlagSound`: only when the flag was at the base or not picked
/// up in the last 10 seconds.
pub fn team_take_flag_sound(g: &mut Game, imp: &mut dyn GameImport, ent: Option<usize>, team: i32) -> Q3Result<()> {
    let Some(ent) = ent else {
        g_printf(imp, "Warning:  NULL passed to Team_TakeFlagSound\n");
        return Ok(());
    };

    // only play sound when the flag was at the base
    // or not picked up the last 10 seconds
    match team {
        TEAM_RED => {
            if g.team.blue_status != FLAG_ATBASE && g.team.blue_taken_time > g.level.time - 10000 {
                return Ok(());
            }
            g.team.blue_taken_time = g.level.time;
        }
        TEAM_BLUE => {
            // CTF
            if g.team.red_status != FLAG_ATBASE && g.team.red_taken_time > g.level.time - 10000 {
                return Ok(());
            }
            g.team.red_taken_time = g.level.time;
        }
        _ => {}
    }

    global_team_sound(g, imp, ent, if team == TEAM_BLUE { GTS_RED_TAKEN } else { GTS_BLUE_TAKEN })
}

/// `Team_CaptureFlagSound`.
pub fn team_capture_flag_sound(g: &mut Game, imp: &mut dyn GameImport, ent: Option<usize>, team: i32) -> Q3Result<()> {
    let Some(ent) = ent else {
        g_printf(imp, "Warning:  NULL passed to Team_CaptureFlagSound\n");
        return Ok(());
    };

    global_team_sound(g, imp, ent, if team == TEAM_BLUE { GTS_BLUE_CAPTURE } else { GTS_RED_CAPTURE })
}

/// `Team_ReturnFlag`.
pub fn team_return_flag(g: &mut Game, imp: &mut dyn GameImport, team: i32) -> Q3Result<()> {
    let flag = team_reset_flag(g, imp, team)?;
    team_return_flag_sound(g, imp, flag, team)?;
    if team == TEAM_FREE {
        print_msg(imp, None, "The flag has returned!\n")
    } else {
        print_msg(imp, None, &format!("The {} flag has returned!\n", team_name(team)))
    }
}

/// `Team_FreeEntity`: a flag left the world (`G_RunItem`).
pub fn team_free_entity(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let Some(item) = g.ents[ent].item else { return Ok(()) };
    if item.gi_tag == PW_REDFLAG {
        team_return_flag(g, imp, TEAM_RED)
    } else if item.gi_tag == PW_BLUEFLAG {
        team_return_flag(g, imp, TEAM_BLUE)
    } else if item.gi_tag == PW_NEUTRALFLAG {
        team_return_flag(g, imp, TEAM_FREE)
    } else {
        Ok(())
    }
}

/// `Team_DroppedFlagThink`: automatically set in `LaunchItem` if the item
/// is one of the flags. Flags are unique in that if they are dropped, the
/// base flag must be respawned when they time out.
pub fn team_dropped_flag_think(g: &mut Game, imp: &mut dyn GameImport, ent: usize) -> Q3Result<()> {
    let mut team = TEAM_FREE;

    if let Some(item) = g.ents[ent].item {
        if item.gi_tag == PW_REDFLAG {
            team = TEAM_RED;
        } else if item.gi_tag == PW_BLUEFLAG {
            team = TEAM_BLUE;
        } else if item.gi_tag == PW_NEUTRALFLAG {
            team = TEAM_FREE;
        }
    }

    let flag = team_reset_flag(g, imp, team)?;
    team_return_flag_sound(g, imp, flag, team)
    // Reset Flag will delete this entity
}

/// `Team_TouchOurFlag`: `other` touched the flag of their own team: return
/// a dropped one, or capture if carrying the enemy flag.
///
/// ioq3 fixes: the capturer gets no assist bonus, a player can get both
/// assist bonuses, and the zero `CTF_TEAM_BONUS` (MISSIONPACK) isn't
/// handed out (it made a score plum of 0 over every team mate).
pub fn team_touch_our_flag(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, team: i32) -> Q3Result<i32> {
    let Some(cl) = g.ents[other].client else { return Ok(0) };

    let enemy_flag = if g.clients[cl].sess.session_team == TEAM_RED {
        PW_BLUEFLAG
    } else {
        PW_REDFLAG
    };

    let ent_origin = imp.gentity(ent).r.current_origin;

    if g.ents[ent].flags & FL_DROPPED_ITEM != 0 {
        // hey, it's not home.  return it by teleporting it back
        let netname = g.clients[cl].pers.netname.clone();
        print_msg(
            imp,
            None,
            &format!("{netname}{S_COLOR_WHITE} returned the {} flag!\n", team_name(team)),
        )?;
        add_score(g, imp, other, ent_origin, CTF_RECOVERY_BONUS)?;
        g.clients[cl].pers.team_state.flagrecovery += 1;
        g.clients[cl].pers.team_state.lastreturnedflag = g.level.time as f32;
        // ResetFlag will remove this entity!  We must return zero
        let flag = team_reset_flag(g, imp, team)?;
        team_return_flag_sound(g, imp, flag, team)?;
        return Ok(0);
    }

    // the flag is at home base.  if the player has the enemy
    // flag, he's just won!
    if imp.player_state(cl).powerups[enemy_flag as usize] == 0 {
        return Ok(0); // We don't have the flag
    }

    let netname = g.clients[cl].pers.netname.clone();
    print_msg(
        imp,
        None,
        &format!("{netname}{S_COLOR_WHITE} captured the {} flag!\n", team_name(other_team(team))),
    )?;

    imp.player_state_mut(cl).powerups[enemy_flag as usize] = 0;

    g.team.last_flag_capture = g.level.time as f32;
    g.team.last_capture_team = team;

    // Increase the team's score
    let base = imp.gentity(ent).s.pos.tr_base;
    let other_team_num = g.clients[cl].sess.session_team;
    add_team_score(g, imp, base, other_team_num, 1)?;
    team_force_gesture(g, other_team_num);

    g.clients[cl].pers.team_state.captures += 1;
    // add the sprite over the player's head
    set_award(g, imp, cl, EF_AWARD_CAP);
    imp.player_state_mut(cl).persistant[PERS_CAPTURES] += 1;

    // other gets another 10 frag bonus
    add_score(g, imp, other, ent_origin, CTF_CAPTURE_BONUS)?;

    team_capture_flag_sound(g, imp, Some(ent), team)?;

    // Ok, let's do the player loop, hand out the bonuses
    let cl_team = g.clients[cl].sess.session_team;
    for i in 0..g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize {
        // also make sure we don't award assist bonuses to the flag carrier
        // himself
        if !g.ents[i].inuse || i == other {
            continue;
        }
        let Some(pc) = g.ents[i].client else { continue };

        if g.clients[pc].sess.session_team != cl_team {
            g.clients[pc].pers.team_state.lasthurtcarrier = -5.0;
        } else {
            // award extra points for capture assists
            if g.clients[pc].pers.team_state.lastreturnedflag + CTF_RETURN_FLAG_ASSIST_TIMEOUT as f32
                > g.level.time as f32
            {
                add_score(g, imp, i, ent_origin, CTF_RETURN_FLAG_ASSIST_BONUS)?;
                g.clients[cl].pers.team_state.assists += 1;

                imp.player_state_mut(pc).persistant[PERS_ASSIST_COUNT] += 1;
                // add the sprite over the player's head
                set_award(g, imp, pc, EF_AWARD_ASSIST);
            }
            if g.clients[pc].pers.team_state.lastfraggedcarrier + CTF_FRAG_CARRIER_ASSIST_TIMEOUT as f32
                > g.level.time as f32
            {
                add_score(g, imp, i, ent_origin, CTF_FRAG_CARRIER_ASSIST_BONUS)?;
                g.clients[cl].pers.team_state.assists += 1;
                imp.player_state_mut(pc).persistant[PERS_ASSIST_COUNT] += 1;
                // add the sprite over the player's head
                set_award(g, imp, pc, EF_AWARD_ASSIST);
            }
        }
    }
    team_reset_flags(g, imp)?;

    calculate_ranks(g, imp)?;

    Ok(0) // Do not respawn this automatically
}

/// `Team_TouchEnemyFlag`: `other` took the enemy flag.
pub fn team_touch_enemy_flag(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize, team: i32) -> Q3Result<i32> {
    let Some(cl) = g.ents[other].client else { return Ok(0) };

    let netname = g.clients[cl].pers.netname.clone();
    print_msg(
        imp,
        None,
        &format!("{netname}{S_COLOR_WHITE} got the {} flag!\n", team_name(team)),
    )?;

    if team == TEAM_RED {
        imp.player_state_mut(cl).powerups[PW_REDFLAG as usize] = i32::MAX; // flags never expire
    } else {
        imp.player_state_mut(cl).powerups[PW_BLUEFLAG as usize] = i32::MAX; // flags never expire
    }

    team_set_flag_status(g, imp, team, FLAG_TAKEN);

    let ent_origin = imp.gentity(ent).r.current_origin;
    add_score(g, imp, other, ent_origin, CTF_FLAG_BONUS)?;
    g.clients[cl].pers.team_state.flagsince = g.level.time as f32;
    team_take_flag_sound(g, imp, Some(ent), team)?;

    Ok(-1) // Do not respawn this automatically, but do delete it if it was FL_DROPPED
}

/// `Pickup_Team`: `other` touched a flag. The respawn time for
/// `Touch_Item`: 0 = don't respawn, -1 = delete it if dropped.
pub fn pickup_team(g: &mut Game, imp: &mut dyn GameImport, ent: usize, other: usize) -> Q3Result<i32> {
    let Some(cl) = g.ents[other].client else { return Ok(0) };

    // figure out what team this flag is
    let team = if g.ents[ent].classname == "team_CTF_redflag" {
        TEAM_RED
    } else if g.ents[ent].classname == "team_CTF_blueflag" {
        TEAM_BLUE
    } else {
        print_msg(imp, Some(other), "Don't know what team the flag is on.\n")?;
        return Ok(0);
    };

    // GT_CTF
    if team == g.clients[cl].sess.session_team {
        return team_touch_our_flag(g, imp, ent, other, team);
    }
    team_touch_enemy_flag(g, imp, ent, other, team)
}

/// `Team_GetLocation`: report a location for the player. Uses placed
/// nearby `target_location` entities.
pub fn team_get_location(g: &Game, imp: &mut dyn GameImport, ent: usize) -> Option<usize> {
    let mut best = None;
    let mut bestlen = 3.0 * 8192.0 * 8192.0f32;

    let origin = imp.gentity(ent).r.current_origin;

    let mut eloc = g.level.location_head;
    while let Some(l) = eloc {
        let lo = imp.gentity(l).r.current_origin;
        let len = (origin[0] - lo[0]) * (origin[0] - lo[0])
            + (origin[1] - lo[1]) * (origin[1] - lo[1])
            + (origin[2] - lo[2]) * (origin[2] - lo[2]);

        if len <= bestlen && imp.in_pvs(origin, lo) {
            bestlen = len;
            best = Some(l);
        }
        eloc = g.ents[l].next_train;
    }

    best
}

/// `Team_GetLocationMsg`: the location name, colored by its `count`.
/// `loclen` is the C buffer size.
pub fn team_get_location_msg(g: &mut Game, imp: &mut dyn GameImport, ent: usize, loclen: usize) -> Option<String> {
    let best = team_get_location(g, imp, ent)?;

    let message = g.ents[best].message.clone().unwrap_or_default();
    let loc = if g.ents[best].count != 0 {
        g.ents[best].count = g.ents[best].count.clamp(0, 7);
        format!(
            "{}{}{message}{S_COLOR_WHITE}",
            Q_COLOR_ESCAPE,
            char::from(b'0' + g.ents[best].count as u8)
        )
    } else {
        message
    };
    Some(q3_shared::strings::truncate(&loc, loclen.saturating_sub(1)).to_owned())
}

/// `MAX_TEAM_SPAWN_POINTS`.
const MAX_TEAM_SPAWN_POINTS: usize = 32;

/// `SelectRandomTeamSpawnPoint`: a random team spawn point that doesn't
/// telefrag (the first one if all do).
pub fn select_random_team_spawn_point(
    g: &mut Game,
    imp: &mut dyn GameImport,
    teamstate: PlayerTeamStateState,
    team: i32,
) -> Option<usize> {
    let classname = if teamstate == PlayerTeamStateState::Begin {
        match team {
            TEAM_RED => "team_CTF_redplayer",
            TEAM_BLUE => "team_CTF_blueplayer",
            _ => return None,
        }
    } else {
        match team {
            TEAM_RED => "team_CTF_redspawn",
            TEAM_BLUE => "team_CTF_bluespawn",
            _ => return None,
        }
    };

    let mut spots = Vec::with_capacity(MAX_TEAM_SPAWN_POINTS);
    let mut spot = None;
    while let Some(s) = g_find(g, spot, classname_field, classname) {
        spot = Some(s);
        if crate::client::spot_would_telefrag(g, imp, s) {
            continue;
        }
        spots.push(s);
        if spots.len() == MAX_TEAM_SPAWN_POINTS {
            break;
        }
    }

    if spots.is_empty() {
        // no spots that won't telefrag
        return g_find(g, None, classname_field, classname);
    }

    let selection = g.rand() as usize % spots.len();
    Some(spots[selection])
}

/// `SelectCTFSpawnPoint`: the spot, origin and angles to spawn a team
/// player at.
pub fn select_ctf_spawn_point(
    g: &mut Game,
    imp: &mut dyn GameImport,
    team: i32,
    teamstate: PlayerTeamStateState,
) -> Q3Result<(usize, Vec3, Vec3)> {
    let Some(spot) = select_random_team_spawn_point(g, imp, teamstate, team) else {
        return crate::client::select_spawn_point(g, imp, Vec3::ZERO);
    };

    let s = imp.gentity(spot).s;
    let mut origin = s.origin;
    origin[2] += 9.0;
    Ok((spot, origin, s.angles))
}

/// `TeamplayInfoMessage`: the `tinfo` command for the team overlay.
///
/// Format: `tinfo <count> (clientNum location health armor weapon
/// powerups)*`.
///
/// ioq3 fixes: spectators following a team player get that team's info,
/// and the 8192 byte limit counts the terminating NUL.
pub fn teamplay_info_message(g: &Game, imp: &mut dyn GameImport, ent: usize) {
    let Some(c) = g.ents[ent].client else { return };
    if !g.clients[c].pers.team_info {
        return;
    }

    // send team info to spectator for team of followed client
    let team = if g.clients[c].sess.session_team == TEAM_SPECTATOR {
        if g.clients[c].sess.spectator_state != SpectatorState::Follow || g.clients[c].sess.spectator_client < 0 {
            return;
        }
        let followed = g.clients[c].sess.spectator_client as usize;
        match g.ents.get(followed).and_then(|e| e.client) {
            Some(fc) => g.clients[fc].sess.session_team,
            None => return,
        }
    } else {
        g.clients[c].sess.session_team
    };

    if team != TEAM_RED && team != TEAM_BLUE {
        return;
    }

    let maxclients = g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize;

    // figure out what client should be on the display
    // we are limited to 8, but we want to use the top eight players
    // but in client order (so they don't keep changing position on the overlay)
    let mut clients = Vec::new();
    let mut i = 0;
    while i < maxclients && clients.len() < TEAM_MAXOVERLAY as usize {
        let p = g.level.sorted_clients[i];
        if g.ents[p].inuse && g.ents[p].client.is_some_and(|pc| g.clients[pc].sess.session_team == team) {
            clients.push(p);
        }
        i += 1;
    }

    // We have the top eight players, sort them by clientNum
    // (SortClients; the list is only computed, as in C)
    clients.sort_unstable();

    // send the latest information on all clients
    let mut string = String::new();
    let mut cnt = 0;
    let mut i = 0;
    while i < maxclients && cnt < TEAM_MAXOVERLAY {
        let p = i;
        i += 1;
        let Some(pc) = g.ents[p].client else { continue };
        if !(g.ents[p].inuse && g.clients[pc].sess.session_team == team) {
            continue;
        }
        let ps = imp.player_state(pc);
        let h = ps.stats[STAT_HEALTH].max(0);
        let a = ps.stats[STAT_ARMOR].max(0);
        let entry = format!(
            " {} {} {} {} {} {}",
            p,
            g.clients[pc].pers.team_state.location,
            h,
            a,
            ps.weapon,
            imp.gentity(p).s.powerups
        );
        let entry = q3_shared::strings::truncate(&entry, 1023);
        if string.len() + entry.len() >= 8192 {
            break;
        }
        string.push_str(entry);
        cnt += 1;
    }

    imp.send_server_command(Some(ent), &format!("tinfo {cnt} {string}"));
}

/// `CheckTeamStatus`: once a second, update the players' locations and
/// send the team overlay.
///
/// ioq3 fix: the overlay goes to every connected client
/// (`TeamplayInfoMessage` decides), so following spectators get it.
pub fn check_team_status(g: &mut Game, imp: &mut dyn GameImport) {
    if g.level.time - g.level.last_team_location_time > TEAM_LOCATION_UPDATE_TIME {
        g.level.last_team_location_time = g.level.time;

        let maxclients = g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize;
        for i in 0..maxclients {
            let Some(c) = g.ents[i].client else { continue };
            if g.clients[c].pers.connected != ClientConnected::Connected {
                continue;
            }

            let team = g.clients[c].sess.session_team;
            if g.ents[i].inuse && (team == TEAM_RED || team == TEAM_BLUE) {
                let loc = team_get_location(g, imp, i);
                g.clients[c].pers.team_state.location = match loc {
                    Some(l) => g.ents[l].health,
                    None => 0,
                };
            }
        }

        for i in 0..maxclients {
            let Some(c) = g.ents[i].client else { continue };
            if g.clients[c].pers.connected != ClientConnected::Connected {
                continue;
            }

            if g.ents[i].inuse {
                teamplay_info_message(g, imp, i);
            }
        }
    }
}

/// `SP_team_CTF_redplayer`: only in CTF games. Red players spawn here at
/// game start.
pub fn sp_team_ctf_redplayer(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `SP_team_CTF_blueplayer`: only in CTF games. Blue players spawn here at
/// game start.
pub fn sp_team_ctf_blueplayer(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `SP_team_CTF_redspawn`: potential spawning position for the red team
/// in CTF games. Targets will be fired when someone spawns in on them.
pub fn sp_team_ctf_redspawn(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}

/// `SP_team_CTF_bluespawn`: potential spawning position for the blue team
/// in CTF games. Targets will be fired when someone spawns in on them.
pub fn sp_team_ctf_bluespawn(_g: &mut Game, _imp: &mut dyn GameImport, _ent: usize) -> Q3Result<()> {
    Ok(())
}
