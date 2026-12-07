//! Port of `code/q3_ui/ui_saveconfig.c`: the SAVE CONFIG menu
//! (`writeconfig <name>.cfg`).

use q3_common::error::Q3Result;
use q3_shared::strings::strip_extension;
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::{mfield, UiImport};

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_SAVE0: &str = "menu/art/save_0";
const ART_SAVE1: &str = "menu/art/save_1";
const ART_BACKGROUND: &str = "menu/art/cut_frame";

/// Unused (the C field has no id either).
#[allow(dead_code)]
const ID_NAME: i32 = 10;
const ID_BACK: i32 = 11;
const ID_SAVE: i32 = 12;

/// The non-menu fields of `saveConfig`.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// The item index of `saveConfig.savename`.
    savename: usize,
}

/// `UI_SaveConfigMenu_BackEvent`.
fn ui_save_config_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)
}

/// `UI_SaveConfigMenu_SaveEvent`.
///
/// ioq3 fix: `COM_StripExtension` is bounded by the destination size (the
/// name is at most 20 characters, so the result is the same).
fn ui_save_config_menu_save_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let field = ui.menus[MenuId::SaveConfig].items[ui.saveconfig.savename].field();
    if field.is_empty() {
        return Ok(());
    }

    let buffer = field.text();
    let configname = strip_extension(&buffer);
    imp.cmd_execute_text(ExecWhen::Append, &format!("writeconfig {configname}.cfg\n"));
    ui_pop_menu(ui, imp)
}

/// `UI_SaveConfigMenu_SavenameDraw`.
fn ui_save_config_menu_savename_draw(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let uis = &ui.uis;
    let m = &mut ui.menus[r.menu];
    let focus = m.item_at_cursor() == Some(r.index);
    let f = &mut m.items[r.index];

    let (style, color) =
        if focus { (UI_LEFT | UI_PULSE | UI_SMALLFONT, TEXT_COLOR_HIGHLIGHT) } else { (UI_LEFT | UI_SMALLFONT, COLOR_RED) };

    uis.draw_proportional_string(imp, 320, 192, "Enter filename:", UI_CENTER | UI_SMALLFONT, COLOR_ORANGE);
    let (x, y) = (f.generic.x, f.generic.y);
    let field = f.field_mut();
    uis.fill_rect(
        imp,
        x as f32,
        y as f32,
        (field.width_in_chars * SMALLCHAR_WIDTH) as f32,
        SMALLCHAR_HEIGHT as f32,
        COLOR_BLACK,
    );
    mfield::mfield_draw(uis, imp, field, x, y, style, color)
}

/// `UI_SaveConfigMenu_Init`.
fn ui_save_config_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.saveconfig = State::default();
    ui.menus[MenuId::SaveConfig] = Menu::default();

    ui_save_config_menu_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::SaveConfig];
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "SAVE CONFIG".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let background = MenuItem::new(
        MenuCommon { name: Some(ART_BACKGROUND.into()), flags: QMF_INACTIVE, x: 142, y: 118, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 359, height: 256, ..Default::default() }),
    );
    let savename = MenuItem::new(
        MenuCommon {
            flags: QMF_NODEFAULTINIT | QMF_UPPERCASE,
            ownerdraw: Some(ui_save_config_menu_savename_draw),
            x: 240,
            y: 155 + 72,
            left: 240,
            top: 155 + 72,
            right: 233 + 20 * SMALLCHAR_WIDTH,
            bottom: 155 + 72 + SMALLCHAR_HEIGHT + 2,
            ..Default::default()
        },
        ItemKind::Field(MField { width_in_chars: 20, maxchars: 20, ..Default::default() }),
    );
    let button = |name: &str, focuspic: &str, flags, id, callback: ItemCallback, x| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags, id, callback: Some(callback), x, y: 480 - 64, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };
    let back =
        button(ART_BACK0, ART_BACK1, QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS, ID_BACK, ui_save_config_menu_back_event, 0);
    let save =
        button(ART_SAVE0, ART_SAVE1, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, ID_SAVE, ui_save_config_menu_save_event, 640);

    m.add_item(imp, banner)?;
    m.add_item(imp, background)?;
    ui.saveconfig.savename = m.add_item(imp, savename)?;
    m.add_item(imp, back)?;
    m.add_item(imp, save)?;
    Ok(())
}

/// `UI_SaveConfigMenu_Cache`.
pub fn ui_save_config_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_BACK0, ART_BACK1, ART_SAVE0, ART_SAVE1, ART_BACKGROUND] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_SaveConfigMenu`.
pub fn ui_save_config_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_save_config_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::SaveConfig)
}
