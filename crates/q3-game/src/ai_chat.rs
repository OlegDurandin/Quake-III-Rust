//! Bot chatting (port of `code/game/ai_chat.c`, with `ai_chat.h`; retail
//! baseq3, no MISSIONPACK).
//!
//! Functions take `(g, imp, bs, ...)` like the rest of the bot AI (see
//! `ai_local`). The C statics `maxclients` are gone: ioq3 loops over
//! `level.maxclients`, adopted here.

use crate::GameImport;
use crate::ai_dmq3::{
    bot_entity_visible, bot_is_dead, bot_is_observer, bot_same_team, client_name, easy_client_name, entity_is_dead,
    entity_is_invisible, entity_is_shooting, team_play_is_on,
};
use crate::ai_local::*;
use crate::ai_main::{bot_ai_bot_initial_chat, bot_ai_get_client_state, bot_entity_info, float_time};
use crate::game::Game;
use q3_bg::*;
use q3_botlib::ai::chat::{CHAT_ALL, CHAT_TEAM};
use q3_shared::strings::atoi;
use q3_shared::surfaceflags::{CONTENTS_LAVA, CONTENTS_SLIME, MASK_SOLID, MASK_WATER};
use q3_shared::{ENTITYNUM_WORLD, MAX_CLIENTS, info};

/// `TIME_BETWEENCHATTING`.
const TIME_BETWEENCHATTING: f32 = 25.0;

/// ai_chat.c statics (none left: the `maxclients` caches are gone, the
/// static name buffers are returned `String`s).
#[derive(Debug, Default)]
pub struct State {}

/// The `CS_PLAYERS` configstring of client `i` if it's an active,
/// non-spectating player (the loop filter shared by most functions here).
fn active_player(imp: &mut dyn GameImport, i: usize) -> bool {
    let buf = imp.get_configstring(CS_PLAYERS + i);
    //if no config string or no name
    if buf.is_empty() || info::value_for_key(&buf, "n").is_empty() {
        return false;
    }
    //skip spectators
    atoi(info::value_for_key(&buf, "t")) != TEAM_SPECTATOR
}

/// `BotNumActivePlayers`.
///
/// ioq3 fix: loops over `level.maxclients`.
pub fn bot_num_active_players(g: &Game, imp: &mut dyn GameImport) -> i32 {
    let mut num = 0;
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if active_player(imp, i) {
            num += 1;
        }
    }
    num
}

/// `BotIsFirstInRankings`.
///
/// ioq3 fix: skips clients whose state can't be read.
pub fn bot_is_first_in_rankings(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    let score = bs.cur_ps.persistant[PERS_SCORE];
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !active_player(imp, i) {
            continue;
        }
        if let Some(ps) = bot_ai_get_client_state(g, imp, i)
            && score < ps.persistant[PERS_SCORE]
        {
            return false;
        }
    }
    true
}

/// `BotIsLastInRankings`.
///
/// ioq3 fix: skips clients whose state can't be read.
pub fn bot_is_last_in_rankings(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    let score = bs.cur_ps.persistant[PERS_SCORE];
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !active_player(imp, i) {
            continue;
        }
        if let Some(ps) = bot_ai_get_client_state(g, imp, i)
            && score > ps.persistant[PERS_SCORE]
        {
            return false;
        }
    }
    true
}

/// `BotFirstClientInRankings`.
///
/// ioq3 fix: skips clients whose state can't be read.
pub fn bot_first_client_in_rankings(g: &Game, imp: &mut dyn GameImport) -> String {
    let mut bestscore = -999999;
    let mut bestclient = 0;
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !active_player(imp, i) {
            continue;
        }
        if let Some(ps) = bot_ai_get_client_state(g, imp, i)
            && ps.persistant[PERS_SCORE] > bestscore
        {
            bestscore = ps.persistant[PERS_SCORE];
            bestclient = i as i32;
        }
    }
    easy_client_name(imp, bestclient, 32)
}

/// `BotLastClientInRankings`.
///
/// ioq3 fix: skips clients whose state can't be read.
pub fn bot_last_client_in_rankings(g: &Game, imp: &mut dyn GameImport) -> String {
    let mut worstscore = 999999;
    let mut bestclient = 0;
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if !active_player(imp, i) {
            continue;
        }
        if let Some(ps) = bot_ai_get_client_state(g, imp, i)
            && ps.persistant[PERS_SCORE] < worstscore
        {
            worstscore = ps.persistant[PERS_SCORE];
            bestclient = i as i32;
        }
    }
    easy_client_name(imp, bestclient, 32)
}

/// `BotRandomOpponentName`.
pub fn bot_random_opponent_name(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState) -> String {
    let mut opponents = vec![0i32];
    opponents.clear();
    for i in 0..g.level.maxclients.min(MAX_CLIENTS) {
        if i as i32 == bs.client {
            continue;
        }
        if !active_player(imp, i) {
            continue;
        }
        //skip team mates
        if bot_same_team(g, bs, i as i32) {
            continue;
        }
        opponents.push(i as i32);
    }
    let mut count = (g.random() * opponents.len() as f32) as i32;
    for &o in &opponents {
        count -= 1;
        if count <= 0 {
            return easy_client_name(imp, o, 32);
        }
    }
    easy_client_name(imp, opponents.first().copied().unwrap_or(0), 32)
}

/// `BotMapTitle`.
///
/// ioq3 fix: `Q_strncpyz`.
pub fn bot_map_title(imp: &mut dyn GameImport) -> String {
    let info = imp.get_serverinfo();
    info::value_for_key(&info, "mapname").chars().take(127).collect()
}

/// `BotWeaponNameForMeansOfDeath`.
pub fn bot_weapon_name_for_means_of_death(mod_: i32) -> &'static str {
    match mod_ {
        MOD_SHOTGUN => "Shotgun",
        MOD_GAUNTLET => "Gauntlet",
        MOD_MACHINEGUN => "Machinegun",
        MOD_GRENADE | MOD_GRENADE_SPLASH => "Grenade Launcher",
        MOD_ROCKET | MOD_ROCKET_SPLASH => "Rocket Launcher",
        MOD_PLASMA | MOD_PLASMA_SPLASH => "Plasmagun",
        MOD_RAILGUN => "Railgun",
        MOD_LIGHTNING => "Lightning Gun",
        MOD_BFG | MOD_BFG_SPLASH => "BFG10K",
        MOD_GRAPPLE => "Grapple",
        _ => "[unknown weapon]",
    }
}

/// `BotRandomWeaponName`.
pub fn bot_random_weapon_name(g: &mut Game) -> &'static str {
    let rnd = (g.random() * 8.9) as i32;
    match rnd {
        0 => "Gauntlet",
        1 => "Shotgun",
        2 => "Machinegun",
        3 => "Grenade Launcher",
        4 => "Rocket Launcher",
        5 => "Plasmagun",
        6 => "Railgun",
        7 => "Lightning Gun",
        _ => "BFG10K",
    }
}

/// `BotVisibleEnemies`.
pub fn bot_visible_enemies(g: &Game, imp: &mut dyn GameImport, bs: &BotState) -> bool {
    for i in 0..MAX_CLIENTS as i32 {
        if i == bs.client {
            continue;
        }
        let entinfo = bot_entity_info(imp, i);
        if entinfo.valid == 0 {
            continue;
        }
        //if the enemy isn't dead and the enemy isn't the bot self
        if entity_is_dead(g, imp, &entinfo) || entinfo.number == bs.entitynum {
            continue;
        }
        //if the enemy is invisible and not shooting
        if entity_is_invisible(&entinfo) && !entity_is_shooting(&entinfo) {
            continue;
        }
        //if on the same team
        if bot_same_team(g, bs, i) {
            continue;
        }
        //check if the enemy is visible
        let vis = bot_entity_visible(imp, bs.entitynum, bs.eye, bs.viewangles, 360.0, i);
        if vis > 0.0 {
            return true;
        }
    }
    false
}

/// `BotValidChatPosition`.
///
/// ioq3 fix: the battle suit (`INVENTORY_ENVIRONMENTSUIT`) also prevents
/// chatting, like the other powerups.
pub fn bot_valid_chat_position(_g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    //if the bot is dead all positions are valid
    if bot_is_dead(bs) {
        return true;
    }
    //never start chatting with a powerup
    if bs.inventory[INVENTORY_QUAD] != 0
        || bs.inventory[INVENTORY_ENVIRONMENTSUIT] != 0
        || bs.inventory[INVENTORY_HASTE] != 0
        || bs.inventory[INVENTORY_INVISIBILITY] != 0
        || bs.inventory[INVENTORY_REGEN] != 0
        || bs.inventory[INVENTORY_FLIGHT] != 0
    {
        return false;
    }
    //do not chat if in lava or slime
    let mut point = bs.origin;
    point[2] -= 24.0;
    if imp.point_contents(point, bs.entitynum) & (CONTENTS_LAVA | CONTENTS_SLIME) != 0 {
        return false;
    }
    //do not chat if under water
    let mut point = bs.origin;
    point[2] += 32.0;
    if imp.point_contents(point, bs.entitynum) & MASK_WATER != 0 {
        return false;
    }
    //must be standing on the world entity
    let mut start = bs.origin;
    let mut end = bs.origin;
    start[2] += 1.0;
    end[2] -= 10.0;
    let (mins, maxs) = imp.aas_presence_type_bounding_box(PRESENCE_CROUCH);
    let trace = imp.trace(start, mins, maxs, end, bs.client, MASK_SOLID);
    if trace.entity_num != ENTITYNUM_WORLD {
        return false;
    }
    //the bot is in a position where it can chat
    true
}

/// The checks every `BotChat_*` starts with: `bot_nochat` and the time
/// since the last chat.
fn chat_allowed(g: &Game, bs: &BotState) -> bool {
    if g.ai_dmq3.bot_nochat.integer != 0 {
        return false;
    }
    bs.lastchat_time <= float_time(g) - TIME_BETWEENCHATTING
}

/// `random() > rnd` unless `bot_fastchat` is set: true means "don't chat".
fn chat_random_fails(g: &mut Game, rnd: f32) -> bool {
    g.ai_dmq3.bot_fastchat.integer == 0 && g.random() > rnd
}

/// `BotChat_EnterGame`.
pub fn bot_chat_enter_game(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if !chat_allowed(g, bs) {
        return false;
    }
    //don't chat in teamplay
    if team_play_is_on(g) {
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_ENTEREXITGAME, 0.0, 1.0);
    if chat_random_fails(g, rnd) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    if !bot_valid_chat_position(g, imp, bs) {
        return false;
    }
    let name = easy_client_name(imp, bs.client, 32);
    let opponent = bot_random_opponent_name(g, imp, bs);
    let map = bot_map_title(imp);
    bot_ai_bot_initial_chat(
        g,
        imp,
        bs,
        "game_enter",
        &[&name, &opponent, "[invalid var]", "[invalid var]", &map],
    );
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_ExitGame`.
pub fn bot_chat_exit_game(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if !chat_allowed(g, bs) {
        return false;
    }
    //don't chat in teamplay
    if team_play_is_on(g) {
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_ENTEREXITGAME, 0.0, 1.0);
    if chat_random_fails(g, rnd) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let name = easy_client_name(imp, bs.client, 32);
    let opponent = bot_random_opponent_name(g, imp, bs);
    let map = bot_map_title(imp);
    bot_ai_bot_initial_chat(
        g,
        imp,
        bs,
        "game_exit",
        &[&name, &opponent, "[invalid var]", "[invalid var]", &map],
    );
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_StartLevel`.
pub fn bot_chat_start_level(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if g.ai_dmq3.bot_nochat.integer != 0 {
        return false;
    }
    if bot_is_observer(imp, bs) {
        return false;
    }
    if bs.lastchat_time > float_time(g) - TIME_BETWEENCHATTING {
        return false;
    }
    //don't chat in teamplay
    if team_play_is_on(g) {
        imp.ea_command(bs.client, "vtaunt");
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_STARTENDLEVEL, 0.0, 1.0);
    if chat_random_fails(g, rnd) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let name = easy_client_name(imp, bs.client, 32);
    bot_ai_bot_initial_chat(g, imp, bs, "level_start", &[&name]);
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_EndLevel`.
pub fn bot_chat_end_level(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if g.ai_dmq3.bot_nochat.integer != 0 {
        return false;
    }
    if bot_is_observer(imp, bs) {
        return false;
    }
    if bs.lastchat_time > float_time(g) - TIME_BETWEENCHATTING {
        return false;
    }
    // teamplay
    if team_play_is_on(g) {
        if bot_is_first_in_rankings(g, imp, bs) {
            imp.ea_command(bs.client, "vtaunt");
        }
        return true;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_STARTENDLEVEL, 0.0, 1.0);
    if chat_random_fails(g, rnd) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let name = easy_client_name(imp, bs.client, 32);
    if bot_is_first_in_rankings(g, imp, bs) {
        let opponent = bot_random_opponent_name(g, imp, bs);
        let last = bot_last_client_in_rankings(g, imp);
        let map = bot_map_title(imp);
        bot_ai_bot_initial_chat(
            g,
            imp,
            bs,
            "level_end_victory",
            &[&name, &opponent, "[invalid var]", &last, &map],
        );
    } else if bot_is_last_in_rankings(g, imp, bs) {
        let opponent = bot_random_opponent_name(g, imp, bs);
        let first = bot_first_client_in_rankings(g, imp);
        let map = bot_map_title(imp);
        bot_ai_bot_initial_chat(
            g,
            imp,
            bs,
            "level_end_lose",
            &[&name, &opponent, &first, "[invalid var]", &map],
        );
    } else {
        let opponent = bot_random_opponent_name(g, imp, bs);
        let first = bot_first_client_in_rankings(g, imp);
        let last = bot_last_client_in_rankings(g, imp);
        let map = bot_map_title(imp);
        bot_ai_bot_initial_chat(g, imp, bs, "level_end", &[&name, &opponent, &first, &last, &map]);
    }
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_Death`.
pub fn bot_chat_death(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if !chat_allowed(g, bs) {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_DEATH, 0.0, 1.0);
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    //if fast chatting is off
    if chat_random_fails(g, rnd) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let name = if bs.lastkilledby >= 0 && (bs.lastkilledby as usize) < MAX_CLIENTS {
        easy_client_name(imp, bs.lastkilledby, 32)
    } else {
        "[world]".to_string()
    };
    if team_play_is_on(g) && bot_same_team(g, bs, bs.lastkilledby) {
        if bs.lastkilledby == bs.client {
            return false;
        }
        bot_ai_bot_initial_chat(g, imp, bs, "death_teammate", &[&name]);
        bs.chatto = CHAT_TEAM;
    } else {
        //teamplay
        if team_play_is_on(g) {
            imp.ea_command(bs.client, "vtaunt");
            return true;
        }
        let dt = bs.botdeathtype;
        if dt == MOD_WATER {
            let o = bot_random_opponent_name(g, imp, bs);
            bot_ai_bot_initial_chat(g, imp, bs, "death_drown", &[&o]);
        } else if dt == MOD_SLIME {
            let o = bot_random_opponent_name(g, imp, bs);
            bot_ai_bot_initial_chat(g, imp, bs, "death_slime", &[&o]);
        } else if dt == MOD_LAVA {
            let o = bot_random_opponent_name(g, imp, bs);
            bot_ai_bot_initial_chat(g, imp, bs, "death_lava", &[&o]);
        } else if dt == MOD_FALLING {
            let o = bot_random_opponent_name(g, imp, bs);
            bot_ai_bot_initial_chat(g, imp, bs, "death_cratered", &[&o]);
        } else if bs.botsuicide //all other suicides by own weapon
            || dt == MOD_CRUSH
            || dt == MOD_SUICIDE
            || dt == MOD_TARGET_LASER
            || dt == MOD_TRIGGER_HURT
            || dt == MOD_UNKNOWN
        {
            let o = bot_random_opponent_name(g, imp, bs);
            bot_ai_bot_initial_chat(g, imp, bs, "death_suicide", &[&o]);
        } else if dt == MOD_TELEFRAG {
            bot_ai_bot_initial_chat(g, imp, bs, "death_telefrag", &[&name]);
        } else {
            let weap = bot_weapon_name_for_means_of_death(dt);
            if (dt == MOD_GAUNTLET || dt == MOD_RAILGUN || dt == MOD_BFG || dt == MOD_BFG_SPLASH) && g.random() < 0.5 {
                let kind = if dt == MOD_GAUNTLET {
                    "death_gauntlet"
                } else if dt == MOD_RAILGUN {
                    "death_rail"
                } else {
                    "death_bfg"
                };
                bot_ai_bot_initial_chat(g, imp, bs, kind, &[&name, weap]);
            }
            //choose between insult and praise
            else if g.random() < imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_INSULT, 0.0, 1.0) {
                bot_ai_bot_initial_chat(g, imp, bs, "death_insult", &[&name, weap]);
            } else {
                bot_ai_bot_initial_chat(g, imp, bs, "death_praise", &[&name, weap]);
            }
        }
        bs.chatto = CHAT_ALL;
    }
    bs.lastchat_time = float_time(g);
    true
}

/// `BotChat_Kill`.
pub fn bot_chat_kill(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if !chat_allowed(g, bs) {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_KILL, 0.0, 1.0);
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    //if fast chat is off
    if chat_random_fails(g, rnd) {
        return false;
    }
    if bs.lastkilledplayer == bs.client {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    if !bot_valid_chat_position(g, imp, bs) {
        return false;
    }
    if bot_visible_enemies(g, imp, bs) {
        return false;
    }
    let name = easy_client_name(imp, bs.lastkilledplayer, 32);
    bs.chatto = CHAT_ALL;
    if team_play_is_on(g) && bot_same_team(g, bs, bs.lastkilledplayer) {
        bot_ai_bot_initial_chat(g, imp, bs, "kill_teammate", &[&name]);
        bs.chatto = CHAT_TEAM;
    } else {
        //don't chat in teamplay
        if team_play_is_on(g) {
            imp.ea_command(bs.client, "vtaunt");
            return false; // don't wait
        }
        if bs.enemydeathtype == MOD_GAUNTLET {
            bot_ai_bot_initial_chat(g, imp, bs, "kill_gauntlet", &[&name]);
        } else if bs.enemydeathtype == MOD_RAILGUN {
            bot_ai_bot_initial_chat(g, imp, bs, "kill_rail", &[&name]);
        } else if bs.enemydeathtype == MOD_TELEFRAG {
            bot_ai_bot_initial_chat(g, imp, bs, "kill_telefrag", &[&name]);
        }
        //choose between insult and praise
        else if g.random() < imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_INSULT, 0.0, 1.0) {
            bot_ai_bot_initial_chat(g, imp, bs, "kill_insult", &[&name]);
        } else {
            bot_ai_bot_initial_chat(g, imp, bs, "kill_praise", &[&name]);
        }
    }
    bs.lastchat_time = float_time(g);
    true
}

/// `BotChat_EnemySuicide`.
///
/// ioq3 fix: uses `CHARACTERISTIC_CHAT_ENEMYSUICIDE` (C used the kill
/// characteristic).
pub fn bot_chat_enemy_suicide(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if !chat_allowed(g, bs) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_ENEMYSUICIDE, 0.0, 1.0);
    //don't chat in teamplay
    if team_play_is_on(g) {
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    //if fast chat is off
    if chat_random_fails(g, rnd) {
        return false;
    }
    if !bot_valid_chat_position(g, imp, bs) {
        return false;
    }
    if bot_visible_enemies(g, imp, bs) {
        return false;
    }
    let name = if bs.enemy >= 0 { easy_client_name(imp, bs.enemy, 32) } else { String::new() };
    bot_ai_bot_initial_chat(g, imp, bs, "enemy_suicide", &[&name]);
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_HitTalking`.
///
/// ioq3 fix: the weapon name comes from `lasthurt_mod` (C passed the
/// client number).
pub fn bot_chat_hit_talking(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if !chat_allowed(g, bs) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let lasthurt_client = g.clients[bs.client as usize].lasthurt_client;
    if lasthurt_client == 0 {
        return false;
    }
    if lasthurt_client == bs.client {
        return false;
    }
    if lasthurt_client < 0 || lasthurt_client as usize >= MAX_CLIENTS {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_HITTALKING, 0.0, 1.0);
    //don't chat in teamplay
    if team_play_is_on(g) {
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    //if fast chat is off
    if chat_random_fails(g, rnd * 0.5) {
        return false;
    }
    if !bot_valid_chat_position(g, imp, bs) {
        return false;
    }
    let name = client_name(imp, lasthurt_client, 32);
    let weap = bot_weapon_name_for_means_of_death(g.clients[bs.client as usize].lasthurt_mod);
    bot_ai_bot_initial_chat(g, imp, bs, "hit_talking", &[&name, weap]);
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_HitNoDeath`.
pub fn bot_chat_hit_no_death(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    let lasthurt_client = g.clients[bs.client as usize].lasthurt_client;
    if lasthurt_client == 0 {
        return false;
    }
    if lasthurt_client == bs.client {
        return false;
    }
    if lasthurt_client < 0 || lasthurt_client as usize >= MAX_CLIENTS {
        return false;
    }
    if !chat_allowed(g, bs) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_HITNODEATH, 0.0, 1.0);
    //don't chat in teamplay
    if team_play_is_on(g) {
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    //if fast chat is off
    if chat_random_fails(g, rnd * 0.5) {
        return false;
    }
    if !bot_valid_chat_position(g, imp, bs) {
        return false;
    }
    if bot_visible_enemies(g, imp, bs) {
        return false;
    }
    let entinfo = bot_entity_info(imp, bs.enemy);
    if entity_is_shooting(&entinfo) {
        return false;
    }
    let name = client_name(imp, lasthurt_client, 32);
    let weap = bot_weapon_name_for_means_of_death(g.clients[bs.client as usize].lasthurt_mod);
    bot_ai_bot_initial_chat(g, imp, bs, "hit_nodeath", &[&name, weap]);
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_HitNoKill`.
pub fn bot_chat_hit_no_kill(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if !chat_allowed(g, bs) {
        return false;
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_HITNOKILL, 0.0, 1.0);
    //don't chat in teamplay
    if team_play_is_on(g) {
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    //if fast chat is off
    if chat_random_fails(g, rnd * 0.5) {
        return false;
    }
    if !bot_valid_chat_position(g, imp, bs) {
        return false;
    }
    if bot_visible_enemies(g, imp, bs) {
        return false;
    }
    let entinfo = bot_entity_info(imp, bs.enemy);
    if entity_is_shooting(&entinfo) {
        return false;
    }
    let name = client_name(imp, bs.enemy, 32);
    // C reads g_entities[bs->enemy].client->lasthurt_mod; enemies here
    // are clients (the bot never fights non-client entities in baseq3).
    let lasthurt_mod = g.clients.get(bs.enemy as usize).map_or(0, |c| c.lasthurt_mod);
    let weap = bot_weapon_name_for_means_of_death(lasthurt_mod);
    bot_ai_bot_initial_chat(g, imp, bs, "hit_nokill", &[&name, weap]);
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChat_Random`.
pub fn bot_chat_random(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) -> bool {
    if g.ai_dmq3.bot_nochat.integer != 0 {
        return false;
    }
    if bot_is_observer(imp, bs) {
        return false;
    }
    if bs.lastchat_time > float_time(g) - TIME_BETWEENCHATTING {
        return false;
    }
    // don't chat in tournament mode
    if g.ai_dmq3.gametype == GT_TOURNAMENT {
        return false;
    }
    //don't chat when doing something important :)
    if bs.ltgtype == LTG_TEAMHELP || bs.ltgtype == LTG_TEAMACCOMPANY || bs.ltgtype == LTG_RUSHBASE {
        return false;
    }
    let rnd = imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_RANDOM, 0.0, 1.0);
    if g.random() > bs.thinktime * 0.1 {
        return false;
    }
    if g.ai_dmq3.bot_fastchat.integer == 0 {
        if g.random() > rnd {
            return false;
        }
        if g.random() > 0.25 {
            return false;
        }
    }
    if bot_num_active_players(g, imp) <= 1 {
        return false;
    }
    if !bot_valid_chat_position(g, imp, bs) {
        return false;
    }
    if bot_visible_enemies(g, imp, bs) {
        return false;
    }
    let name = if bs.lastkilledplayer == bs.client {
        bot_random_opponent_name(g, imp, bs)
    } else {
        easy_client_name(imp, bs.lastkilledplayer, 32)
    };
    if team_play_is_on(g) {
        imp.ea_command(bs.client, "vtaunt");
        return false; // don't wait
    }
    let kind = if g.random() < imp.characteristic_bfloat(bs.character, CHARACTERISTIC_CHAT_MISC, 0.0, 1.0) {
        "random_misc"
    } else {
        "random_insult"
    };
    let opponent = bot_random_opponent_name(g, imp, bs);
    let map = bot_map_title(imp);
    let weapon = bot_random_weapon_name(g);
    bot_ai_bot_initial_chat(
        g,
        imp,
        bs,
        kind,
        &[&opponent, &name, "[invalid var]", "[invalid var]", &map, weapon],
    );
    bs.lastchat_time = float_time(g);
    bs.chatto = CHAT_ALL;
    true
}

/// `BotChatTime`: always 2 seconds (the characters-per-minute formula is
/// commented out in C).
///
/// ioq3 fix: the unused `CHARACTERISTIC_CHAT_CPM` read is dropped.
pub fn bot_chat_time(_g: &mut Game, _imp: &mut dyn GameImport, _bs: &mut BotState) -> f32 {
    2.0
}

/// `BotChatTest`: enters every initial chat of the bot's chat file.
pub fn bot_chat_test(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState) {
    // one block of the C function: every chat of `kind` with `vars`
    fn all(g: &mut Game, imp: &mut dyn GameImport, bs: &BotState, kind: &str, vars: &dyn Fn(&mut Game, &mut dyn GameImport) -> Vec<String>) {
        let num = imp.bot_num_initial_chats(bs.cs, kind);
        for _ in 0..num {
            let v = vars(g, imp);
            let refs: Vec<&str> = v.iter().map(String::as_str).collect();
            bot_ai_bot_initial_chat(g, imp, bs, kind, &refs);
            imp.bot_enter_chat(bs.cs, 0, CHAT_ALL);
        }
    }
    let bsc = bs.clone();
    let me = bsc.client;
    let enter_exit = |g: &mut Game, imp: &mut dyn GameImport| {
        vec![
            easy_client_name(imp, me, 32),
            bot_random_opponent_name(g, imp, &bsc),
            "[invalid var]".into(),
            "[invalid var]".into(),
            bot_map_title(imp),
        ]
    };
    all(g, imp, bs, "game_enter", &enter_exit);
    all(g, imp, bs, "game_exit", &enter_exit);
    all(g, imp, bs, "level_start", &|_g, imp| vec![easy_client_name(imp, me, 32)]);
    let level_end = |g: &mut Game, imp: &mut dyn GameImport| {
        vec![
            easy_client_name(imp, me, 32),
            bot_random_opponent_name(g, imp, &bsc),
            bot_first_client_in_rankings(g, imp),
            bot_last_client_in_rankings(g, imp),
            bot_map_title(imp),
        ]
    };
    all(g, imp, bs, "level_end_victory", &level_end);
    all(g, imp, bs, "level_end_lose", &level_end);
    all(g, imp, bs, "level_end", &level_end);
    let name = easy_client_name(imp, bs.lastkilledby, 32);
    for kind in ["death_drown", "death_slime", "death_lava", "death_cratered", "death_suicide", "death_telefrag"] {
        all(g, imp, bs, kind, &|_, _| vec![name.clone()]);
    }
    let weap = bot_weapon_name_for_means_of_death(bs.botdeathtype);
    for kind in ["death_gauntlet", "death_rail", "death_bfg", "death_insult", "death_praise"] {
        all(g, imp, bs, kind, &|_, _| vec![name.clone(), weap.into()]);
    }
    let name = easy_client_name(imp, bs.lastkilledplayer, 32);
    for kind in ["kill_gauntlet", "kill_rail", "kill_telefrag", "kill_insult", "kill_praise", "enemy_suicide"] {
        all(g, imp, bs, kind, &|_, _| vec![name.clone()]);
    }
    let lasthurt_client = g.clients[bs.client as usize].lasthurt_client;
    let name = client_name(imp, lasthurt_client, 32);
    // ioq3 fix: lasthurt_mod (C passed lasthurt_client)
    let weap = bot_weapon_name_for_means_of_death(g.clients[bs.client as usize].lasthurt_mod);
    for kind in ["hit_talking", "hit_nodeath", "hit_nokill"] {
        all(g, imp, bs, kind, &|_, _| vec![name.clone(), weap.into()]);
    }
    let name = if bs.lastkilledplayer == bs.client {
        bot_random_opponent_name(g, imp, bs)
    } else {
        easy_client_name(imp, bs.lastkilledplayer, 32)
    };
    let random = |g: &mut Game, imp: &mut dyn GameImport| {
        vec![
            bot_random_opponent_name(g, imp, &bsc),
            name.clone(),
            "[invalid var]".into(),
            "[invalid var]".into(),
            bot_map_title(imp),
            bot_random_weapon_name(g).into(),
        ]
    };
    all(g, imp, bs, "random_misc", &random);
    all(g, imp, bs, "random_insult", &random);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weapon_names() {
        assert_eq!(bot_weapon_name_for_means_of_death(MOD_ROCKET_SPLASH), "Rocket Launcher");
        assert_eq!(bot_weapon_name_for_means_of_death(MOD_FALLING), "[unknown weapon]");
        let mut g = Game::new();
        for _ in 0..50 {
            assert!(!bot_random_weapon_name(&mut g).is_empty());
        }
    }
}
