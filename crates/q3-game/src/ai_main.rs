//! Bot AI entry points: bot states, botlib setup, per-frame scheduling,
//! world updates and user commands (port of `code/game/ai_main.c`).
//!
//! The shared bot types (`bot_state_t`, the ai_*.h defines) are in
//! [`crate::ai_local`].

use crate::ai_dmq3::{
    bot_clear_activate_goal_stack, bot_ctf_carrying_flag, bot_deathmatch_ai, bot_free_waypoints, bot_point_area_num,
    bot_setup_deathmatch_ai, bot_synonym_context, bot_team, client_from_name, client_name, easy_client_name,
};
use crate::ai_local::*;
use crate::game::Game;
use crate::local::{BotSettings, ClientConnected};
use crate::{GameImport, Q3Result, VmCvar};
use q3_bg::*;
use q3_botlib::BLERR_NOERROR;
use q3_botlib::aas::entity::BotEntityState;
use q3_botlib::aas::{SOLID_BBOX, SOLID_BSP};
use q3_botlib::ai::chat::{CHAT_ALL, CHAT_GENDERFEMALE, CHAT_GENDERLESS, CHAT_GENDERMALE, MAX_MESSAGE_SIZE};
use q3_botlib::ai::ea::*;
use q3_common::cvar::flags::{CHEAT, ROM, SERVERINFO};
use q3_shared::game::SVF_NOCLIENT;
use q3_shared::math::{PITCH, ROLL, YAW, Vec3, angle_mod_vm, angle_to_short, angle_vectors_vm, short_to_angle};
use q3_shared::state::{EntityState, PlayerState, UserCmd};
use q3_shared::{ExecWhen, MAX_CLIENTS, MAX_GENTITIES, info};

/// `MAX_PATH` of ai_main.c.
const MAX_PATH: usize = 144;

/// ai_main.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `botstates[MAX_CLIENTS]` (see `ai_local` for the borrow rule).
    pub botstates: Vec<Option<Box<BotState>>>,
    /// `numbots`.
    pub numbots: i32,
    /// `floattime` (`FloatTime()`).
    pub floattime: f32,
    /// `regularupdate_time`.
    pub regularupdate_time: f32,
    pub bot_interbreed: bool,
    pub bot_interbreedmatchcount: i32,
    pub bot_thinktime: VmCvar,
    pub bot_memorydump: VmCvar,
    pub bot_saveroutingcache: VmCvar,
    pub bot_pause: VmCvar,
    pub bot_report: VmCvar,
    pub bot_testsolid: VmCvar,
    pub bot_testclusters: VmCvar,
    pub bot_developer: VmCvar,
    pub bot_interbreedchar: VmCvar,
    pub bot_interbreedbots: VmCvar,
    pub bot_interbreedcycle: VmCvar,
    pub bot_interbreedwrite: VmCvar,
    /// `BotAIStartFrame`'s `local_time`.
    local_time: i32,
    /// `BotAIStartFrame`'s `botlib_residual`.
    botlib_residual: i32,
    /// `BotAIStartFrame`'s `lastbotthink_time`.
    lastbotthink_time: i32,
}

/// `FloatTime()`.
#[inline]
pub fn float_time(g: &Game) -> f32 {
    g.ai_main.floattime
}

/// `botstates[client]` if that bot is set up (`botstates[i] &&
/// botstates[i]->inuse`).
fn botstate(g: &Game, client: usize) -> Option<&BotState> {
    g.ai_main.botstates.get(client)?.as_deref().filter(|bs| bs.inuse)
}

/// `BotAI_Print`. `PRT_EXIT` is `G_Error` in C: the error is returned.
pub fn bot_ai_print(imp: &mut dyn GameImport, kind: i32, msg: &str) -> Q3Result<()> {
    match kind {
        PRT_MESSAGE => imp.print(msg),
        PRT_WARNING => imp.print(&format!("^3Warning: {msg}")),
        PRT_ERROR => imp.print(&format!("^1Error: {msg}")),
        PRT_FATAL => imp.print(&format!("^1Fatal: {msg}")),
        PRT_EXIT => return Err(imp.error(&format!("^1Exit: {msg}"))),
        _ => imp.print("unknown print type\n"),
    }
    Ok(())
}

/// `BotAI_Print` for the non-exit print types.
pub fn bot_print(imp: &mut dyn GameImport, kind: i32, msg: &str) {
    let _ = bot_ai_print(imp, kind, msg);
}

/// `BotAI_GetClientState`: `None` if the entity isn't an in-use client.
pub fn bot_ai_get_client_state(g: &Game, imp: &dyn GameImport, client_num: usize) -> Option<PlayerState> {
    let ent = g.ents.get(client_num)?;
    if !ent.inuse || ent.client.is_none() {
        return None;
    }
    Some(*imp.player_state(client_num))
}

/// `BotAI_GetEntityState`: the entity state, zeroed (and `false`) if the
/// entity is not in use, not linked or not sent to clients.
pub fn bot_ai_get_entity_state(g: &Game, imp: &dyn GameImport, entity_num: usize) -> (bool, EntityState) {
    let e = imp.gentity(entity_num);
    if !g.ents[entity_num].inuse || e.r.linked == 0 || e.r.sv_flags & SVF_NOCLIENT != 0 {
        return (false, EntityState::default());
    }
    (true, e.s)
}

/// `BotAI_GetSnapshotEntity`: the next sequence number (-1 at the end)
/// and the entity state.
pub fn bot_ai_get_snapshot_entity(
    g: &Game,
    imp: &mut dyn GameImport,
    client_num: usize,
    sequence: i32,
) -> (i32, EntityState) {
    let ent_num = imp.bot_get_snapshot_entity(client_num, sequence);
    if ent_num == -1 {
        return (-1, EntityState::default());
    }
    let (_, state) = bot_ai_get_entity_state(g, imp, ent_num as usize);
    (sequence + 1, state)
}

/// `BotAI_BotInitialChat`: up to `MAX_MATCHVARIABLES` (8) variables.
pub fn bot_ai_bot_initial_chat(g: &Game, imp: &mut dyn GameImport, bs: &BotState, kind: &str, vars: &[&str]) {
    let mut v: [Option<&str>; 8] = [None; 8];
    for (slot, var) in v.iter_mut().zip(vars) {
        *slot = Some(var);
    }
    let mcontext = bot_synonym_context(g, bs);
    imp.bot_initial_chat(bs.cs, kind, mcontext, &v);
}

/// `BotTestAAS`.
pub fn bot_test_aas(g: &mut Game, imp: &mut dyn GameImport, origin: Vec3) {
    imp.cvar_update(&mut g.ai_main.bot_testsolid);
    imp.cvar_update(&mut g.ai_main.bot_testclusters);
    if g.ai_main.bot_testsolid.integer != 0 {
        if !imp.aas_initialized() {
            return;
        }
        let areanum = bot_point_area_num(imp, origin);
        // ioq3 fix: "empty" (retail prints "emtpy").
        if areanum != 0 {
            bot_print(imp, PRT_MESSAGE, "\rempty area");
        } else {
            bot_print(imp, PRT_MESSAGE, "\r^1SOLID area");
        }
    } else if g.ai_main.bot_testclusters.integer != 0 {
        if !imp.aas_initialized() {
            return;
        }
        let areanum = bot_point_area_num(imp, origin);
        if areanum == 0 {
            bot_print(imp, PRT_MESSAGE, "\r^1Solid!                              ");
        } else {
            let cluster = imp.aas_area_info(areanum).map_or(0, |i| i.cluster);
            bot_print(imp, PRT_MESSAGE, &format!("\rarea {areanum}, cluster {cluster}       "));
        }
    }
}

/// The goal description shared by `BotReportStatus` and
/// `BotSetInfoConfigString` (their `switch(bs->ltgtype)`); `None` for the
/// default case, which differs between the two.
fn ltg_action(imp: &mut dyn GameImport, bs: &BotState) -> Option<String> {
    Some(match bs.ltgtype {
        LTG_TEAMHELP => format!("helping {}", easy_client_name(imp, bs.teammate, MAX_MESSAGE_SIZE)),
        LTG_TEAMACCOMPANY => format!("accompanying {}", easy_client_name(imp, bs.teammate, MAX_MESSAGE_SIZE)),
        LTG_DEFENDKEYAREA => format!(
            "defending {}",
            imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default()
        ),
        LTG_GETITEM => format!(
            "getting item {}",
            imp.bot_goal_name(bs.teamgoal.number, MAX_MESSAGE_SIZE).unwrap_or_default()
        ),
        LTG_KILL => format!("killing {}", client_name(imp, bs.teamgoal.entitynum, MAX_MESSAGE_SIZE)),
        LTG_CAMP | LTG_CAMPORDER => "camping".into(),
        LTG_PATROL => "patrolling".into(),
        LTG_GETFLAG => "capturing flag".into(),
        LTG_RUSHBASE => "rushing base".into(),
        LTG_RETURNFLAG => "returning flag".into(),
        LTG_ATTACKENEMYBASE => "attacking the enemy base".into(),
        LTG_HARVEST => "harvesting".into(),
        _ => return None,
    })
}

/// `BotReportStatus`.
pub fn bot_report_status(g: &Game, imp: &mut dyn GameImport, bs: &BotState) {
    let netname = client_name(imp, bs.client, MAX_MESSAGE_SIZE);
    let leader = if q3_shared::strings::eq_nocase(&netname, &bs.teamleader) { "L" } else { " " };
    let mut flagstatus = "  ";
    if g.ai_dmq3.gametype == GT_CTF && bot_ctf_carrying_flag(g, bs) != CTF_FLAG_NONE {
        flagstatus = if bot_team(g, bs) == TEAM_RED { "^1F " } else { "^4F " };
    }
    let action = ltg_action(imp, bs).unwrap_or_else(|| "roaming".into());
    bot_print(imp, PRT_MESSAGE, &format!("{netname:<20}{leader}{flagstatus}: {action}\n"));
}

/// `BotTeamplayReport`.
pub fn bot_teamplay_report(g: &Game, imp: &mut dyn GameImport) {
    for (team, title) in [(TEAM_RED, "^1RED\n"), (TEAM_BLUE, "^4BLUE\n")] {
        bot_print(imp, PRT_MESSAGE, title);
        // ioq3 fix: loop over level.maxclients.
        for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
            let Some(bs) = botstate(g, i) else { continue };
            let buf = imp.get_configstring(CS_PLAYERS + i);
            // if no config string or no name
            if buf.is_empty() || info::value_for_key(&buf, "n").is_empty() {
                continue;
            }
            if q3_shared::strings::atoi(info::value_for_key(&buf, "t")) == team {
                bot_report_status(g, imp, bs);
            }
        }
    }
}

/// `BotSetInfoConfigString`.
pub fn bot_set_info_config_string(g: &Game, imp: &mut dyn GameImport, bs: &BotState) {
    let netname = client_name(imp, bs.client, MAX_MESSAGE_SIZE);
    let leader = if q3_shared::strings::eq_nocase(&netname, &bs.teamleader) { "L" } else { " " };
    let mut carrying = "  ";
    if g.ai_dmq3.gametype == GT_CTF && bot_ctf_carrying_flag(g, bs) != CTF_FLAG_NONE {
        carrying = "F ";
    }
    let action = ltg_action(imp, bs).unwrap_or_else(|| {
        let goal = imp.bot_get_top_goal(bs.gs).unwrap_or_default();
        format!(
            "roaming {}",
            imp.bot_goal_name(goal.number, MAX_MESSAGE_SIZE).unwrap_or_default()
        )
    });
    let action = q3_shared::strings::truncate(&action, MAX_MESSAGE_SIZE - 1);
    imp.set_configstring(
        CS_BOTINFO + bs.client as usize,
        &format!("l\\{leader}\\c\\{carrying}\\a\\{action}"),
    );
}

/// `BotUpdateInfoConfigStrings`.
pub fn bot_update_info_config_strings(g: &Game, imp: &mut dyn GameImport) {
    // ioq3 fix: loop over level.maxclients.
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        let Some(bs) = botstate(g, i) else { continue };
        let buf = imp.get_configstring(CS_PLAYERS + i);
        // if no config string or no name
        if buf.is_empty() || info::value_for_key(&buf, "n").is_empty() {
            continue;
        }
        bot_set_info_config_string(g, imp, bs);
    }
}

/// `BotInterbreedBots`.
pub fn bot_interbreed_bots(g: &mut Game, imp: &mut dyn GameImport) {
    // get rankings for all the bots
    let ranks: Vec<f32> = (0..MAX_CLIENTS)
        .map(|i| botstate(g, i).map_or(-1.0, |bs| (bs.num_kills * 2 - bs.num_deaths) as f32))
        .collect();
    if let Some((parent1, parent2, child)) = imp.genetic_parents_and_child_selection(&ranks) {
        let gs = |i: i32| botstate(g, i as usize).map_or(0, |bs| bs.gs);
        let (p1, p2, c) = (gs(parent1), gs(parent2), gs(child));
        imp.bot_interbreed_goal_fuzzy_logic(p1, p2, c);
        imp.bot_mutate_goal_fuzzy_logic(c, 1.0);
    }
    // reset the kills and deaths
    for bs in g.ai_main.botstates.iter_mut().flatten().filter(|bs| bs.inuse) {
        bs.num_kills = 0;
        bs.num_deaths = 0;
    }
}

/// `BotWriteInterbreeded`.
pub fn bot_write_interbreeded(g: &Game, imp: &mut dyn GameImport, filename: &str) {
    let mut bestrank = 0.0;
    let mut bestbot = None;
    // get the best bot
    for i in 0..MAX_CLIENTS {
        let rank = botstate(g, i).map_or(-1.0, |bs| (bs.num_kills * 2 - bs.num_deaths) as f32);
        if rank > bestrank {
            bestrank = rank;
            bestbot = Some(i);
        }
    }
    if let Some(gs) = bestbot.and_then(|i| botstate(g, i)).map(|bs| bs.gs) {
        // write out the new goal fuzzy logic
        imp.bot_save_goal_fuzzy_logic(gs, filename);
    }
}

/// `BotInterbreedEndMatch`.
pub fn bot_interbreed_end_match(g: &mut Game, imp: &mut dyn GameImport) {
    if !g.ai_main.bot_interbreed {
        return;
    }
    g.ai_main.bot_interbreedmatchcount += 1;
    if g.ai_main.bot_interbreedmatchcount >= g.ai_main.bot_interbreedcycle.integer {
        g.ai_main.bot_interbreedmatchcount = 0;
        imp.cvar_update(&mut g.ai_main.bot_interbreedwrite);
        if !g.ai_main.bot_interbreedwrite.string.is_empty() {
            let file = g.ai_main.bot_interbreedwrite.string.clone();
            bot_write_interbreeded(g, imp, &file);
            imp.cvar_set("bot_interbreedwrite", "");
        }
        bot_interbreed_bots(g, imp);
    }
}

/// `BotInterbreeding`.
pub fn bot_interbreeding(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    imp.cvar_update(&mut g.ai_main.bot_interbreedchar);
    if g.ai_main.bot_interbreedchar.string.is_empty() {
        return Ok(());
    }
    // make sure we are in tournament mode
    if g.ai_dmq3.gametype != GT_TOURNAMENT {
        imp.cvar_set("g_gametype", &GT_TOURNAMENT.to_string());
        return crate::main::exit_level(g, imp);
    }
    // shutdown all the bots
    for i in 0..MAX_CLIENTS {
        if let Some(client) = botstate(g, i).map(|bs| bs.client) {
            bot_ai_shutdown_client(g, imp, client as usize, false)?;
        }
    }
    // make sure all item weight configs are reloaded and Not shared
    imp.bot_lib_var_set("bot_reloadcharacters", "1");
    // add a number of bots using the desired bot character
    let name = g.ai_main.bot_interbreedchar.string.clone();
    for i in 0..g.ai_main.bot_interbreedbots.integer {
        imp.send_console_command(ExecWhen::Insert, &format!("addbot {name} 4 free {} {name}{i}\n", i * 50));
    }
    imp.cvar_set("bot_interbreedchar", "");
    g.ai_main.bot_interbreed = true;
    Ok(())
}

/// `BotEntityInfo`.
pub fn bot_entity_info(imp: &mut dyn GameImport, entnum: i32) -> q3_botlib::aas::AasEntityInfo {
    imp.aas_entity_info(entnum)
}

/// `NumBots`.
pub fn num_bots(g: &Game) -> i32 {
    g.ai_main.numbots
}

/// `BotTeamLeader`: true if the bot's team leader is a bot.
pub fn bot_team_leader(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    let leader = client_from_name(g, imp, &bs.teamleader);
    if leader < 0 {
        return false;
    }
    botstate(g, leader as usize).is_some()
}

/// `AngleDifference`.
pub fn angle_difference(ang1: f32, ang2: f32) -> f32 {
    let mut diff = ang1 - ang2;
    if ang1 > ang2 {
        if diff > 180.0 {
            diff -= 360.0;
        }
    } else if diff < -180.0 {
        diff += 360.0;
    }
    diff
}

/// `BotChangeViewAngle`.
pub fn bot_change_view_angle(angle: f32, ideal_angle: f32, speed: f32) -> f32 {
    let angle = angle_mod_vm(angle);
    let ideal_angle = angle_mod_vm(ideal_angle);
    if angle == ideal_angle {
        return angle;
    }
    let mut mv = ideal_angle - angle;
    if ideal_angle > angle {
        if mv > 180.0 {
            mv -= 360.0;
        }
    } else if mv < -180.0 {
        mv += 360.0;
    }
    mv = mv.clamp(-speed, speed);
    angle_mod_vm(angle + mv)
}

/// `BotChangeViewAngles`.
pub fn bot_change_view_angles(g: &Game, imp: &mut dyn GameImport, bs: &mut BotState, thinktime: f32) {
    if bs.ideal_viewangles[PITCH] > 180.0 {
        bs.ideal_viewangles[PITCH] -= 360.0;
    }
    let (factor, mut maxchange) = if bs.enemy >= 0 {
        (
            imp.characteristic_bfloat(bs.character, CHARACTERISTIC_VIEW_FACTOR, 0.01, 1.0),
            imp.characteristic_bfloat(bs.character, CHARACTERISTIC_VIEW_MAXCHANGE, 1.0, 1800.0),
        )
    } else {
        (0.05, 360.0)
    };
    if maxchange < 240.0 {
        maxchange = 240.0;
    }
    maxchange *= thinktime;
    for i in 0..2 {
        if g.ai_dmq3.bot_challenge.integer != 0 {
            // smooth slowdown view model
            // ioq3 fix: fabs (retail truncates with the integer abs).
            let diff = angle_difference(bs.viewangles[i], bs.ideal_viewangles[i]).abs();
            let anglespeed = (diff * factor).min(maxchange);
            bs.viewangles[i] = bot_change_view_angle(bs.viewangles[i], bs.ideal_viewangles[i], anglespeed);
        } else {
            // over reaction view model
            bs.viewangles[i] = angle_mod_vm(bs.viewangles[i]);
            bs.ideal_viewangles[i] = angle_mod_vm(bs.ideal_viewangles[i]);
            let diff = angle_difference(bs.viewangles[i], bs.ideal_viewangles[i]);
            let disired_speed = diff * factor;
            bs.viewanglespeed[i] += bs.viewanglespeed[i] - disired_speed;
            if bs.viewanglespeed[i] > 180.0 {
                bs.viewanglespeed[i] = maxchange;
            }
            if bs.viewanglespeed[i] < -180.0 {
                bs.viewanglespeed[i] = -maxchange;
            }
            let anglespeed = bs.viewanglespeed[i].clamp(-maxchange, maxchange);
            bs.viewangles[i] += anglespeed;
            bs.viewangles[i] = angle_mod_vm(bs.viewangles[i]);
            // demping
            bs.viewanglespeed[i] *= 0.45 * (1.0 - factor);
        }
    }
    if bs.viewangles[PITCH] > 180.0 {
        bs.viewangles[PITCH] -= 360.0;
    }
    // elementary action: view
    imp.ea_view(bs.client, bs.viewangles);
}

/// `BotInputToUserCommand`.
///
/// ioq3 fix: the movement direction is scaled so its largest component
/// gets the full speed, and the keyboard movement flags set (rather than
/// add to) the move values; `fabs` instead of the integer `abs` for the
/// up move. `retail` keeps the retail QVM's movement (`Game::retail_rules`).
pub fn bot_input_to_user_command(bi: &mut BotInput, delta_angles: [i32; 3], time: i32, retail: bool) -> UserCmd {
    // clear the whole structure
    let mut ucmd = UserCmd {
        server_time: time,
        ..Default::default()
    };
    if bi.actionflags & ACTION_DELAYEDJUMP != 0 {
        bi.actionflags |= ACTION_JUMP;
        bi.actionflags &= !ACTION_DELAYEDJUMP;
    }
    // set the buttons
    if bi.actionflags & ACTION_RESPAWN != 0 {
        ucmd.buttons = BUTTON_ATTACK;
    }
    for (action, button) in [
        (ACTION_ATTACK, BUTTON_ATTACK),
        (ACTION_TALK, BUTTON_TALK),
        (ACTION_GESTURE, BUTTON_GESTURE),
        (ACTION_USE, BUTTON_USE_HOLDABLE),
        (ACTION_WALK, BUTTON_WALKING),
        (ACTION_AFFIRMATIVE, BUTTON_AFFIRMATIVE),
        (ACTION_NEGATIVE, BUTTON_NEGATIVE),
        (ACTION_GETFLAG, BUTTON_GETFLAG),
        (ACTION_GUARDBASE, BUTTON_GUARDBASE),
        (ACTION_PATROL, BUTTON_PATROL),
        (ACTION_FOLLOWME, BUTTON_FOLLOWME),
    ] {
        if bi.actionflags & action != 0 {
            ucmd.buttons |= button;
        }
    }
    ucmd.weapon = bi.weapon as u8;
    // set the view angles
    // NOTE: the ucmd->angles are the angles WITHOUT the delta angles
    for j in 0..3 {
        let temp = (angle_to_short(bi.viewangles[j]) - delta_angles[j]) as i16;
        ucmd.angles[j] = i32::from(temp);
    }
    // NOTE: movement is relative to the REAL view angles
    // get the horizontal forward and right vector
    // get the pitch in the range [-180, 180]
    let mut angles = Vec3::ZERO;
    angles[PITCH] = if bi.dir[2] != 0.0 { bi.viewangles[PITCH] } else { 0.0 };
    angles[YAW] = bi.viewangles[YAW];
    angles[ROLL] = 0.0;
    let (forward, right, _) = angle_vectors_vm(angles);
    // bot input speed is in the range [0, 400]
    bi.speed = bi.speed * 127.0 / 400.0;
    // set the view independent movement
    if retail {
        // retail: the products are truncated to signed chars and the
        // keyboard movement adds 127, wrapping around; the integer `abs`
        // of the up move only keeps a vertical look
        let to_char = |x: f32| x as i32 as i8;
        ucmd.forwardmove = to_char(forward.dot(bi.dir) * bi.speed);
        ucmd.rightmove = to_char(right.dot(bi.dir) * bi.speed);
        ucmd.upmove = to_char((forward[2] as i32).abs() as f32 * bi.dir[2] * bi.speed);
        let add = |m: i8, d: i32| (i32::from(m) + d) as i8;
        if bi.actionflags & ACTION_MOVEFORWARD != 0 {
            ucmd.forwardmove = add(ucmd.forwardmove, 127);
        }
        if bi.actionflags & ACTION_MOVEBACK != 0 {
            ucmd.forwardmove = add(ucmd.forwardmove, -127);
        }
        if bi.actionflags & ACTION_MOVELEFT != 0 {
            ucmd.rightmove = add(ucmd.rightmove, -127);
        }
        if bi.actionflags & ACTION_MOVERIGHT != 0 {
            ucmd.rightmove = add(ucmd.rightmove, 127);
        }
        if bi.actionflags & ACTION_JUMP != 0 {
            ucmd.upmove = add(ucmd.upmove, 127);
        }
        if bi.actionflags & ACTION_CROUCH != 0 {
            ucmd.upmove = add(ucmd.upmove, -127);
        }
        return ucmd;
    }
    let mut f = forward.dot(bi.dir);
    let mut r = right.dot(bi.dir);
    let mut u = forward[2].abs() * bi.dir[2];
    let m = f.abs().max(r.abs()).max(u.abs());
    if m > 0.0 {
        f *= bi.speed / m;
        r *= bi.speed / m;
        u *= bi.speed / m;
    }
    ucmd.forwardmove = f as i8;
    ucmd.rightmove = r as i8;
    ucmd.upmove = u as i8;
    // normal keyboard movement
    if bi.actionflags & ACTION_MOVEFORWARD != 0 {
        ucmd.forwardmove = 127;
    }
    if bi.actionflags & ACTION_MOVEBACK != 0 {
        ucmd.forwardmove = -127;
    }
    if bi.actionflags & ACTION_MOVELEFT != 0 {
        ucmd.rightmove = -127;
    }
    if bi.actionflags & ACTION_MOVERIGHT != 0 {
        ucmd.rightmove = 127;
    }
    // jump/moveup
    if bi.actionflags & ACTION_JUMP != 0 {
        ucmd.upmove = 127;
    }
    // crouch/movedown
    if bi.actionflags & ACTION_CROUCH != 0 {
        ucmd.upmove = -127;
    }
    ucmd
}

/// `BotUpdateInput`.
pub fn bot_update_input(g: &Game, imp: &mut dyn GameImport, bs: &mut BotState, time: i32, elapsed_time: i32) {
    // add the delta angles to the bot's current view angles
    for j in 0..3 {
        bs.viewangles[j] = angle_mod_vm(bs.viewangles[j] + short_to_angle(bs.cur_ps.delta_angles[j]));
    }
    // change the bot view angles
    bot_change_view_angles(g, imp, bs, elapsed_time as f32 / 1000.0);
    // retrieve the bot input
    let mut bi = imp.ea_get_input(bs.client, time as f32 / 1000.0);
    // respawn hack
    if bi.actionflags & ACTION_RESPAWN != 0 && bs.lastucmd.buttons & BUTTON_ATTACK != 0 {
        bi.actionflags &= !(ACTION_RESPAWN | ACTION_ATTACK);
    }
    // convert the bot input to a usercmd
    bs.lastucmd = bot_input_to_user_command(&mut bi, bs.cur_ps.delta_angles, time, g.retail_rules);
    // subtract the delta angles
    for j in 0..3 {
        bs.viewangles[j] = angle_mod_vm(bs.viewangles[j] - short_to_angle(bs.cur_ps.delta_angles[j]));
    }
}

/// `BotAIRegularUpdate`.
pub fn bot_ai_regular_update(g: &mut Game, imp: &mut dyn GameImport) {
    if g.ai_main.regularupdate_time < float_time(g) {
        imp.bot_update_entity_items();
        g.ai_main.regularupdate_time = float_time(g) + 0.3;
    }
}

/// `RemoveColorEscapeSequences`: drops color codes and characters above
/// 0x7E.
pub fn remove_color_escape_sequences(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if q3_shared::strings::is_color_string(&chars[i..]) {
            i += 2;
            continue;
        }
        if chars[i] as u32 <= 0x7E {
            out.push(chars[i]);
        }
        i += 1;
    }
    out
}

/// `BotAI`: one think of bot `client`. The bot's state is taken out of
/// `botstates` while it thinks.
pub fn bot_ai(g: &mut Game, imp: &mut dyn GameImport, client: usize, thinktime: f32) -> Q3Result<bool> {
    imp.ea_reset_input(client as i32);
    let mut bs = match g.ai_main.botstates.get_mut(client).and_then(Option::take) {
        Some(bs) if bs.inuse => bs,
        other => {
            if let Some(bs) = other {
                g.ai_main.botstates[client] = Some(bs);
            }
            bot_ai_print(imp, PRT_FATAL, &format!("BotAI: client {client} is not setup\n"))?;
            return Ok(false);
        }
    };
    let result = bot_ai_think(g, imp, &mut bs, client, thinktime);
    g.ai_main.botstates[client] = Some(bs);
    result
}

/// The body of `BotAI` once the state is found.
fn bot_ai_think(
    g: &mut Game,
    imp: &mut dyn GameImport,
    bs: &mut BotState,
    client: usize,
    thinktime: f32,
) -> Q3Result<bool> {
    // retrieve the current client state
    // ioq3 fix: fail if there is no player state.
    let Some(ps) = bot_ai_get_client_state(g, imp, client) else {
        bot_ai_print(imp, PRT_FATAL, &format!("BotAI: failed to get player state for player {client}\n"))?;
        return Ok(false);
    };
    bs.cur_ps = ps;
    // retrieve any waiting server commands
    while let Some(buf) = imp.bot_get_server_command(client, 1024) {
        // have buf point to the command and args to the command arguments
        let Some((cmd, args)) = buf.split_once(' ') else { continue };
        // remove color espace sequences from the arguments
        let args = remove_color_escape_sequences(args);
        // remove first and last quote from the chat message
        let unquote = |s: &str| {
            let mut c = s.chars();
            c.next();
            c.next_back();
            c.as_str().to_string()
        };
        let eq = |s: &str| q3_shared::strings::eq_nocase(cmd, s);
        if eq("cp ") || eq("cs") || eq("scores") || eq("clientLevelShot") {
            // CenterPrintf / ConfigStringModified / FIXME: parse scores? / ignore
        } else if eq("print") {
            imp.bot_queue_console_message(bs.cs, CMS_NORMAL, &unquote(&args));
        } else if eq("chat") || eq("tchat") {
            imp.bot_queue_console_message(bs.cs, CMS_CHAT, &unquote(&args));
        }
    }
    // add the delta angles to the bot's current view angles
    for j in 0..3 {
        bs.viewangles[j] = angle_mod_vm(bs.viewangles[j] + short_to_angle(bs.cur_ps.delta_angles[j]));
    }
    // increase the local time of the bot
    bs.ltime += thinktime;
    bs.thinktime = thinktime;
    // origin of the bot
    bs.origin = bs.cur_ps.origin;
    // eye coordinates of the bot
    bs.eye = bs.cur_ps.origin;
    bs.eye[2] += bs.cur_ps.viewheight as f32;
    // get the area the bot is in
    bs.areanum = bot_point_area_num(imp, bs.origin);
    // the real AI
    bot_deathmatch_ai(g, imp, bs, thinktime)?;
    // set the weapon selection every AI frame
    imp.ea_select_weapon(bs.client, bs.weaponnum);
    // subtract the delta angles
    for j in 0..3 {
        bs.viewangles[j] = angle_mod_vm(bs.viewangles[j] - short_to_angle(bs.cur_ps.delta_angles[j]));
    }
    // everything was ok
    Ok(true)
}

/// `BotScheduleBotThink`.
pub fn bot_schedule_bot_think(g: &mut Game) {
    let thinktime = g.ai_main.bot_thinktime.integer;
    let numbots = g.ai_main.numbots;
    let mut botnum = 0;
    for bs in g.ai_main.botstates.iter_mut().flatten().filter(|bs| bs.inuse) {
        // initialize the bot think residual time
        bs.botthink_residual = if numbots != 0 { thinktime * botnum / numbots } else { 0 };
        botnum += 1;
    }
}

/// `BotWriteSessionData`.
///
/// ioq3 fix: `formation_dist` is saved too.
pub fn bot_write_session_data(imp: &mut dyn GameImport, bs: &BotState) {
    let t = &bs.lastgoal_teamgoal;
    let s = format!(
        "{} {} {} {} {} {} {} {} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6} {:.6}",
        bs.lastgoal_decisionmaker,
        bs.lastgoal_ltgtype,
        bs.lastgoal_teammate,
        t.areanum,
        t.entitynum,
        t.flags,
        t.iteminfo,
        t.number,
        t.origin[0],
        t.origin[1],
        t.origin[2],
        t.mins[0],
        t.mins[1],
        t.mins[2],
        t.maxs[0],
        t.maxs[1],
        t.maxs[2],
        bs.formation_dist,
    );
    imp.cvar_set(&format!("botsession{}", bs.client), &s);
}

/// `BotReadSessionData` (`sscanf` stops at the first field that doesn't
/// parse; the rest keep their values).
///
/// ioq3 fix: `formation_dist` is read too.
pub fn bot_read_session_data(imp: &mut dyn GameImport, bs: &mut BotState) {
    let s = imp.cvar_variable_string(&format!("botsession{}", bs.client));
    let mut it = s.split_whitespace();
    let t = &mut bs.lastgoal_teamgoal;
    for v in [
        &mut bs.lastgoal_decisionmaker,
        &mut bs.lastgoal_ltgtype,
        &mut bs.lastgoal_teammate,
        &mut t.areanum,
        &mut t.entitynum,
        &mut t.flags,
        &mut t.iteminfo,
        &mut t.number,
    ] {
        match it.next().and_then(|t| t.parse().ok()) {
            Some(x) => *v = x,
            None => return,
        }
    }
    let [o0, o1, o2] = &mut t.origin.0;
    let [n0, n1, n2] = &mut t.mins.0;
    let [x0, x1, x2] = &mut t.maxs.0;
    for v in [o0, o1, o2, n0, n1, n2, x0, x1, x2, &mut bs.formation_dist] {
        match it.next().and_then(|t| t.parse().ok()) {
            Some(x) => *v = x,
            None => return,
        }
    }
}

/// `BotAISetupClient`.
pub fn bot_ai_setup_client(
    g: &mut Game,
    imp: &mut dyn GameImport,
    client: usize,
    settings: &BotSettings,
    restart: bool,
) -> Q3Result<bool> {
    if g.ai_main.botstates.len() < MAX_CLIENTS {
        g.ai_main.botstates.resize_with(MAX_CLIENTS, || None);
    }
    let bs = g.ai_main.botstates[client].get_or_insert_with(Box::default);
    if bs.inuse {
        bot_ai_print(imp, PRT_FATAL, &format!("BotAISetupClient: client {client} already setup\n"))?;
        return Ok(false);
    }
    if !imp.aas_initialized() {
        bot_ai_print(imp, PRT_FATAL, "AAS not initialized\n")?;
        return Ok(false);
    }
    // load the bot character
    let character = imp.bot_load_character(&settings.characterfile, settings.skill);
    if character == 0 {
        bot_ai_print(
            imp,
            PRT_FATAL,
            &format!("couldn't load skill {:.6} from {}\n", settings.skill, settings.characterfile),
        )?;
        return Ok(false);
    }
    let bs = g.ai_main.botstates[client].as_deref_mut().expect("allocated above");
    bs.character = character;
    // copy the settings
    bs.settings = settings.clone();
    // allocate a goal state
    bs.gs = imp.bot_alloc_goal_state(client as i32);
    // load the item weights
    let filename = imp
        .characteristic_string(bs.character, CHARACTERISTIC_ITEMWEIGHTS, MAX_PATH)
        .unwrap_or_default();
    if imp.bot_load_item_weights(bs.gs, &filename) != BLERR_NOERROR {
        imp.bot_free_goal_state(bs.gs);
        return Ok(false);
    }
    // allocate a weapon state
    bs.ws = imp.bot_alloc_weapon_state();
    // load the weapon weights
    let filename = imp
        .characteristic_string(bs.character, CHARACTERISTIC_WEAPONWEIGHTS, MAX_PATH)
        .unwrap_or_default();
    if imp.bot_load_weapon_weights(bs.ws, &filename) != BLERR_NOERROR {
        imp.bot_free_goal_state(bs.gs);
        imp.bot_free_weapon_state(bs.ws);
        return Ok(false);
    }
    // allocate a chat state
    bs.cs = imp.bot_alloc_chat_state();
    // load the chat file
    let filename = imp
        .characteristic_string(bs.character, CHARACTERISTIC_CHAT_FILE, MAX_PATH)
        .unwrap_or_default();
    let name = imp
        .characteristic_string(bs.character, CHARACTERISTIC_CHAT_NAME, MAX_PATH)
        .unwrap_or_default();
    if imp.bot_load_chat_file(bs.cs, &filename, &name) != BLERR_NOERROR {
        imp.bot_free_chat_state(bs.cs);
        imp.bot_free_goal_state(bs.gs);
        imp.bot_free_weapon_state(bs.ws);
        return Ok(false);
    }
    // get the gender characteristic
    let gender = imp
        .characteristic_string(bs.character, CHARACTERISTIC_GENDER, MAX_PATH)
        .unwrap_or_default();
    // set the chat gender
    match gender.chars().next() {
        Some('f' | 'F') => imp.bot_set_chat_gender(bs.cs, CHAT_GENDERFEMALE),
        Some('m' | 'M') => imp.bot_set_chat_gender(bs.cs, CHAT_GENDERMALE),
        _ => imp.bot_set_chat_gender(bs.cs, CHAT_GENDERLESS),
    }
    bs.inuse = true;
    bs.client = client as i32;
    bs.entitynum = client as i32;
    bs.setupcount = 4;
    bs.entergame_time = g.ai_main.floattime;
    bs.ms = imp.bot_alloc_move_state();
    bs.walker = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_WALKER, 0.0, 1.0);
    g.ai_main.numbots += 1;

    if imp.cvar_variable_integer_value("bot_testichat") != 0 {
        imp.bot_lib_var_set("bot_testichat", "1");
        let mut bs = g.ai_main.botstates[client].take().expect("set up above");
        crate::ai_chat::bot_chat_test(g, imp, &mut bs);
        g.ai_main.botstates[client] = Some(bs);
    }
    // NOTE: reschedule the bot thinking
    bot_schedule_bot_think(g);
    let bs = g.ai_main.botstates[client].as_deref_mut().expect("set up above");
    // if interbreeding start with a mutation
    if g.ai_main.bot_interbreed {
        imp.bot_mutate_goal_fuzzy_logic(bs.gs, 1.0);
    }
    // if we kept the bot client
    if restart {
        bot_read_session_data(imp, bs);
    }
    // bot has been setup succesfully
    Ok(true)
}

/// `BotAIShutdownClient`.
pub fn bot_ai_shutdown_client(g: &mut Game, imp: &mut dyn GameImport, client: usize, restart: bool) -> Q3Result<bool> {
    let mut bs = match g.ai_main.botstates.get_mut(client).and_then(Option::take) {
        Some(bs) if bs.inuse => bs,
        other => {
            if let Some(bs) = other {
                g.ai_main.botstates[client] = Some(bs);
            }
            return Ok(false);
        }
    };
    if restart {
        bot_write_session_data(imp, &bs);
    }
    if crate::ai_chat::bot_chat_exit_game(g, imp, &mut bs) {
        imp.bot_enter_chat(bs.cs, bs.client, CHAT_ALL);
    }
    imp.bot_free_move_state(bs.ms);
    // free the goal state
    imp.bot_free_goal_state(bs.gs);
    // free the chat file
    imp.bot_free_chat_state(bs.cs);
    // free the weapon weights
    imp.bot_free_weapon_state(bs.ws);
    // free the bot character
    imp.bot_free_character(bs.character);
    bot_free_waypoints(g, &mut bs.checkpoints);
    bot_free_waypoints(g, &mut bs.patrolpoints);
    // clear activate goal stack
    bot_clear_activate_goal_stack(g, imp, &mut bs);
    // clear the bot state (inuse false)
    *bs = BotState::default();
    g.ai_main.botstates[client] = Some(bs);
    // there's one bot less
    g.ai_main.numbots -= 1;
    // everything went ok
    Ok(true)
}

/// `BotResetState`: called when a bot enters the intermission or observer
/// mode and when the level is changed.
pub fn bot_reset_state(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    // save some things that should not be reset here
    let settings = std::mem::take(&mut bs.settings);
    let ps = bs.cur_ps;
    let inuse = bs.inuse;
    let client = bs.client;
    let entitynum = bs.entitynum;
    let character = bs.character;
    let (movestate, goalstate, chatstate, weaponstate) = (bs.ms, bs.gs, bs.cs, bs.ws);
    let entergame_time = bs.entergame_time;
    // free checkpoints and patrol points
    bot_free_waypoints(g, &mut bs.checkpoints);
    bot_free_waypoints(g, &mut bs.patrolpoints);
    // reset the whole state
    *bs = BotState::default();
    // copy back some state stuff that should not be reset
    bs.ms = movestate;
    bs.gs = goalstate;
    bs.cs = chatstate;
    bs.ws = weaponstate;
    bs.cur_ps = ps;
    bs.settings = settings;
    bs.inuse = inuse;
    bs.client = client;
    bs.entitynum = entitynum;
    bs.character = character;
    bs.entergame_time = entergame_time;
    // reset several states
    if bs.ms != 0 {
        imp.bot_reset_move_state(bs.ms);
    }
    if bs.gs != 0 {
        imp.bot_reset_goal_state(bs.gs);
    }
    if bs.ws != 0 {
        imp.bot_reset_weapon_state(bs.ws);
    }
    if bs.gs != 0 {
        imp.bot_reset_avoid_goals(bs.gs);
    }
    if bs.ms != 0 {
        imp.bot_reset_avoid_reach(bs.ms);
    }
}

/// `BotAILoadMap`.
pub fn bot_ai_load_map(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<bool> {
    if !restart {
        let mut mapname = VmCvar::default();
        imp.cvar_register(Some(&mut mapname), "mapname", "", SERVERINFO | ROM);
        imp.bot_lib_load_map(Some(&mapname.string));
    }
    for i in 0..g.ai_main.botstates.len() {
        let Some(mut bs) = g.ai_main.botstates[i].take() else { continue };
        if bs.inuse {
            bot_reset_state(g, imp, &mut bs);
            bs.setupcount = 4;
        }
        g.ai_main.botstates[i] = Some(bs);
    }
    bot_setup_deathmatch_ai(g, imp);
    Ok(true)
}

/// The `bot_entitystate_t` of entity `i` for `BotAIStartFrame`, `None`
/// for entities the botlib should forget.
fn bot_entity_state(g: &Game, imp: &dyn GameImport, i: usize) -> Option<BotEntityState> {
    let e = imp.gentity(i);
    if !g.ents[i].inuse || e.r.linked == 0 || e.r.sv_flags & SVF_NOCLIENT != 0 {
        return None;
    }
    // do not update missiles
    if e.s.e_type == ET_MISSILE && e.s.weapon != WP_GRAPPLING_HOOK {
        return None;
    }
    // do not update event only entities
    if e.s.e_type > ET_EVENTS {
        return None;
    }
    Some(BotEntityState {
        origin: e.r.current_origin,
        angles: if i < MAX_CLIENTS { e.s.apos.tr_base } else { e.r.current_angles },
        old_origin: e.s.origin2,
        mins: e.r.mins,
        maxs: e.r.maxs,
        kind: e.s.e_type,
        flags: e.s.e_flags,
        solid: if e.r.bmodel != 0 { SOLID_BSP } else { SOLID_BBOX },
        groundent: e.s.ground_entity_num,
        modelindex: e.s.modelindex,
        modelindex2: e.s.modelindex2,
        frame: e.s.frame,
        event: e.s.event,
        event_parm: e.s.event_parm,
        powerups: e.s.powerups,
        legs_anim: e.s.legs_anim,
        torso_anim: e.s.torso_anim,
        weapon: e.s.weapon,
    })
}

/// True if bot `i` is set up and its client connected.
fn bot_connected(g: &Game, i: usize) -> bool {
    botstate(g, i).is_some() && g.clients[i].pers.connected == ClientConnected::Connected
}

/// `BotAIStartFrame`.
pub fn bot_ai_start_frame(g: &mut Game, imp: &mut dyn GameImport, time: i32) -> Q3Result<bool> {
    crate::bot::g_check_bot_spawn(g, imp)?;

    {
        let dq = &mut g.ai_dmq3;
        imp.cvar_update(&mut dq.bot_rocketjump);
        imp.cvar_update(&mut dq.bot_grapple);
        imp.cvar_update(&mut dq.bot_fastchat);
        imp.cvar_update(&mut dq.bot_nochat);
        imp.cvar_update(&mut dq.bot_testrchat);
        let m = &mut g.ai_main;
        imp.cvar_update(&mut m.bot_thinktime);
        imp.cvar_update(&mut m.bot_memorydump);
        imp.cvar_update(&mut m.bot_saveroutingcache);
        imp.cvar_update(&mut m.bot_pause);
        imp.cvar_update(&mut m.bot_report);
    }

    if g.ai_main.bot_report.integer != 0 {
        bot_update_info_config_strings(g, imp);
    }

    if g.ai_main.bot_pause.integer != 0 {
        // execute bot user commands every frame
        for i in 0..MAX_CLIENTS.min(g.ai_main.botstates.len()) {
            if !bot_connected(g, i) {
                continue;
            }
            let bs = g.ai_main.botstates[i].as_deref_mut().expect("checked");
            bs.lastucmd.forwardmove = 0;
            bs.lastucmd.rightmove = 0;
            bs.lastucmd.upmove = 0;
            bs.lastucmd.buttons = 0;
            bs.lastucmd.server_time = time;
            let (client, cmd) = (bs.client as usize, bs.lastucmd);
            imp.bot_user_command(client, &cmd);
        }
        return Ok(true);
    }

    if g.ai_main.bot_memorydump.integer != 0 {
        imp.bot_lib_var_set("memorydump", "1");
        imp.cvar_set("bot_memorydump", "0");
    }
    if g.ai_main.bot_saveroutingcache.integer != 0 {
        imp.bot_lib_var_set("saveroutingcache", "1");
        imp.cvar_set("bot_saveroutingcache", "0");
    }
    // check if bot interbreeding is activated
    bot_interbreeding(g, imp)?;
    // cap the bot think time
    if g.ai_main.bot_thinktime.integer > 200 {
        imp.cvar_set("bot_thinktime", "200");
    }
    // if the bot think time changed we should reschedule the bots
    if g.ai_main.bot_thinktime.integer != g.ai_main.lastbotthink_time {
        g.ai_main.lastbotthink_time = g.ai_main.bot_thinktime.integer;
        bot_schedule_bot_think(g);
    }

    let elapsed_time = time - g.ai_main.local_time;
    g.ai_main.local_time = time;
    g.ai_main.botlib_residual += elapsed_time;
    let thinktime = elapsed_time.max(g.ai_main.bot_thinktime.integer);

    // update the bot library
    if g.ai_main.botlib_residual >= thinktime {
        g.ai_main.botlib_residual -= thinktime;
        imp.bot_lib_start_frame(time as f32 / 1000.0);
        if !imp.aas_initialized() {
            return Ok(false);
        }
        // update entities in the botlib
        for i in 0..MAX_GENTITIES {
            let state = bot_entity_state(g, imp, i);
            imp.bot_lib_update_entity(i as i32, state.as_ref());
        }
        bot_ai_regular_update(g, imp);
    }

    g.ai_main.floattime = imp.aas_time();

    // execute scheduled bot AI
    for i in 0..MAX_CLIENTS.min(g.ai_main.botstates.len()) {
        let Some(bs) = g.ai_main.botstates[i].as_deref_mut().filter(|bs| bs.inuse) else {
            continue;
        };
        bs.botthink_residual += elapsed_time;
        if bs.botthink_residual >= thinktime {
            bs.botthink_residual -= thinktime;
            if !imp.aas_initialized() {
                return Ok(false);
            }
            if g.clients[i].pers.connected == ClientConnected::Connected {
                bot_ai(g, imp, i, thinktime as f32 / 1000.0)?;
            }
        }
    }

    // execute bot user commands every frame
    for i in 0..MAX_CLIENTS.min(g.ai_main.botstates.len()) {
        if !bot_connected(g, i) {
            continue;
        }
        let mut bs = g.ai_main.botstates[i].take().expect("checked");
        bot_update_input(g, imp, &mut bs, time, elapsed_time);
        let (client, cmd) = (bs.client as usize, bs.lastucmd);
        g.ai_main.botstates[i] = Some(bs);
        imp.bot_user_command(client, &cmd);
    }
    Ok(true)
}

/// `BotInitLibrary`.
pub fn bot_init_library(g: &mut Game, imp: &mut dyn GameImport) -> i32 {
    // set the maxclients and maxentities library variables before calling BotSetupLibrary
    // ioq3 fix: maxclients from level.maxclients.
    imp.bot_lib_var_set("maxclients", &g.level.maxclients.to_string());
    imp.bot_lib_var_set("maxentities", &MAX_GENTITIES.to_string());
    let copy = |imp: &mut dyn GameImport, cvar: &str, var: &str| {
        let buf = imp.cvar_variable_string(cvar);
        if !buf.is_empty() {
            imp.bot_lib_var_set(var, &buf);
        }
    };
    // bsp checksum
    copy(imp, "sv_mapChecksum", "sv_mapChecksum");
    // maximum number of aas links
    copy(imp, "max_aaslinks", "max_aaslinks");
    // maximum number of items in a level
    copy(imp, "max_levelitems", "max_levelitems");
    // game type
    let mut buf = imp.cvar_variable_string("g_gametype");
    if buf.is_empty() {
        buf = "0".into();
    }
    imp.bot_lib_var_set("g_gametype", &buf);
    // bot developer mode and log file
    imp.bot_lib_var_set("bot_developer", &g.ai_main.bot_developer.string.clone());
    // ioq3 fix: the log file name comes from the logfile cvar (retail
    // passes the gametype string).
    let logfile = imp.cvar_variable_string("logfile");
    imp.bot_lib_var_set("log", &logfile);
    // no chatting
    // ioq3 fix: pass the bot_nochat value (retail always sets "0").
    copy(imp, "bot_nochat", "nochat");
    // visualize jump pads
    copy(imp, "bot_visualizejumppads", "bot_visualizejumppads");
    // forced clustering calculations
    copy(imp, "bot_forceclustering", "forceclustering");
    // forced reachability calculations
    copy(imp, "bot_forcereachability", "forcereachability");
    // force writing of AAS to file
    copy(imp, "bot_forcewrite", "forcewrite");
    // no AAS optimization
    copy(imp, "bot_aasoptimize", "aasoptimize");
    copy(imp, "bot_saveroutingcache", "saveroutingcache");
    // reload instead of cache bot character files
    let mut buf = imp.cvar_variable_string("bot_reloadcharacters");
    if buf.is_empty() {
        buf = "0".into();
    }
    imp.bot_lib_var_set("bot_reloadcharacters", &buf);
    // base directory
    copy(imp, "fs_basepath", "basedir");
    // game directory
    copy(imp, "fs_game", "gamedir");
    // cd directory (removed in ioq3; kept for retail compatibility)
    copy(imp, "fs_cdpath", "cddir");
    // setup the bot library
    imp.bot_lib_setup()
}

/// `BotAISetup`.
pub fn bot_ai_setup(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<bool> {
    let m = &mut g.ai_main;
    imp.cvar_register(Some(&mut m.bot_thinktime), "bot_thinktime", "100", CHEAT);
    imp.cvar_register(Some(&mut m.bot_memorydump), "bot_memorydump", "0", CHEAT);
    imp.cvar_register(Some(&mut m.bot_saveroutingcache), "bot_saveroutingcache", "0", CHEAT);
    imp.cvar_register(Some(&mut m.bot_pause), "bot_pause", "0", CHEAT);
    imp.cvar_register(Some(&mut m.bot_report), "bot_report", "0", CHEAT);
    imp.cvar_register(Some(&mut m.bot_testsolid), "bot_testsolid", "0", CHEAT);
    imp.cvar_register(Some(&mut m.bot_testclusters), "bot_testclusters", "0", CHEAT);
    imp.cvar_register(Some(&mut m.bot_developer), "bot_developer", "0", CHEAT);
    imp.cvar_register(Some(&mut m.bot_interbreedchar), "bot_interbreedchar", "", 0);
    imp.cvar_register(Some(&mut m.bot_interbreedbots), "bot_interbreedbots", "10", 0);
    imp.cvar_register(Some(&mut m.bot_interbreedcycle), "bot_interbreedcycle", "20", 0);
    imp.cvar_register(Some(&mut m.bot_interbreedwrite), "bot_interbreedwrite", "", 0);

    // if the game is restarted for a tournament
    if restart {
        return Ok(true);
    }
    // initialize the bot states
    g.ai_main.botstates = (0..MAX_CLIENTS).map(|_| None).collect();
    let errnum = bot_init_library(g, imp);
    Ok(errnum == BLERR_NOERROR)
}

/// `BotAIShutdown`.
pub fn bot_ai_shutdown(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<bool> {
    // if the game is restarted for a tournament
    if restart {
        // shutdown all the bots in the botlib
        for i in 0..g.ai_main.botstates.len() {
            if let Some(client) = botstate(g, i).map(|bs| bs.client) {
                bot_ai_shutdown_client(g, imp, client as usize, restart)?;
            }
        }
        // don't shutdown the bot library
    } else {
        imp.bot_lib_shutdown();
    }
    Ok(true)
}
