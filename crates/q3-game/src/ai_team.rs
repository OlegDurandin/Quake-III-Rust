//! Bot team leadership and team orders (port of `code/game/ai_team.c`,
//! with `ai_team.h`; retail baseq3, no MISSIONPACK: the 1FCTF, Obelisk and
//! Harvester orders and the voice chats are compiled out, so the
//! `BotVoiceChat*` functions are empty).

use crate::GameImport;
use crate::ai_dmq3::{
    bot_remember_last_ordered_task, bot_same_team, bot_set_last_ordered_task, bot_set_team_status, bot_team,
    client_from_name, client_name, team_play_is_on,
};
use crate::ai_local::*;
use crate::ai_main::{bot_ai_bot_initial_chat, bot_ai_get_client_state, float_time};
use crate::game::Game;
use crate::local::MAX_NETNAME;
use q3_bg::*;
use q3_botlib::aas::TFL_DEFAULT;
use q3_botlib::ai::chat::{CHAT_TEAM, CHAT_TELL, MAX_MESSAGE_SIZE};
use q3_botlib::ai::goal::BotGoal;
use q3_shared::game::SVF_BOT;
use q3_shared::strings::{atoi, eq_nocase};
use q3_shared::{MAX_CLIENTS, info};

/// `bot_ctftaskpreference_t`.
#[derive(Debug, Clone, Default)]
pub struct BotCtfTaskPreference {
    /// `char name[36]`.
    pub name: String,
    pub preference: i32,
}

/// ai_team.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `ctftaskpreferences[MAX_CLIENTS]` (sized on first use).
    pub ctftaskpreferences: Vec<BotCtfTaskPreference>,
}

/// `ctftaskpreferences[teammate]`.
fn task_pref(g: &mut Game, teammate: i32) -> &mut BotCtfTaskPreference {
    if g.ai_team.ctftaskpreferences.len() < MAX_CLIENTS {
        g.ai_team.ctftaskpreferences.resize(MAX_CLIENTS, BotCtfTaskPreference::default());
    }
    &mut g.ai_team.ctftaskpreferences[teammate as usize]
}

/// Whether the `CS_PLAYERS` configstring of client `i` is an active,
/// non-spectating player.
fn active_player(imp: &mut dyn GameImport, i: usize) -> bool {
    let buf = imp.get_configstring(CS_PLAYERS + i);
    //if no config string or no name
    if buf.is_empty() || info::value_for_key(&buf, "n").is_empty() {
        return false;
    }
    //skip spectators
    atoi(info::value_for_key(&buf, "t")) != TEAM_SPECTATOR
}

/// `BotValidTeamLeader`.
pub fn bot_valid_team_leader(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    if bs.teamleader.is_empty() {
        return false;
    }
    client_from_name(g, imp, &bs.teamleader) != -1
}

/// `BotNumTeamMates`.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn bot_num_team_mates(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> i32 {
    let mut numplayers = 0;
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !active_player(imp, i) {
            continue;
        }
        if bot_same_team(g, bs, i as i32) {
            numplayers += 1;
        }
    }
    numplayers
}

/// `BotClientTravelTimeToGoal`.
///
/// ioq3 fix: a client whose state can't be read is in area 0 (travel
/// time 1).
pub fn bot_client_travel_time_to_goal(g: &Game, imp: &mut dyn GameImport, client: i32, goal: &BotGoal) -> i32 {
    let Some(ps) = bot_ai_get_client_state(g, imp, client as usize) else { return 1 };
    let areanum = crate::ai_dmq3::bot_point_area_num(imp, ps.origin);
    if areanum == 0 {
        return 1;
    }
    imp.aas_area_travel_time_to_goal_area(areanum, Some(ps.origin), goal.areanum, TFL_DEFAULT)
}

/// `BotSortTeamMatesByBaseTravelTime`: team mates sorted by travel time
/// to the own flag. C passes `sizeof(teammates)` (bytes) as the maximum,
/// so in practice there is no limit.
///
/// ioq3 fixes: loops over `level.maxclients`; team mates are skipped when
/// there is no base goal (not CTF).
pub fn bot_sort_team_mates_by_base_travel_time(g: &Game, imp: &mut dyn GameImport, bs: &BotState, maxteammates: usize) -> Vec<i32> {
    let goal = if g.ai_dmq3.gametype == GT_CTF {
        if bot_team(g, bs) == TEAM_RED { Some(g.ai_dmq3.ctf_redflag) } else { Some(g.ai_dmq3.ctf_blueflag) }
    } else {
        None
    };
    let mut teammates: Vec<i32> = Vec::new();
    let mut traveltimes: Vec<i32> = Vec::new();
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !active_player(imp, i) {
            continue;
        }
        if let Some(goal) = goal
            && bot_same_team(g, bs, i as i32)
        {
            let traveltime = bot_client_travel_time_to_goal(g, imp, i as i32, &goal);
            let j = traveltimes.iter().position(|&t| traveltime < t).unwrap_or(traveltimes.len());
            traveltimes.insert(j, traveltime);
            teammates.insert(j, i as i32);
            if teammates.len() >= maxteammates {
                break;
            }
        }
    }
    teammates
}

/// `BotSetTeamMateTaskPreference`.
pub fn bot_set_team_mate_task_preference(g: &mut Game, imp: &mut dyn GameImport, _bs: &BotState, teammate: i32, preference: i32) {
    let teammatename = client_name(imp, teammate, MAX_NETNAME);
    let p = task_pref(g, teammate);
    p.preference = preference;
    p.name = teammatename;
}

/// `BotGetTeamMateTaskPreference`: 0 unless the stored name still matches.
pub fn bot_get_team_mate_task_preference(g: &mut Game, imp: &mut dyn GameImport, _bs: &BotState, teammate: i32) -> i32 {
    if task_pref(g, teammate).preference == 0 {
        return 0;
    }
    let teammatename = client_name(imp, teammate, MAX_NETNAME);
    let p = task_pref(g, teammate);
    if !eq_nocase(&teammatename, &p.name) {
        return 0;
    }
    p.preference
}

/// `BotSortTeamMatesByTaskPreference`: defenders first, then roamers,
/// attackers last.
pub fn bot_sort_team_mates_by_task_preference(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState, teammates: &mut [i32]) {
    let mut defenders = Vec::new();
    let mut attackers = Vec::new();
    let mut roamers = Vec::new();
    for &t in teammates.iter() {
        let preference = bot_get_team_mate_task_preference(g, imp, bs, t);
        if preference & TEAMTP_DEFENDER != 0 {
            defenders.push(t);
        } else if preference & TEAMTP_ATTACKER != 0 {
            attackers.push(t);
        } else {
            roamers.push(t);
        }
    }
    //defenders at the front of the list, roamers in the middle, attacker
    //in the back of the list
    for (dst, src) in teammates.iter_mut().zip(defenders.into_iter().chain(roamers).chain(attackers)) {
        *dst = src;
    }
}

/// `BotSayTeamOrderAlways`: a team order chat, queued as a console
/// message when the bot orders itself.
pub fn bot_say_team_order_always(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, toclient: i32) {
    let _ = g;
    //if the bot is talking to itself
    if bs.client == toclient {
        //don't show the message just put it in the console message queue
        let buf = imp.bot_get_chat_message(bs.cs, MAX_MESSAGE_SIZE);
        let name = client_name(imp, bs.client, MAX_NETNAME);
        let teamchat: String = format!("{EC}({name}{EC}){EC}: {buf}").chars().take(MAX_MESSAGE_SIZE - 1).collect();
        imp.bot_queue_console_message(bs.cs, CMS_CHAT, &teamchat);
    } else {
        imp.bot_enter_chat(bs.cs, toclient, CHAT_TELL);
    }
}

/// `BotSayTeamOrder` (without MISSIONPACK: always `BotSayTeamOrderAlways`).
pub fn bot_say_team_order(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, toclient: i32) {
    bot_say_team_order_always(g, imp, bs, toclient);
}

/// `BotVoiceChat`: empty without MISSIONPACK.
pub fn bot_voice_chat(_g: &mut Game, _imp: &mut dyn GameImport, _bs: &mut BotState, _toclient: i32, _voicechat: &str) {}

/// `BotVoiceChatOnly`: empty without MISSIONPACK.
pub fn bot_voice_chat_only(_g: &mut Game, _imp: &mut dyn GameImport, _bs: &mut BotState, _toclient: i32, _voicechat: &str) {
}

/// `BotSayVoiceTeamOrder`: empty without MISSIONPACK.
pub fn bot_say_voice_team_order(_g: &mut Game, _imp: &mut dyn GameImport, _bs: &mut BotState, _toclient: i32, _voicechat: &str) {
}

/// One order of the `BotCTFOrders_*` functions: `ClientName`,
/// `BotAI_BotInitialChat(bs, kind, name, extra)`, `BotSayTeamOrder` and
/// `BotSayVoiceTeamOrder`.
fn order(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, to: i32, kind: &str, extra: Option<&str>, voice: &str) {
    let name = client_name(imp, to, MAX_NETNAME);
    match extra {
        Some(e) => bot_ai_bot_initial_chat(g, imp, bs, kind, &[&name, e]),
        None => bot_ai_bot_initial_chat(g, imp, bs, kind, &[&name]),
    }
    bot_say_team_order(g, imp, bs, to);
    bot_say_voice_team_order(g, imp, bs, to, voice);
}

/// An accompany order to `to` for the flag carrier `bs.flagcarrier`
/// ("accompany me" when the bot carries the flag itself).
fn accompany_order(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, to: i32, carriername: &str) {
    if bs.flagcarrier == bs.client {
        order(g, imp, bs, to, "cmd_accompanyme", None, VOICECHAT_FOLLOWME);
    } else {
        order(g, imp, bs, to, "cmd_accompany", Some(carriername), VOICECHAT_FOLLOWFLAGCARRIER);
    }
}

/// The sorted team mates of the `BotCTFOrders_*` functions (padded with 0
/// like the C array, ioq3 zero-initializes it).
fn sorted_team_mates(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState) -> (Vec<i32>, usize) {
    let mut teammates = bot_sort_team_mates_by_base_travel_time(g, imp, bs, MAX_CLIENTS * 4);
    let numteammates = teammates.len();
    bot_sort_team_mates_by_task_preference(g, imp, bs, &mut teammates);
    teammates.resize(MAX_CLIENTS, 0);
    (teammates, numteammates)
}

/// `(int) (float) numteammates * f + 0.5`, capped.
fn share(numteammates: usize, f: f32, max: usize) -> usize {
    ((numteammates as f32 * f + 0.5) as usize).min(max)
}

/// `BotCTFOrders_BothFlagsNotAtBase`. Switches on `bs->numteammates` like
/// C.
pub fn bot_ctf_orders_both_flags_not_at_base(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let (teammates, numteammates) = sorted_team_mates(g, imp, bs);
    //different orders based on the number of team mates
    match bs.numteammates {
        1 => {}
        2 => {
            //tell the one not carrying the flag to attack the enemy base
            let other = if teammates[0] != bs.flagcarrier { teammates[0] } else { teammates[1] };
            order(g, imp, bs, other, "cmd_getflag", None, VOICECHAT_GETFLAG);
        }
        3 => {
            //tell the one closest to the base not carrying the flag to accompany the flag carrier
            let other = if teammates[0] != bs.flagcarrier { teammates[0] } else { teammates[1] };
            let name = client_name(imp, other, MAX_NETNAME);
            if bs.flagcarrier != -1 {
                let carriername = client_name(imp, bs.flagcarrier, MAX_NETNAME);
                if bs.flagcarrier == bs.client {
                    bot_ai_bot_initial_chat(g, imp, bs, "cmd_accompanyme", &[&name]);
                    bot_say_voice_team_order(g, imp, bs, other, VOICECHAT_FOLLOWME);
                } else {
                    bot_ai_bot_initial_chat(g, imp, bs, "cmd_accompany", &[&name, &carriername]);
                    bot_say_voice_team_order(g, imp, bs, other, VOICECHAT_FOLLOWFLAGCARRIER);
                }
            } else {
                bot_ai_bot_initial_chat(g, imp, bs, "cmd_getflag", &[&name]);
                bot_say_voice_team_order(g, imp, bs, other, VOICECHAT_GETFLAG);
            }
            bot_say_team_order(g, imp, bs, other);
            //tell the one furthest from the the base not carrying the flag to get the enemy flag
            let other = if teammates[2] != bs.flagcarrier { teammates[2] } else { teammates[1] };
            order(g, imp, bs, other, "cmd_getflag", None, VOICECHAT_RETURNFLAG);
        }
        _ => {
            let defenders = share(numteammates, 0.4, 4);
            let attackers = share(numteammates, 0.5, 5);
            if bs.flagcarrier != -1 {
                let carriername = client_name(imp, bs.flagcarrier, MAX_NETNAME);
                for &t in teammates.iter().take(defenders) {
                    if t == bs.flagcarrier {
                        continue;
                    }
                    accompany_order(g, imp, bs, t, &carriername);
                }
            } else {
                for &t in teammates.iter().take(defenders) {
                    if t == bs.flagcarrier {
                        continue;
                    }
                    order(g, imp, bs, t, "cmd_getflag", None, VOICECHAT_GETFLAG);
                }
            }
            for i in 0..attackers {
                let t = attacker(&teammates, numteammates, i);
                if t == bs.flagcarrier {
                    continue;
                }
                order(g, imp, bs, t, "cmd_getflag", None, VOICECHAT_RETURNFLAG);
            }
        }
    }
}

/// `teammates[numteammates - i - 1]` (0 past the front, like reading the
/// zeroed C array... which C never does for valid counts).
fn attacker(teammates: &[i32], numteammates: usize, i: usize) -> i32 {
    numteammates.checked_sub(i + 1).map_or(0, |k| teammates[k])
}

/// `BotCTFOrders_FlagNotAtBase`: the own flag is gone.
///
/// ioq3 fixes: passive with more than three team mates sends 60% (not
/// 70%) to get the flag; aggressive with three team mates sends the first
/// for the flag too (C told it to defend the base, against the "everyone
/// go for the flag" comment).
pub fn bot_ctf_orders_flag_not_at_base(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let (teammates, numteammates) = sorted_team_mates(g, imp, bs);
    //passive strategy
    if bs.ctfstrategy & CTFS_AGRESSIVE == 0 {
        //different orders based on the number of team mates
        match bs.numteammates {
            1 => {}
            2 => {
                // keep one near the base for when the flag is returned
                order(g, imp, bs, teammates[0], "cmd_defendbase", None, VOICECHAT_DEFEND);
                order(g, imp, bs, teammates[1], "cmd_getflag", None, VOICECHAT_GETFLAG);
            }
            3 => {
                //keep one near the base for when the flag is returned
                order(g, imp, bs, teammates[0], "cmd_defendbase", None, VOICECHAT_DEFEND);
                //the other two get the flag
                order(g, imp, bs, teammates[1], "cmd_getflag", None, VOICECHAT_GETFLAG);
                order(g, imp, bs, teammates[2], "cmd_getflag", None, VOICECHAT_GETFLAG);
            }
            _ => {
                //keep some people near the base for when the flag is returned
                let defenders = share(numteammates, 0.3, 3);
                let attackers = share(numteammates, 0.6, 6);
                for &t in teammates.iter().take(defenders) {
                    order(g, imp, bs, t, "cmd_defendbase", None, VOICECHAT_DEFEND);
                }
                for i in 0..attackers {
                    let t = attacker(&teammates, numteammates, i);
                    order(g, imp, bs, t, "cmd_getflag", None, VOICECHAT_GETFLAG);
                }
            }
        }
    } else {
        //different orders based on the number of team mates
        match bs.numteammates {
            1 => {}
            2 => {
                //both will go for the enemy flag
                order(g, imp, bs, teammates[0], "cmd_getflag", None, VOICECHAT_GETFLAG);
                order(g, imp, bs, teammates[1], "cmd_getflag", None, VOICECHAT_GETFLAG);
            }
            3 => {
                //everyone go for the flag
                order(g, imp, bs, teammates[0], "cmd_getflag", None, VOICECHAT_GETFLAG);
                order(g, imp, bs, teammates[1], "cmd_getflag", None, VOICECHAT_GETFLAG);
                order(g, imp, bs, teammates[2], "cmd_getflag", None, VOICECHAT_GETFLAG);
            }
            _ => {
                //keep some people near the base for when the flag is returned
                let defenders = share(numteammates, 0.2, 2);
                let attackers = share(numteammates, 0.7, 7);
                for &t in teammates.iter().take(defenders) {
                    order(g, imp, bs, t, "cmd_defendbase", None, VOICECHAT_DEFEND);
                }
                for i in 0..attackers {
                    let t = attacker(&teammates, numteammates, i);
                    order(g, imp, bs, t, "cmd_getflag", None, VOICECHAT_GETFLAG);
                }
            }
        }
    }
}

/// `BotCTFOrders_EnemyFlagNotAtBase`: a team mate has the enemy flag.
pub fn bot_ctf_orders_enemy_flag_not_at_base(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let (teammates, numteammates) = sorted_team_mates(g, imp, bs);
    //different orders based on the number of team mates
    match numteammates {
        1 => {}
        2 => {
            //tell the one not carrying the flag to defend the base
            let other = if teammates[0] == bs.flagcarrier { teammates[1] } else { teammates[0] };
            order(g, imp, bs, other, "cmd_defendbase", None, VOICECHAT_DEFEND);
        }
        3 => {
            //tell the one closest to the base not carrying the flag to defend the base
            let other = if teammates[0] != bs.flagcarrier { teammates[0] } else { teammates[1] };
            order(g, imp, bs, other, "cmd_defendbase", None, VOICECHAT_DEFEND);
            //tell the other also to defend the base
            let other = if teammates[2] != bs.flagcarrier { teammates[2] } else { teammates[1] };
            order(g, imp, bs, other, "cmd_defendbase", None, VOICECHAT_DEFEND);
        }
        _ => {
            //60% will defend the base
            let defenders = share(numteammates, 0.6, 6);
            //30% accompanies the flag carrier
            let attackers = share(numteammates, 0.3, 3);
            for &t in teammates.iter().take(defenders) {
                if t == bs.flagcarrier {
                    continue;
                }
                order(g, imp, bs, t, "cmd_defendbase", None, VOICECHAT_DEFEND);
            }
            // if we have a flag carrier
            if bs.flagcarrier != -1 {
                let carriername = client_name(imp, bs.flagcarrier, MAX_NETNAME);
                for i in 0..attackers {
                    let t = attacker(&teammates, numteammates, i);
                    if t == bs.flagcarrier {
                        continue;
                    }
                    accompany_order(g, imp, bs, t, &carriername);
                }
            } else {
                for i in 0..attackers {
                    let t = attacker(&teammates, numteammates, i);
                    if t == bs.flagcarrier {
                        continue;
                    }
                    order(g, imp, bs, t, "cmd_getflag", None, VOICECHAT_GETFLAG);
                }
            }
        }
    }
}

/// `BotCTFOrders_BothFlagsAtBase`.
pub fn bot_ctf_orders_both_flags_at_base(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    //sort team mates by travel time to base, then by CTF preference
    let (teammates, numteammates) = sorted_team_mates(g, imp, bs);
    let aggressive = bs.ctfstrategy & CTFS_AGRESSIVE != 0;
    //different orders based on the number of team mates
    match numteammates {
        1 => {}
        2 => {
            //the one closest to the base will defend the base
            order(g, imp, bs, teammates[0], "cmd_defendbase", None, VOICECHAT_DEFEND);
            //the other will get the flag
            order(g, imp, bs, teammates[1], "cmd_getflag", None, VOICECHAT_GETFLAG);
        }
        3 => {
            //the one closest to the base will defend the base
            order(g, imp, bs, teammates[0], "cmd_defendbase", None, VOICECHAT_DEFEND);
            if !aggressive {
                //passive: the second one closest to the base will defend the base
                order(g, imp, bs, teammates[1], "cmd_defendbase", None, VOICECHAT_DEFEND);
            } else {
                //aggressive: the others should go for the enemy flag
                order(g, imp, bs, teammates[1], "cmd_getflag", None, VOICECHAT_GETFLAG);
            }
            //the other will get the flag
            order(g, imp, bs, teammates[2], "cmd_getflag", None, VOICECHAT_GETFLAG);
        }
        _ => {
            let (defenders, attackers) = if !aggressive {
                (share(numteammates, 0.5, 5), share(numteammates, 0.4, 4))
            } else {
                (share(numteammates, 0.4, 4), share(numteammates, 0.5, 5))
            };
            for &t in teammates.iter().take(defenders) {
                order(g, imp, bs, t, "cmd_defendbase", None, VOICECHAT_DEFEND);
            }
            for i in 0..attackers {
                let t = attacker(&teammates, numteammates, i);
                order(g, imp, bs, t, "cmd_getflag", None, VOICECHAT_GETFLAG);
            }
        }
    }
}

/// `BotCTFOrders`: orders for the current flag status.
pub fn bot_ctf_orders(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let flagstatus = if bot_team(g, bs) == TEAM_RED {
        bs.redflagstatus * 2 + bs.blueflagstatus
    } else {
        bs.blueflagstatus * 2 + bs.redflagstatus
    };
    match flagstatus {
        0 => bot_ctf_orders_both_flags_at_base(g, imp, bs),
        1 => bot_ctf_orders_enemy_flag_not_at_base(g, imp, bs),
        2 => bot_ctf_orders_flag_not_at_base(g, imp, bs),
        3 => bot_ctf_orders_both_flags_not_at_base(g, imp, bs),
        _ => {}
    }
}

/// `BotCreateGroup`: the others in the group follow `teammates[0]`.
pub fn bot_create_group(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, teammates: &[i32], groupsize: usize) {
    // the others in the group will follow the teammates[0]
    let leadername = client_name(imp, teammates[0], MAX_NETNAME);
    for &t in teammates.iter().take(groupsize).skip(1) {
        let name = client_name(imp, t, MAX_NETNAME);
        if teammates[0] == bs.client {
            bot_ai_bot_initial_chat(g, imp, bs, "cmd_accompanyme", &[&name]);
        } else {
            bot_ai_bot_initial_chat(g, imp, bs, "cmd_accompany", &[&name, &leadername]);
        }
        bot_say_team_order_always(g, imp, bs, t);
    }
}

/// `BotTeamOrders`: team deathmatch groups.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn bot_team_orders(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    let mut teammates = Vec::new();
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !active_player(imp, i) {
            continue;
        }
        if bot_same_team(g, bs, i as i32) {
            teammates.push(i as i32);
        }
    }
    let numteammates = teammates.len();
    match numteammates {
        1 | 2 => {} //nothing special
        3 => {
            //have one follow another and one free roaming
            bot_create_group(g, imp, bs, &teammates, 2);
        }
        4 => {
            bot_create_group(g, imp, bs, &teammates, 2); //a group of 2
            bot_create_group(g, imp, bs, &teammates[2..], 2); //a group of 2
        }
        5 => {
            bot_create_group(g, imp, bs, &teammates, 2); //a group of 2
            bot_create_group(g, imp, bs, &teammates[2..], 3); //a group of 3
        }
        _ => {
            if numteammates <= 10 {
                for i in 0..numteammates / 2 {
                    bot_create_group(g, imp, bs, &teammates[i * 2..], 2); //groups of 2
                }
            }
        }
    }
}

/// `BotVoiceChat_Defend` (ai_vcmd.c, which no agent owns; needed by
/// `FindHumanTeamLeader`): defend the own flag.
pub fn bot_voice_chat_defend(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, client: i32, _mode: i32) {
    if g.ai_dmq3.gametype == GT_CTF {
        match bot_team(g, bs) {
            TEAM_RED => bs.teamgoal = g.ai_dmq3.ctf_redflag,
            TEAM_BLUE => bs.teamgoal = g.ai_dmq3.ctf_blueflag,
            _ => return,
        }
    } else {
        return;
    }
    bs.decisionmaker = client;
    bs.ordered = true;
    bs.order_time = float_time(g);
    //set the time to send a message to the team mates
    bs.teammessage_time = float_time(g) + 2.0 * g.random();
    //set the ltg type
    bs.ltgtype = LTG_DEFENDKEYAREA;
    //get the team goal time
    bs.teamgoal_time = float_time(g) + TEAM_DEFENDKEYAREA_TIME;
    //away from defending
    bs.defendaway_time = 0.0;
    bot_set_team_status(g, imp, bs);
    // remember last ordered task
    bot_remember_last_ordered_task(bs);
}

/// `SAY_TELL` (ai_vcmd.h).
const SAY_TELL: i32 = 2;

/// `FindHumanTeamLeader`: the first human team mate who didn't refuse to
/// lead becomes the team leader.
pub fn find_human_team_leader(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    for i in 0..MAX_CLIENTS {
        if !g.ents[i].inuse {
            continue;
        }
        // if this player is not a bot
        if imp.gentity(i).r.sv_flags & SVF_BOT != 0 {
            continue;
        }
        // if this player is ok with being the leader
        if g.ai_cmd.notleader[i] {
            continue;
        }
        // if this player is on the same team
        if bot_same_team(g, bs, i as i32) {
            bs.teamleader = client_name(imp, i as i32, 32);
            // if not yet ordered to do anything
            if !bot_set_last_ordered_task(g, imp, bs) {
                // go on defense by default
                bot_voice_chat_defend(g, imp, bs, i as i32, SAY_TELL);
            }
            return true;
        }
    }
    false
}

/// `BotTeamAI`: team leader election and, for the leader, team orders.
///
/// ioq3 fix: `Q_strncpyz` for the team leader name.
pub fn bot_team_ai(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    if g.ai_dmq3.gametype < GT_TEAM {
        return;
    }
    // make sure we've got a valid team leader
    if !bot_valid_team_leader(g, imp, bs) && !find_human_team_leader(g, imp, bs) {
        let now = float_time(g);
        if bs.askteamleader_time == 0.0 && bs.becometeamleader_time == 0.0 {
            if bs.entergame_time + 10.0 > now {
                bs.askteamleader_time = now + 5.0 + g.random() * 10.0;
            } else {
                bs.becometeamleader_time = now + 5.0 + g.random() * 10.0;
            }
        }
        if bs.askteamleader_time != 0.0 && bs.askteamleader_time < now {
            // if asked for a team leader and no response
            bot_ai_bot_initial_chat(g, imp, bs, "whoisteamleader", &[]);
            imp.bot_enter_chat(bs.cs, 0, CHAT_TEAM);
            bs.askteamleader_time = 0.0;
            bs.becometeamleader_time = now + 8.0 + g.random() * 10.0;
        }
        if bs.becometeamleader_time != 0.0 && bs.becometeamleader_time < now {
            bot_ai_bot_initial_chat(g, imp, bs, "iamteamleader", &[]);
            imp.bot_enter_chat(bs.cs, 0, CHAT_TEAM);
            bot_say_voice_team_order(g, imp, bs, -1, VOICECHAT_STARTLEADER);
            let netname = client_name(imp, bs.client, MAX_NETNAME);
            bs.teamleader = netname.chars().take(31).collect();
            bs.becometeamleader_time = 0.0;
        }
        return;
    }
    bs.askteamleader_time = 0.0;
    bs.becometeamleader_time = 0.0;
    //return if this bot is NOT the team leader
    let netname = client_name(imp, bs.client, MAX_NETNAME);
    if !eq_nocase(&netname, &bs.teamleader) {
        return;
    }
    let numteammates = bot_num_team_mates(g, imp, bs);
    //give orders
    match g.ai_dmq3.gametype {
        GT_TEAM => {
            if bs.numteammates != numteammates || bs.forceorders {
                bs.teamgiveorders_time = float_time(g);
                bs.numteammates = numteammates;
                bs.forceorders = false;
            }
            //if it's time to give orders
            if bs.teamgiveorders_time != 0.0 && bs.teamgiveorders_time < float_time(g) - 5.0 {
                bot_team_orders(g, imp, bs);
                //give orders again after 120 seconds
                bs.teamgiveorders_time = float_time(g) + 120.0;
            }
        }
        GT_CTF => {
            //if the number of team mates changed or the flag status changed
            //or someone wants to know what to do
            if bs.numteammates != numteammates || bs.flagstatuschanged || bs.forceorders {
                bs.teamgiveorders_time = float_time(g);
                bs.numteammates = numteammates;
                bs.flagstatuschanged = false;
                bs.forceorders = false;
            }
            //if there were no flag captures the last 3 minutes
            if bs.lastflagcapture_time < float_time(g) - 240.0 {
                bs.lastflagcapture_time = float_time(g);
                //randomly change the CTF strategy
                if g.random() < 0.4 {
                    bs.ctfstrategy ^= CTFS_AGRESSIVE;
                    bs.teamgiveorders_time = float_time(g);
                }
            }
            //if it's time to give orders
            if bs.teamgiveorders_time != 0.0 && bs.teamgiveorders_time < float_time(g) - 3.0 {
                bot_ctf_orders(g, imp, bs);
                bs.teamgiveorders_time = 0.0;
            }
        }
        _ => {}
    }
    let _ = team_play_is_on;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_round_like_c() {
        assert_eq!(share(4, 0.4, 4), 2);
        assert_eq!(share(4, 0.5, 5), 2);
        assert_eq!(share(10, 0.7, 7), 7);
        assert_eq!(share(12, 0.7, 6), 6);
        assert_eq!(attacker(&[5, 6, 7], 3, 0), 7);
    }
}
