//! Port of `code/q3_ui/ui_confirm.c`: the yes/no confirmation menu and the
//! message box (`UI_Message`) built on it.

use q3_common::error::Q3Result;
use q3_shared::modules::ConnState;

use crate::atoms::{ui_pop_menu, ui_proportional_string_width, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::{qmenu, UiImport};

const ART_CONFIRM_FRAME: &str = "menu/art/cut_frame";

const ID_CONFIRM_NO: i32 = 10;
const ID_CONFIRM_YES: i32 = 11;

/// The action of a confirmation (`void (*action)( qboolean result )`).
pub type ConfirmAction = fn(&mut Ui, &mut dyn UiImport, bool) -> Q3Result<()>;

/// The non-menu fields of `s_confirm`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub slash_x: i32,
    pub question: String,
    /// Drawn over the menu.
    pub draw: Option<MenuDrawFn>,
    pub action: Option<ConfirmAction>,
    pub style: i32,
    /// The lines of `UI_Message`.
    pub lines: Vec<String>,
    /// The item indices of the yes ("OK") and no buttons.
    yes: usize,
    no: usize,
}

/// `ConfirmMenu_Event`.
fn confirm_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    ui_pop_menu(ui, imp)?;

    let result = r.id != ID_CONFIRM_NO;

    if let Some(action) = ui.confirm.action {
        action(ui, imp, result)?;
    }
    Ok(())
}

/// `ConfirmMenu_Key`.
fn confirm_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, mut key: i32) -> Q3Result<SfxHandle> {
    let menu = MenuId::Confirm;
    match key {
        K_KP_LEFTARROW | K_LEFTARROW | K_KP_RIGHTARROW | K_RIGHTARROW => key = K_TAB,
        k if k == 'n' as i32 || k == 'N' as i32 => {
            let r = qmenu::item_ref(ui, menu, ui.confirm.no);
            confirm_menu_event(ui, imp, r, QM_ACTIVATED)?;
        }
        k if k == 'y' as i32 || k == 'Y' as i32 => {
            let r = qmenu::item_ref(ui, menu, ui.confirm.yes);
            confirm_menu_event(ui, imp, r, QM_ACTIVATED)?;
        }
        _ => {}
    }

    qmenu::menu_default_key(ui, imp, menu, key)
}

/// `MessaheMenu_Draw`.
fn message_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.uis.draw_named_pic(imp, 142.0, 118.0, 359.0, 256.0, ART_CONFIRM_FRAME)?;

    let mut y = 188;
    for line in &ui.confirm.lines {
        ui.uis.draw_proportional_string(imp, 320, y, line, ui.confirm.style, COLOR_RED);
        y += 18;
    }

    qmenu::menu_draw(ui, imp, MenuId::Confirm)?;

    if let Some(draw) = ui.confirm.draw {
        draw(ui, imp)?;
    }
    Ok(())
}

/// `ConfirmMenu_Draw`.
fn confirm_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let c = &ui.confirm;
    ui.uis.draw_named_pic(imp, 142.0, 118.0, 359.0, 256.0, ART_CONFIRM_FRAME)?;
    ui.uis.draw_proportional_string(imp, 320, 204, &c.question, c.style, COLOR_RED);
    ui.uis.draw_proportional_string(imp, c.slash_x, 265, "/", UI_LEFT | UI_INVERSE, COLOR_RED);

    qmenu::menu_draw(ui, imp, MenuId::Confirm)?;

    if let Some(draw) = ui.confirm.draw {
        draw(ui, imp)?;
    }
    Ok(())
}

/// `ConfirmMenu_Cache`.
pub fn confirm_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_CONFIRM_FRAME)?;
    Ok(())
}

/// A "YES" / "NO" / "OK" button.
fn button(id: i32, x: i32, y: i32, string: &str) -> MenuItem {
    MenuItem::new(
        MenuCommon {
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(confirm_menu_event),
            id,
            x,
            y,
            ..Default::default()
        },
        ItemKind::PText(MenuText { string: string.into(), color: COLOR_RED, style: UI_LEFT }),
    )
}

/// `UI_ConfirmMenu_Style`.
pub fn ui_confirm_menu_style(
    ui: &mut Ui,
    imp: &mut dyn UiImport,
    question: &str,
    style: i32,
    draw: Option<MenuDrawFn>,
    action: Option<ConfirmAction>,
) -> Q3Result<()> {
    // zero set all our globals
    ui.confirm = State::default();
    ui.menus[MenuId::Confirm] = Menu::default();

    confirm_menu_cache(ui, imp)?;

    let n1 = ui_proportional_string_width("YES/NO");
    let n2 = ui_proportional_string_width("YES") + PROP_GAP_WIDTH;
    let n3 = ui_proportional_string_width("/") + PROP_GAP_WIDTH;
    let l1 = 320 - (n1 / 2);
    let l2 = l1 + n2;
    let l3 = l2 + n3;
    ui.confirm.slash_x = l2;

    ui.confirm.question = question.to_owned();
    ui.confirm.draw = draw;
    ui.confirm.action = action;
    ui.confirm.style = style;

    let fullscreen = imp.get_client_state().conn_state < ConnState::Connected;
    let m = &mut ui.menus[MenuId::Confirm];
    m.draw = Some(confirm_menu_draw);
    m.key = Some(confirm_menu_key);
    m.wrap_around = true;
    m.fullscreen = fullscreen;

    ui.confirm.yes = m.add_item(imp, button(ID_CONFIRM_YES, l1, 264, "YES"))?;
    ui.confirm.no = m.add_item(imp, button(ID_CONFIRM_NO, l3, 264, "NO"))?;

    ui_push_menu(ui, imp, MenuId::Confirm)?;

    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::Confirm, ui.confirm.no)
}

/// `UI_ConfirmMenu`.
pub fn ui_confirm_menu(
    ui: &mut Ui,
    imp: &mut dyn UiImport,
    question: &str,
    draw: Option<MenuDrawFn>,
    action: Option<ConfirmAction>,
) -> Q3Result<()> {
    ui_confirm_menu_style(ui, imp, question, UI_CENTER | UI_INVERSE, draw, action)
}

/// `UI_Message`: a box with `lines` and an OK button (hacked over from the
/// confirm menu).
pub fn ui_message(ui: &mut Ui, imp: &mut dyn UiImport, lines: &[&str]) -> Q3Result<()> {
    // zero set all our globals
    ui.confirm = State::default();
    ui.menus[MenuId::Confirm] = Menu::default();

    confirm_menu_cache(ui, imp)?;

    let n1 = ui_proportional_string_width("OK");
    let l1 = 320 - (n1 / 2);

    ui.confirm.lines = lines.iter().map(|&l| l.to_owned()).collect();
    ui.confirm.style = UI_CENTER | UI_INVERSE | UI_SMALLFONT;

    let fullscreen = imp.get_client_state().conn_state < ConnState::Connected;
    let m = &mut ui.menus[MenuId::Confirm];
    m.draw = Some(message_menu_draw);
    m.key = Some(confirm_menu_key);
    m.wrap_around = true;
    m.fullscreen = fullscreen;

    ui.confirm.yes = m.add_item(imp, button(ID_CONFIRM_YES, l1, 280, "OK"))?;

    ui_push_menu(ui, imp, MenuId::Confirm)?;

    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::Confirm, ui.confirm.yes)
}
