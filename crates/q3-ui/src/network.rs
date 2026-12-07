//! Port of `code/q3_ui/ui_network.c`: the network page of SYSTEM SETUP
//! (data rate).

use q3_common::error::Q3Result;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::{qmenu, UiImport};

const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";

const ID_GRAPHICS: i32 = 10;
const ID_DISPLAY: i32 = 11;
const ID_SOUND: i32 = 12;
const ID_NETWORK: i32 = 13;
const ID_RATE: i32 = 14;
const ID_BACK: i32 = 15;

/// `rate_items`.
const RATE_ITEMS: [&str; 5] = ["<= 28.8K", "33.6K", "56K", "ISDN", "LAN/Cable/xDSL"];

/// The indices of the items of `networkOptionsInfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub network: usize,
    pub rate: usize,
}

/// `UI_NetworkOptionsMenu_Event`.
fn ui_network_options_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_GRAPHICS => {
            ui_pop_menu(ui, imp)?;
            crate::video::ui_graphics_options_menu(ui, imp)?;
        }
        ID_DISPLAY => {
            ui_pop_menu(ui, imp)?;
            crate::display::ui_display_options_menu(ui, imp)?;
        }
        ID_SOUND => {
            ui_pop_menu(ui, imp)?;
            crate::sound::ui_sound_options_menu(ui, imp)?;
        }
        ID_NETWORK => {}
        ID_RATE => match ui.menus[MenuId::NetworkOptions].items[ui.network.rate].list().curvalue {
            0 => imp.cvar_set_value("rate", 2500.0),
            1 => imp.cvar_set_value("rate", 3000.0),
            2 => imp.cvar_set_value("rate", 4000.0),
            3 => imp.cvar_set_value("rate", 5000.0),
            4 => imp.cvar_set_value("rate", 25000.0),
            _ => {}
        },
        ID_BACK => ui_pop_menu(ui, imp)?,
        _ => {}
    }
    Ok(())
}

/// `UI_NetworkOptionsMenu_Init`.
fn ui_network_options_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::NetworkOptions] = Menu::default();
    ui.network = State::default();

    ui_network_options_menu_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::NetworkOptions];
    m.wrap_around = true;
    m.fullscreen = true;

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags: QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };
    let tab = |id, flags, y, string: &str| {
        MenuItem::new(
            MenuCommon { flags, id, callback: Some(ui_network_options_menu_event), x: 216, y, ..Default::default() },
            ItemKind::PText(MenuText { string: string.into(), style: UI_RIGHT, color: COLOR_RED }),
        )
    };

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { flags: QMF_CENTER_JUSTIFY, x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "SYSTEM SETUP".into(), color: COLOR_WHITE, style: UI_CENTER }),
        ),
    )?;
    m.add_item(imp, bitmap(ART_FRAMEL, 0, 78, 256, 329))?;
    m.add_item(imp, bitmap(ART_FRAMER, 376, 76, 256, 334))?;

    m.add_item(imp, tab(ID_GRAPHICS, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, 240 - 2 * PROP_HEIGHT, "GRAPHICS"))?;
    m.add_item(imp, tab(ID_DISPLAY, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, 240 - PROP_HEIGHT, "DISPLAY"))?;
    m.add_item(imp, tab(ID_SOUND, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, 240, "SOUND"))?;
    let network = m.add_item(imp, tab(ID_NETWORK, QMF_RIGHT_JUSTIFY, 240 + PROP_HEIGHT, "NETWORK"))?;

    let y = 240 - (BIGCHAR_HEIGHT + 2);
    let rate = m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some("Data Rate:".into()),
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                callback: Some(ui_network_options_menu_event),
                id: ID_RATE,
                x: 400,
                y,
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList {
                itemnames: RATE_ITEMS.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            }),
        ),
    )?;

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_BACK0.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                callback: Some(ui_network_options_menu_event),
                id: ID_BACK,
                x: 0,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
        ),
    )?;

    let rate_value = imp.cvar_variable_value("rate") as i32;
    m.items[rate].list_mut().curvalue = if rate_value <= 2500 {
        0
    } else if rate_value <= 3000 {
        1
    } else if rate_value <= 4000 {
        2
    } else if rate_value <= 5000 {
        3
    } else {
        4
    };

    ui.network = State { network, rate };
    Ok(())
}

/// `UI_NetworkOptionsMenu_Cache`.
pub fn ui_network_options_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_FRAMEL)?;
    imp.r_register_shader_no_mip(ART_FRAMER)?;
    imp.r_register_shader_no_mip(ART_BACK0)?;
    imp.r_register_shader_no_mip(ART_BACK1)?;
    Ok(())
}

/// `UI_NetworkOptionsMenu`.
pub fn ui_network_options_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_network_options_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::NetworkOptions)?;
    let network = ui.network.network;
    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::NetworkOptions, network)
}
