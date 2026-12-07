//! Port of `code/q3_ui/ui_sppostgame.c`: the single player postgame menu
//! shown over the podium (place names, the award presentation, the tier
//! cinematics and the REPLAY / NEXT / MENU buttons), brought up by the
//! game's `postgame` command.

use q3_bg::{ARENAS_PER_TIER, CS_PLAYERS, RANK_TIED_FLAG};
use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::strings::{atoi, clean_str, truncate};
use q3_shared::{CS_SERVERINFO, CS_SYSTEMINFO, ExecWhen, MAX_QPATH};

use crate::atoms::{ui_argv, ui_pop_menu, ui_proportional_string_width, ui_push_menu};
use crate::gameinfo::*;
use crate::local::keys::*;
use crate::local::*;
use crate::{qmenu, UiImport};

const MAX_SCOREBOARD_CLIENTS: usize = 8;

const AWARD_PRESENTATION_TIME: i32 = 2000;

const ART_MENU0: &str = "menu/art/menu_0";
const ART_MENU1: &str = "menu/art/menu_1";
const ART_REPLAY0: &str = "menu/art/replay_0";
const ART_REPLAY1: &str = "menu/art/replay_1";
const ART_NEXT0: &str = "menu/art/next_0";
const ART_NEXT1: &str = "menu/art/next_1";

const ID_AGAIN: i32 = 10;
const ID_NEXT: i32 = 11;
const ID_MENU: i32 = 12;

// the item indices of `postgameMenuInfo`
const ITEM_MENU: usize = 0;
const ITEM_AGAIN: usize = 1;
const ITEM_NEXT: usize = 2;

/// `ui_medalNames`.
pub const UI_MEDAL_NAMES: [&str; 6] = ["Accuracy", "Impressive", "Excellent", "Gauntlet", "Frags", "Perfect"];
/// `ui_medalPicNames`.
pub const UI_MEDAL_PIC_NAMES: [&str; 6] = [
    "menu/medals/medal_accuracy",
    "menu/medals/medal_impressive",
    "menu/medals/medal_excellent",
    "menu/medals/medal_gauntlet",
    "menu/medals/medal_frags",
    "menu/medals/medal_victory",
];
/// `ui_medalSounds`.
pub const UI_MEDAL_SOUNDS: [&str; 6] = [
    "sound/feedback/accuracy.wav",
    "sound/feedback/impressive_a.wav",
    "sound/feedback/excellent_a.wav",
    "sound/feedback/gauntlet.wav",
    "sound/feedback/frags.wav",
    "sound/feedback/perfect.wav",
];

/// `medalLocations`.
const MEDAL_LOCATIONS: [i32; 6] = [144, 448, 88, 504, 32, 560];

/// The non-menu fields of `postgameMenuInfo` and the static `arenainfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub phase: i32,
    pub ignore_keys_time: i32,
    pub starttime: i32,
    pub scoreboardtime: i32,
    pub server_id: i32,

    pub client_nums: [i32; MAX_SCOREBOARD_CLIENTS],
    pub ranks: [i32; MAX_SCOREBOARD_CLIENTS],
    pub scores: [i32; MAX_SCOREBOARD_CLIENTS],

    pub place_names: [String; 3],

    pub level: i32,
    pub num_clients: i32,
    pub won: i32,
    pub num_awards: i32,
    pub awards_earned: [i32; 6],
    pub awards_levels: [i32; 6],
    pub played_sound: [bool; 6],
    pub last_tier: i32,
    pub winner_sound: SfxHandle,

    /// The static `arenainfo` (not cleared with the menu).
    pub arenainfo: String,
}

/// `UI_SPPostgameMenu_AgainEvent`.
fn ui_sp_postgame_menu_again_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)?;
    imp.cmd_execute_text(ExecWhen::Append, "map_restart 0\n");
    Ok(())
}

/// `UI_SPPostgameMenu_NextEvent`.
fn ui_sp_postgame_menu_next_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)?;

    // handle specially if we just won the training map
    let mut level = if ui.sppostgame.won == 0 { 0 } else { ui.sppostgame.level + 1 };
    let level_set = level / ARENAS_PER_TIER;

    let mut current_level = ui_get_current_game(ui, imp);
    if current_level == -1 {
        current_level = ui.sppostgame.level;
    }
    let current_set = current_level / ARENAS_PER_TIER;

    if level_set > current_set || level_set == ui_get_num_sp_tiers(ui) {
        level = current_level;
    }

    let Some(arena_info) = ui_get_arena_info_by_number(ui, imp, level) else { return Ok(()) };

    crate::sparena::ui_sp_arena_start(ui, imp, &arena_info)
}

/// `UI_SPPostgameMenu_MenuEvent`.
fn ui_sp_postgame_menu_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)?;
    imp.cmd_execute_text(ExecWhen::Append, "disconnect; levelselect\n");
    Ok(())
}

/// `UI_SPPostgameMenu_MenuKey`: a key skips the podium (phase 1) and the
/// award presentation (phase 2); escape does nothing.
fn ui_sp_postgame_menu_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    let realtime = ui.uis.realtime;
    let s = &mut ui.sppostgame;
    if realtime < s.ignore_keys_time {
        return Ok(0);
    }

    if s.phase == 1 {
        imp.cmd_execute_text(ExecWhen::Append, "abort_podium\n");
        s.phase = 2;
        s.starttime = realtime;
        s.ignore_keys_time = realtime + 250;
        return Ok(0);
    }

    if s.phase == 2 {
        s.phase = 3;
        s.starttime = realtime;
        s.ignore_keys_time = realtime + 250;
        return Ok(0);
    }

    if key == K_ESCAPE || key == K_MOUSE2 {
        return Ok(0);
    }

    qmenu::menu_default_key(ui, imp, MenuId::SpPostgame, key)
}

/// `UI_SPPostgameMenu_DrawAwardsMedals`: the first `max` awards earned.
fn ui_sp_postgame_menu_draw_awards_medals(ui: &mut Ui, imp: &mut dyn UiImport, max: i32) -> Q3Result<()> {
    for n in 0..max as usize {
        let x = MEDAL_LOCATIONS[n];
        let y = 64;
        let medal = ui.sppostgame.awards_earned[n];
        let amount = ui.sppostgame.awards_levels[n];

        ui.uis.draw_named_pic(imp, x as f32, y as f32, 48.0, 48.0, UI_MEDAL_PIC_NAMES[medal as usize])?;

        let buf = if medal == AWARD_ACCURACY {
            format!("{amount}%")
        } else {
            if amount == 1 {
                continue;
            }
            format!("{amount}")
        };

        // char buf[16]
        ui.uis.draw_string(imp, x + 24, y + 52, truncate(&buf, 15), UI_CENTER, COLOR_YELLOW);
    }
    Ok(())
}

/// `UI_SPPostgameMenu_DrawAwardsPresentation`: the award of `timer`,
/// fading out, with its sound played once.
fn ui_sp_postgame_menu_draw_awards_presentation(ui: &mut Ui, imp: &mut dyn UiImport, timer: i32) -> Q3Result<()> {
    let award_num = (timer / AWARD_PRESENTATION_TIME) as usize;
    let atimer = timer % AWARD_PRESENTATION_TIME;

    let color = [
        1.0,
        1.0,
        1.0,
        (AWARD_PRESENTATION_TIME - atimer) as f32 / AWARD_PRESENTATION_TIME as f32,
    ];
    let earned = ui.sppostgame.awards_earned[award_num] as usize;
    ui.uis.draw_proportional_string(imp, 320, 64, UI_MEDAL_NAMES[earned], UI_CENTER, color);

    ui_sp_postgame_menu_draw_awards_medals(ui, imp, award_num as i32 + 1)?;

    if !ui.sppostgame.played_sound[award_num] {
        ui.sppostgame.played_sound[award_num] = true;
        let sfx = imp.s_register_sound(UI_MEDAL_SOUNDS[earned], false)?;
        imp.s_start_local_sound(sfx, CHAN_ANNOUNCER)?;
    }
    Ok(())
}

/// The name of player `client_num` from its configstring.
fn player_name(imp: &mut dyn UiImport, client_num: i32) -> String {
    let info = imp.get_config_string(CS_PLAYERS as i32 + client_num).unwrap_or_default();
    clean_str(truncate(info::value_for_key(&info, "n"), 63))
}

/// `UI_SPPostgameMenu_MenuDrawScoreLine`.
fn ui_sp_postgame_menu_menu_draw_score_line(ui: &mut Ui, imp: &mut dyn UiImport, mut n: i32, y: i32) {
    let s = &ui.sppostgame;
    if n > s.num_clients + 1 {
        n -= s.num_clients + 2;
    }

    if n >= s.num_clients {
        return;
    }

    let mut rank = s.ranks[n as usize];
    if rank & RANK_TIED_FLAG != 0 {
        ui.uis.draw_string(imp, 640 - 31 * SMALLCHAR_WIDTH, y, "(tie)", UI_LEFT | UI_SMALLFONT, COLOR_WHITE);
        rank &= !RANK_TIED_FLAG;
    }
    let name = player_name(imp, s.client_nums[n as usize]);

    let line = format!("#{}: {:<16} {:>2}", rank + 1, name, s.scores[n as usize]);
    ui.uis.draw_string(imp, 640 - 25 * SMALLCHAR_WIDTH, y, &line, UI_LEFT | UI_SMALLFONT, COLOR_WHITE);
}

/// `UI_SPPostgameMenu_MenuDraw`.
fn ui_sp_postgame_menu_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let info = imp.get_config_string(CS_SYSTEMINFO as i32).unwrap_or_default();
    let server_id = atoi(info::value_for_key(&info, "sv_serverid"));
    if server_id != ui.sppostgame.server_id {
        return ui_pop_menu(ui, imp);
    }

    // phase 1
    let s = &ui.sppostgame;
    if s.num_clients > 2 {
        ui.uis.draw_proportional_string(imp, 510, 480 - 64 - PROP_HEIGHT, &s.place_names[2], UI_CENTER, COLOR_WHITE);
    }
    ui.uis.draw_proportional_string(imp, 130, 480 - 64 - PROP_HEIGHT, &s.place_names[1], UI_CENTER, COLOR_WHITE);
    ui.uis.draw_proportional_string(imp, 320, 480 - 64 - 2 * PROP_HEIGHT, &s.place_names[0], UI_CENTER, COLOR_WHITE);

    let realtime = ui.uis.realtime;
    if ui.sppostgame.phase == 1 {
        let s = &mut ui.sppostgame;
        let timer = realtime - s.starttime;

        if timer >= 1000 && s.winner_sound != 0 {
            imp.s_start_local_sound(s.winner_sound, CHAN_ANNOUNCER)?;
            s.winner_sound = 0;
        }

        if timer < 5000 {
            return Ok(());
        }
        s.phase = 2;
        s.starttime = realtime;
    }

    // phase 2
    if ui.sppostgame.phase == 2 {
        let s = &mut ui.sppostgame;
        let timer = realtime - s.starttime;
        if timer >= s.num_awards * AWARD_PRESENTATION_TIME {
            if timer < 5000 {
                return Ok(());
            }

            s.phase = 3;
            s.starttime = realtime;
        } else {
            ui_sp_postgame_menu_draw_awards_presentation(ui, imp, timer)?;
        }
    }

    // phase 3
    if ui.sppostgame.phase == 3 {
        let won = ui.sppostgame.won;
        if ui.uis.demoversion {
            if won == 1 && ui_show_tier_video(imp, 8) {
                imp.cvar_set("nextmap", "");
                imp.cmd_execute_text(ExecWhen::Append, "disconnect; cinematic demoEnd.RoQ\n");
                return Ok(());
            }
        } else if won > -1 && ui_show_tier_video(imp, won + 1) {
            if won == ui.sppostgame.last_tier {
                imp.cvar_set("nextmap", "");
                imp.cmd_execute_text(ExecWhen::Append, "disconnect; cinematic end.RoQ\n");
                return Ok(());
            }

            imp.cvar_set_value("ui_spSelection", (won * ARENAS_PER_TIER) as f32);
            imp.cvar_set("nextmap", "levelselect");
            imp.cmd_execute_text(ExecWhen::Append, &format!("disconnect; cinematic tier{}.RoQ\n", won + 1));
            return Ok(());
        }

        for item in [ITEM_AGAIN, ITEM_NEXT, ITEM_MENU] {
            ui.menus[MenuId::SpPostgame].items[item].generic.flags &= !QMF_INACTIVE;
        }

        let num_awards = ui.sppostgame.num_awards;
        ui_sp_postgame_menu_draw_awards_medals(ui, imp, num_awards)?;

        qmenu::menu_draw(ui, imp, MenuId::SpPostgame)?;
    }

    // draw the scoreboard
    if imp.cvar_variable_value("ui_spScoreboard") == 0.0 {
        return Ok(());
    }

    let s = &ui.sppostgame;
    let timer = realtime - s.scoreboardtime;
    let n = if s.num_clients <= 3 { 0 } else { timer / 1500 % (s.num_clients + 2) };
    ui_sp_postgame_menu_menu_draw_score_line(ui, imp, n, 0);
    ui_sp_postgame_menu_menu_draw_score_line(ui, imp, n + 1, SMALLCHAR_HEIGHT);
    ui_sp_postgame_menu_menu_draw_score_line(ui, imp, n + 2, 2 * SMALLCHAR_HEIGHT);
    Ok(())
}

/// `UI_SPPostgameMenu_Cache`.
pub fn ui_sp_postgame_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let buildscript = imp.cvar_variable_value("com_buildscript") != 0.0;

    for name in [ART_MENU0, ART_MENU1, ART_REPLAY0, ART_REPLAY1, ART_NEXT0, ART_NEXT1] {
        imp.r_register_shader_no_mip(name)?;
    }
    for n in 0..6 {
        imp.r_register_shader_no_mip(UI_MEDAL_PIC_NAMES[n])?;
        imp.s_register_sound(UI_MEDAL_SOUNDS[n], false)?;
    }

    if buildscript {
        imp.s_register_sound("music/loss.wav", false)?;
        imp.s_register_sound("music/win.wav", false)?;
        imp.s_register_sound("sound/player/announce/youwin.wav", false)?;
    }
    Ok(())
}

/// `UI_SPPostgameMenu_Init`.
fn ui_sp_postgame_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    {
        let m = &mut ui.menus[MenuId::SpPostgame];
        m.wrap_around = true;
        m.key = Some(ui_sp_postgame_menu_menu_key);
        m.draw = Some(ui_sp_postgame_menu_menu_draw);
    }
    ui.sppostgame.ignore_keys_time = ui.uis.realtime + 1500;

    ui_sp_postgame_menu_cache(ui, imp)?;

    let button = |name: &str, focuspic: &str, justify: u32, x: i32, id: i32, callback: ItemCallback| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: justify | QMF_PULSEIFFOCUS | QMF_INACTIVE,
                x,
                y: 480 - 64,
                callback: Some(callback),
                id,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };

    let m = &mut ui.menus[MenuId::SpPostgame];
    m.add_item(imp, button(ART_MENU0, ART_MENU1, QMF_LEFT_JUSTIFY, 0, ID_MENU, ui_sp_postgame_menu_menu_event))?;
    m.add_item(imp, button(ART_REPLAY0, ART_REPLAY1, QMF_CENTER_JUSTIFY, 320, ID_AGAIN, ui_sp_postgame_menu_again_event))?;
    m.add_item(imp, button(ART_NEXT0, ART_NEXT1, QMF_RIGHT_JUSTIFY, 640, ID_NEXT, ui_sp_postgame_menu_next_event))?;
    Ok(())
}

/// `Prepname`: the name of the player in place `index`, cut to fit 256
/// pixels.
fn prepname(ui: &mut Ui, imp: &mut dyn UiImport, index: usize) {
    let mut name: Vec<char> = player_name(imp, ui.sppostgame.client_nums[index]).chars().collect();

    while !name.is_empty() && ui_proportional_string_width(&name.iter().collect::<String>()) > 256 {
        name.pop();
    }

    ui.sppostgame.place_names[index] = name.into_iter().collect();
}

/// `UI_SPPostgameMenu_f` (`postgame`): `postgame <numClients>
/// <playerClientNum> <accuracy> <impressive> <excellent> <gauntlet>
/// <frags> <perfect>` followed by `<clientNum> <rank> <score>` per
/// client. Records the result and the awards and shows the menu.
pub fn ui_sp_postgame_menu_f(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::SpPostgame] = Menu::default();
    let arenainfo = std::mem::take(&mut ui.sppostgame.arenainfo);
    ui.sppostgame = State { arenainfo, ..Default::default() };

    let info = imp.get_config_string(CS_SYSTEMINFO as i32).unwrap_or_default();
    ui.sppostgame.server_id = atoi(info::value_for_key(&info, "sv_serverid"));

    let info = imp.get_config_string(CS_SERVERINFO as i32).unwrap_or_default();
    let map = truncate(info::value_for_key(&info, "mapname"), MAX_QPATH - 1).to_owned();
    let Some(arena) = ui_get_arena_info_by_map(ui, &map) else { return Ok(()) };
    ui.sppostgame.arenainfo = truncate(&arena, q3_shared::MAX_INFO_VALUE - 1).to_owned();

    let s = &mut ui.sppostgame;
    s.level = atoi(info::value_for_key(&s.arenainfo, "num"));

    s.num_clients = atoi(&ui_argv(imp, 1));
    let player_client_num = atoi(&ui_argv(imp, 2));
    let mut player_game_rank = 8; // in case they ended game as a spectator

    if s.num_clients > MAX_SCOREBOARD_CLIENTS as i32 {
        s.num_clients = MAX_SCOREBOARD_CLIENTS as i32;
    }

    for n in 0..s.num_clients.max(0) as usize {
        let base = 8 + n as i32 * 3;
        s.client_nums[n] = atoi(&ui_argv(imp, base + 1));
        s.ranks[n] = atoi(&ui_argv(imp, base + 2));
        s.scores[n] = atoi(&ui_argv(imp, base + 3));

        if s.client_nums[n] == player_client_num {
            player_game_rank = (s.ranks[n] & !RANK_TIED_FLAG) + 1;
        }
    }

    ui_set_best_score(imp, s.level, player_game_rank);

    // process award stats and prepare presentation data
    let mut award_values = [0; 6];
    award_values[AWARD_ACCURACY as usize] = atoi(&ui_argv(imp, 3));
    award_values[AWARD_IMPRESSIVE as usize] = atoi(&ui_argv(imp, 4));
    award_values[AWARD_EXCELLENT as usize] = atoi(&ui_argv(imp, 5));
    award_values[AWARD_GAUNTLET as usize] = atoi(&ui_argv(imp, 6));
    award_values[AWARD_FRAGS as usize] = atoi(&ui_argv(imp, 7));
    award_values[AWARD_PERFECT as usize] = atoi(&ui_argv(imp, 8));

    s.num_awards = 0;
    let earn = |s: &mut State, award: i32, level: i32| {
        s.awards_earned[s.num_awards as usize] = award;
        s.awards_levels[s.num_awards as usize] = level;
        s.num_awards += 1;
    };

    if award_values[AWARD_ACCURACY as usize] >= 50 {
        ui_log_award_data(imp, AWARD_ACCURACY, 1);
        earn(s, AWARD_ACCURACY, award_values[AWARD_ACCURACY as usize]);
    }

    for award in [AWARD_IMPRESSIVE, AWARD_EXCELLENT, AWARD_GAUNTLET] {
        let v = award_values[award as usize];
        if v != 0 {
            ui_log_award_data(imp, award, v);
            earn(s, award, v);
        }
    }

    let old_frags = ui_get_award_level(imp, AWARD_FRAGS) / 100;
    ui_log_award_data(imp, AWARD_FRAGS, award_values[AWARD_FRAGS as usize]);
    let new_frags = ui_get_award_level(imp, AWARD_FRAGS) / 100;
    if new_frags > old_frags {
        earn(s, AWARD_FRAGS, new_frags * 100);
    }

    if award_values[AWARD_PERFECT as usize] != 0 {
        ui_log_award_data(imp, AWARD_PERFECT, 1);
        earn(s, AWARD_PERFECT, 1);
    }

    let level = ui.sppostgame.level;
    ui.sppostgame.won = if player_game_rank == 1 { ui_tier_completed(ui, imp, level) } else { -1 };

    ui.sppostgame.starttime = ui.uis.realtime;
    ui.sppostgame.scoreboardtime = ui.uis.realtime;

    imp.key_set_catcher(KEYCATCH_UI);
    ui.uis.stack.clear();

    ui_sp_postgame_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::SpPostgame)?;

    if player_game_rank == 1 {
        qmenu::menu_set_cursor_to_item(ui, imp, MenuId::SpPostgame, ITEM_NEXT)?;
    } else {
        qmenu::menu_set_cursor_to_item(ui, imp, MenuId::SpPostgame, ITEM_AGAIN)?;
    }

    prepname(ui, imp, 0);
    prepname(ui, imp, 1);
    prepname(ui, imp, 2);

    if player_game_rank != 1 {
        let sample = format!("sound/player/announce/{}_wins.wav", ui.sppostgame.place_names[0]);
        ui.sppostgame.winner_sound = imp.s_register_sound(&sample, false)?;
        imp.cmd_execute_text(ExecWhen::Append, "music music/loss\n");
    } else {
        ui.sppostgame.winner_sound = imp.s_register_sound("sound/player/announce/youwin.wav", false)?;
        imp.cmd_execute_text(ExecWhen::Append, "music music/win\n");
    }

    ui.sppostgame.phase = 1;

    ui.sppostgame.last_tier = ui_get_num_sp_tiers(ui);
    if ui_get_special_arena_info(ui, "final").is_some() {
        ui.sppostgame.last_tier += 1;
    }
    Ok(())
}
