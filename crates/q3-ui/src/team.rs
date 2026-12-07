//! Port of `code/q3_ui/ui_team.c`: the in-game START menu (join red /
//! blue / game, spectate).

use q3_bg::{GT_FFA, GT_SINGLE_PLAYER, GT_TOURNAMENT};
use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::strings::atoi;
use q3_shared::{ExecWhen, CS_SERVERINFO};

use crate::atoms::{ui_force_menu_off, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const TEAMMAIN_FRAME: &str = "menu/art/cut_frame";

const ID_JOINRED: i32 = 100;
const ID_JOINBLUE: i32 = 101;
const ID_JOINGAME: i32 = 102;
const ID_SPECTATE: i32 = 103;

/// `s_teammain` has no state besides its menu.
#[derive(Debug, Clone, Default)]
pub struct State;

/// `TeamMain_MenuEvent`.
fn team_main_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let cmd = match r.id {
        ID_JOINRED => "cmd team red\n",
        ID_JOINBLUE => "cmd team blue\n",
        ID_JOINGAME => "cmd team free\n",
        ID_SPECTATE => "cmd team spectator\n",
        _ => return Ok(()),
    };
    imp.cmd_execute_text(ExecWhen::Append, cmd);
    ui_force_menu_off(ui, imp)
}

/// `TeamMain_MenuInit`. (ioq3 drops the last, unused `y += 20`.)
pub fn team_main_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::TeamMain] = Menu::default();

    team_main_cache(ui, imp)?;

    let info = imp.get_config_string(CS_SERVERINFO as i32).unwrap_or_default();
    let gametype = atoi(info::value_for_key(&info, "g_gametype"));

    // set initial states
    let (gray_teams, gray_game) = match gametype {
        GT_SINGLE_PLAYER | GT_FFA | GT_TOURNAMENT => (true, false),
        // default, GT_TEAM, GT_CTF
        _ => (false, true),
    };

    let m = &mut ui.menus[MenuId::TeamMain];
    m.wrap_around = true;
    m.fullscreen = false;

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { flags: QMF_INACTIVE, name: Some(TEAMMAIN_FRAME.into()), x: 142, y: 118, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width: 359, height: 256, ..Default::default() }),
        ),
    )?;

    let entries = [
        (ID_JOINRED, "JOIN RED", gray_teams),
        (ID_JOINBLUE, "JOIN BLUE", gray_teams),
        (ID_JOINGAME, "JOIN GAME", gray_game),
        (ID_SPECTATE, "SPECTATE", false),
    ];
    let mut y = 194;
    for (id, string, grayed) in entries {
        let mut flags = QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS;
        if grayed {
            flags |= QMF_GRAYED;
        }
        m.add_item(
            imp,
            MenuItem::new(
                MenuCommon { flags, id, callback: Some(team_main_menu_event), x: 320, y, ..Default::default() },
                ItemKind::PText(MenuText { string: string.into(), style: UI_CENTER | UI_SMALLFONT, color: COLOR_RED }),
            ),
        )?;
        y += 20;
    }
    Ok(())
}

/// `TeamMain_Cache`.
pub fn team_main_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(TEAMMAIN_FRAME)?;
    Ok(())
}

/// `UI_TeamMainMenu`.
pub fn ui_team_main_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    team_main_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::TeamMain)
}
