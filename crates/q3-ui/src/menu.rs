//! Port of `code/q3_ui/ui_menu.c`: the main menu (and the error message
//! screen shown in its place when `com_errorMessage` is set).

use q3_common::error::Q3Result;
use q3_shared::math::{AXIS_DEFAULT, Vec3, Vec4, angles_to_axis};
use q3_shared::strings::eq_nocase;
use q3_shared::tr_types::{RDF_NOWORLDMODEL, RF_LIGHTING_ORIGIN, RF_NOSHADOW, RefDef, RefEntity};
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::{qmenu, UiImport};

const ID_SINGLEPLAYER: i32 = 10;
const ID_MULTIPLAYER: i32 = 11;
const ID_SETUP: i32 = 12;
const ID_DEMOS: i32 = 13;
const ID_CINEMATICS: i32 = 14;
const ID_TEAMARENA: i32 = 15;
const ID_MODS: i32 = 16;
const ID_EXIT: i32 = 17;

const MAIN_BANNER_MODEL: &str = "models/mapobjects/banner/banner5.md3";
const MAIN_MENU_VERTICAL_SPACING: i32 = 34;

/// The non-menu fields of `s_main` and `s_errorMessage`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub banner_model: QHandle,
    /// `s_errorMessage.errorMessage`.
    pub error_message: String,
}

/// `MainMenu_ExitAction`.
fn main_menu_exit_action(ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        return Ok(());
    }
    ui_pop_menu(ui, imp)?;
    crate::credits::ui_credit_menu(ui, imp)
}

/// `Main_MenuEvent`.
fn main_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_SINGLEPLAYER => crate::splevel::ui_sp_level_menu(ui, imp),
        ID_MULTIPLAYER => crate::servers2::ui_arena_servers_menu(ui, imp),
        ID_SETUP => crate::setup::ui_setup_menu(ui, imp),
        ID_DEMOS => crate::demo2::ui_demos_menu(ui, imp),
        ID_CINEMATICS => crate::cinematics::ui_cinematics_menu(ui, imp),
        ID_MODS => crate::mods::ui_mods_menu(ui, imp),
        ID_TEAMARENA => {
            imp.cvar_set("fs_game", "missionpack");
            imp.cmd_execute_text(ExecWhen::Append, "vid_restart;");
            Ok(())
        }
        ID_EXIT => crate::confirm::ui_confirm_menu(ui, imp, "EXIT GAME?", None, Some(main_menu_exit_action)),
        _ => Ok(()),
    }
}

/// `MainMenu_Cache`.
pub fn main_menu_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.main_menu.banner_model = imp.r_register_model(MAIN_BANNER_MODEL)?;
    Ok(())
}

/// `ErrorMessage_Key`.
fn error_message_key(ui: &mut Ui, imp: &mut dyn UiImport, _key: i32) -> Q3Result<SfxHandle> {
    imp.cvar_set("com_errorMessage", "");
    ui_main_menu(ui, imp)?;
    Ok(ui.uis.menu_null_sound)
}

/// `Main_MenuDraw`: shared by the main menu and the error message menu.
fn main_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let color: Vec4 = [0.5, 0.0, 0.0, 1.0];

    // setup the refdef
    let mut refdef = RefDef { rdflags: RDF_NOWORLDMODEL, viewaxis: AXIS_DEFAULT, ..Default::default() };

    let (x, y, w, h) = ui.uis.adjust_from_640(0.0, 0.0, 640.0, 120.0);
    refdef.x = x as i32;
    refdef.y = y as i32;
    refdef.width = w as i32;
    refdef.height = h as i32;

    // JDC: Kenneth asked me to stop this 1.0 * sin( (float)uis.realtime / 1000 );
    let adjust = 0.0;
    refdef.fov_x = 60.0 + adjust;
    refdef.fov_y = 19.6875 + adjust;

    refdef.time = ui.uis.realtime;

    let origin = Vec3::new(300.0, 0.0, -32.0);

    imp.r_clear_scene();

    // add the model
    let adjust = 5.0 * (ui.uis.realtime as f32 / 5000.0).sin();
    let angles = Vec3::new(0.0, 180.0 + adjust, 0.0);
    let ent = RefEntity {
        axis: angles_to_axis(angles),
        h_model: ui.main_menu.banner_model,
        origin,
        lighting_origin: origin,
        renderfx: RF_LIGHTING_ORIGIN | RF_NOSHADOW,
        oldorigin: origin,
        ..Default::default()
    };

    imp.r_add_ref_entity_to_scene(&ent)?;

    imp.r_render_scene(&refdef)?;

    if !ui.main_menu.error_message.is_empty() {
        let msg = ui.main_menu.error_message.clone();
        ui.uis.draw_proportional_string_auto_wrapped(
            imp,
            320,
            192,
            600,
            20,
            &msg,
            UI_CENTER | UI_SMALLFONT | UI_DROPSHADOW,
            MENU_TEXT_COLOR,
        );
    } else {
        // standard menu drawing
        qmenu::menu_draw(ui, imp, MenuId::Main)?;
    }

    let copyright = copyright_line(imp);
    let copyright = copyright.as_str();
    if ui.uis.demoversion {
        ui.uis.draw_proportional_string(
            imp,
            320,
            372,
            "DEMO      FOR MATURE AUDIENCES      DEMO",
            UI_CENTER | UI_SMALLFONT,
            color,
        );
        ui.uis.draw_string(imp, 320, 400, copyright, UI_CENTER | UI_SMALLFONT, color);
    } else {
        ui.uis.draw_string(imp, 320, 450, copyright, UI_CENTER | UI_SMALLFONT, color);
    }
    Ok(())
}

/// The retail copyright line, or, on other game data (`fs_basegame`, e.g.
/// OpenArena's `baseoa`), a line naming the engine and the data instead:
/// that data is not id Software's.
pub fn copyright_line(imp: &mut dyn UiImport) -> String {
    match base_game_name(imp) {
        None => "Quake III Arena(c) 1999-2000, Id Software, Inc.  All Rights Reserved".into(),
        Some(name) => format!("Quake III engine (c) id Software, GPL     Game data: {name}"),
    }
}

/// The display name of the `fs_basegame` data, `None` for retail baseq3.
pub fn base_game_name(imp: &mut dyn UiImport) -> Option<String> {
    let base = imp.cvar_variable_string("fs_basegame");
    if base.is_empty() || eq_nocase(&base, "baseq3") {
        None
    } else if eq_nocase(&base, "baseoa") {
        Some("OpenArena".into())
    } else {
        Some(base)
    }
}

/// `UI_TeamArenaExists`: whether a `missionpack` mod directory exists.
fn ui_team_arena_exists(imp: &mut dyn UiImport) -> bool {
    // `$modlist` lists (directory, description) pairs
    let list = imp.fs_get_file_list("$modlist", "");
    list.chunks(2).any(|pair| eq_nocase(&pair[0], "missionpack"))
}

/// ioq3 fix: restrict mod entries to full-game menus.
/// `UI_MainMenu`: the main menu only comes up when not in a game, so make
/// sure that the attract loop server is down and that local cinematics are
/// killed.
pub fn ui_main_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let style = UI_CENTER | UI_DROPSHADOW;

    imp.cvar_set("sv_killserver", "1");

    if !ui.uis.demoversion && ui.cvars.ui_cdkeychecked.integer == 0 {
        let key = imp.get_cd_key(ui)?;
        if !imp.verify_cd_key(&key, None) {
            return crate::cdkey::ui_cd_key_menu(ui, imp);
        }
    }

    ui.menus[MenuId::Main] = Menu::default();
    ui.menus[MenuId::ErrorMessage] = Menu::default();
    ui.main_menu = State::default();

    // com_errorMessage would need that too
    main_menu_cache(ui, imp)?;

    ui.main_menu.error_message = imp.cvar_variable_string("com_errorMessage");
    if !ui.main_menu.error_message.is_empty() {
        let m = &mut ui.menus[MenuId::ErrorMessage];
        m.draw = Some(main_menu_draw);
        m.key = Some(error_message_key);
        m.fullscreen = true;
        m.wrap_around = true;
        m.showlogo = true;

        imp.key_set_catcher(KEYCATCH_UI);
        ui.uis.stack.clear();
        return ui_push_menu(ui, imp, MenuId::ErrorMessage);
    }

    let m = &mut ui.menus[MenuId::Main];
    m.draw = Some(main_menu_draw);
    m.fullscreen = true;
    m.wrap_around = true;
    m.showlogo = true;

    let mut entries: Vec<(i32, &str)> = vec![
        (ID_SINGLEPLAYER, "SINGLE PLAYER"),
        (ID_MULTIPLAYER, "MULTIPLAYER"),
        (ID_SETUP, "SETUP"),
        (ID_DEMOS, "DEMOS"),
        (ID_CINEMATICS, "CINEMATICS"),
    ];
    if !ui.uis.demoversion && ui_team_arena_exists(imp) {
        entries.push((ID_TEAMARENA, "TEAM ARENA"));
    }
    if !ui.uis.demoversion {
        entries.push((ID_MODS, "MODS"));
    }
    entries.push((ID_EXIT, "EXIT"));

    let mut y = 134;
    for (id, string) in entries {
        let item = MenuItem::new(
            MenuCommon {
                flags: QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS,
                x: 320,
                y,
                id,
                callback: Some(main_menu_event),
                ..Default::default()
            },
            ItemKind::PText(MenuText { string: string.into(), color: COLOR_RED, style }),
        );
        ui.menus[MenuId::Main].add_item(imp, item)?;
        y += MAIN_MENU_VERTICAL_SPACING;
    }

    imp.key_set_catcher(KEYCATCH_UI);
    ui.uis.stack.clear();
    ui_push_menu(ui, imp, MenuId::Main)
}
