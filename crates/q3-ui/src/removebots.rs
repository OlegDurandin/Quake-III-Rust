//! Port of `code/q3_ui/ui_removebots.c`: the in-game REMOVE BOTS menu
//! (`clientkick <client number>`).

use q3_bg::{CS_PLAYERS, MAX_BOTS};
use q3_common::error::Q3Result;
use q3_shared::math::Vec4;
use q3_shared::info;
use q3_shared::strings::{atoi, clean_str};
use q3_shared::{ExecWhen, CS_SERVERINFO};

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const ART_BACKGROUND: &str = "menu/art/addbotframe";
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_DELETE0: &str = "menu/art/delete_0";
const ART_DELETE1: &str = "menu/art/delete_1";
const ART_ARROWS: &str = "menu/art/arrows_vert_0";
const ART_ARROWUP: &str = "menu/art/arrows_vert_top";
const ART_ARROWDOWN: &str = "menu/art/arrows_vert_bot";

const ID_UP: i32 = 10;
const ID_DOWN: i32 = 11;
const ID_DELETE: i32 = 12;
const ID_BACK: i32 = 13;
const ID_BOTNAME0: i32 = 20;

/// The non-menu fields of `removeBotsMenuInfo`.
#[derive(Debug, Clone)]
pub struct State {
    pub num_bots: i32,
    pub base_bot_num: i32,
    pub selected_bot_num: i32,
    /// `botnames[7]`: the names shown by the bot entries.
    pub botnames: [String; 7],
    /// `botClientNums[MAX_BOTS]`: the client number of each bot; the
    /// entries past `num_bots` are 0, like the zeroed C array.
    pub bot_client_nums: Vec<i32>,
    /// The item indices of `bots[0..count]`.
    bots: Vec<usize>,
}

impl Default for State {
    fn default() -> Self {
        State {
            num_bots: 0,
            base_bot_num: 0,
            selected_bot_num: 0,
            botnames: Default::default(),
            bot_client_nums: vec![0; MAX_BOTS],
            bots: Vec::new(),
        }
    }
}

/// Sets the colour of bot entry `n` (`bots[n].color`), if it exists.
fn set_bot_color(ui: &mut Ui, n: i32, color: Vec4) {
    if let Some(&idx) = usize::try_from(n).ok().and_then(|n| ui.removebots.bots.get(n)) {
        ui.menus[MenuId::RemoveBots].items[idx].text_mut().color = color;
    }
}

/// `bot_client_nums[i]`, 0 outside the array.
fn bot_client_num(st: &State, i: i32) -> i32 {
    usize::try_from(i).ok().and_then(|i| st.bot_client_nums.get(i)).copied().unwrap_or(0)
}

/// `UI_RemoveBotsMenu_SetBotNames`: fills `botnames` from `baseBotNum` (and
/// the entries' strings, which point at them in C).
fn ui_remove_bots_menu_set_bot_names(ui: &mut Ui, imp: &mut dyn UiImport) {
    let st = &mut ui.removebots;
    let mut n = 0;
    while n < 7 && st.base_bot_num + n < st.num_bots {
        let client = bot_client_num(st, st.base_bot_num + n);
        let info = imp.get_config_string(CS_PLAYERS as i32 + client).unwrap_or_default();
        let name: String = info::value_for_key(&info, "n").chars().take(32 - 1).collect();
        st.botnames[n as usize] = clean_str(&name);
        n += 1;
    }

    for (n, &idx) in ui.removebots.bots.iter().enumerate() {
        ui.menus[MenuId::RemoveBots].items[idx].text_mut().string = ui.removebots.botnames[n].clone();
    }
}

/// `UI_RemoveBotsMenu_DeleteEvent`.
fn ui_remove_bots_menu_delete_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let st = &ui.removebots;
    let client = bot_client_num(st, st.base_bot_num + st.selected_bot_num);
    imp.cmd_execute_text(ExecWhen::Append, &format!("clientkick {client}\n"));
    Ok(())
}

/// `UI_RemoveBotsMenu_BotEvent`.
fn ui_remove_bots_menu_bot_event(ui: &mut Ui, _imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    set_bot_color(ui, ui.removebots.selected_bot_num, COLOR_ORANGE);
    ui.removebots.selected_bot_num = r.id - ID_BOTNAME0;
    set_bot_color(ui, ui.removebots.selected_bot_num, COLOR_WHITE);
    Ok(())
}

/// `UI_RemoveBotsMenu_BackEvent`.
fn ui_remove_bots_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)
}

/// `UI_RemoveBotsMenu_UpEvent`.
fn ui_remove_bots_menu_up_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    if ui.removebots.base_bot_num > 0 {
        ui.removebots.base_bot_num -= 1;
        ui_remove_bots_menu_set_bot_names(ui, imp);
    }
    Ok(())
}

/// `UI_RemoveBotsMenu_DownEvent`.
fn ui_remove_bots_menu_down_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    if ui.removebots.base_bot_num + 7 < ui.removebots.num_bots {
        ui.removebots.base_bot_num += 1;
        ui_remove_bots_menu_set_bot_names(ui, imp);
    }
    Ok(())
}

/// `UI_RemoveBotsMenu_GetBots`: the clients with a `skill` (bots).
fn ui_remove_bots_menu_get_bots(ui: &mut Ui, imp: &mut dyn UiImport) {
    let info = imp.get_config_string(CS_SERVERINFO as i32).unwrap_or_default();
    let num_players = atoi(info::value_for_key(&info, "sv_maxclients"));

    let st = &mut ui.removebots;
    st.num_bots = 0;

    for n in 0..num_players {
        let info = imp.get_config_string(CS_PLAYERS as i32 + n).unwrap_or_default();

        let is_bot = atoi(info::value_for_key(&info, "skill"));
        if is_bot == 0 {
            continue;
        }

        // (C has no bound here; MAX_CLIENTS < MAX_BOTS)
        if let Some(slot) = st.bot_client_nums.get_mut(st.num_bots as usize) {
            *slot = n;
            st.num_bots += 1;
        }
    }
}

/// `UI_RemoveBots_Cache`.
pub fn ui_remove_bots_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_BACKGROUND, ART_BACK0, ART_BACK1, ART_DELETE0, ART_DELETE1] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_RemoveBotsMenu_Init`.
fn ui_remove_bots_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.removebots = State::default();
    ui.menus[MenuId::RemoveBots] = Menu::default();
    let m = &mut ui.menus[MenuId::RemoveBots];
    m.fullscreen = false;
    m.wrap_around = true;

    ui_remove_bots_cache(ui, imp)?;

    ui_remove_bots_menu_get_bots(ui, imp);
    ui_remove_bots_menu_set_bot_names(ui, imp);
    let count = ui.removebots.num_bots.min(7);

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "REMOVE BOTS".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let background = MenuItem::new(
        MenuCommon {
            name: Some(ART_BACKGROUND.into()),
            flags: QMF_INACTIVE,
            x: 320 - 233,
            y: 240 - 166,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 466, height: 332, ..Default::default() }),
    );
    let arrows = MenuItem::new(
        MenuCommon { name: Some(ART_ARROWS.into()), flags: QMF_INACTIVE, x: 200, y: 128, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 64, height: 128, ..Default::default() }),
    );
    let arrow = |id, callback: ItemCallback, y, focuspic: &str| {
        MenuItem::new(
            MenuCommon {
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                x: 200,
                y,
                id,
                callback: Some(callback),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 64, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };
    let up = arrow(ID_UP, ui_remove_bots_menu_up_event, 128, ART_ARROWUP);
    let down = arrow(ID_DOWN, ui_remove_bots_menu_down_event, 128 + 64, ART_ARROWDOWN);

    let mut bots = Vec::new();
    let mut y = 120;
    for n in 0..count {
        bots.push(MenuItem::new(
            MenuCommon {
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                id: ID_BOTNAME0 + n,
                x: 320 - 56,
                y,
                callback: Some(ui_remove_bots_menu_bot_event),
                ..Default::default()
            },
            ItemKind::PText(MenuText {
                string: ui.removebots.botnames[n as usize].clone(),
                color: COLOR_ORANGE,
                style: UI_LEFT | UI_SMALLFONT,
            }),
        ));
        y += 20;
    }

    let button = |name: &str, focuspic: &str, id, callback: ItemCallback, x| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                id,
                callback: Some(callback),
                x,
                y: 256 + 128 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };
    let delete = button(ART_DELETE0, ART_DELETE1, ID_DELETE, ui_remove_bots_menu_delete_event, 320 + 128 - 128);
    let back = button(ART_BACK0, ART_BACK1, ID_BACK, ui_remove_bots_menu_back_event, 320 - 128);

    let m = &mut ui.menus[MenuId::RemoveBots];
    m.add_item(imp, background)?;
    m.add_item(imp, banner)?;
    m.add_item(imp, arrows)?;
    m.add_item(imp, up)?;
    m.add_item(imp, down)?;
    for bot in bots {
        let idx = m.add_item(imp, bot)?;
        ui.removebots.bots.push(idx);
    }
    m.add_item(imp, delete)?;
    m.add_item(imp, back)?;

    ui.removebots.base_bot_num = 0;
    ui.removebots.selected_bot_num = 0;
    set_bot_color(ui, 0, COLOR_WHITE);
    Ok(())
}

/// `UI_RemoveBotsMenu`.
pub fn ui_remove_bots_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_remove_bots_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::RemoveBots)
}
