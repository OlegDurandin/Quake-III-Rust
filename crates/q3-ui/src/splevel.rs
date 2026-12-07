//! Port of `code/q3_ui/ui_splevel.c`: the single player CHOOSE LEVEL menu
//! (tiers of four levelshots, the bot opponents, the player's awards).

use q3_bg::ARENAS_PER_TIER;
use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::math::Vec4;
use q3_shared::strings::{atoi, clean_str, eq_nocase, truncate};
use q3_shared::MAX_QPATH;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::gameinfo::*;
use crate::local::*;
use crate::sppostgame::{UI_MEDAL_PIC_NAMES, UI_MEDAL_SOUNDS};
use crate::{qmenu, UiImport};

const ART_LEVELFRAME_FOCUS: &str = "menu/art/maps_select";
const ART_LEVELFRAME_SELECTED: &str = "menu/art/maps_selected";
const ART_ARROW: &str = "menu/art/narrow_0";
const ART_ARROW_FOCUS: &str = "menu/art/narrow_1";
const ART_MAP_UNKNOWN: &str = "menu/art/unknownmap";
const ART_MAP_COMPLETE: [&str; 5] = [
    "menu/art/level_complete1",
    "menu/art/level_complete2",
    "menu/art/level_complete3",
    "menu/art/level_complete4",
    "menu/art/level_complete5",
];
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FIGHT0: &str = "menu/art/fight_0";
const ART_FIGHT1: &str = "menu/art/fight_1";
const ART_RESET0: &str = "menu/art/reset_0";
const ART_RESET1: &str = "menu/art/reset_1";
const ART_CUSTOM0: &str = "menu/art/skirmish_0";
const ART_CUSTOM1: &str = "menu/art/skirmish_1";

const ID_LEFTARROW: i32 = 10;
const ID_PICTURE0: i32 = 11;
const ID_RIGHTARROW: i32 = 15;
const ID_PLAYERPIC: i32 = 16;
const ID_AWARD1: i32 = 17;
const ID_BACK: i32 = 23;
const ID_RESET: i32 = 24;
const ID_CUSTOM: i32 = 25;
const ID_NEXT: i32 = 26;

const PLAYER_Y: i32 = 314;
const AWARDS_Y: i32 = PLAYER_Y + 26;

/// The non-menu fields of `levelMenuInfo` plus the file's other statics
/// (`selectedArenaSet`, ..., which survive re-initialising the menu).
#[derive(Debug, Clone, Default)]
pub struct State {
    pub reinit: bool,

    /// `selectedArenaInfo` (`None` for the C NULL).
    pub selected_arena_info: Option<String>,
    pub num_maps: i32,
    /// `levelPicNames`: the names of the four map bitmaps.
    pub level_pic_names: [String; 4],
    pub level_names: [String; 4],
    pub level_scores: [i32; 4],
    pub level_scores_skill: [i32; 4],
    pub level_selected_pic: QHandle,
    pub level_focus_pic: QHandle,
    pub level_complete_pic: [QHandle; 5],

    pub player_model: String,
    pub player_pic_name: String,
    pub award_levels: [i32; 6],
    pub award_sounds: [SfxHandle; 6],

    pub num_bots: i32,
    pub bot_pics: [QHandle; 7],
    pub bot_names: [String; 7],

    // item indices of the menu
    item_leftarrow: usize,
    item_maps: [usize; 4],
    item_rightarrow: usize,
    item_player: usize,
    item_next: usize,

    // file statics
    pub selected_arena_set: i32,
    pub selected_arena: i32,
    pub current_set: i32,
    pub current_game: i32,
    pub training_tier: i32,
    pub final_tier: i32,
    pub min_tier: i32,
    pub max_tier: i32,
}

/// `PlayerIcon`: the icon shader name of a `model[/skin]`, falling back to
/// the default skin's icon.
fn player_icon(imp: &mut dyn UiImport, model_and_skin: &str) -> Q3Result<String> {
    let model_and_skin = truncate(model_and_skin, MAX_QPATH - 1);
    // ioq3 uses strrchr here instead of Q_strrchr (same result)
    let (model, skin) = match model_and_skin.rfind('/') {
        Some(i) => (&model_and_skin[..i], &model_and_skin[i + 1..]),
        None => (model_and_skin, "default"),
    };

    let icon_name = format!("models/players/{model}/icon_{skin}.tga");
    let icon_name = truncate(&icon_name, MAX_QPATH - 1).to_owned();

    if imp.r_register_shader_no_mip(&icon_name)? == 0 && !eq_nocase(skin, "default") {
        let icon_name = format!("models/players/{model}/icon_default.tga");
        return Ok(truncate(&icon_name, MAX_QPATH - 1).to_owned());
    }
    Ok(icon_name)
}

/// `PlayerIconHandle`.
fn player_icon_handle(imp: &mut dyn UiImport, model_and_skin: &str) -> Q3Result<QHandle> {
    let icon_name = player_icon(imp, model_and_skin)?;
    imp.r_register_shader_no_mip(&icon_name)
}

/// `UI_SPLevelMenu_SetBots`: the opponents of the selected arena (at most
/// 7).
fn ui_sp_level_menu_set_bots(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.splevel.num_bots = 0;
    if ui.splevel.selected_arena_set > ui.splevel.current_set {
        return Ok(());
    }

    let bots = info::value_for_key(ui.splevel.selected_arena_info.as_deref().unwrap_or(""), "bots").to_owned();
    let bots = truncate(&bots, q3_shared::MAX_INFO_STRING - 1);

    let mut p = bots;
    while !p.is_empty() && ui.splevel.num_bots < 7 {
        // skip spaces
        p = p.trim_start_matches(' ');
        // ioq3 fix: test `*p` (the C tested the pointer, which is never
        // NULL, so a trailing space added an empty bot name)
        if p.is_empty() {
            break;
        }

        // mark start of bot name, skip until space or null
        let end = p.find(' ').unwrap_or(p.len());
        let bot = &p[..end];
        p = if end < p.len() { &p[end + 1..] } else { &p[end..] };

        let mut bot_info = ui_get_bot_info_by_name(ui, bot);
        // ioq3 fix: an unknown bot shows the bot with the same number
        // instead of a "?"
        if bot_info.is_none() {
            bot_info = ui_get_bot_info_by_number(ui, imp, ui.splevel.num_bots);
        }

        let n = ui.splevel.num_bots as usize;
        let name = if let Some(bot_info) = bot_info {
            ui.splevel.bot_pics[n] = player_icon_handle(imp, info::value_for_key(&bot_info, "model"))?;
            truncate(info::value_for_key(&bot_info, "name"), 9).to_owned()
        } else {
            ui.splevel.bot_pics[n] = 0;
            truncate(bot, 9).to_owned()
        };
        ui.splevel.bot_names[n] = clean_str(&name);
        ui.splevel.num_bots += 1;
    }
    Ok(())
}

/// `UI_SPLevelMenu_SetMenuArena`: map `n` of the tier shows `arena_info`
/// (level `level`).
fn ui_sp_level_menu_set_menu_arena(
    ui: &mut Ui,
    imp: &mut dyn UiImport,
    n: usize,
    level: i32,
    arena_info: Option<&str>,
) -> Q3Result<()> {
    let map = truncate(info::value_for_key(arena_info.unwrap_or(""), "map"), MAX_QPATH - 1).to_owned();

    ui.splevel.level_names[n] = truncate(&map, 15).to_ascii_uppercase();

    let (score, skill) = ui_get_best_score(ui, imp, level);
    ui.splevel.level_scores[n] = score.min(8);
    ui.splevel.level_scores_skill[n] = skill;

    // ioq3 fix: Com_sprintf (bounded) instead of strcpy
    let mut pic = truncate(&format!("levelshots/{map}.tga"), MAX_QPATH - 1).to_owned();
    if imp.r_register_shader_no_mip(&pic)? == 0 {
        pic = ART_MAP_UNKNOWN.to_owned();
    }
    ui.splevel.level_pic_names[n] = pic.clone();

    let grayed = ui.splevel.selected_arena_set > ui.splevel.current_set;
    let it = &mut ui.menus[MenuId::SpLevel].items[ui.splevel.item_maps[n]];
    it.generic.name = Some(pic);
    it.bitmap_mut().shader = 0;
    if grayed {
        it.generic.flags |= QMF_GRAYED;
    } else {
        it.generic.flags &= !QMF_GRAYED;
    }

    it.generic.flags &= !QMF_INACTIVE;
    Ok(())
}

/// The training / final tier half of `UI_SPLevelMenu_SetMenuItems`: one
/// map, centered.
fn set_single_arena(ui: &mut Ui, imp: &mut dyn UiImport, special: &str) -> Q3Result<()> {
    let arena_info = ui_get_special_arena_info(ui, special);
    let level = atoi(info::value_for_key(arena_info.as_deref().unwrap_or(""), "num"));
    ui_sp_level_menu_set_menu_arena(ui, imp, 0, level, arena_info.as_deref())?;
    ui.splevel.selected_arena_info = arena_info;

    let maps = ui.splevel.item_maps;
    let m = &mut ui.menus[MenuId::SpLevel];
    m.items[maps[0]].generic.x = 256;
    qmenu::bitmap_init(&mut m.items[maps[0]]);
    m.items[maps[0]].generic.bottom += 32;
    ui.splevel.num_maps = 1;

    for n in 1..4 {
        let it = &mut m.items[maps[n]];
        it.generic.flags |= QMF_INACTIVE;
        it.generic.name = Some(String::new());
        it.bitmap_mut().shader = 0;
        ui.splevel.level_pic_names[n].clear();
    }
    Ok(())
}

/// `UI_SPLevelMenu_SetMenuItems`: shows the selected tier.
fn ui_sp_level_menu_set_menu_items(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let s = &mut ui.splevel;
    if s.selected_arena_set > s.current_set {
        s.selected_arena = -1;
    } else if s.selected_arena == -1 {
        s.selected_arena = 0;
    }

    if s.selected_arena_set == s.training_tier || s.selected_arena_set == s.final_tier {
        s.selected_arena = 0;
    }

    if s.selected_arena != -1 {
        imp.cvar_set_value("ui_spSelection", (s.selected_arena_set * ARENAS_PER_TIER + s.selected_arena) as f32);
    }

    if ui.splevel.selected_arena_set == ui.splevel.training_tier {
        set_single_arena(ui, imp, "training")?;
    } else if ui.splevel.selected_arena_set == ui.splevel.final_tier {
        set_single_arena(ui, imp, "final")?;
    } else {
        let maps = ui.splevel.item_maps;
        let m = &mut ui.menus[MenuId::SpLevel];
        m.items[maps[0]].generic.x = 46;
        qmenu::bitmap_init(&mut m.items[maps[0]]);
        m.items[maps[0]].generic.bottom += 18;
        ui.splevel.num_maps = 4;

        for n in 0..4 {
            let level = ui.splevel.selected_arena_set * ARENAS_PER_TIER + n as i32;
            let arena_info = ui_get_arena_info_by_number(ui, imp, level);
            ui_sp_level_menu_set_menu_arena(ui, imp, n, level, arena_info.as_deref())?;
        }

        if ui.splevel.selected_arena != -1 {
            let level = ui.splevel.selected_arena_set * ARENAS_PER_TIER + ui.splevel.selected_arena;
            ui.splevel.selected_arena_info = ui_get_arena_info_by_number(ui, imp, level);
        }
    }

    // enable/disable arrows when they are valid/invalid
    let s = &ui.splevel;
    let m = &mut ui.menus[MenuId::SpLevel];
    let left = &mut m.items[s.item_leftarrow].generic.flags;
    if s.selected_arena_set == s.min_tier {
        *left |= QMF_INACTIVE | QMF_HIDDEN;
    } else {
        *left &= !(QMF_INACTIVE | QMF_HIDDEN);
    }

    let right = &mut m.items[s.item_rightarrow].generic.flags;
    if s.selected_arena_set == s.max_tier {
        *right |= QMF_INACTIVE | QMF_HIDDEN;
    } else {
        *right &= !(QMF_INACTIVE | QMF_HIDDEN);
    }

    ui_sp_level_menu_set_bots(ui, imp)
}

/// `UI_SPLevelMenu_ResetDraw`.
fn ui_sp_level_menu_reset_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let lines = [
        "WARNING: This resets all of the",
        "single player game variables.",
        "Do this only if you want to",
        "start over from the beginning.",
    ];
    for (n, line) in lines.iter().enumerate() {
        ui.uis.draw_proportional_string(
            imp,
            SCREEN_WIDTH / 2,
            356 + PROP_HEIGHT * n as i32,
            line,
            UI_CENTER | UI_SMALLFONT,
            COLOR_YELLOW,
        );
    }
    Ok(())
}

/// `UI_SPLevelMenu_ResetAction`.
fn ui_sp_level_menu_reset_action(ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        return Ok(());
    }

    // clear game variables
    ui_new_game(imp);
    // ioq3 fix: select the first level when there is no training map
    if ui_get_special_arena_info(ui, "training").is_some() {
        imp.cvar_set_value("ui_spSelection", -4.0);
    } else {
        imp.cvar_set_value("ui_spSelection", 0.0);
    }

    // make the level select menu re-initialize
    ui_pop_menu(ui, imp)?;
    ui_sp_level_menu(ui, imp)
}

/// `UI_SPLevelMenu_ResetEvent`.
fn ui_sp_level_menu_reset_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    crate::confirm::ui_confirm_menu(
        ui,
        imp,
        "RESET GAME?",
        Some(ui_sp_level_menu_reset_draw),
        Some(ui_sp_level_menu_reset_action),
    )
}

/// `UI_SPLevelMenu_LevelEvent`.
fn ui_sp_level_menu_level_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    let s = &ui.splevel;
    if s.selected_arena_set == s.training_tier || s.selected_arena_set == s.final_tier {
        return Ok(());
    }

    ui.splevel.selected_arena = r.id - ID_PICTURE0;
    let level = ui.splevel.selected_arena_set * ARENAS_PER_TIER + ui.splevel.selected_arena;
    ui.splevel.selected_arena_info = ui_get_arena_info_by_number(ui, imp, level);
    ui_sp_level_menu_set_bots(ui, imp)?;

    imp.cvar_set_value("ui_spSelection", level as f32);
    Ok(())
}

/// `UI_SPLevelMenu_LeftArrowEvent`.
fn ui_sp_level_menu_left_arrow_event(
    ui: &mut Ui,
    imp: &mut dyn UiImport,
    _r: ItemRef,
    notification: i32,
) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    if ui.splevel.selected_arena_set == ui.splevel.min_tier {
        return Ok(());
    }

    ui.splevel.selected_arena_set -= 1;
    ui_sp_level_menu_set_menu_items(ui, imp)
}

/// `UI_SPLevelMenu_RightArrowEvent`.
fn ui_sp_level_menu_right_arrow_event(
    ui: &mut Ui,
    imp: &mut dyn UiImport,
    _r: ItemRef,
    notification: i32,
) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    if ui.splevel.selected_arena_set == ui.splevel.max_tier {
        return Ok(());
    }

    ui.splevel.selected_arena_set += 1;
    ui_sp_level_menu_set_menu_items(ui, imp)
}

/// `UI_SPLevelMenu_PlayerEvent`.
fn ui_sp_level_menu_player_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    crate::playersettings::ui_player_settings_menu(ui, imp)
}

/// `UI_SPLevelMenu_AwardEvent`.
fn ui_sp_level_menu_award_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    let n = (r.id - ID_AWARD1) as usize;
    imp.s_start_local_sound(ui.splevel.award_sounds[n], CHAN_ANNOUNCER)
}

/// `UI_SPLevelMenu_NextEvent`.
fn ui_sp_level_menu_next_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    if ui.splevel.selected_arena_set > ui.splevel.current_set {
        return Ok(());
    }

    if ui.splevel.selected_arena == -1 {
        ui.splevel.selected_arena = 0;
    }

    let arena_info = ui.splevel.selected_arena_info.clone().unwrap_or_default();
    crate::spskill::ui_sp_skill_menu(ui, imp, &arena_info)
}

/// `UI_SPLevelMenu_BackEvent`.
fn ui_sp_level_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    if ui.splevel.selected_arena == -1 {
        ui.splevel.selected_arena = 0;
    }

    ui_pop_menu(ui, imp)
}

/// `UI_SPLevelMenu_CustomEvent`.
fn ui_sp_level_menu_custom_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    crate::startserver::ui_start_server_menu(ui, imp, false)
}

/// `UI_SPLevelMenu_MenuDraw`.
fn ui_sp_level_menu_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    if ui.splevel.reinit {
        ui_pop_menu(ui, imp)?;
        return ui_sp_level_menu(ui, imp);
    }

    // draw player name
    let name = clean_str(truncate(&imp.cvar_variable_string("name"), 31));
    ui.uis.draw_proportional_string(imp, 320, PLAYER_Y, &name, UI_CENTER | UI_SMALLFONT, COLOR_ORANGE);

    // check for model changes
    let buf = truncate(&imp.cvar_variable_string("model"), q3_shared::MAX_INFO_VALUE - 1).to_owned();
    if !eq_nocase(&buf, &ui.splevel.player_model) {
        ui.splevel.player_model = truncate(&buf, MAX_QPATH - 1).to_owned();
        let model = ui.splevel.player_model.clone();
        ui.splevel.player_pic_name = player_icon(imp, &model)?;
        let it = &mut ui.menus[MenuId::SpLevel].items[ui.splevel.item_player];
        it.generic.name = Some(ui.splevel.player_pic_name.clone());
        it.bitmap_mut().shader = 0;
    }

    // standard menu drawing
    qmenu::menu_draw(ui, imp, MenuId::SpLevel)?;

    let uis = &ui.uis;
    let s = &ui.splevel;

    // draw player award levels
    let y = AWARDS_Y;
    let mut i = 0;
    for &level in &s.award_levels {
        if level > 0 {
            let x = if i & 1 != 0 { 224 - (i - 1) / 2 * (48 + 16) } else { 368 + i / 2 * (48 + 16) };
            i += 1;

            if level == 1 {
                continue;
            }

            let string = if level >= 1_000_000 {
                format!("{}m", level / 1_000_000)
            } else if level >= 1000 {
                format!("{}k", level / 1000)
            } else {
                format!("{level}")
            };

            uis.draw_string(imp, x + 24, y + 48, &string, UI_CENTER, COLOR_YELLOW);
        }
    }

    uis.draw_proportional_string(
        imp,
        18,
        38,
        &format!("Tier {}", s.selected_arena_set + 1),
        UI_LEFT | UI_SMALLFONT,
        COLOR_ORANGE,
    );

    let m = &ui.menus[MenuId::SpLevel];
    for n in 0..s.num_maps as usize {
        let g = &m.items[s.item_maps[n]].generic;
        uis.fill_rect(imp, g.x as f32, (g.y + 96) as f32, 128.0, 18.0, COLOR_BLACK);
    }

    if s.selected_arena_set > s.current_set {
        uis.draw_proportional_string(imp, 320, 216, "ACCESS DENIED", UI_CENTER | UI_BIGFONT, COLOR_RED);
        return Ok(());
    }

    // show levelshots for levels of current tier
    let mut color: Vec4 = COLOR_WHITE;
    color[3] = 0.5 + 0.5 * ((uis.realtime / PULSE_DIVISOR) as f32).sin();
    let at_cursor = m.item_at_cursor();
    for n in 0..s.num_maps as usize {
        let g = &m.items[s.item_maps[n]].generic;
        let (x, y) = (g.x, g.y);

        uis.draw_string(imp, x + 64, y + 96, &s.level_names[n], UI_CENTER | UI_SMALLFONT, COLOR_ORANGE);

        if s.level_scores[n] == 1 {
            let pic = s.level_complete_pic[(s.level_scores_skill[n] - 1) as usize];
            uis.draw_handle_pic(imp, x as f32, y as f32, 128.0, 96.0, pic);
        }

        if n as i32 == s.selected_arena {
            if at_cursor == Some(s.item_maps[n]) {
                imp.r_set_color(Some(color));
            }
            uis.draw_handle_pic(
                imp,
                (x - 1) as f32,
                (y - 1) as f32,
                130.0,
                (130 - 14) as f32,
                s.level_selected_pic,
            );
            imp.r_set_color(None);
        } else if at_cursor == Some(s.item_maps[n]) {
            imp.r_set_color(Some(color));
            uis.draw_handle_pic(imp, (x - 31) as f32, (y - 30) as f32, 256.0, (256 - 27) as f32, s.level_focus_pic);
            imp.r_set_color(None);
        }
    }

    // show map name and long name of selected level
    let mut y = 192;
    let sel = s.selected_arena_info.as_deref().unwrap_or("");
    let buf = truncate(info::value_for_key(sel, "map"), 19).to_ascii_uppercase();
    let string = format!("{buf}: {}", info::value_for_key(sel, "longname"));
    uis.draw_proportional_string(imp, 320, y, truncate(&string, 63), UI_CENTER | UI_SMALLFONT, COLOR_ORANGE);

    // draw bot opponents
    y += 24;
    let pad = (7 - s.num_bots) * (64 + 26) / 2;
    for n in 0..s.num_bots {
        let x = 18 + pad + (64 + 26) * n;
        let pic = s.bot_pics[n as usize];
        if pic != 0 {
            uis.draw_handle_pic(imp, x as f32, y as f32, 64.0, 64.0, pic);
        } else {
            uis.fill_rect(imp, x as f32, y as f32, 64.0, 64.0, COLOR_BLACK);
            uis.draw_proportional_string(imp, x + 22, y + 18, "?", UI_BIGFONT, COLOR_ORANGE);
        }
        uis.draw_string(imp, x, y + 64, &s.bot_names[n as usize], UI_SMALLFONT | UI_LEFT, COLOR_ORANGE);
    }
    Ok(())
}

/// `UI_SPLevelMenu_Cache`.
pub fn ui_sp_level_menu_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_LEVELFRAME_FOCUS, ART_LEVELFRAME_SELECTED, ART_ARROW, ART_ARROW_FOCUS, ART_MAP_UNKNOWN] {
        imp.r_register_shader_no_mip(name)?;
    }
    for name in ART_MAP_COMPLETE {
        imp.r_register_shader_no_mip(name)?;
    }
    for name in [ART_BACK0, ART_BACK1, ART_FIGHT0, ART_FIGHT1, ART_RESET0, ART_RESET1, ART_CUSTOM0, ART_CUSTOM1] {
        imp.r_register_shader_no_mip(name)?;
    }

    for n in 0..6 {
        imp.r_register_shader_no_mip(UI_MEDAL_PIC_NAMES[n])?;
        ui.splevel.award_sounds[n] = imp.s_register_sound(UI_MEDAL_SOUNDS[n], false)?;
    }

    let s = &mut ui.splevel;
    s.level_selected_pic = imp.r_register_shader_no_mip(ART_LEVELFRAME_SELECTED)?;
    s.level_focus_pic = imp.r_register_shader_no_mip(ART_LEVELFRAME_FOCUS)?;
    for (n, name) in ART_MAP_COMPLETE.iter().enumerate() {
        s.level_complete_pic[n] = imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// A left justified bitmap button of the menu.
#[allow(clippy::too_many_arguments)]
fn bitmap_item(
    name: Option<&str>,
    focuspic: Option<&str>,
    flags: u32,
    x: i32,
    y: i32,
    id: i32,
    callback: Option<ItemCallback>,
    width: i32,
    height: i32,
) -> MenuItem {
    MenuItem::new(
        MenuCommon { name: name.map(Into::into), flags, x, y, id, callback, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width, height, focuspic: focuspic.map(Into::into), ..Default::default() }),
    )
}

/// `UI_SPLevelMenu_Init`.
fn ui_sp_level_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let skill = imp.cvar_variable_value("g_spSkill") as i32;
    if !(1..=5).contains(&skill) {
        imp.cvar_set("g_spSkill", "2");
    }

    // memset( &levelMenuInfo, 0, ... ): the file statics stay
    let statics = std::mem::take(&mut ui.splevel);
    ui.splevel = State {
        selected_arena_set: statics.selected_arena_set,
        selected_arena: statics.selected_arena,
        current_set: statics.current_set,
        current_game: statics.current_game,
        training_tier: statics.training_tier,
        final_tier: statics.final_tier,
        min_tier: statics.min_tier,
        max_tier: statics.max_tier,
        ..Default::default()
    };
    ui.menus[MenuId::SpLevel] = Menu::default();
    {
        let m = &mut ui.menus[MenuId::SpLevel];
        m.fullscreen = true;
        m.wrap_around = true;
        m.draw = Some(ui_sp_level_menu_menu_draw);
    }

    ui_sp_level_menu_cache(ui, imp)?;

    let model = truncate(&imp.cvar_variable_string("model"), MAX_QPATH - 1).to_owned();
    ui.splevel.player_pic_name = player_icon(imp, &model)?;
    ui.splevel.player_model = model;

    for (n, level) in ui.splevel.award_levels.iter_mut().enumerate() {
        *level = ui_get_award_level(imp, n as i32);
    }
    let frags = &mut ui.splevel.award_levels[AWARD_FRAGS as usize];
    *frags = 100 * (*frags / 100);

    let m = &mut ui.menus[MenuId::SpLevel];
    let s = &mut ui.splevel;

    // item_banner
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "CHOOSE LEVEL".into(), color: COLOR_RED, style: UI_CENTER }),
        ),
    )?;

    s.item_leftarrow = m.add_item(
        imp,
        bitmap_item(
            Some(ART_ARROW),
            Some(ART_ARROW_FOCUS),
            QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            18,
            64,
            ID_LEFTARROW,
            Some(ui_sp_level_menu_left_arrow_event),
            16,
            114,
        ),
    )?;

    for (n, slot) in s.item_maps.iter_mut().enumerate() {
        *slot = m.add_item(
            imp,
            bitmap_item(
                Some(""),
                None,
                QMF_LEFT_JUSTIFY,
                46 + 140 * n as i32,
                64,
                ID_PICTURE0 + n as i32,
                Some(ui_sp_level_menu_level_event),
                128,
                96,
            ),
        )?;
    }
    for &i in &s.item_maps {
        m.items[i].generic.bottom += 18;
    }

    s.item_rightarrow = m.add_item(
        imp,
        bitmap_item(
            Some(ART_ARROW),
            Some(ART_ARROW_FOCUS),
            QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            606,
            64,
            ID_RIGHTARROW,
            Some(ui_sp_level_menu_right_arrow_event),
            -16,
            114,
        ),
    )?;

    s.item_player = m.add_item(
        imp,
        bitmap_item(
            Some(&s.player_pic_name),
            None,
            QMF_LEFT_JUSTIFY | QMF_MOUSEONLY,
            288,
            AWARDS_Y,
            ID_PLAYERPIC,
            Some(ui_sp_level_menu_player_event),
            64,
            64,
        ),
    )?;

    let y = AWARDS_Y;
    let mut count = 0;
    for n in 0..6 {
        if s.award_levels[n] != 0 {
            let x = if count & 1 != 0 { 224 - (count - 1) / 2 * (48 + 16) } else { 368 + count / 2 * (48 + 16) };

            m.add_item(
                imp,
                bitmap_item(
                    Some(UI_MEDAL_PIC_NAMES[n]),
                    None,
                    QMF_LEFT_JUSTIFY | QMF_SILENT | QMF_MOUSEONLY,
                    x,
                    y,
                    ID_AWARD1 + n as i32,
                    Some(ui_sp_level_menu_award_event),
                    48,
                    48,
                ),
            )?;
            count += 1;
        }
    }

    m.add_item(
        imp,
        bitmap_item(
            Some(ART_BACK0),
            Some(ART_BACK1),
            QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            0,
            480 - 64,
            ID_BACK,
            Some(ui_sp_level_menu_back_event),
            128,
            64,
        ),
    )?;

    m.add_item(
        imp,
        bitmap_item(
            Some(ART_RESET0),
            Some(ART_RESET1),
            QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            170,
            480 - 64,
            ID_RESET,
            Some(ui_sp_level_menu_reset_event),
            128,
            64,
        ),
    )?;

    m.add_item(
        imp,
        bitmap_item(
            Some(ART_CUSTOM0),
            Some(ART_CUSTOM1),
            QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            342,
            480 - 64,
            ID_CUSTOM,
            Some(ui_sp_level_menu_custom_event),
            128,
            64,
        ),
    )?;

    s.item_next = m.add_item(
        imp,
        bitmap_item(
            Some(ART_FIGHT0),
            Some(ART_FIGHT1),
            QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
            640,
            480 - 64,
            ID_NEXT,
            Some(ui_sp_level_menu_next_event),
            128,
            64,
        ),
    )?;

    // item_null
    m.add_item(imp, bitmap_item(None, None, QMF_LEFT_JUSTIFY | QMF_MOUSEONLY | QMF_SILENT, 0, 0, 0, None, 640, 480))?;

    let buf = truncate(&imp.cvar_variable_string("ui_spSelection"), MAX_QPATH - 1).to_owned();
    if !buf.is_empty() {
        let n = atoi(&buf);
        s.selected_arena_set = n / ARENAS_PER_TIER;
        s.selected_arena = n % ARENAS_PER_TIER;
    } else {
        s.selected_arena_set = s.current_set;
        s.selected_arena = s.current_game;
    }

    ui_sp_level_menu_set_menu_items(ui, imp)
}

/// `UI_SPLevelMenu`.
pub fn ui_sp_level_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let training_level;

    ui.splevel.training_tier = -1;
    if let Some(arena_info) = ui_get_special_arena_info(ui, "training") {
        ui.splevel.min_tier = ui.splevel.training_tier;
        training_level = atoi(info::value_for_key(&arena_info, "num"));
    } else {
        ui.splevel.min_tier = 0;
        training_level = -2;
    }

    ui.splevel.final_tier = ui_get_num_sp_tiers(ui);
    if ui_get_special_arena_info(ui, "final").is_some() {
        ui.splevel.max_tier = ui.splevel.final_tier;
    } else {
        ui.splevel.max_tier = (ui.splevel.final_tier - 1).max(ui.splevel.min_tier);
    }

    let mut level = ui_get_current_game(ui, imp);
    if level == -1 {
        level = ui_get_num_sp_arenas(ui) - 1;
        if ui.splevel.max_tier == ui.splevel.final_tier {
            level += 1;
        }
    }

    if level == training_level {
        ui.splevel.current_set = -1;
        ui.splevel.current_game = 0;
    } else {
        ui.splevel.current_set = level / ARENAS_PER_TIER;
        ui.splevel.current_game = level % ARENAS_PER_TIER;
    }

    ui_sp_level_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::SpLevel)?;
    let next = ui.splevel.item_next;
    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::SpLevel, next)
}

/// `UI_SPLevelMenu_f` (`levelselect`).
pub fn ui_sp_level_menu_f(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.key_set_catcher(KEYCATCH_UI);
    ui.uis.stack.clear();
    ui_sp_level_menu(ui, imp)
}

/// `UI_SPLevelMenu_ReInit`.
pub fn ui_sp_level_menu_reinit(ui: &mut Ui, _imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.splevel.reinit = true;
    Ok(())
}
