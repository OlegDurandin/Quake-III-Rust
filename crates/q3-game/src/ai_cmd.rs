//! Bot team commands from chat (port of `code/game/ai_cmd.c`, with
//! `ai_cmd.h`; retail baseq3, no MISSIONPACK).
//!
//! `BotMatchMessage` matches a chat line against the botlib match templates
//! (`match.h` contexts) and runs the `BotMatch_*` handler for its type.
//! The `#ifdef DEBUG` `BotPrintTeamGoal` is kept (as a function, called
//! from nowhere, like a non-DEBUG C build).

use crate::GameImport;
use crate::ai_dmq3::{
    bot_create_way_point, bot_find_way_point, bot_free_waypoints, bot_get_alternate_route_goal,
    bot_opposite_team, bot_point_area_num, bot_remember_last_ordered_task, bot_same_team, bot_set_team_status,
    bot_team, client_from_name, client_name, client_on_same_team_from_name, easy_client_name, stristr,
    team_play_is_on,
};
use crate::ai_local::*;
use crate::ai_main::{bot_ai_bot_initial_chat, bot_entity_info, bot_print, float_time};
use crate::ai_team::{bot_get_team_mate_task_preference, bot_set_team_mate_task_preference, bot_voice_chat,
    bot_voice_chat_only};
use crate::game::Game;
use crate::local::MAX_NETNAME;
use q3_bg::*;
use q3_botlib::aas::TFL_DEFAULT;
use q3_botlib::ai::chat::{BotMatch, CHAT_TEAM, CHAT_TELL, MAX_MESSAGE_SIZE};
use q3_botlib::ai::goal::{BotGoal, GFL_DROPPED};
use q3_botlib::ai::ea::ACTION_AFFIRMATIVE;
use q3_shared::math::Vec3;
use q3_shared::strings::{atof, eq_nocase};
use q3_shared::surfaceflags::{CONTENTS_PLAYERCLIP, CONTENTS_SOLID};
use q3_shared::{MAX_CLIENTS, latin1};

/// ai_cmd.c statics.
#[derive(Debug)]
pub struct State {
    /// `notleader[MAX_CLIENTS]`: players who said they won't lead.
    pub notleader: [bool; MAX_CLIENTS],
}

impl Default for State {
    fn default() -> Self {
        State { notleader: [false; MAX_CLIENTS] }
    }
}

/// `trap_BotMatchVariable(match, var, buf, MAX_MESSAGE_SIZE)`.
fn match_var(imp: &mut dyn GameImport, m: &BotMatch, var: i32) -> String {
    imp.bot_match_variable(m, var, MAX_MESSAGE_SIZE)
}

/// `BotPrintTeamGoal` (`#ifdef DEBUG` in C).
#[allow(dead_code)] // DEBUG only in C
pub fn bot_print_team_goal(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let netname = client_name(imp, bs.client, MAX_NETNAME);
    let mut t = bs.teamgoal_time - float_time(g);
    let what = match bs.ltgtype {
        LTG_TEAMHELP => "help a team mate",
        LTG_TEAMACCOMPANY => "accompany a team mate",
        LTG_GETFLAG => "get the flag",
        LTG_RUSHBASE => "rush to the base",
        LTG_RETURNFLAG => "try to return the flag",
        LTG_DEFENDKEYAREA => "defend a key area",
        LTG_GETITEM => "get an item",
        LTG_KILL => "kill someone",
        LTG_CAMP | LTG_CAMPORDER => "camp",
        LTG_PATROL => "patrol",
        _ => {
            if bs.ctfroam_time > float_time(g) {
                t = bs.ctfroam_time - float_time(g);
                bot_print(imp, PRT_MESSAGE, &format!("{netname}: I'm gonna roam for {t:.0} secs\n"));
            } else {
                bot_print(imp, PRT_MESSAGE, &format!("{netname}: I've got a regular goal\n"));
            }
            return;
        }
    };
    bot_print(imp, PRT_MESSAGE, &format!("{netname}: I'm gonna {what} for {t:.0} secs\n"));
}

/// `BotGetItemTeamGoal`: the first non-dropped level item called
/// `goalname`.
pub fn bot_get_item_team_goal(imp: &mut dyn GameImport, goalname: &str) -> Option<BotGoal> {
    if goalname.is_empty() {
        return None;
    }
    let mut i = -1;
    loop {
        // trap_BotGetLevelItemGoal returns the next index, or -1
        let goal = imp.bot_get_level_item_goal(i, goalname)?;
        // the returned index is the item's goal number
        i = goal.number;
        if i <= 0 {
            // C: `if (i > 0)`; index 0 can't come back from the botlib
            return None;
        }
        //do NOT defend dropped items
        if goal.flags & GFL_DROPPED != 0 {
            continue;
        }
        return Some(goal);
    }
}

/// `BotGetMessageTeamGoal`: an item or one of the bot's check points.
pub fn bot_get_message_team_goal(imp: &mut dyn GameImport, bs: &BotState, goalname: &str) -> Option<BotGoal> {
    if let Some(goal) = bot_get_item_team_goal(imp, goalname) {
        return Some(goal);
    }
    bot_find_way_point(&bs.checkpoints, goalname).map(|i| bs.checkpoints[i].goal)
}

/// `BotGetTime`: the absolute time a time phrase in the message ends, or 0.
pub fn bot_get_time(g: &Game, imp: &mut dyn GameImport, m: &BotMatch) -> f32 {
    //if the matched string has a time
    if m.subtype & ST_TIME != 0 {
        //get the time string
        let timestring = match_var(imp, m, TIME);
        //match it to find out if the time is in seconds or minutes
        let (found, timematch) = imp.bot_find_match(&timestring, MTCONTEXT_TIME);
        if found {
            let t = if timematch.kind == MSG_FOREVER {
                99999999.0
            } else if timematch.kind == MSG_FORAWHILE {
                10.0 * 60.0 // 10 minutes
            } else if timematch.kind == MSG_FORALONGTIME {
                30.0 * 60.0 // 30 minutes
            } else {
                let timestring = match_var(imp, &timematch, TIME);
                if timematch.kind == MSG_MINUTES {
                    atof(&timestring) * 60.0
                } else if timematch.kind == MSG_SECONDS {
                    atof(&timestring)
                } else {
                    0.0
                }
            };
            //if there's a valid time
            if t > 0.0 {
                return float_time(g) + t;
            }
        }
    }
    0.0
}

/// `FindClientByName`: exact (case insensitive) name first, then a
/// substring.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn find_client_by_name(g: &Game, imp: &mut dyn GameImport, name: &str) -> i32 {
    let max = g.level.maxclients.min(MAX_CLIENTS);
    for i in 0..max {
        let buf = client_name(imp, i as i32, q3_shared::MAX_INFO_STRING);
        if eq_nocase(&buf, name) {
            return i as i32;
        }
    }
    for i in 0..max {
        let buf = client_name(imp, i as i32, q3_shared::MAX_INFO_STRING);
        if stristr(&buf, name).is_some() {
            return i as i32;
        }
    }
    -1
}

/// `FindEnemyByName`.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn find_enemy_by_name(g: &Game, imp: &mut dyn GameImport, bs: &BotState, name: &str) -> i32 {
    let max = g.level.maxclients.min(MAX_CLIENTS);
    for i in 0..max {
        if bot_same_team(g, bs, i as i32) {
            continue;
        }
        let buf = client_name(imp, i as i32, q3_shared::MAX_INFO_STRING);
        if eq_nocase(&buf, name) {
            return i as i32;
        }
    }
    for i in 0..max {
        if bot_same_team(g, bs, i as i32) {
            continue;
        }
        let buf = client_name(imp, i as i32, q3_shared::MAX_INFO_STRING);
        if stristr(&buf, name).is_some() {
            return i as i32;
        }
    }
    -1
}

/// `NumPlayersOnSameTeam`. Keeps the C off-by-one (`BotSameTeam(bs, i+1)`),
/// which ioq3 also keeps.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn num_players_on_same_team(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> i32 {
    let mut num = 0;
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        let buf = imp.get_configstring(CS_PLAYERS + i);
        if !buf.is_empty() && bot_same_team(g, bs, i as i32 + 1) {
            num += 1;
        }
    }
    num
}

/// `BotGetPatrolWaypoints`: builds the patrol route of a patrol order.
pub fn bot_get_patrol_waypoints(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) -> bool {
    let mut newpatrolpoints: Vec<BotWaypoint> = Vec::new();
    let mut patrolflags = 0;
    let mut keyarea = match_var(imp, m, KEYAREA);
    loop {
        let (found, keyareamatch) = imp.bot_find_match(&keyarea, MTCONTEXT_PATROLKEYAREA);
        if !found {
            imp.ea_say_team(bs.client, "what do you say?");
            bot_free_waypoints(g, &mut newpatrolpoints);
            let mut old = std::mem::take(&mut bs.patrolpoints);
            bot_free_waypoints(g, &mut old);
            bs.curpatrolpoint = None;
            return false;
        }
        keyarea = match_var(imp, &keyareamatch, KEYAREA);
        let Some(goal) = bot_get_message_team_goal(imp, bs, &keyarea) else {
            bot_free_waypoints(g, &mut newpatrolpoints);
            let mut old = std::mem::take(&mut bs.patrolpoints);
            bot_free_waypoints(g, &mut old);
            bs.curpatrolpoint = None;
            return false;
        };
        //create a new waypoint
        let Some(newwp) = bot_create_way_point(g, imp, &keyarea, goal.origin, goal.areanum) else {
            break;
        };
        //add the waypoint to the patrol points
        newpatrolpoints.push(newwp);
        if keyareamatch.subtype & ST_BACK != 0 {
            patrolflags = PATROL_LOOP;
            break;
        } else if keyareamatch.subtype & ST_REVERSE != 0 {
            patrolflags = PATROL_REVERSE;
            break;
        } else if keyareamatch.subtype & ST_MORE != 0 {
            keyarea = match_var(imp, &keyareamatch, MORE);
        } else {
            break;
        }
    }
    if newpatrolpoints.len() < 2 {
        imp.ea_say_team(bs.client, "I need more key points to patrol\n");
        bot_free_waypoints(g, &mut newpatrolpoints);
        return false;
    }
    let mut old = std::mem::replace(&mut bs.patrolpoints, newpatrolpoints);
    bot_free_waypoints(g, &mut old);
    bs.curpatrolpoint = Some(0);
    bs.patrolflags = patrolflags;
    true
}

/// `BotAddressedToBot`: whether a team order is meant for this bot.
pub fn bot_addressed_to_bot(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState, m: &BotMatch) -> bool {
    let netname = match_var(imp, m, NETNAME);
    let client = client_on_same_team_from_name(g, imp, bs, &netname);
    if client < 0 {
        return false;
    }
    //if the message is addressed to someone
    if m.subtype & ST_ADDRESSED != 0 {
        let mut addressedto = match_var(imp, m, ADDRESSEE);
        //the name of this bot
        let botname = client_name(imp, bs.client, 128);
        loop {
            let (found, addresseematch) = imp.bot_find_match(&addressedto, MTCONTEXT_ADDRESSEE);
            if !found {
                break;
            }
            if addresseematch.kind == MSG_EVERYONE {
                return true;
            } else if addresseematch.kind == MSG_MULTIPLENAMES {
                let name = match_var(imp, &addresseematch, TEAMMATE);
                if !name.is_empty() {
                    if stristr(&botname, &name).is_some() {
                        return true;
                    }
                    if stristr(&bs.subteam, &name).is_some() {
                        return true;
                    }
                }
                addressedto = match_var(imp, &addresseematch, MORE);
            } else {
                let name = match_var(imp, &addresseematch, TEAMMATE);
                if !name.is_empty() {
                    if stristr(&botname, &name).is_some() {
                        return true;
                    }
                    if stristr(&bs.subteam, &name).is_some() {
                        return true;
                    }
                }
                break;
            }
        }
        false
    } else {
        //if this message wasn't directed solely to this bot
        let s = latin1::decode_cstr(&m.string);
        let (found, tellmatch) = imp.bot_find_match(&s, MTCONTEXT_REPLYCHAT);
        if !found || tellmatch.kind != MSG_CHATTELL {
            //make sure not everyone reacts to this message
            let n = num_players_on_same_team(g, imp, bs);
            if g.random() > 1.0 / (n - 1) as f32 {
                return false;
            }
        }
        true
    }
}

/// `BotGPSToPosition` (unused in C: the call is commented out).
#[allow(dead_code)] // the C call is commented out
pub fn bot_gps_to_position(imp: &mut dyn GameImport, buf: &str) -> Vec3 {
    let b = buf.as_bytes();
    let mut j = 0;
    let mut position = Vec3::ZERO;
    for i in 0..3 {
        let mut num: i32 = 0;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        let sign = if j < b.len() && b[j] == b'-' {
            j += 1;
            -1
        } else {
            1
        };
        while j < b.len() {
            if b[j].is_ascii_digit() {
                num = num.wrapping_mul(10).wrapping_add((b[j] - b'0') as i32);
                j += 1;
            } else {
                j += 1;
                break;
            }
        }
        bot_print(imp, PRT_MESSAGE, &format!("{}\n", sign * num));
        position[i] = (sign * num) as f32;
    }
    position
}

/// A goal on a player seen through `entinfo` (8 unit box), if it is in an
/// area.
fn client_goal(imp: &mut dyn GameImport, client: i32) -> Option<BotGoal> {
    let entinfo = bot_entity_info(imp, client);
    //if info is valid (in PVS)
    if entinfo.valid != 0 {
        let areanum = bot_point_area_num(imp, entinfo.origin);
        if areanum != 0 {
            return Some(BotGoal {
                entitynum: client,
                areanum,
                origin: entinfo.origin,
                mins: Vec3([-8.0; 3]),
                maxs: Vec3([8.0; 3]),
                ..Default::default()
            });
        }
    }
    None
}

/// The common tail of the order handlers: ordered by `client` now.
fn set_ordered(g: &mut Game, bs: &mut BotState, client: i32) {
    bs.decisionmaker = client;
    bs.ordered = true;
    bs.order_time = float_time(g);
    //set the time to send a message to the team mates
    bs.teammessage_time = float_time(g) + 2.0 * g.random();
}

/// `BotMatch_HelpAccompany`.
pub fn bot_match_help_accompany(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    //get the team mate name
    let teammate = match_var(imp, m, TEAMMATE);
    let mut netname = String::new();
    let mut client;
    let other;
    //get the client to help
    let (found, teammatematch) = imp.bot_find_match(&teammate, MTCONTEXT_TEAMMATE);
    if found && teammatematch.kind == MSG_ME {
        //get the netname
        netname = match_var(imp, m, NETNAME);
        client = client_from_name(g, imp, &netname);
        other = false;
    } else {
        //asked for someone else
        client = find_client_by_name(g, imp, &teammate);
        //if this is the bot self
        if client == bs.client {
            other = false;
        } else if !bot_same_team(g, bs, client) {
            //FIXME: say "I don't help the enemy"
            return;
        } else {
            other = true;
        }
    }
    //if the bot doesn't know who to help (FindClientByName returned -1)
    if client < 0 {
        if other {
            bot_ai_bot_initial_chat(g, imp, bs, "whois", &[&teammate]);
        } else {
            bot_ai_bot_initial_chat(g, imp, bs, "whois", &[&netname]);
        }
        client = client_from_name(g, imp, &netname);
        imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
        return;
    }
    //don't help or accompany yourself
    if client == bs.client {
        return;
    }
    bs.teamgoal.entitynum = -1;
    if let Some(goal) = client_goal(imp, client) {
        bs.teamgoal.entitynum = goal.entitynum;
        bs.teamgoal.areanum = goal.areanum;
        bs.teamgoal.origin = goal.origin;
        bs.teamgoal.mins = goal.mins;
        bs.teamgoal.maxs = goal.maxs;
    }
    //if no teamgoal yet
    if bs.teamgoal.entitynum < 0 {
        //if near an item
        if m.subtype & ST_NEARITEM != 0 {
            //get the match variable
            let itemname = match_var(imp, m, ITEM);
            match bot_get_message_team_goal(imp, bs, &itemname) {
                Some(goal) => bs.teamgoal = goal,
                None => return,
            }
        }
    }
    if bs.teamgoal.entitynum < 0 {
        if other {
            bot_ai_bot_initial_chat(g, imp, bs, "whereis", &[&teammate]);
        } else {
            bot_ai_bot_initial_chat(g, imp, bs, "whereareyou", &[&netname]);
        }
        let client = client_from_name(g, imp, &netname);
        imp.bot_enter_chat(bs.cs, client, CHAT_TEAM);
        return;
    }
    //the team mate
    bs.teammate = client;
    let netname = match_var(imp, m, NETNAME);
    let client = client_from_name(g, imp, &netname);
    //the team mate who ordered
    bs.decisionmaker = client;
    bs.ordered = true;
    bs.order_time = float_time(g);
    //last time the team mate was assumed visible
    bs.teammatevisible_time = float_time(g);
    //set the time to send a message to the team mates
    bs.teammessage_time = float_time(g) + 2.0 * g.random();
    //get the team goal time
    bs.teamgoal_time = bot_get_time(g, imp, m);
    //set the ltg type
    if m.kind == MSG_HELP {
        bs.ltgtype = LTG_TEAMHELP;
        if bs.teamgoal_time == 0.0 {
            bs.teamgoal_time = float_time(g) + TEAM_HELP_TIME;
        }
    } else {
        bs.ltgtype = LTG_TEAMACCOMPANY;
        if bs.teamgoal_time == 0.0 {
            bs.teamgoal_time = float_time(g) + TEAM_ACCOMPANY_TIME;
        }
        bs.formation_dist = 3.5 * 32.0; //3.5 meter
        bs.arrive_time = 0.0;
        bot_set_team_status(g, imp, bs);
        // remember last ordered task
        bot_remember_last_ordered_task(bs);
    }
}

/// `BotMatch_DefendKeyArea`.
pub fn bot_match_defend_key_area(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    //get the match variable
    let itemname = match_var(imp, m, KEYAREA);
    match bot_get_message_team_goal(imp, bs, &itemname) {
        Some(goal) => bs.teamgoal = goal,
        None => return,
    }
    let netname = match_var(imp, m, NETNAME);
    let client = client_from_name(g, imp, &netname);
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_DEFENDKEYAREA;
    //get the team goal time
    bs.teamgoal_time = bot_get_time(g, imp, m);
    //set the team goal time
    if bs.teamgoal_time == 0.0 {
        bs.teamgoal_time = float_time(g) + TEAM_DEFENDKEYAREA_TIME;
    }
    //away from defending
    bs.defendaway_time = 0.0;
    bot_set_team_status(g, imp, bs);
    // remember last ordered task
    bot_remember_last_ordered_task(bs);
}

/// `BotMatch_GetItem`.
pub fn bot_match_get_item(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    //get the match variable
    let itemname = match_var(imp, m, ITEM);
    match bot_get_message_team_goal(imp, bs, &itemname) {
        Some(goal) => bs.teamgoal = goal,
        None => return,
    }
    let netname = match_var(imp, m, NETNAME);
    let client = client_on_same_team_from_name(g, imp, bs, &netname);
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_GETITEM;
    //set the team goal time
    bs.teamgoal_time = float_time(g) + TEAM_GETITEM_TIME;
    bot_set_team_status(g, imp, bs);
}

/// `BotMatch_Camp`.
pub fn bot_match_camp(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let netname = match_var(imp, m, NETNAME);
    //asked for someone else
    let mut client = find_client_by_name(g, imp, &netname);
    //if there's no valid client with this name
    if client < 0 {
        bot_ai_bot_initial_chat(g, imp, bs, "whois", &[&netname]);
        imp.bot_enter_chat(bs.cs, bs.client, CHAT_TEAM);
        return;
    }
    //get the match variable
    let itemname = match_var(imp, m, KEYAREA);
    //in CTF it could be the base
    if m.subtype & ST_THERE != 0 {
        //camp at the spot the bot is currently standing
        bs.teamgoal.entitynum = bs.entitynum;
        bs.teamgoal.areanum = bs.areanum;
        bs.teamgoal.origin = bs.origin;
        bs.teamgoal.mins = Vec3([-8.0; 3]);
        bs.teamgoal.maxs = Vec3([8.0; 3]);
    } else if m.subtype & ST_HERE != 0 {
        //if this is the bot self
        if client == bs.client {
            return;
        }
        bs.teamgoal.entitynum = -1;
        //NOTE: just assume the bot knows where the person is
        if let Some(goal) = client_goal(imp, client) {
            bs.teamgoal.entitynum = goal.entitynum;
            bs.teamgoal.areanum = goal.areanum;
            bs.teamgoal.origin = goal.origin;
            bs.teamgoal.mins = goal.mins;
            bs.teamgoal.maxs = goal.maxs;
        }
        //if the other is not visible
        if bs.teamgoal.entitynum < 0 {
            bot_ai_bot_initial_chat(g, imp, bs, "whereareyou", &[&netname]);
            client = client_from_name(g, imp, &netname);
            imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
            return;
        }
    } else {
        match bot_get_message_team_goal(imp, bs, &itemname) {
            Some(goal) => bs.teamgoal = goal,
            None => return,
        }
    }
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_CAMPORDER;
    //get the team goal time
    bs.teamgoal_time = bot_get_time(g, imp, m);
    //set the team goal time
    if bs.teamgoal_time == 0.0 {
        bs.teamgoal_time = float_time(g) + TEAM_CAMP_TIME;
    }
    //not arrived yet
    bs.arrive_time = 0.0;
    bot_set_team_status(g, imp, bs);
    // remember last ordered task
    bot_remember_last_ordered_task(bs);
}

/// `BotMatch_Patrol`.
pub fn bot_match_patrol(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    //get the patrol waypoints
    if !bot_get_patrol_waypoints(g, imp, bs, m) {
        return;
    }
    let netname = match_var(imp, m, NETNAME);
    let client = find_client_by_name(g, imp, &netname);
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_PATROL;
    //get the team goal time
    bs.teamgoal_time = bot_get_time(g, imp, m);
    //set the team goal time if not set already
    if bs.teamgoal_time == 0.0 {
        bs.teamgoal_time = float_time(g) + TEAM_PATROL_TIME;
    }
    bot_set_team_status(g, imp, bs);
    // remember last ordered task
    bot_remember_last_ordered_task(bs);
}

/// `BotMatch_GetFlag`.
pub fn bot_match_get_flag(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if g.ai_dmq3.gametype == GT_CTF {
        if g.ai_dmq3.ctf_redflag.areanum == 0 || g.ai_dmq3.ctf_blueflag.areanum == 0 {
            return;
        }
    } else {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let netname = match_var(imp, m, NETNAME);
    let client = find_client_by_name(g, imp, &netname);
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_GETFLAG;
    //set the team goal time
    bs.teamgoal_time = float_time(g) + CTF_GETFLAG_TIME;
    // get an alternate route in ctf
    if g.ai_dmq3.gametype == GT_CTF {
        //get an alternative route goal towards the enemy base
        let base = bot_opposite_team(g, bs);
        bot_get_alternate_route_goal(g, bs, base);
    }
    bot_set_team_status(g, imp, bs);
    // remember last ordered task
    bot_remember_last_ordered_task(bs);
}

/// `BotMatch_AttackEnemyBase`: in CTF this is a get flag order; otherwise
/// (MISSIONPACK game types only) nothing.
#[allow(dead_code)] // MSG_ATTACKENEMYBASE is MISSIONPACK only
pub fn bot_match_attack_enemy_base(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if g.ai_dmq3.gametype == GT_CTF {
        bot_match_get_flag(g, imp, bs, m);
    } else {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let netname = match_var(imp, m, NETNAME);
    let client = find_client_by_name(g, imp, &netname);
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_ATTACKENEMYBASE;
    //set the team goal time
    bs.teamgoal_time = float_time(g) + TEAM_ATTACKENEMYBASE_TIME;
    bs.attackaway_time = 0.0;
    bot_set_team_status(g, imp, bs);
    // remember last ordered task
    bot_remember_last_ordered_task(bs);
}

/// `BotMatch_RushBase`.
pub fn bot_match_rush_base(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if g.ai_dmq3.gametype == GT_CTF {
        if g.ai_dmq3.ctf_redflag.areanum == 0 || g.ai_dmq3.ctf_blueflag.areanum == 0 {
            return;
        }
    } else {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let netname = match_var(imp, m, NETNAME);
    let client = find_client_by_name(g, imp, &netname);
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_RUSHBASE;
    //set the team goal time
    bs.teamgoal_time = float_time(g) + CTF_RUSHBASE_TIME;
    bs.rushbaseaway_time = 0.0;
    bot_set_team_status(g, imp, bs);
}

/// `BotMatch_TaskPreference`.
pub fn bot_match_task_preference(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    let netname = client_name(imp, bs.client, MAX_NETNAME);
    if !eq_nocase(&netname, &bs.teamleader) {
        return;
    }
    let teammatename = match_var(imp, m, NETNAME);
    let teammate = client_from_name(g, imp, &teammatename);
    if teammate < 0 {
        return;
    }
    let mut preference = bot_get_team_mate_task_preference(g, imp, bs, teammate);
    match m.subtype {
        ST_DEFENDER => {
            preference &= !TEAMTP_ATTACKER;
            preference |= TEAMTP_DEFENDER;
        }
        ST_ATTACKER => {
            preference &= !TEAMTP_DEFENDER;
            preference |= TEAMTP_ATTACKER;
        }
        ST_ROAMER => {
            preference &= !(TEAMTP_ATTACKER | TEAMTP_DEFENDER);
        }
        _ => {}
    }
    bot_set_team_mate_task_preference(g, imp, bs, teammate, preference);
    let teammatename = easy_client_name(imp, teammate, MAX_MESSAGE_SIZE);
    bot_ai_bot_initial_chat(g, imp, bs, "keepinmind", &[&teammatename]);
    imp.bot_enter_chat(bs.cs, teammate, CHAT_TELL);
    bot_voice_chat_only(g, imp, bs, teammate, VOICECHAT_YES);
    imp.ea_action(bs.client, ACTION_AFFIRMATIVE);
}

/// `BotMatch_ReturnFlag`.
pub fn bot_match_return_flag(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    //if not in CTF mode
    if g.ai_dmq3.gametype != GT_CTF {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let netname = match_var(imp, m, NETNAME);
    let client = find_client_by_name(g, imp, &netname);
    set_ordered(g, bs, client);
    //set the ltg type
    bs.ltgtype = LTG_RETURNFLAG;
    //set the team goal time
    bs.teamgoal_time = float_time(g) + CTF_RETURNFLAG_TIME;
    bs.rushbaseaway_time = 0.0;
    bot_set_team_status(g, imp, bs);
}

/// `BotMatch_JoinSubteam`.
///
/// ioq3 fix: `Q_strncpyz`.
pub fn bot_match_join_subteam(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    //get the sub team name
    let teammate = match_var(imp, m, TEAMNAME);
    //set the sub team name
    bs.subteam = teammate.chars().take(31).collect();
    let netname = match_var(imp, m, NETNAME);
    bot_ai_bot_initial_chat(g, imp, bs, "joinedteam", &[&teammate]);
    let client = client_from_name(g, imp, &netname);
    imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
}

/// `BotMatch_LeaveSubteam`.
pub fn bot_match_leave_subteam(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    if !bs.subteam.is_empty() {
        let subteam = bs.subteam.clone();
        bot_ai_bot_initial_chat(g, imp, bs, "leftteam", &[&subteam]);
        let netname = match_var(imp, m, NETNAME);
        let client = client_from_name(g, imp, &netname);
        imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
    }
    bs.subteam.clear();
}

/// `BotMatch_WhichTeam`.
pub fn bot_match_which_team(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    if !bs.subteam.is_empty() {
        let subteam = bs.subteam.clone();
        bot_ai_bot_initial_chat(g, imp, bs, "inteam", &[&subteam]);
    } else {
        bot_ai_bot_initial_chat(g, imp, bs, "noteam", &[]);
    }
    imp.bot_enter_chat(bs.cs, bs.client, CHAT_TEAM);
}

/// `sscanf(buf, "%f %f %f", ...)`: parses up to three floats, leaving the
/// rest unchanged.
fn scan_floats(buf: &str, out: &mut Vec3) {
    for (i, tok) in buf.split_whitespace().take(3).enumerate() {
        match tok.parse::<f32>() {
            Ok(v) => out[i] = v,
            Err(_) => {
                // sscanf stops at the first unparsable field, after
                // converting its numeric prefix if there is one
                let n = atof(tok);
                if tok.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c == '.') {
                    out[i] = n;
                }
                break;
            }
        }
    }
}

/// `BotMatch_CheckPoint`: remember a named position.
pub fn bot_match_check_point(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    let buf = match_var(imp, m, POSITION);
    let mut position = Vec3::ZERO;
    let netname = match_var(imp, m, NETNAME);
    let client = client_from_name(g, imp, &netname);
    scan_floats(&buf, &mut position);
    position[2] += 0.5;
    let areanum = bot_point_area_num(imp, position);
    if areanum == 0 {
        if bot_addressed_to_bot(g, imp, bs, m) {
            bot_ai_bot_initial_chat(g, imp, bs, "checkpoint_invalid", &[]);
            imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
        }
        return;
    }
    let name = match_var(imp, m, NAME);
    //check if there already exists a checkpoint with this name
    if let Some(i) = bot_find_way_point(&bs.checkpoints, &name) {
        let mut removed = vec![bs.checkpoints.remove(i)];
        bot_free_waypoints(g, &mut removed);
    }
    //create a new check point
    // C dereferences a NULL waypoint when the heap is exhausted; here the
    // message is ignored instead.
    let Some(cp) = bot_create_way_point(g, imp, &name, position, areanum) else {
        return;
    };
    //add the check point to the bot's known chech points
    bs.checkpoints.insert(0, cp);
    if bot_addressed_to_bot(g, imp, bs, m) {
        let cp = &bs.checkpoints[0];
        let pos = format!("{:.0} {:.0} {:.0}", cp.goal.origin[0], cp.goal.origin[1], cp.goal.origin[2]);
        let cpname = cp.name.clone();
        bot_ai_bot_initial_chat(g, imp, bs, "checkpoint_confirm", &[&cpname, &pos]);
        imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
    }
}

/// `BotMatch_FormationSpace`.
pub fn bot_match_formation_space(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let buf = match_var(imp, m, NUMBER);
    //if it's the distance in feet
    let mut space = if m.subtype & ST_FEET != 0 { 0.3048 * 32.0 * atof(&buf) } else { 32.0 * atof(&buf) };
    //check if the formation intervening space is valid
    if !(48.0..=500.0).contains(&space) {
        space = 100.0;
    }
    bs.formation_dist = space;
}

/// `BotMatch_Dismiss`.
pub fn bot_match_dismiss(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let netname = match_var(imp, m, NETNAME);
    let client = client_from_name(g, imp, &netname);
    bs.decisionmaker = client;
    bs.ltgtype = 0;
    bs.lead_time = 0.0;
    bs.lastgoal_ltgtype = 0;
    bot_ai_bot_initial_chat(g, imp, bs, "dismissed", &[]);
    imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
}

/// `BotMatch_Suicide`.
pub fn bot_match_suicide(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    imp.ea_command(bs.client, "kill");
    let netname = match_var(imp, m, NETNAME);
    let client = client_from_name(g, imp, &netname);
    bot_voice_chat(g, imp, bs, client, VOICECHAT_TAUNT);
    imp.ea_action(bs.client, ACTION_AFFIRMATIVE);
}

/// `BotMatch_StartTeamLeaderShip`.
///
/// ioq3 fix: `Q_strncpyz` (C wrote one byte past `teamleader`).
pub fn bot_match_start_team_leader_ship(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if chats for him or herself
    if m.subtype & ST_I != 0 {
        //get the team mate that will be the team leader
        let teammate = match_var(imp, m, NETNAME);
        bs.teamleader = teammate.chars().take(31).collect();
    }
    //chats for someone else
    else {
        //get the team mate that will be the team leader
        let teammate = match_var(imp, m, TEAMMATE);
        let client = find_client_by_name(g, imp, &teammate);
        if client >= 0 {
            bs.teamleader = client_name(imp, client, 32);
        }
    }
}

/// `BotMatch_StopTeamLeaderShip`.
pub fn bot_match_stop_team_leader_ship(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //get the team mate that stops being the team leader
    let teammate = match_var(imp, m, TEAMMATE);
    //if chats for him or herself
    let client = if m.subtype & ST_I != 0 {
        let netname = match_var(imp, m, NETNAME);
        find_client_by_name(g, imp, &netname)
    }
    //chats for someone else
    else {
        find_client_by_name(g, imp, &teammate)
    };
    if client >= 0 && eq_nocase(&bs.teamleader, &client_name(imp, client, MAX_MESSAGE_SIZE)) {
        bs.teamleader.clear();
        g.ai_cmd.notleader[client as usize] = true;
    }
}

/// `BotMatch_WhoIsTeamLeader`.
pub fn bot_match_who_is_team_leader(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, _m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    let netname = client_name(imp, bs.client, MAX_MESSAGE_SIZE);
    //if this bot IS the team leader
    if eq_nocase(&netname, &bs.teamleader) {
        imp.ea_say_team(bs.client, "I'm the team leader\n");
    }
}

/// `BotMatch_WhatAreYouDoing`.
pub fn bot_match_what_are_you_doing(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    match bs.ltgtype {
        LTG_TEAMHELP => {
            let netname = easy_client_name(imp, bs.teammate, MAX_MESSAGE_SIZE);
            bot_ai_bot_initial_chat(g, imp, bs, "helping", &[&netname]);
        }
        LTG_TEAMACCOMPANY => {
            let netname = easy_client_name(imp, bs.teammate, MAX_MESSAGE_SIZE);
            bot_ai_bot_initial_chat(g, imp, bs, "accompanying", &[&netname]);
        }
        LTG_DEFENDKEYAREA => {
            let goalname = imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default();
            bot_ai_bot_initial_chat(g, imp, bs, "defending", &[&goalname]);
        }
        LTG_GETITEM => {
            let goalname = imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default();
            bot_ai_bot_initial_chat(g, imp, bs, "gettingitem", &[&goalname]);
        }
        LTG_KILL => {
            let netname = client_name(imp, bs.teamgoal.entitynum, MAX_MESSAGE_SIZE);
            bot_ai_bot_initial_chat(g, imp, bs, "killing", &[&netname]);
        }
        LTG_CAMP | LTG_CAMPORDER => bot_ai_bot_initial_chat(g, imp, bs, "camping", &[]),
        LTG_PATROL => bot_ai_bot_initial_chat(g, imp, bs, "patrolling", &[]),
        LTG_GETFLAG => bot_ai_bot_initial_chat(g, imp, bs, "capturingflag", &[]),
        LTG_RUSHBASE => bot_ai_bot_initial_chat(g, imp, bs, "rushingbase", &[]),
        LTG_RETURNFLAG => bot_ai_bot_initial_chat(g, imp, bs, "returningflag", &[]),
        _ => bot_ai_bot_initial_chat(g, imp, bs, "roaming", &[]),
    }
    //chat what the bot is doing
    let netname = match_var(imp, m, NETNAME);
    let client = client_from_name(g, imp, &netname);
    imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
}

/// `BotMatch_WhatIsMyCommand`.
pub fn bot_match_what_is_my_command(_g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, _m: &BotMatch) {
    let netname = client_name(imp, bs.client, MAX_NETNAME);
    if !eq_nocase(&netname, &bs.teamleader) {
        return;
    }
    bs.forceorders = true;
}

/// `BotNearestVisibleItem`: distance to the nearest visible level item
/// called `itemname` (999999 if none) and its goal.
pub fn bot_nearest_visible_item(imp: &mut dyn GameImport, bs: &BotState, itemname: &str) -> (f32, Option<BotGoal>) {
    let mut bestdist = 999999.0;
    let mut best = None;
    let mut i = -1;
    while let Some(tmpgoal) = imp.bot_get_level_item_goal(i, itemname) {
        i = tmpgoal.number;
        let name = imp.bot_goal_name(tmpgoal.number, 64).unwrap_or_default();
        if eq_nocase(itemname, &name) {
            let dist = (tmpgoal.origin - bs.origin).length();
            if dist < bestdist {
                //trace from start to end
                let trace = imp.trace(
                    bs.eye,
                    Vec3::ZERO,
                    Vec3::ZERO,
                    tmpgoal.origin,
                    bs.client,
                    CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
                );
                if trace.fraction >= 1.0 {
                    bestdist = dist;
                    best = Some(tmpgoal);
                }
            }
        }
        if i <= 0 {
            break;
        }
    }
    (bestdist, best)
}

/// `BotMatch_WhereAreYou`.
pub fn bot_match_where_are_you(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    const NEARBYITEMS: [&str; 17] = [
        "Shotgun",
        "Grenade Launcher",
        "Rocket Launcher",
        "Plasmagun",
        "Railgun",
        "Lightning Gun",
        "BFG10K",
        "Quad Damage",
        "Regeneration",
        "Battle Suit",
        "Speed",
        "Invisibility",
        "Flight",
        "Armor",
        "Heavy Armor",
        "Red Flag",
        "Blue Flag",
    ];
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let mut bestitem = None;
    let mut bestdist = 999999.0;
    for (i, item) in NEARBYITEMS.iter().enumerate() {
        let (dist, _) = bot_nearest_visible_item(imp, bs, item);
        if dist < bestdist {
            bestdist = dist;
            bestitem = Some(i);
        }
    }
    if let Some(best) = bestitem {
        let item = NEARBYITEMS[best];
        if g.ai_dmq3.gametype == GT_CTF {
            let redtt = imp.aas_area_travel_time_to_goal_area(
                bs.areanum,
                Some(bs.origin),
                g.ai_dmq3.ctf_redflag.areanum,
                TFL_DEFAULT,
            );
            let bluett = imp.aas_area_travel_time_to_goal_area(
                bs.areanum,
                Some(bs.origin),
                g.ai_dmq3.ctf_blueflag.areanum,
                TFL_DEFAULT,
            );
            if (redtt as f32) < (redtt + bluett) as f32 * 0.4 {
                bot_ai_bot_initial_chat(g, imp, bs, "teamlocation", &[item, "red"]);
            } else if (bluett as f32) < (redtt + bluett) as f32 * 0.4 {
                bot_ai_bot_initial_chat(g, imp, bs, "teamlocation", &[item, "blue"]);
            } else {
                bot_ai_bot_initial_chat(g, imp, bs, "location", &[item]);
            }
        } else {
            bot_ai_bot_initial_chat(g, imp, bs, "location", &[item]);
        }
        let netname = match_var(imp, m, NETNAME);
        let client = client_from_name(g, imp, &netname);
        imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
    }
}

/// `BotMatch_LeadTheWay`. Keeps the C check of `teamgoal` (not
/// `lead_teamgoal`) after looking up the team mate, as ioq3 does.
pub fn bot_match_lead_the_way(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let mut netname = String::new();
    let mut teammate = String::new();
    let client;
    let other;
    //if someone asks for someone else
    if m.subtype & ST_SOMEONE != 0 {
        //get the team mate name
        teammate = match_var(imp, m, TEAMMATE);
        client = find_client_by_name(g, imp, &teammate);
        //if this is the bot self
        if client == bs.client {
            other = false;
        } else if !bot_same_team(g, bs, client) {
            //FIXME: say "I don't help the enemy"
            return;
        } else {
            other = true;
        }
    } else {
        //get the netname
        netname = match_var(imp, m, NETNAME);
        client = client_from_name(g, imp, &netname);
        other = false;
    }
    //if the bot doesn't know who to help (FindClientByName returned -1)
    if client < 0 {
        bot_ai_bot_initial_chat(g, imp, bs, "whois", &[&netname]);
        imp.bot_enter_chat(bs.cs, bs.client, CHAT_TEAM);
        return;
    }
    bs.lead_teamgoal.entitynum = -1;
    if let Some(goal) = client_goal(imp, client) {
        bs.lead_teamgoal.entitynum = goal.entitynum;
        bs.lead_teamgoal.areanum = goal.areanum;
        bs.lead_teamgoal.origin = goal.origin;
        bs.lead_teamgoal.mins = goal.mins;
        bs.lead_teamgoal.maxs = goal.maxs;
    }
    if bs.teamgoal.entitynum < 0 {
        if other {
            bot_ai_bot_initial_chat(g, imp, bs, "whereis", &[&teammate]);
        } else {
            bot_ai_bot_initial_chat(g, imp, bs, "whereareyou", &[&netname]);
        }
        imp.bot_enter_chat(bs.cs, bs.client, CHAT_TEAM);
        return;
    }
    bs.lead_teammate = client;
    bs.lead_time = float_time(g) + TEAM_LEAD_TIME;
    bs.leadvisible_time = 0.0;
    bs.leadmessage_time = -(float_time(g) + 2.0 * g.random());
}

/// `BotMatch_Kill`.
pub fn bot_match_kill(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if !team_play_is_on(g) {
        return;
    }
    //if not addressed to this bot
    if !bot_addressed_to_bot(g, imp, bs, m) {
        return;
    }
    let enemy = match_var(imp, m, ENEMY);
    let client = find_enemy_by_name(g, imp, bs, &enemy);
    if client < 0 {
        bot_ai_bot_initial_chat(g, imp, bs, "whois", &[&enemy]);
        let netname = match_var(imp, m, NETNAME);
        let client = client_from_name(g, imp, &netname);
        imp.bot_enter_chat(bs.cs, client, CHAT_TELL);
        return;
    }
    bs.teamgoal.entitynum = client;
    //set the time to send a message to the team mates
    bs.teammessage_time = float_time(g) + 2.0 * g.random();
    //set the ltg type
    bs.ltgtype = LTG_KILL;
    //set the team goal time
    bs.teamgoal_time = float_time(g) + TEAM_KILL_SOMEONE;
    bot_set_team_status(g, imp, bs);
}

/// `BotMatch_CTF`: flag status messages.
pub fn bot_match_ctf(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    if g.ai_dmq3.gametype == GT_CTF {
        let flag = imp.bot_match_variable(m, FLAG, 128);
        if m.subtype & ST_GOTFLAG != 0 {
            if eq_nocase(&flag, "red") {
                bs.redflagstatus = 1;
                if bot_team(g, bs) == TEAM_BLUE {
                    let netname = imp.bot_match_variable(m, NETNAME, MAX_NETNAME);
                    bs.flagcarrier = client_from_name(g, imp, &netname);
                }
            } else {
                bs.blueflagstatus = 1;
                if bot_team(g, bs) == TEAM_RED {
                    let netname = imp.bot_match_variable(m, NETNAME, MAX_NETNAME);
                    bs.flagcarrier = client_from_name(g, imp, &netname);
                }
            }
            bs.flagstatuschanged = true;
            bs.lastflagcapture_time = float_time(g);
        } else if m.subtype & ST_CAPTUREDFLAG != 0 {
            bs.redflagstatus = 0;
            bs.blueflagstatus = 0;
            bs.flagcarrier = 0;
            bs.flagstatuschanged = true;
        } else if m.subtype & ST_RETURNEDFLAG != 0 {
            if eq_nocase(&flag, "red") {
                bs.redflagstatus = 0;
            } else {
                bs.blueflagstatus = 0;
            }
            bs.flagstatuschanged = true;
        }
    }
}

/// `BotMatch_EnterGame`.
pub fn bot_match_enter_game(g: &mut Game, imp: &mut dyn GameImport, _bs: &mut BotState, m: &BotMatch) {
    let netname = imp.bot_match_variable(m, NETNAME, MAX_NETNAME);
    let client = find_client_by_name(g, imp, &netname);
    if client >= 0 {
        g.ai_cmd.notleader[client as usize] = false;
    }
    //NOTE: eliza chats will catch this
}

/// `BotMatch_NewLeader`.
pub fn bot_match_new_leader(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, m: &BotMatch) {
    let netname = imp.bot_match_variable(m, NETNAME, MAX_NETNAME);
    let client = find_client_by_name(g, imp, &netname);
    if !bot_same_team(g, bs, client) {
        return;
    }
    bs.teamleader = netname.chars().take(31).collect();
}

/// `BotMatchMessage`: true if the message matched a known template.
pub fn bot_match_message(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, message: &str) -> bool {
    //if it is an unknown message
    let (found, m) = imp.bot_find_match(message, MTCONTEXT_MISC | MTCONTEXT_INITIALTEAMCHAT | MTCONTEXT_CTF);
    if !found {
        return false;
    }
    //react to the found message
    match m.kind {
        //someone calling for help / for company
        MSG_HELP | MSG_ACCOMPANY => bot_match_help_accompany(g, imp, bs, &m),
        MSG_DEFENDKEYAREA => bot_match_defend_key_area(g, imp, bs, &m),
        MSG_CAMP => bot_match_camp(g, imp, bs, &m),
        MSG_PATROL => bot_match_patrol(g, imp, bs, &m),
        //CTF & 1FCTF
        MSG_GETFLAG => bot_match_get_flag(g, imp, bs, &m),
        //CTF & 1FCTF & Harvester
        MSG_RUSHBASE => bot_match_rush_base(g, imp, bs, &m),
        MSG_RETURNFLAG => bot_match_return_flag(g, imp, bs, &m),
        MSG_TASKPREFERENCE => bot_match_task_preference(g, imp, bs, &m),
        MSG_CTF => bot_match_ctf(g, imp, bs, &m),
        MSG_GETITEM => bot_match_get_item(g, imp, bs, &m),
        MSG_JOINSUBTEAM => bot_match_join_subteam(g, imp, bs, &m),
        MSG_LEAVESUBTEAM => bot_match_leave_subteam(g, imp, bs, &m),
        MSG_WHICHTEAM => bot_match_which_team(g, imp, bs, &m),
        MSG_CHECKPOINT => bot_match_check_point(g, imp, bs, &m),
        MSG_CREATENEWFORMATION | MSG_FORMATIONPOSITION => {
            imp.ea_say_team(bs.client, "the part of my brain to create formations has been damaged");
        }
        MSG_FORMATIONSPACE => bot_match_formation_space(g, imp, bs, &m),
        MSG_DOFORMATION => {}
        MSG_DISMISS => bot_match_dismiss(g, imp, bs, &m),
        MSG_STARTTEAMLEADERSHIP => bot_match_start_team_leader_ship(g, imp, bs, &m),
        MSG_STOPTEAMLEADERSHIP => bot_match_stop_team_leader_ship(g, imp, bs, &m),
        MSG_WHOISTEAMLAEDER => bot_match_who_is_team_leader(g, imp, bs, &m),
        MSG_WHATAREYOUDOING => bot_match_what_are_you_doing(g, imp, bs, &m),
        MSG_WHATISMYCOMMAND => bot_match_what_is_my_command(g, imp, bs, &m),
        MSG_WHEREAREYOU => bot_match_where_are_you(g, imp, bs, &m),
        MSG_LEADTHEWAY => bot_match_lead_the_way(g, imp, bs, &m),
        MSG_KILL => bot_match_kill(g, imp, bs, &m),
        MSG_ENTERGAME => bot_match_enter_game(g, imp, bs, &m),
        MSG_NEWLEADER => bot_match_new_leader(g, imp, bs, &m),
        MSG_WAIT => {}
        MSG_SUICIDE => bot_match_suicide(g, imp, bs, &m),
        _ => bot_print(imp, PRT_MESSAGE, "unknown match type\n"),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_floats_like_sscanf() {
        let mut v = Vec3::ZERO;
        scan_floats("12.5 -3 7", &mut v);
        assert_eq!(v, Vec3([12.5, -3.0, 7.0]));
        let mut v = Vec3::ZERO;
        scan_floats("1 x 3", &mut v);
        assert_eq!(v, Vec3([1.0, 0.0, 0.0]));
    }
}
