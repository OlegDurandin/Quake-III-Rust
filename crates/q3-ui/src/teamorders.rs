//! Port of `code/q3_ui/ui_teamorders.c`: the TEAM ORDERS menu (pick a bot
//! on your team, or everyone, then an order sent with `say_team`).

use q3_bg::{CS_PLAYERS, GT_CTF, GT_TEAM, TEAM_SPECTATOR};
use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::strings::{atoi, clean_str};
use q3_shared::{ExecWhen, CS_SERVERINFO};

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::{qmenu, UiImport};

const ART_FRAME: &str = "menu/art/addbotframe";
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";

const ID_LIST_BOTS: i32 = 10;
const ID_LIST_CTF_ORDERS: i32 = 11;
const ID_LIST_TEAM_ORDERS: i32 = 12;

/// `ctfOrders` (`NUM_CTF_ORDERS` entries).
const CTF_ORDERS: [&str; 7] = [
    "I Am the Leader",
    "Defend the Base",
    "Follow Me",
    "Get Enemy Flag",
    "Camp Here",
    "Report",
    "I Relinquish Command",
];

/// `ctfMessages`: `%s` is the bot's name.
const CTF_MESSAGES: [&str; 7] = [
    "i am the leader",
    "%s defend the base",
    "%s follow me",
    "%s get enemy flag",
    "%s camp here",
    "%s report",
    "i stop being the leader",
];

/// `teamOrders` (`NUM_TEAM_ORDERS` entries).
const TEAM_ORDERS: [&str; 6] = ["I Am the Leader", "Follow Me", "Roam", "Camp Here", "Report", "I Relinquish Command"];

/// `teamMessages`: `%s` is the bot's name.
const TEAM_MESSAGES: [&str; 6] =
    ["i am the leader", "%s follow me", "%s roam", "%s camp here", "%s report", "i stop being the leader"];

/// The non-menu fields of `teamOrdersMenuInfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub gametype: i32,
    /// `numBots` (including "Everyone").
    pub num_bots: i32,
    /// `selectedBot`.
    pub selected_bot: i32,
    /// `botNames` (and `bots`, which points at them): "Everyone", then the
    /// bots on the player's team; at most 9.
    pub bot_names: Vec<String>,
    /// The item index of `teamOrdersMenuInfo.list`.
    list: usize,
}

/// `UI_TeamOrdersMenu_BackEvent`.
fn ui_team_orders_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)
}

/// `UI_TeamOrdersMenu_SetList`.
fn ui_team_orders_menu_set_list(ui: &mut Ui, id: i32) {
    let (id, names): (i32, Vec<String>) = match id {
        ID_LIST_CTF_ORDERS => (id, CTF_ORDERS.iter().map(|&s| s.into()).collect()),
        ID_LIST_TEAM_ORDERS => (id, TEAM_ORDERS.iter().map(|&s| s.into()).collect()),
        // default, ID_LIST_BOTS
        _ => (id, ui.teamorders.bot_names.iter().take(ui.teamorders.num_bots as usize).cloned().collect()),
    };
    let it = &mut ui.menus[MenuId::TeamOrders].items[ui.teamorders.list];
    it.generic.id = id;
    let l = it.list_mut();
    l.numitems = names.len() as i32;
    l.itemnames = names;
    let numitems = l.numitems;
    it.generic.bottom = it.generic.top + numitems * PROP_HEIGHT;
}

/// `UI_TeamOrdersMenu_Key`.
fn ui_team_orders_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    let menu = MenuId::TeamOrders;
    let list = ui.teamorders.list;
    if ui.menus[menu].item_at_cursor() != Some(list) {
        return qmenu::menu_default_key(ui, imp, menu, key);
    }

    let (move_sound, null_sound) = (ui.uis.menu_move_sound, ui.uis.menu_null_sound);
    match key {
        K_MOUSE1 => {
            let g = &ui.menus[menu].items[list].generic;
            let (x, y) = (g.left, g.top);
            if ui.uis.cursor_in_rect(x, y, g.right - x, g.bottom - y) {
                let index = (ui.uis.cursory - y) / PROP_HEIGHT;
                let it = &mut ui.menus[menu].items[list];
                let l = it.list_mut();
                l.oldvalue = l.curvalue;
                l.curvalue = index;
                if it.generic.callback.is_some() {
                    let r = qmenu::item_ref(ui, menu, list);
                    qmenu::call_callback(ui, imp, r, QM_ACTIVATED)?;
                    return Ok(move_sound);
                }
            }
            return Ok(null_sound);
        }
        K_KP_UPARROW | K_UPARROW => {
            let l = ui.menus[menu].items[list].list_mut();
            l.oldvalue = l.curvalue;
            if l.curvalue == 0 {
                l.curvalue = l.numitems - 1;
            } else {
                l.curvalue -= 1;
            }
            return Ok(move_sound);
        }
        K_KP_DOWNARROW | K_DOWNARROW => {
            let l = ui.menus[menu].items[list].list_mut();
            l.oldvalue = l.curvalue;
            if l.curvalue == l.numitems - 1 {
                l.curvalue = 0;
            } else {
                l.curvalue += 1;
            }
            return Ok(move_sound);
        }
        _ => {}
    }

    qmenu::menu_default_key(ui, imp, menu, key)
}

/// `UI_TeamOrdersMenu_ListDraw`.
fn ui_team_orders_menu_list_draw(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let m = &ui.menus[r.menu];
    let it = &m.items[r.index];
    let l = it.list();

    let hasfocus = m.cursor == it.generic.menu_position;

    let x = 320; // l->generic.x
    let mut y = it.generic.y;
    for i in 0..l.numitems {
        let mut style = UI_LEFT | UI_SMALLFONT | UI_CENTER;
        let color = if i == l.curvalue {
            if hasfocus {
                style |= UI_PULSE;
            }
            COLOR_YELLOW
        } else {
            COLOR_ORANGE
        };

        ui.uis.draw_proportional_string(imp, x, y, l.name(i), style, color);
        y += PROP_HEIGHT;
    }
    Ok(())
}

/// `UI_TeamOrdersMenu_ListEvent`.
fn ui_team_orders_menu_list_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let id = r.id;
    let selection = ui.menus[r].list().curvalue;

    if id == ID_LIST_BOTS {
        ui.teamorders.selected_bot = selection;
        if ui.teamorders.gametype == GT_CTF {
            ui_team_orders_menu_set_list(ui, ID_LIST_CTF_ORDERS);
        } else {
            ui_team_orders_menu_set_list(ui, ID_LIST_TEAM_ORDERS);
        }
        return Ok(());
    }

    let messages: &[&str] = if id == ID_LIST_CTF_ORDERS { &CTF_MESSAGES } else { &TEAM_MESSAGES };
    let Some(format) = usize::try_from(selection).ok().and_then(|s| messages.get(s)) else { return Ok(()) };
    let bot = usize::try_from(ui.teamorders.selected_bot)
        .ok()
        .and_then(|b| ui.teamorders.bot_names.get(b))
        .map_or("", |s| s.as_str());
    let message: String = format.replacen("%s", bot, 1).chars().take(256 - 1).collect();
    imp.cmd_execute_text(ExecWhen::Append, &format!("say_team \"{message}\"\n"));
    ui_pop_menu(ui, imp)
}

/// `UI_TeamOrdersMenu_BuildBotList`.
///
/// ioq3 fix: the player's own team is read before the loop. Retail set
/// it to `TEAM_SPECTATOR` at the top of every iteration (and only read it
/// on the player's own slot, then `continue`d), so no bot ever matched it
/// and the list only held "Everyone".
fn ui_team_orders_menu_build_bot_list(ui: &mut Ui, imp: &mut dyn UiImport) {
    let cs = imp.get_client_state();

    let st = &mut ui.teamorders;
    st.bot_names = vec!["Everyone".into()];
    st.num_bots = 1;

    let info = imp.get_config_string(CS_SERVERINFO as i32).unwrap_or_default();
    let num_players = atoi(info::value_for_key(&info, "sv_maxclients"));
    st.gametype = atoi(info::value_for_key(&info, "g_gametype"));

    let info = imp.get_config_string(CS_PLAYERS as i32 + cs.client_num).unwrap_or_default();
    let player_team = info::value_for_key(&info, "t").chars().next();

    let mut n = 0;
    while n < num_players && st.num_bots < 9 {
        if n == cs.client_num {
            n += 1;
            continue;
        }

        let info = imp.get_config_string(CS_PLAYERS as i32 + n).unwrap_or_default();

        let is_bot = atoi(info::value_for_key(&info, "skill"));
        if is_bot == 0 {
            n += 1;
            continue;
        }

        let bot_team = info::value_for_key(&info, "t").chars().next();
        if bot_team != player_team {
            n += 1;
            continue;
        }

        let name: String = info::value_for_key(&info, "n").chars().take(16 - 1).collect();
        st.bot_names.push(clean_str(&name));
        st.num_bots += 1;
        n += 1;
    }
}

/// `UI_TeamOrdersMenu_Init`.
fn ui_team_orders_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_team_orders_menu_cache(ui, imp)?;

    ui.teamorders = State::default();
    ui.menus[MenuId::TeamOrders] = Menu::default();
    ui.menus[MenuId::TeamOrders].fullscreen = false;
    ui.menus[MenuId::TeamOrders].key = Some(ui_team_orders_menu_key);

    ui_team_orders_menu_build_bot_list(ui, imp);

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "TEAM ORDERS".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let frame = MenuItem::new(
        MenuCommon { flags: QMF_INACTIVE, name: Some(ART_FRAME.into()), x: 320 - 233, y: 240 - 166, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 466, height: 332, ..Default::default() }),
    );
    let list = MenuItem::new(
        MenuCommon {
            flags: QMF_PULSEIFFOCUS,
            ownerdraw: Some(ui_team_orders_menu_list_draw),
            callback: Some(ui_team_orders_menu_list_event),
            x: 320 - 64,
            y: 120,
            ..Default::default()
        },
        ItemKind::ScrollList(MenuList::default()),
    );
    let back = MenuItem::new(
        MenuCommon {
            name: Some(ART_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            callback: Some(ui_team_orders_menu_back_event),
            x: 0,
            y: 480 - 64,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
    );

    let m = &mut ui.menus[MenuId::TeamOrders];
    m.add_item(imp, banner)?;
    m.add_item(imp, frame)?;
    let list = m.add_item(imp, list)?;
    m.add_item(imp, back)?;
    ui.teamorders.list = list;

    let g = &mut m.items[list].generic;
    g.left = 220;
    g.top = g.y;
    g.right = 420;
    ui_team_orders_menu_set_list(ui, ID_LIST_BOTS);
    Ok(())
}

/// `UI_TeamOrdersMenu_Cache`.
pub fn ui_team_orders_menu_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_FRAME, ART_BACK0, ART_BACK1] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_TeamOrdersMenu`.
pub fn ui_team_orders_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_team_orders_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::TeamOrders)
}

/// `UI_TeamOrdersMenu_f`: the `ui_teamOrders` command; only in team games
/// and not for spectators.
pub fn ui_team_orders_menu_f(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // make sure it's a team game
    let info = imp.get_config_string(CS_SERVERINFO as i32).unwrap_or_default();
    ui.teamorders.gametype = atoi(info::value_for_key(&info, "g_gametype"));
    if ui.teamorders.gametype < GT_TEAM {
        return Ok(());
    }

    // not available to spectators
    let cs = imp.get_client_state();
    let info = imp.get_config_string(CS_PLAYERS as i32 + cs.client_num).unwrap_or_default();
    let team = atoi(info::value_for_key(&info, "t"));
    if team == TEAM_SPECTATOR {
        return Ok(());
    }

    ui_team_orders_menu(ui, imp)
}
