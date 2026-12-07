//! Multiplayer server browser from `code/q3_ui/ui_servers2.c`.
use crate::{
    AS_FAVORITES, AS_GLOBAL, AS_LOCAL, UiImport,
    atoms::{ui_pop_menu, ui_push_menu},
    confirm,
    local::{keys::*, *},
    qmenu,
};
use q3_common::error::Q3Result;
use q3_shared::{
    ExecWhen, info,
    strings::{atoi, clean_str},
};
use std::cmp::Ordering;

const MENU: MenuId = MenuId::ArenaServers;
const FAVORITES: usize = 7;
const WORLD_MESSAGE: &str = "Visit www.quake3world.com - News, Community, Events, Files";
pub const PUNKBUSTER_ITEMS: [&str; 2] = ["Disabled", "Enabled"];

#[derive(Debug, Clone, Default)]
struct Server {
    address: String,
    hostname: String,
    map: String,
    clients: i32,
    capacity: i32,
    ping: i32,
    min_ping: i32,
    max_ping: i32,
    game_type: i32,
    game: String,
    net: usize,
    punkbuster: bool,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    lists: [Vec<Server>; 8],
    source: usize,
    favorites: Vec<String>,
    table: Vec<usize>,
    pings: [(String, i32); 32],
    current: i32,
    queried: i32,
    refreshing: bool,
    next_ping: i32,
    refresh_time: i32,
    sort: i32,
}

fn index(ui: &Ui, id: i32) -> usize {
    ui.menus[MENU].item_by_id(id).expect("browser widget")
}
fn widget(ui: &mut Ui, id: i32) -> &mut MenuItem {
    let i = index(ui, id);
    &mut ui.menus[MENU].items[i]
}
fn value(ui: &Ui, id: i32) -> i32 {
    ui.menus[MENU].items[index(ui, id)].curvalue()
}
fn selected(ui: &Ui) -> Option<usize> {
    ui.servers2.table.get(value(ui, ID_LIST) as usize).copied()
}
fn limited(s: &str, capacity: usize) -> String {
    s.chars().take(capacity - 1).collect()
}

/// `ArenaServers_MaxPing`.
fn arena_servers_max_ping(imp: &mut dyn UiImport) -> i32 {
    (imp.cvar_variable_value("cl_maxPing") as i32).max(100)
}

/// `ArenaServers_Compare`.
fn arena_servers_compare(key: i32, a: &Server, b: &Server) -> Ordering {
    match key {
        0 => a.hostname.cmp(&b.hostname),
        1 => a.map.cmp(&b.map),
        2 => (b.capacity - b.clients).max(0).cmp(&(a.capacity - a.clients).max(0)),
        3 => a.game_type.cmp(&b.game_type),
        4 => a.ping.cmp(&b.ping).then_with(|| a.hostname.cmp(&b.hostname)),
        _ => Ordering::Equal,
    }
}

/// `ArenaServers_SourceForLAN`. ioq3 fix: map six master selections to the global LAN list.
fn arena_servers_source_for_lan(source: usize) -> i32 {
    match source {
        1..=6 => AS_GLOBAL,
        FAVORITES => AS_FAVORITES,
        _ => AS_LOCAL,
    }
}

/// `ArenaServers_Go`.
fn arena_servers_go(ui: &Ui, imp: &mut dyn UiImport) {
    if let Some(i) = selected(ui) {
        imp.cmd_execute_text(
            ExecWhen::Append,
            &format!("connect {}\n", ui.servers2.lists[ui.servers2.source][i].address),
        );
    }
}

/// `ArenaServers_UpdatePicture`.
fn arena_servers_update_picture(ui: &mut Ui) {
    let name = selected(ui).map(|i| format!("levelshots/{}.tga", ui.servers2.lists[ui.servers2.source][i].map));
    let pic = &mut ui.menus[MENU].items[MAP_PICTURE];
    pic.generic.name = name;
    pic.bitmap_mut().shader = 0;
}

/// `ArenaServers_UpdateMenu`.
fn arena_servers_update_menu(ui: &mut Ui) {
    let (n, current, refresh, source) = (
        ui.servers2.queried,
        ui.servers2.current,
        ui.servers2.refreshing,
        ui.servers2.source,
    );
    let progress = refresh && current <= n;
    let hint = if (1..=6).contains(&source) { WORLD_MESSAGE } else { "" };
    let status = if n > 0 {
        if progress {
            let key = ui.servers2.sort;
            ui.servers2.lists[source].sort_by(|a, b| arena_servers_compare(key, a, b));
            Some(format!("{current} of {n} Arena Servers."))
        } else {
            None
        }
    } else if refresh {
        Some("Scanning For Servers.".into())
    } else if n < 0 {
        Some("No Response From Master Server.".into())
    } else {
        Some("No Servers Found.".into())
    };
    if let Some(status) = status {
        ui.menus[MENU].items[STATUS].text_mut().string = status;
    }
    ui.menus[MENU].items[STATUSBAR].text_mut().string = if refresh && (n <= 0 || progress) {
        "Press SPACE to stop"
    } else {
        hint
    }
    .into();
    if n <= 0 || !progress {
        for id in [
            ID_GAMETYPE,
            ID_SORTKEY,
            ID_SHOW_EMPTY,
            ID_SHOW_FULL,
            ID_LIST,
            ID_REFRESH,
            ID_CONNECT,
            ID_PUNKBUSTER,
        ] {
            let disabled = n <= 0 && (refresh || id == ID_LIST || id == ID_CONNECT);
            let flags = &mut widget(ui, id).generic.flags;
            if disabled {
                *flags |= QMF_GRAYED
            } else {
                *flags &= !QMF_GRAYED
            }
        }
        if n <= 0 && !refresh {
            widget(ui, ID_MASTER).generic.flags &= !QMF_GRAYED;
        }
    }
    let empty = value(ui, ID_SHOW_EMPTY) != 0;
    let full = value(ui, ID_SHOW_FULL) != 0;
    let game = [None, Some(0), Some(3), Some(1), Some(4)][value(ui, ID_GAMETYPE) as usize];
    let mut names = Vec::new();
    ui.servers2.table.clear();
    if n > 0 {
        for (i, s) in ui.servers2.lists[source].iter().enumerate() {
            if (!empty && s.clients == 0)
                || (!full && s.clients == s.capacity)
                || game.is_some_and(|g| g != s.game_type)
            {
                continue;
            }
            let color = if s.ping < s.min_ping || (s.max_ping != 0 && s.ping > s.max_ping) {
                "^4"
            } else if s.ping < 200 {
                "^2"
            } else if s.ping < 400 {
                "^3"
            } else {
                "^1"
            };
            let row = format!(
                "{:<20.20} {:<12.12} {:2}/{:2} {:<8.8} {:>4}{}{:3} ^3{}",
                s.hostname,
                s.map,
                s.clients,
                s.capacity,
                s.game,
                ["??? ", "UDP ", "UDP6"][s.net],
                color,
                s.ping,
                if s.punkbuster { "Yes" } else { "No" }
            );
            names.push(limited(&row, 68));
            ui.servers2.table.push(i);
        }
    }
    let list = widget(ui, ID_LIST).list_mut();
    list.numitems = names.len() as i32;
    list.itemnames = names;
    list.top = 0;
    list.curvalue = 0;
    arena_servers_update_picture(ui);
}

/// `ArenaServers_Remove`. ioq3 fix: remove exactly the selected favorite from both lists.
fn arena_servers_remove(ui: &mut Ui) {
    let Some(i) = selected(ui) else { return };
    let state = &mut ui.servers2;
    let server = state.lists[FAVORITES].remove(i);
    if let Some(i) = state
        .favorites
        .iter()
        .position(|a| a.eq_ignore_ascii_case(&server.address))
    {
        state.favorites.remove(i);
    }
    state.queried = state.favorites.len() as i32;
    state.current = state.queried;
}

/// `ArenaServers_Insert`. ioq3 fix: validate the reported network type before indexing the transport names.
fn arena_servers_insert(ui: &mut Ui, imp: &mut dyn UiImport, address: &str, data: &str, ping: i32) {
    let source = ui.servers2.source;
    if ping >= arena_servers_max_ping(imp) && source != FAVORITES {
        return;
    }
    let get = |key| info::value_for_key(data, key);
    let num = |key| atoi(get(key));
    let gt = num("gametype").clamp(0, 12);
    let default_game = [
        "DM ",
        "1v1",
        "SP ",
        "Team DM",
        "CTF",
        "One Flag CTF",
        "OverLoad",
        "Harvester",
        "Rocket Arena 3",
        "Q3F",
        "Urban Terror",
        "OSP",
        "???",
    ][gt as usize];
    let net = num("nettype");
    let server = Server {
        address: limited(address, 64),
        hostname: clean_str(&limited(get("hostname"), 22)).to_ascii_uppercase(),
        map: clean_str(&limited(get("mapname"), 16)).to_ascii_uppercase(),
        clients: num("clients"),
        capacity: num("sv_maxclients"),
        ping,
        min_ping: num("minPing"),
        max_ping: num("maxPing"),
        punkbuster: num("punkbuster") != 0,
        net: if (0..3).contains(&net) { net as usize } else { 0 },
        game_type: gt,
        game: limited(
            if get("game").is_empty() {
                default_game
            } else {
                get("game")
            },
            12,
        ),
    };
    let list = &mut ui.servers2.lists[source];
    if list.len() == if source == FAVORITES { MAX_FAVORITESERVERS } else { 128 } {
        list.pop();
    }
    list.push(server);
}

/// `ArenaServers_LoadFavorites`. ioq3 fix: accept hostnames in the address book.
fn arena_servers_load_favorites(ui: &mut Ui, imp: &mut dyn UiImport) {
    let state = &mut ui.servers2;
    let old = std::mem::take(&mut state.lists[FAVORITES]);
    state.favorites.clear();
    let mut found = false;
    for i in 1..=MAX_FAVORITESERVERS {
        let addr = limited(&imp.cvar_variable_string(&format!("server{i}")), 64);
        if addr.is_empty() {
            continue;
        }
        let entry = if let Some(s) = old.iter().find(|s| s.address.eq_ignore_ascii_case(&addr)) {
            found = true;
            s.clone()
        } else {
            Server {
                address: addr.clone(),
                ping: arena_servers_max_ping(imp),
                ..Default::default()
            }
        };
        state.favorites.push(addr);
        state.lists[FAVORITES].push(entry);
    }
    if !found {
        state.lists[FAVORITES].clear();
    }
}

/// `ArenaServers_StopRefresh`. ioq3 fix: handle nonresponsive favorites when their pings expire.
fn arena_servers_stop_refresh(ui: &mut Ui) {
    let s = &mut ui.servers2;
    if !s.refreshing {
        return;
    }
    s.refreshing = false;
    let list = &mut s.lists[s.source];
    if s.queried >= 0 {
        s.current = list.len() as i32;
        s.queried = s.current;
    }
    list.sort_by(|a, b| arena_servers_compare(s.sort, a, b));
    arena_servers_update_menu(ui);
}

/// `ArenaServers_DoRefresh`. ioq3 fix: retry local discovery after five seconds and label stale favorite pings.
fn arena_servers_do_refresh(ui: &mut Ui, imp: &mut dyn UiImport) {
    let now = ui.uis.realtime;
    let source = ui.servers2.source;
    let lan = arena_servers_source_for_lan(source);
    if now < ui.servers2.refresh_time {
        if source != FAVORITES
            && ((source == 0 && imp.lan_get_server_count(AS_LOCAL) == 0) || imp.lan_get_server_count(lan) < 0)
        {
            return;
        }
    } else if source == 0 && imp.lan_get_server_count(AS_LOCAL) == 0 {
        imp.cmd_execute_text(ExecWhen::Append, "localservers\n");
        ui.servers2.refresh_time = now + 5000;
        return;
    }
    if now < ui.servers2.next_ping {
        return;
    }
    ui.servers2.next_ping = now + 10;
    let max = arena_servers_max_ping(imp);
    for i in 0..32 {
        let (addr, mut time) = imp.lan_get_ping(i);
        if addr.is_empty() {
            continue;
        }
        if let Some(j) = ui
            .servers2
            .pings
            .iter()
            .position(|(a, _)| a.eq_ignore_ascii_case(&addr))
        {
            if time == 0 {
                time = now - ui.servers2.pings[j].1;
                if time < max {
                    continue;
                }
            }
            let data = if time > max {
                time = max;
                let mut data = String::new();
                if source == FAVORITES {
                    let _ = info::set_value_for_key(&mut data, "hostname", &addr);
                    let _ = info::set_value_for_key(&mut data, "game", "???");
                }
                data
            } else {
                imp.lan_get_ping_info(i)
            };
            arena_servers_insert(ui, imp, &addr, &data, time);
            ui.servers2.pings[j].0.clear();
        }
        imp.lan_clear_ping(i);
    }
    let s = &mut ui.servers2;
    s.queried = if source == FAVORITES {
        s.favorites.len() as i32
    } else {
        imp.lan_get_server_count(lan)
    };
    for _ in 0..32 {
        if s.current >= s.queried || imp.lan_get_ping_queue_count() >= 32 {
            break;
        }
        let Some(slot) = s.pings.iter_mut().find(|(a, _)| a.is_empty()) else {
            break;
        };
        let address = if source == FAVORITES {
            s.favorites[s.current as usize].clone()
        } else {
            limited(&imp.lan_get_server_address_string(lan, s.current), 64)
        };
        imp.cmd_execute_text(ExecWhen::Now, &format!("ping {address}\n"));
        *slot = (address, now);
        s.current += 1;
    }
    if imp.lan_get_ping_queue_count() == 0 {
        arena_servers_stop_refresh(ui)
    } else {
        arena_servers_update_menu(ui)
    }
}

/// `ArenaServers_StartRefresh`. ioq3 fix: select the configured global master by index.
fn arena_servers_start_refresh(ui: &mut Ui, imp: &mut dyn UiImport) {
    let s = &mut ui.servers2;
    let source = s.source;
    s.lists[source].clear();
    for (i, p) in s.pings.iter_mut().enumerate() {
        p.0.clear();
        imp.lan_clear_ping(i as i32);
    }
    s.refreshing = true;
    s.current = 0;
    s.next_ping = 0;
    s.queried = 0;
    s.refresh_time = ui.uis.realtime + 5000;
    arena_servers_update_menu(ui);
    if source == 0 {
        imp.cmd_execute_text(ExecWhen::Append, "localservers\n");
    } else if source != FAVORITES {
        let mut args = ["", " ffa", " team", " tourney", " ctf"][value(ui, ID_GAMETYPE) as usize].to_owned();
        if value(ui, ID_SHOW_EMPTY) != 0 {
            args.push_str(" empty")
        }
        if value(ui, ID_SHOW_FULL) != 0 {
            args.push_str(" full")
        }
        let mut protocol = limited(&imp.cvar_variable_string("debug_protocol"), 32);
        if protocol.is_empty() {
            protocol = (imp.cvar_variable_value("protocol") as i32).to_string();
        }
        imp.cmd_execute_text(
            ExecWhen::Append,
            &format!("globalservers {} {protocol}{args}\n", source - 1),
        );
    }
}

/// `ArenaServers_SaveChanges`.
fn arena_servers_save_changes(ui: &Ui, imp: &mut dyn UiImport) {
    for i in 0..MAX_FAVORITESERVERS {
        imp.cvar_set(
            &format!("server{}", i + 1),
            ui.servers2.favorites.get(i).map_or("", String::as_str),
        );
    }
}

/// `ArenaServers_Sort`.
fn arena_servers_sort(ui: &mut Ui, key: i32) {
    if ui.servers2.sort != key {
        ui.servers2.sort = key;
        ui.servers2.lists[ui.servers2.source].sort_by(|a, b| arena_servers_compare(key, a, b));
    }
}

/// `ArenaServers_SetType`. ioq3 fix: skip unconfigured masters and retain results separately for each.
fn arena_servers_set_type(ui: &mut Ui, imp: &mut dyn UiImport, mut source: usize) -> i32 {
    arena_servers_stop_refresh(ui);
    let last = ui.servers2.source;
    let forward = source == last || source == (last + 1) % 8;
    while (2..=6).contains(&source) && imp.cvar_variable_string(&format!("sv_master{}", source - 1)).is_empty() {
        if forward { source += 1 } else { source -= 1 }
    }
    ui.servers2.source = source;
    if source == FAVORITES {
        widget(ui, ID_REMOVE).generic.flags &= !(QMF_HIDDEN | QMF_INACTIVE)
    } else {
        widget(ui, ID_REMOVE).generic.flags |= QMF_HIDDEN | QMF_INACTIVE
    }
    let n = ui.servers2.lists[source].len() as i32;
    if n == 0 {
        arena_servers_start_refresh(ui, imp)
    } else {
        ui.servers2.current = n;
        ui.servers2.queried = n;
        arena_servers_update_menu(ui);
        ui.menus[MENU].items[STATUS].text_mut().string = "hit refresh to update".into();
    }
    source as i32
}

/// `Punkbuster_ConfirmEnable`.
fn punkbuster_confirm_enable(ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if result {
        imp.set_pb_cl_status(1)
    }
    widget(ui, ID_PUNKBUSTER).set_curvalue((imp.cvar_variable_value("cl_punkbuster") as i32).clamp(0, 1));
    Ok(())
}

/// `Punkbuster_ConfirmDisable`.
fn punkbuster_confirm_disable(ui: &mut Ui, imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if result {
        imp.set_pb_cl_status(0);
        confirm::ui_message(
            ui,
            imp,
            &[
                "PunkBuster will be",
                "disabled the next time",
                "Quake III Arena",
                "is started.",
            ],
        )?;
    }
    widget(ui, ID_PUNKBUSTER).set_curvalue((imp.cvar_variable_value("cl_punkbuster") as i32).clamp(0, 1));
    Ok(())
}

/// `ArenaServers_Event`.
fn arena_servers_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED && r.id != ID_LIST {
        return Ok(());
    }
    let v = ui.menus[r].curvalue();
    match r.id {
        ID_MASTER => {
            let v = arena_servers_set_type(ui, imp, v as usize);
            widget(ui, ID_MASTER).set_curvalue(v);
            imp.cvar_set_value("ui_browserMaster", v as f32);
        }
        ID_GAMETYPE | ID_SORTKEY | ID_SHOW_FULL | ID_SHOW_EMPTY => {
            let name = match r.id {
                ID_GAMETYPE => "ui_browserGameType",
                ID_SORTKEY => "ui_browserSortKey",
                ID_SHOW_FULL => "ui_browserShowFull",
                _ => "ui_browserShowEmpty",
            };
            imp.cvar_set_value(name, v as f32);
            if r.id == ID_SORTKEY {
                arena_servers_sort(ui, v)
            }
            arena_servers_update_menu(ui);
        }
        ID_LIST if event == QM_GOTFOCUS => arena_servers_update_picture(ui),
        ID_SCROLL_UP | ID_SCROLL_DOWN => {
            let list = ItemRef {
                menu: MENU,
                index: index(ui, ID_LIST),
                id: ID_LIST,
            };
            qmenu::scroll_list_key(
                ui,
                imp,
                list,
                if r.id == ID_SCROLL_UP { K_UPARROW } else { K_DOWNARROW },
            )?;
        }
        ID_BACK => {
            arena_servers_stop_refresh(ui);
            arena_servers_save_changes(ui, imp);
            ui_pop_menu(ui, imp)?;
        }
        ID_REFRESH => arena_servers_start_refresh(ui, imp),
        ID_SPECIFY => crate::specifyserver::ui_specify_server_menu(ui, imp)?,
        ID_CREATE => crate::startserver::ui_start_server_menu(ui, imp, true)?,
        ID_CONNECT => arena_servers_go(ui, imp),
        ID_REMOVE => {
            arena_servers_remove(ui);
            arena_servers_update_menu(ui);
        }
        ID_PUNKBUSTER => {
            let (question, action): (_, confirm::ConfirmAction) = if v != 0 {
                ("Enable Punkbuster?", punkbuster_confirm_enable)
            } else {
                ("Disable Punkbuster?", punkbuster_confirm_disable)
            };
            confirm::ui_confirm_menu_style(
                ui,
                imp,
                question,
                UI_CENTER | UI_INVERSE | UI_SMALLFONT,
                None,
                Some(action),
            )?;
        }
        _ => {}
    }
    Ok(())
}

/// `ArenaServers_MenuDraw`.
fn arena_servers_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    if ui.servers2.refreshing {
        arena_servers_do_refresh(ui, imp)
    }
    qmenu::menu_draw(ui, imp, MENU)
}

/// `ArenaServers_MenuKey`.
fn arena_servers_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    if key == K_SPACE && ui.servers2.refreshing {
        arena_servers_stop_refresh(ui);
        return Ok(ui.uis.menu_move_sound);
    }
    if matches!(key, K_DEL | K_KP_DEL)
        && ui.servers2.source == FAVORITES
        && ui.menus[MENU].cursor == index(ui, ID_LIST) as i32
    {
        arena_servers_remove(ui);
        arena_servers_update_menu(ui);
        return Ok(ui.uis.menu_move_sound);
    }
    if matches!(key, K_MOUSE2 | K_ESCAPE) {
        arena_servers_stop_refresh(ui);
        arena_servers_save_changes(ui, imp);
    }
    qmenu::menu_default_key(ui, imp, MENU, key)
}
const ID_MASTER: i32 = 10;
const ID_GAMETYPE: i32 = 11;
const ID_SORTKEY: i32 = 12;
const ID_SHOW_FULL: i32 = 13;
const ID_SHOW_EMPTY: i32 = 14;
const ID_LIST: i32 = 15;
const ID_SCROLL_UP: i32 = 16;
const ID_SCROLL_DOWN: i32 = 17;
const ID_BACK: i32 = 18;
const ID_REFRESH: i32 = 19;
const ID_SPECIFY: i32 = 20;
const ID_CREATE: i32 = 21;
const ID_CONNECT: i32 = 22;
const ID_REMOVE: i32 = 23;
const ID_PUNKBUSTER: i32 = 24;
const MAP_PICTURE: usize = 6;
const STATUS: usize = 7;
const STATUSBAR: usize = 8;
/// `ArenaServers_MenuInit`.
/// ioq3 fix: keep the scroll list above its background and use the configured master selection.
fn arena_servers_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let lists = std::mem::take(&mut ui.servers2.lists);
    ui.servers2 = State {
        lists,
        ..Default::default()
    };
    arena_servers_cache(ui, imp)?;
    let mut menu = Menu {
        fullscreen: true,
        wrap_around: true,
        key: Some(arena_servers_menu_key),
        draw: Some(arena_servers_menu_draw),
        ..Default::default()
    };
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 16,
                flags: QMF_CENTER_JUSTIFY,
                ..Default::default()
            },
            ItemKind::BText(MenuText {
                string: "ARENA SERVERS".into(),
                style: UI_CENTER,
                color: COLOR_WHITE,
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 80,
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                name: Some("Servers:".into()),
                id: ID_MASTER,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList {
                itemnames: [
                    "Local",
                    "Internet",
                    "Master1",
                    "Master2",
                    "Master3",
                    "Master4",
                    "Master5",
                    "Favorites",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 96,
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                name: Some("Game Type:".into()),
                id: ID_GAMETYPE,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList {
                itemnames: [
                    "All",
                    "Free For All",
                    "Team Deathmatch",
                    "Tournament",
                    "Capture the Flag",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 112,
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                name: Some("Sort By:".into()),
                id: ID_SORTKEY,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList {
                itemnames: ["Server Name", "Map Name", "Open Player Spots", "Game Type", "Ping Time"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 128,
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                name: Some("Show Full:".into()),
                id: ID_SHOW_FULL,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::RadioButton(Default::default()),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 144,
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                name: Some("Show Empty:".into()),
                id: ID_SHOW_EMPTY,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::RadioButton(Default::default()),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 72,
                y: 80,
                flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 96,
                errorpic: Some("menu/art/unknownmap".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 376,
                flags: 0,
                ..Default::default()
            },
            ItemKind::Text(MenuText {
                string: "".into(),
                style: UI_CENTER | UI_SMALLFONT,
                color: MENU_TEXT_COLOR,
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 320,
                y: 392,
                flags: 0,
                ..Default::default()
            },
            ItemKind::Text(MenuText {
                string: "".into(),
                style: UI_CENTER | UI_SMALLFONT,
                color: TEXT_COLOR_NORMAL,
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 560,
                y: 192,
                flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE,
                name: Some("menu/art/arrows_vert_0".into()),
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 64,
                height: 128,
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 560,
                y: 192,
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS | QMF_MOUSEONLY,
                id: ID_SCROLL_UP,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 64,
                height: 64,
                focuspic: Some("menu/art/arrows_vert_top".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 560,
                y: 256,
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS | QMF_MOUSEONLY,
                id: ID_SCROLL_DOWN,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 64,
                height: 64,
                focuspic: Some("menu/art/arrows_vert_bot".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 72,
                y: 192,
                flags: QMF_HIGHLIGHT_IF_FOCUS,
                id: ID_LIST,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::ScrollList(MenuList {
                width: 68,
                height: 11,
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 450,
                y: 86,
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                name: Some("menu/art/delete_0".into()),
                id: ID_REMOVE,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 96,
                height: 48,
                focuspic: Some("menu/art/delete_1".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 0,
                y: 416,
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                name: Some("menu/art/back_0".into()),
                id: ID_BACK,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 64,
                focuspic: Some("menu/art/back_1".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 128,
                y: 416,
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                name: Some("menu/art/specify_0".into()),
                id: ID_SPECIFY,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 64,
                focuspic: Some("menu/art/specify_1".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 256,
                y: 416,
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                name: Some("menu/art/refresh_0".into()),
                id: ID_REFRESH,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 64,
                focuspic: Some("menu/art/refresh_1".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 384,
                y: 416,
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                name: Some("menu/art/create_0".into()),
                id: ID_CREATE,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 64,
                focuspic: Some("menu/art/create_1".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 640,
                y: 416,
                flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
                name: Some("menu/art/fight_0".into()),
                id: ID_CONNECT,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 64,
                focuspic: Some("menu/art/fight_1".into()),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 512,
                y: 144,
                flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
                name: Some("Punkbuster:".into()),
                id: ID_PUNKBUSTER,
                callback: Some(arena_servers_event),
                ..Default::default()
            },
            ItemKind::SpinControl(MenuList {
                itemnames: PUNKBUSTER_ITEMS.into_iter().map(str::to_owned).collect(),
                ..Default::default()
            }),
        ),
    )?;
    menu.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                x: 526,
                y: 176,
                flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE,
                name: Some("menu/art/pblogo".into()),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 32,
                height: 16,
                errorpic: Some("menu/art/unknownmap".into()),
                ..Default::default()
            }),
        ),
    )?;
    ui.menus[MENU] = menu;
    arena_servers_load_favorites(ui, imp);
    let v = ui.cvars.ui_browser_master.integer.clamp(0, 7);
    widget(ui, ID_MASTER).set_curvalue(v);
    let v = ui.cvars.ui_browser_game_type.integer.clamp(0, 4);
    widget(ui, ID_GAMETYPE).set_curvalue(v);
    let v = ui.cvars.ui_browser_sort_key.integer.clamp(0, 4);
    widget(ui, ID_SORTKEY).set_curvalue(v);
    let v = ui.cvars.ui_browser_show_full.integer.clamp(0, 1);
    widget(ui, ID_SHOW_FULL).set_curvalue(v);
    let v = ui.cvars.ui_browser_show_empty.integer.clamp(0, 1);
    widget(ui, ID_SHOW_EMPTY).set_curvalue(v);
    widget(ui, ID_PUNKBUSTER).set_curvalue((imp.cvar_variable_value("cl_punkbuster") as i32).clamp(0, 1));
    ui.servers2.sort = value(ui, ID_SORTKEY);
    ui.servers2.source = value(ui, ID_MASTER) as usize;
    let v = arena_servers_set_type(ui, imp, ui.servers2.source);
    widget(ui, ID_MASTER).set_curvalue(v);
    imp.cvar_register(None, "debug_protocol", "", 0)
}
/// `ArenaServers_Cache`.
pub fn arena_servers_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for art in [
        "menu/art/back_0",
        "menu/art/back_1",
        "menu/art/create_0",
        "menu/art/create_1",
        "menu/art/specify_0",
        "menu/art/specify_1",
        "menu/art/refresh_0",
        "menu/art/refresh_1",
        "menu/art/fight_0",
        "menu/art/fight_1",
        "menu/art/arrows_vert_0",
        "menu/art/arrows_vert_top",
        "menu/art/arrows_vert_bot",
        "menu/art/unknownmap",
        "menu/art/pblogo",
    ] {
        imp.r_register_shader_no_mip(art)?;
    }
    Ok(())
}
/// `UI_ArenaServersMenu`.
pub fn ui_arena_servers_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    arena_servers_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MENU)
}
