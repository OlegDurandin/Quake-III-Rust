//! Deathmatch bot logic: team goals, enemies, aiming, attacking, weapons,
//! inventory, obstacles and events (port of `code/game/ai_dmq3.c`, with
//! `ai_dmq3.h`; retail baseq3, no MISSIONPACK).

use crate::ai_local::*;
use crate::ai_main::{
    bot_ai_get_client_state, bot_ai_get_entity_state, bot_ai_get_snapshot_entity, bot_entity_info, bot_print,
    bot_team_leader, float_time, num_bots,
};
use crate::game::Game;
use crate::q_math::vec_to_angles;
use crate::{GameImport, Q3Result, VmCvar};
use q3_bg::*;
use q3_botlib::aas::{
    AasAltRouteGoal, AasEntityInfo, RSE_ENTERCONTENTS, RSE_USETRAVELTYPE, TFL_BRIDGE, TFL_DEFAULT, TFL_FUNCBOB,
};
use q3_botlib::aasfile::AREACONTENTS_MOVER;
use q3_botlib::ai::chat::{BotConsoleMessage, MAX_MESSAGE_SIZE};
use q3_botlib::ai::goal::BotGoal;
use q3_botlib::ai::movement::{
    AVOID_ALWAYS, AVOID_CLEAR, BotInitMove, BotMoveResult, MFL_ONGROUND, MFL_TELEPORTED, MFL_WALK, MFL_WATERJUMP,
    MOVE_CROUCH, MOVE_JUMP, MOVE_WALK, MOVERESULT_ONTOPOFOBSTACLE, RESULTTYPE_INSOLIDAREA,
};
use q3_botlib::ai::weapon::{DAMAGETYPE_RADIAL, WFL_FIRERELEASED};
use q3_shared::math::{PITCH, Vec3, YAW, angle_mod_vm, angle_vectors_vm};
use q3_shared::state::EntityState;
use q3_shared::strings::{atoi, clean_str, eq_nocase};
use q3_shared::surfaceflags::*;
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD, MAX_CLIENTS, MAX_SOUNDS, info, latin1};

// from aasfile.h
const AREACONTENTS_MODELNUMSHIFT: i32 = 24;
const AREACONTENTS_MAXMODELNUM: i32 = 0xFF;
const AREACONTENTS_MODELNUM: i32 = AREACONTENTS_MAXMODELNUM << AREACONTENTS_MODELNUMSHIFT;

const IDEAL_ATTACKDIST: f32 = 140.0;

/// `MAX_WAYPOINTS`: size of the waypoint heap shared by all bots.
pub const MAX_WAYPOINTS: usize = 128;

const MAX_ALTROUTEGOALS: usize = 32;

/// ai_dmq3.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `botai_freewaypoints`: the number of free entries of the
    /// `botai_waypoints[MAX_WAYPOINTS]` heap (waypoints themselves live in
    /// the bot states).
    pub free_waypoints: usize,
    /// `gametype`.
    pub gametype: i32,
    /// `maxclients` (removed in ioq3, which uses `level.maxclients`).
    pub maxclients: i32,
    pub bot_grapple: VmCvar,
    pub bot_rocketjump: VmCvar,
    pub bot_fastchat: VmCvar,
    pub bot_nochat: VmCvar,
    pub bot_testrchat: VmCvar,
    pub bot_challenge: VmCvar,
    pub bot_predictobstacles: VmCvar,
    pub g_sp_skill: VmCvar,
    /// Last teleport event origin.
    pub lastteleport_origin: Vec3,
    /// Last teleport event time.
    pub lastteleport_time: f32,
    /// Maximum BSP model index.
    pub max_bspmodelindex: i32,
    /// CTF flag goals.
    pub ctf_redflag: BotGoal,
    pub ctf_blueflag: BotGoal,
    pub altroutegoals_setup: bool,
    pub red_altroutegoals: Vec<AasAltRouteGoal>,
    pub blue_altroutegoals: Vec<AasAltRouteGoal>,
}

/// `random()`.
#[inline]
fn random(g: &mut Game) -> f32 {
    g.random()
}

/// `crandom()`.
#[inline]
fn crandom(g: &mut Game) -> f32 {
    g.crandom()
}

/// `Square`.
#[inline]
fn square(x: f32) -> f32 {
    x * x
}

/// `BotSetUserInfo`.
pub fn bot_set_user_info(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState, key: &str, value: &str) -> Q3Result<()> {
    let mut userinfo = imp.get_userinfo(bs.client as usize);
    let _ = info::set_value_for_key(&mut userinfo, key, value);
    imp.set_userinfo(bs.client as usize, &userinfo);
    crate::client::client_userinfo_changed(g, imp, bs.client as usize)
}

/// `BotCTFCarryingFlag`: `CTF_FLAG_*`.
pub fn bot_ctf_carrying_flag(g: &Game, bs: &BotState) -> i32 {
    if g.ai_dmq3.gametype != GT_CTF {
        return CTF_FLAG_NONE;
    }
    if bs.inventory[INVENTORY_REDFLAG] > 0 {
        CTF_FLAG_RED
    } else if bs.inventory[INVENTORY_BLUEFLAG] > 0 {
        CTF_FLAG_BLUE
    } else {
        CTF_FLAG_NONE
    }
}

/// `BotTeam`.
///
/// ioq3 fix: reads the session team instead of parsing the player's
/// configstring.
pub fn bot_team(g: &Game, bs: &BotState) -> i32 {
    if bs.client < 0 || bs.client as usize >= MAX_CLIENTS {
        return 0;
    }
    match g.clients[bs.client as usize].sess.session_team {
        TEAM_RED => TEAM_RED,
        TEAM_BLUE => TEAM_BLUE,
        _ => TEAM_FREE,
    }
}

/// `BotOppositeTeam`.
pub fn bot_opposite_team(g: &Game, bs: &BotState) -> i32 {
    match bot_team(g, bs) {
        TEAM_RED => TEAM_BLUE,
        TEAM_BLUE => TEAM_RED,
        _ => TEAM_FREE,
    }
}

/// `BotEnemyFlag`.
pub fn bot_enemy_flag(g: &Game, bs: &BotState) -> BotGoal {
    if bot_team(g, bs) == TEAM_RED { g.ai_dmq3.ctf_blueflag } else { g.ai_dmq3.ctf_redflag }
}

/// `BotTeamFlag`.
pub fn bot_team_flag(g: &Game, bs: &BotState) -> BotGoal {
    if bot_team(g, bs) == TEAM_RED { g.ai_dmq3.ctf_redflag } else { g.ai_dmq3.ctf_blueflag }
}

/// `EntityIsDead`.
///
/// ioq3 fix: an entity without a client state is not dead.
pub fn entity_is_dead(g: &Game, imp: &dyn GameImport, entinfo: &AasEntityInfo) -> bool {
    if entinfo.number >= 0 && (entinfo.number as usize) < MAX_CLIENTS {
        // retrieve the current client state
        let Some(ps) = bot_ai_get_client_state(g, imp, entinfo.number as usize) else {
            return false;
        };
        if ps.pm_type != PM_NORMAL {
            return true;
        }
    }
    false
}

/// `EntityCarriesFlag`.
pub fn entity_carries_flag(entinfo: &AasEntityInfo) -> bool {
    entinfo.powerups & (1 << PW_REDFLAG) != 0 || entinfo.powerups & (1 << PW_BLUEFLAG) != 0
}

/// `EntityIsInvisible`.
pub fn entity_is_invisible(entinfo: &AasEntityInfo) -> bool {
    // the flag is always visible
    if entity_carries_flag(entinfo) {
        return false;
    }
    entinfo.powerups & (1 << PW_INVIS) != 0
}

/// `EntityIsShooting`.
pub fn entity_is_shooting(entinfo: &AasEntityInfo) -> bool {
    entinfo.flags & EF_FIRING != 0
}

/// `EntityIsChatting`.
pub fn entity_is_chatting(entinfo: &AasEntityInfo) -> bool {
    entinfo.flags & EF_TALK != 0
}

/// `EntityHasQuad`.
pub fn entity_has_quad(entinfo: &AasEntityInfo) -> bool {
    entinfo.powerups & (1 << PW_QUAD) != 0
}

/// `BotRememberLastOrderedTask`.
pub fn bot_remember_last_ordered_task(bs: &mut BotState) {
    if !bs.ordered {
        return;
    }
    bs.lastgoal_decisionmaker = bs.decisionmaker;
    bs.lastgoal_ltgtype = bs.ltgtype;
    bs.lastgoal_teamgoal = bs.teamgoal;
    bs.lastgoal_teammate = bs.teammate;
}

/// `BotSetTeamStatus`: only sets the `teamtask` userinfo with MISSIONPACK.
pub fn bot_set_team_status(_g: &mut Game, _imp: &mut dyn GameImport, _bs: &mut BotState) {}

/// `BotSetLastOrderedTask`.
pub fn bot_set_last_ordered_task(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if g.ai_dmq3.gametype == GT_CTF {
        // don't go back to returning the flag if it's at the base
        if bs.lastgoal_ltgtype == LTG_RETURNFLAG {
            let status = if bot_team(g, bs) == TEAM_RED { bs.redflagstatus } else { bs.blueflagstatus };
            if status == 0 {
                bs.lastgoal_ltgtype = 0;
            }
        }
    }
    if bs.lastgoal_ltgtype != 0 {
        bs.decisionmaker = bs.lastgoal_decisionmaker;
        bs.ordered = true;
        bs.ltgtype = bs.lastgoal_ltgtype;
        bs.teamgoal = bs.lastgoal_teamgoal;
        bs.teammate = bs.lastgoal_teammate;
        bs.teamgoal_time = float_time(g) + 300.0;
        bot_set_team_status(g, imp, bs);
        if g.ai_dmq3.gametype == GT_CTF && bs.ltgtype == LTG_GETFLAG {
            let tb = bot_team_flag(g, bs);
            let eb = bot_enemy_flag(g, bs);
            let tt = imp.aas_area_travel_time_to_goal_area(bs.areanum, Some(bs.origin), tb.areanum, TFL_DEFAULT);
            let et = imp.aas_area_travel_time_to_goal_area(bs.areanum, Some(bs.origin), eb.areanum, TFL_DEFAULT);
            // if the travel time towards the enemy base is larger than towards our base
            if et > tt {
                // get an alternative route goal towards the enemy base
                let base = bot_opposite_team(g, bs);
                bot_get_alternate_route_goal(g, bs, base);
            }
        }
        return true;
    }
    false
}

/// `BotRefuseOrder`.
pub fn bot_refuse_order(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    if !bs.ordered {
        return;
    }
    // if the bot was ordered to do something
    if bs.order_time != 0.0 && bs.order_time > float_time(g) - 10.0 {
        imp.ea_action(bs.client, q3_botlib::ai::ea::ACTION_NEGATIVE);
        let dm = bs.decisionmaker;
        crate::ai_team::bot_voice_chat(g, imp, bs, dm, VOICECHAT_NO);
        bs.order_time = 0.0;
    }
}

/// `bs->owndecision_time < FloatTime()` (an int compared as float).
fn own_decision_due(g: &Game, bs: &BotState) -> bool {
    (bs.owndecision_time as f32) < float_time(g)
}

/// Follow the visible team mate flag carrier `c` (shared block of
/// `BotCTFSeekGoals`).
fn bot_ctf_follow_carrier(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, c: i32) {
    bot_refuse_order(g, imp, bs);
    // follow the flag carrier
    bs.decisionmaker = bs.client;
    bs.ordered = false;
    // the team mate
    bs.teammate = c;
    // last time the team mate was visible
    bs.teammatevisible_time = float_time(g);
    // no message
    bs.teammessage_time = 0.0;
    // no arrive message
    bs.arrive_time = 1.0;
    let tm = bs.teammate;
    crate::ai_team::bot_voice_chat(g, imp, bs, tm, VOICECHAT_ONFOLLOW);
    // get the team goal time
    bs.teamgoal_time = float_time(g) + TEAM_ACCOMPANY_TIME;
    bs.ltgtype = LTG_TEAMACCOMPANY;
    bs.formation_dist = 3.5 * 32.0; // 3.5 meter
    bot_set_team_status(g, imp, bs);
    bs.owndecision_time = (float_time(g) + 5.0) as i32;
}

/// `BotCTFSeekGoals`.
pub fn bot_ctf_seek_goals(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> Q3Result<()> {
    // when carrying a flag in ctf the bot should rush to the base
    if bot_ctf_carrying_flag(g, bs) != CTF_FLAG_NONE {
        // if not already rushing to the base
        if bs.ltgtype != LTG_RUSHBASE {
            bot_refuse_order(g, imp, bs);
            bs.ltgtype = LTG_RUSHBASE;
            bs.teamgoal_time = float_time(g) + CTF_RUSHBASE_TIME;
            bs.rushbaseaway_time = 0.0;
            bs.decisionmaker = bs.client;
            bs.ordered = false;
            let dir = match bot_team(g, bs) {
                TEAM_RED => bs.origin - g.ai_dmq3.ctf_blueflag.origin,
                TEAM_BLUE => bs.origin - g.ai_dmq3.ctf_redflag.origin,
                _ => Vec3([999.0; 3]),
            };
            // if the bot picked up the flag very close to the enemy base
            if dir.length() < 128.0 {
                // get an alternative route goal through the enemy base
                let base = bot_opposite_team(g, bs);
                bot_get_alternate_route_goal(g, bs, base);
            } else {
                // don't use any alt route goal, just get the hell out of the base
                bs.altroutegoal.areanum = 0;
            }
            bot_set_user_info(g, imp, bs, "teamtask", &TEAMTASK_OFFENSE.to_string())?;
            crate::ai_team::bot_voice_chat(g, imp, bs, -1, VOICECHAT_IHAVEFLAG);
        } else if bs.rushbaseaway_time > float_time(g) {
            let flagstatus = if bot_team(g, bs) == TEAM_RED { bs.redflagstatus } else { bs.blueflagstatus };
            // if the flag is back
            if flagstatus == 0 {
                bs.rushbaseaway_time = 0.0;
            }
        }
        return Ok(());
    }
    // if the bot decided to follow someone
    if bs.ltgtype == LTG_TEAMACCOMPANY && !bs.ordered {
        // if the team mate being accompanied no longer carries the flag
        let entinfo = bot_entity_info(imp, bs.teammate);
        if !entity_carries_flag(&entinfo) {
            bs.ltgtype = 0;
        }
    }
    let flagstatus = if bot_team(g, bs) == TEAM_RED {
        bs.redflagstatus * 2 + bs.blueflagstatus
    } else {
        bs.blueflagstatus * 2 + bs.redflagstatus
    };
    match flagstatus {
        // if our team has the enemy flag and our flag is at the base
        1 => {
            if own_decision_due(g, bs) {
                let (red, blue) = (g.ai_dmq3.ctf_redflag.number, g.ai_dmq3.ctf_blueflag.number);
                // if Not defending the base already
                if !(bs.ltgtype == LTG_DEFENDKEYAREA && (bs.teamgoal.number == red || bs.teamgoal.number == blue)) {
                    // if there is a visible team mate flag carrier
                    let c = bot_team_flag_carrier_visible(g, imp, bs);
                    // and not already following the team mate flag carrier
                    if c >= 0 && (bs.ltgtype != LTG_TEAMACCOMPANY || bs.teammate != c) {
                        bot_ctf_follow_carrier(g, imp, bs, c);
                    }
                }
            }
            return Ok(());
        }
        // if the enemy has our flag
        2 => {
            if own_decision_due(g, bs) {
                // if enemy flag carrier is visible
                let c = bot_enemy_flag_carrier_visible(g, imp, bs);
                if c >= 0 {
                    // FIXME: fight enemy flag carrier
                }
                // if not already doing something important
                if bs.ltgtype != LTG_GETFLAG
                    && bs.ltgtype != LTG_RETURNFLAG
                    && bs.ltgtype != LTG_TEAMHELP
                    && bs.ltgtype != LTG_TEAMACCOMPANY
                    && bs.ltgtype != LTG_CAMPORDER
                    && bs.ltgtype != LTG_PATROL
                    && bs.ltgtype != LTG_GETITEM
                {
                    bot_refuse_order(g, imp, bs);
                    bs.decisionmaker = bs.client;
                    bs.ordered = false;
                    bs.ltgtype = if random(g) < 0.5 {
                        // go for the enemy flag
                        LTG_GETFLAG
                    } else {
                        LTG_RETURNFLAG
                    };
                    // no team message
                    bs.teammessage_time = 0.0;
                    // set the time the bot will stop getting the flag
                    bs.teamgoal_time = float_time(g) + CTF_GETFLAG_TIME;
                    // get an alternative route goal towards the enemy base
                    let base = bot_opposite_team(g, bs);
                    bot_get_alternate_route_goal(g, bs, base);
                    bot_set_team_status(g, imp, bs);
                    bs.owndecision_time = (float_time(g) + 5.0) as i32;
                }
            }
            return Ok(());
        }
        // if both flags Not at their bases
        3 => {
            if own_decision_due(g, bs) {
                // if not trying to return the flag and not following the team flag carrier
                if bs.ltgtype != LTG_RETURNFLAG && bs.ltgtype != LTG_TEAMACCOMPANY {
                    let c = bot_team_flag_carrier_visible(g, imp, bs);
                    // if there is a visible team mate flag carrier
                    if c >= 0 {
                        bot_ctf_follow_carrier(g, imp, bs, c);
                    } else {
                        bot_refuse_order(g, imp, bs);
                        bs.decisionmaker = bs.client;
                        bs.ordered = false;
                        // get the enemy flag
                        bs.teammessage_time = float_time(g) + 2.0 * random(g);
                        // get the flag
                        bs.ltgtype = LTG_RETURNFLAG;
                        // set the time the bot will stop getting the flag
                        bs.teamgoal_time = float_time(g) + CTF_RETURNFLAG_TIME;
                        // get an alternative route goal towards the enemy base
                        let base = bot_opposite_team(g, bs);
                        bot_get_alternate_route_goal(g, bs, base);
                        bot_set_team_status(g, imp, bs);
                        bs.owndecision_time = (float_time(g) + 5.0) as i32;
                    }
                }
            }
            return Ok(());
        }
        _ => {}
    }
    // don't just do something wait for the bot team leader to give orders
    if bot_team_leader(g, imp, bs) {
        return Ok(());
    }
    // if the bot is ordered to do something
    if bs.lastgoal_ltgtype != 0 {
        bs.teamgoal_time += 60.0;
    }
    // if the bot decided to do something on it's own and has a last ordered goal
    if !bs.ordered && bs.lastgoal_ltgtype != 0 {
        bs.ltgtype = 0;
    }
    // if already a CTF or team goal
    if matches!(
        bs.ltgtype,
        LTG_TEAMHELP
            | LTG_TEAMACCOMPANY
            | LTG_DEFENDKEYAREA
            | LTG_GETFLAG
            | LTG_RUSHBASE
            | LTG_RETURNFLAG
            | LTG_CAMPORDER
            | LTG_PATROL
            | LTG_GETITEM
            | LTG_MAKELOVE_UNDER
            | LTG_MAKELOVE_ONTOP
    ) {
        return Ok(());
    }
    if bot_set_last_ordered_task(g, imp, bs) {
        return Ok(());
    }
    if bs.owndecision_time as f32 > float_time(g) {
        return Ok(());
    }
    // if the bot is roaming
    if bs.ctfroam_time > float_time(g) {
        return Ok(());
    }
    // if the bot has anough aggression to decide what to do
    if bot_aggression(bs) < 50.0 {
        return Ok(());
    }
    // set the time to send a message to the team mates
    bs.teammessage_time = float_time(g) + 2.0 * random(g);
    let (l1, l2) = if bs.teamtaskpreference & (TEAMTP_ATTACKER | TEAMTP_DEFENDER) != 0 {
        (if bs.teamtaskpreference & TEAMTP_ATTACKER != 0 { 0.7 } else { 0.2 }, 0.9)
    } else {
        (0.4, 0.7)
    };
    // get the flag or defend the base
    let rnd = random(g);
    let flags_known = g.ai_dmq3.ctf_redflag.areanum != 0 && g.ai_dmq3.ctf_blueflag.areanum != 0;
    if rnd < l1 && flags_known {
        bs.decisionmaker = bs.client;
        bs.ordered = false;
        bs.ltgtype = LTG_GETFLAG;
        // set the time the bot will stop getting the flag
        bs.teamgoal_time = float_time(g) + CTF_GETFLAG_TIME;
        // get an alternative route goal towards the enemy base
        let base = bot_opposite_team(g, bs);
        bot_get_alternate_route_goal(g, bs, base);
        bot_set_team_status(g, imp, bs);
    } else if rnd < l2 && flags_known {
        bs.decisionmaker = bs.client;
        bs.ordered = false;
        bs.teamgoal = if bot_team(g, bs) == TEAM_RED { g.ai_dmq3.ctf_redflag } else { g.ai_dmq3.ctf_blueflag };
        // set the ltg type
        bs.ltgtype = LTG_DEFENDKEYAREA;
        // set the time the bot stops defending the base
        bs.teamgoal_time = float_time(g) + TEAM_DEFENDKEYAREA_TIME;
        bs.defendaway_time = 0.0;
        bot_set_team_status(g, imp, bs);
    } else {
        bs.ltgtype = 0;
        // set the time the bot will stop roaming
        bs.ctfroam_time = float_time(g) + CTF_ROAM_TIME;
        bot_set_team_status(g, imp, bs);
    }
    bs.owndecision_time = (float_time(g) + 5.0) as i32;
    Ok(())
}

/// `BotCTFRetreatGoals`.
pub fn bot_ctf_retreat_goals(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    // when carrying a flag in ctf the bot should rush to the base
    if bot_ctf_carrying_flag(g, bs) != CTF_FLAG_NONE {
        // if not already rushing to the base
        if bs.ltgtype != LTG_RUSHBASE {
            bot_refuse_order(g, imp, bs);
            bs.ltgtype = LTG_RUSHBASE;
            bs.teamgoal_time = float_time(g) + CTF_RUSHBASE_TIME;
            bs.rushbaseaway_time = 0.0;
            bs.decisionmaker = bs.client;
            bs.ordered = false;
            bot_set_team_status(g, imp, bs);
        }
    }
}

/// `BotTeamGoals`.
pub fn bot_team_goals(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, retreat: bool) -> Q3Result<()> {
    if retreat {
        if g.ai_dmq3.gametype == GT_CTF {
            bot_ctf_retreat_goals(g, imp, bs);
        }
    } else if g.ai_dmq3.gametype == GT_CTF {
        // decide what to do in CTF mode
        bot_ctf_seek_goals(g, imp, bs)?;
    }
    // reset the order time which is used to see if
    // we decided to refuse an order
    bs.order_time = 0.0;
    Ok(())
}

/// `BotPointAreaNum`.
pub fn bot_point_area_num(imp: &mut dyn GameImport, origin: Vec3) -> i32 {
    let areanum = imp.aas_point_area_num(origin);
    if areanum != 0 {
        return areanum;
    }
    let mut end = origin;
    end[2] += 10.0;
    let (areas, _) = imp.aas_trace_areas(origin, end, 10);
    areas.first().copied().unwrap_or(0)
}

/// `ClientName`: the player's name, at most `size - 1` characters, color
/// codes removed (`Q_CleanStr`).
///
/// ioq3 fix: `Q_strncpyz`.
pub fn client_name(imp: &mut dyn GameImport, client: i32, size: usize) -> String {
    if client < 0 || client as usize >= MAX_CLIENTS {
        bot_print(imp, PRT_ERROR, "ClientName: client out of range\n");
        return "[client out of range]".into();
    }
    let buf = imp.get_configstring(CS_PLAYERS + client as usize);
    let name: String = info::value_for_key(&buf, "n").chars().take(size.saturating_sub(1)).collect();
    clean_str(&name)
}

/// `ClientSkin`.
///
/// ioq3 fix: `Q_strncpyz`.
pub fn client_skin(imp: &mut dyn GameImport, client: i32, size: usize) -> String {
    if client < 0 || client as usize >= MAX_CLIENTS {
        bot_print(imp, PRT_ERROR, "ClientSkin: client out of range\n");
        return "[client out of range]".into();
    }
    let buf = imp.get_configstring(CS_PLAYERS + client as usize);
    info::value_for_key(&buf, "model").chars().take(size.saturating_sub(1)).collect()
}

/// `ClientFromName`: -1 if no player has that (cleaned) name.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn client_from_name(g: &Game, imp: &mut dyn GameImport, name: &str) -> i32 {
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        let buf = clean_str(&imp.get_configstring(CS_PLAYERS + i));
        if eq_nocase(info::value_for_key(&buf, "n"), name) {
            return i as i32;
        }
    }
    -1
}

/// `ClientOnSameTeamFromName`.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn client_on_same_team_from_name(g: &Game, imp: &mut dyn GameImport, bs: &BotState, name: &str) -> i32 {
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !bot_same_team(g, bs, i as i32) {
            continue;
        }
        let buf = clean_str(&imp.get_configstring(CS_PLAYERS + i));
        if eq_nocase(info::value_for_key(&buf, "n"), name) {
            return i as i32;
        }
    }
    -1
}

/// `stristr`: the byte offset of `charset` in `str`, case insensitive.
pub fn stristr(s: &str, charset: &str) -> Option<usize> {
    let hay = s.as_bytes();
    let needle = charset.as_bytes();
    (0..hay.len()).find(|&start| {
        let rest = &hay[start..];
        rest.len() >= needle.len() && rest[..needle.len()].eq_ignore_ascii_case(needle)
    })
}

/// `EasyClientName`: the name without spaces, clan tags or a "Mr" prefix,
/// lower case letters, digits and `_` only.
pub fn easy_client_name(imp: &mut dyn GameImport, client: i32, size: usize) -> String {
    // ioq3 fix: no strcpy of the name onto itself.
    let mut name: Vec<char> = client_name(imp, client, 128)
        .chars()
        .map(|c| char::from((c as u32 & 127) as u8))
        .collect();
    // remove all spaces
    name.retain(|&c| c != ' ');
    // check for [x] and ]x[ clan names
    let str1 = name.iter().position(|&c| c == '[');
    let str2 = name.iter().position(|&c| c == ']');
    if let (Some(s1), Some(s2)) = (str1, str2) {
        if s2 > s1 {
            name.drain(s1..=s2);
        } else {
            name.drain(s2..=s1);
        }
    }
    // remove Mr prefix
    if name.len() >= 2 && matches!(name[0], 'm' | 'M') && matches!(name[1], 'r' | 'R') {
        name.drain(..2);
    }
    // only allow lower case alphabet characters
    let name: String = name
        .into_iter()
        .filter_map(|c| match c {
            'a'..='z' | '0'..='9' | '_' => Some(c),
            'A'..='Z' => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    name.chars().take(size.saturating_sub(1)).collect()
}

/// `BotSynonymContext`.
pub fn bot_synonym_context(g: &Game, bs: &BotState) -> u32 {
    let mut context = CONTEXT_NORMAL | CONTEXT_NEARBYITEM | CONTEXT_NAMES;
    if g.ai_dmq3.gametype == GT_CTF {
        if bot_team(g, bs) == TEAM_RED {
            context |= CONTEXT_CTFREDTEAM;
        } else {
            context |= CONTEXT_CTFBLUETEAM;
        }
    }
    context
}

/// `BotChooseWeapon`.
pub fn bot_choose_weapon(g: &Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    if bs.cur_ps.weaponstate == WEAPON_RAISING || bs.cur_ps.weaponstate == WEAPON_DROPPING {
        imp.ea_select_weapon(bs.client, bs.weaponnum);
    } else {
        let newweaponnum = imp.bot_choose_best_fight_weapon(bs.ws, &bs.inventory);
        if bs.weaponnum != newweaponnum {
            bs.weaponchange_time = float_time(g);
        }
        bs.weaponnum = newweaponnum;
        imp.ea_select_weapon(bs.client, bs.weaponnum);
    }
}

/// `BotSetupForMovement`.
pub fn bot_setup_for_movement(imp: &mut dyn GameImport, bs: &BotState) {
    let ps = &bs.cur_ps;
    let mut initmove = BotInitMove {
        origin: ps.origin,
        velocity: ps.velocity,
        viewoffset: Vec3([0.0, 0.0, ps.viewheight as f32]),
        entitynum: bs.entitynum,
        client: bs.client,
        thinktime: bs.thinktime,
        presencetype: 0,
        viewangles: bs.viewangles,
        or_moveflags: 0,
    };
    // set the onground flag
    if ps.ground_entity_num != ENTITYNUM_NONE {
        initmove.or_moveflags |= MFL_ONGROUND;
    }
    // set the teleported flag
    if ps.pm_flags & PMF_TIME_KNOCKBACK != 0 && ps.pm_time > 0 {
        initmove.or_moveflags |= MFL_TELEPORTED;
    }
    // set the waterjump flag
    if ps.pm_flags & PMF_TIME_WATERJUMP != 0 && ps.pm_time > 0 {
        initmove.or_moveflags |= MFL_WATERJUMP;
    }
    // set presence type
    initmove.presencetype = if ps.pm_flags & PMF_DUCKED != 0 { PRESENCE_CROUCH } else { PRESENCE_NORMAL };
    if bs.walker > 0.5 {
        initmove.or_moveflags |= MFL_WALK;
    }
    imp.bot_init_move_state(bs.ms, &initmove);
}

/// `BotCheckItemPickup`: only does something with MISSIONPACK.
pub fn bot_check_item_pickup(_bs: &mut BotState, _oldinventory: &[i32; crate::ai_local::MAX_ITEMS]) {}

/// `BotUpdateInventory`.
pub fn bot_update_inventory(bs: &mut BotState) {
    let oldinventory = bs.inventory;
    let ps = bs.cur_ps;
    let inv = &mut bs.inventory;
    let has = |w: i32| i32::from(ps.stats[STAT_WEAPONS] & (1 << w) != 0);
    // armor
    inv[INVENTORY_ARMOR] = ps.stats[STAT_ARMOR];
    // weapons
    inv[INVENTORY_GAUNTLET] = has(WP_GAUNTLET);
    inv[INVENTORY_SHOTGUN] = has(WP_SHOTGUN);
    inv[INVENTORY_MACHINEGUN] = has(WP_MACHINEGUN);
    inv[INVENTORY_GRENADELAUNCHER] = has(WP_GRENADE_LAUNCHER);
    inv[INVENTORY_ROCKETLAUNCHER] = has(WP_ROCKET_LAUNCHER);
    inv[INVENTORY_LIGHTNING] = has(WP_LIGHTNING);
    inv[INVENTORY_RAILGUN] = has(WP_RAILGUN);
    inv[INVENTORY_PLASMAGUN] = has(WP_PLASMAGUN);
    inv[INVENTORY_BFG10K] = has(WP_BFG);
    inv[INVENTORY_GRAPPLINGHOOK] = has(WP_GRAPPLING_HOOK);
    // ammo
    inv[INVENTORY_SHELLS] = ps.ammo[WP_SHOTGUN as usize];
    inv[INVENTORY_BULLETS] = ps.ammo[WP_MACHINEGUN as usize];
    inv[INVENTORY_GRENADES] = ps.ammo[WP_GRENADE_LAUNCHER as usize];
    inv[INVENTORY_CELLS] = ps.ammo[WP_PLASMAGUN as usize];
    inv[INVENTORY_LIGHTNINGAMMO] = ps.ammo[WP_LIGHTNING as usize];
    inv[INVENTORY_ROCKETS] = ps.ammo[WP_ROCKET_LAUNCHER as usize];
    inv[INVENTORY_SLUGS] = ps.ammo[WP_RAILGUN as usize];
    inv[INVENTORY_BFGAMMO] = ps.ammo[WP_BFG as usize];
    // powerups
    inv[INVENTORY_HEALTH] = ps.stats[STAT_HEALTH];
    inv[INVENTORY_TELEPORTER] = i32::from(ps.stats[STAT_HOLDABLE_ITEM] == MODELINDEX_TELEPORTER);
    inv[INVENTORY_MEDKIT] = i32::from(ps.stats[STAT_HOLDABLE_ITEM] == MODELINDEX_MEDKIT);
    let pw = |p: i32| i32::from(ps.powerups[p as usize] != 0);
    inv[INVENTORY_QUAD] = pw(PW_QUAD);
    inv[INVENTORY_ENVIRONMENTSUIT] = pw(PW_BATTLESUIT);
    inv[INVENTORY_HASTE] = pw(PW_HASTE);
    inv[INVENTORY_INVISIBILITY] = pw(PW_INVIS);
    inv[INVENTORY_REGEN] = pw(PW_REGEN);
    inv[INVENTORY_FLIGHT] = pw(PW_FLIGHT);
    inv[INVENTORY_REDFLAG] = pw(PW_REDFLAG);
    inv[INVENTORY_BLUEFLAG] = pw(PW_BLUEFLAG);
    bot_check_item_pickup(bs, &oldinventory);
}

/// `BotUpdateBattleInventory`.
pub fn bot_update_battle_inventory(imp: &mut dyn GameImport, bs: &mut BotState, enemy: i32) {
    let entinfo = bot_entity_info(imp, enemy);
    let mut dir = entinfo.origin - bs.origin;
    bs.inventory[ENEMY_HEIGHT] = dir[2] as i32;
    dir[2] = 0.0;
    bs.inventory[ENEMY_HORIZONTAL_DIST] = dir.length() as i32;
    // FIXME: add num visible enemies and num visible team mates to the inventory
}

/// `BotBattleUseItems`.
pub fn bot_battle_use_items(g: &Game, imp: &mut dyn GameImport, bs: &BotState) {
    if bs.inventory[INVENTORY_HEALTH] < 40
        && bs.inventory[INVENTORY_TELEPORTER] > 0
        && bot_ctf_carrying_flag(g, bs) == CTF_FLAG_NONE
    {
        imp.ea_use(bs.client);
    }
    if bs.inventory[INVENTORY_HEALTH] < 60 && bs.inventory[INVENTORY_MEDKIT] > 0 {
        imp.ea_use(bs.client);
    }
}

/// `BotSetTeleportTime`.
pub fn bot_set_teleport_time(g: &Game, bs: &mut BotState) {
    if (bs.cur_ps.e_flags ^ bs.last_e_flags) & EF_TELEPORT_BIT != 0 {
        bs.teleport_time = float_time(g);
    }
    bs.last_e_flags = bs.cur_ps.e_flags;
}

/// `BotIsDead`.
pub fn bot_is_dead(bs: &BotState) -> bool {
    bs.cur_ps.pm_type == PM_DEAD
}

/// `BotIsObserver`.
pub fn bot_is_observer(imp: &mut dyn GameImport, bs: &BotState) -> bool {
    if bs.cur_ps.pm_type == PM_SPECTATOR {
        return true;
    }
    let buf = imp.get_configstring(CS_PLAYERS + bs.client as usize);
    atoi(info::value_for_key(&buf, "t")) == TEAM_SPECTATOR
}

/// `BotIntermission`.
pub fn bot_intermission(g: &Game, bs: &BotState) -> bool {
    // NOTE: we shouldn't be looking at the game code...
    if g.level.intermissiontime != 0 {
        return true;
    }
    bs.cur_ps.pm_type == PM_FREEZE || bs.cur_ps.pm_type == PM_INTERMISSION
}

/// `BotInLavaOrSlime`.
pub fn bot_in_lava_or_slime(imp: &mut dyn GameImport, bs: &BotState) -> bool {
    let mut feet = bs.origin;
    feet[2] -= 23.0;
    imp.aas_point_contents(feet) & (CONTENTS_LAVA | CONTENTS_SLIME) != 0
}

/// `BotCreateWayPoint`: `None` when the waypoint heap is exhausted.
pub fn bot_create_way_point(
    g: &mut Game,
    imp: &mut dyn GameImport,
    name: &str,
    origin: Vec3,
    areanum: i32,
) -> Option<BotWaypoint> {
    if g.ai_dmq3.free_waypoints == 0 {
        bot_print(imp, PRT_WARNING, "BotCreateWayPoint: Out of waypoints\n");
        return None;
    }
    g.ai_dmq3.free_waypoints -= 1;
    Some(BotWaypoint {
        inuse: false,
        name: name.chars().take(31).collect(),
        goal: BotGoal {
            origin,
            mins: Vec3([-8.0; 3]),
            maxs: Vec3([8.0; 3]),
            areanum,
            ..Default::default()
        },
    })
}

/// `BotFindWayPoint`: the index of the waypoint called `name`.
pub fn bot_find_way_point(waypoints: &[BotWaypoint], name: &str) -> Option<usize> {
    waypoints.iter().position(|wp| eq_nocase(&wp.name, name))
}

/// `BotFreeWaypoints`: returns the list to the heap.
pub fn bot_free_waypoints(g: &mut Game, wp: &mut Vec<BotWaypoint>) {
    g.ai_dmq3.free_waypoints = (g.ai_dmq3.free_waypoints + wp.len()).min(MAX_WAYPOINTS);
    wp.clear();
}

/// `BotInitWaypoints`.
pub fn bot_init_waypoints(g: &mut Game) {
    g.ai_dmq3.free_waypoints = MAX_WAYPOINTS;
}

/// `TeamPlayIsOn`.
pub fn team_play_is_on(g: &Game) -> bool {
    g.ai_dmq3.gametype >= GT_TEAM
}

/// `BotAggression`: `[0, 100]`.
pub fn bot_aggression(bs: &BotState) -> f32 {
    let inv = &bs.inventory;
    // if the bot has quad
    if inv[INVENTORY_QUAD] != 0 {
        // if the bot is not holding the gauntlet or the enemy is really nearby
        if bs.weaponnum != WP_GAUNTLET || inv[ENEMY_HORIZONTAL_DIST] < 80 {
            return 70.0;
        }
    }
    // if the enemy is located way higher than the bot
    if inv[ENEMY_HEIGHT] > 200 {
        return 0.0;
    }
    // if the bot is very low on health
    if inv[INVENTORY_HEALTH] < 60 {
        return 0.0;
    }
    // if the bot is low on health and has insufficient armor
    if inv[INVENTORY_HEALTH] < 80 && inv[INVENTORY_ARMOR] < 40 {
        return 0.0;
    }
    for (weapon, ammo, min, aggression) in [
        (INVENTORY_BFG10K, INVENTORY_BFGAMMO, 7, 100.0),
        (INVENTORY_RAILGUN, INVENTORY_SLUGS, 5, 95.0),
        (INVENTORY_LIGHTNING, INVENTORY_LIGHTNINGAMMO, 50, 90.0),
        (INVENTORY_ROCKETLAUNCHER, INVENTORY_ROCKETS, 5, 90.0),
        (INVENTORY_PLASMAGUN, INVENTORY_CELLS, 40, 85.0),
        (INVENTORY_GRENADELAUNCHER, INVENTORY_GRENADES, 10, 80.0),
        (INVENTORY_SHOTGUN, INVENTORY_SHELLS, 10, 50.0),
    ] {
        if inv[weapon] > 0 && inv[ammo] > min {
            return aggression;
        }
    }
    // otherwise the bot is not feeling too good
    0.0
}

/// `BotFeelingBad`.
pub fn bot_feeling_bad(bs: &BotState) -> f32 {
    if bs.weaponnum == WP_GAUNTLET {
        return 100.0;
    }
    if bs.inventory[INVENTORY_HEALTH] < 40 {
        return 100.0;
    }
    if bs.weaponnum == WP_MACHINEGUN {
        return 90.0;
    }
    if bs.inventory[INVENTORY_HEALTH] < 60 {
        return 80.0;
    }
    0.0
}

/// `BotWantsToRetreat`.
pub fn bot_wants_to_retreat(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    // always retreat when carrying a CTF flag
    if g.ai_dmq3.gametype == GT_CTF && bot_ctf_carrying_flag(g, bs) != CTF_FLAG_NONE {
        return true;
    }
    if bs.enemy >= 0 {
        // if the enemy is carrying a flag
        let entinfo = bot_entity_info(imp, bs.enemy);
        if entity_carries_flag(&entinfo) {
            return false;
        }
    }
    // if the bot is getting the flag
    if bs.ltgtype == LTG_GETFLAG {
        return true;
    }
    bot_aggression(bs) < 50.0
}

/// `BotWantsToChase`.
pub fn bot_wants_to_chase(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    if g.ai_dmq3.gametype == GT_CTF {
        // never chase when carrying a CTF flag
        if bot_ctf_carrying_flag(g, bs) != CTF_FLAG_NONE {
            return false;
        }
        // always chase if the enemy is carrying a flag
        let entinfo = bot_entity_info(imp, bs.enemy);
        if entity_carries_flag(&entinfo) {
            return true;
        }
    }
    // if the bot is getting the flag
    if bs.ltgtype == LTG_GETFLAG {
        return false;
    }
    bot_aggression(bs) > 50.0
}

/// `BotWantsToHelp`.
pub fn bot_wants_to_help(_bs: &BotState) -> bool {
    true
}

/// `BotCanAndWantsToRocketJump`.
pub fn bot_can_and_wants_to_rocket_jump(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    let inv = &bs.inventory;
    // if rocket jumping is disabled
    if g.ai_dmq3.bot_rocketjump.integer == 0 {
        return false;
    }
    // if no rocket launcher, low on rockets, with the Quad or low on health
    if inv[INVENTORY_ROCKETLAUNCHER] <= 0
        || inv[INVENTORY_ROCKETS] < 3
        || inv[INVENTORY_QUAD] != 0
        || inv[INVENTORY_HEALTH] < 60
    {
        return false;
    }
    // if not full health and insufficient armor
    if inv[INVENTORY_HEALTH] < 90 && inv[INVENTORY_ARMOR] < 40 {
        return false;
    }
    let rocketjumper = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_WEAPONJUMPING, 0.0, 1.0);
    rocketjumper >= 0.5
}

/// `BotHasPersistantPowerupAndWeapon` (without MISSIONPACK the powerup
/// check is skipped; the MISSIONPACK weapon slots are always empty).
pub fn bot_has_persistant_powerup_and_weapon(bs: &BotState) -> bool {
    let inv = &bs.inventory;
    // if the bot is very low on health
    if inv[INVENTORY_HEALTH] < 60 {
        return false;
    }
    // if the bot is low on health and has insufficient armor
    if inv[INVENTORY_HEALTH] < 80 && inv[INVENTORY_ARMOR] < 40 {
        return false;
    }
    [
        (INVENTORY_BFG10K, INVENTORY_BFGAMMO, 7),
        (INVENTORY_RAILGUN, INVENTORY_SLUGS, 5),
        (INVENTORY_LIGHTNING, INVENTORY_LIGHTNINGAMMO, 50),
        (INVENTORY_ROCKETLAUNCHER, INVENTORY_ROCKETS, 5),
        (INVENTORY_NAILGUN, INVENTORY_NAILS, 5),
        (INVENTORY_PROXLAUNCHER, INVENTORY_MINES, 5),
        (INVENTORY_CHAINGUN, INVENTORY_BELT, 40),
        (INVENTORY_PLASMAGUN, INVENTORY_CELLS, 20),
    ]
    .iter()
    .any(|&(w, a, min)| inv[w] > 0 && inv[a] > min)
}

/// `BotGoCamp`.
pub fn bot_go_camp(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, goal: &BotGoal) {
    bs.decisionmaker = bs.client;
    // set message time to zero so bot will NOT show any message
    bs.teammessage_time = 0.0;
    // set the ltg type
    bs.ltgtype = LTG_CAMP;
    // set the team goal
    bs.teamgoal = *goal;
    // get the team goal time
    let camper = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CAMPER, 0.0, 1.0);
    bs.teamgoal_time = if camper > 0.99 {
        float_time(g) + 99999.0
    } else {
        float_time(g) + 120.0 + 180.0 * camper + random(g) * 15.0
    };
    // set the last time the bot started camping
    bs.camp_time = float_time(g);
    // the teammate that requested the camping
    bs.teammate = 0;
    // do NOT type arrive message
    bs.arrive_time = 1.0;
}

/// `BotWantsToCamp`.
pub fn bot_wants_to_camp(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    let camper = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CAMPER, 0.0, 1.0);
    if camper < 0.1 {
        return false;
    }
    // if the bot has a team goal
    if matches!(
        bs.ltgtype,
        LTG_TEAMHELP
            | LTG_TEAMACCOMPANY
            | LTG_DEFENDKEYAREA
            | LTG_GETFLAG
            | LTG_RUSHBASE
            | LTG_CAMP
            | LTG_CAMPORDER
            | LTG_PATROL
    ) {
        return false;
    }
    // if camped recently
    if bs.camp_time > float_time(g) - 60.0 + 300.0 * (1.0 - camper) {
        return false;
    }
    if random(g) > camper {
        bs.camp_time = float_time(g);
        return false;
    }
    // if the bot isn't healthy anough
    if bot_aggression(bs) < 50.0 {
        return false;
    }
    // the bot should have at least have the rocket launcher, the railgun or the bfg10k with some ammo
    // ioq3 fix: test the rocket count (retail indexes inventory[INVENTORY_ROCKETS < 10]).
    let inv = &bs.inventory;
    if (inv[INVENTORY_ROCKETLAUNCHER] <= 0 || inv[INVENTORY_ROCKETS] < 10)
        && (inv[INVENTORY_RAILGUN] <= 0 || inv[INVENTORY_SLUGS] < 10)
        && (inv[INVENTORY_BFG10K] <= 0 || inv[INVENTORY_BFGAMMO] < 10)
    {
        return false;
    }
    // find the closest camp spot
    let mut besttraveltime = 99999;
    let mut bestgoal = BotGoal::default();
    let mut next = imp.bot_get_next_camp_spot_goal(0);
    while let Some((cs, goal)) = next {
        if cs == 0 {
            break;
        }
        let traveltime = imp.aas_area_travel_time_to_goal_area(bs.areanum, Some(bs.origin), goal.areanum, TFL_DEFAULT);
        if traveltime != 0 && traveltime < besttraveltime {
            besttraveltime = traveltime;
            bestgoal = goal;
        }
        next = imp.bot_get_next_camp_spot_goal(cs);
    }
    if besttraveltime > 150 {
        return false;
    }
    // ok found a camp spot, go camp there
    bot_go_camp(g, imp, bs, &bestgoal);
    bs.ordered = false;
    true
}

/// `BotDontAvoid`.
pub fn bot_dont_avoid(imp: &mut dyn GameImport, bs: &BotState, itemname: &str) {
    let mut goal = imp.bot_get_level_item_goal(-1, itemname);
    while let Some(gl) = goal {
        imp.bot_remove_from_avoid_goals(bs.gs, gl.number);
        goal = imp.bot_get_level_item_goal(gl.number, itemname);
    }
}

/// `BotGoForPowerups`.
pub fn bot_go_for_powerups(imp: &mut dyn GameImport, bs: &mut BotState) {
    // don't avoid any of the powerups anymore
    for item in ["Quad Damage", "Regeneration", "Battle Suit", "Speed", "Invisibility"] {
        bot_dont_avoid(imp, bs, item);
    }
    // reset the long term goal time so the bot will go for the powerup
    // NOTE: the long term goal type doesn't change
    bs.ltg_time = 0.0;
}

/// `BotRoamGoal`.
pub fn bot_roam_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState) -> Vec3 {
    let mut bestorg = bs.origin;
    for _ in 0..10 {
        // start at the bot origin
        bestorg = bs.origin;
        let rnd = random(g);
        if rnd > 0.25 {
            // add a random value to the x-coordinate
            if random(g) < 0.5 {
                bestorg[0] -= 800.0 * random(g) + 100.0;
            } else {
                bestorg[0] += 800.0 * random(g) + 100.0;
            }
        }
        if rnd < 0.75 {
            // add a random value to the y-coordinate
            if random(g) < 0.5 {
                bestorg[1] -= 800.0 * random(g) + 100.0;
            } else {
                bestorg[1] += 800.0 * random(g) + 100.0;
            }
        }
        // add a random value to the z-coordinate (NOTE: 48 = maxjump?)
        bestorg[2] += 2.0 * 48.0 * crandom(g);
        // trace a line from the origin to the roam target
        let trace = imp.trace(bs.origin, Vec3::ZERO, Vec3::ZERO, bestorg, bs.entitynum, MASK_SOLID);
        // direction and length towards the roam target
        let mut dir = trace.endpos - bs.origin;
        let len = dir.normalize();
        // if the roam target is far away anough
        if len > 200.0 {
            // the roam target is in the given direction before walls
            dir = dir * (len * trace.fraction - 40.0);
            bestorg = bs.origin + dir;
            // get the coordinates of the floor below the roam target
            let mut belowbestorg = bestorg;
            belowbestorg[2] -= 800.0;
            let mut trace = imp.trace(bestorg, Vec3::ZERO, Vec3::ZERO, belowbestorg, bs.entitynum, MASK_SOLID);
            if !trace.startsolid {
                trace.endpos[2] += 1.0;
                let pc = imp.point_contents(trace.endpos, bs.entitynum);
                if pc & (CONTENTS_LAVA | CONTENTS_SLIME) == 0 {
                    return bestorg;
                }
            }
        }
    }
    bestorg
}

/// `BotAttackMove`.
pub fn bot_attack_move(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, tfl: i32) -> BotMoveResult {
    let up = Vec3([0.0, 0.0, 1.0]);
    let attackentity = bs.enemy;
    if bs.attackchase_time > float_time(g) {
        // create the chase goal
        let goal = BotGoal {
            entitynum: attackentity,
            areanum: bs.lastenemyareanum,
            origin: bs.lastenemyorigin,
            mins: Vec3([-8.0; 3]),
            maxs: Vec3([8.0; 3]),
            ..Default::default()
        };
        // initialize the movement state
        bot_setup_for_movement(imp, bs);
        // move towards the goal
        return imp.bot_move_to_goal(bs.ms, Some(&goal), tfl);
    }
    let moveresult = BotMoveResult::default();
    let attack_skill = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_ATTACK_SKILL, 0.0, 1.0);
    let jumper = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_JUMPER, 0.0, 1.0);
    let croucher = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CROUCHER, 0.0, 1.0);
    // if the bot is really stupid
    if attack_skill < 0.2 {
        return moveresult;
    }
    // initialize the movement state
    bot_setup_for_movement(imp, bs);
    // get the enemy entity info
    let entinfo = bot_entity_info(imp, attackentity);
    // direction towards the enemy
    let mut forward = entinfo.origin - bs.origin;
    // the distance towards the enemy
    let dist = forward.normalize();
    let backward = -forward;
    // walk, crouch or jump
    let mut movetype = MOVE_WALK;
    if bs.attackcrouch_time < float_time(g) - 1.0 {
        if random(g) < jumper {
            movetype = MOVE_JUMP;
        }
        // wait at least one second before crouching again
        else if bs.attackcrouch_time < float_time(g) - 1.0 && random(g) < croucher {
            bs.attackcrouch_time = float_time(g) + croucher * 5.0;
        }
    }
    if bs.attackcrouch_time > float_time(g) {
        movetype = MOVE_CROUCH;
    }
    // if the bot should jump
    if movetype == MOVE_JUMP {
        // if jumped last frame
        if bs.attackjump_time > float_time(g) {
            movetype = MOVE_WALK;
        } else {
            bs.attackjump_time = float_time(g) + 1.0;
        }
    }
    let (attack_dist, attack_range) = if bs.cur_ps.weapon == WP_GAUNTLET {
        (0.0, 0.0)
    } else {
        (IDEAL_ATTACKDIST, 40.0)
    };
    // if the bot is stupid
    if attack_skill <= 0.4 {
        // just walk to or away from the enemy
        if dist > attack_dist + attack_range && imp.bot_move_in_direction(bs.ms, forward, 400.0, movetype) {
            return moveresult;
        }
        if dist < attack_dist - attack_range && imp.bot_move_in_direction(bs.ms, backward, 400.0, movetype) {
            return moveresult;
        }
        return moveresult;
    }
    // increase the strafe time
    bs.attackstrafe_time += bs.thinktime;
    // get the strafe change time
    let mut strafechange_time = 0.4 + (1.0 - attack_skill) * 0.2;
    if attack_skill > 0.7 {
        strafechange_time += crandom(g) * 0.2;
    }
    // if the strafe direction should be changed
    if bs.attackstrafe_time > strafechange_time {
        // some magic number :)
        if random(g) > 0.935 {
            // flip the strafe direction
            bs.flags ^= BFL_STRAFERIGHT;
            bs.attackstrafe_time = 0.0;
        }
    }
    for _ in 0..2 {
        let mut hordir = Vec3([forward[0], forward[1], 0.0]);
        hordir.normalize();
        // get the sideward vector
        let mut sideward = hordir.cross(up);
        // reverse the vector depending on the strafe direction
        if bs.flags & BFL_STRAFERIGHT != 0 {
            sideward = -sideward;
        }
        // randomly go back a little
        if random(g) > 0.9 {
            sideward = sideward + backward;
        } else {
            // walk forward or backward to get at the ideal attack distance
            if dist > attack_dist + attack_range {
                sideward = sideward + forward;
            } else if dist < attack_dist - attack_range {
                sideward = sideward + backward;
            }
        }
        // perform the movement
        if imp.bot_move_in_direction(bs.ms, sideward, 400.0, movetype) {
            return moveresult;
        }
        // movement failed, flip the strafe direction
        bs.flags ^= BFL_STRAFERIGHT;
        bs.attackstrafe_time = 0.0;
    }
    // bot couldn't do any usefull movement
    let _ = &mut forward;
    moveresult
}

/// `BotSameTeam`.
///
/// ioq3 fix: compares the session teams instead of the configstrings.
pub fn bot_same_team(g: &Game, bs: &BotState, entnum: i32) -> bool {
    if bs.client < 0 || bs.client as usize >= MAX_CLIENTS {
        return false;
    }
    if entnum < 0 || entnum as usize >= MAX_CLIENTS {
        return false;
    }
    if g.ai_dmq3.gametype >= GT_TEAM {
        return g.clients[bs.client as usize].sess.session_team == g.clients[entnum as usize].sess.session_team;
    }
    false
}

/// `InFieldOfVision`.
pub fn in_field_of_vision(viewangles: Vec3, fov: f32, mut angles: Vec3) -> bool {
    for i in 0..2 {
        let angle = angle_mod_vm(viewangles[i]);
        angles[i] = angle_mod_vm(angles[i]);
        let mut diff = angles[i] - angle;
        if angles[i] > angle {
            if diff > 180.0 {
                diff -= 360.0;
            }
        } else if diff < -180.0 {
            diff += 360.0;
        }
        if diff > 0.0 {
            if diff > fov * 0.5 {
                return false;
            }
        } else if diff < -fov * 0.5 {
            return false;
        }
    }
    true
}

/// `BotEntityVisible`: visibility in `[0, 1]` taking fog and water
/// surfaces into account.
///
/// ioq3 fix: invalid entities are not visible. As in C (`BotAI_Trace`
/// leaves `contents` 0) the "trace through water" branch never runs.
pub fn bot_entity_visible(imp: &mut dyn GameImport, viewer: i32, eye: Vec3, viewangles: Vec3, fov: f32, ent: i32) -> f32 {
    const LIQUID: i32 = CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER;
    // calculate middle of bounding box
    let entinfo = bot_entity_info(imp, ent);
    if entinfo.valid == 0 {
        return 0.0;
    }
    let mut middle = (entinfo.mins + entinfo.maxs) * 0.5 + entinfo.origin;
    // check if entity is within field of vision
    let entangles = vec_to_angles(middle - eye);
    if !in_field_of_vision(viewangles, fov, entangles) {
        return 0.0;
    }
    let pc = imp.aas_point_contents(eye);
    let infog = pc & CONTENTS_FOG != 0;
    let inwater = pc & LIQUID != 0;
    let mut bestvis = 0.0f32;
    for i in 0..3 {
        let mut contents_mask = CONTENTS_SOLID | CONTENTS_PLAYERCLIP;
        let mut passent = viewer;
        let mut hitent = ent;
        let mut start = eye;
        let mut end = middle;
        // if the entity is in water, lava or slime
        if imp.aas_point_contents(middle) & LIQUID != 0 {
            contents_mask |= LIQUID;
        }
        // if eye is in water, lava or slime
        if inwater {
            if contents_mask & LIQUID == 0 {
                passent = ent;
                hitent = viewer;
                start = middle;
                end = eye;
            }
            contents_mask ^= LIQUID;
        }
        // trace from start to end
        let trace = imp.trace(start, Vec3::ZERO, Vec3::ZERO, end, passent, contents_mask);
        // if water was hit (never: the bsp trace contents are always 0)
        let waterfactor = 1.0;
        // if a full trace or the hitent was hit
        if trace.fraction >= 1.0 || trace.entity_num == hitent {
            // check for fog, assuming there's only one fog brush where
            // either the viewer or the entity is in or both are in
            let otherinfog = imp.aas_point_contents(middle) & CONTENTS_FOG != 0;
            let squaredfogdist = if infog && otherinfog {
                (trace.endpos - eye).length_squared()
            } else if infog {
                let t = imp.trace(trace.endpos, Vec3::ZERO, Vec3::ZERO, eye, viewer, CONTENTS_FOG);
                (eye - t.endpos).length_squared()
            } else if otherinfog {
                let end = trace.endpos;
                let t = imp.trace(eye, Vec3::ZERO, Vec3::ZERO, end, viewer, CONTENTS_FOG);
                (end - t.endpos).length_squared()
            } else {
                // if the entity and the viewer are not in fog assume there's no fog in between
                0.0
            };
            // decrease visibility with the view distance through fog
            let mut vis = 1.0 / (squaredfogdist * 0.001).max(1.0);
            // if entering water visibility is reduced
            vis *= waterfactor;
            if vis > bestvis {
                bestvis = vis;
            }
            // if pretty much no fog
            if bestvis >= 0.95 {
                return bestvis;
            }
        }
        // check bottom and top of bounding box as well
        if i == 0 {
            middle[2] += entinfo.mins[2];
        } else if i == 1 {
            middle[2] += entinfo.maxs[2] - entinfo.mins[2];
        }
    }
    bestvis
}

/// `BotFindEnemy`: true (and `bs.enemy` set) when an enemy is found.
pub fn bot_find_enemy(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, curenemy: i32) -> bool {
    let alertness = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_ALERTNESS, 0.0, 1.0);
    let easyfragger = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_EASY_FRAGGER, 0.0, 1.0);
    // check if the health decreased
    let healthdecrease = bs.lasthealth > bs.inventory[INVENTORY_HEALTH];
    // remember the current health value
    bs.lasthealth = bs.inventory[INVENTORY_HEALTH];
    let cursquaredist = if curenemy >= 0 {
        let curenemyinfo = bot_entity_info(imp, curenemy);
        if entity_carries_flag(&curenemyinfo) {
            return false;
        }
        (curenemyinfo.origin - bs.origin).length_squared()
    } else {
        0.0
    };
    // ioq3 fix: loop over level.maxclients.
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) as i32 {
        if i == bs.client {
            continue;
        }
        // if it's the current enemy
        if i == curenemy {
            continue;
        }
        // ioq3 fix: skip enemies with targeting disabled (notarget).
        if g.ents[i as usize].flags & crate::local::FL_NOTARGET != 0 {
            continue;
        }
        let entinfo = bot_entity_info(imp, i);
        if entinfo.valid == 0 {
            continue;
        }
        // if the enemy isn't dead and the enemy isn't the bot self
        if entity_is_dead(g, imp, &entinfo) || entinfo.number == bs.entitynum {
            continue;
        }
        // if the enemy is invisible and not shooting
        if entity_is_invisible(&entinfo) && !entity_is_shooting(&entinfo) {
            continue;
        }
        // if not an easy fragger don't shoot at chatting players
        if easyfragger < 0.5 && entity_is_chatting(&entinfo) {
            continue;
        }
        if g.ai_dmq3.lastteleport_time > float_time(g) - 3.0
            && (entinfo.origin - g.ai_dmq3.lastteleport_origin).length_squared() < square(70.0)
        {
            continue;
        }
        // calculate the distance towards the enemy
        let squaredist = (entinfo.origin - bs.origin).length_squared();
        // if this entity is not carrying a flag
        // if this enemy is further away than the current one
        if !entity_carries_flag(&entinfo) && curenemy >= 0 && squaredist > cursquaredist {
            continue;
        }
        // if the bot has no
        if squaredist > square(900.0 + alertness * 4000.0) {
            continue;
        }
        // if on the same team
        if bot_same_team(g, bs, i) {
            continue;
        }
        // if the bot's health decreased or the enemy is shooting
        let f = if curenemy < 0 && (healthdecrease || entity_is_shooting(&entinfo)) {
            360.0
        } else {
            90.0 + 90.0 - (90.0 - squaredist.min(square(810.0)) / (810.0 * 9.0))
        };
        // check if the enemy is visible
        let vis = bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, f, i);
        if vis <= 0.0 {
            continue;
        }
        // if the enemy is quite far away, not shooting and the bot is not damaged
        if curenemy < 0 && squaredist > square(100.0) && !healthdecrease && !entity_is_shooting(&entinfo) {
            // check if we can avoid this enemy
            let angles = vec_to_angles(bs.origin - entinfo.origin);
            // if the bot isn't in the fov of the enemy
            if !in_field_of_vision(entinfo.angles, 90.0, angles) {
                // update some stuff for this enemy
                bot_update_battle_inventory(imp, bs, i);
                // if the bot doesn't really want to fight
                if bot_wants_to_retreat(g, imp, bs) {
                    continue;
                }
            }
        }
        // found an enemy
        bs.enemy = entinfo.number;
        bs.enemysight_time = if curenemy >= 0 { float_time(g) - 2.0 } else { float_time(g) };
        bs.enemysuicide = false;
        bs.enemydeath_time = 0.0;
        bs.enemyvisible_time = float_time(g);
        return true;
    }
    false
}

/// The flag carrier searches of `BotTeamFlagCarrierVisible`,
/// `BotTeamFlagCarrier` and `BotEnemyFlagCarrierVisible`.
fn bot_flag_carrier(g: &Game, imp: &mut dyn GameImport, bs: &BotState, same_team: bool, visible: bool) -> i32 {
    // ioq3 fix: loop over level.maxclients.
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) as i32 {
        if i == bs.client {
            continue;
        }
        let entinfo = bot_entity_info(imp, i);
        // if this player is active
        if entinfo.valid == 0 {
            continue;
        }
        // if this player is carrying a flag
        if !entity_carries_flag(&entinfo) {
            continue;
        }
        // if the flag carrier is (not) on the same team
        if bot_same_team(g, bs, i) != same_team {
            continue;
        }
        // if the flag carrier is not visible
        if visible && bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, i) <= 0.0 {
            continue;
        }
        return i;
    }
    -1
}

/// `BotTeamFlagCarrierVisible`.
pub fn bot_team_flag_carrier_visible(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> i32 {
    bot_flag_carrier(g, imp, bs, true, true)
}

/// `BotTeamFlagCarrier`.
pub fn bot_team_flag_carrier(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> i32 {
    bot_flag_carrier(g, imp, bs, true, false)
}

/// `BotEnemyFlagCarrierVisible`.
pub fn bot_enemy_flag_carrier_visible(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> i32 {
    bot_flag_carrier(g, imp, bs, false, true)
}

/// `BotVisibleTeamMatesAndEnemies`: `(teammates, enemies)` (as in C only
/// flag carriers are counted).
pub fn bot_visible_team_mates_and_enemies(g: &Game, imp: &mut dyn GameImport, bs: &BotState, range: f32) -> (i32, i32) {
    let (mut teammates, mut enemies) = (0, 0);
    // ioq3 fix: loop over level.maxclients.
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) as i32 {
        if i == bs.client {
            continue;
        }
        let entinfo = bot_entity_info(imp, i);
        // if this player is active
        if entinfo.valid == 0 {
            continue;
        }
        // if this player is carrying a flag
        if !entity_carries_flag(&entinfo) {
            continue;
        }
        // if not within range
        if (entinfo.origin - bs.origin).length_squared() > square(range) {
            continue;
        }
        // if the flag carrier is not visible
        if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, i) <= 0.0 {
            continue;
        }
        // if the flag carrier is on the same team
        if bot_same_team(g, bs, i) {
            teammates += 1;
        } else {
            enemies += 1;
        }
    }
    (teammates, enemies)
}

/// `BotAimAtEnemy`.
pub fn bot_aim_at_enemy(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let mins = Vec3([-4.0; 3]);
    let maxs = Vec3([4.0; 3]);
    // if the bot has no enemy
    if bs.enemy < 0 {
        return;
    }
    // get the enemy entity information
    let entinfo = bot_entity_info(imp, bs.enemy);
    // if this is not a player (should be an obelisk)
    if bs.enemy as usize >= MAX_CLIENTS {
        // if the obelisk is visible
        let target = entinfo.origin;
        // aim at the obelisk
        bs.ideal_viewangles = vec_to_angles(target - bs.eye);
        // set the aim target before trying to attack
        bs.aimtarget = target;
        return;
    }
    let c = bs.character;
    let mut aim_skill = imp.characteristic_bfloat(c, CHARACTERISTIC_AIM_SKILL, 0.0, 1.0);
    let mut aim_accuracy = imp.characteristic_bfloat(c, CHARACTERISTIC_AIM_ACCURACY, 0.0, 1.0);
    if aim_skill > 0.95 {
        // don't aim too early
        let reactiontime = 0.5 * imp.characteristic_bfloat(c, CHARACTERISTIC_REACTIONTIME, 0.0, 1.0);
        if bs.enemysight_time > float_time(g) - reactiontime {
            return;
        }
        if bs.teleport_time > float_time(g) - reactiontime {
            return;
        }
    }
    // get the weapon information
    let wi = imp.bot_get_weapon_info(bs.ws, bs.weaponnum).unwrap_or_default();
    // get the weapon specific aim accuracy and or aim skill
    let (acc, skill) = match wi.number {
        WP_MACHINEGUN => (Some(CHARACTERISTIC_AIM_ACCURACY_MACHINEGUN), None),
        WP_SHOTGUN => (Some(CHARACTERISTIC_AIM_ACCURACY_SHOTGUN), None),
        WP_GRENADE_LAUNCHER => (
            Some(CHARACTERISTIC_AIM_ACCURACY_GRENADELAUNCHER),
            Some(CHARACTERISTIC_AIM_SKILL_GRENADELAUNCHER),
        ),
        WP_ROCKET_LAUNCHER => (
            Some(CHARACTERISTIC_AIM_ACCURACY_ROCKETLAUNCHER),
            Some(CHARACTERISTIC_AIM_SKILL_ROCKETLAUNCHER),
        ),
        WP_LIGHTNING => (Some(CHARACTERISTIC_AIM_ACCURACY_LIGHTNING), None),
        WP_RAILGUN => (Some(CHARACTERISTIC_AIM_ACCURACY_RAILGUN), None),
        WP_PLASMAGUN => (
            Some(CHARACTERISTIC_AIM_ACCURACY_PLASMAGUN),
            Some(CHARACTERISTIC_AIM_SKILL_PLASMAGUN),
        ),
        WP_BFG => (Some(CHARACTERISTIC_AIM_ACCURACY_BFG10K), Some(CHARACTERISTIC_AIM_SKILL_BFG10K)),
        _ => (None, None),
    };
    if let Some(acc) = acc {
        aim_accuracy = imp.characteristic_bfloat(c, acc, 0.0, 1.0);
    }
    if let Some(skill) = skill {
        aim_skill = imp.characteristic_bfloat(c, skill, 0.0, 1.0);
    }
    if aim_accuracy <= 0.0 {
        aim_accuracy = 0.0001;
    }
    // get the enemy entity information
    let entinfo = bot_entity_info(imp, bs.enemy);
    // if the enemy is invisible then shoot crappy most of the time
    if entity_is_invisible(&entinfo) && random(g) > 0.1 {
        aim_accuracy *= 0.4;
    }
    let enemyvelocity = (entinfo.origin - entinfo.lastvisorigin) * (1.0 / entinfo.update_time);
    // enemy origin and velocity is remembered every 0.5 seconds
    if bs.enemyposition_time < float_time(g) {
        bs.enemyposition_time = float_time(g) + 0.5;
        bs.enemyvelocity = enemyvelocity;
        bs.enemyorigin = entinfo.origin;
    }
    // if not extremely skilled
    if aim_skill < 0.9 {
        let dir = entinfo.origin - bs.enemyorigin;
        // if the enemy moved a bit
        // if the enemy changed direction
        if dir.length_squared() > square(48.0) && bs.enemyvelocity.dot(enemyvelocity) < 0.0 {
            // aim accuracy should be worse now
            aim_accuracy *= 0.7;
        }
    }
    // check visibility of enemy
    let enemyvisible = bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.enemy) != 0.0;
    let mut bestorigin;
    // if the enemy is visible
    if enemyvisible {
        bestorigin = entinfo.origin;
        bestorigin[2] += 8.0;
        // get the start point shooting from
        // NOTE: the x and y projectile start offsets are ignored
        let mut start = bs.origin;
        start[2] += bs.cur_ps.viewheight as f32;
        start[2] += wi.offset[2];
        let trace = imp.trace(start, mins, maxs, bestorigin, bs.entitynum, MASK_SHOT);
        // if the enemy is NOT hit
        if trace.fraction <= 1.0 && trace.entity_num != entinfo.number {
            bestorigin[2] += 16.0;
        }
        // if it is not an instant hit weapon the bot might want to predict the enemy
        if wi.speed != 0.0 {
            let dist = (bestorigin - bs.origin).length();
            let dir = entinfo.origin - bs.enemyorigin;
            // if the enemy is NOT pretty far away and strafing just small steps left and right
            if !(dist > 100.0 && dir.length_squared() < square(32.0)) {
                // if skilled anough do exact prediction
                if aim_skill > 0.8 && bs.cur_ps.weaponstate == WEAPON_READY {
                    // distance towards the enemy
                    let dist = (entinfo.origin - bs.origin).length();
                    // direction the enemy is moving in
                    let dir = (entinfo.origin - entinfo.lastvisorigin) * (1.0 / entinfo.update_time);
                    let mut origin = entinfo.origin;
                    origin[2] += 1.0;
                    let (_, mv) = imp.aas_predict_client_movement(
                        bs.enemy,
                        origin,
                        PRESENCE_CROUCH,
                        false,
                        dir,
                        Vec3::ZERO,
                        0,
                        (dist * 10.0 / wi.speed) as i32,
                        0.1,
                        0,
                        0,
                        false,
                    );
                    bestorigin = mv.endpos;
                }
                // if not that skilled do linear prediction
                else if aim_skill > 0.4 {
                    // distance towards the enemy
                    let dist = (entinfo.origin - bs.origin).length();
                    // direction the enemy is moving in
                    let mut dir = entinfo.origin - entinfo.lastvisorigin;
                    dir[2] = 0.0;
                    let speed = dir.normalize() / entinfo.update_time;
                    // best spot to aim at
                    bestorigin = entinfo.origin + dir * ((dist / wi.speed) * speed);
                }
            }
        }
        // if the projectile does radial damage
        // if the enemy isn't standing significantly higher than the bot
        if aim_skill > 0.6 && wi.proj.damagetype & DAMAGETYPE_RADIAL != 0 && entinfo.origin[2] < bs.origin[2] + 16.0 {
            // try to aim at the ground in front of the enemy
            let mut end = entinfo.origin;
            end[2] -= 64.0;
            let trace = imp.trace(entinfo.origin, Vec3::ZERO, Vec3::ZERO, end, entinfo.number, MASK_SHOT);
            let mut groundtarget = bestorigin;
            groundtarget[2] = if trace.startsolid { entinfo.origin[2] - 16.0 } else { trace.endpos[2] - 8.0 };
            // trace a line from projectile start to ground target
            let mut trace = imp.trace(start, Vec3::ZERO, Vec3::ZERO, groundtarget, bs.entitynum, MASK_SHOT);
            // if hitpoint is not vertically too far from the ground target
            // if the hitpoint is near anough the ground target
            // if the hitpoint is far anough from the bot
            if (trace.endpos[2] - groundtarget[2]).abs() < 50.0
                && (trace.endpos - groundtarget).length_squared() < square(60.0)
                && (trace.endpos - start).length_squared() > square(100.0)
            {
                // check if the bot is visible from the ground target
                trace.endpos[2] += 1.0;
                let t = imp.trace(trace.endpos, Vec3::ZERO, Vec3::ZERO, entinfo.origin, entinfo.number, MASK_SHOT);
                if t.fraction >= 1.0 {
                    bestorigin = groundtarget;
                }
            }
        }
        bestorigin[0] += 20.0 * crandom(g) * (1.0 - aim_accuracy);
        bestorigin[1] += 20.0 * crandom(g) * (1.0 - aim_accuracy);
        bestorigin[2] += 10.0 * crandom(g) * (1.0 - aim_accuracy);
    } else {
        bestorigin = bs.lastenemyorigin;
        bestorigin[2] += 8.0;
        // if the bot is skilled anough
        // do prediction shots around corners
        if aim_skill > 0.5 && matches!(wi.number, WP_BFG | WP_ROCKET_LAUNCHER | WP_GRENADE_LAUNCHER) {
            // create the chase goal
            let goal = BotGoal {
                entitynum: bs.client,
                areanum: bs.areanum,
                origin: bs.eye,
                mins: Vec3([-8.0; 3]),
                maxs: Vec3([8.0; 3]),
                ..Default::default()
            };
            if let Some(target) =
                imp.bot_predict_visible_position(bs.lastenemyorigin, bs.lastenemyareanum, Some(&goal), TFL_DEFAULT)
                && (target - bs.eye).length_squared() > square(80.0)
            {
                bestorigin = target;
                bestorigin[2] -= 20.0;
            }
            aim_accuracy = 1.0;
        }
    }
    if enemyvisible {
        let trace = imp.trace(bs.eye, Vec3::ZERO, Vec3::ZERO, bestorigin, bs.entitynum, MASK_SHOT);
        bs.aimtarget = trace.endpos;
    } else {
        bs.aimtarget = bestorigin;
    }
    // get aim direction
    let mut dir = bestorigin - bs.eye;
    if matches!(wi.number, WP_MACHINEGUN | WP_SHOTGUN | WP_LIGHTNING | WP_RAILGUN) {
        // distance towards the enemy
        let dist = dir.length().min(150.0);
        let f = 0.6 + dist / 150.0 * 0.4;
        aim_accuracy *= f;
    }
    // add some random stuff to the aim direction depending on the aim accuracy
    if aim_accuracy < 0.8 {
        dir.normalize();
        for i in 0..3 {
            dir[i] += 0.3 * crandom(g) * (1.0 - aim_accuracy);
        }
    }
    // set the ideal view angles
    bs.ideal_viewangles = vec_to_angles(dir);
    // take the weapon spread into account for lower skilled bots
    bs.ideal_viewangles[PITCH] += 6.0 * wi.vspread * crandom(g) * (1.0 - aim_accuracy);
    bs.ideal_viewangles[PITCH] = angle_mod_vm(bs.ideal_viewangles[PITCH]);
    bs.ideal_viewangles[YAW] += 6.0 * wi.hspread * crandom(g) * (1.0 - aim_accuracy);
    bs.ideal_viewangles[YAW] = angle_mod_vm(bs.ideal_viewangles[YAW]);
    // if the bots should be really challenging
    // if the bot is really accurate and has the enemy in view for some time
    if g.ai_dmq3.bot_challenge.integer != 0 && aim_accuracy > 0.9 && bs.enemysight_time < float_time(g) - 1.0 {
        // set the view angles directly
        if bs.ideal_viewangles[PITCH] > 180.0 {
            bs.ideal_viewangles[PITCH] -= 360.0;
        }
        bs.viewangles = bs.ideal_viewangles;
        imp.ea_view(bs.client, bs.viewangles);
    }
}

/// `BotCheckAttack`.
pub fn bot_check_attack(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let mins = Vec3([-8.0; 3]);
    let maxs = Vec3([8.0; 3]);
    let attackentity = bs.enemy;
    let c = bs.character;
    let reactiontime = imp.characteristic_bfloat(c, CHARACTERISTIC_REACTIONTIME, 0.0, 1.0);
    if bs.enemysight_time > float_time(g) - reactiontime {
        return;
    }
    if bs.teleport_time > float_time(g) - reactiontime {
        return;
    }
    // if changing weapons
    if bs.weaponchange_time > float_time(g) - 0.1 {
        return;
    }
    // check fire throttle characteristic
    if bs.firethrottlewait_time > float_time(g) {
        return;
    }
    let firethrottle = imp.characteristic_bfloat(c, CHARACTERISTIC_FIRETHROTTLE, 0.0, 1.0);
    if bs.firethrottleshoot_time < float_time(g) {
        if random(g) > firethrottle {
            bs.firethrottlewait_time = float_time(g) + firethrottle;
            bs.firethrottleshoot_time = 0.0;
        } else {
            bs.firethrottleshoot_time = float_time(g) + 1.0 - firethrottle;
            bs.firethrottlewait_time = 0.0;
        }
    }
    let dir = bs.aimtarget - bs.eye;
    if bs.weaponnum == WP_GAUNTLET && dir.length_squared() > square(60.0) {
        return;
    }
    let fov = if dir.length_squared() < square(100.0) { 120.0 } else { 50.0 };
    let angles = vec_to_angles(dir);
    if !in_field_of_vision(bs.viewangles, fov, angles) {
        return;
    }
    let bsptrace = imp.trace(
        bs.eye,
        Vec3::ZERO,
        Vec3::ZERO,
        bs.aimtarget,
        bs.client,
        CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
    );
    if bsptrace.fraction < 1.0 && bsptrace.entity_num != attackentity {
        return;
    }
    // get the weapon info
    let wi = imp.bot_get_weapon_info(bs.ws, bs.weaponnum).unwrap_or_default();
    // get the start point shooting from
    let mut start = bs.origin;
    start[2] += bs.cur_ps.viewheight as f32;
    let (forward, right, _) = angle_vectors_vm(bs.viewangles);
    start[0] += forward[0] * wi.offset[0] + right[0] * wi.offset[1];
    start[1] += forward[1] * wi.offset[0] + right[1] * wi.offset[1];
    start[2] += forward[2] * wi.offset[0] + right[2] * wi.offset[1] + wi.offset[2];
    // end point aiming at
    let end = start + forward * 1000.0;
    // a little back to make sure not inside a very close enemy
    let start = start + forward * -12.0;
    let trace = imp.trace(start, mins, maxs, end, bs.entitynum, MASK_SHOT);
    // if the entity is a client
    // ioq3 fix: client numbers are 0..MAX_CLIENTS-1 (retail tests 1..=MAX_CLIENTS).
    if trace.entity_num >= 0 && (trace.entity_num as usize) < MAX_CLIENTS && trace.entity_num != attackentity {
        // if a teammate is hit
        if bot_same_team(g, bs, trace.entity_num) {
            return;
        }
    }
    // if won't hit the enemy or not attacking a player (obelisk)
    // if the projectile does radial damage
    if (trace.entity_num != attackentity || attackentity as usize >= MAX_CLIENTS)
        && wi.proj.damagetype & DAMAGETYPE_RADIAL != 0
        && trace.fraction * 1000.0 < wi.proj.radius
    {
        let points = (wi.proj.damage as f32 - 0.5 * trace.fraction * 1000.0) * 0.5;
        if points > 0.0 {
            return;
        }
        // FIXME: check if a teammate gets radial damage
    }
    // if fire has to be release to activate weapon
    if wi.flags & WFL_FIRERELEASED != 0 {
        if bs.flags & BFL_ATTACKED != 0 {
            imp.ea_attack(bs.client);
        }
    } else {
        imp.ea_attack(bs.client);
    }
    bs.flags ^= BFL_ATTACKED;
}

/// `BotMapScripts`.
///
/// ioq3 fix: the q3tourney6 crusher box is corrected and also used on
/// q3tourney6_ctf (and raised on mpq3tourney6); bots shoot the button when
/// an enemy (in CTF: their current enemy) is inside the crush area, not
/// below it.
pub fn bot_map_scripts(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let info = imp.get_serverinfo();
    let mapname: String = info::value_for_key(&info, "mapname").chars().take(127).collect();
    if !(eq_nocase(&mapname, "q3tourney6") || eq_nocase(&mapname, "q3tourney6_ctf") || eq_nocase(&mapname, "mpq3tourney6"))
    {
        return;
    }
    let mut mins = Vec3([694.0, 200.0, 480.0]);
    let mut maxs = Vec3([968.0, 472.0, 680.0]);
    let buttonorg = Vec3([304.0, 352.0, 920.0]);
    // NOTE: NEVER use the func_bobbing in q3tourney6
    bs.tfl &= !TFL_FUNCBOB;
    // crush area is higher in mpq3tourney6
    if eq_nocase(&mapname, "mpq3tourney6") {
        mins[2] += 64.0;
        maxs[2] += 64.0;
    }
    let inside = |o: Vec3| {
        o[0] > mins[0] && o[0] < maxs[0] && o[1] > mins[1] && o[1] < maxs[1] && o[2] > mins[2] && o[2] < maxs[2]
    };
    // if the bot is in the bounding box of the crush area
    if inside(bs.origin) {
        return;
    }
    let mut shootbutton = false;
    // if an enemy is in the bounding box then shoot the button
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) as i32 {
        if i == bs.client {
            continue;
        }
        let entinfo = bot_entity_info(imp, i);
        if entinfo.valid == 0 {
            continue;
        }
        // if the enemy isn't dead and the enemy isn't the bot self
        if entity_is_dead(g, imp, &entinfo) || entinfo.number == bs.entitynum {
            continue;
        }
        if inside(entinfo.origin) {
            // if there's a team mate below the crusher
            if bot_same_team(g, bs, i) {
                shootbutton = false;
                break;
            } else if g.ai_dmq3.gametype < GT_CTF || bs.enemy == i {
                shootbutton = true;
            }
        }
    }
    if shootbutton {
        bs.flags |= BFL_IDEALVIEWSET;
        bs.ideal_viewangles = vec_to_angles(buttonorg - bs.eye);
        let aim_accuracy = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_AIM_ACCURACY, 0.0, 1.0);
        bs.ideal_viewangles[PITCH] += 8.0 * crandom(g) * (1.0 - aim_accuracy);
        bs.ideal_viewangles[PITCH] = angle_mod_vm(bs.ideal_viewangles[PITCH]);
        bs.ideal_viewangles[YAW] += 8.0 * crandom(g) * (1.0 - aim_accuracy);
        bs.ideal_viewangles[YAW] = angle_mod_vm(bs.ideal_viewangles[YAW]);
        if in_field_of_vision(bs.viewangles, 20.0, bs.ideal_viewangles) {
            imp.ea_attack(bs.client);
        }
    }
}

/// `BotSetMovedir`.
pub fn bot_set_movedir(angles: Vec3) -> Vec3 {
    const VEC_UP: Vec3 = Vec3([0.0, -1.0, 0.0]);
    const MOVEDIR_UP: Vec3 = Vec3([0.0, 0.0, 1.0]);
    const VEC_DOWN: Vec3 = Vec3([0.0, -2.0, 0.0]);
    const MOVEDIR_DOWN: Vec3 = Vec3([0.0, 0.0, -1.0]);
    if angles == VEC_UP {
        MOVEDIR_UP
    } else if angles == VEC_DOWN {
        MOVEDIR_DOWN
    } else {
        angle_vectors_vm(angles).0
    }
}

/// `BotModelMinsMaxs`: the entity number with the given model (0 if none)
/// and its absolute bounds.
pub fn bot_model_mins_maxs(g: &Game, imp: &dyn GameImport, modelindex: i32, e_type: i32, contents: i32) -> (i32, Vec3, Vec3) {
    for i in 0..g.level.num_entities {
        if !g.ents[i].inuse {
            continue;
        }
        let e = imp.gentity(i);
        if e_type != 0 && e.s.e_type != e_type {
            continue;
        }
        if contents != 0 && e.r.contents != contents {
            continue;
        }
        if e.s.modelindex == modelindex {
            return (i as i32, e.r.current_origin + e.r.mins, e.r.current_origin + e.r.maxs);
        }
    }
    (0, Vec3::ZERO, Vec3::ZERO)
}

/// The model index of BSP entity `bspent` (`atoi(model+1)` of its
/// `"*n"` model key), 0 if none.
fn bsp_entity_modelindex(imp: &mut dyn GameImport, bspent: i32) -> i32 {
    match imp.aas_value_for_bsp_epair_key(bspent, "model") {
        Some(model) if !model.is_empty() => atoi(&model[1..]),
        _ => 0,
    }
}

/// `BotFuncButtonActivateGoal` (C `BotFuncButtonGoal`).
pub fn bot_func_button_activate_goal(
    g: &Game,
    imp: &mut dyn GameImport,
    bs: &BotState,
    bspent: i32,
    activategoal: &mut BotActivateGoal,
) -> bool {
    let extramins = Vec3([1.0; 3]);
    let extramaxs = Vec3([-1.0; 3]);
    activategoal.shoot = false;
    activategoal.target = Vec3::ZERO;
    // create a bot goal towards the button
    let modelindex = bsp_entity_modelindex(imp, bspent);
    if modelindex == 0 {
        return false;
    }
    let (entitynum, mins, maxs) = bot_model_mins_maxs(g, imp, modelindex, ET_MOVER, 0);
    // get the lip of the button
    let mut lip = imp.aas_float_for_bsp_epair_key(bspent, "lip").unwrap_or(0.0);
    if lip == 0.0 {
        lip = 4.0;
    }
    let _ = lip;
    // get the move direction from the angle
    let angle = imp.aas_float_for_bsp_epair_key(bspent, "angle").unwrap_or(0.0);
    let movedir = bot_set_movedir(Vec3([0.0, angle, 0.0]));
    // button size
    let size = maxs - mins;
    // button origin
    let origin = (mins + maxs) * 0.5;
    // touch distance of the button
    let mut dist = movedir[0].abs() * size[0] + movedir[1].abs() * size[1] + movedir[2].abs() * size[2];
    dist *= 0.5;
    let health = imp.aas_float_for_bsp_epair_key(bspent, "health").unwrap_or(0.0);
    let add_bbox = |imp: &mut dyn GameImport, dist: &mut f32| {
        let (bboxmins, bboxmaxs) = imp.aas_presence_type_bounding_box(PRESENCE_CROUCH);
        for i in 0..3 {
            if movedir[i] < 0.0 {
                *dist += movedir[i].abs() * bboxmaxs[i].abs();
            } else {
                *dist += movedir[i].abs() * bboxmins[i].abs();
            }
        }
    };
    let extend = |goal: &mut BotGoal| {
        for i in 0..3 {
            if movedir[i] < 0.0 {
                goal.maxs[i] += movedir[i].abs() * extramaxs[i].abs();
            } else {
                goal.mins[i] += movedir[i].abs() * extramins[i].abs();
            }
        }
    };
    // if the button is shootable
    if health != 0.0 {
        // calculate the shoot target
        let goalorigin = origin + movedir * -dist;
        activategoal.target = goalorigin;
        activategoal.shoot = true;
        let bsptrace = imp.trace(bs.eye, Vec3::ZERO, Vec3::ZERO, goalorigin, bs.entitynum, MASK_SHOT);
        // if the button is visible from the current position
        if bsptrace.fraction >= 1.0 || bsptrace.entity_num == entitynum {
            // NOTE: this is the entity number of the shootable button
            activategoal.goal.entitynum = entitynum;
            activategoal.goal.number = 0;
            activategoal.goal.flags = 0;
            activategoal.goal.origin = bs.origin;
            activategoal.goal.areanum = bs.areanum;
            activategoal.goal.mins = Vec3([-8.0; 3]);
            activategoal.goal.maxs = Vec3([8.0; 3]);
            return true;
        }
        // create a goal from where the button is visible and shoot at the button from there
        // add bounding box size to the dist
        add_bbox(imp, &mut dist);
        // calculate the goal origin
        let goalorigin = origin + movedir * -dist;
        let mut start = goalorigin;
        start[2] += 24.0;
        let mut end = start;
        end[2] -= 512.0;
        let (areas, points) = imp.aas_trace_areas(start, end, 10);
        let found = (0..areas.len()).rev().find(|&i| imp.aas_area_reachability(areas[i]) != 0);
        // FIXME: trace forward and maybe in other directions to find a valid area
        if let Some(i) = found {
            activategoal.goal.origin = points[i];
            activategoal.goal.areanum = areas[i];
            activategoal.goal.mins = Vec3([8.0; 3]);
            activategoal.goal.maxs = Vec3([-8.0; 3]);
            extend(&mut activategoal.goal);
            activategoal.goal.entitynum = entitynum;
            activategoal.goal.number = 0;
            activategoal.goal.flags = 0;
            return true;
        }
        false
    } else {
        // add bounding box size to the dist
        add_bbox(imp, &mut dist);
        // calculate the goal origin
        let goalorigin = origin + movedir * -dist;
        let mut start = goalorigin;
        start[2] += 24.0;
        let mut end = start;
        end[2] -= 100.0;
        let (areas, _) = imp.aas_trace_areas(start, end, 10);
        if let Some(i) = (0..areas.len()).find(|&i| imp.aas_area_reachability(areas[i]) != 0) {
            activategoal.goal.origin = origin;
            activategoal.goal.areanum = areas[i];
            activategoal.goal.mins = mins - origin;
            activategoal.goal.maxs = maxs - origin;
            extend(&mut activategoal.goal);
            activategoal.goal.entitynum = entitynum;
            activategoal.goal.number = 0;
            activategoal.goal.flags = 0;
            return true;
        }
        false
    }
}

/// `BotFuncDoorActivateGoal` (C `BotFuncDoorGoal`).
pub fn bot_func_door_activate_goal(
    g: &Game,
    imp: &mut dyn GameImport,
    bs: &BotState,
    bspent: i32,
    activategoal: &mut BotActivateGoal,
) -> bool {
    // shoot at the shootable door
    let modelindex = bsp_entity_modelindex(imp, bspent);
    if modelindex == 0 {
        return false;
    }
    let (entitynum, mins, maxs) = bot_model_mins_maxs(g, imp, modelindex, ET_MOVER, 0);
    // door origin
    let origin = (mins + maxs) * 0.5;
    activategoal.target = origin;
    activategoal.shoot = true;
    // NOTE: this is the entity number of the shootable door
    activategoal.goal.entitynum = entitynum;
    activategoal.goal.number = 0;
    activategoal.goal.flags = 0;
    activategoal.goal.origin = bs.origin;
    activategoal.goal.areanum = bs.areanum;
    activategoal.goal.mins = Vec3([-8.0; 3]);
    activategoal.goal.maxs = Vec3([8.0; 3]);
    true
}

/// `BotTriggerMultipleActivateGoal` (C `BotTriggerMultipleGoal`).
pub fn bot_trigger_multiple_activate_goal(
    g: &Game,
    imp: &mut dyn GameImport,
    _bs: &BotState,
    bspent: i32,
    activategoal: &mut BotActivateGoal,
) -> bool {
    activategoal.shoot = false;
    activategoal.target = Vec3::ZERO;
    // create a bot goal towards the trigger
    let modelindex = bsp_entity_modelindex(imp, bspent);
    if modelindex == 0 {
        return false;
    }
    let (entitynum, mins, maxs) = bot_model_mins_maxs(g, imp, modelindex, 0, CONTENTS_TRIGGER);
    // trigger origin
    let origin = (mins + maxs) * 0.5;
    let mut start = origin;
    start[2] += 24.0;
    let mut end = start;
    end[2] -= 100.0;
    let (areas, _) = imp.aas_trace_areas(start, end, 10);
    if let Some(i) = (0..areas.len()).find(|&i| imp.aas_area_reachability(areas[i]) != 0) {
        activategoal.goal.origin = origin;
        activategoal.goal.areanum = areas[i];
        activategoal.goal.mins = mins - origin;
        activategoal.goal.maxs = maxs - origin;
        activategoal.goal.entitynum = entitynum;
        activategoal.goal.number = 0;
        activategoal.goal.flags = 0;
        return true;
    }
    false
}

/// `BotPopFromActivateGoalStack`.
pub fn bot_pop_from_activate_goal_stack(g: &Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    let Some(top) = bs.activatestack else { return false };
    let ag = &mut bs.activategoalheap[top];
    bot_enable_activate_goal_areas(imp, ag, true);
    ag.inuse = false;
    ag.justused_time = float_time(g);
    bs.activatestack = ag.next;
    true
}

/// `BotPushOntoActivateGoalStack`.
pub fn bot_push_onto_activate_goal_stack(g: &Game, bs: &mut BotState, activategoal: &BotActivateGoal) -> bool {
    let mut best = None;
    let mut besttime = float_time(g) + 9999.0;
    for (i, ag) in bs.activategoalheap.iter().enumerate() {
        if !ag.inuse && ag.justused_time < besttime {
            besttime = ag.justused_time;
            best = Some(i);
        }
    }
    let Some(best) = best else { return false };
    bs.activategoalheap[best] = *activategoal;
    bs.activategoalheap[best].inuse = true;
    bs.activategoalheap[best].next = bs.activatestack;
    bs.activatestack = Some(best);
    true
}

/// `BotClearActivateGoalStack`.
pub fn bot_clear_activate_goal_stack(g: &Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    while bs.activatestack.is_some() {
        bot_pop_from_activate_goal_stack(g, imp, bs);
    }
}

/// `BotEnableActivateGoalAreas`.
pub fn bot_enable_activate_goal_areas(imp: &mut dyn GameImport, activategoal: &mut BotActivateGoal, enable: bool) {
    if activategoal.areasdisabled == !enable {
        return;
    }
    for i in 0..activategoal.numareas as usize {
        imp.aas_enable_routing_area(activategoal.areas[i], i32::from(enable));
    }
    activategoal.areasdisabled = !enable;
}

/// `BotIsGoingToActivateEntity`.
pub fn bot_is_going_to_activate_entity(g: &Game, bs: &BotState, entitynum: i32) -> bool {
    let mut a = bs.activatestack;
    while let Some(i) = a {
        let ag = &bs.activategoalheap[i];
        a = ag.next;
        if ag.time < float_time(g) {
            continue;
        }
        if ag.goal.entitynum == entitynum {
            return true;
        }
    }
    bs.activategoalheap.iter().any(|ag| {
        // if the bot went for this goal less than 2 seconds ago
        !ag.inuse && ag.goal.entitynum == entitynum && ag.justused_time > float_time(g) - 2.0
    })
}

/// The C test "the bot tries to activate this button/trigger already" of
/// `BotGetActivateGoal`.
fn activating_already(g: &Game, bs: &BotState, activategoal: &BotActivateGoal) -> bool {
    bs.activatestack.is_some_and(|i| {
        let top = &bs.activategoalheap[i];
        top.inuse
            && top.goal.entitynum == activategoal.goal.entitynum
            && top.time > float_time(g)
            && top.start_time < float_time(g) - 2.0
    })
}

/// `BotGetActivateGoal`: the number of the bsp entity to activate (0 if
/// none); `activategoal.goal.entitynum` is set to the game entity to
/// activate.
pub fn bot_get_activate_goal(
    g: &Game,
    imp: &mut dyn GameImport,
    bs: &BotState,
    entitynum: i32,
    activategoal: &mut BotActivateGoal,
) -> i32 {
    *activategoal = BotActivateGoal::default();
    let entinfo = bot_entity_info(imp, entitynum);
    let model = format!("*{}", entinfo.modelindex);
    let mut ent = imp.aas_next_bsp_entity(0);
    while ent != 0 {
        if imp.aas_value_for_bsp_epair_key(ent, "model").is_some_and(|m| m == model) {
            break;
        }
        ent = imp.aas_next_bsp_entity(ent);
    }
    if ent == 0 {
        bot_print(imp, PRT_ERROR, &format!("BotGetActivateGoal: no entity found with model {model}\n"));
        return 0;
    }
    // ioq3 fix: test for an empty classname (retail tests the array pointer).
    let classname = imp.aas_value_for_bsp_epair_key(ent, "classname").unwrap_or_default();
    if classname.is_empty() {
        bot_print(
            imp,
            PRT_ERROR,
            &format!("BotGetActivateGoal: entity with model {model} has no classname\n"),
        );
        return 0;
    }
    // if it is a door
    if classname == "func_door" {
        // if the door has health then the door must be shot to open
        if let Some(health) = imp.aas_float_for_bsp_epair_key(ent, "health")
            && health != 0.0
        {
            bot_func_door_activate_goal(g, imp, bs, ent, activategoal);
            return ent;
        }
        let spawnflags = imp.aas_int_for_bsp_epair_key(ent, "spawnflags").unwrap_or(0);
        // if the door starts open then just wait for the door to return
        if spawnflags & 1 != 0 {
            return 0;
        }
        // get the door origin
        let origin = imp.aas_vector_for_bsp_epair_key(ent, "origin").unwrap_or(Vec3::ZERO);
        // if the door is open or opening already
        if origin != entinfo.origin {
            return 0;
        }
        // store all the areas the door is in
        let modelindex = bsp_entity_modelindex(imp, ent);
        if modelindex != 0 {
            let (_, absmins, absmaxs) = bot_model_mins_maxs(g, imp, modelindex, ET_MOVER, 0);
            let areas = imp.aas_bbox_areas(absmins, absmaxs, (MAX_ACTIVATEAREAS * 2) as i32);
            // store the areas with reachabilities first, then any remaining areas
            for with_reach in [true, false] {
                for &area in &areas {
                    if activategoal.numareas as usize >= MAX_ACTIVATEAREAS {
                        break;
                    }
                    if (imp.aas_area_reachability(area) != 0) != with_reach {
                        continue;
                    }
                    let contents = imp.aas_area_info(area).map_or(0, |i| i.contents);
                    if contents & AREACONTENTS_MOVER != 0 {
                        activategoal.areas[activategoal.numareas as usize] = area;
                        activategoal.numareas += 1;
                    }
                }
            }
        }
    }
    // if the bot is blocked by or standing on top of a button
    if classname == "func_button" {
        return 0;
    }
    // get the targetname so we can find an entity with a matching target
    let mut targetname: Vec<String> = vec![String::new(); 11];
    match imp.aas_value_for_bsp_epair_key(ent, "targetname") {
        Some(t) => targetname[0] = t,
        None => {
            if g.ai_main.bot_developer.integer != 0 {
                bot_print(
                    imp,
                    PRT_ERROR,
                    &format!("BotGetActivateGoal: entity with model \"{model}\" has no targetname\n"),
                );
            }
            return 0;
        }
    }
    // allow tree-like activation
    let mut cur_entities = [0i32; 10];
    cur_entities[0] = imp.aas_next_bsp_entity(0);
    let mut i: i32 = 0;
    while (0..10).contains(&i) {
        let iu = i as usize;
        let mut ent = cur_entities[iu];
        while ent != 0 {
            if let Some(target) = imp.aas_value_for_bsp_epair_key(ent, "target")
                && targetname[iu] == target
            {
                cur_entities[iu] = imp.aas_next_bsp_entity(ent);
                break;
            }
            ent = imp.aas_next_bsp_entity(ent);
        }
        if ent == 0 {
            if g.ai_main.bot_developer.integer != 0 {
                bot_print(
                    imp,
                    PRT_ERROR,
                    &format!("BotGetActivateGoal: no entity with target \"{}\"\n", targetname[iu]),
                );
            }
            i -= 1;
            continue;
        }
        let Some(classname) = imp.aas_value_for_bsp_epair_key(ent, "classname") else {
            if g.ai_main.bot_developer.integer != 0 {
                bot_print(
                    imp,
                    PRT_ERROR,
                    &format!("BotGetActivateGoal: entity with target \"{}\" has no classname\n", targetname[iu]),
                );
            }
            continue;
        };
        // BSP button model / invisible trigger multiple box
        if classname == "func_button" || classname == "trigger_multiple" {
            let ok = if classname == "func_button" {
                bot_func_button_activate_goal(g, imp, bs, ent, activategoal)
            } else {
                bot_trigger_multiple_activate_goal(g, imp, bs, ent, activategoal)
            };
            if !ok {
                continue;
            }
            // if the bot tries to activate this button already
            if activating_already(g, bs, activategoal) {
                continue;
            }
            // if the bot is in a reachability area
            if imp.aas_area_reachability(bs.areanum) != 0 {
                // disable all areas the blocking entity is in
                bot_enable_activate_goal_areas(imp, activategoal, false);
                let t = imp.aas_area_travel_time_to_goal_area(
                    bs.areanum,
                    Some(bs.origin),
                    activategoal.goal.areanum,
                    bs.tfl,
                );
                // if the button is not reachable
                if t == 0 {
                    continue;
                }
                activategoal.time = float_time(g) + t as f32 * 0.01 + 5.0;
            }
            return ent;
        } else if classname == "func_timer" {
            // just skip the func_timer
            continue;
        }
        // the actual button or trigger might be linked through a target_relay or target_delay
        else if classname == "target_relay" || classname == "target_delay" {
            if let Some(t) = imp.aas_value_for_bsp_epair_key(ent, "targetname") {
                targetname[iu + 1] = t;
                i += 1;
                if i < 10 {
                    cur_entities[i as usize] = imp.aas_next_bsp_entity(0);
                }
            }
        }
    }
    0
}

/// `BotGoForActivateGoal`.
pub fn bot_go_for_activate_goal(
    g: &mut Game,
    imp: &mut dyn GameImport,
    bs: &mut BotState,
    activategoal: &mut BotActivateGoal,
) -> bool {
    activategoal.inuse = true;
    if activategoal.time == 0.0 {
        activategoal.time = float_time(g) + 10.0;
    }
    activategoal.start_time = float_time(g);
    let activateinfo = bot_entity_info(imp, activategoal.goal.entitynum);
    activategoal.origin = activateinfo.origin;
    if bot_push_onto_activate_goal_stack(g, bs, activategoal) {
        // enter the activate entity AI node
        crate::ai_dmnet::ai_enter_seek_activate_entity(g, imp, bs, "BotGoForActivateGoal");
        true
    } else {
        // enable any routing areas that were disabled
        bot_enable_activate_goal_areas(imp, activategoal, true);
        false
    }
}

/// `BotPrintActivateGoalInfo`.
pub fn bot_print_activate_goal_info(imp: &mut dyn GameImport, bs: &BotState, activategoal: &BotActivateGoal, bspent: i32) {
    let netname = client_name(imp, bs.client, crate::local::MAX_NETNAME);
    let classname = imp.aas_value_for_bsp_epair_key(bspent, "classname").unwrap_or_default();
    let o = activategoal.goal.origin;
    let verb = if activategoal.shoot { "shoot at a" } else { "activate a" };
    let prep = if activategoal.shoot { "from" } else { "at" };
    let buf = format!(
        "{netname}: I have to {verb} {classname} {prep} {:.1} {:.1} {:.1} in area {}\n",
        o[0], o[1], o[2], activategoal.goal.areanum
    );
    imp.ea_say(bs.client, q3_shared::strings::truncate(&buf, 127));
}

/// `BotRandomMove`.
pub fn bot_random_move(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState, moveresult: &mut BotMoveResult) {
    let angles = Vec3([0.0, random(g) * 360.0, 0.0]);
    let dir = angle_vectors_vm(angles).0;
    imp.bot_move_in_direction(bs.ms, dir, 400.0, MOVE_WALK);
    moveresult.failure = 0;
    moveresult.movedir = dir;
}

/// `BotAIBlocked`: very basic handling of bots being blocked by other
/// entities: activate the blocking entity if possible, otherwise walk
/// around it.
pub fn bot_ai_blocked(
    g: &mut Game,
    imp: &mut dyn GameImport,
    bs: &mut BotState,
    moveresult: &mut BotMoveResult,
    activate: bool,
) {
    let up = Vec3([0.0, 0.0, 1.0]);
    // if the bot is not blocked by anything
    if moveresult.blocked == 0 {
        bs.notblocked_time = float_time(g);
        return;
    }
    // if stuck in a solid area
    if moveresult.kind == RESULTTYPE_INSOLIDAREA {
        // move in a random direction in the hope to get out
        bot_random_move(g, imp, bs, moveresult);
        return;
    }
    // get info for the entity that is blocking the bot
    let entinfo = bot_entity_info(imp, moveresult.blockentity);
    // if blocked by a bsp model and the bot wants to activate it
    if activate && entinfo.modelindex > 0 && entinfo.modelindex <= g.ai_dmq3.max_bspmodelindex {
        // find the bsp entity which should be activated in order to get the blocking entity out of the way
        let mut activategoal = BotActivateGoal::default();
        let bspent = bot_get_activate_goal(g, imp, bs, entinfo.number, &mut activategoal);
        if bspent != 0 {
            if bs.activatestack.is_some_and(|i| !bs.activategoalheap[i].inuse) {
                bs.activatestack = None;
            }
            // if not already trying to activate this entity
            if !bot_is_going_to_activate_entity(g, bs, activategoal.goal.entitynum) {
                bot_go_for_activate_goal(g, imp, bs, &mut activategoal);
            }
            // if ontop of an obstacle or
            // if the bot is not in a reachability area it'll still
            // need some dynamic obstacle avoidance, otherwise return
            if moveresult.flags & MOVERESULT_ONTOPOFOBSTACLE == 0 && imp.aas_area_reachability(bs.areanum) != 0 {
                return;
            }
        } else {
            // enable any routing areas that were disabled
            bot_enable_activate_goal_areas(imp, &mut activategoal, true);
        }
    }
    // just some basic dynamic obstacle avoidance code
    let mut hordir = Vec3([moveresult.movedir[0], moveresult.movedir[1], 0.0]);
    // if no direction just take a random direction
    if hordir.normalize() < 0.1 {
        let angles = Vec3([0.0, 360.0 * random(g), 0.0]);
        hordir = angle_vectors_vm(angles).0;
    }
    let movetype = MOVE_WALK;
    // get the sideward vector
    let mut sideward = hordir.cross(up);
    if bs.flags & BFL_AVOIDRIGHT != 0 {
        sideward = -sideward;
    }
    // try to crouch straight forward?
    if movetype != MOVE_CROUCH || !imp.bot_move_in_direction(bs.ms, hordir, 400.0, movetype) {
        // perform the movement
        if !imp.bot_move_in_direction(bs.ms, sideward, 400.0, movetype) {
            // flip the avoid direction flag
            bs.flags ^= BFL_AVOIDRIGHT;
            // flip the direction
            sideward = sideward + hordir * -1.0;
            // move in the other direction
            imp.bot_move_in_direction(bs.ms, sideward, 400.0, movetype);
        }
    }
    if bs.notblocked_time < float_time(g) - 0.4 {
        // just reset goals and hope the bot will go into another direction?
        // is this still needed??
        if bs.ainode == Some(AiNode::SeekNbg) {
            bs.nbg_time = 0.0;
        } else if bs.ainode == Some(AiNode::SeekLtg) {
            bs.ltg_time = 0.0;
        }
    }
}

/// `BotAIPredictObstacles`: predict the route towards the goal and check
/// if the bot will be blocked by obstacles that can be removed by
/// activating certain entities.
pub fn bot_ai_predict_obstacles(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, goal: &BotGoal) -> bool {
    if g.ai_dmq3.bot_predictobstacles.integer == 0 {
        return false;
    }
    // always predict when the goal change or at regular intervals
    if bs.predictobstacles_goalareanum == goal.areanum && bs.predictobstacles_time > float_time(g) - 6.0 {
        return false;
    }
    bs.predictobstacles_goalareanum = goal.areanum;
    bs.predictobstacles_time = float_time(g);
    // predict at most 100 areas or 1 second ahead
    let (_, route) = imp.aas_predict_route(
        bs.areanum,
        bs.origin,
        goal.areanum,
        bs.tfl,
        100,
        1000,
        RSE_USETRAVELTYPE | RSE_ENTERCONTENTS,
        AREACONTENTS_MOVER,
        TFL_BRIDGE,
        0,
    );
    // if bot has to travel through an area with a mover
    if route.stopevent & RSE_ENTERCONTENTS != 0 {
        // if the bot will run into a mover
        if route.endcontents & AREACONTENTS_MOVER != 0 {
            // NOTE: this only works with bspc 2.1 or higher
            let modelnum = (route.endcontents & AREACONTENTS_MODELNUM) >> AREACONTENTS_MODELNUMSHIFT;
            if modelnum != 0 {
                let (entitynum, _, _) = bot_model_mins_maxs(g, imp, modelnum, ET_MOVER, 0);
                if entitynum != 0 {
                    // NOTE: BotGetActivateGoal already checks if the door is open or not
                    let mut activategoal = BotActivateGoal::default();
                    let bspent = bot_get_activate_goal(g, imp, bs, entitynum, &mut activategoal);
                    if bspent != 0 {
                        if bs.activatestack.is_some_and(|i| !bs.activategoalheap[i].inuse) {
                            bs.activatestack = None;
                        }
                        // if not already trying to activate this entity
                        if !bot_is_going_to_activate_entity(g, bs, activategoal.goal.entitynum) {
                            bot_go_for_activate_goal(g, imp, bs, &mut activategoal);
                            return true;
                        } else {
                            // enable any routing areas that were disabled
                            bot_enable_activate_goal_areas(imp, &mut activategoal, true);
                        }
                    }
                }
            }
        }
    } else if route.stopevent & RSE_USETRAVELTYPE != 0 && route.endtravelflags & TFL_BRIDGE != 0 {
        // FIXME: check if the bridge is available to travel over
    }
    false
}

/// The text of a console message (`m.message`).
fn console_message_text(m: &BotConsoleMessage) -> String {
    latin1::decode_cstr(&m.message)
}

/// `BotCheckConsoleMessages`.
pub fn bot_check_console_messages(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    // the name of this bot
    let botname = client_name(imp, bs.client, crate::local::MAX_NETNAME);
    while let Some(m) = imp.bot_next_console_message(bs.cs) {
        let handle = m.handle;
        if handle == 0 {
            break;
        }
        // if the chat state is flooded with messages the bot will read them quickly
        // if it is a chat message the bot needs some time to read it
        if imp.bot_num_console_messages(bs.cs) < 10 && m.kind == CMS_CHAT && m.time > float_time(g) - (1.0 + random(g)) {
            break;
        }
        let mut message = console_message_text(&m);
        // if it is a chat message then don't unify white spaces and don't
        // replace synonyms in the netname
        let mut offset = 0;
        if m.kind == CMS_CHAT {
            let (found, mt) = imp.bot_find_match(&message, MTCONTEXT_REPLYCHAT);
            if found {
                offset = mt.variables[MESSAGE as usize].offset.max(0) as usize;
            }
        }
        let split = message.char_indices().nth(offset).map_or(message.len(), |(i, _)| i);
        let mut tail = message.split_off(split);
        // unify the white spaces in the message
        imp.unify_white_spaces(&mut tail);
        // replace synonyms in the right context
        let context = bot_synonym_context(g, bs);
        imp.bot_replace_synonyms(&mut tail, context);
        message.push_str(&tail);
        let message = q3_shared::strings::truncate(&message, MAX_MESSAGE_SIZE - 1).to_string();
        // if there's no match
        if !crate::ai_cmd::bot_match_message(g, imp, bs, &message) {
            // if it is a chat message
            if m.kind == CMS_CHAT && g.ai_dmq3.bot_nochat.integer == 0 {
                let (found, mt) = imp.bot_find_match(&message, MTCONTEXT_REPLYCHAT);
                if !found {
                    imp.bot_remove_console_message(bs.cs, handle);
                    continue;
                }
                // don't use eliza chats with team messages
                if mt.subtype & ST_TEAM != 0 {
                    imp.bot_remove_console_message(bs.cs, handle);
                    continue;
                }
                let netname = imp.bot_match_variable(&mt, NETNAME, crate::local::MAX_NETNAME);
                let mut msg = imp.bot_match_variable(&mt, MESSAGE, MAX_MESSAGE_SIZE);
                // if this is a message from the bot self
                if bs.client == client_from_name(g, imp, &netname) {
                    imp.bot_remove_console_message(bs.cs, handle);
                    continue;
                }
                // unify the message
                imp.unify_white_spaces(&mut msg);
                imp.cvar_update(&mut g.ai_dmq3.bot_testrchat);
                let vars = [None, None, None, None, None, None, Some(botname.as_str()), Some(netname.as_str())];
                if g.ai_dmq3.bot_testrchat.integer != 0 {
                    imp.bot_lib_var_set("bot_testrchat", "1");
                    // if bot replies with a chat message
                    if imp.bot_reply_chat(bs.cs, &msg, context, CONTEXT_REPLY, &vars) {
                        bot_print(imp, PRT_MESSAGE, "------------------------\n");
                    } else {
                        bot_print(imp, PRT_MESSAGE, "**** no valid reply ****\n");
                    }
                }
                // if at a valid chat position and not chatting already and not in teamplay
                else if bs.ainode != Some(AiNode::Stand)
                    && crate::ai_chat::bot_valid_chat_position(g, imp, bs)
                    && !team_play_is_on(g)
                {
                    let chat_reply = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_REPLY, 0.0, 1.0);
                    if random(g) < 1.5 / (num_bots(g) + 1) as f32
                        && random(g) < chat_reply
                        // if bot replies with a chat message
                        && imp.bot_reply_chat(bs.cs, &msg, context, CONTEXT_REPLY, &vars)
                    {
                        // remove the console message
                        imp.bot_remove_console_message(bs.cs, handle);
                        bs.stand_time = float_time(g) + crate::ai_chat::bot_chat_time(g, imp, bs);
                        crate::ai_dmnet::ai_enter_stand(g, imp, bs, "BotCheckConsoleMessages: reply chat");
                        break;
                    }
                }
            }
        }
        // remove the console message
        imp.bot_remove_console_message(bs.cs, handle);
    }
}

/// `BotCheckForGrenades`.
pub fn bot_check_for_grenades(imp: &mut dyn GameImport, bs: &BotState, state: &EntityState) {
    // if this is not a grenade
    if state.e_type != ET_MISSILE || state.weapon != WP_GRENADE_LAUNCHER {
        return;
    }
    // try to avoid the grenade
    imp.bot_add_avoid_spot(bs.ms, state.pos.tr_base, 160.0, AVOID_ALWAYS);
}

/// `BotCheckEvents`.
pub fn bot_check_events(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, state: &EntityState) {
    let number = state.number as usize;
    // NOTE: this sucks, we're accessing the gentity_t directly
    // but there's no other fast way to do it right now
    if bs.entityevent_time[number] == g.ents[number].event_time {
        return;
    }
    bs.entityevent_time[number] = g.ents[number].event_time;
    // if it's an event only entity
    let event = if state.e_type > ET_EVENTS {
        (state.e_type - ET_EVENTS) & !EV_EVENT_BITS
    } else {
        state.event & !EV_EVENT_BITS
    };
    match event {
        // client obituary event
        EV_OBITUARY => {
            let target = state.other_entity_num;
            let attacker = state.other_entity_num2;
            let mod_ = state.event_parm;
            if target == bs.client {
                bs.botdeathtype = mod_;
                bs.lastkilledby = attacker;
                bs.botsuicide = target == attacker || target == ENTITYNUM_NONE || target == ENTITYNUM_WORLD;
                bs.num_deaths += 1;
            }
            // else if this client was killed by the bot
            else if attacker == bs.client {
                bs.enemydeathtype = mod_;
                bs.lastkilledplayer = target;
                bs.killedenemy_time = float_time(g);
                bs.num_kills += 1;
            } else if attacker == bs.enemy && target == attacker {
                bs.enemysuicide = true;
            }
        }
        EV_GLOBAL_SOUND => {
            // ioq3 fix: eventParm == MAX_SOUNDS is out of range too.
            if state.event_parm < 0 || state.event_parm as usize >= MAX_SOUNDS {
                bot_print(
                    imp,
                    PRT_ERROR,
                    &format!("EV_GLOBAL_SOUND: eventParm ({}) out of range\n", state.event_parm),
                );
                return;
            }
            let buf = imp.get_configstring(CS_SOUNDS + state.event_parm as usize);
            if buf == "sound/items/poweruprespawn.wav" {
                // powerup respawned... go get it
                bot_go_for_powerups(imp, bs);
            }
        }
        EV_GLOBAL_TEAM_SOUND => {
            if g.ai_dmq3.gametype == GT_CTF {
                match state.event_parm {
                    GTS_RED_CAPTURE | GTS_BLUE_CAPTURE => {
                        bs.blueflagstatus = 0;
                        bs.redflagstatus = 0;
                        bs.flagstatuschanged = true;
                    }
                    GTS_RED_RETURN => {
                        // blue flag is returned
                        bs.blueflagstatus = 0;
                        bs.flagstatuschanged = true;
                    }
                    GTS_BLUE_RETURN => {
                        // red flag is returned
                        bs.redflagstatus = 0;
                        bs.flagstatuschanged = true;
                    }
                    GTS_RED_TAKEN => {
                        // blue flag is taken
                        bs.blueflagstatus = 1;
                        bs.flagstatuschanged = true;
                    }
                    GTS_BLUE_TAKEN => {
                        // red flag is taken
                        bs.redflagstatus = 1;
                        bs.flagstatuschanged = true;
                    }
                    _ => {}
                }
            }
        }
        EV_PLAYER_TELEPORT_IN => {
            g.ai_dmq3.lastteleport_origin = state.origin;
            g.ai_dmq3.lastteleport_time = float_time(g);
        }
        EV_GENERAL_SOUND => {
            // if this sound is played on the bot
            if state.number == bs.client {
                // ioq3 fix: eventParm == MAX_SOUNDS is out of range too.
                if state.event_parm < 0 || state.event_parm as usize >= MAX_SOUNDS {
                    bot_print(
                        imp,
                        PRT_ERROR,
                        &format!("EV_GENERAL_SOUND: eventParm ({}) out of range\n", state.event_parm),
                    );
                    return;
                }
                // check out the sound
                let buf = imp.get_configstring(CS_SOUNDS + state.event_parm as usize);
                // if falling into a death pit
                // if the bot has a personal teleporter
                if buf == "*falling1.wav" && bs.inventory[INVENTORY_TELEPORTER] > 0 {
                    // use the holdable item
                    imp.ea_use(bs.client);
                }
            }
        }
        // footsteps, item pickups, weapon events, item use...:
        // FIXME: either add to sound queue or mark player as someone making noise
        _ => {}
    }
}

/// `BotCheckSnapshot`.
pub fn bot_check_snapshot(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    // remove all avoid spots
    imp.bot_add_avoid_spot(bs.ms, Vec3::ZERO, 0.0, AVOID_CLEAR);
    // reset kamikaze body
    bs.kamikazebody = 0;
    // reset number of proxmines
    bs.numproxmines = 0;
    let mut ent = 0;
    loop {
        let (next, state) = bot_ai_get_snapshot_entity(g, imp, bs.client as usize, ent);
        if next == -1 {
            break;
        }
        ent = next;
        // check the entity state for events
        bot_check_events(g, imp, bs, &state);
        // check for grenades the bot should avoid
        bot_check_for_grenades(imp, bs, &state);
    }
    // check the player state for events
    let (_, mut state) = bot_ai_get_entity_state(g, imp, bs.client as usize);
    // copy the player state events to the entity state
    state.event = bs.cur_ps.external_event;
    state.event_parm = bs.cur_ps.external_event_parm;
    bot_check_events(g, imp, bs, &state);
}

/// `BotCheckAir`.
pub fn bot_check_air(g: &Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    if bs.inventory[INVENTORY_ENVIRONMENTSUIT] <= 0
        && imp.aas_point_contents(bs.eye) & (CONTENTS_WATER | CONTENTS_SLIME | CONTENTS_LAVA) != 0
    {
        return;
    }
    bs.lastair_time = float_time(g);
}

/// `BotAlternateRoute`: the alternative route goal while it is not
/// reached, otherwise `goal`.
pub fn bot_alternate_route(g: &Game, imp: &mut dyn GameImport, bs: &mut BotState, goal: &BotGoal) -> BotGoal {
    // if the bot has an alternative route goal
    if bs.altroutegoal.areanum != 0 {
        if bs.reachedaltroutegoal_time != 0.0 {
            return *goal;
        }
        // travel time towards alternative route goal
        let t = imp.aas_area_travel_time_to_goal_area(bs.areanum, Some(bs.origin), bs.altroutegoal.areanum, bs.tfl);
        if t != 0 && t < 20 {
            bs.reachedaltroutegoal_time = float_time(g);
        }
        return bs.altroutegoal;
    }
    *goal
}

/// `BotGetAlternateRouteGoal`.
pub fn bot_get_alternate_route_goal(g: &mut Game, bs: &mut BotState, base: i32) -> bool {
    let n = if base == TEAM_RED {
        g.ai_dmq3.red_altroutegoals.len()
    } else {
        g.ai_dmq3.blue_altroutegoals.len()
    };
    if n == 0 {
        return false;
    }
    let mut rnd = (random(g) * n as f32) as usize;
    if rnd >= n {
        rnd = n - 1;
    }
    let alt = if base == TEAM_RED {
        g.ai_dmq3.red_altroutegoals[rnd]
    } else {
        g.ai_dmq3.blue_altroutegoals[rnd]
    };
    bs.altroutegoal = BotGoal {
        areanum: alt.areanum,
        origin: Vec3([alt.origin.0[0] as f32, alt.origin.0[1] as f32, alt.origin.0[2] as f32]),
        mins: Vec3([-8.0; 3]),
        maxs: Vec3([8.0; 3]),
        entitynum: 0,
        iteminfo: 0,
        number: 0,
        flags: 0,
    };
    bs.reachedaltroutegoal_time = 0.0;
    true
}

/// `BotSetupAlternativeRouteGoals` (C `BotSetupAlternateRouteGoals`):
/// the routes are only computed with MISSIONPACK.
pub fn bot_setup_alternative_route_goals(g: &mut Game) {
    if g.ai_dmq3.altroutegoals_setup {
        return;
    }
    let _ = MAX_ALTROUTEGOALS;
    g.ai_dmq3.altroutegoals_setup = true;
}

/// `BotDeathmatchAI`.
pub fn bot_deathmatch_ai(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, _thinktime: f32) -> Q3Result<()> {
    // if the bot has just been setup
    if bs.setupcount > 0 {
        bs.setupcount -= 1;
        if bs.setupcount > 0 {
            return Ok(());
        }
        // get the gender characteristic
        let gender = imp.characteristic_string(bs.character, CHARACTERISTIC_GENDER, 144).unwrap_or_default();
        // set the bot gender
        let mut userinfo = imp.get_userinfo(bs.client as usize);
        let _ = info::set_value_for_key(&mut userinfo, "sex", &gender);
        imp.set_userinfo(bs.client as usize, &userinfo);
        // set the team
        if !bs.map_restart && g.cv.g_gametype.integer != GT_TOURNAMENT {
            let buf = format!("team {}", bs.settings.team);
            imp.ea_command(bs.client, q3_shared::strings::truncate(&buf, 143));
        }
        // set the chat gender
        match gender.chars().next() {
            Some('m') => imp.bot_set_chat_gender(bs.cs, q3_botlib::ai::chat::CHAT_GENDERMALE),
            Some('f') => imp.bot_set_chat_gender(bs.cs, q3_botlib::ai::chat::CHAT_GENDERFEMALE),
            _ => imp.bot_set_chat_gender(bs.cs, q3_botlib::ai::chat::CHAT_GENDERLESS),
        }
        // set the chat name
        let name = client_name(imp, bs.client, 144);
        imp.bot_set_chat_name(bs.cs, &name, bs.client);
        bs.lastframe_health = bs.inventory[INVENTORY_HEALTH];
        bs.lasthitcount = bs.cur_ps.persistant[PERS_HITS];
        bs.setupcount = 0;
        bot_setup_alternative_route_goals(g);
    }
    // no ideal view set
    bs.flags &= !BFL_IDEALVIEWSET;
    if !bot_intermission(g, bs) {
        // set the teleport time
        bot_set_teleport_time(g, bs);
        // update some inventory values
        bot_update_inventory(bs);
        // check out the snapshot
        bot_check_snapshot(g, imp, bs);
        // check for air
        bot_check_air(g, imp, bs);
    }
    // check the console messages
    bot_check_console_messages(g, imp, bs);
    // if not in the intermission and not in observer mode
    if !bot_intermission(g, bs) && !bot_is_observer(imp, bs) {
        // do team AI
        crate::ai_team::bot_team_ai(g, imp, bs);
    }
    // if the bot has no ai node
    if bs.ainode.is_none() {
        crate::ai_dmnet::ai_enter_seek_ltg(g, imp, bs, "BotDeathmatchAI: no ai node");
    }
    // if the bot entered the game less than 8 seconds ago
    if !bs.entergamechat && bs.entergame_time > float_time(g) - 8.0 {
        if crate::ai_chat::bot_chat_enter_game(g, imp, bs) {
            bs.stand_time = float_time(g) + crate::ai_chat::bot_chat_time(g, imp, bs);
            crate::ai_dmnet::ai_enter_stand(g, imp, bs, "BotDeathmatchAI: chat enter game");
        }
        bs.entergamechat = true;
    }
    // reset the node switches from the previous frame
    crate::ai_dmnet::bot_reset_node_switches(g);
    // execute AI nodes
    let mut i = 0;
    while i < MAX_NODESWITCHES {
        let Some(node) = bs.ainode else { break };
        if crate::ai_dmnet::run_ai_node(g, imp, bs, node) {
            break;
        }
        i += 1;
    }
    // if the bot removed itself :)
    if !bs.inuse {
        return Ok(());
    }
    // if the bot executed too many AI nodes
    if i >= MAX_NODESWITCHES {
        imp.bot_dump_goal_stack(bs.gs);
        imp.bot_dump_avoid_goals(bs.gs);
        crate::ai_dmnet::bot_dump_node_switches(g, imp, bs);
        let name = client_name(imp, bs.client, 144);
        bot_print(
            imp,
            PRT_ERROR,
            &format!("{name} at {:.1} switched more than {MAX_NODESWITCHES} AI nodes\n", float_time(g)),
        );
    }
    bs.lastframe_health = bs.inventory[INVENTORY_HEALTH];
    bs.lasthitcount = bs.cur_ps.persistant[PERS_HITS];
    Ok(())
}

/// `BotSetEntityNumForGoalWithModel`.
pub fn bot_set_entity_num_for_goal_with_model(
    g: &Game,
    imp: &mut dyn GameImport,
    goal: &mut BotGoal,
    e_type: i32,
    modelname: &str,
) -> Q3Result<()> {
    let modelindex = crate::utils::g_model_index(imp, modelname)?;
    for i in 0..g.level.num_entities {
        if !g.ents[i].inuse {
            continue;
        }
        let e = imp.gentity(i);
        if e_type != 0 && e.s.e_type != e_type {
            continue;
        }
        if e.s.modelindex != modelindex {
            continue;
        }
        if (goal.origin - e.s.origin).length_squared() < square(10.0) {
            goal.entitynum = i as i32;
            return Ok(());
        }
    }
    Ok(())
}

/// `BotSetEntityNumForGoal`.
///
/// ioq3 fix: matches entities *with* the classname (retail skips them).
pub fn bot_set_entity_num_for_goal(g: &Game, imp: &dyn GameImport, goal: &mut BotGoal, classname: &str) {
    for i in 0..g.level.num_entities {
        if !g.ents[i].inuse {
            continue;
        }
        if !eq_nocase(&g.ents[i].classname, classname) {
            continue;
        }
        if (goal.origin - imp.gentity(i).s.origin).length_squared() < square(10.0) {
            goal.entitynum = i as i32;
            return;
        }
    }
}

/// `BotGoalForBSPEntity`.
pub fn bot_goal_for_bsp_entity(imp: &mut dyn GameImport, classname: &str) -> Option<BotGoal> {
    let mut ent = imp.aas_next_bsp_entity(0);
    while ent != 0 {
        if imp.aas_value_for_bsp_epair_key(ent, "classname").is_some_and(|v| v == classname) {
            let origin = imp.aas_vector_for_bsp_epair_key(ent, "origin")?;
            let mut start = origin;
            start[2] -= 32.0;
            let mut end = origin;
            end[2] += 32.0;
            let (areas, _) = imp.aas_trace_areas(start, end, 10);
            let areanum = *areas.first()?;
            return Some(BotGoal {
                origin,
                areanum,
                ..Default::default()
            });
        }
        ent = imp.aas_next_bsp_entity(ent);
    }
    None
}

/// `BotSetupDeathmatchAI`.
pub fn bot_setup_deathmatch_ai(g: &mut Game, imp: &mut dyn GameImport) {
    g.ai_dmq3.gametype = imp.cvar_variable_integer_value("g_gametype");
    g.ai_dmq3.maxclients = imp.cvar_variable_integer_value("sv_maxclients");
    let dq = &mut g.ai_dmq3;
    imp.cvar_register(Some(&mut dq.bot_rocketjump), "bot_rocketjump", "1", 0);
    imp.cvar_register(Some(&mut dq.bot_grapple), "bot_grapple", "0", 0);
    imp.cvar_register(Some(&mut dq.bot_fastchat), "bot_fastchat", "0", 0);
    imp.cvar_register(Some(&mut dq.bot_nochat), "bot_nochat", "0", 0);
    imp.cvar_register(Some(&mut dq.bot_testrchat), "bot_testrchat", "0", 0);
    imp.cvar_register(Some(&mut dq.bot_challenge), "bot_challenge", "0", 0);
    imp.cvar_register(Some(&mut dq.bot_predictobstacles), "bot_predictobstacles", "1", 0);
    imp.cvar_register(Some(&mut dq.g_sp_skill), "g_spSkill", "2", 0);
    if g.ai_dmq3.gametype == GT_CTF {
        match imp.bot_get_level_item_goal(-1, "Red Flag") {
            Some(goal) => g.ai_dmq3.ctf_redflag = goal,
            None => bot_print(imp, PRT_WARNING, "CTF without Red Flag\n"),
        }
        match imp.bot_get_level_item_goal(-1, "Blue Flag") {
            Some(goal) => g.ai_dmq3.ctf_blueflag = goal,
            None => bot_print(imp, PRT_WARNING, "CTF without Blue Flag\n"),
        }
    }
    g.ai_dmq3.max_bspmodelindex = 0;
    let mut ent = imp.aas_next_bsp_entity(0);
    while ent != 0 {
        if let Some(model) = imp.aas_value_for_bsp_epair_key(ent, "model")
            && let Some(num) = model.strip_prefix('*')
        {
            let modelnum = atoi(num);
            if modelnum > g.ai_dmq3.max_bspmodelindex {
                g.ai_dmq3.max_bspmodelindex = modelnum;
            }
        }
        ent = imp.aas_next_bsp_entity(ent);
    }
    // initialize the waypoint heap
    bot_init_waypoints(g);
}

/// `BotShutdownDeathmatchAI`.
pub fn bot_shutdown_deathmatch_ai(g: &mut Game) {
    g.ai_dmq3.altroutegoals_setup = false;
}

