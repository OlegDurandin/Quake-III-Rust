//! Port of `code/q3_ui/ui_serverinfo.c`: the SERVER INFO menu (the
//! serverinfo configstring of the current server, ADD TO FAVORITES).

use q3_common::error::Q3Result;
use q3_shared::strings::eq_nocase;
use q3_shared::{info, CS_SERVERINFO};

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::{qmenu, UiImport};

const SERVERINFO_FRAMEL: &str = "menu/art/frame2_l";
const SERVERINFO_FRAMER: &str = "menu/art/frame1_r";
const SERVERINFO_BACK0: &str = "menu/art/back_0";
const SERVERINFO_BACK1: &str = "menu/art/back_1";

/// `serverinfo_artlist`.
const SERVERINFO_ARTLIST: [&str; 4] = [SERVERINFO_FRAMEL, SERVERINFO_FRAMER, SERVERINFO_BACK0, SERVERINFO_BACK1];

const ID_ADD: i32 = 100;
const ID_BACK: i32 = 101;

/// The non-menu fields of `s_serverinfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub info: String,
    pub numlines: i32,
}

/// `Favorites_Add`: adds the current server to the favorites.
///
/// ioq3 fix: only an empty `serverN` slot is used; retail also took the
/// first slot not starting with a digit, overwriting favorites given by
/// host name.
pub fn favorites_add(imp: &mut dyn UiImport) {
    let serverbuff: String = imp.cvar_variable_string("cl_currentServerAddress").chars().take(127).collect();
    if serverbuff.is_empty() {
        return;
    }

    let mut best = 0;
    for i in 0..MAX_FAVORITESERVERS {
        let adrstr: String = imp.cvar_variable_string(&format!("server{}", i + 1)).chars().take(127).collect();
        if eq_nocase(&serverbuff, &adrstr) {
            // already in list
            return;
        }

        // use first empty available slot
        if adrstr.is_empty() && best == 0 {
            best = i + 1;
        }
    }

    if best != 0 {
        imp.cvar_set(&format!("server{best}"), &serverbuff);
    }
}

/// `ServerInfo_Event`.
fn server_info_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    match r.id {
        ID_ADD => {
            if event != QM_ACTIVATED {
                return Ok(());
            }

            favorites_add(imp);
            ui_pop_menu(ui, imp)?;
        }

        ID_BACK => {
            if event != QM_ACTIVATED {
                return Ok(());
            }

            ui_pop_menu(ui, imp)?;
        }
        _ => {}
    }
    Ok(())
}

/// `ServerInfo_MenuDraw`.
///
/// ioq3 fix: draws at most `numlines` (16) pairs, so a long serverinfo
/// doesn't run off the screen.
fn server_info_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let numlines = ui.serverinfo.numlines;
    let mut y = SCREEN_HEIGHT / 2 - numlines * SMALLCHAR_HEIGHT / 2 - 20;
    for (key, value) in info::pairs(&ui.serverinfo.info).take(numlines.max(0) as usize) {
        let key = format!("{key}:");

        ui.uis.draw_string(imp, SCREEN_WIDTH / 2 - 8, y, &key, UI_RIGHT | UI_SMALLFONT, COLOR_RED);
        ui.uis.draw_string(imp, SCREEN_WIDTH / 2 + 8, y, value, UI_LEFT | UI_SMALLFONT, TEXT_COLOR_NORMAL);

        y += SMALLCHAR_HEIGHT;
    }

    qmenu::menu_draw(ui, imp, MenuId::ServerInfo)
}

/// `ServerInfo_MenuKey`.
fn server_info_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    qmenu::menu_default_key(ui, imp, MenuId::ServerInfo, key)
}

/// `ServerInfo_Cache`.
pub fn server_info_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // touch all our pics
    for name in SERVERINFO_ARTLIST {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_ServerInfoMenu`.
pub fn ui_server_info_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // zero set all our globals
    ui.menus[MenuId::ServerInfo] = Menu::default();
    ui.serverinfo = State::default();

    server_info_cache(ui, imp)?;

    let sv_running = imp.cvar_variable_value("sv_running") != 0.0;

    let m = &mut ui.menus[MenuId::ServerInfo];
    m.draw = Some(server_info_menu_draw);
    m.key = Some(server_info_menu_key);
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "SERVER INFO".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );

    let framel = MenuItem::new(
        MenuCommon { name: Some(SERVERINFO_FRAMEL.into()), flags: QMF_INACTIVE, x: 0, y: 78, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 256, height: 329, ..Default::default() }),
    );

    let framer = MenuItem::new(
        MenuCommon { name: Some(SERVERINFO_FRAMER.into()), flags: QMF_INACTIVE, x: 376, y: 76, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 256, height: 334, ..Default::default() }),
    );

    let mut add = MenuItem::new(
        MenuCommon {
            flags: QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(server_info_event),
            id: ID_ADD,
            x: 320,
            y: 371,
            ..Default::default()
        },
        ItemKind::PText(MenuText { string: "ADD TO FAVORITES".into(), style: UI_CENTER | UI_SMALLFONT, color: COLOR_RED }),
    );
    if sv_running {
        add.generic.flags |= QMF_GRAYED;
    }

    let back = MenuItem::new(
        MenuCommon {
            name: Some(SERVERINFO_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(server_info_event),
            id: ID_BACK,
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(SERVERINFO_BACK1.into()), ..Default::default() }),
    );

    ui.serverinfo.info = imp.get_config_string(CS_SERVERINFO as i32).unwrap_or_default();

    let numlines = info::pairs(&ui.serverinfo.info).count() as i32;
    ui.serverinfo.numlines = numlines.min(16);

    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;
    m.add_item(imp, add)?;
    m.add_item(imp, back)?;

    ui_push_menu(ui, imp, MenuId::ServerInfo)
}
