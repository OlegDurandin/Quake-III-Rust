//! Port of `code/q3_ui/ui_setup.c`: the SETUP menu (player, controls,
//! system, game options, cd key, defaults).

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const SETUP_MENU_VERTICAL_SPACING: i32 = 34;

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";

const ID_CUSTOMIZEPLAYER: i32 = 10;
const ID_CUSTOMIZECONTROLS: i32 = 11;
const ID_SYSTEMCONFIG: i32 = 12;
const ID_GAME: i32 = 13;
const ID_CDKEY: i32 = 14;
const ID_DEFAULTS: i32 = 17;
const ID_BACK: i32 = 18;

/// `setupMenuInfo` has no state besides its menu.
#[derive(Debug, Clone, Default)]
pub struct State;

/// `Setup_ResetDefaults_Action`.
fn setup_reset_defaults_action(_ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        return Ok(());
    }
    imp.cmd_execute_text(ExecWhen::Append, "exec default.cfg\n");
    imp.cmd_execute_text(ExecWhen::Append, "cvar_restart\n");
    imp.cmd_execute_text(ExecWhen::Append, "vid_restart\n");
    Ok(())
}

/// `Setup_ResetDefaults_Draw`.
fn setup_reset_defaults_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let style = UI_CENTER | UI_SMALLFONT;
    let x = SCREEN_WIDTH / 2;
    ui.uis.draw_proportional_string(imp, x, 356, "WARNING: This will reset *ALL*", style, COLOR_YELLOW);
    ui.uis.draw_proportional_string(imp, x, 356 + PROP_HEIGHT, "options to their default values.", style, COLOR_YELLOW);
    Ok(())
}

/// `UI_SetupMenu_Event`.
fn ui_setup_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_CUSTOMIZEPLAYER => crate::playersettings::ui_player_settings_menu(ui, imp),
        ID_CUSTOMIZECONTROLS => crate::controls2::ui_controls_menu(ui, imp),
        ID_SYSTEMCONFIG => crate::video::ui_graphics_options_menu(ui, imp),
        ID_GAME => crate::preferences::ui_preferences_menu(ui, imp),
        ID_CDKEY => crate::cdkey::ui_cd_key_menu(ui, imp),
        ID_DEFAULTS => crate::confirm::ui_confirm_menu(
            ui,
            imp,
            "SET TO DEFAULTS?",
            Some(setup_reset_defaults_draw),
            Some(setup_reset_defaults_action),
        ),
        ID_BACK => ui_pop_menu(ui, imp),
        _ => Ok(()),
    }
}

/// `UI_SetupMenu_Init`. (The LOAD / SAVE entries are `#if 0` in C.)
fn ui_setup_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_setup_menu_cache(ui, imp)?;

    let paused = imp.cvar_variable_value("cl_paused") != 0.0;

    let m = &mut ui.menus[MenuId::Setup];
    *m = Menu::default();
    m.wrap_around = true;
    m.fullscreen = true;

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags: QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "SETUP".into(), color: COLOR_WHITE, style: UI_CENTER }),
        ),
    )?;
    m.add_item(imp, bitmap(ART_FRAMEL, 0, 78, 256, 329))?;
    m.add_item(imp, bitmap(ART_FRAMER, 376, 76, 256, 334))?;

    let mut entries = vec![
        (ID_CUSTOMIZEPLAYER, "PLAYER"),
        (ID_CUSTOMIZECONTROLS, "CONTROLS"),
        (ID_SYSTEMCONFIG, "SYSTEM"),
        (ID_GAME, "GAME OPTIONS"),
        (ID_CDKEY, "CD Key"),
    ];
    if !paused {
        entries.push((ID_DEFAULTS, "DEFAULTS"));
    }

    let mut y = 134;
    for (id, string) in entries {
        m.add_item(
            imp,
            MenuItem::new(
                MenuCommon {
                    flags: QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS,
                    x: 320,
                    y,
                    id,
                    callback: Some(ui_setup_menu_event),
                    ..Default::default()
                },
                ItemKind::PText(MenuText { string: string.into(), color: COLOR_RED, style: UI_CENTER }),
            ),
        )?;
        y += SETUP_MENU_VERTICAL_SPACING;
    }

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_BACK0.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                id: ID_BACK,
                callback: Some(ui_setup_menu_event),
                x: 0,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
        ),
    )?;
    Ok(())
}

/// `UI_SetupMenu_Cache`.
pub fn ui_setup_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_BACK0, ART_BACK1, ART_FRAMEL, ART_FRAMER] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_SetupMenu`.
pub fn ui_setup_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_setup_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::Setup)
}
