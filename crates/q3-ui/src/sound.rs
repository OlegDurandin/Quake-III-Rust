//! Port of `code/q3_ui/ui_sound.c`: the sound page of SYSTEM SETUP
//! (effects / music volume, sound quality).
//!
//! The ioq3 rewrite of this menu (SDL / OpenAL sound system, `s_sdlSpeed`,
//! an apply button) targets ioq3's sound backends and isn't adopted: the
//! engine keeps the retail `s_khz` / `s_compression` cvars.

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;

use crate::atoms::{ui_force_menu_off, ui_pop_menu, ui_push_menu};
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
const ID_EFFECTSVOLUME: i32 = 14;
const ID_MUSICVOLUME: i32 = 15;
const ID_QUALITY: i32 = 16;
//const ID_A3D: i32 = 17;
const ID_BACK: i32 = 18;

/// `quality_items`.
const QUALITY_ITEMS: [&str; 2] = ["Low", "High"];

/// The indices of the items of `soundOptionsInfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub sound: usize,
    pub sfxvolume: usize,
    pub musicvolume: usize,
    pub quality: usize,
}

/// `UI_SoundOptionsMenu_Event`.
fn ui_sound_options_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let m = &ui.menus[MenuId::SoundOptions];
    match r.id {
        ID_GRAPHICS => {
            ui_pop_menu(ui, imp)?;
            crate::video::ui_graphics_options_menu(ui, imp)?;
        }
        ID_DISPLAY => {
            ui_pop_menu(ui, imp)?;
            crate::display::ui_display_options_menu(ui, imp)?;
        }
        ID_SOUND => {}
        ID_NETWORK => {
            ui_pop_menu(ui, imp)?;
            crate::network::ui_network_options_menu(ui, imp)?;
        }
        ID_EFFECTSVOLUME => {
            imp.cvar_set_value("s_volume", m.items[ui.sound.sfxvolume].slider().curvalue / 10.0);
        }
        ID_MUSICVOLUME => {
            imp.cvar_set_value("s_musicvolume", m.items[ui.sound.musicvolume].slider().curvalue / 10.0);
        }
        ID_QUALITY => {
            if m.items[ui.sound.quality].list().curvalue != 0 {
                imp.cvar_set_value("s_khz", 22.0);
                imp.cvar_set_value("s_compression", 0.0);
            } else {
                imp.cvar_set_value("s_khz", 11.0);
                imp.cvar_set_value("s_compression", 1.0);
            }
            ui_force_menu_off(ui, imp)?;
            imp.cmd_execute_text(ExecWhen::Append, "snd_restart\n");
        }
        // ID_A3D is commented out in C
        ID_BACK => ui_pop_menu(ui, imp)?,
        _ => {}
    }
    Ok(())
}

/// `UI_SoundOptionsMenu_Init`.
fn ui_sound_options_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::SoundOptions] = Menu::default();
    ui.sound = State::default();

    ui_sound_options_menu_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::SoundOptions];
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
            MenuCommon { flags, id, callback: Some(ui_sound_options_menu_event), x: 216, y, ..Default::default() },
            ItemKind::PText(MenuText { string: string.into(), style: UI_RIGHT, color: COLOR_RED }),
        )
    };
    let widget = |name: &str, id, y, kind| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                callback: Some(ui_sound_options_menu_event),
                id,
                x: 400,
                y,
                ..Default::default()
            },
            kind,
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
    let sound = m.add_item(imp, tab(ID_SOUND, QMF_RIGHT_JUSTIFY, 240, "SOUND"))?;
    m.add_item(imp, tab(ID_NETWORK, QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS, 240 + PROP_HEIGHT, "NETWORK"))?;

    let mut y = (240.0 - 1.5 * (BIGCHAR_HEIGHT + 2) as f64) as i32;
    let slider = || ItemKind::Slider(MenuSlider { minvalue: 0.0, maxvalue: 10.0, ..Default::default() });
    let sfxvolume = m.add_item(imp, widget("Effects Volume:", ID_EFFECTSVOLUME, y, slider()))?;

    y += BIGCHAR_HEIGHT + 2;
    let musicvolume = m.add_item(imp, widget("Music Volume:", ID_MUSICVOLUME, y, slider()))?;

    y += BIGCHAR_HEIGHT + 2;
    let quality = m.add_item(
        imp,
        widget(
            "Sound Quality:",
            ID_QUALITY,
            y,
            ItemKind::SpinControl(MenuList {
                itemnames: QUALITY_ITEMS.iter().map(|s| s.to_string()).collect(),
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
                callback: Some(ui_sound_options_menu_event),
                id: ID_BACK,
                x: 0,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
        ),
    )?;

    m.items[sfxvolume].slider_mut().curvalue = imp.cvar_variable_value("s_volume") * 10.0;
    m.items[musicvolume].slider_mut().curvalue = imp.cvar_variable_value("s_musicvolume") * 10.0;
    m.items[quality].list_mut().curvalue = (imp.cvar_variable_value("s_compression") == 0.0) as i32;

    ui.sound = State { sound, sfxvolume, musicvolume, quality };
    Ok(())
}

/// `UI_SoundOptionsMenu_Cache`.
pub fn ui_sound_options_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_FRAMEL)?;
    imp.r_register_shader_no_mip(ART_FRAMER)?;
    imp.r_register_shader_no_mip(ART_BACK0)?;
    imp.r_register_shader_no_mip(ART_BACK1)?;
    Ok(())
}

/// `UI_SoundOptionsMenu`.
pub fn ui_sound_options_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_sound_options_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::SoundOptions)?;
    let sound = ui.sound.sound;
    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::SoundOptions, sound)
}
