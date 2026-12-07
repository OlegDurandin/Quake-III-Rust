//! Port of `code/q3_ui/ui_gameinfo.c`: the arena and bot info strings
//! (`scripts/arenas.txt`, `*.arena`, `scripts/bots.txt`, `*.bot`) and the
//! single player progress kept in the `g_sp*` cvars.

use q3_bg::{ARENAS_PER_TIER, MAX_ARENAS, MAX_ARENAS_TEXT, MAX_BOTS, MAX_BOTS_TEXT};
use q3_common::error::Q3Result;
use q3_common::fs::FsMode;
use q3_shared::info;
use q3_shared::modules::VmCvar;
use q3_shared::parse::Parser;
use q3_shared::strings::{S_COLOR_RED, S_COLOR_YELLOW, atoi, eq_nocase};

use crate::local::*;
use crate::UiImport;

/// `POOLSIZE`: the C info strings come from a fixed pool; running out of
/// it drops the remaining infos (with a warning).
const POOLSIZE: usize = 128 * 1024;

/// The globals of ui_gameinfo.c.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `ui_botInfos` / `ui_numBots`.
    pub bot_infos: Vec<String>,
    /// `ui_arenaInfos` / `ui_numArenas`.
    pub arena_infos: Vec<String>,
    pub num_single_player_arenas: i32,
    pub num_special_single_player_arenas: i32,
    alloc_point: usize,
    out_of_memory: bool,
}

impl State {
    /// `UI_Alloc` for an info string of `size` bytes: false when the pool
    /// is exhausted.
    fn alloc(&mut self, size: usize) -> bool {
        if self.alloc_point + size > POOLSIZE {
            self.out_of_memory = true;
            return false;
        }
        self.alloc_point += (size + 31) & !31;
        true
    }

    /// `UI_InitMemory`.
    fn init_memory(&mut self) {
        self.alloc_point = 0;
        self.out_of_memory = false;
    }

    /// `UI_ParseInfos`: at most `max` `{ key value ... }` blocks of `buf`.
    fn parse_infos(&mut self, imp: &mut dyn UiImport, buf: &str, max: usize) -> Vec<String> {
        let mut infos = Vec::new();
        let mut p = Parser::new("", buf);

        loop {
            let token = p.parse();
            if token.is_empty() {
                break;
            }
            if token != "{" {
                crate::atoms::com_printf(imp, "Missing { in info file\n");
                break;
            }

            if infos.len() == max {
                crate::atoms::com_printf(imp, "Max infos exceeded\n");
                break;
            }

            let mut info = String::new();
            loop {
                let token = p.parse_ext(true);
                if token.is_empty() {
                    crate::atoms::com_printf(imp, "Unexpected end of info file\n");
                    break;
                }
                if token == "}" {
                    break;
                }
                let key = q3_shared::strings::truncate(token, q3_shared::MAX_TOKEN_CHARS - 1).to_owned();

                let mut value = p.parse_ext(false);
                if value.is_empty() {
                    value = "<NULL>";
                }
                set_info(imp, &mut info, &key, value);
            }
            // NOTE: extra space for arena number
            let size = info.len() + "\\num\\".len() + MAX_ARENAS.to_string().len() + 1;
            if self.alloc(size) {
                infos.push(info);
            }
        }
        infos
    }
}

/// `Info_SetValueForKey`, printing the C warning on failure.
fn set_info(imp: &mut dyn UiImport, s: &mut String, key: &str, value: &str) {
    if let Err(e) = info::set_value_for_key(s, key, value) {
        imp.print(&format!("{e}\n"));
    }
}

/// Reads a whole file of at most `max_len - 1` bytes (the C stack
/// buffers), printing the C messages otherwise.
fn read_text_file(imp: &mut dyn UiImport, filename: &str, max_len: usize) -> Q3Result<Option<String>> {
    let (f, len) = imp.fs_fopen_file(filename, FsMode::Read)?;
    if f == 0 {
        imp.print(&format!("{S_COLOR_RED}file not found: {filename}\n"));
        return Ok(None);
    }
    let len = len.max(0) as usize;
    if len >= max_len {
        imp.print(&format!("{S_COLOR_RED}file too large: {filename} is {len}, max allowed is {max_len}\n"));
        imp.fs_fclose_file(f);
        return Ok(None);
    }

    let mut buf = vec![0u8; len];
    let n = imp.fs_read(&mut buf, f)?;
    buf.truncate(n);
    imp.fs_fclose_file(f);
    Ok(Some(q3_shared::latin1::decode_cstr(&buf)))
}

/// `UI_LoadArenasFromFile`.
fn ui_load_arenas_from_file(ui: &mut Ui, imp: &mut dyn UiImport, filename: &str) -> Q3Result<()> {
    let Some(buf) = read_text_file(imp, filename, MAX_ARENAS_TEXT)? else { return Ok(()) };
    let gi = &mut ui.gameinfo;
    let max = MAX_ARENAS - gi.arena_infos.len();
    let infos = gi.parse_infos(imp, &buf, max);
    gi.arena_infos.extend(infos);
    Ok(())
}

/// ioq3 fix: allow 4096 bytes of arena filenames.
/// `UI_LoadArenas`.
fn ui_load_arenas(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.gameinfo.arena_infos.clear();

    let mut arenas_file = VmCvar::default();
    imp.cvar_register(Some(&mut arenas_file), "g_arenasFile", "", CVAR_INIT | CVAR_ROM)?;
    if !arenas_file.string.is_empty() {
        ui_load_arenas_from_file(ui, imp, &arenas_file.string)?;
    } else {
        ui_load_arenas_from_file(ui, imp, "scripts/arenas.txt")?;
    }

    // get all arenas from .arena files
    let mut list_bytes = 0;
    for name in imp.fs_get_file_list("scripts", ".arena") {
        let bytes = name.chars().count();
        if list_bytes + bytes + 2 >= 4096 {
            break;
        }
        list_bytes += bytes + 1;
        ui_load_arenas_from_file(ui, imp, &format!("scripts/{name}"))?;
    }
    let gi = &mut ui.gameinfo;
    imp.print(&format!("{} arenas parsed\n", gi.arena_infos.len()));
    if gi.out_of_memory {
        imp.print(&format!("{S_COLOR_YELLOW}WARNING: not enough memory in pool to load all arenas\n"));
    }

    // set initial numbers
    for n in 0..gi.arena_infos.len() {
        set_info(imp, &mut gi.arena_infos[n], "num", &n.to_string());
    }

    // go through and count single players levels
    gi.num_single_player_arenas = 0;
    gi.num_special_single_player_arenas = 0;
    for a in &gi.arena_infos {
        // determine type; if no type specified, it will be treated as "ffa"
        let ty = info::value_for_key(a, "type");
        if ty.is_empty() {
            continue;
        }

        if ty.contains("single") {
            // check for special single player arenas (training, final)
            if !info::value_for_key(a, "special").is_empty() {
                gi.num_special_single_player_arenas += 1;
                continue;
            }

            gi.num_single_player_arenas += 1;
        }
    }

    let n = gi.num_single_player_arenas % ARENAS_PER_TIER;
    if n != 0 {
        gi.num_single_player_arenas -= n;
        imp.print(&format!("{n} arenas ignored to make count divisible by {ARENAS_PER_TIER}\n"));
    }

    // go through once more and assign number to the levels
    let mut single_player_num = 0;
    let mut special_num = single_player_num + gi.num_single_player_arenas;
    let mut other_num = special_num + gi.num_special_single_player_arenas;
    for a in &mut gi.arena_infos {
        let ty = info::value_for_key(a, "type");
        let num;
        if !ty.is_empty() && ty.contains("single") {
            if !info::value_for_key(a, "special").is_empty() {
                num = special_num;
                special_num += 1;
            } else {
                num = single_player_num;
                single_player_num += 1;
            }
        } else {
            num = other_num;
            other_num += 1;
        }
        set_info(imp, a, "num", &num.to_string());
    }
    Ok(())
}

/// `UI_GetArenaInfoByNumber`.
pub fn ui_get_arena_info_by_number(ui: &Ui, imp: &mut dyn UiImport, num: i32) -> Option<String> {
    let arenas = &ui.gameinfo.arena_infos;
    if num < 0 || num as usize >= arenas.len() {
        imp.print(&format!("{S_COLOR_RED}Invalid arena number: {num}\n"));
        return None;
    }

    arenas
        .iter()
        .find(|a| {
            let v = info::value_for_key(a, "num");
            !v.is_empty() && atoi(v) == num
        })
        .cloned()
}

/// `UI_GetArenaInfoByMap`.
pub fn ui_get_arena_info_by_map(ui: &Ui, map: &str) -> Option<String> {
    ui.gameinfo.arena_infos.iter().find(|a| eq_nocase(info::value_for_key(a, "map"), map)).cloned()
}

/// `UI_GetSpecialArenaInfo`.
pub fn ui_get_special_arena_info(ui: &Ui, tag: &str) -> Option<String> {
    ui.gameinfo.arena_infos.iter().find(|a| eq_nocase(info::value_for_key(a, "special"), tag)).cloned()
}

/// `UI_LoadBotsFromFile`.
fn ui_load_bots_from_file(ui: &mut Ui, imp: &mut dyn UiImport, filename: &str) -> Q3Result<()> {
    let Some(buf) = read_text_file(imp, filename, MAX_BOTS_TEXT)? else { return Ok(()) };
    let gi = &mut ui.gameinfo;
    let max = MAX_BOTS - gi.bot_infos.len();
    let infos = gi.parse_infos(imp, &buf, max);
    gi.bot_infos.extend(infos);
    if gi.out_of_memory {
        imp.print(&format!("{S_COLOR_YELLOW}WARNING: not enough memory in pool to load all bots\n"));
    }
    Ok(())
}

/// `UI_LoadBots`.
fn ui_load_bots(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.gameinfo.bot_infos.clear();

    let mut bots_file = VmCvar::default();
    imp.cvar_register(Some(&mut bots_file), "g_botsFile", "", CVAR_INIT | CVAR_ROM)?;
    if !bots_file.string.is_empty() {
        ui_load_bots_from_file(ui, imp, &bots_file.string)?;
    } else {
        ui_load_bots_from_file(ui, imp, "scripts/bots.txt")?;
    }

    // get all bots from .bot files
    let mut list_bytes = 0;
    for name in imp.fs_get_file_list("scripts", ".bot") {
        let bytes = name.chars().count();
        if list_bytes + bytes + 2 >= 1024 {
            break;
        }
        list_bytes += bytes + 1;
        ui_load_bots_from_file(ui, imp, &format!("scripts/{name}"))?;
    }
    imp.print(&format!("{} bots parsed\n", ui.gameinfo.bot_infos.len()));
    Ok(())
}

/// `UI_GetBotInfoByNumber`.
pub fn ui_get_bot_info_by_number(ui: &Ui, imp: &mut dyn UiImport, num: i32) -> Option<String> {
    let bots = &ui.gameinfo.bot_infos;
    if num < 0 || num as usize >= bots.len() {
        imp.print(&format!("{S_COLOR_RED}Invalid bot number: {num}\n"));
        return None;
    }
    Some(bots[num as usize].clone())
}

/// `UI_GetBotInfoByName`.
pub fn ui_get_bot_info_by_name(ui: &Ui, name: &str) -> Option<String> {
    ui.gameinfo.bot_infos.iter().find(|b| eq_nocase(info::value_for_key(b, "name"), name)).cloned()
}

// ---- single player game info ---------------------------------------------

/// `UI_GetBestScore`: the player's best finish on `level` and the skill it
/// was reached at; `(0, 0)` if the level has not been played.
pub fn ui_get_best_score(ui: &Ui, imp: &mut dyn UiImport, level: i32) -> (i32, i32) {
    if level < 0 || level as usize > ui.gameinfo.arena_infos.len() {
        return (0, 0);
    }

    let mut best_score = 0;
    let mut best_score_skill = 0;

    for n in 1..=5 {
        let scores = imp.cvar_variable_string(&format!("g_spScores{n}"));

        let arena_key = format!("l{level}");
        let skill_score = atoi(info::value_for_key(&scores, &arena_key));

        if !(1..=8).contains(&skill_score) {
            continue;
        }

        if best_score == 0 || skill_score <= best_score {
            best_score = skill_score;
            best_score_skill = n;
        }
    }

    (best_score, best_score_skill)
}

/// `UI_SetBestScore`: sets the player's best finish for a level.
pub fn ui_set_best_score(imp: &mut dyn UiImport, level: i32, score: i32) {
    // validate score
    if !(1..=8).contains(&score) {
        return;
    }

    // validate skill
    let skill = imp.cvar_variable_value("g_spSkill") as i32;
    if !(1..=5).contains(&skill) {
        return;
    }

    // get scores
    let mut scores = imp.cvar_variable_string(&format!("g_spScores{skill}"));

    // see if this is better
    let arena_key = format!("l{level}");
    let old_score = atoi(info::value_for_key(&scores, &arena_key));
    if old_score != 0 && old_score <= score {
        return;
    }

    // update scores
    set_info(imp, &mut scores, &arena_key, &score.to_string());
    imp.cvar_set(&format!("g_spScores{skill}"), &scores);
}

/// `UI_LogAwardData`.
pub fn ui_log_award_data(imp: &mut dyn UiImport, award: i32, data: i32) {
    if data == 0 {
        return;
    }

    if award > AWARD_PERFECT {
        imp.print(&format!("{S_COLOR_RED}Bad award {award} in UI_LogAwardData\n"));
        return;
    }

    let mut award_data = imp.cvar_variable_string("g_spAwards");

    let key = format!("a{award}");
    let old_value = atoi(info::value_for_key(&award_data, &key));

    set_info(imp, &mut award_data, &key, &(old_value + data).to_string());
    imp.cvar_set("g_spAwards", &award_data);
}

/// `UI_GetAwardLevel`.
pub fn ui_get_award_level(imp: &mut dyn UiImport, award: i32) -> i32 {
    let award_data = imp.cvar_variable_string("g_spAwards");
    atoi(info::value_for_key(&award_data, &format!("a{award}")))
}

/// `UI_TierCompleted`: the next tier after winning `level_won`, 0 for the
/// training level, -1 if the tier isn't complete.
pub fn ui_tier_completed(ui: &Ui, imp: &mut dyn UiImport, level_won: i32) -> i32 {
    let tier = level_won / ARENAS_PER_TIER;

    if tier == ui_get_num_sp_tiers(ui) {
        let info = ui_get_special_arena_info(ui, "training");
        // the C code reads "" from a missing info
        if level_won == atoi(info::value_for_key(info.as_deref().unwrap_or(""), "num")) {
            return 0;
        }
        let info = ui_get_special_arena_info(ui, "final");
        match info {
            None => return tier + 1,
            Some(i) if level_won == atoi(info::value_for_key(&i, "num")) => return tier + 1,
            Some(_) => return -1,
        }
    }

    for level in tier * ARENAS_PER_TIER..(tier + 1) * ARENAS_PER_TIER {
        let (score, _skill) = ui_get_best_score(ui, imp, level);
        if score != 1 {
            return -1;
        }
    }
    tier + 1
}

/// `UI_ShowTierVideo`: true (once) if the video of `tier` hasn't been
/// shown yet; marks it shown.
pub fn ui_show_tier_video(imp: &mut dyn UiImport, tier: i32) -> bool {
    if tier <= 0 {
        return false;
    }

    let mut videos = imp.cvar_variable_string("g_spVideos");

    let key = format!("tier{tier}");
    if atoi(info::value_for_key(&videos, &key)) != 0 {
        return false;
    }

    set_info(imp, &mut videos, &key, "1");
    imp.cvar_set("g_spVideos", &videos);

    true
}

/// `UI_CanShowTierVideo`.
pub fn ui_can_show_tier_video(ui: &Ui, imp: &mut dyn UiImport, tier: i32) -> bool {
    if tier == 0 {
        return false;
    }

    if ui.uis.demoversion && tier != 8 {
        return false;
    }

    let videos = imp.cvar_variable_string("g_spVideos");
    atoi(info::value_for_key(&videos, &format!("tier{tier}"))) != 0
}

/// `UI_GetCurrentGame`: the next level the player has not won.
pub fn ui_get_current_game(ui: &Ui, imp: &mut dyn UiImport) -> i32 {
    if let Some(info) = ui_get_special_arena_info(ui, "training") {
        let level = atoi(info::value_for_key(&info, "num"));
        let (rank, _skill) = ui_get_best_score(ui, imp, level);
        if rank == 0 || rank > 1 {
            return level;
        }
    }

    for level in 0..ui.gameinfo.num_single_player_arenas {
        let (rank, _skill) = ui_get_best_score(ui, imp, level);
        if rank == 0 || rank > 1 {
            return level;
        }
    }

    match ui_get_special_arena_info(ui, "final") {
        None => -1,
        Some(info) => atoi(info::value_for_key(&info, "num")),
    }
}

/// `UI_NewGame`: clears the scores and sets the difficulty level.
pub fn ui_new_game(imp: &mut dyn UiImport) {
    for name in ["g_spScores1", "g_spScores2", "g_spScores3", "g_spScores4", "g_spScores5", "g_spAwards", "g_spVideos"]
    {
        imp.cvar_set(name, "");
    }
}

/// `UI_GetNumArenas`.
pub fn ui_get_num_arenas(ui: &Ui) -> i32 {
    ui.gameinfo.arena_infos.len() as i32
}

/// `UI_GetNumSPArenas`.
pub fn ui_get_num_sp_arenas(ui: &Ui) -> i32 {
    ui.gameinfo.num_single_player_arenas
}

/// `UI_GetNumSPTiers`.
pub fn ui_get_num_sp_tiers(ui: &Ui) -> i32 {
    ui.gameinfo.num_single_player_arenas / ARENAS_PER_TIER
}

/// `UI_GetNumBots`.
pub fn ui_get_num_bots(ui: &Ui) -> i32 {
    ui.gameinfo.bot_infos.len() as i32
}

/// `UI_SPUnlock_f` (`iamacheater`).
pub fn ui_sp_unlock_f(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // get scores for skill 1
    let mut scores = imp.cvar_variable_string("g_spScores1");

    // update scores
    let gi = &ui.gameinfo;
    for level in 0..gi.num_single_player_arenas + gi.num_special_single_player_arenas {
        set_info(imp, &mut scores, &format!("l{level}"), "1");
    }
    imp.cvar_set("g_spScores1", &scores);

    // unlock cinematics
    for tier in 1..=8 {
        ui_show_tier_video(imp, tier);
    }

    imp.print("All levels unlocked at skill level 1\n");

    crate::splevel::ui_sp_level_menu_reinit(ui, imp)
}

/// ioq3 fix: identify awards in the unlock message.
/// `UI_SPUnlockMedals_f` (`iamamonkey`).
pub fn ui_sp_unlock_medals_f(_ui: &mut Ui, imp: &mut dyn UiImport) {
    let mut award_data = imp.cvar_variable_string("g_spAwards");

    for n in 0..6 {
        set_info(imp, &mut award_data, &format!("a{n}"), "100");
    }

    imp.cvar_set("g_spAwards", &award_data);

    imp.print("All awards unlocked at 100\n");
}

/// ioq3 fix: use full-game menus regardless of the arena count.
/// `UI_InitGameinfo`.
pub fn ui_init_gameinfo(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.gameinfo.init_memory();
    ui_load_arenas(ui, imp)?;
    ui_load_bots(ui, imp)?;

    ui.uis.demoversion = false;
    Ok(())
}

#[cfg(test)]
impl State {
    /// `UI_ParseInfos` for the unit tests.
    pub(crate) fn parse_infos_for_test(&mut self, imp: &mut dyn UiImport, buf: &str) -> Vec<String> {
        self.parse_infos(imp, buf, MAX_ARENAS)
    }
}
