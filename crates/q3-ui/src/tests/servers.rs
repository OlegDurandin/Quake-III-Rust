use super::*;

fn activate(ui: &mut Ui, imp: &mut MockImp, id: i32) {
    let menu = ui.uis.activemenu.unwrap();
    let index = ui.menus[menu].item_by_id(id).unwrap();
    qmenu::menu_activate_item(ui, imp, menu, index).unwrap();
}

#[test]
fn arena_browser_refresh_and_specify_address() {
    let (mut ui, mut imp) = init_ui();
    imp.cvar_set("protocol", "68");
    crate::servers2::ui_arena_servers_menu(&mut ui, &mut imp).unwrap();
    assert_eq!(imp.cmds.last().unwrap(), "globalservers 0 68 empty full\n");
    press(&mut ui, &mut imp, K_SPACE);
    activate(&mut ui, &mut imp, 20);
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpecifyServer));
    let m = &mut ui.menus[MenuId::SpecifyServer];
    m.items[ui.specifyserver.domain].field_mut().set_text("localhost");
    m.items[ui.specifyserver.port].field_mut().set_text("27961");
    activate(&mut ui, &mut imp, 103);
    assert_eq!(imp.cmds.last().unwrap(), "connect localhost:27961\n");
}

#[test]
fn arena_browser_opens_create_server() {
    let (mut ui, mut imp) = init_ui();
    crate::servers2::ui_arena_servers_menu(&mut ui, &mut imp).unwrap();
    activate(&mut ui, &mut imp, 21);
    assert_eq!(ui.uis.activemenu, Some(MenuId::StartServer));
}

#[test]
fn create_server_commits_map_and_settings() {
    let (mut ui, mut imp) = init_ui();
    ui.gameinfo.arena_infos.push("\\map\\q3dm17\\type\\ffa\\num\\0".into());
    crate::startserver::ui_start_server_menu(&mut ui, &mut imp, true).unwrap();
    activate(&mut ui, &mut imp, 18);
    assert_eq!(ui.uis.activemenu, Some(MenuId::ServerOptions));
    activate(&mut ui, &mut imp, 23);
    assert!(imp.cmds.iter().any(|cmd| cmd == "wait ; wait ; map q3dm17\n"));
    assert_eq!(imp.cvars["g_gameType"], "0");
    assert_eq!(imp.cvars["fraglimit"], "20");
}

#[test]
fn server_info_preserves_hostname_favorite_and_deduplicates() {
    let (mut ui, mut imp) = init_ui();
    imp.cvar_set("server1", "existing.example");
    imp.cvar_set("cl_currentServerAddress", "localhost:27961");
    crate::serverinfo::ui_server_info_menu(&mut ui, &mut imp).unwrap();
    activate(&mut ui, &mut imp, 100);
    assert_eq!(imp.cvars["server1"], "existing.example");
    assert_eq!(imp.cvars["server2"], "localhost:27961");
    crate::serverinfo::favorites_add(&mut imp);
    assert_eq!(imp.cvars["server3"], "");
}

#[test]
fn favorites_are_pinged_sorted_filtered_and_saved() {
    let (mut ui, mut imp) = init_ui();
    ui.cvars.ui_browser_master.integer = 7;
    imp.cvar_set("server1", "slower.example");
    imp.cvar_set("server2", "faster.example");
    crate::servers2::ui_arena_servers_menu(&mut ui, &mut imp).unwrap();
    ui.refresh(&mut imp, 100).unwrap();
    assert_eq!(imp.ping_slots.len(), 2);
    for (slot, (name, time, clients)) in imp.ping_slots.iter_mut().zip([("Alpha", 90, 0), ("Beta", 30, 3)]) {
        slot.1 = time;
        slot.2 = format!(
            "\\hostname\\{name}\\mapname\\q3dm17\\gametype\\0\\clients\\{clients}\\sv_maxclients\\8\\nettype\\99"
        );
    }
    ui.refresh(&mut imp, 200).unwrap();
    let m = &ui.menus[MenuId::ArenaServers];
    let list = m.item_by_id(15).unwrap();
    assert!(m.items[list].list().name(0).starts_with("BETA"));
    activate(&mut ui, &mut imp, 22);
    assert_eq!(imp.cmds.last().unwrap(), "connect faster.example\n");
    let empty = ui.menus[MenuId::ArenaServers].item_by_id(14).unwrap();
    ui.menus[MenuId::ArenaServers].items[empty].set_curvalue(0);
    activate(&mut ui, &mut imp, 14);
    assert_eq!(ui.menus[MenuId::ArenaServers].items[list].list().numitems, 1);
    activate(&mut ui, &mut imp, 23);
    press(&mut ui, &mut imp, K_ESCAPE);
    assert_eq!(imp.cvars["server1"], "slower.example");
    assert_eq!(imp.cvars["server2"], "");
}

#[test]
fn bot_select_returns_the_selected_bot() {
    let (mut ui, mut imp) = init_ui();
    ui.gameinfo.bot_infos.push("\\name\\Crash\\model\\crash".into());
    crate::startserver::ui_bot_select_menu(&mut ui, &mut imp, "Crash").unwrap();
    let m = &ui.menus[MenuId::BotSelect];
    let accept = m
        .items
        .iter()
        .position(|i| i.generic.name.as_deref() == Some("menu/art/accept_0"))
        .unwrap();
    qmenu::menu_activate_item(&mut ui, &mut imp, MenuId::BotSelect, accept).unwrap();
    assert!(ui.startserver.serveroptions.new_bot);
    assert_eq!(ui.startserver.serveroptions.new_bot_name, "Crash");
}
