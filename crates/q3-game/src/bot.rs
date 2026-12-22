//! Bot and arena info files, adding / removing bots, `bot_minplayers` and
//! the delayed bot entry queue (port of `code/game/g_bot.c`).

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use q3_bg::*;
use q3_common::cvar::flags::{INIT, ROM, SERVERINFO};
use q3_common::fs::FsMode;
use q3_shared::game::SVF_BOT;
use q3_shared::info::{set_value_for_key, value_for_key};
use q3_shared::parse::Parser;
use q3_shared::strings::{S_COLOR_RED, S_COLOR_YELLOW, atof, atoi};
use q3_shared::{ExecWhen, MAX_CLIENTS};

use crate::game::Game;
use crate::local::{BotSettings, ClientConnected};
use crate::main::g_printf;
use crate::mem::g_alloc;
use crate::{GameImport, Q3Result, VmCvar};

/// `BOT_BEGIN_DELAY_BASE`, msec.
pub const BOT_BEGIN_DELAY_BASE: i32 = 2000;
/// `BOT_BEGIN_DELAY_INCREMENT`, msec.
pub const BOT_BEGIN_DELAY_INCREMENT: i32 = 1500;

/// `BOT_SPAWN_QUEUE_DEPTH`.
pub const BOT_SPAWN_QUEUE_DEPTH: usize = 16;

/// `botSpawnQueue_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BotSpawnQueue {
    pub client_num: i32,
    /// `level.time` to run `ClientBegin`; 0 = free slot.
    pub spawn_time: i32,
}

/// g_bot.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `g_botInfos[0..g_numBots]`.
    pub bot_infos: Vec<String>,
    /// `g_arenaInfos[0..g_numArenas]`.
    pub arena_infos: Vec<String>,
    /// `botSpawnQueue`.
    pub bot_spawn_queue: [BotSpawnQueue; BOT_SPAWN_QUEUE_DEPTH],
    /// `bot_minplayers`.
    pub bot_minplayers: VmCvar,
    /// `checkminimumplayers_time` of `G_CheckMinimumPlayers`.
    pub checkminimumplayers_time: i32,
}

/// `trap_Cvar_VariableValue` (g_bot.c's own, through
/// `trap_Cvar_VariableStringBuffer` into 128 bytes and `atof`).
pub fn trap_cvar_variable_value(imp: &mut dyn GameImport, var_name: &str) -> f32 {
    let buf = imp.cvar_variable_string(var_name);
    atof(q3_shared::strings::truncate(&buf, 127))
}

/// `G_ParseInfos`: parse `{ key value ... }` blocks into info strings,
/// at most `max`.
pub fn g_parse_infos(g: &mut Game, imp: &mut dyn GameImport, buf: &str, max: usize, infos: &mut Vec<String>) -> Q3Result<usize> {
    let mut p = Parser::new("", buf);
    let mut count = 0;
    loop {
        let token = p.parse();
        if token.is_empty() {
            break;
        }
        if token != "{" {
            imp.print("Missing { in info file\n");
            break;
        }

        if count == max {
            imp.print("Max infos exceeded\n");
            break;
        }

        let mut info = String::new();
        loop {
            let token = p.parse_ext(true);
            if token.is_empty() {
                imp.print("Unexpected end of info file\n");
                break;
            }
            if token == "}" {
                break;
            }
            let key = q3_shared::strings::truncate(token, q3_shared::MAX_TOKEN_CHARS - 1).to_owned();

            let mut token = p.parse_ext(false);
            if token.is_empty() {
                token = "<NULL>";
            }
            if set_value_for_key(&mut info, &key, token).is_err() {
                imp.print("Info string length exceeded\n");
            }
        }
        // NOTE: extra space for arena number
        let size = info.len() + "\\num\\".len() + MAX_ARENAS.to_string().len() + 1;
        g_alloc(g, imp, size as i32)?;
        infos.push(info);
        count += 1;
    }
    Ok(count)
}

/// Read a whole info file of at most `max_text - 1` bytes, the common part
/// of `G_LoadArenasFromFile` / `G_LoadBotsFromFile`.
fn read_info_file(imp: &mut dyn GameImport, filename: &str, max_text: usize) -> Option<String> {
    let (f, len) = imp.fs_fopen_file(filename, FsMode::Read);
    if f == 0 {
        imp.print(&format!("{S_COLOR_RED}file not found: {filename}\n"));
        return None;
    }
    if len < 0 || len as usize >= max_text {
        // ioq3 fix: newline at the end of the message
        imp.print(&format!(
            "{S_COLOR_RED}file too large: {filename} is {len}, max allowed is {max_text}\n"
        ));
        imp.fs_fclose_file(f);
        return None;
    }

    let mut buf = vec![0u8; len as usize];
    let n = imp.fs_read(&mut buf, f);
    buf.truncate(n);
    // buf[len] = 0: the text ends at the first NUL
    if let Some(z) = buf.iter().position(|&c| c == 0) {
        buf.truncate(z);
    }
    imp.fs_fclose_file(f);
    Some(q3_shared::latin1::decode(&buf))
}

/// `G_LoadArenasFromFile`.
fn g_load_arenas_from_file(g: &mut Game, imp: &mut dyn GameImport, filename: &str) -> Q3Result<()> {
    let Some(buf) = read_info_file(imp, filename, MAX_ARENAS_TEXT) else {
        return Ok(());
    };
    let mut infos = std::mem::take(&mut g.bot.arena_infos);
    let max = MAX_ARENAS - infos.len();
    let r = g_parse_infos(g, imp, &buf, max, &mut infos);
    g.bot.arena_infos = infos;
    r.map(|_| ())
}

/// `G_LoadArenas`.
fn g_load_arenas(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    g.bot.arena_infos.clear();

    let mut arenas_file = VmCvar::default();
    imp.cvar_register(Some(&mut arenas_file), "g_arenasFile", "", INIT | ROM);
    if !arenas_file.string.is_empty() {
        g_load_arenas_from_file(g, imp, &arenas_file.string)?;
    } else {
        g_load_arenas_from_file(g, imp, "scripts/arenas.txt")?;
    }

    // get all arenas from .arena files
    let dirlist = imp.fs_get_file_list("scripts", ".arena", 1024);
    for dir in dirlist {
        let filename = format!("scripts/{dir}");
        g_load_arenas_from_file(g, imp, &filename)?;
    }
    imp.print(&format!("{} arenas parsed\n", g.bot.arena_infos.len()));

    for (n, info) in g.bot.arena_infos.iter_mut().enumerate() {
        let _ = set_value_for_key(info, "num", &n.to_string());
    }
    Ok(())
}

/// `G_GetArenaInfoByMap`.
pub fn g_get_arena_info_by_map<'a>(g: &'a Game, map: &str) -> Option<&'a str> {
    g.bot
        .arena_infos
        .iter()
        .find(|info| value_for_key(info, "map").eq_ignore_ascii_case(map))
        .map(String::as_str)
}

/// `PlayerIntroSound`.
fn player_intro_sound(imp: &mut dyn GameImport, model_and_skin: &str) {
    let model = q3_shared::strings::truncate(model_and_skin, q3_shared::MAX_QPATH - 1);
    // ioq3 fix: strrchr (Q_strrchr is the same here)
    let (model, mut skin) = match model.rfind('/') {
        Some(i) => (&model[..i], &model[i + 1..]),
        None => (model, model),
    };

    if skin.eq_ignore_ascii_case("default") {
        skin = model;
    }

    imp.send_console_command(ExecWhen::Append, &format!("play sound/player/announce/{skin}.wav\n"));
}

/// `G_CountBotPlayersByName` (ioq3): connected and connecting (delayed)
/// bots named `name` (any name if `None`) on `team` (any team if -1).
pub fn g_count_bot_players_by_name(g: &Game, imp: &dyn GameImport, name: Option<&str>, team: i32) -> i32 {
    let mut num = 0;
    for i in 0..g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize {
        let cl = &g.clients[i];
        if cl.pers.connected == ClientConnected::Disconnected {
            continue;
        }
        if imp.gentity(i).r.sv_flags & SVF_BOT == 0 {
            continue;
        }
        if team >= 0 && cl.sess.session_team != team {
            continue;
        }
        if name.is_some_and(|n| !n.eq_ignore_ascii_case(&cl.pers.netname)) {
            continue;
        }
        num += 1;
    }
    num
}

/// `G_SelectRandomBotInfo` (ioq3): a random one of the least used bot
/// infos on `team` (whole server if -1), or -1.
pub fn g_select_random_bot_info(g: &mut Game, imp: &dyn GameImport, mut team: i32) -> i32 {
    // don't add duplicate bots to the server if there are less bots than
    // bot types
    if team != -1 && (g_count_bot_players_by_name(g, imp, None, -1) as usize) < g.bot.bot_infos.len() {
        team = -1;
    }

    let mut selection = Vec::new();
    let mut best_count = MAX_CLIENTS as i32;
    for (n, info) in g.bot.bot_infos.iter().enumerate() {
        let mut value = value_for_key(info, "funname");
        if value.is_empty() {
            value = value_for_key(info, "name");
        }
        let count = g_count_bot_players_by_name(g, imp, Some(value), team);

        if count < best_count {
            best_count = count;
            selection.clear();
        }
        if count == best_count {
            selection.push(n as i32);
            if selection.len() == MAX_BOTS {
                break;
            }
        }
    }

    if !selection.is_empty() {
        let num = (g.random() * (selection.len() - 1) as f32) as usize;
        return selection[num];
    }

    -1
}

/// `G_AddRandomBot`.
///
/// ioq3 fix: adds `addbot random`, which picks the least used bot when
/// the command runs (`G_SelectRandomBotInfo`), instead of a random bot
/// not yet on the team; the retail selection counted only fully connected
/// bots, so `bot_minplayers` could add the same bot repeatedly.
pub fn g_add_random_bot(_g: &mut Game, imp: &mut dyn GameImport, team: i32) {
    let skill = trap_cvar_variable_value(imp, "g_spSkill");
    let teamstr = if team == TEAM_RED {
        "red"
    } else if team == TEAM_BLUE {
        "blue"
    } else {
        "free"
    };
    imp.send_console_command(ExecWhen::Insert, &format!("addbot random {skill:.6} {teamstr} 0\n"));
}

/// `G_RemoveRandomBot`.
///
/// ioq3 fixes: checks the client's own entity (not `ps.clientNum`, which
/// is the followed client for spectators) and kicks by slot number
/// (`clientkick`), which works for names with spaces or colors.
pub fn g_remove_random_bot(g: &mut Game, imp: &mut dyn GameImport, team: i32) -> bool {
    for i in 0..g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize {
        let cl = &g.clients[i];
        if cl.pers.connected != ClientConnected::Connected {
            continue;
        }
        if imp.gentity(i).r.sv_flags & SVF_BOT == 0 {
            continue;
        }
        if team >= 0 && cl.sess.session_team != team {
            continue;
        }
        imp.send_console_command(ExecWhen::Insert, &format!("clientkick {i}\n"));
        return true;
    }
    false
}

/// `G_CountHumanPlayers`.
///
/// ioq3 fix: checks the client's own entity, not `ps.clientNum`.
pub fn g_count_human_players(g: &Game, imp: &dyn GameImport, team: i32) -> i32 {
    let mut num = 0;
    for i in 0..g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize {
        let cl = &g.clients[i];
        if cl.pers.connected != ClientConnected::Connected {
            continue;
        }
        if imp.gentity(i).r.sv_flags & SVF_BOT != 0 {
            continue;
        }
        if team >= 0 && cl.sess.session_team != team {
            continue;
        }
        num += 1;
    }
    num
}

/// `G_CountBotPlayers`.
///
/// ioq3 fix: counts connected and connecting (delayed) bots; retail
/// counted only connected bots plus the spawn queue entries that were
/// already due, so delayed bots were missed and `bot_minplayers` added too
/// many.
pub fn g_count_bot_players(g: &Game, imp: &dyn GameImport, team: i32) -> i32 {
    let mut num = 0;
    for i in 0..g.cv.g_maxclients.integer.clamp(0, MAX_CLIENTS as i32) as usize {
        let cl = &g.clients[i];
        if cl.pers.connected == ClientConnected::Disconnected {
            continue;
        }
        if imp.gentity(i).r.sv_flags & SVF_BOT == 0 {
            continue;
        }
        if team >= 0 && cl.sess.session_team != team {
            continue;
        }
        num += 1;
    }
    num
}

/// `G_CheckMinimumPlayers`: add or remove bots for `bot_minplayers`, at
/// most once every 10 seconds.
pub fn g_check_minimum_players(g: &mut Game, imp: &mut dyn GameImport) {
    if g.level.intermissiontime != 0 {
        return;
    }
    // only check once each 10 seconds
    if g.bot.checkminimumplayers_time > g.level.time - 10000 {
        return;
    }
    g.bot.checkminimumplayers_time = g.level.time;
    imp.cvar_update(&mut g.bot.bot_minplayers);
    let mut minplayers = g.bot.bot_minplayers.integer;
    if minplayers <= 0 {
        return;
    }

    let maxclients = g.cv.g_maxclients.integer;
    if g.cv.g_gametype.integer >= GT_TEAM {
        if minplayers >= maxclients / 2 {
            minplayers = (maxclients / 2) - 1;
        }

        let humanplayers = g_count_human_players(g, imp, TEAM_RED);
        let botplayers = g_count_bot_players(g, imp, TEAM_RED);
        if humanplayers + botplayers < minplayers {
            g_add_random_bot(g, imp, TEAM_RED);
        } else if humanplayers + botplayers > minplayers && botplayers != 0 {
            g_remove_random_bot(g, imp, TEAM_RED);
        }

        let humanplayers = g_count_human_players(g, imp, TEAM_BLUE);
        let botplayers = g_count_bot_players(g, imp, TEAM_BLUE);
        if humanplayers + botplayers < minplayers {
            g_add_random_bot(g, imp, TEAM_BLUE);
        } else if humanplayers + botplayers > minplayers && botplayers != 0 {
            g_remove_random_bot(g, imp, TEAM_BLUE);
        }
    } else if g.cv.g_gametype.integer == GT_TOURNAMENT {
        if minplayers >= maxclients {
            minplayers = maxclients - 1;
        }
        let humanplayers = g_count_human_players(g, imp, -1);
        let botplayers = g_count_bot_players(g, imp, -1);
        if humanplayers + botplayers < minplayers {
            g_add_random_bot(g, imp, TEAM_FREE);
        } else if humanplayers + botplayers > minplayers && botplayers != 0 {
            // try to remove spectators first
            if !g_remove_random_bot(g, imp, TEAM_SPECTATOR) {
                // just remove the bot that is playing
                g_remove_random_bot(g, imp, -1);
            }
        }
    } else if g.cv.g_gametype.integer == GT_FFA {
        if minplayers >= maxclients {
            minplayers = maxclients - 1;
        }
        let humanplayers = g_count_human_players(g, imp, TEAM_FREE);
        let botplayers = g_count_bot_players(g, imp, TEAM_FREE);
        if humanplayers + botplayers < minplayers {
            g_add_random_bot(g, imp, TEAM_FREE);
        } else if humanplayers + botplayers > minplayers && botplayers != 0 {
            g_remove_random_bot(g, imp, TEAM_FREE);
        }
    }
}

/// `G_CheckBotSpawn`: called every frame by `BotAIStartFrame`.
pub fn g_check_bot_spawn(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    g_check_minimum_players(g, imp);

    for n in 0..BOT_SPAWN_QUEUE_DEPTH {
        let q = g.bot.bot_spawn_queue[n];
        if q.spawn_time == 0 {
            continue;
        }
        if q.spawn_time > g.level.time {
            continue;
        }
        crate::client::client_begin(g, imp, q.client_num as usize)?;
        g.bot.bot_spawn_queue[n].spawn_time = 0;

        if g.cv.g_gametype.integer == GT_SINGLE_PLAYER {
            let userinfo = imp.get_userinfo(q.client_num as usize);
            player_intro_sound(imp, value_for_key(&userinfo, "model"));
        }
    }
    Ok(())
}

/// `AddBotToSpawnQueue`.
fn add_bot_to_spawn_queue(g: &mut Game, imp: &mut dyn GameImport, client_num: usize, delay: i32) -> Q3Result<()> {
    for q in g.bot.bot_spawn_queue.iter_mut() {
        if q.spawn_time == 0 {
            q.spawn_time = g.level.time + delay;
            q.client_num = client_num as i32;
            return Ok(());
        }
    }

    g_printf(imp, &format!("{S_COLOR_YELLOW}Unable to delay spawn\n"));
    crate::client::client_begin(g, imp, client_num)
}

/// `G_RemoveQueuedBotBegin`: called on client disconnect to make sure the
/// delayed spawn doesn't happen on a freed index.
pub fn g_remove_queued_bot_begin(g: &mut Game, client_num: usize) {
    for q in g.bot.bot_spawn_queue.iter_mut() {
        if q.client_num == client_num as i32 {
            q.spawn_time = 0;
            return;
        }
    }
}

/// `G_BotConnect`: set up the bot AI for a connecting bot client. False
/// (and the client dropped) if that fails.
pub fn g_bot_connect(g: &mut Game, imp: &mut dyn GameImport, client_num: usize, restart: bool) -> Q3Result<bool> {
    let userinfo = imp.get_userinfo(client_num);

    let settings = BotSettings {
        characterfile: q3_shared::strings::truncate(value_for_key(&userinfo, "characterfile"), crate::local::MAX_FILEPATH - 1)
            .to_owned(),
        skill: atof(value_for_key(&userinfo, "skill")),
        team: q3_shared::strings::truncate(value_for_key(&userinfo, "team"), crate::local::MAX_FILEPATH - 1).to_owned(),
    };

    if !crate::ai_main::bot_ai_setup_client(g, imp, client_num, &settings, restart)? {
        imp.drop_client(client_num, "BotAISetupClient failed");
        return Ok(false);
    }

    Ok(true)
}

/// `Info_SetValueForKey` ignoring the C overflow (C prints and skips).
fn set_key(imp: &mut dyn GameImport, info: &mut String, key: &str, value: &str) {
    if set_value_for_key(info, key, value).is_err() {
        imp.print("Info string length exceeded\n");
    }
}

/// `AddFloat` of the retail QVM's bg_lib.c `vsprintf`, kept for
/// `Game::retail_rules`: the width pads only the digits before the point,
/// and the fraction digits are cut off rather than rounded.
fn retail_float(v: f32, width: usize, prec: usize) -> String {
    let mut fval = v.abs();
    let mut text = (fval as i32).to_string();
    if v < 0.0 {
        text.insert(0, '-');
    }
    let mut out = format!("{text:>width$}");
    if prec > 0 {
        out.push('.');
        for _ in 0..prec {
            fval -= fval as i32 as f32;
            fval *= 10.0;
            out.push(char::from(b'0' + (fval as i32 % 10) as u8));
        }
    }
    out
}

/// `G_AddBot`.
///
/// ioq3 fixes: the client slot is allocated first and freed again
/// (`trap_BotFreeClient`) when the bot can't be added; `addbot random`
/// (`G_SelectRandomBotInfo`); `skill` is set once (`%.2f`); bots get
/// `teamoverlay 0`, they don't parse `tinfo`. The entity is no longer marked in use
/// before `ClientConnect`.
fn g_add_bot(
    g: &mut Game,
    imp: &mut dyn GameImport,
    name: &str,
    skill: f32,
    team: &str,
    delay: i32,
    altname: &str,
) -> Q3Result<()> {
    // have the server allocate a client slot
    let Some(client_num) = imp.bot_allocate_client() else {
        g_printf(imp, &format!("{S_COLOR_RED}Unable to add bot.  All player slots are in use.\n"));
        g_printf(
            imp,
            &format!("{S_COLOR_RED}Start server with more 'open' slots (or check setting of sv_maxclients cvar).\n"),
        );
        return Ok(());
    };

    // initialize the bot settings
    let team: String = if team.is_empty() {
        if g.cv.g_gametype.integer >= GT_TEAM {
            if crate::client::pick_team(g, client_num as i32) == TEAM_RED {
                "red".into()
            } else {
                "blue".into()
            }
        } else {
            "red".into()
        }
    } else {
        team.into()
    };

    // get the botinfo from bots.txt
    let botinfo = if name.eq_ignore_ascii_case("random") {
        let team_num = if team.eq_ignore_ascii_case("red") || team.eq_ignore_ascii_case("r") {
            TEAM_RED
        } else if team.eq_ignore_ascii_case("blue") || team.eq_ignore_ascii_case("b") {
            TEAM_BLUE
        } else if team.eq_ignore_ascii_case("spectator") || team.eq_ignore_ascii_case("s") {
            TEAM_SPECTATOR
        } else {
            TEAM_FREE
        };
        let botinfo_num = g_select_random_bot_info(g, imp, team_num);
        if botinfo_num < 0 {
            g_printf(imp, &format!("{S_COLOR_RED}Error: Cannot add random bot, no bot info available.\n"));
            imp.bot_free_client(client_num);
            return Ok(());
        }
        g_get_bot_info_by_number(g, imp, botinfo_num).map(str::to_owned)
    } else {
        g_get_bot_info_by_name(g, name).map(str::to_owned)
    };
    let Some(botinfo) = botinfo else {
        g_printf(imp, &format!("{S_COLOR_RED}Error: Bot '{name}' not defined\n"));
        imp.bot_free_client(client_num);
        return Ok(());
    };

    // create the bot's userinfo
    let mut userinfo = String::new();

    let mut botname = value_for_key(&botinfo, "funname");
    if botname.is_empty() {
        botname = value_for_key(&botinfo, "name");
    }
    // check for an alternative name
    if !altname.is_empty() {
        botname = altname;
    }
    set_key(imp, &mut userinfo, "name", botname);
    set_key(imp, &mut userinfo, "rate", "25000");
    set_key(imp, &mut userinfo, "snaps", "20");
    // ioq3 prints `%.2f`; the retail QVM's formatter pads `%5.2f`
    let skill_text = if g.retail_rules { retail_float(skill, 5, 2) } else { format!("{skill:.2}") };
    set_key(imp, &mut userinfo, "skill", &skill_text);

    if (1.0..2.0).contains(&skill) {
        set_key(imp, &mut userinfo, "handicap", "50");
    } else if (2.0..3.0).contains(&skill) {
        set_key(imp, &mut userinfo, "handicap", "70");
    } else if (3.0..4.0).contains(&skill) {
        set_key(imp, &mut userinfo, "handicap", "90");
    }

    let mut model = value_for_key(&botinfo, "model");
    if model.is_empty() {
        model = "visor/default";
    }
    set_key(imp, &mut userinfo, "model", model);
    set_key(imp, &mut userinfo, "team_model", model);

    let mut headmodel = value_for_key(&botinfo, "headmodel");
    if headmodel.is_empty() {
        headmodel = model;
    }
    set_key(imp, &mut userinfo, "headmodel", headmodel);
    set_key(imp, &mut userinfo, "team_headmodel", headmodel);

    let mut s = value_for_key(&botinfo, "gender");
    if s.is_empty() {
        s = "male";
    }
    set_key(imp, &mut userinfo, "sex", s);

    let mut s = value_for_key(&botinfo, "color1");
    if s.is_empty() {
        s = "4";
    }
    set_key(imp, &mut userinfo, "color1", s);

    let mut s = value_for_key(&botinfo, "color2");
    if s.is_empty() {
        s = "5";
    }
    set_key(imp, &mut userinfo, "color2", s);

    let s = value_for_key(&botinfo, "aifile");
    if s.is_empty() {
        imp.print(&format!("{S_COLOR_RED}Error: bot has no aifile specified\n"));
        imp.bot_free_client(client_num);
        return Ok(());
    }
    set_key(imp, &mut userinfo, "characterfile", s);
    set_key(imp, &mut userinfo, "team", &team);
    // don't send tinfo to bots, they don't parse it
    set_key(imp, &mut userinfo, "teamoverlay", "0");

    // ioq3 fix: no `bot->inuse = qtrue` / `SVF_BOT` here; ClientConnect
    // sets them, and an in-use slot makes it force a disconnect first

    // register the userinfo
    imp.set_userinfo(client_num, &userinfo);

    // have it connect to the game as a normal client
    if crate::client::client_connect(g, imp, client_num, true, true)?.is_some() {
        return Ok(());
    }

    if delay == 0 {
        return crate::client::client_begin(g, imp, client_num);
    }

    add_bot_to_spawn_queue(g, imp, client_num, delay)
}

/// `Svcmd_AddBot_f`: `addbot <botname> [skill 1-5] [team] [msec delay]
/// [altname]`.
pub fn svcmd_add_bot_f(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // are bots enabled?
    if imp.cvar_variable_integer_value("bot_enable") == 0 {
        return Ok(());
    }

    // name
    let name = imp.argv(1);
    if name.is_empty() {
        imp.print("Usage: Addbot <botname> [skill 1-5] [team] [msec delay] [altname]\n");
        return Ok(());
    }

    // skill
    let string = imp.argv(2);
    let skill = if string.is_empty() {
        4.0
    } else {
        // ioq3 fix: clamp to 1..5
        atof(&string).clamp(1.0, 5.0)
    };

    // team
    let team = imp.argv(3);

    // delay
    let string = imp.argv(4);
    let delay = if string.is_empty() { 0 } else { atoi(&string) };

    // alternative name
    let altname = imp.argv(5);

    g_add_bot(g, imp, &name, skill, &team, delay, &altname)?;

    // if this was issued during gameplay and we are playing locally,
    // go ahead and load the bot's media immediately
    if g.level.time - g.level.start_time > 1000 && imp.cvar_variable_integer_value("cl_running") != 0 {
        imp.send_server_command(None, "loaddefered\n"); // FIXME: spelled wrong, but not changing for demo
    }
    Ok(())
}

/// `Svcmd_BotList_f`.
pub fn svcmd_bot_list_f(g: &Game, imp: &mut dyn GameImport) {
    imp.print("^1name             model            aifile              funname\n");
    for info in &g.bot.bot_infos {
        let mut name = value_for_key(info, "name");
        if name.is_empty() {
            name = "UnnamedPlayer";
        }
        let funname = value_for_key(info, "funname");
        let mut model = value_for_key(info, "model");
        if model.is_empty() {
            model = "visor/default";
        }
        let mut aifile = value_for_key(info, "aifile");
        if aifile.is_empty() {
            aifile = "bots/default_c.c";
        }
        imp.print(&format!("{name:<16} {model:<16} {aifile:<20} {funname:<20}\n"));
    }
}

/// `G_SpawnBots`: queue the arena's bots (single player).
fn g_spawn_bots(g: &mut Game, imp: &mut dyn GameImport, bot_list: &str, base_delay: i32) {
    g.arenas.podium1 = None;
    g.arenas.podium2 = None;
    g.arenas.podium3 = None;

    let mut skill = trap_cvar_variable_value(imp, "g_spSkill");
    if skill < 1.0 {
        imp.cvar_set("g_spSkill", "1");
        skill = 1.0;
    } else if skill > 5.0 {
        imp.cvar_set("g_spSkill", "5");
        skill = 5.0;
    }

    let bots = q3_shared::strings::truncate(bot_list, q3_shared::MAX_INFO_VALUE - 1);
    let mut delay = base_delay;
    // ioq3 fix: `!*p` instead of `!p` ends the list after trailing spaces
    // (C queued an empty "addbot" for them)
    for bot in bots.split(' ').filter(|b| !b.is_empty()) {
        // we must add the bot this way, calling G_AddBot directly at this
        // stage does "Bad Things"
        imp.send_console_command(ExecWhen::Insert, &format!("addbot {bot} {skill:.6} free {delay}\n"));

        delay += BOT_BEGIN_DELAY_INCREMENT;
    }
}

/// `G_LoadBotsFromFile`.
fn g_load_bots_from_file(g: &mut Game, imp: &mut dyn GameImport, filename: &str) -> Q3Result<()> {
    let Some(buf) = read_info_file(imp, filename, MAX_BOTS_TEXT) else {
        return Ok(());
    };
    let mut infos = std::mem::take(&mut g.bot.bot_infos);
    let max = MAX_BOTS - infos.len();
    let r = g_parse_infos(g, imp, &buf, max, &mut infos);
    g.bot.bot_infos = infos;
    r.map(|_| ())
}

/// `G_LoadBots`.
fn g_load_bots(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    if imp.cvar_variable_integer_value("bot_enable") == 0 {
        return Ok(());
    }

    g.bot.bot_infos.clear();

    let mut bots_file = VmCvar::default();
    imp.cvar_register(Some(&mut bots_file), "g_botsFile", "", INIT | ROM);
    if !bots_file.string.is_empty() {
        g_load_bots_from_file(g, imp, &bots_file.string)?;
    } else {
        g_load_bots_from_file(g, imp, "scripts/bots.txt")?;
    }

    // get all bots from .bot files
    let dirlist = imp.fs_get_file_list("scripts", ".bot", 1024);
    for dir in dirlist {
        let filename = format!("scripts/{dir}");
        g_load_bots_from_file(g, imp, &filename)?;
    }
    imp.print(&format!("{} bots parsed\n", g.bot.bot_infos.len()));
    Ok(())
}

/// `G_GetBotInfoByNumber`.
pub fn g_get_bot_info_by_number<'a>(g: &'a Game, imp: &mut dyn GameImport, num: i32) -> Option<&'a str> {
    if num < 0 || num as usize >= g.bot.bot_infos.len() {
        imp.print(&format!("{S_COLOR_RED}Invalid bot number: {num}\n"));
        return None;
    }
    Some(&g.bot.bot_infos[num as usize])
}

/// `G_GetBotInfoByName`.
pub fn g_get_bot_info_by_name<'a>(g: &'a Game, name: &str) -> Option<&'a str> {
    g.bot
        .bot_infos
        .iter()
        .find(|info| value_for_key(info, "name").eq_ignore_ascii_case(name))
        .map(String::as_str)
}

/// `G_InitBots`.
pub fn g_init_bots(g: &mut Game, imp: &mut dyn GameImport, restart: bool) -> Q3Result<()> {
    g_load_bots(g, imp)?;
    g_load_arenas(g, imp)?;

    imp.cvar_register(Some(&mut g.bot.bot_minplayers), "bot_minplayers", "0", SERVERINFO);

    if g.cv.g_gametype.integer == GT_SINGLE_PLAYER {
        let serverinfo = imp.get_serverinfo();
        let map = q3_shared::strings::truncate(value_for_key(&serverinfo, "mapname"), q3_shared::MAX_QPATH - 1).to_owned();
        let Some(arenainfo) = g_get_arena_info_by_map(g, &map).map(str::to_owned) else {
            return Ok(());
        };

        let str_value = value_for_key(&arenainfo, "fraglimit");
        let frag_limit = atoi(str_value);
        if frag_limit != 0 {
            imp.cvar_set("fraglimit", str_value);
        } else {
            imp.cvar_set("fraglimit", "0");
        }

        let str_value = value_for_key(&arenainfo, "timelimit");
        let time_limit = atoi(str_value);
        if time_limit != 0 {
            imp.cvar_set("timelimit", str_value);
        } else {
            imp.cvar_set("timelimit", "0");
        }

        if frag_limit == 0 && time_limit == 0 {
            imp.cvar_set("fraglimit", "10");
            imp.cvar_set("timelimit", "0");
        }

        let mut basedelay = BOT_BEGIN_DELAY_BASE;
        let str_value = value_for_key(&arenainfo, "special");
        if str_value.eq_ignore_ascii_case("training") {
            basedelay += 10000;
        }

        if !restart {
            let bots = value_for_key(&arenainfo, "bots").to_owned();
            g_spawn_bots(g, imp, &bots, basedelay);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::retail_float;

    /// The retail QVM pads only the integer digits and cuts the fraction.
    #[test]
    fn retail_skill_text() {
        assert_eq!(retail_float(3.0, 5, 2), "    3.00");
        assert_eq!(retail_float(4.5, 5, 2), "    4.50");
        assert_eq!(retail_float(-1.25, 1, 2), "-1.25");
        assert_eq!(retail_float(2.999, 5, 2), "    2.99");
    }
}
