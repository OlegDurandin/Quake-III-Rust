//! Port of `code/q3_ui/ui_display.c`: the display page of SYSTEM SETUP
//! (brightness, screen size).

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
const ID_BRIGHTNESS: i32 = 14;
const ID_SCREENSIZE: i32 = 15;
const ID_BACK: i32 = 16;

/// The indices of the items of `displayOptionsInfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub display: usize,
    pub brightness: usize,
    pub screensize: usize,
}

/// `UI_DisplayOptionsMenu_Event`.
fn ui_display_options_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let m = &ui.menus[MenuId::DisplayOptions];
    match r.id {
        ID_GRAPHICS => {
            ui_pop_menu(ui, imp)?;
            crate::video::ui_graphics_options_menu(ui, imp)?;
        }
        ID_DISPLAY => {}
        ID_SOUND => {
            ui_pop_menu(ui, imp)?;
            crate::sound::ui_sound_options_menu(ui, imp)?;
        }
        ID_NETWORK => {
            ui_pop_menu(ui, imp)?;
            crate::network::ui_network_options_menu(ui, imp)?;
        }
        ID_BRIGHTNESS => {
            imp.cvar_set_value("r_gamma", m.items[ui.display.brightness].slider().curvalue / 10.0);
        }
        ID_SCREENSIZE => {
            imp.cvar_set_value("cg_viewsize", m.items[ui.display.screensize].slider().curvalue * 10.0);
        }
        ID_BACK => ui_pop_menu(ui, imp)?,
        _ => {}
    }
    Ok(())
}

/// `UI_DisplayOptionsMenu_Init`.
fn ui_display_options_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::DisplayOptions] = Menu::default();
    ui.display = State::default();

    ui_display_options_menu_cache(ui, imp)?;

    let device_supports_gamma = ui.uis.glconfig.device_supports_gamma != 0;
    let m = &mut ui.menus[MenuId::DisplayOptions];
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
            MenuCommon { flags, id, callback: Some(ui_display_options_menu_event), x: 216, y, ..Default::default() },
            ItemKind::PText(MenuText { string: string.into(), style: UI_RIGHT, color: COLOR_RED }),
        )
    };
    let slider = |name: &str, id, y, minvalue, maxvalue| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                callback: Some(ui_display_options_menu_event),
                id,
                x: 400,
                y,
                ..Default::default()
            },
            ItemKind::Slider(MenuSlider { minvalue, maxvalue, ..Default::default() }),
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
    let display = m.add_item(imp, tab(ID_DISPLAY, QMF_RIGHT_JUSTIFY, 240 - PROP_HEIGHT, "DISPLAY"))?;
    m.add_item(imp, tab(ID_SOUND, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, 240, "SOUND"))?;
    m.add_item(imp, tab(ID_NETWORK, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, 240 + PROP_HEIGHT, "NETWORK"))?;

    let mut y = 240 - (BIGCHAR_HEIGHT + 2);
    let mut brightness_item = slider("Brightness:", ID_BRIGHTNESS, y, 5.0, 20.0);
    if !device_supports_gamma {
        brightness_item.generic.flags |= QMF_GRAYED;
    }
    let brightness = m.add_item(imp, brightness_item)?;

    y += BIGCHAR_HEIGHT + 2;
    let screensize = m.add_item(imp, slider("Screen Size:", ID_SCREENSIZE, y, 3.0, 10.0))?;

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_BACK0.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                callback: Some(ui_display_options_menu_event),
                id: ID_BACK,
                x: 0,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
        ),
    )?;

    m.items[brightness].slider_mut().curvalue = imp.cvar_variable_value("r_gamma") * 10.0;
    m.items[screensize].slider_mut().curvalue = imp.cvar_variable_value("cg_viewsize") / 10.0;

    ui.display = State { display, brightness, screensize };
    Ok(())
}

/// `UI_DisplayOptionsMenu_Cache`.
pub fn ui_display_options_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_FRAMEL)?;
    imp.r_register_shader_no_mip(ART_FRAMER)?;
    imp.r_register_shader_no_mip(ART_BACK0)?;
    imp.r_register_shader_no_mip(ART_BACK1)?;
    Ok(())
}

/// `UI_DisplayOptionsMenu`.
pub fn ui_display_options_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_display_options_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::DisplayOptions)?;
    let display = ui.display.display;
    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::DisplayOptions, display)
}
