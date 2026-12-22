//! The bot AI node network: seek/battle/respawn states (port of
//! `code/game/ai_dmnet.c`, with `ai_dmnet.h`; retail baseq3, no
//! MISSIONPACK).
//!
//! `bs->ainode` is [`AiNode`]; C calls it as a function pointer, here
//! [`run_ai_node`] dispatches to the `ai_node_*` function. `AIEnter_*`
//! become `ai_enter_*`. A node returns true when the bot is done for this
//! frame, false to run the (new) node again.

use crate::GameImport;
use crate::ai_chat::{
    bot_chat_death, bot_chat_end_level, bot_chat_enemy_suicide, bot_chat_hit_no_death, bot_chat_hit_no_kill,
    bot_chat_hit_talking, bot_chat_kill, bot_chat_random, bot_chat_start_level, bot_chat_time,
};
use crate::ai_dmq3::{
    bot_ai_blocked, bot_ai_predict_obstacles, bot_aim_at_enemy, bot_alternate_route, bot_attack_move,
    bot_battle_use_items, bot_can_and_wants_to_rocket_jump, bot_check_attack, bot_choose_weapon,
    bot_clear_activate_goal_stack, bot_ctf_carrying_flag, bot_entity_visible, bot_find_enemy,
    bot_has_persistant_powerup_and_weapon, bot_in_lava_or_slime, bot_intermission, bot_is_dead, bot_is_observer,
    bot_map_scripts, bot_point_area_num, bot_pop_from_activate_goal_stack, bot_roam_goal, bot_setup_for_movement,
    bot_team, bot_team_goals, bot_update_battle_inventory, bot_wants_to_camp, bot_wants_to_chase,
    bot_wants_to_retreat, client_name, easy_client_name, entity_is_dead, entity_is_invisible, entity_is_shooting,
    in_field_of_vision,
};
use crate::ai_local::*;
use crate::ai_main::{bot_ai_bot_initial_chat, bot_ai_get_entity_state, bot_entity_info, bot_print, bot_reset_state, float_time};
use crate::ai_team::bot_voice_chat_only;
use crate::game::Game;
use crate::q_math::vec_to_angles;
use crate::local::MAX_NETNAME;
use q3_bg::*;
use q3_botlib::aas::{TFL_DEFAULT, TFL_GRAPPLEHOOK, TFL_LAVA, TFL_ROCKETJUMP, TFL_SLIME};
use q3_botlib::ai::chat::{CHAT_TEAM, CHAT_TELL, MAX_MESSAGE_SIZE};
use q3_botlib::ai::ea::ACTION_AFFIRMATIVE;
use q3_botlib::ai::goal::{BotGoal, GFL_DROPPED, GFL_ITEM};
use q3_botlib::ai::movement::{
    BotMoveResult, MOVE_WALK, MOVERESULT_BLOCKEDBYAVOIDSPOT, MOVERESULT_MOVEMENTVIEW, MOVERESULT_MOVEMENTVIEWSET,
    MOVERESULT_MOVEMENTWEAPON, MOVERESULT_SWIMVIEW, MOVERESULT_WAITING,
};
use q3_shared::math::{Vec3, angle_vectors_vm};
use q3_shared::surfaceflags::{CONTENTS_LAVA, CONTENTS_PLAYERCLIP, CONTENTS_SLIME, CONTENTS_SOLID, CONTENTS_WATER, MASK_SHOT};

/// `GFL_AIR`: goal flag for air goals (see be_ai_goal.h for the others).
pub const GFL_AIR: i32 = 128;

/// `LOOKAHEAD_DISTANCE` (unused in C too).
#[allow(dead_code)]
const LOOKAHEAD_DISTANCE: f32 = 300.0;

/// ai_dmnet.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `numnodeswitches`.
    pub numnodeswitches: usize,
    /// `nodeswitch[MAX_NODESWITCHES+1][144]`.
    pub nodeswitch: Vec<String>,
}

/// `Square`.
#[inline]
fn square(x: f32) -> f32 {
    x * x
}

/// Runs `bs->ainode(bs)`: the node's result (true: done for this frame).
pub fn run_ai_node(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, node: AiNode) -> bool {
    match node {
        AiNode::Intermission => ai_node_intermission(g, imp, bs),
        AiNode::Observer => ai_node_observer(g, imp, bs),
        AiNode::Respawn => ai_node_respawn(g, imp, bs),
        AiNode::Stand => ai_node_stand(g, imp, bs),
        AiNode::SeekActivateEntity => ai_node_seek_activate_entity(g, imp, bs),
        AiNode::SeekNbg => ai_node_seek_nbg(g, imp, bs),
        AiNode::SeekLtg => ai_node_seek_ltg(g, imp, bs),
        AiNode::BattleFight => ai_node_battle_fight(g, imp, bs),
        AiNode::BattleChase => ai_node_battle_chase(g, imp, bs),
        AiNode::BattleRetreat => ai_node_battle_retreat(g, imp, bs),
        AiNode::BattleNbg => ai_node_battle_nbg(g, imp, bs),
    }
}

/// `BotResetNodeSwitches`.
pub fn bot_reset_node_switches(g: &mut Game) {
    g.ai_dmnet.numnodeswitches = 0;
    g.ai_dmnet.nodeswitch.clear();
}

/// `BotDumpNodeSwitches`.
///
/// ioq3 fix: the switches are printed with a `"%s"` format.
pub fn bot_dump_node_switches(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let netname = client_name(imp, bs.client, MAX_NETNAME);
    bot_print(
        imp,
        PRT_MESSAGE,
        &format!("{netname} at {:.1} switched more than {MAX_NODESWITCHES} AI nodes\n", float_time(g)),
    );
    for s in g.ai_dmnet.nodeswitch.iter().take(g.ai_dmnet.numnodeswitches) {
        bot_print(imp, PRT_MESSAGE, s);
    }
    bot_print(imp, PRT_FATAL, "");
}

/// `BotRecordNodeSwitch`.
pub fn bot_record_node_switch(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState, node: &str, str_: &str, s: &str) {
    let netname = client_name(imp, bs.client, MAX_NETNAME);
    let line: String = format!("{netname} at {:2.1} entered {node}: {str_} from {s}\n", float_time(g))
        .chars()
        .take(143)
        .collect();
    let n = g.ai_dmnet.numnodeswitches;
    // nodeswitch[MAX_NODESWITCHES+1]: BotDeathmatchAI stops before overflow
    if n <= MAX_NODESWITCHES {
        if g.ai_dmnet.nodeswitch.len() > n {
            g.ai_dmnet.nodeswitch[n] = line;
        } else {
            g.ai_dmnet.nodeswitch.push(line);
        }
    }
    g.ai_dmnet.numnodeswitches += 1;
}

/// `BotGetAirGoal`: the water surface above the bot.
pub fn bot_get_air_goal(imp: &mut dyn GameImport, bs: &BotState) -> Option<BotGoal> {
    let mins = Vec3([-15.0, -15.0, -2.0]);
    let maxs = Vec3([15.0, 15.0, 2.0]);
    //trace up until we hit solid
    let mut end = bs.origin;
    end[2] += 1000.0;
    let bsptrace = imp.trace(bs.origin, mins, maxs, end, bs.entitynum, CONTENTS_SOLID | CONTENTS_PLAYERCLIP);
    //trace down until we hit water
    let end = bsptrace.endpos;
    let bsptrace = imp.trace(end, mins, maxs, bs.origin, bs.entitynum, CONTENTS_WATER | CONTENTS_SLIME | CONTENTS_LAVA);
    //if we found the water surface
    if bsptrace.fraction > 0.0 {
        let areanum = bot_point_area_num(imp, bsptrace.endpos);
        if areanum != 0 {
            let mut origin = bsptrace.endpos;
            origin[2] -= 2.0;
            return Some(BotGoal {
                origin,
                areanum,
                mins: Vec3([-15.0, -15.0, -1.0]),
                maxs: Vec3([15.0, 15.0, 1.0]),
                flags: GFL_AIR,
                number: 0,
                iteminfo: 0,
                entitynum: 0,
            });
        }
    }
    None
}

/// `BotGoForAir`: pushes an air goal (or a nearby goal out of the water)
/// if the bot needs air.
pub fn bot_go_for_air(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, tfl: i32, ltg: &BotGoal, range: f32) -> bool {
    //if the bot needs air
    if bs.lastair_time < float_time(g) - 6.0 {
        //if we can find an air goal
        if let Some(goal) = bot_get_air_goal(imp, bs) {
            imp.bot_push_goal(bs.gs, &goal);
            return true;
        } else {
            //get a nearby goal outside the water
            while imp.bot_choose_nbg_item(bs.gs, bs.origin, &bs.inventory, tfl, Some(ltg), range) {
                if let Some(goal) = imp.bot_get_top_goal(bs.gs) {
                    //if the goal is not in water
                    if imp.aas_point_contents(goal.origin) & (CONTENTS_WATER | CONTENTS_SLIME | CONTENTS_LAVA) == 0 {
                        return true;
                    }
                }
                imp.bot_pop_goal(bs.gs);
            }
            imp.bot_reset_avoid_goals(bs.gs);
        }
    }
    false
}

/// `BotNearbyGoal`: pushes a nearby item goal within `range`.
pub fn bot_nearby_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, tfl: i32, ltg: &BotGoal, mut range: f32) -> bool {
    //check if the bot should go for air
    if bot_go_for_air(g, imp, bs, tfl, ltg, range) {
        return true;
    }
    //if the bot is carrying the enemy flag
    if bot_ctf_carrying_flag(g, bs) != 0 {
        //if the bot is just a few secs away from the base
        if imp.aas_area_travel_time_to_goal_area(bs.areanum, Some(bs.origin), bs.teamgoal.areanum, TFL_DEFAULT) < 300 {
            //make the range really small
            range = 50.0;
        }
    }
    imp.bot_choose_nbg_item(bs.gs, bs.origin, &bs.inventory, tfl, Some(ltg), range)
}

/// `BotReachedGoal`.
pub fn bot_reached_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState, goal: &BotGoal) -> bool {
    if goal.flags & GFL_ITEM != 0 {
        //if touching the goal
        if imp.bot_touching_goal(bs.origin, goal) {
            if goal.flags & GFL_DROPPED == 0 {
                imp.bot_set_avoid_goal_time(bs.gs, goal.number, -1.0);
            }
            return true;
        }
        //if the goal isn't there
        if imp.bot_item_goal_in_vis_but_not_visible(bs.entitynum, bs.eye, bs.viewangles, goal) {
            return true;
        }
        //if in the goal area and below or above the goal and not swimming
        if bs.areanum == goal.areanum
            && bs.origin[0] > goal.origin[0] + goal.mins[0]
            && bs.origin[0] < goal.origin[0] + goal.maxs[0]
            && bs.origin[1] > goal.origin[1] + goal.mins[1]
            && bs.origin[1] < goal.origin[1] + goal.maxs[1]
            && !imp.aas_swimming(bs.origin)
        {
            return true;
        }
    } else if goal.flags & GFL_AIR != 0 {
        //if touching the goal
        if imp.bot_touching_goal(bs.origin, goal) {
            return true;
        }
        //if the bot got air
        if bs.lastair_time > float_time(g) - 1.0 {
            return true;
        }
    } else {
        //if touching the goal
        if imp.bot_touching_goal(bs.origin, goal) {
            return true;
        }
    }
    false
}

/// `BotGetItemLongTermGoal`: the item goal on top of the goal stack,
/// choosing a new one when reached or timed out.
pub fn bot_get_item_long_term_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, tfl: i32, goal: &mut BotGoal) -> bool {
    //if the bot has no goal
    match imp.bot_get_top_goal(bs.gs) {
        None => bs.ltg_time = 0.0,
        Some(top) => {
            *goal = top;
            //if the bot touches the current goal
            if bot_reached_goal(g, imp, bs, goal) {
                bot_choose_weapon(g, imp, bs);
                bs.ltg_time = 0.0;
            }
        }
    }
    //if it is time to find a new long term goal
    if bs.ltg_time < float_time(g) {
        //pop the current goal from the stack
        imp.bot_pop_goal(bs.gs);
        //choose a new goal
        if imp.bot_choose_ltg_item(bs.gs, bs.origin, &bs.inventory, tfl) {
            bs.ltg_time = float_time(g) + 20.0;
        } else {
            //the bot gets sorta stuck with all the avoid timings, shouldn't happen though
            //reset the avoid goals and the avoid reach
            imp.bot_reset_avoid_goals(bs.gs);
            imp.bot_reset_avoid_reach(bs.ms);
        }
        //get the goal at the top of the stack
        return match imp.bot_get_top_goal(bs.gs) {
            Some(top) => {
                *goal = top;
                true
            }
            None => false,
        };
    }
    true
}

/// Updates `goal` to follow client `ent` if it is in the PVS and in a
/// reachable area (the "update team goal" blocks).
fn update_follow_goal(imp: &mut dyn GameImport, goal: &mut BotGoal, ent: i32, entinfo: &q3_botlib::aas::AasEntityInfo) {
    //if the entity information is valid (entity in PVS)
    if entinfo.valid != 0 {
        let areanum = bot_point_area_num(imp, entinfo.origin);
        if areanum != 0 && imp.aas_area_reachability(areanum) != 0 {
            //update team goal
            goal.entitynum = ent;
            goal.areanum = areanum;
            goal.origin = entinfo.origin;
            goal.mins = Vec3([-8.0; 3]);
            goal.maxs = Vec3([8.0; 3]);
        }
    }
}

/// `vectoangles(target - bs->origin, bs->ideal_viewangles)` with the roll
/// halved: look strategically around for enemies.
fn look_at_roam_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let target = bot_roam_goal(g, imp, bs);
    bs.ideal_viewangles = vec_to_angles(target - bs.origin);
    bs.ideal_viewangles[2] *= 0.5;
}

/// The crouch decision of the accompany and camp goals.
fn maybe_crouch(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    //don't crouch if crouched less than 5 seconds ago
    if bs.attackcrouch_time < float_time(g) - 5.0 {
        let croucher = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CROUCHER, 0.0, 1.0);
        if g.random() < bs.thinktime * croucher {
            bs.attackcrouch_time = float_time(g) + 5.0 + croucher * 15.0;
        }
    }
}

/// `BotGetLongTermGoal`: the goal for the current long term goal type
/// (team goals in one function, as the C comment says: "we could also
/// create a seperate AI node for every long term goal type however this
/// saves us a lot of code").
///
/// ioq3 fix: a kill order is only done when the enemy was killed after
/// the order was given (and `lastkilledplayer` is no longer reset).
pub fn bot_get_long_term_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, tfl: i32, retreat: bool, goal: &mut BotGoal) -> bool {
    if bs.ltgtype == LTG_TEAMHELP && !retreat {
        //check for bot typing status message
        if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
            let netname = easy_client_name(imp, bs.teammate, MAX_NETNAME);
            bot_ai_bot_initial_chat(g, imp, bs, "help_start", &[&netname]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bot_voice_chat_only(g, imp, bs, bs.decisionmaker, VOICECHAT_YES);
            imp.ea_action(bs.client, ACTION_AFFIRMATIVE);
            bs.teammessage_time = 0.0;
        }
        //if trying to help the team mate for more than a minute
        if bs.teamgoal_time < float_time(g) {
            bs.ltgtype = 0;
        }
        //if the team mate IS visible for quite some time
        if bs.teammatevisible_time < float_time(g) - 10.0 {
            bs.ltgtype = 0;
        }
        //get entity information of the companion
        let entinfo = bot_entity_info(imp, bs.teammate);
        //if the team mate is visible
        if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.teammate) != 0.0 {
            //if close just stand still there
            let dir = entinfo.origin - bs.origin;
            if dir.length_squared() < square(100.0) {
                imp.bot_reset_avoid_reach(bs.ms);
                return false;
            }
        } else {
            //last time the bot was NOT visible
            bs.teammatevisible_time = float_time(g);
        }
        let teammate = bs.teammate;
        update_follow_goal(imp, &mut bs.teamgoal, teammate, &entinfo);
        *goal = bs.teamgoal;
        return true;
    }
    //if the bot accompanies someone
    if bs.ltgtype == LTG_TEAMACCOMPANY && !retreat {
        //check for bot typing status message
        if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
            let netname = easy_client_name(imp, bs.teammate, MAX_NETNAME);
            bot_ai_bot_initial_chat(g, imp, bs, "accompany_start", &[&netname]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bot_voice_chat_only(g, imp, bs, bs.decisionmaker, VOICECHAT_YES);
            imp.ea_action(bs.client, ACTION_AFFIRMATIVE);
            bs.teammessage_time = 0.0;
        }
        //if accompanying the companion for 3 minutes
        if bs.teamgoal_time < float_time(g) {
            let netname = easy_client_name(imp, bs.teammate, MAX_NETNAME);
            bot_ai_bot_initial_chat(g, imp, bs, "accompany_stop", &[&netname]);
            imp.bot_enter_chat(bs.cs, bs.teammate, CHAT_TELL);
            bs.ltgtype = 0;
        }
        //get entity information of the companion
        let entinfo = bot_entity_info(imp, bs.teammate);
        //if the companion is visible
        if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.teammate) != 0.0 {
            //update visible time
            bs.teammatevisible_time = float_time(g);
            let dir = entinfo.origin - bs.origin;
            if dir.length_squared() < square(bs.formation_dist) {
                // if the client being followed bumps into this bot then
                // the bot should back up
                let botinfo = bot_entity_info(imp, bs.entitynum);
                // if the followed client is not standing ontop of the bot
                if botinfo.origin[2] + botinfo.maxs[2] > entinfo.origin[2] + entinfo.mins[2] {
                    // if the bounding boxes touch each other
                    let touch = (0..3).all(|k| {
                        botinfo.origin[k] + botinfo.maxs[k] > entinfo.origin[k] + entinfo.mins[k] - 4.0
                            && botinfo.origin[k] + botinfo.mins[k] < entinfo.origin[k] + entinfo.maxs[k] + 4.0
                    });
                    if touch {
                        // if the followed client looks in the direction of this bot
                        let (mut dir, _, _) = angle_vectors_vm(entinfo.angles);
                        dir[2] = 0.0;
                        dir.normalize();
                        let mut dir2 = bs.origin - entinfo.origin;
                        dir2.normalize();
                        if dir.dot(dir2) > 0.7 {
                            // back up
                            bot_setup_for_movement(imp, bs);
                            imp.bot_move_in_direction(bs.ms, dir2, 400.0, MOVE_WALK);
                        }
                    }
                }
                //check if the bot wants to crouch
                maybe_crouch(g, imp, bs);
                //don't crouch when swimming
                if imp.aas_swimming(bs.origin) {
                    bs.attackcrouch_time = float_time(g) - 1.0;
                }
                //if not arrived yet or arived some time ago
                if bs.arrive_time < float_time(g) - 2.0 {
                    //if not arrived yet
                    if bs.arrive_time == 0.0 {
                        imp.ea_gesture(bs.client);
                        let netname = easy_client_name(imp, bs.teammate, MAX_NETNAME);
                        bot_ai_bot_initial_chat(g, imp, bs, "accompany_arrive", &[&netname]);
                        imp.bot_enter_chat(bs.cs, bs.teammate, CHAT_TELL);
                        bs.arrive_time = float_time(g);
                    }
                    //if the bot wants to crouch
                    else if bs.attackcrouch_time > float_time(g) {
                        imp.ea_crouch(bs.client);
                    }
                    //else do some model taunts
                    else if g.random() < bs.thinktime * 0.05 {
                        //do a gesture :)
                        imp.ea_gesture(bs.client);
                    }
                }
                //if just arrived look at the companion
                if bs.arrive_time > float_time(g) - 2.0 {
                    bs.ideal_viewangles = vec_to_angles(entinfo.origin - bs.origin);
                    bs.ideal_viewangles[2] *= 0.5;
                }
                //else look strategically around for enemies
                else if g.random() < bs.thinktime * 0.8 {
                    look_at_roam_goal(g, imp, bs);
                }
                //check if the bot wants to go for air
                let teamgoal = bs.teamgoal;
                let tfl = bs.tfl;
                if bot_go_for_air(g, imp, bs, tfl, &teamgoal, 400.0) {
                    imp.bot_reset_last_avoid_reach(bs.ms);
                    //time the bot gets to pick up the nearby goal item
                    bs.nbg_time = float_time(g) + 8.0;
                    ai_enter_seek_nbg(g, imp, bs, "BotLongTermGoal: go for air");
                    return false;
                }
                imp.bot_reset_avoid_reach(bs.ms);
                return false;
            }
        }
        let teammate = bs.teammate;
        update_follow_goal(imp, &mut bs.teamgoal, teammate, &entinfo);
        //the goal the bot should go for
        *goal = bs.teamgoal;
        //if the companion is NOT visible for too long
        if bs.teammatevisible_time < float_time(g) - 60.0 {
            let netname = easy_client_name(imp, bs.teammate, MAX_NETNAME);
            bot_ai_bot_initial_chat(g, imp, bs, "accompany_cannotfind", &[&netname]);
            imp.bot_enter_chat(bs.cs, bs.teammate, CHAT_TELL);
            bs.ltgtype = 0;
            // just to make sure the bot won't spam this message
            bs.teammatevisible_time = float_time(g);
        }
        return true;
    }
    if bs.ltgtype == LTG_DEFENDKEYAREA
        && imp.aas_area_travel_time_to_goal_area(bs.areanum, Some(bs.origin), bs.teamgoal.areanum, TFL_DEFAULT) as f32
            > bs.defendaway_range
    {
        bs.defendaway_time = 0.0;
    }
    //if defending a key area
    if bs.ltgtype == LTG_DEFENDKEYAREA && !retreat && bs.defendaway_time < float_time(g) {
        //check for bot typing status message
        if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
            let buf = imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default();
            bot_ai_bot_initial_chat(g, imp, bs, "defend_start", &[&buf]);
            imp.bot_enter_chat(bs.cs, 0, CHAT_TEAM);
            bot_voice_chat_only(g, imp, bs, -1, VOICECHAT_ONDEFENSE);
            bs.teammessage_time = 0.0;
        }
        //set the bot goal
        *goal = bs.teamgoal;
        //stop after 2 minutes
        if bs.teamgoal_time < float_time(g) {
            let buf = imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default();
            bot_ai_bot_initial_chat(g, imp, bs, "defend_stop", &[&buf]);
            imp.bot_enter_chat(bs.cs, 0, CHAT_TEAM);
            bs.ltgtype = 0;
        }
        //if very close... go away for some time
        let dir = goal.origin - bs.origin;
        if dir.length_squared() < square(70.0) {
            imp.bot_reset_avoid_reach(bs.ms);
            bs.defendaway_time = float_time(g) + 3.0 + 3.0 * g.random();
            if bot_has_persistant_powerup_and_weapon(bs) {
                bs.defendaway_range = 100.0;
            } else {
                bs.defendaway_range = 350.0;
            }
        }
        return true;
    }
    //going to kill someone
    if bs.ltgtype == LTG_KILL && !retreat {
        //check for bot typing status message
        if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
            let buf = easy_client_name(imp, bs.teamgoal.entitynum, MAX_MESSAGE_SIZE);
            bot_ai_bot_initial_chat(g, imp, bs, "kill_start", &[&buf]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bs.teammessage_time = 0.0;
        }
        if bs.killedenemy_time > bs.teamgoal_time - TEAM_KILL_SOMEONE && bs.lastkilledplayer == bs.teamgoal.entitynum {
            let buf = easy_client_name(imp, bs.teamgoal.entitynum, MAX_MESSAGE_SIZE);
            bot_ai_bot_initial_chat(g, imp, bs, "kill_done", &[&buf]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bs.ltgtype = 0;
        }
        if bs.teamgoal_time < float_time(g) {
            bs.ltgtype = 0;
        }
        //just roam around
        return bot_get_item_long_term_goal(g, imp, bs, tfl, goal);
    }
    //get an item
    if bs.ltgtype == LTG_GETITEM && !retreat {
        //check for bot typing status message
        if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
            let buf = imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default();
            bot_ai_bot_initial_chat(g, imp, bs, "getitem_start", &[&buf]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bot_voice_chat_only(g, imp, bs, bs.decisionmaker, VOICECHAT_YES);
            imp.ea_action(bs.client, ACTION_AFFIRMATIVE);
            bs.teammessage_time = 0.0;
        }
        //set the bot goal
        *goal = bs.teamgoal;
        //stop after some time
        if bs.teamgoal_time < float_time(g) {
            bs.ltgtype = 0;
        }
        if imp.bot_item_goal_in_vis_but_not_visible(bs.entitynum, bs.eye, bs.viewangles, goal) {
            let buf = imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default();
            bot_ai_bot_initial_chat(g, imp, bs, "getitem_notthere", &[&buf]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bs.ltgtype = 0;
        } else if bot_reached_goal(g, imp, bs, goal) {
            let buf = imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default();
            bot_ai_bot_initial_chat(g, imp, bs, "getitem_gotit", &[&buf]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bs.ltgtype = 0;
        }
        return true;
    }
    //if camping somewhere
    if (bs.ltgtype == LTG_CAMP || bs.ltgtype == LTG_CAMPORDER) && !retreat {
        //check for bot typing status message
        if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
            if bs.ltgtype == LTG_CAMPORDER {
                let netname = easy_client_name(imp, bs.teammate, MAX_NETNAME);
                bot_ai_bot_initial_chat(g, imp, bs, "camp_start", &[&netname]);
                imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
                bot_voice_chat_only(g, imp, bs, bs.decisionmaker, VOICECHAT_YES);
                imp.ea_action(bs.client, ACTION_AFFIRMATIVE);
            }
            bs.teammessage_time = 0.0;
        }
        //set the bot goal
        *goal = bs.teamgoal;
        if bs.teamgoal_time < float_time(g) {
            if bs.ltgtype == LTG_CAMPORDER {
                bot_ai_bot_initial_chat(g, imp, bs, "camp_stop", &[]);
                imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            }
            bs.ltgtype = 0;
        }
        //if really near the camp spot
        let dir = goal.origin - bs.origin;
        if dir.length_squared() < square(60.0) {
            //if not arrived yet
            if bs.arrive_time == 0.0 {
                if bs.ltgtype == LTG_CAMPORDER {
                    let netname = easy_client_name(imp, bs.teammate, MAX_NETNAME);
                    bot_ai_bot_initial_chat(g, imp, bs, "camp_arrive", &[&netname]);
                    imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
                    bot_voice_chat_only(g, imp, bs, bs.decisionmaker, VOICECHAT_INPOSITION);
                }
                bs.arrive_time = float_time(g);
            }
            //look strategically around for enemies
            if g.random() < bs.thinktime * 0.8 {
                look_at_roam_goal(g, imp, bs);
            }
            //check if the bot wants to crouch
            maybe_crouch(g, imp, bs);
            //if the bot wants to crouch
            if bs.attackcrouch_time > float_time(g) {
                imp.ea_crouch(bs.client);
            }
            //don't crouch when swimming
            if imp.aas_swimming(bs.origin) {
                bs.attackcrouch_time = float_time(g) - 1.0;
            }
            //make sure the bot is not gonna drown
            if imp.point_contents(bs.eye, bs.entitynum) & (CONTENTS_WATER | CONTENTS_SLIME | CONTENTS_LAVA) != 0 {
                if bs.ltgtype == LTG_CAMPORDER {
                    bot_ai_bot_initial_chat(g, imp, bs, "camp_stop", &[]);
                    imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
                    if bs.lastgoal_ltgtype == LTG_CAMPORDER {
                        bs.lastgoal_ltgtype = 0;
                    }
                }
                bs.ltgtype = 0;
            }
            //FIXME: move around a bit
            imp.bot_reset_avoid_reach(bs.ms);
            return false;
        }
        return true;
    }
    //patrolling along several waypoints
    if bs.ltgtype == LTG_PATROL && !retreat {
        //check for bot typing status message
        if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
            let names: Vec<&str> = bs.patrolpoints.iter().map(|wp| wp.name.as_str()).collect();
            let buf: String = names.join(" to ").chars().take(MAX_MESSAGE_SIZE - 1).collect();
            bot_ai_bot_initial_chat(g, imp, bs, "patrol_start", &[&buf]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bot_voice_chat_only(g, imp, bs, bs.decisionmaker, VOICECHAT_YES);
            imp.ea_action(bs.client, ACTION_AFFIRMATIVE);
            bs.teammessage_time = 0.0;
        }
        let Some(cur) = bs.curpatrolpoint.filter(|&c| c < bs.patrolpoints.len()) else {
            bs.ltgtype = 0;
            return false;
        };
        let last = bs.patrolpoints.len() - 1;
        //if the bot touches the current goal
        let mut cur = Some(cur);
        if let Some(c) = cur
            && imp.bot_touching_goal(bs.origin, &bs.patrolpoints[c].goal)
        {
            // prev / next of the C list are the neighbours in the Vec
            let prev = c.checked_sub(1);
            let next = (c < last).then_some(c + 1);
            if bs.patrolflags & PATROL_BACK != 0 {
                if prev.is_some() {
                    cur = prev;
                } else {
                    cur = next;
                    bs.patrolflags &= !PATROL_BACK;
                }
            } else if next.is_some() {
                cur = next;
            } else {
                cur = prev;
                bs.patrolflags |= PATROL_BACK;
            }
        }
        bs.curpatrolpoint = cur;
        //stop after 5 minutes
        if bs.teamgoal_time < float_time(g) {
            bot_ai_bot_initial_chat(g, imp, bs, "patrol_stop", &[]);
            imp.bot_enter_chat(bs.cs, bs.decisionmaker, CHAT_TELL);
            bs.ltgtype = 0;
        }
        let Some(c) = bs.curpatrolpoint else {
            bs.ltgtype = 0;
            return false;
        };
        *goal = bs.patrolpoints[c].goal;
        return true;
    }
    if g.ai_dmq3.gametype == GT_CTF {
        //if going for enemy flag
        if bs.ltgtype == LTG_GETFLAG {
            //check for bot typing status message
            if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
                bot_ai_bot_initial_chat(g, imp, bs, "captureflag_start", &[]);
                imp.bot_enter_chat(bs.cs, 0, CHAT_TEAM);
                bot_voice_chat_only(g, imp, bs, -1, VOICECHAT_ONGETFLAG);
                bs.teammessage_time = 0.0;
            }
            match bot_team(g, bs) {
                TEAM_RED => *goal = g.ai_dmq3.ctf_blueflag,
                TEAM_BLUE => *goal = g.ai_dmq3.ctf_redflag,
                _ => {
                    bs.ltgtype = 0;
                    return false;
                }
            }
            //if touching the flag
            if imp.bot_touching_goal(bs.origin, goal) {
                // make sure the bot knows the flag isn't there anymore
                match bot_team(g, bs) {
                    TEAM_RED => bs.blueflagstatus = 1,
                    TEAM_BLUE => bs.redflagstatus = 1,
                    _ => {}
                }
                bs.ltgtype = 0;
            }
            //stop after 3 minutes
            if bs.teamgoal_time < float_time(g) {
                bs.ltgtype = 0;
            }
            *goal = bot_alternate_route(g, imp, bs, goal);
            return true;
        }
        //if rushing to the base
        if bs.ltgtype == LTG_RUSHBASE && bs.rushbaseaway_time < float_time(g) {
            match bot_team(g, bs) {
                TEAM_RED => *goal = g.ai_dmq3.ctf_redflag,
                TEAM_BLUE => *goal = g.ai_dmq3.ctf_blueflag,
                _ => {
                    bs.ltgtype = 0;
                    return false;
                }
            }
            //if not carrying the flag anymore
            if bot_ctf_carrying_flag(g, bs) == 0 {
                bs.ltgtype = 0;
            }
            //quit rushing after 2 minutes
            if bs.teamgoal_time < float_time(g) {
                bs.ltgtype = 0;
            }
            //if touching the base flag the bot should loose the enemy flag
            if imp.bot_touching_goal(bs.origin, goal) {
                //if the bot is still carrying the enemy flag then the
                //base flag is gone, now just walk near the base a bit
                if bot_ctf_carrying_flag(g, bs) != 0 {
                    imp.bot_reset_avoid_reach(bs.ms);
                    bs.rushbaseaway_time = float_time(g) + 5.0 + 10.0 * g.random();
                    //FIXME: add chat to tell the others to get back the flag
                } else {
                    bs.ltgtype = 0;
                }
            }
            *goal = bot_alternate_route(g, imp, bs, goal);
            return true;
        }
        //returning flag
        if bs.ltgtype == LTG_RETURNFLAG {
            //check for bot typing status message
            if bs.teammessage_time != 0.0 && bs.teammessage_time < float_time(g) {
                bot_ai_bot_initial_chat(g, imp, bs, "returnflag_start", &[]);
                imp.bot_enter_chat(bs.cs, 0, CHAT_TEAM);
                bot_voice_chat_only(g, imp, bs, -1, VOICECHAT_ONRETURNFLAG);
                bs.teammessage_time = 0.0;
            }
            match bot_team(g, bs) {
                TEAM_RED => *goal = g.ai_dmq3.ctf_blueflag,
                TEAM_BLUE => *goal = g.ai_dmq3.ctf_redflag,
                _ => {
                    bs.ltgtype = 0;
                    return false;
                }
            }
            //if touching the flag
            if imp.bot_touching_goal(bs.origin, goal) {
                bs.ltgtype = 0;
            }
            //stop after 3 minutes
            if bs.teamgoal_time < float_time(g) {
                bs.ltgtype = 0;
            }
            *goal = bot_alternate_route(g, imp, bs, goal);
            return true;
        }
    }
    //normal goal stuff
    bot_get_item_long_term_goal(g, imp, bs, tfl, goal)
}

/// `BotLongTermGoal`: leading a team mate, else `BotGetLongTermGoal`.
pub fn bot_long_term_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, tfl: i32, retreat: bool, goal: &mut BotGoal) -> bool {
    //if the bot is leading someone and not retreating
    if bs.lead_time > 0.0 && !retreat {
        if bs.lead_time < float_time(g) {
            let teammate = easy_client_name(imp, bs.lead_teammate, MAX_MESSAGE_SIZE);
            bot_ai_bot_initial_chat(g, imp, bs, "lead_stop", &[&teammate]);
            imp.bot_enter_chat(bs.cs, bs.teammate, CHAT_TELL);
            bs.lead_time = 0.0;
            return bot_get_long_term_goal(g, imp, bs, tfl, retreat, goal);
        }
        if bs.leadmessage_time < 0.0 && -bs.leadmessage_time < float_time(g) {
            let teammate = easy_client_name(imp, bs.lead_teammate, MAX_MESSAGE_SIZE);
            bot_ai_bot_initial_chat(g, imp, bs, "followme", &[&teammate]);
            imp.bot_enter_chat(bs.cs, bs.teammate, CHAT_TELL);
            bs.leadmessage_time = float_time(g);
        }
        //get entity information of the companion
        let entinfo = bot_entity_info(imp, bs.lead_teammate);
        let lead = bs.lead_teammate;
        update_follow_goal(imp, &mut bs.lead_teamgoal, lead, &entinfo);
        //if the team mate is visible
        if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.lead_teammate) != 0.0 {
            bs.leadvisible_time = float_time(g);
        }
        //if the team mate is not visible for 1 seconds
        if bs.leadvisible_time < float_time(g) - 1.0 {
            bs.leadbackup_time = float_time(g) + 2.0;
        }
        //distance towards the team mate
        let squaredist = (bs.origin - bs.lead_teamgoal.origin).length_squared();
        //if backing up towards the team mate
        if bs.leadbackup_time > float_time(g) {
            if bs.leadmessage_time < float_time(g) - 20.0 {
                let teammate = easy_client_name(imp, bs.lead_teammate, MAX_MESSAGE_SIZE);
                bot_ai_bot_initial_chat(g, imp, bs, "followme", &[&teammate]);
                imp.bot_enter_chat(bs.cs, bs.teammate, CHAT_TELL);
                bs.leadmessage_time = float_time(g);
            }
            //if very close to the team mate
            if squaredist < square(100.0) {
                bs.leadbackup_time = 0.0;
            }
            //the bot should go back to the team mate
            *goal = bs.lead_teamgoal;
            return true;
        } else {
            //if quite distant from the team mate
            if squaredist > square(500.0) {
                if bs.leadmessage_time < float_time(g) - 20.0 {
                    let teammate = easy_client_name(imp, bs.lead_teammate, MAX_MESSAGE_SIZE);
                    bot_ai_bot_initial_chat(g, imp, bs, "followme", &[&teammate]);
                    imp.bot_enter_chat(bs.cs, bs.teammate, CHAT_TELL);
                    bs.leadmessage_time = float_time(g);
                }
                //look at the team mate
                bs.ideal_viewangles = vec_to_angles(entinfo.origin - bs.origin);
                bs.ideal_viewangles[2] *= 0.5;
                //just wait for the team mate
                return false;
            }
        }
    }
    bot_get_long_term_goal(g, imp, bs, tfl, retreat, goal)
}

/// `AIEnter_Intermission`.
pub fn ai_enter_intermission(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "intermission", "", s);
    //reset the bot state
    bot_reset_state(g, imp, bs);
    //check for end level chat
    if bot_chat_end_level(g, imp, bs) {
        imp.bot_enter_chat(bs.cs, 0, bs.chatto);
    }
    bs.ainode = Some(AiNode::Intermission);
}

/// `AINode_Intermission`.
pub fn ai_node_intermission(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    //if the intermission ended
    if !bot_intermission(g, bs) {
        if bot_chat_start_level(g, imp, bs) {
            bs.stand_time = float_time(g) + bot_chat_time(g, imp, bs);
        } else {
            bs.stand_time = float_time(g) + 2.0;
        }
        ai_enter_stand(g, imp, bs, "intermission: chat");
    }
    true
}

/// `AIEnter_Observer`.
pub fn ai_enter_observer(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "observer", "", s);
    //reset the bot state
    bot_reset_state(g, imp, bs);
    bs.ainode = Some(AiNode::Observer);
}

/// `AINode_Observer`.
pub fn ai_node_observer(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    //if the bot left observer mode
    if !bot_is_observer(imp, bs) {
        ai_enter_stand(g, imp, bs, "observer: left observer");
    }
    true
}

/// `AIEnter_Stand`.
pub fn ai_enter_stand(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "stand", "", s);
    bs.standfindenemy_time = float_time(g) + 1.0;
    bs.ainode = Some(AiNode::Stand);
}

/// `AINode_Stand`: stands still while chatting.
pub fn ai_node_stand(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    //if the bot's health decreased
    if bs.lastframe_health > bs.inventory[INVENTORY_HEALTH] && bot_chat_hit_talking(g, imp, bs) {
        bs.standfindenemy_time = float_time(g) + bot_chat_time(g, imp, bs) + 0.1;
        bs.stand_time = float_time(g) + bot_chat_time(g, imp, bs) + 0.1;
    }
    if bs.standfindenemy_time < float_time(g) {
        if bot_find_enemy(g, imp, bs, -1) {
            ai_enter_battle_fight(g, imp, bs, "stand: found enemy");
            return false;
        }
        bs.standfindenemy_time = float_time(g) + 1.0;
    }
    // put up chat icon
    imp.ea_talk(bs.client);
    // when done standing
    if bs.stand_time < float_time(g) {
        imp.bot_enter_chat(bs.cs, 0, bs.chatto);
        ai_enter_seek_ltg(g, imp, bs, "stand: time out");
        return false;
    }
    true
}

/// `AIEnter_Respawn`.
pub fn ai_enter_respawn(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "respawn", "", s);
    //reset some states
    imp.bot_reset_move_state(bs.ms);
    imp.bot_reset_goal_state(bs.gs);
    imp.bot_reset_avoid_goals(bs.gs);
    imp.bot_reset_avoid_reach(bs.ms);
    //if the bot wants to chat
    if bot_chat_death(g, imp, bs) {
        bs.respawn_time = float_time(g) + bot_chat_time(g, imp, bs);
        bs.respawnchat_time = float_time(g);
    } else {
        bs.respawn_time = float_time(g) + 1.0 + g.random();
        bs.respawnchat_time = 0.0;
    }
    //set respawn state
    bs.respawn_wait = false;
    bs.ainode = Some(AiNode::Respawn);
}

/// `AINode_Respawn`.
pub fn ai_node_respawn(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    // if waiting for the actual respawn
    if bs.respawn_wait {
        if !bot_is_dead(bs) {
            ai_enter_seek_ltg(g, imp, bs, "respawn: respawned");
        } else {
            imp.ea_respawn(bs.client);
        }
    } else if bs.respawn_time < float_time(g) {
        // wait until respawned
        bs.respawn_wait = true;
        // elementary action respawn
        imp.ea_respawn(bs.client);
        if bs.respawnchat_time != 0.0 {
            imp.bot_enter_chat(bs.cs, 0, bs.chatto);
            bs.enemy = -1;
        }
    }
    if bs.respawnchat_time != 0.0 && bs.respawnchat_time < float_time(g) - 0.5 {
        imp.ea_talk(bs.client);
    }
    true
}

/// `BotSelectActivateWeapon`: a weapon to shoot buttons with, -1 if none.
///
/// ioq3 fix: the grenade launcher is also considered.
pub fn bot_select_activate_weapon(bs: &BotState) -> i32 {
    let inv = &bs.inventory;
    if inv[INVENTORY_MACHINEGUN] > 0 && inv[INVENTORY_BULLETS] > 0 {
        WEAPONINDEX_MACHINEGUN
    } else if inv[INVENTORY_SHOTGUN] > 0 && inv[INVENTORY_SHELLS] > 0 {
        WEAPONINDEX_SHOTGUN
    } else if inv[INVENTORY_PLASMAGUN] > 0 && inv[INVENTORY_CELLS] > 0 {
        WEAPONINDEX_PLASMAGUN
    } else if inv[INVENTORY_LIGHTNING] > 0 && inv[INVENTORY_LIGHTNINGAMMO] > 0 {
        WEAPONINDEX_LIGHTNING
    } else if inv[INVENTORY_GRENADELAUNCHER] > 0 && inv[INVENTORY_GRENADES] > 0 {
        WEAPONINDEX_GRENADE_LAUNCHER
    } else if inv[INVENTORY_RAILGUN] > 0 && inv[INVENTORY_SLUGS] > 0 {
        WEAPONINDEX_RAILGUN
    } else if inv[INVENTORY_ROCKETLAUNCHER] > 0 && inv[INVENTORY_ROCKETS] > 0 {
        WEAPONINDEX_ROCKET_LAUNCHER
    } else if inv[INVENTORY_BFG10K] > 0 && inv[INVENTORY_BFGAMMO] > 0 {
        WEAPONINDEX_BFG
    } else {
        -1
    }
}

/// Aims `moveresult` at `target` with `weapon` and shoots once the aim is
/// close and the line is clear (shared by both `BotClearPath` cases).
fn shoot_obstacle(g: &Game, imp: &mut dyn GameImport, bs: &BotState, moveresult: &mut BotMoveResult, target: Vec3, number: i32) {
    if moveresult.weapon != 0 {
        moveresult.flags |= MOVERESULT_MOVEMENTWEAPON | MOVERESULT_MOVEMENTVIEW;
        // if holding the right weapon
        if bs.cur_ps.weapon == moveresult.weapon {
            // if the bot is pretty close with its aim
            if in_field_of_vision(bs.viewangles, 20.0, moveresult.ideal_viewangles) {
                let bsptrace = imp.trace(bs.eye, Vec3::ZERO, Vec3::ZERO, target, bs.entitynum, MASK_SHOT);
                // if the mine is visible from the current position
                if bsptrace.fraction >= 1.0 || bsptrace.entity_num == number {
                    // shoot at the mine
                    imp.ea_attack(bs.client);
                }
            }
        }
    }
    let _ = g;
}

/// `BotClearPath`: try to deactivate obstacles like proximity mines on the
/// bot's path (only kamikaze bodies and prox mines, which retail baseq3
/// never has).
pub fn bot_clear_path(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, moveresult: &mut BotMoveResult) {
    // if there is a dead body wearing kamikze nearby
    if bs.kamikazebody != 0 {
        // if the bot's view angles and weapon are not used for movement
        if moveresult.flags & (MOVERESULT_MOVEMENTVIEW | MOVERESULT_MOVEMENTWEAPON) == 0 {
            let (_, state) = bot_ai_get_entity_state(g, imp, bs.kamikazebody as usize);
            let mut target = state.pos.tr_base;
            target[2] += 8.0;
            moveresult.ideal_viewangles = vec_to_angles(target - bs.eye);
            moveresult.weapon = bot_select_activate_weapon(bs);
            if moveresult.weapon == -1 {
                // FIXME: run away!
                moveresult.weapon = 0;
            }
            shoot_obstacle(g, imp, bs, moveresult, target, state.number);
        }
    }
    if moveresult.flags & MOVERESULT_BLOCKEDBYAVOIDSPOT != 0 {
        bs.blockedbyavoidspot_time = float_time(g) + 5.0;
    }
    // if blocked by an avoid spot and the view angles and weapon are used for movement
    if bs.blockedbyavoidspot_time > float_time(g)
        && moveresult.flags & (MOVERESULT_MOVEMENTVIEW | MOVERESULT_MOVEMENTWEAPON) == 0
    {
        let mut bestdist = 300.0;
        let mut bestmine = None;
        for i in 0..bs.numproxmines.max(0) as usize {
            let (_, state) = bot_ai_get_entity_state(g, imp, bs.proxmines[i] as usize);
            let dist = (state.pos.tr_base - bs.origin).length();
            if dist < bestdist {
                bestdist = dist;
                bestmine = Some(i);
            }
        }
        if let Some(best) = bestmine {
            // deactivate prox mines in the bot's path by shooting
            // rockets or plasma cells etc. at them
            let (_, state) = bot_ai_get_entity_state(g, imp, bs.proxmines[best] as usize);
            let mut target = state.pos.tr_base;
            target[2] += 2.0;
            moveresult.ideal_viewangles = vec_to_angles(target - bs.eye);
            // if the bot has a weapon that does splash damage
            let inv = &bs.inventory;
            moveresult.weapon = if inv[INVENTORY_PLASMAGUN] > 0 && inv[INVENTORY_CELLS] > 0 {
                WEAPONINDEX_PLASMAGUN
            } else if inv[INVENTORY_ROCKETLAUNCHER] > 0 && inv[INVENTORY_ROCKETS] > 0 {
                WEAPONINDEX_ROCKET_LAUNCHER
            } else if inv[INVENTORY_BFG10K] > 0 && inv[INVENTORY_BFGAMMO] > 0 {
                WEAPONINDEX_BFG
            } else {
                0
            };
            shoot_obstacle(g, imp, bs, moveresult, target, state.number);
        }
    }
}

/// `AIEnter_Seek_ActivateEntity`.
pub fn ai_enter_seek_activate_entity(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "activate entity", "", s);
    bs.ainode = Some(AiNode::SeekActivateEntity);
}

/// The travel flags every seek / battle node sets up (`bot_grapple`,
/// lava / slime, optionally rocket jumping).
fn setup_travel_flags(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, rocketjump: bool) {
    bs.tfl = TFL_DEFAULT;
    if g.ai_dmq3.bot_grapple.integer != 0 {
        bs.tfl |= TFL_GRAPPLEHOOK;
    }
    //if in lava or slime the bot should be able to get out
    if bot_in_lava_or_slime(imp, bs) {
        bs.tfl |= TFL_LAVA | TFL_SLIME;
    }
    if rocketjump && bot_can_and_wants_to_rocket_jump(g, imp, bs) {
        bs.tfl |= TFL_ROCKETJUMP;
    }
}

/// The view handling after a movement towards `goal` in the seek nodes
/// (`waiting` roam look, else the movement view target).
fn seek_view(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, moveresult: &BotMoveResult, goal: &BotGoal) {
    //if the viewangles are used for the movement
    if moveresult.flags & (MOVERESULT_MOVEMENTVIEWSET | MOVERESULT_MOVEMENTVIEW | MOVERESULT_SWIMVIEW) != 0 {
        bs.ideal_viewangles = moveresult.ideal_viewangles;
    }
    //if waiting for something
    else if moveresult.flags & MOVERESULT_WAITING != 0 {
        if g.random() < bs.thinktime * 0.8 {
            look_at_roam_goal(g, imp, bs);
        }
    } else if bs.flags & BFL_IDEALVIEWSET == 0 {
        if let Some(target) = imp.bot_movement_view_target(bs.ms, Some(goal), bs.tfl, 300.0) {
            bs.ideal_viewangles = vec_to_angles(target - bs.origin);
        } else {
            //FIXME: look at cluster portals?
            bs.ideal_viewangles = vec_to_angles(moveresult.movedir);
        }
        bs.ideal_viewangles[2] *= 0.5;
    }
}

/// `AINode_Seek_ActivateEntity`: go to (or shoot) a button that opens the
/// way.
pub fn ai_node_seek_activate_entity(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if bot_is_observer(imp, bs) {
        bot_clear_activate_goal_stack(g, imp, bs);
        ai_enter_observer(g, imp, bs, "active entity: observer");
        return false;
    }
    //if in the intermission
    if bot_intermission(g, bs) {
        bot_clear_activate_goal_stack(g, imp, bs);
        ai_enter_intermission(g, imp, bs, "activate entity: intermission");
        return false;
    }
    //respawn if dead
    if bot_is_dead(bs) {
        bot_clear_activate_goal_stack(g, imp, bs);
        ai_enter_respawn(g, imp, bs, "activate entity: bot dead");
        return false;
    }
    setup_travel_flags(g, imp, bs, false);
    // map specific code
    bot_map_scripts(g, imp, bs);
    // no enemy
    bs.enemy = -1;
    // if the bot has no activate goal
    let Some(top) = bs.activatestack else {
        bot_clear_activate_goal_stack(g, imp, bs);
        ai_enter_seek_nbg(g, imp, bs, "activate entity: no goal");
        return false;
    };
    let goal = bs.activategoalheap[top].goal;
    // initialize target being visible to false
    let mut targetvisible = false;
    // if the bot has to shoot at a target to activate something
    if bs.activategoalheap[top].shoot {
        let target = bs.activategoalheap[top].target;
        let bsptrace = imp.trace(bs.eye, Vec3::ZERO, Vec3::ZERO, target, bs.entitynum, MASK_SHOT);
        // if the shootable entity is visible from the current position
        if bsptrace.fraction >= 1.0 || bsptrace.entity_num == goal.entitynum {
            targetvisible = true;
            // if holding the right weapon
            if bs.cur_ps.weapon == bs.activategoalheap[top].weapon {
                let ideal_viewangles = vec_to_angles(target - bs.eye);
                // if the bot is pretty close with its aim
                if in_field_of_vision(bs.viewangles, 20.0, ideal_viewangles) {
                    imp.ea_attack(bs.client);
                }
            }
        }
    }
    let mut moveresult;
    // if the shoot target is visible
    if targetvisible {
        // get the entity info of the entity the bot is shooting at
        let entinfo = bot_entity_info(imp, goal.entitynum);
        // if the entity the bot shoots at moved
        if bs.activategoalheap[top].origin != entinfo.origin {
            bs.activategoalheap[top].time = 0.0;
        }
        // if the activate goal has been activated or the bot takes too long
        if bs.activategoalheap[top].time < float_time(g) {
            bot_pop_from_activate_goal_stack(g, imp, bs);
            // if there are more activate goals on the stack
            if let Some(next) = bs.activatestack {
                bs.activategoalheap[next].time = float_time(g) + 10.0;
                return false;
            }
            ai_enter_seek_nbg(g, imp, bs, "activate entity: time out");
            return false;
        }
        moveresult = BotMoveResult::default();
    } else {
        // if the bot does not have a shoot goal
        if !bs.activategoalheap[top].shoot {
            //if the bot touches the current goal
            if imp.bot_touching_goal(bs.origin, &goal) {
                bs.activategoalheap[top].time = 0.0;
            }
        }
        // if the activate goal has been activated or the bot takes too long
        if bs.activategoalheap[top].time < float_time(g) {
            bot_pop_from_activate_goal_stack(g, imp, bs);
            // if there are more activate goals on the stack
            if let Some(next) = bs.activatestack {
                bs.activategoalheap[next].time = float_time(g) + 10.0;
                return false;
            }
            ai_enter_seek_nbg(g, imp, bs, "activate entity: activated");
            return false;
        }
        //predict obstacles
        if bot_ai_predict_obstacles(g, imp, bs, &goal) {
            return false;
        }
        //initialize the movement state
        bot_setup_for_movement(imp, bs);
        //move towards the goal
        moveresult = imp.bot_move_to_goal(bs.ms, Some(&goal), bs.tfl);
        //if the movement failed
        if moveresult.failure != 0 {
            //reset the avoid reach, otherwise bot is stuck in current area
            imp.bot_reset_avoid_reach(bs.ms);
            if let Some(top) = bs.activatestack {
                bs.activategoalheap[top].time = 0.0;
            }
        }
        //check if the bot is blocked
        bot_ai_blocked(g, imp, bs, &mut moveresult, true);
    }
    bot_clear_path(g, imp, bs, &mut moveresult);
    // if the bot has to shoot to activate
    if let Some(top) = bs.activatestack
        && bs.activategoalheap[top].shoot
    {
        // if the view angles aren't yet used for the movement
        if moveresult.flags & MOVERESULT_MOVEMENTVIEW == 0 {
            moveresult.ideal_viewangles = vec_to_angles(bs.activategoalheap[top].target - bs.eye);
            moveresult.flags |= MOVERESULT_MOVEMENTVIEW;
        }
        // if there's no weapon yet used for the movement
        if moveresult.flags & MOVERESULT_MOVEMENTWEAPON == 0 {
            moveresult.flags |= MOVERESULT_MOVEMENTWEAPON;
            let mut weapon = bot_select_activate_weapon(bs);
            if weapon == -1 {
                //FIXME: find a decent weapon first
                weapon = 0;
            }
            bs.activategoalheap[top].weapon = weapon;
            moveresult.weapon = weapon;
        }
    }
    // if the ideal view angles are set for movement
    if moveresult.flags & (MOVERESULT_MOVEMENTVIEWSET | MOVERESULT_MOVEMENTVIEW | MOVERESULT_SWIMVIEW) != 0 {
        bs.ideal_viewangles = moveresult.ideal_viewangles;
    }
    // if waiting for something
    else if moveresult.flags & MOVERESULT_WAITING != 0 {
        if g.random() < bs.thinktime * 0.8 {
            look_at_roam_goal(g, imp, bs);
        }
    } else if bs.flags & BFL_IDEALVIEWSET == 0 {
        if let Some(target) = imp.bot_movement_view_target(bs.ms, Some(&goal), bs.tfl, 300.0) {
            bs.ideal_viewangles = vec_to_angles(target - bs.origin);
        } else {
            bs.ideal_viewangles = vec_to_angles(moveresult.movedir);
        }
        bs.ideal_viewangles[2] *= 0.5;
    }
    // if the weapon is used for the bot movement
    if moveresult.flags & MOVERESULT_MOVEMENTWEAPON != 0 {
        bs.weaponnum = moveresult.weapon;
    }
    // if there is an enemy
    if bot_find_enemy(g, imp, bs, -1) {
        if bot_wants_to_retreat(g, imp, bs) {
            //keep the current long term goal and retreat
            ai_enter_battle_nbg(g, imp, bs, "activate entity: found enemy");
        } else {
            imp.bot_reset_last_avoid_reach(bs.ms);
            //empty the goal stack
            imp.bot_empty_goal_stack(bs.gs);
            //go fight
            ai_enter_battle_fight(g, imp, bs, "activate entity: found enemy");
        }
        bot_clear_activate_goal_stack(g, imp, bs);
    }
    true
}

/// The `buf` of `AIEnter_Seek_NBG` / `AIEnter_Seek_LTG`: the name of the
/// goal on top of the stack, or "no goal".
fn top_goal_name(imp: &mut dyn GameImport, bs: &BotState) -> String {
    match imp.bot_get_top_goal(bs.gs) {
        Some(goal) => imp.bot_goal_name(goal.number, 144).unwrap_or_default(),
        None => "no goal".to_string(),
    }
}

/// `AIEnter_Seek_NBG`.
pub fn ai_enter_seek_nbg(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    let buf = top_goal_name(imp, bs);
    bot_record_node_switch(g, imp, bs, "seek NBG", &buf, s);
    bs.ainode = Some(AiNode::SeekNbg);
}

/// `AINode_Seek_NBG`: go for a nearby item.
pub fn ai_node_seek_nbg(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if bot_is_observer(imp, bs) {
        ai_enter_observer(g, imp, bs, "seek nbg: observer");
        return false;
    }
    //if in the intermission
    if bot_intermission(g, bs) {
        ai_enter_intermission(g, imp, bs, "seek nbg: intermision");
        return false;
    }
    //respawn if dead
    if bot_is_dead(bs) {
        ai_enter_respawn(g, imp, bs, "seek nbg: bot dead");
        return false;
    }
    setup_travel_flags(g, imp, bs, true);
    //map specific code
    bot_map_scripts(g, imp, bs);
    //no enemy
    bs.enemy = -1;
    //if the bot has no goal
    let mut goal = BotGoal::default();
    match imp.bot_get_top_goal(bs.gs) {
        None => bs.nbg_time = 0.0,
        Some(top) => {
            goal = top;
            //if the bot touches the current goal
            if bot_reached_goal(g, imp, bs, &goal) {
                bot_choose_weapon(g, imp, bs);
                bs.nbg_time = 0.0;
            }
        }
    }
    if bs.nbg_time < float_time(g) {
        //pop the current goal from the stack
        imp.bot_pop_goal(bs.gs);
        //check for new nearby items right away
        //NOTE: we canNOT reset the check_time to zero because it would create an endless loop of node switches
        bs.check_time = float_time(g) + 0.05;
        //go back to seek ltg
        ai_enter_seek_ltg(g, imp, bs, "seek nbg: time out");
        return false;
    }
    //predict obstacles
    if bot_ai_predict_obstacles(g, imp, bs, &goal) {
        return false;
    }
    //initialize the movement state
    bot_setup_for_movement(imp, bs);
    //move towards the goal
    let mut moveresult = imp.bot_move_to_goal(bs.ms, Some(&goal), bs.tfl);
    //if the movement failed
    if moveresult.failure != 0 {
        //reset the avoid reach, otherwise bot is stuck in current area
        imp.bot_reset_avoid_reach(bs.ms);
        bs.nbg_time = 0.0;
    }
    //check if the bot is blocked
    bot_ai_blocked(g, imp, bs, &mut moveresult, true);
    bot_clear_path(g, imp, bs, &mut moveresult);
    //if the viewangles are used for the movement
    if moveresult.flags & (MOVERESULT_MOVEMENTVIEWSET | MOVERESULT_MOVEMENTVIEW | MOVERESULT_SWIMVIEW) != 0
        || moveresult.flags & MOVERESULT_WAITING != 0
    {
        seek_view(g, imp, bs, &moveresult, &goal);
    } else if bs.flags & BFL_IDEALVIEWSET == 0 {
        // look along the route to the second goal (the LTG) if there is one
        let viewgoal = imp.bot_get_second_goal(bs.gs).or_else(|| imp.bot_get_top_goal(bs.gs)).unwrap_or(goal);
        seek_view(g, imp, bs, &moveresult, &viewgoal);
    }
    //if the weapon is used for the bot movement
    if moveresult.flags & MOVERESULT_MOVEMENTWEAPON != 0 {
        bs.weaponnum = moveresult.weapon;
    }
    //if there is an enemy
    if bot_find_enemy(g, imp, bs, -1) {
        if bot_wants_to_retreat(g, imp, bs) {
            //keep the current long term goal and retreat
            ai_enter_battle_nbg(g, imp, bs, "seek nbg: found enemy");
        } else {
            imp.bot_reset_last_avoid_reach(bs.ms);
            //empty the goal stack
            imp.bot_empty_goal_stack(bs.gs);
            //go fight
            ai_enter_battle_fight(g, imp, bs, "seek nbg: found enemy");
        }
    }
    true
}

/// `AIEnter_Seek_LTG`.
pub fn ai_enter_seek_ltg(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    let buf = top_goal_name(imp, bs);
    bot_record_node_switch(g, imp, bs, "seek LTG", &buf, s);
    bs.ainode = Some(AiNode::SeekLtg);
}

/// `AINode_Seek_LTG`: go for the long term goal.
pub fn ai_node_seek_ltg(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if bot_is_observer(imp, bs) {
        ai_enter_observer(g, imp, bs, "seek ltg: observer");
        return false;
    }
    //if in the intermission
    if bot_intermission(g, bs) {
        ai_enter_intermission(g, imp, bs, "seek ltg: intermission");
        return false;
    }
    //respawn if dead
    if bot_is_dead(bs) {
        ai_enter_respawn(g, imp, bs, "seek ltg: bot dead");
        return false;
    }
    if bot_chat_random(g, imp, bs) {
        bs.stand_time = float_time(g) + bot_chat_time(g, imp, bs);
        ai_enter_stand(g, imp, bs, "seek ltg: random chat");
        return false;
    }
    setup_travel_flags(g, imp, bs, true);
    //map specific code
    bot_map_scripts(g, imp, bs);
    //no enemy
    bs.enemy = -1;
    if bs.killedenemy_time > float_time(g) - 2.0 && g.random() < bs.thinktime {
        imp.ea_gesture(bs.client);
    }
    //if there is an enemy
    if bot_find_enemy(g, imp, bs, -1) {
        if bot_wants_to_retreat(g, imp, bs) {
            //keep the current long term goal and retreat
            ai_enter_battle_retreat(g, imp, bs, "seek ltg: found enemy");
        } else {
            imp.bot_reset_last_avoid_reach(bs.ms);
            //empty the goal stack
            imp.bot_empty_goal_stack(bs.gs);
            //go fight
            ai_enter_battle_fight(g, imp, bs, "seek ltg: found enemy");
        }
        return false;
    }
    let _ = bot_team_goals(g, imp, bs, false);
    //get the current long term goal
    let mut goal = BotGoal::default();
    let tfl = bs.tfl;
    if !bot_long_term_goal(g, imp, bs, tfl, false, &mut goal) {
        return true;
    }
    //check for nearby goals periodicly
    if bs.check_time < float_time(g) {
        bs.check_time = float_time(g) + 0.5;
        //check if the bot wants to camp
        bot_wants_to_camp(g, imp, bs);
        let mut range = if bs.ltgtype == LTG_DEFENDKEYAREA { 400 } else { 150 };
        if g.ai_dmq3.gametype == GT_CTF {
            //if carrying a flag the bot shouldn't be distracted too much
            if bot_ctf_carrying_flag(g, bs) != 0 {
                range = 50;
            }
        }
        let tfl = bs.tfl;
        if bot_nearby_goal(g, imp, bs, tfl, &goal, range as f32) {
            imp.bot_reset_last_avoid_reach(bs.ms);
            //time the bot gets to pick up the nearby goal item
            bs.nbg_time = float_time(g) + 4.0 + range as f32 * 0.01;
            ai_enter_seek_nbg(g, imp, bs, "ltg seek: nbg");
            return false;
        }
    }
    //predict obstacles
    if bot_ai_predict_obstacles(g, imp, bs, &goal) {
        return false;
    }
    //initialize the movement state
    bot_setup_for_movement(imp, bs);
    //move towards the goal
    let mut moveresult = imp.bot_move_to_goal(bs.ms, Some(&goal), bs.tfl);
    //if the movement failed
    if moveresult.failure != 0 {
        //reset the avoid reach, otherwise bot is stuck in current area
        imp.bot_reset_avoid_reach(bs.ms);
        bs.ltg_time = 0.0;
    }
    bot_ai_blocked(g, imp, bs, &mut moveresult, true);
    bot_clear_path(g, imp, bs, &mut moveresult);
    //if the viewangles are used for the movement
    if moveresult.flags & (MOVERESULT_MOVEMENTVIEWSET | MOVERESULT_MOVEMENTVIEW | MOVERESULT_SWIMVIEW) != 0 {
        bs.ideal_viewangles = moveresult.ideal_viewangles;
    }
    //if waiting for something
    else if moveresult.flags & MOVERESULT_WAITING != 0 {
        if g.random() < bs.thinktime * 0.8 {
            look_at_roam_goal(g, imp, bs);
        }
    } else if bs.flags & BFL_IDEALVIEWSET == 0 {
        if let Some(target) = imp.bot_movement_view_target(bs.ms, Some(&goal), bs.tfl, 300.0) {
            bs.ideal_viewangles = vec_to_angles(target - bs.origin);
        }
        //FIXME: look at cluster portals?
        else if moveresult.movedir.length_squared() != 0.0 {
            bs.ideal_viewangles = vec_to_angles(moveresult.movedir);
        } else if g.random() < bs.thinktime * 0.8 {
            look_at_roam_goal(g, imp, bs);
        }
        bs.ideal_viewangles[2] *= 0.5;
    }
    //if the weapon is used for the bot movement
    if moveresult.flags & MOVERESULT_MOVEMENTWEAPON != 0 {
        bs.weaponnum = moveresult.weapon;
    }
    true
}

/// `AIEnter_Battle_Fight`.
///
/// ioq3 fix: clears `BFL_FIGHTSUICIDAL` (a suicidal fight ends when the
/// bot enters a normal fight).
pub fn ai_enter_battle_fight(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "battle fight", "", s);
    imp.bot_reset_last_avoid_reach(bs.ms);
    bs.ainode = Some(AiNode::BattleFight);
    bs.flags &= !BFL_FIGHTSUICIDAL;
}

/// `AIEnter_Battle_SuicidalFight`.
pub fn ai_enter_battle_suicidal_fight(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "battle fight", "", s);
    imp.bot_reset_last_avoid_reach(bs.ms);
    bs.ainode = Some(AiNode::BattleFight);
    bs.flags |= BFL_FIGHTSUICIDAL;
}

/// Records the enemy's position when it is in a reachable area
/// (`lastenemyorigin` / `lastenemyareanum`). Non-client enemies would be
/// obelisks (MISSIONPACK only).
fn update_last_enemy_area(imp: &mut dyn GameImport, bs: &mut BotState, target: Vec3) {
    //update the reachability area and origin if possible
    let areanum = bot_point_area_num(imp, target);
    if areanum != 0 && imp.aas_area_reachability(areanum) != 0 {
        bs.lastenemyorigin = target;
        bs.lastenemyareanum = areanum;
    }
}

/// `AINode_Battle_Fight`.
pub fn ai_node_battle_fight(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if bot_is_observer(imp, bs) {
        ai_enter_observer(g, imp, bs, "battle fight: observer");
        return false;
    }
    //if in the intermission
    if bot_intermission(g, bs) {
        ai_enter_intermission(g, imp, bs, "battle fight: intermission");
        return false;
    }
    //respawn if dead
    if bot_is_dead(bs) {
        ai_enter_respawn(g, imp, bs, "battle fight: bot dead");
        return false;
    }
    //if there is another better enemy
    let cur = bs.enemy;
    bot_find_enemy(g, imp, bs, cur);
    //if no enemy
    if bs.enemy < 0 {
        ai_enter_seek_ltg(g, imp, bs, "battle fight: no enemy");
        return false;
    }
    let entinfo = bot_entity_info(imp, bs.enemy);
    //if the enemy is dead
    if bs.enemydeath_time != 0.0 {
        if bs.enemydeath_time < float_time(g) - 1.0 {
            bs.enemydeath_time = 0.0;
            if bs.enemysuicide {
                bot_chat_enemy_suicide(g, imp, bs);
            }
            if bs.lastkilledplayer == bs.enemy && bot_chat_kill(g, imp, bs) {
                bs.stand_time = float_time(g) + bot_chat_time(g, imp, bs);
                ai_enter_stand(g, imp, bs, "battle fight: enemy dead");
            } else {
                bs.ltg_time = 0.0;
                ai_enter_seek_ltg(g, imp, bs, "battle fight: enemy dead");
            }
            return false;
        }
    } else if entity_is_dead(g, imp, &entinfo) {
        bs.enemydeath_time = float_time(g);
    }
    //if the enemy is invisible and not shooting the bot looses track easily
    if entity_is_invisible(&entinfo) && !entity_is_shooting(&entinfo) && g.random() < 0.2 {
        ai_enter_seek_ltg(g, imp, bs, "battle fight: invisible");
        return false;
    }
    let target = entinfo.origin;
    update_last_enemy_area(imp, bs, target);
    //update the attack inventory values
    let enemy = bs.enemy;
    bot_update_battle_inventory(imp, bs, enemy);
    //if the bot's health decreased
    if bs.lastframe_health > bs.inventory[INVENTORY_HEALTH] && bot_chat_hit_no_death(g, imp, bs) {
        bs.stand_time = float_time(g) + bot_chat_time(g, imp, bs);
        ai_enter_stand(g, imp, bs, "battle fight: chat health decreased");
        return false;
    }
    //if the bot hit someone
    if bs.cur_ps.persistant[PERS_HITS] > bs.lasthitcount && bot_chat_hit_no_kill(g, imp, bs) {
        bs.stand_time = float_time(g) + bot_chat_time(g, imp, bs);
        ai_enter_stand(g, imp, bs, "battle fight: chat hit someone");
        return false;
    }
    //if the enemy is not visible
    if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.enemy) == 0.0 {
        if bot_wants_to_chase(g, imp, bs) {
            ai_enter_battle_chase(g, imp, bs, "battle fight: enemy out of sight");
        } else {
            ai_enter_seek_ltg(g, imp, bs, "battle fight: enemy out of sight");
        }
        return false;
    }
    //use holdable items
    bot_battle_use_items(g, imp, bs);
    setup_travel_flags(g, imp, bs, true);
    //choose the best weapon to fight with
    bot_choose_weapon(g, imp, bs);
    //do attack movements
    let tfl = bs.tfl;
    let mut moveresult = bot_attack_move(g, imp, bs, tfl);
    //if the movement failed
    if moveresult.failure != 0 {
        //reset the avoid reach, otherwise bot is stuck in current area
        imp.bot_reset_avoid_reach(bs.ms);
        bs.ltg_time = 0.0;
    }
    bot_ai_blocked(g, imp, bs, &mut moveresult, false);
    //aim at the enemy
    bot_aim_at_enemy(g, imp, bs);
    //attack the enemy if possible
    bot_check_attack(g, imp, bs);
    //if the bot wants to retreat
    if bs.flags & BFL_FIGHTSUICIDAL == 0 && bot_wants_to_retreat(g, imp, bs) {
        ai_enter_battle_retreat(g, imp, bs, "battle fight: wants to retreat");
        return true;
    }
    true
}

/// `AIEnter_Battle_Chase`.
pub fn ai_enter_battle_chase(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "battle chase", "", s);
    bs.chase_time = float_time(g);
    bs.ainode = Some(AiNode::BattleChase);
}

/// `AINode_Battle_Chase`: go to where the enemy was last seen.
pub fn ai_node_battle_chase(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if bot_is_observer(imp, bs) {
        ai_enter_observer(g, imp, bs, "battle chase: observer");
        return false;
    }
    //if in the intermission
    if bot_intermission(g, bs) {
        ai_enter_intermission(g, imp, bs, "battle chase: intermission");
        return false;
    }
    //respawn if dead
    if bot_is_dead(bs) {
        ai_enter_respawn(g, imp, bs, "battle chase: bot dead");
        return false;
    }
    //if no enemy
    if bs.enemy < 0 {
        ai_enter_seek_ltg(g, imp, bs, "battle chase: no enemy");
        return false;
    }
    //if the enemy is visible
    if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.enemy) != 0.0 {
        ai_enter_battle_fight(g, imp, bs, "battle chase");
        return false;
    }
    //if there is another enemy
    if bot_find_enemy(g, imp, bs, -1) {
        ai_enter_battle_fight(g, imp, bs, "battle chase: better enemy");
        return false;
    }
    //there is no last enemy area
    if bs.lastenemyareanum == 0 {
        ai_enter_seek_ltg(g, imp, bs, "battle chase: no enemy area");
        return false;
    }
    setup_travel_flags(g, imp, bs, true);
    //map specific code
    bot_map_scripts(g, imp, bs);
    //create the chase goal
    let goal = BotGoal {
        entitynum: bs.enemy,
        areanum: bs.lastenemyareanum,
        origin: bs.lastenemyorigin,
        mins: Vec3([-8.0; 3]),
        maxs: Vec3([8.0; 3]),
        ..Default::default()
    };
    //if the last seen enemy spot is reached the enemy could not be found
    if imp.bot_touching_goal(bs.origin, &goal) {
        bs.chase_time = 0.0;
    }
    //if there's no chase time left
    if bs.chase_time == 0.0 || bs.chase_time < float_time(g) - 10.0 {
        ai_enter_seek_ltg(g, imp, bs, "battle chase: time out");
        return false;
    }
    //check for nearby goals periodicly
    if bs.check_time < float_time(g) {
        bs.check_time = float_time(g) + 1.0;
        let range = 150.0;
        let tfl = bs.tfl;
        if bot_nearby_goal(g, imp, bs, tfl, &goal, range) {
            //the bot gets 5 seconds to pick up the nearby goal item
            bs.nbg_time = float_time(g) + 0.1 * range + 1.0;
            imp.bot_reset_last_avoid_reach(bs.ms);
            ai_enter_battle_nbg(g, imp, bs, "battle chase: nbg");
            return false;
        }
    }
    let enemy = bs.enemy;
    bot_update_battle_inventory(imp, bs, enemy);
    //initialize the movement state
    bot_setup_for_movement(imp, bs);
    //move towards the goal
    let mut moveresult = imp.bot_move_to_goal(bs.ms, Some(&goal), bs.tfl);
    //if the movement failed
    if moveresult.failure != 0 {
        //reset the avoid reach, otherwise bot is stuck in current area
        imp.bot_reset_avoid_reach(bs.ms);
        bs.ltg_time = 0.0;
    }
    bot_ai_blocked(g, imp, bs, &mut moveresult, false);
    if moveresult.flags & (MOVERESULT_MOVEMENTVIEWSET | MOVERESULT_MOVEMENTVIEW | MOVERESULT_SWIMVIEW) != 0 {
        bs.ideal_viewangles = moveresult.ideal_viewangles;
    } else if bs.flags & BFL_IDEALVIEWSET == 0 {
        if bs.chase_time > float_time(g) - 2.0 {
            bot_aim_at_enemy(g, imp, bs);
        } else if let Some(target) = imp.bot_movement_view_target(bs.ms, Some(&goal), bs.tfl, 300.0) {
            bs.ideal_viewangles = vec_to_angles(target - bs.origin);
        } else {
            bs.ideal_viewangles = vec_to_angles(moveresult.movedir);
        }
        bs.ideal_viewangles[2] *= 0.5;
    }
    //if the weapon is used for the bot movement
    if moveresult.flags & MOVERESULT_MOVEMENTWEAPON != 0 {
        bs.weaponnum = moveresult.weapon;
    }
    //if the bot is in the area the enemy was last seen in
    if bs.areanum == bs.lastenemyareanum {
        bs.chase_time = 0.0;
    }
    //if the bot wants to retreat (the bot could have been damage during the chase)
    if bot_wants_to_retreat(g, imp, bs) {
        ai_enter_battle_retreat(g, imp, bs, "battle chase: wants to retreat");
        return true;
    }
    true
}

/// `AIEnter_Battle_Retreat`.
pub fn ai_enter_battle_retreat(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "battle retreat", "", s);
    bs.ainode = Some(AiNode::BattleRetreat);
}

/// The view handling of the retreat and battle NBG nodes: aim at the
/// enemy if skilled enough, else look along the route.
fn battle_view(imp: &mut dyn GameImport, g: &mut Game, bs: &mut BotState, moveresult: &BotMoveResult, goal: &BotGoal) {
    //if the view is fixed for the movement
    if moveresult.flags & (MOVERESULT_MOVEMENTVIEW | MOVERESULT_SWIMVIEW) != 0 {
        bs.ideal_viewangles = moveresult.ideal_viewangles;
    } else if moveresult.flags & MOVERESULT_MOVEMENTVIEWSET == 0 && bs.flags & BFL_IDEALVIEWSET == 0 {
        let attack_skill = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_ATTACK_SKILL, 0.0, 1.0);
        //if the bot is skilled enough
        if attack_skill > 0.3 {
            bot_aim_at_enemy(g, imp, bs);
        } else {
            if let Some(target) = imp.bot_movement_view_target(bs.ms, Some(goal), bs.tfl, 300.0) {
                bs.ideal_viewangles = vec_to_angles(target - bs.origin);
            } else {
                bs.ideal_viewangles = vec_to_angles(moveresult.movedir);
            }
            bs.ideal_viewangles[2] *= 0.5;
        }
    }
}

/// `AINode_Battle_Retreat`.
pub fn ai_node_battle_retreat(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if bot_is_observer(imp, bs) {
        ai_enter_observer(g, imp, bs, "battle retreat: observer");
        return false;
    }
    //if in the intermission
    if bot_intermission(g, bs) {
        ai_enter_intermission(g, imp, bs, "battle retreat: intermission");
        return false;
    }
    //respawn if dead
    if bot_is_dead(bs) {
        ai_enter_respawn(g, imp, bs, "battle retreat: bot dead");
        return false;
    }
    //if no enemy
    if bs.enemy < 0 {
        ai_enter_seek_ltg(g, imp, bs, "battle retreat: no enemy");
        return false;
    }
    let entinfo = bot_entity_info(imp, bs.enemy);
    if entity_is_dead(g, imp, &entinfo) {
        ai_enter_seek_ltg(g, imp, bs, "battle retreat: enemy dead");
        return false;
    }
    //if there is another better enemy
    let cur = bs.enemy;
    bot_find_enemy(g, imp, bs, cur);
    setup_travel_flags(g, imp, bs, false);
    //map specific code
    bot_map_scripts(g, imp, bs);
    //update the attack inventory values
    let enemy = bs.enemy;
    bot_update_battle_inventory(imp, bs, enemy);
    //if the bot doesn't want to retreat anymore... probably picked up some nice items
    if bot_wants_to_chase(g, imp, bs) {
        //empty the goal stack, when chasing, only the enemy is the goal
        imp.bot_empty_goal_stack(bs.gs);
        //go chase the enemy
        ai_enter_battle_chase(g, imp, bs, "battle retreat: wants to chase");
        return false;
    }
    //update the last time the enemy was visible
    if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.enemy) != 0.0 {
        bs.enemyvisible_time = float_time(g);
        update_last_enemy_area(imp, bs, entinfo.origin);
    }
    //if the enemy is NOT visible for 4 seconds
    if bs.enemyvisible_time < float_time(g) - 4.0 {
        ai_enter_seek_ltg(g, imp, bs, "battle retreat: lost enemy");
        return false;
    }
    //else if the enemy is NOT visible
    else if bs.enemyvisible_time < float_time(g) {
        //if there is another enemy
        if bot_find_enemy(g, imp, bs, -1) {
            ai_enter_battle_fight(g, imp, bs, "battle retreat: another enemy");
            return false;
        }
    }
    let _ = bot_team_goals(g, imp, bs, true);
    //use holdable items
    bot_battle_use_items(g, imp, bs);
    //get the current long term goal while retreating
    let mut goal = BotGoal::default();
    let tfl = bs.tfl;
    if !bot_long_term_goal(g, imp, bs, tfl, true, &mut goal) {
        ai_enter_battle_suicidal_fight(g, imp, bs, "battle retreat: no way out");
        return false;
    }
    //check for nearby goals periodicly
    if bs.check_time < float_time(g) {
        bs.check_time = float_time(g) + 1.0;
        let mut range = 150.0;
        if g.ai_dmq3.gametype == GT_CTF {
            //if carrying a flag the bot shouldn't be distracted too much
            if bot_ctf_carrying_flag(g, bs) != 0 {
                range = 50.0;
            }
        }
        let tfl = bs.tfl;
        if bot_nearby_goal(g, imp, bs, tfl, &goal, range) {
            imp.bot_reset_last_avoid_reach(bs.ms);
            //time the bot gets to pick up the nearby goal item
            bs.nbg_time = float_time(g) + range / 100.0 + 1.0;
            ai_enter_battle_nbg(g, imp, bs, "battle retreat: nbg");
            return false;
        }
    }
    //initialize the movement state
    bot_setup_for_movement(imp, bs);
    //move towards the goal
    let mut moveresult = imp.bot_move_to_goal(bs.ms, Some(&goal), bs.tfl);
    //if the movement failed
    if moveresult.failure != 0 {
        //reset the avoid reach, otherwise bot is stuck in current area
        imp.bot_reset_avoid_reach(bs.ms);
        bs.ltg_time = 0.0;
    }
    bot_ai_blocked(g, imp, bs, &mut moveresult, false);
    //choose the best weapon to fight with
    bot_choose_weapon(g, imp, bs);
    battle_view(imp, g, bs, &moveresult, &goal);
    //if the weapon is used for the bot movement
    if moveresult.flags & MOVERESULT_MOVEMENTWEAPON != 0 {
        bs.weaponnum = moveresult.weapon;
    }
    //attack the enemy if possible
    bot_check_attack(g, imp, bs);
    true
}

/// `AIEnter_Battle_NBG`.
pub fn ai_enter_battle_nbg(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, s: &str) {
    bot_record_node_switch(g, imp, bs, "battle NBG", "", s);
    bs.ainode = Some(AiNode::BattleNbg);
}

/// `AINode_Battle_NBG`: grab a nearby item while fighting.
pub fn ai_node_battle_nbg(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if bot_is_observer(imp, bs) {
        ai_enter_observer(g, imp, bs, "battle nbg: observer");
        return false;
    }
    //if in the intermission
    if bot_intermission(g, bs) {
        ai_enter_intermission(g, imp, bs, "battle nbg: intermission");
        return false;
    }
    //respawn if dead
    if bot_is_dead(bs) {
        ai_enter_respawn(g, imp, bs, "battle nbg: bot dead");
        return false;
    }
    //if no enemy
    if bs.enemy < 0 {
        ai_enter_seek_nbg(g, imp, bs, "battle nbg: no enemy");
        return false;
    }
    let entinfo = bot_entity_info(imp, bs.enemy);
    if entity_is_dead(g, imp, &entinfo) {
        ai_enter_seek_nbg(g, imp, bs, "battle nbg: enemy dead");
        return false;
    }
    setup_travel_flags(g, imp, bs, true);
    //map specific code
    bot_map_scripts(g, imp, bs);
    //update the last time the enemy was visible
    if bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, bs.enemy) != 0.0 {
        bs.enemyvisible_time = float_time(g);
        update_last_enemy_area(imp, bs, entinfo.origin);
    }
    //if the bot has no goal or touches the current goal
    let mut goal = BotGoal::default();
    match imp.bot_get_top_goal(bs.gs) {
        None => bs.nbg_time = 0.0,
        Some(top) => {
            goal = top;
            if bot_reached_goal(g, imp, bs, &goal) {
                bs.nbg_time = 0.0;
            }
        }
    }
    if bs.nbg_time < float_time(g) {
        //pop the current goal from the stack
        imp.bot_pop_goal(bs.gs);
        //if the bot still has a goal
        if imp.bot_get_top_goal(bs.gs).is_some() {
            ai_enter_battle_retreat(g, imp, bs, "battle nbg: time out");
        } else {
            ai_enter_battle_fight(g, imp, bs, "battle nbg: time out");
        }
        return false;
    }
    //initialize the movement state
    bot_setup_for_movement(imp, bs);
    //move towards the goal
    let mut moveresult = imp.bot_move_to_goal(bs.ms, Some(&goal), bs.tfl);
    //if the movement failed
    if moveresult.failure != 0 {
        //reset the avoid reach, otherwise bot is stuck in current area
        imp.bot_reset_avoid_reach(bs.ms);
        bs.nbg_time = 0.0;
    }
    bot_ai_blocked(g, imp, bs, &mut moveresult, false);
    //update the attack inventory values
    let enemy = bs.enemy;
    bot_update_battle_inventory(imp, bs, enemy);
    //choose the best weapon to fight with
    bot_choose_weapon(g, imp, bs);
    battle_view(imp, g, bs, &moveresult, &goal);
    //if the weapon is used for the bot movement
    if moveresult.flags & MOVERESULT_MOVEMENTWEAPON != 0 {
        bs.weaponnum = moveresult.weapon;
    }
    //attack the enemy if possible
    bot_check_attack(g, imp, bs);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activate_weapon_order() {
        let mut bs = BotState::default();
        assert_eq!(bot_select_activate_weapon(&bs), -1);
        bs.inventory[INVENTORY_RAILGUN] = 1;
        bs.inventory[INVENTORY_SLUGS] = 5;
        assert_eq!(bot_select_activate_weapon(&bs), WEAPONINDEX_RAILGUN);
        bs.inventory[INVENTORY_MACHINEGUN] = 1;
        bs.inventory[INVENTORY_BULLETS] = 50;
        assert_eq!(bot_select_activate_weapon(&bs), WEAPONINDEX_MACHINEGUN);
    }
}
