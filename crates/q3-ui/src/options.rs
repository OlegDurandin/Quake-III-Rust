//! Port of `code/q3_ui/ui_options.c`: the SYSTEM SETUP menu (graphics,
//! display, sound, network).

use q3_common::error::Q3Result;
use q3_shared::modules::ConnState;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";

const ID_GRAPHICS: i32 = 10;
const ID_DISPLAY: i32 = 11;
const ID_SOUND: i32 = 12;
const ID_NETWORK: i32 = 13;
const ID_BACK: i32 = 14;

const VERTICAL_SPACING: i32 = 34;

/// `s_options` has no state besides its menu.
#[derive(Debug, Clone, Default)]
pub struct State;

/// `Options_Event`.
fn options_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        ID_GRAPHICS => crate::video::ui_graphics_options_menu(ui, imp),
        ID_DISPLAY => crate::display::ui_display_options_menu(ui, imp),
        ID_SOUND => crate::sound::ui_sound_options_menu(ui, imp),
        ID_NETWORK => crate::network::ui_network_options_menu(ui, imp),
        ID_BACK => ui_pop_menu(ui, imp),
        _ => Ok(()),
    }
}

/// `SystemConfig_Cache`.
pub fn system_config_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_FRAMEL)?;
    imp.r_register_shader_no_mip(ART_FRAMER)?;
    imp.r_register_shader_no_mip(ART_BACK0)?;
    imp.r_register_shader_no_mip(ART_BACK1)?;
    Ok(())
}

/// `Options_MenuInit`.
pub fn options_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::Options] = Menu::default();

    system_config_cache(ui, imp)?;

    let cstate = imp.get_client_state();

    let m = &mut ui.menus[MenuId::Options];
    m.wrap_around = true;
    m.fullscreen = cstate.conn_state < ConnState::Connected;

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags: QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { flags: QMF_CENTER_JUSTIFY, x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "SYSTEM SETUP".into(), color: COLOR_WHITE, style: UI_CENTER }),
        ),
    )?;
    m.add_item(imp, bitmap(ART_FRAMEL, 8, 76, 256, 334))?;
    m.add_item(imp, bitmap(ART_FRAMER, 376, 76, 256, 334))?;

    let mut y = 168;
    for (id, string) in [(ID_GRAPHICS, "GRAPHICS"), (ID_DISPLAY, "DISPLAY"), (ID_SOUND, "SOUND"), (ID_NETWORK, "NETWORK")] {
        m.add_item(
            imp,
            MenuItem::new(
                MenuCommon {
                    flags: QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS,
                    callback: Some(options_event),
                    id,
                    x: 320,
                    y,
                    ..Default::default()
                },
                ItemKind::PText(MenuText { string: string.into(), color: COLOR_RED, style: UI_CENTER }),
            ),
        )?;
        y += VERTICAL_SPACING;
    }

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_BACK0.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                callback: Some(options_event),
                id: ID_BACK,
                x: 0,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
        ),
    )?;
    Ok(())
}

/// `UI_SystemConfigMenu`.
pub fn ui_system_config_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    options_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::Options)
}
