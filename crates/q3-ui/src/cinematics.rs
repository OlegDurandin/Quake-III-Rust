//! Port of `code/q3_ui/ui_cinematics.c`: the CINEMATICS menu (replays the
//! id logo, intro, tier and end videos).

use q3_common::error::Q3Result;
use q3_shared::strings::atoi;
use q3_shared::ExecWhen;

use crate::atoms::{ui_argv, ui_pop_menu, ui_push_menu};
use crate::gameinfo::ui_can_show_tier_video;
use crate::local::*;
use crate::{qmenu, UiImport};

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";

const VERTICAL_SPACING: i32 = 30;

const ID_BACK: i32 = 10;
const ID_CIN_IDLOGO: i32 = 11;
const ID_CIN_INTRO: i32 = 12;
const ID_CIN_TIER1: i32 = 13;
const ID_CIN_END: i32 = 20;

/// `cinematics[]`: the video of each entry (`ID_CIN_IDLOGO + n`).
const CINEMATICS: [&str; 10] = ["idlogo", "intro", "tier1", "tier2", "tier3", "tier4", "tier5", "tier6", "tier7", "end"];

/// `cinematicsMenuInfo` has no state besides its menu.
#[derive(Debug, Clone, Default)]
pub struct State;

/// `UI_CinematicsMenu_BackEvent`.
fn ui_cinematics_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)
}

/// `UI_CinematicsMenu_Event`.
fn ui_cinematics_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let n = r.id - ID_CIN_IDLOGO;
    imp.cvar_set("nextmap", &format!("ui_cinematics {n}"));
    if ui.uis.demoversion && r.id == ID_CIN_END {
        imp.cmd_execute_text(ExecWhen::Append, "disconnect; cinematic demoEnd.RoQ 1\n");
    } else {
        let cmd = format!("disconnect; cinematic {}.RoQ\n", CINEMATICS[n as usize]);
        imp.cmd_execute_text(ExecWhen::Append, &cmd);
    }
    Ok(())
}

/// `UI_CinematicsMenu_Init`.
fn ui_cinematics_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_cinematics_menu_cache(ui, imp)?;

    ui.menus[MenuId::Cinematics] = Menu::default();
    ui.menus[MenuId::Cinematics].fullscreen = true;

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags: QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };

    let mut items = vec![
        MenuItem::new(
            MenuCommon { x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "CINEMATICS".into(), color: COLOR_WHITE, style: UI_CENTER }),
        ),
        bitmap(ART_FRAMEL, 0, 78, 256, 329),
        bitmap(ART_FRAMER, 376, 76, 256, 334),
    ];

    let entries =
        ["ID LOGO", "INTRO", "Tier 1", "Tier 2", "Tier 3", "Tier 4", "Tier 5", "Tier 6", "Tier 7", "END"];
    let mut y = 100;
    for (n, string) in entries.into_iter().enumerate() {
        let id = ID_CIN_IDLOGO + n as i32;
        let mut flags = QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS;
        let grayed = match id {
            ID_CIN_IDLOGO => false,
            ID_CIN_INTRO => ui.uis.demoversion,
            // tiers 1..7, and the end as tier 8
            _ => !ui_can_show_tier_video(ui, imp, id - ID_CIN_TIER1 + 1),
        };
        if grayed {
            flags |= QMF_GRAYED;
        }
        items.push(MenuItem::new(
            MenuCommon { flags, x: 320, y, id, callback: Some(ui_cinematics_menu_event), ..Default::default() },
            ItemKind::PText(MenuText { string: string.into(), color: COLOR_RED, style: UI_CENTER }),
        ));
        y += VERTICAL_SPACING;
    }

    items.push(MenuItem::new(
        MenuCommon {
            name: Some(ART_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            id: ID_BACK,
            callback: Some(ui_cinematics_menu_back_event),
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
    ));

    let m = &mut ui.menus[MenuId::Cinematics];
    for item in items {
        m.add_item(imp, item)?;
    }
    Ok(())
}

/// `UI_CinematicsMenu_Cache`.
pub fn ui_cinematics_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_BACK0, ART_BACK1, ART_FRAMEL, ART_FRAMER] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_CinematicsMenu`.
pub fn ui_cinematics_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_cinematics_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::Cinematics)
}

/// `UI_CinematicsMenu_f`: `ui_cinematics <n>` (the `nextmap` set by
/// [`ui_cinematics_menu_event`]) reopens the menu at entry `n`. An `n`
/// outside the menu leaves the cursor alone (C would index past
/// `menu.items`).
pub fn ui_cinematics_menu_f(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let n = atoi(&ui_argv(imp, 1));
    ui_cinematics_menu(ui, imp)?;
    if let Ok(index) = usize::try_from(n + 3) {
        qmenu::menu_set_cursor_to_item(ui, imp, MenuId::Cinematics, index)?;
    }
    Ok(())
}
