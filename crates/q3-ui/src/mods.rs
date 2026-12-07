//! Port of `code/q3_ui/ui_mods.c`: the MODS menu (sets `fs_game` and
//! restarts).

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FIGHT0: &str = "menu/art/load_0";
const ART_FIGHT1: &str = "menu/art/load_1";
const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";

const MAX_MODS: usize = 64;

const ID_BACK: i32 = 10;
const ID_GO: i32 = 11;
const ID_LIST: i32 = 12;

/// The non-menu fields of `s_mods`: `fs_gameList` (the descriptions,
/// `descriptionList`, are the list's `itemnames`).
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `fs_gameList`: the mod directory of each list entry ("" for
    /// baseq3).
    pub fs_game_list: Vec<String>,
    /// The item index of `s_mods.list`.
    list: usize,
}

/// `UI_Mods_MenuEvent`.
fn ui_mods_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_GO => {
            let cur = ui.menus[MenuId::Mods].items[ui.mods.list].list().curvalue;
            let fs_game = usize::try_from(cur).ok().and_then(|c| ui.mods.fs_game_list.get(c)).cloned().unwrap_or_default();
            imp.cvar_set("fs_game", &fs_game);
            imp.cmd_execute_text(ExecWhen::Append, "vid_restart;");
            ui_pop_menu(ui, imp)
        }
        ID_BACK => ui_pop_menu(ui, imp),
        _ => Ok(()),
    }
}

/// `UI_Mods_ParseInfos`: adds a mod (directory names are cut to 15
/// characters, descriptions to 47, like the C buffers).
fn ui_mods_parse_infos(fs_game_list: &mut Vec<String>, list: &mut MenuList, mod_dir: &str, mod_desc: &str) {
    fs_game_list.push(mod_dir.chars().take(16 - 1).collect());
    list.itemnames.push(mod_desc.chars().take(48 - 1).collect());
    list.numitems += 1;
}

// `UI_Mods_LoadModsFromFile` is `#if 0` in C.

/// `UI_Mods_LoadMods`.
fn ui_mods_load_mods(imp: &mut dyn UiImport, fs_game_list: &mut Vec<String>, list: &mut MenuList) {
    // always start off with baseq3
    list.numitems = 1;
    list.itemnames = vec!["Quake III Arena".into()];
    *fs_game_list = vec![String::new()];

    // pairs of (mod directory, description)
    let dirlist = imp.fs_get_file_list("$modlist", "");
    for pair in dirlist.chunks(2) {
        let desc = pair.get(1).map_or("", |s| s.as_str());
        ui_mods_parse_infos(fs_game_list, list, &pair[0], desc);
    }

    imp.print(&format!("{} mods parsed\n", list.numitems));
    if list.numitems > MAX_MODS as i32 {
        list.numitems = MAX_MODS as i32;
        list.itemnames.truncate(MAX_MODS);
        fs_game_list.truncate(MAX_MODS);
    }
}

/// `UI_Mods_MenuInit`.
fn ui_mods_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_mods_menu_cache(ui, imp)?;

    ui.mods = State::default();
    ui.menus[MenuId::Mods] = Menu::default();
    let m = &mut ui.menus[MenuId::Mods];
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "MODS".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let frame = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags: QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };
    let button = |name: &str, focuspic: &str, flags, id, x| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags,
                id,
                callback: Some(ui_mods_menu_event),
                x,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };
    let back = button(ART_BACK0, ART_BACK1, QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS, ID_BACK, 0);
    let go = button(ART_FIGHT0, ART_FIGHT1, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, ID_GO, 640);

    // scan for mods
    let mut list = MenuList { width: 48, height: 14, ..Default::default() };
    ui_mods_load_mods(imp, &mut ui.mods.fs_game_list, &mut list);
    let list = MenuItem::new(
        MenuCommon {
            flags: QMF_PULSEIFFOCUS | QMF_CENTER_JUSTIFY,
            callback: Some(ui_mods_menu_event),
            id: ID_LIST,
            x: 320,
            y: 130,
            ..Default::default()
        },
        ItemKind::ScrollList(list),
    );

    let m = &mut ui.menus[MenuId::Mods];
    m.add_item(imp, banner)?;
    m.add_item(imp, frame(ART_FRAMEL, 0, 78, 256, 329))?;
    m.add_item(imp, frame(ART_FRAMER, 376, 76, 256, 334))?;
    ui.mods.list = m.add_item(imp, list)?;
    m.add_item(imp, back)?;
    m.add_item(imp, go)?;
    Ok(())
}

/// `UI_ModsMenu_Cache`.
pub fn ui_mods_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_BACK0, ART_BACK1, ART_FIGHT0, ART_FIGHT1, ART_FRAMEL, ART_FRAMER] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_ModsMenu`.
pub fn ui_mods_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_mods_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::Mods)
}
