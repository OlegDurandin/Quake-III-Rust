//! Tests of the menus of ui_demo2.c, ui_cinematics.c, ui_mods.c,
//! ui_loadconfig.c, ui_saveconfig.c, ui_team.c, ui_teamorders.c,
//! ui_addbots.c and ui_removebots.c against [`MockImp`].

use q3_bg::CS_PLAYERS;
use q3_shared::CS_SERVERINFO;

use super::*;

/// Activates item `index` of `menu` (`QM_ACTIVATED`).
fn activate(ui: &mut Ui, imp: &mut MockImp, menu: MenuId, index: usize) {
    let r = qmenu::item_ref(ui, menu, index);
    qmenu::call_callback(ui, imp, r, QM_ACTIVATED).unwrap();
}

/// The index of the item with `generic.id == id` in `menu`.
fn by_id(ui: &Ui, menu: MenuId, id: i32) -> usize {
    ui.menus[menu].item_by_id(id).unwrap()
}

/// The index of the (only) list / spin control of `menu` of `kind`.
fn list_index(ui: &Ui, menu: MenuId) -> usize {
    ui.menus[menu].items.iter().position(|it| it.mtype() == MTYPE_SCROLLLIST).unwrap()
}

/// Draws the active menu, checking the draw code doesn't panic.
fn draw(ui: &mut Ui, imp: &mut MockImp) {
    ui.refresh(imp, 1000).unwrap();
}

/// A server with `g_gametype` and `sv_maxclients 8`; the player is client 0
/// on `team`, and `bots` are `(client, name, team)`.
fn server(imp: &mut MockImp, gametype: i32, team: &str, bots: &[(i32, &str, &str)]) {
    imp.configstrings
        .insert(CS_SERVERINFO as i32, format!("\\g_gametype\\{gametype}\\sv_maxclients\\8"));
    imp.configstrings.insert(CS_PLAYERS as i32, format!("\\n\\Player\\t\\{team}"));
    for &(client, name, team) in bots {
        imp.configstrings.insert(CS_PLAYERS as i32 + client, format!("\\n\\{name}\\t\\{team}\\skill\\3"));
    }
}

#[test]
fn demos_menu_lists_and_plays_demos() {
    let (mut ui, mut imp) = init_ui();
    imp.cvars.insert("protocol".into(), "68".into());
    let mut current: Vec<String> = (0..19).map(|i| format!("demo{i}.dm_68")).collect();
    current.push("Two.dm_68".into());
    imp.file_lists.insert(("demos".into(), ".dm_68".into()), current);
    imp.file_lists.insert(("demos".into(), ".dm_66".into()), vec!["old.dm_66".into()]);
    imp.cvars.insert("com_legacyprotocol".into(), "66".into());

    crate::demo2::ui_demos_menu(&mut ui, &mut imp).unwrap();
    assert_eq!(ui.uis.activemenu, Some(MenuId::Demos));
    assert_eq!(ui.demo2.num_demos, 21);
    let list = list_index(&ui, MenuId::Demos);
    let l = ui.menus[MenuId::Demos].items[list].list();
    assert_eq!(l.numitems, 21);
    // ioq3: the legacy protocol's demos follow; names keep case and extension
    assert_eq!(l.name(19), "Two.dm_68");
    assert_eq!(l.name(20), "old.dm_66");
    draw(&mut ui, &mut imp);

    // the arrows scroll the list by a column (14 entries)
    activate_id(&mut ui, &mut imp, MenuId::Demos, 13);
    assert_eq!(ui.menus[MenuId::Demos].items[list].list().curvalue, 14);
    activate_id(&mut ui, &mut imp, MenuId::Demos, 14);
    assert_eq!(ui.menus[MenuId::Demos].items[list].list().curvalue, 0);
    ui.menus[MenuId::Demos].items[list].list_mut().curvalue = 5;
    activate_id(&mut ui, &mut imp, MenuId::Demos, 13);
    assert_eq!(ui.menus[MenuId::Demos].items[list].list().curvalue, 19);

    activate_id(&mut ui, &mut imp, MenuId::Demos, 11);
    assert_eq!(imp.cmds.last().unwrap(), "demo Two.dm_68\n");
    assert_eq!(ui.uis.activemenu, None);
}

#[test]
fn demos_menu_without_demos() {
    let (mut ui, mut imp) = init_ui();
    imp.cvars.insert("protocol".into(), "68".into());
    crate::demo2::ui_demos_menu(&mut ui, &mut imp).unwrap();
    let list = list_index(&ui, MenuId::Demos);
    let l = ui.menus[MenuId::Demos].items[list].list();
    assert_eq!((l.numitems, l.name(0)), (1, "No Demos Found."));
    let go = &ui.menus[MenuId::Demos].items[by_id(&ui, MenuId::Demos, 11)];
    assert_eq!(go.generic.flags & (QMF_INACTIVE | QMF_HIDDEN), QMF_INACTIVE | QMF_HIDDEN);
    draw(&mut ui, &mut imp);
}

#[test]
fn cinematics_menu() {
    let (mut ui, mut imp) = init_ui();
    crate::cinematics::ui_cinematics_menu(&mut ui, &mut imp).unwrap();
    let m = &ui.menus[MenuId::Cinematics];
    assert_eq!(m.items.len(), 14);
    // nothing won yet: the tier videos and the end are grayed
    assert_eq!(m.items[3].generic.flags & QMF_GRAYED, 0);
    assert_eq!(m.items[4].generic.flags & QMF_GRAYED, 0);
    assert!((5..13).all(|i| m.items[i].generic.flags & QMF_GRAYED != 0));
    draw(&mut ui, &mut imp);

    activate(&mut ui, &mut imp, MenuId::Cinematics, 4);
    assert_eq!(imp.cvars["nextmap"], "ui_cinematics 1");
    assert_eq!(imp.cmds.last().unwrap(), "disconnect; cinematic intro.RoQ\n");

    // `ui_cinematics 1` comes back with the cursor on INTRO
    imp.args = vec!["ui_cinematics".into(), "1".into()];
    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert_eq!(ui.uis.activemenu, Some(MenuId::Cinematics));
    assert_eq!(ui.menus[MenuId::Cinematics].cursor, 4);
}

#[test]
fn mods_menu_sets_fs_game() {
    let (mut ui, mut imp) = init_ui();
    imp.file_lists.insert(
        ("$modlist".into(), "".into()),
        vec!["cpma".into(), "Challenge ProMode Arena".into(), "osp".into(), "".into()],
    );
    crate::mods::ui_mods_menu(&mut ui, &mut imp).unwrap();
    assert!(imp.prints.iter().any(|p| p == "3 mods parsed\n"));
    let list = list_index(&ui, MenuId::Mods);
    let l = ui.menus[MenuId::Mods].items[list].list();
    assert_eq!(l.itemnames, ["Quake III Arena", "Challenge ProMode Arena", ""]);
    assert_eq!(ui.mods.fs_game_list, ["", "cpma", "osp"]);
    draw(&mut ui, &mut imp);

    ui.menus[MenuId::Mods].items[list].list_mut().curvalue = 1;
    activate_id(&mut ui, &mut imp, MenuId::Mods, 11);
    assert_eq!(imp.cvars["fs_game"], "cpma");
    assert_eq!(imp.cmds.last().unwrap(), "vid_restart;");
}

#[test]
fn load_config_menu_execs_the_config() {
    let (mut ui, mut imp) = init_ui();
    imp.file_lists.insert(("".into(), "cfg".into()), vec!["q3config.cfg".into(), "my.CFG".into()]);
    crate::loadconfig::ui_load_config_menu(&mut ui, &mut imp).unwrap();
    let list = list_index(&ui, MenuId::LoadConfig);
    assert_eq!(ui.menus[MenuId::LoadConfig].items[list].list().itemnames, ["Q3CONFIG", "MY"]);
    draw(&mut ui, &mut imp);

    ui.menus[MenuId::LoadConfig].items[list].list_mut().curvalue = 1;
    activate_id(&mut ui, &mut imp, MenuId::LoadConfig, 11);
    assert_eq!(imp.cmds.last().unwrap(), "exec MY\n");
}

#[test]
fn save_config_menu_writes_the_config() {
    let (mut ui, mut imp) = init_ui();
    crate::saveconfig::ui_save_config_menu(&mut ui, &mut imp).unwrap();
    let save = by_id(&ui, MenuId::SaveConfig, 12);

    // an empty name does nothing
    activate(&mut ui, &mut imp, MenuId::SaveConfig, save);
    assert!(imp.cmds.is_empty());

    // the field is the first selectable item; typed text is upper case
    assert_eq!(ui.menus[MenuId::SaveConfig].cursor, 2);
    for c in "mine.cfg".chars() {
        press(&mut ui, &mut imp, c as i32 | K_CHAR_FLAG);
    }
    assert_eq!(ui.menus[MenuId::SaveConfig].items[2].field().text(), "MINE.CFG");
    draw(&mut ui, &mut imp);

    activate(&mut ui, &mut imp, MenuId::SaveConfig, save);
    assert_eq!(imp.cmds.last().unwrap(), "writeconfig MINE.cfg\n");
}

#[test]
fn team_menu() {
    let (mut ui, mut imp) = init_ui();
    server(&mut imp, q3_bg::GT_FFA, "0", &[]);
    crate::team::ui_team_main_menu(&mut ui, &mut imp).unwrap();
    let m = &ui.menus[MenuId::TeamMain];
    let grayed = |id| m.items[m.item_by_id(id).unwrap()].generic.flags & QMF_GRAYED != 0;
    assert!(grayed(100) && grayed(101) && !grayed(102) && !grayed(103));
    draw(&mut ui, &mut imp);

    server(&mut imp, q3_bg::GT_CTF, "1", &[]);
    crate::team::ui_team_main_menu(&mut ui, &mut imp).unwrap();
    let m = &ui.menus[MenuId::TeamMain];
    let grayed = |id| m.items[m.item_by_id(id).unwrap()].generic.flags & QMF_GRAYED != 0;
    assert!(!grayed(100) && !grayed(101) && grayed(102));

    activate_id(&mut ui, &mut imp, MenuId::TeamMain, 101);
    assert_eq!(imp.cmds.last().unwrap(), "cmd team blue\n");
    assert_eq!(ui.uis.activemenu, None);
}

#[test]
fn team_orders_menu() {
    let (mut ui, mut imp) = init_ui();
    server(&mut imp, q3_bg::GT_CTF, "1", &[(1, "^1Sarge", "1"), (2, "Doom", "2"), (3, "Major", "1")]);

    // spectators and non-team games don't get the menu
    imp.args = vec!["ui_teamOrders".into()];
    imp.configstrings.insert(CS_PLAYERS as i32, "\\n\\Player\\t\\3".into());
    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert_eq!(ui.uis.activemenu, None);
    imp.configstrings.insert(CS_PLAYERS as i32, "\\n\\Player\\t\\1".into());

    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert_eq!(ui.uis.activemenu, Some(MenuId::TeamOrders));
    // ioq3 fix: the bots on the player's team are listed
    assert_eq!(ui.teamorders.bot_names, ["Everyone", "Sarge", "Major"]);
    let list = list_index(&ui, MenuId::TeamOrders);
    draw(&mut ui, &mut imp);

    // the list has the cursor; down arrow then enter picks Sarge
    qmenu::menu_set_cursor(&mut ui, &mut imp, MenuId::TeamOrders, list as i32).unwrap();
    press(&mut ui, &mut imp, K_DOWNARROW);
    assert_eq!(ui.menus[MenuId::TeamOrders].items[list].list().curvalue, 1);
    activate(&mut ui, &mut imp, MenuId::TeamOrders, list);
    let l = ui.menus[MenuId::TeamOrders].items[list].list();
    assert_eq!(l.numitems, 7);
    assert_eq!(l.name(3), "Get Enemy Flag");

    // a click on "Get Enemy Flag" sends the order
    let top = ui.menus[MenuId::TeamOrders].items[list].generic.top;
    ui.uis.cursorx = 320;
    ui.uis.cursory = top + 3 * PROP_HEIGHT + 5;
    press(&mut ui, &mut imp, K_MOUSE1);
    assert_eq!(imp.cmds.last().unwrap(), "say_team \"Sarge get enemy flag\"\n");
    assert_eq!(ui.uis.activemenu, None);
}

#[test]
fn add_bots_menu() {
    let (mut ui, mut imp) = init_ui();
    server(&mut imp, q3_bg::GT_TEAM, "1", &[]);
    imp.cvars.insert("g_spSkill".into(), "4".into());
    ui.gameinfo.bot_infos = ["sarge", "Anarki", "xaero", "Bones", "doom", "Crash", "major", "Grunt"]
        .iter()
        .map(|n| format!("\\name\\{n}"))
        .collect();

    crate::addbots::ui_add_bots_menu(&mut ui, &mut imp).unwrap();
    assert_eq!(ui.addbots.botnames, ["Anarki", "Bones", "Crash", "doom", "Grunt", "major", "sarge"]);
    draw(&mut ui, &mut imp);

    // scroll down one, select the 7th entry (xaero), red team, skill 4
    activate_id(&mut ui, &mut imp, MenuId::AddBots, 14);
    activate_id(&mut ui, &mut imp, MenuId::AddBots, 14);
    assert_eq!(ui.addbots.base_bot_num, 1);
    let bot6 = by_id(&ui, MenuId::AddBots, 26);
    assert_eq!(ui.menus[MenuId::AddBots].items[bot6].text().string, "xaero");
    activate(&mut ui, &mut imp, MenuId::AddBots, bot6);
    assert_eq!(ui.menus[MenuId::AddBots].items[bot6].text().color, COLOR_WHITE);

    let go = by_id(&ui, MenuId::AddBots, 11);
    activate(&mut ui, &mut imp, MenuId::AddBots, go);
    activate(&mut ui, &mut imp, MenuId::AddBots, go);
    assert_eq!(imp.cmds[imp.cmds.len() - 2..], ["addbot xaero 4 Red 1000\n", "addbot xaero 4 Red 2500\n"]);
}

#[test]
fn remove_bots_menu() {
    let (mut ui, mut imp) = init_ui();
    server(&mut imp, q3_bg::GT_FFA, "0", &[(2, "^1Sarge", "0"), (5, "Doom", "0")]);

    crate::removebots::ui_remove_bots_menu(&mut ui, &mut imp).unwrap();
    assert_eq!(ui.removebots.num_bots, 2);
    assert_eq!(ui.removebots.botnames[..2], ["Sarge", "Doom"]);
    draw(&mut ui, &mut imp);

    let del = by_id(&ui, MenuId::RemoveBots, 12);
    activate(&mut ui, &mut imp, MenuId::RemoveBots, del);
    assert_eq!(imp.cmds.last().unwrap(), "clientkick 2\n");
    activate_id(&mut ui, &mut imp, MenuId::RemoveBots, 21);
    activate(&mut ui, &mut imp, MenuId::RemoveBots, del);
    assert_eq!(imp.cmds.last().unwrap(), "clientkick 5\n");
}

/// Activates the item of `menu` with `generic.id == id`.
fn activate_id(ui: &mut Ui, imp: &mut MockImp, menu: MenuId, id: i32) {
    let index = by_id(ui, menu, id);
    activate(ui, imp, menu, index);
}
