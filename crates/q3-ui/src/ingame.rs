//! Port of `code/q3_ui/ui_ingame.c`: the menu brought up by escape while
//! in a game.

use q3_bg::{CS_PLAYERS, GT_SINGLE_PLAYER, GT_TEAM, TEAM_SPECTATOR};
use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::strings::atoi;
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const INGAME_FRAME: &str = "menu/art/addbotframe";
const INGAME_MENU_VERTICAL_SPACING: i32 = 28;

const ID_TEAM: i32 = 10;
const ID_ADDBOTS: i32 = 11;
const ID_REMOVEBOTS: i32 = 12;
const ID_SETUP: i32 = 13;
const ID_SERVERINFO: i32 = 14;
const ID_LEAVEARENA: i32 = 15;
const ID_RESTART: i32 = 16;
const ID_QUIT: i32 = 17;
const ID_RESUME: i32 = 18;
const ID_TEAMORDERS: i32 = 19;

/// `s_ingame` has no state besides its menu.
#[derive(Debug, Clone, Default)]
pub struct State;

/// `InGame_RestartAction`.
fn in_game_restart_action(ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        return Ok(());
    }

    ui_pop_menu(ui, imp)?;
    imp.cmd_execute_text(ExecWhen::Append, "map_restart 0\n");
    Ok(())
}

/// `InGame_QuitAction`.
fn in_game_quit_action(ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        return Ok(());
    }
    ui_pop_menu(ui, imp)?;
    crate::credits::ui_credit_menu(ui, imp)
}

/// `InGame_Event`.
pub fn in_game_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_TEAM => crate::team::ui_team_main_menu(ui, imp),
        ID_SETUP => crate::setup::ui_setup_menu(ui, imp),
        ID_LEAVEARENA => {
            imp.cmd_execute_text(ExecWhen::Append, "disconnect\n");
            Ok(())
        }
        ID_RESTART => crate::confirm::ui_confirm_menu(ui, imp, "RESTART ARENA?", None, Some(in_game_restart_action)),
        ID_QUIT => crate::confirm::ui_confirm_menu(ui, imp, "EXIT GAME?", None, Some(in_game_quit_action)),
        ID_SERVERINFO => crate::serverinfo::ui_server_info_menu(ui, imp),
        ID_ADDBOTS => crate::addbots::ui_add_bots_menu(ui, imp),
        ID_REMOVEBOTS => crate::removebots::ui_remove_bots_menu(ui, imp),
        ID_TEAMORDERS => crate::teamorders::ui_team_orders_menu(ui, imp),
        ID_RESUME => ui_pop_menu(ui, imp),
        _ => Ok(()),
    }
}

/// `InGame_MenuInit`.
pub fn in_game_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::InGame] = Menu::default();

    in_game_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::InGame];
    m.wrap_around = true;
    m.fullscreen = false;

    let frame = MenuItem::new(
        MenuCommon {
            flags: QMF_INACTIVE,
            name: Some(INGAME_FRAME.into()),
            x: 320 - 233,
            y: 240 - 166,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 466, height: 332, ..Default::default() }),
    );

    let no_bots = imp.cvar_variable_value("sv_running") == 0.0
        || imp.cvar_variable_value("bot_enable") == 0.0
        || imp.cvar_variable_value("g_gametype") == GT_SINGLE_PLAYER as f32;

    let no_team_orders = if imp.cvar_variable_value("g_gametype") < GT_TEAM as f32 {
        true
    } else {
        let cs = imp.get_client_state();
        let info = imp.get_config_string(CS_PLAYERS as i32 + cs.client_num).unwrap_or_default();
        atoi(info::value_for_key(&info, "t")) == TEAM_SPECTATOR
    };

    let no_server = imp.cvar_variable_value("sv_running") == 0.0;

    let entries: [(i32, &str, bool); 10] = [
        (ID_TEAM, "START", false),
        (ID_ADDBOTS, "ADD BOTS", no_bots),
        (ID_REMOVEBOTS, "REMOVE BOTS", no_bots),
        (ID_TEAMORDERS, "TEAM ORDERS", no_team_orders),
        (ID_SETUP, "SETUP", false),
        (ID_SERVERINFO, "SERVER INFO", false),
        (ID_RESTART, "RESTART ARENA", no_server),
        (ID_RESUME, "RESUME GAME", false),
        (ID_LEAVEARENA, "LEAVE ARENA", false),
        (ID_QUIT, "EXIT GAME", false),
    ];

    let m = &mut ui.menus[MenuId::InGame];
    m.add_item(imp, frame)?;
    let mut y = 88;
    for (id, string, grayed) in entries {
        let mut flags = QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS;
        if grayed {
            flags |= QMF_GRAYED;
        }
        m.add_item(
            imp,
            MenuItem::new(
                MenuCommon { flags, x: 320, y, id, callback: Some(in_game_event), ..Default::default() },
                ItemKind::PText(MenuText { string: string.into(), color: COLOR_RED, style: UI_CENTER | UI_SMALLFONT }),
            ),
        )?;
        y += INGAME_MENU_VERTICAL_SPACING;
    }
    Ok(())
}

/// `InGame_Cache`.
pub fn in_game_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(INGAME_FRAME)?;
    Ok(())
}

/// `UI_InGameMenu`.
pub fn ui_in_game_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // force as top level menu
    ui.uis.stack.clear();

    // set menu cursor to a nice location
    ui.uis.cursorx = 319;
    ui.uis.cursory = 80;

    in_game_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::InGame)
}
