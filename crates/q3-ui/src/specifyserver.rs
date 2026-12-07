//! Port of `code/q3_ui/ui_specifyserver.c`: the SPECIFY SERVER menu
//! (connect to an address and port typed in). ioq3 has no changes to this
//! file.

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const SPECIFYSERVER_FRAMEL: &str = "menu/art/frame2_l";
const SPECIFYSERVER_FRAMER: &str = "menu/art/frame1_r";
const SPECIFYSERVER_BACK0: &str = "menu/art/back_0";
const SPECIFYSERVER_BACK1: &str = "menu/art/back_1";
const SPECIFYSERVER_FIGHT0: &str = "menu/art/fight_0";
const SPECIFYSERVER_FIGHT1: &str = "menu/art/fight_1";

const ID_SPECIFYSERVERBACK: i32 = 102;
const ID_SPECIFYSERVERGO: i32 = 103;

/// `specifyserver_artlist`.
const SPECIFYSERVER_ARTLIST: [&str; 6] = [
    SPECIFYSERVER_FRAMEL,
    SPECIFYSERVER_FRAMER,
    SPECIFYSERVER_BACK0,
    SPECIFYSERVER_BACK1,
    SPECIFYSERVER_FIGHT0,
    SPECIFYSERVER_FIGHT1,
];

/// The non-menu fields of `s_specifyserver`: the item indices of the edit
/// fields.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub domain: usize,
    pub port: usize,
}

/// `SpecifyServer_Event`.
fn specify_server_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    match r.id {
        ID_SPECIFYSERVERGO => {
            if event != QM_ACTIVATED {
                return Ok(());
            }

            let m = &ui.menus[MenuId::SpecifyServer];
            let domain = m.items[ui.specifyserver.domain].field();
            let port = m.items[ui.specifyserver.port].field();
            if !domain.is_empty() {
                let mut buff = domain.text();
                if !port.is_empty() {
                    // Com_sprintf( buff+strlen(buff), 128, ":%s", ... )
                    let suffix: String = format!(":{}", port.text()).chars().take(127).collect();
                    buff.push_str(&suffix);
                }

                imp.cmd_execute_text(ExecWhen::Append, &format!("connect {buff}\n"));
            }
        }

        ID_SPECIFYSERVERBACK => {
            if event != QM_ACTIVATED {
                return Ok(());
            }

            ui_pop_menu(ui, imp)?;
        }
        _ => {}
    }
    Ok(())
}

/// `SpecifyServer_MenuInit`.
pub fn specify_server_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // zero set all our globals
    ui.menus[MenuId::SpecifyServer] = Menu::default();
    ui.specifyserver = State::default();

    specify_server_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::SpecifyServer];
    m.wrap_around = true;
    m.fullscreen = true;

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "SPECIFY SERVER".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );

    let framel = MenuItem::new(
        MenuCommon { name: Some(SPECIFYSERVER_FRAMEL.into()), flags: QMF_INACTIVE, x: 0, y: 78, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 256, height: 329, ..Default::default() }),
    );

    let framer = MenuItem::new(
        MenuCommon { name: Some(SPECIFYSERVER_FRAMER.into()), flags: QMF_INACTIVE, x: 376, y: 76, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 256, height: 334, ..Default::default() }),
    );

    let domain = MenuItem::new(
        MenuCommon {
            name: Some("Address:".into()),
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            x: 206,
            y: 220,
            ..Default::default()
        },
        ItemKind::Field(MField { width_in_chars: 38, maxchars: 80, ..Default::default() }),
    );

    let port = MenuItem::new(
        MenuCommon {
            name: Some("Port:".into()),
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT | QMF_NUMBERSONLY,
            x: 206,
            y: 250,
            ..Default::default()
        },
        ItemKind::Field(MField { width_in_chars: 6, maxchars: 5, ..Default::default() }),
    );

    let go = MenuItem::new(
        MenuCommon {
            name: Some(SPECIFYSERVER_FIGHT0.into()),
            flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(specify_server_event),
            id: ID_SPECIFYSERVERGO,
            x: 640,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap {
            width: 128,
            height: 64,
            focuspic: Some(SPECIFYSERVER_FIGHT1.into()),
            ..Default::default()
        }),
    );

    let back = MenuItem::new(
        MenuCommon {
            name: Some(SPECIFYSERVER_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(specify_server_event),
            id: ID_SPECIFYSERVERBACK,
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap {
            width: 128,
            height: 64,
            focuspic: Some(SPECIFYSERVER_BACK1.into()),
            ..Default::default()
        }),
    );

    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;
    ui.specifyserver.domain = m.add_item(imp, domain)?;
    ui.specifyserver.port = m.add_item(imp, port)?;
    m.add_item(imp, go)?;
    m.add_item(imp, back)?;

    // Com_sprintf( buffer, 6, "%i", 27960 )
    m.items[ui.specifyserver.port].field_mut().set_text("27960");
    Ok(())
}

/// `SpecifyServer_Cache`.
pub fn specify_server_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // touch all our pics
    for name in SPECIFYSERVER_ARTLIST {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_SpecifyServerMenu`.
pub fn ui_specify_server_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    specify_server_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::SpecifyServer)
}
