//! Port of `code/q3_ui/ui_demo2.c`: the DEMOS menu (lists `demos/*.dm_NN`
//! and plays the selected one).

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;

use crate::atoms::{ui_force_menu_off, ui_pop_menu, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::{qmenu, UiImport};

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_GO0: &str = "menu/art/play_0";
const ART_GO1: &str = "menu/art/play_1";
const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";
const ART_ARROWS: &str = "menu/art/arrows_horz_0";
const ART_ARROWLEFT: &str = "menu/art/arrows_horz_left";
const ART_ARROWRIGHT: &str = "menu/art/arrows_horz_right";

/// `MAX_DEMOS`. ioq3 fix: 1024 instead of 128 (the C name buffer,
/// `NAMEBUFSIZE`, has no counterpart: the file list is a `Vec`).
const MAX_DEMOS: usize = 1024;

/// `DEMOEXT` (qcommon.h).
const DEMOEXT: &str = "dm_";

const ID_BACK: i32 = 10;
const ID_GO: i32 = 11;
const ID_LIST: i32 = 12;
const ID_RIGHT: i32 = 13;
const ID_LEFT: i32 = 14;

const ARROWS_WIDTH: i32 = 128;
const ARROWS_HEIGHT: i32 = 48;

/// The non-menu fields of `s_demos` (the names are the list's
/// `itemnames`).
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `numDemos`.
    pub num_demos: i32,
    /// The item index of `s_demos.list`.
    list: usize,
}

/// `Demos_MenuEvent`.
fn demos_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let list = qmenu::item_ref(ui, MenuId::Demos, ui.demo2.list);
    match r.id {
        ID_GO => {
            ui_force_menu_off(ui, imp)?;
            let l = ui.menus[list].list();
            let cmd = format!("demo {}\n", l.name(l.curvalue));
            imp.cmd_execute_text(ExecWhen::Append, &cmd);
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

/// `UI_DemosMenu_Key` (ioq3 removed this no-op wrapper; kept as in
/// retail).
fn ui_demos_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    qmenu::menu_default_key(ui, imp, MenuId::Demos, key)
}

/// A bitmap of the menu.
#[allow(clippy::too_many_arguments)]
fn bitmap(name: Option<&str>, flags: u32, id: i32, x: i32, y: i32, w: i32, h: i32, focuspic: Option<&str>) -> MenuItem {
    let callback: Option<ItemCallback> = if flags & QMF_INACTIVE != 0 { None } else { Some(demos_menu_event) };
    MenuItem::new(
        MenuCommon { name: name.map(Into::into), flags, id, callback, x, y, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: w, height: h, focuspic: focuspic.map(Into::into), ..Default::default() }),
    )
}

/// `Demos_MenuInit`.
///
/// ioq3 fix: the demos are listed with the extension `.dm_<com_protocol>`
/// (falling back to `protocol`; with the dot, so `foodm_68` doesn't
/// match), plus `.dm_<com_legacyprotocol>` if that is set and differs; up
/// to [`MAX_DEMOS`]. The names keep their case and extension (retail
/// upper-cased them and stripped only `.dm3`, which no listed file has),
/// so `demo <name>` finds the file on case-sensitive file systems.
fn demos_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.demo2 = State::default();
    ui.menus[MenuId::Demos] = Menu::default();
    ui.menus[MenuId::Demos].key = Some(ui_demos_menu_key);

    demos_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::Demos];
    m.fullscreen = true;
    m.wrap_around = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "DEMOS".into(), color: COLOR_WHITE, style: UI_CENTER }),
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
        bitmap(Some(ART_GO0), QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, ID_GO, 640, 480 - 64, 128, 64, Some(ART_GO1));

    let mut protocol_legacy = imp.cvar_variable_value("com_legacyprotocol") as i32;
    let mut protocol = imp.cvar_variable_value("com_protocol") as i32;

    if protocol == 0 {
        protocol = imp.cvar_variable_value("protocol") as i32;
    }
    if protocol_legacy == protocol {
        protocol_legacy = 0;
    }

    let mut names = imp.fs_get_file_list("demos", &format!(".{DEMOEXT}{protocol}"));
    names.truncate(MAX_DEMOS);
    if protocol_legacy > 0 && names.len() < MAX_DEMOS {
        names.extend(imp.fs_get_file_list("demos", &format!(".{DEMOEXT}{protocol_legacy}")));
        names.truncate(MAX_DEMOS);
    }
    let num_demos = names.len() as i32;

    let mut numitems = num_demos;
    if num_demos == 0 {
        names.push("No Demos Found.".into());
        numitems = 1;

        // degenerate case, not selectable
        go.generic.flags |= QMF_INACTIVE | QMF_HIDDEN;
    }

    let list = MenuItem::new(
        MenuCommon {
            flags: QMF_PULSEIFFOCUS,
            callback: Some(demos_menu_event),
            id: ID_LIST,
            x: 118,
            y: 130,
            ..Default::default()
        },
        ItemKind::ScrollList(MenuList { width: 16, height: 14, numitems, itemnames: names, columns: 3, ..Default::default() }),
    );

    let m = &mut ui.menus[MenuId::Demos];
    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;
    let list = m.add_item(imp, list)?;
    m.add_item(imp, arrows)?;
    m.add_item(imp, left)?;
    m.add_item(imp, right)?;
    m.add_item(imp, back)?;
    m.add_item(imp, go)?;

    ui.demo2.num_demos = num_demos;
    ui.demo2.list = list;
    Ok(())
}

/// `Demos_Cache`.
pub fn demos_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in
        [ART_BACK0, ART_BACK1, ART_GO0, ART_GO1, ART_FRAMEL, ART_FRAMER, ART_ARROWS, ART_ARROWLEFT, ART_ARROWRIGHT]
    {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_DemosMenu`.
pub fn ui_demos_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    demos_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::Demos)
}
