//! Port of `code/q3_ui/ui_loadconfig.c`: the LOAD CONFIG menu (lists the
//! `*.cfg` files and `exec`s the selected one).

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::{qmenu, UiImport};

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FIGHT0: &str = "menu/art/load_0";
const ART_FIGHT1: &str = "menu/art/load_1";
const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";
const ART_ARROWS: &str = "menu/art/arrows_horz_0";
const ART_ARROWLEFT: &str = "menu/art/arrows_horz_left";
const ART_ARROWRIGHT: &str = "menu/art/arrows_horz_right";

/// `MAX_CONFIGS` (the C name buffer, `NAMEBUFSIZE`, has no counterpart:
/// the file list is a `Vec`).
const MAX_CONFIGS: usize = 128;

const ID_BACK: i32 = 10;
const ID_GO: i32 = 11;
const ID_LIST: i32 = 12;
const ID_LEFT: i32 = 13;
const ID_RIGHT: i32 = 14;

const ARROWS_WIDTH: i32 = 128;
const ARROWS_HEIGHT: i32 = 48;

/// The non-menu fields of `s_configs` (the names are the list's
/// `itemnames`).
#[derive(Debug, Clone, Default)]
pub struct State {
    /// The item index of `s_configs.list`.
    list: usize,
}

/// `LoadConfig_MenuEvent`.
fn load_config_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let list = qmenu::item_ref(ui, MenuId::LoadConfig, ui.loadconfig.list);
    match r.id {
        ID_GO => {
            let l = ui.menus[list].list();
            let cmd = format!("exec {}\n", l.name(l.curvalue));
            imp.cmd_execute_text(ExecWhen::Append, &cmd);
            ui_pop_menu(ui, imp)?;
        }
        ID_BACK => ui_pop_menu(ui, imp)?,
        ID_LEFT => {
            qmenu::scroll_list_key(ui, imp, list, K_LEFTARROW)?;
        }
        ID_RIGHT => {
            qmenu::scroll_list_key(ui, imp, list, K_RIGHTARROW)?;
        }
        _ => {}
    }
    Ok(())
}

/// A bitmap of the menu.
#[allow(clippy::too_many_arguments)]
fn bitmap(name: Option<&str>, flags: u32, id: i32, x: i32, y: i32, w: i32, h: i32, focuspic: Option<&str>) -> MenuItem {
    let callback: Option<ItemCallback> = if flags & QMF_INACTIVE != 0 { None } else { Some(load_config_menu_event) };
    MenuItem::new(
        MenuCommon { name: name.map(Into::into), flags, id, callback, x, y, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: w, height: h, focuspic: focuspic.map(Into::into), ..Default::default() }),
    )
}

/// `LoadConfig_MenuInit`.
fn load_config_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_load_config_cache(ui, imp)?;

    ui.loadconfig = State::default();
    ui.menus[MenuId::LoadConfig] = Menu::default();
    let m = &mut ui.menus[MenuId::LoadConfig];
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "LOAD CONFIG".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let framel = bitmap(Some(ART_FRAMEL), QMF_INACTIVE, 0, 0, 78, 256, 329, None);
    let framer = bitmap(Some(ART_FRAMER), QMF_INACTIVE, 0, 376, 76, 256, 334, None);
    let arrows =
        bitmap(Some(ART_ARROWS), QMF_INACTIVE, 0, 320 - ARROWS_WIDTH / 2, 400, ARROWS_WIDTH, ARROWS_HEIGHT, None);
    let arrow_flags = QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS | QMF_MOUSEONLY;
    let left = bitmap(
        None,
        arrow_flags,
        ID_LEFT,
        320 - ARROWS_WIDTH / 2,
        400,
        ARROWS_WIDTH / 2,
        ARROWS_HEIGHT,
        Some(ART_ARROWLEFT),
    );
    let right = bitmap(None, arrow_flags, ID_RIGHT, 320, 400, ARROWS_WIDTH / 2, ARROWS_HEIGHT, Some(ART_ARROWRIGHT));
    let back = bitmap(Some(ART_BACK0), QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS, ID_BACK, 0, 480 - 64, 128, 64, Some(ART_BACK1));
    let mut go =
        bitmap(Some(ART_FIGHT0), QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, ID_GO, 640, 480 - 64, 128, 64, Some(ART_FIGHT1));

    // scan for configs
    let mut names = imp.fs_get_file_list("", "cfg");
    let mut numitems = names.len() as i32;
    if numitems == 0 {
        names = vec!["No Files Found.".into()];
        numitems = 1;

        // degenerate case, not selectable
        go.generic.flags |= QMF_INACTIVE | QMF_HIDDEN;
    } else if numitems > MAX_CONFIGS as i32 {
        numitems = MAX_CONFIGS as i32;
    }
    names.truncate(numitems as usize);

    for name in &mut names {
        // strip extension
        let len = name.chars().count();
        if len >= 4 && name.chars().skip(len - 4).collect::<String>().eq_ignore_ascii_case(".cfg") {
            *name = name.chars().take(len - 4).collect();
        }
        // Q_strupr
        *name = name.chars().map(|c| c.to_ascii_uppercase()).collect();
    }

    let list = MenuItem::new(
        MenuCommon {
            flags: QMF_PULSEIFFOCUS,
            callback: Some(load_config_menu_event),
            id: ID_LIST,
            x: 118,
            y: 130,
            ..Default::default()
        },
        ItemKind::ScrollList(MenuList { width: 16, height: 14, numitems, itemnames: names, columns: 3, ..Default::default() }),
    );

    let m = &mut ui.menus[MenuId::LoadConfig];
    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;
    ui.loadconfig.list = m.add_item(imp, list)?;
    m.add_item(imp, arrows)?;
    m.add_item(imp, left)?;
    m.add_item(imp, right)?;
    m.add_item(imp, back)?;
    m.add_item(imp, go)?;
    Ok(())
}

/// `UI_LoadConfig_Cache`.
pub fn ui_load_config_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [
        ART_BACK0,
        ART_BACK1,
        ART_FIGHT0,
        ART_FIGHT1,
        ART_FRAMEL,
        ART_FRAMER,
        ART_ARROWS,
        ART_ARROWLEFT,
        ART_ARROWRIGHT,
    ] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_LoadConfigMenu`.
pub fn ui_load_config_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    load_config_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::LoadConfig)
}
