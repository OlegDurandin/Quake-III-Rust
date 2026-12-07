//! Port of `code/q3_ui/ui_cdkey.c`: the CD key entry menu (shown by the
//! main menu when the stored key doesn't verify).

use q3_common::error::Q3Result;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const ART_FRAME: &str = "menu/art/cut_frame";
const ART_ACCEPT0: &str = "menu/art/accept_0";
const ART_ACCEPT1: &str = "menu/art/accept_1";
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";

const ID_CDKEY: i32 = 10;
const ID_ACCEPT: i32 = 11;
const ID_BACK: i32 = 12;

/// The non-menu fields of `cdkeyMenuInfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// The index of the key field.
    cdkey: usize,
}

/// `UI_CDKeyMenu_Event`.
fn ui_cd_key_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_ACCEPT => {
            let key = ui.menus[MenuId::CdKey].items[ui.cdkey.cdkey].field().text();
            if !key.is_empty() {
                imp.set_cd_key(ui, &key)?;
            }
            ui_pop_menu(ui, imp)
        }
        ID_BACK => ui_pop_menu(ui, imp),
        _ => Ok(()),
    }
}

/// `UI_CDKeyMenu_PreValidateKey`: 1 for a key of the wrong length, -1 for
/// a bad character, 0 if it may be valid.
fn ui_cd_key_menu_pre_validate_key(key: &str) -> i32 {
    if key.chars().count() != 16 {
        return 1;
    }

    // ioq3 fix: the characters are compared case-insensitively
    if key.chars().all(|ch| "237abcdghjlprstw".contains(ch.to_ascii_lowercase())) { 0 } else { -1 }
}

/// `UI_CDKeyMenu_DrawKey`.
fn ui_cd_key_menu_draw_key(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let m = &ui.menus[r.menu];
    let f = &m.items[r.index];
    let focus = m.cursor == f.generic.menu_position;
    let field = f.field();
    let buffer = field.text();
    let uis = &ui.uis;

    let mut style = UI_LEFT;
    let color = if focus { COLOR_YELLOW } else { COLOR_ORANGE };

    let x = 320 - 8 * BIGCHAR_WIDTH;
    let y = 240 - BIGCHAR_HEIGHT / 2;
    uis.fill_rect(imp, x as f32, y as f32, (16 * BIGCHAR_WIDTH) as f32, BIGCHAR_HEIGHT as f32, LISTBAR_COLOR);
    uis.draw_string(imp, x, y, &buffer, style, color);

    // draw cursor if we have focus
    if focus {
        let c = if imp.key_get_overstrike_mode() { 11 } else { 10 };
        style &= !UI_PULSE;
        style |= UI_BLINK;
        uis.draw_char(imp, x + field.cursor * BIGCHAR_WIDTH, y, c, style, COLOR_WHITE);
    }

    let small = UI_CENTER | UI_SMALLFONT;
    match ui_cd_key_menu_pre_validate_key(&buffer) {
        1 => uis.draw_proportional_string(imp, 320, 376, "Please enter your CD Key", small, COLOR_YELLOW),
        0 => uis.draw_proportional_string(imp, 320, 376, "The CD Key appears to be valid, thank you", small, COLOR_WHITE),
        _ => uis.draw_proportional_string(imp, 320, 376, "The CD Key is not valid", small, COLOR_RED),
    }
    Ok(())
}

/// A 128x64 bitmap button.
fn button(name: &str, focuspic: &str, flags: u32, id: i32, x: i32) -> MenuItem {
    MenuItem::new(
        MenuCommon {
            name: Some(name.into()),
            flags,
            id,
            callback: Some(ui_cd_key_menu_event),
            x,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
    )
}

/// `UI_CDKeyMenu_Init`.
fn ui_cd_key_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.cvar_set("ui_cdkeychecked", "1");

    ui_cd_key_menu_cache(ui, imp)?;

    ui.cdkey = State::default();
    let has_parent = ui.uis.menusp() != 0;
    let m = &mut ui.menus[MenuId::CdKey];
    *m = Menu::default();
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "CD KEY".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let frame = MenuItem::new(
        MenuCommon { name: Some(ART_FRAME.into()), flags: QMF_INACTIVE, x: 142, y: 118, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 359, height: 256, ..Default::default() }),
    );
    let cdkey = MenuItem::new(
        MenuCommon {
            name: Some("CD Key:".into()),
            flags: QMF_LOWERCASE,
            id: ID_CDKEY,
            x: (320.0 - BIGCHAR_WIDTH as f32 * 2.5) as i32,
            y: 240 - BIGCHAR_HEIGHT / 2,
            ownerdraw: Some(ui_cd_key_menu_draw_key),
            ..Default::default()
        },
        ItemKind::Field(MField { width_in_chars: 16, maxchars: 16, ..Default::default() }),
    );

    m.add_item(imp, banner)?;
    m.add_item(imp, frame)?;
    let idx = m.add_item(imp, cdkey)?;
    m.add_item(imp, button(ART_ACCEPT0, ART_ACCEPT1, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, ID_ACCEPT, 640))?;
    if has_parent {
        m.add_item(imp, button(ART_BACK0, ART_BACK1, QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS, ID_BACK, 0))?;
    }
    ui.cdkey.cdkey = idx;

    let key = imp.get_cd_key(ui)?;
    let key: String = key.chars().take(16).collect();
    let valid = imp.verify_cd_key(&key, None);
    let field = ui.menus[MenuId::CdKey].items[idx].field_mut();
    field.set_text(&key);
    if !valid {
        field.buffer[0] = '\0';
    }
    Ok(())
}

/// `UI_CDKeyMenu_Cache`.
pub fn ui_cd_key_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_ACCEPT0, ART_ACCEPT1, ART_BACK0, ART_BACK1, ART_FRAME] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_CDKeyMenu`.
pub fn ui_cd_key_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_cd_key_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::CdKey)
}

/// `UI_CDKeyMenu_f`.
pub fn ui_cd_key_menu_f(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_cd_key_menu(ui, imp)
}
