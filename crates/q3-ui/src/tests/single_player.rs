//! Tests of the single player menus (level select, skill, postgame).

use super::*;

/// Two tiers of four levels (0..7), the training map (8) and the final
/// map (9), as `UI_LoadArenas` numbers them, plus two bots.
fn sp_ui() -> (Ui, MockImp) {
    let (mut ui, imp) = init_ui();
    let mut arenas: Vec<String> = (0..8)
        .map(|n| format!("\\map\\q3dm{}\\longname\\Level {n}\\type\\single\\bots\\sarge  doom \\num\\{n}", n + 1))
        .collect();
    arenas.push("\\map\\q3dm0\\longname\\Introduction\\type\\single\\special\\training\\bots\\sarge\\num\\8".into());
    arenas.push("\\map\\q3tourney6\\longname\\The Very End\\type\\single\\special\\final\\bots\\xaero\\num\\9".into());
    ui.gameinfo.arena_infos = arenas;
    ui.gameinfo.num_single_player_arenas = 8;
    ui.gameinfo.num_special_single_player_arenas = 2;
    ui.gameinfo.bot_infos = vec!["\\name\\Sarge\\model\\sarge".into(), "\\name\\^1Doom\\model\\doom/red".into()];
    (ui, imp)
}

fn activate(ui: &mut Ui, imp: &mut MockImp, menu: MenuId, id: i32) {
    let i = ui.menus[menu].item_by_id(id).unwrap();
    qmenu::menu_activate_item(ui, imp, menu, i).unwrap();
}

#[test]
fn level_select_starts_with_training() {
    let (mut ui, mut imp) = sp_ui();
    imp.args = vec!["levelselect".into()];
    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpLevel));
    assert_eq!(imp.catcher, KEYCATCH_UI);

    let s = &ui.splevel;
    assert_eq!((s.min_tier, s.max_tier, s.final_tier), (-1, 2, 2));
    assert_eq!((s.current_set, s.selected_arena_set, s.selected_arena), (-1, -1, 0));
    assert_eq!(s.num_maps, 1);
    assert_eq!(s.level_names[0], "Q3DM0");
    assert_eq!(imp.cvars["ui_spSelection"], "-4");
    // the training bot; Q_CleanStr on the names
    assert_eq!(s.num_bots, 1);
    assert_eq!(s.bot_names[0], "Sarge");
    // the left arrow is hidden at the training tier; the cursor is on FIGHT
    let m = &ui.menus[MenuId::SpLevel];
    assert_ne!(m.items[m.item_by_id(10).unwrap()].generic.flags & QMF_HIDDEN, 0);
    assert_eq!(m.items[m.cursor as usize].generic.id, 26);

    // FIGHT: the skill menu, cursor on its FIGHT; FIGHT again starts it
    // (before a frame: the first frame moves the focus to the mouse)
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpSkill));
    let m = &ui.menus[MenuId::SpSkill];
    assert_eq!(m.items[m.cursor as usize].generic.id, 16);
    // g_spSkill 2 ("Bring It On") is white
    assert_eq!(m.items[3].text().color, COLOR_WHITE);
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(imp.cmds.last().unwrap(), "spmap q3dm0\n");
    ui.refresh(&mut imp, 200).unwrap();
    assert_eq!(imp.cvars["ui_spSelection"], "-4");
    assert_eq!(imp.cvars["sv_maxclients"], "8");
}

#[test]
fn level_select_tiers_and_skill() {
    let (mut ui, mut imp) = sp_ui();
    // training won at skill 3, level 0 and 1 won
    imp.cvars.insert("g_spScores3".into(), "\\l8\\1\\l0\\1\\l1\\3".into());
    crate::splevel::ui_sp_level_menu_f(&mut ui, &mut imp).unwrap();
    let s = &ui.splevel;
    // current game: level 1 (best score 3)
    assert_eq!((s.current_set, s.current_game), (0, 1));
    assert_eq!((s.selected_arena_set, s.selected_arena), (0, 1));
    assert_eq!(s.num_maps, 4);
    assert_eq!(s.level_scores[..2], [1, 3]);
    assert_eq!(s.level_scores_skill[0], 3);
    assert_eq!(q3_shared::info::value_for_key(s.selected_arena_info.as_deref().unwrap(), "map"), "q3dm2");
    // "sarge  doom ": two bots, the doom/red model's icon
    assert_eq!(s.num_bots, 2);
    assert_eq!(s.bot_names[1], "Doom");
    assert!(imp.shaders.iter().any(|n| n == "models/players/doom/icon_red.tga"));
    assert!(imp.shaders.iter().any(|n| n == "levelshots/q3dm4.tga"));
    ui.refresh(&mut imp, 10).unwrap();

    // pick level 3
    activate(&mut ui, &mut imp, MenuId::SpLevel, 13);
    assert_eq!(ui.splevel.selected_arena, 2);
    assert_eq!(imp.cvars["ui_spSelection"], "2");

    // the next tier is locked: grayed maps, no selection, FIGHT does nothing
    activate(&mut ui, &mut imp, MenuId::SpLevel, 15);
    let s = &ui.splevel;
    assert_eq!((s.selected_arena_set, s.selected_arena, s.num_bots), (1, -1, 0));
    let m = &ui.menus[MenuId::SpLevel];
    assert_ne!(m.items[m.item_by_id(11).unwrap()].generic.flags & QMF_GRAYED, 0);
    ui.refresh(&mut imp, 20).unwrap();
    activate(&mut ui, &mut imp, MenuId::SpLevel, 26);
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpLevel));

    // the final tier, then the right arrow is hidden
    activate(&mut ui, &mut imp, MenuId::SpLevel, 15);
    let s = &ui.splevel;
    assert_eq!((s.selected_arena_set, s.num_maps), (2, 1));
    let m = &ui.menus[MenuId::SpLevel];
    assert_ne!(m.items[m.item_by_id(15).unwrap()].generic.flags & QMF_HIDDEN, 0);

    // back to tier 1, choose level 2 and the nightmare skill
    activate(&mut ui, &mut imp, MenuId::SpLevel, 10);
    activate(&mut ui, &mut imp, MenuId::SpLevel, 10);
    activate(&mut ui, &mut imp, MenuId::SpLevel, 12);
    activate(&mut ui, &mut imp, MenuId::SpLevel, 26);
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpSkill));
    activate(&mut ui, &mut imp, MenuId::SpSkill, 14);
    assert_eq!(imp.cvars["g_spSkill"], "5");
    let m = &ui.menus[MenuId::SpSkill];
    assert_eq!(m.items[6].text().color, COLOR_WHITE);
    assert_eq!(m.items[3].text().color, COLOR_RED);
    activate(&mut ui, &mut imp, MenuId::SpSkill, 16);
    assert_eq!(imp.cmds.last().unwrap(), "spmap q3dm2\n");
    assert_eq!(imp.cvars["ui_spSelection"], "1");

    // escape goes back to the level menu
    press(&mut ui, &mut imp, K_ESCAPE);
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpLevel));
}

#[test]
fn level_select_reset_and_reinit() {
    let (mut ui, mut imp) = sp_ui();
    imp.cvars.insert("g_spScores2".into(), "\\l8\\1".into());
    imp.cvars.insert("g_spAwards".into(), "\\a1\\3\\a4\\250".into());
    crate::splevel::ui_sp_level_menu_f(&mut ui, &mut imp).unwrap();
    // two award bitmaps; frags rounded down to 200
    assert_eq!(ui.splevel.award_levels, [0, 3, 0, 0, 200, 0]);
    assert!(ui.menus[MenuId::SpLevel].item_by_id(18).is_some());
    assert!(ui.menus[MenuId::SpLevel].item_by_id(21).is_some());
    ui.refresh(&mut imp, 10).unwrap();

    // RESET -> confirm -> yes: everything cleared, back at training
    activate(&mut ui, &mut imp, MenuId::SpLevel, 24);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Confirm));
    press(&mut ui, &mut imp, 'y' as i32);
    assert_eq!(imp.cvars["g_spScores2"], "");
    assert_eq!(imp.cvars["g_spAwards"], "");
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpLevel));
    assert_eq!(ui.splevel.selected_arena_set, -1);
    assert_eq!(ui.uis.stack, [MenuId::SpLevel]);

    // iamacheater re-initialises the menu on the next frame
    imp.args = vec!["iamacheater".into()];
    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert!(ui.splevel.reinit);
    ui.refresh(&mut imp, 20).unwrap();
    assert!(!ui.splevel.reinit);
    assert_eq!(ui.splevel.current_set, 2);
}

/// The configstrings of a single player game on `map` with the player
/// (client 0) and Sarge (client 1).
fn postgame_setup(imp: &mut MockImp, map: &str, args: &str) {
    imp.configstrings.insert(q3_shared::CS_SYSTEMINFO as i32, "\\sv_serverid\\77".into());
    imp.configstrings.insert(q3_shared::CS_SERVERINFO as i32, format!("\\mapname\\{map}"));
    imp.configstrings.insert(q3_bg::CS_PLAYERS as i32, "\\n\\^2Player".into());
    imp.configstrings.insert(q3_bg::CS_PLAYERS as i32 + 1, "\\n\\Sarge".into());
    imp.args = args.split(' ').map(String::from).collect();
}

#[test]
fn postgame_win_records_scores_and_awards() {
    let (mut ui, mut imp) = sp_ui();
    imp.cvars.insert("g_spAwards".into(), "\\a4\\95".into());
    // won q3dm1 (level 0): 60% accuracy, 2 impressives, 8 frags
    postgame_setup(&mut imp, "q3dm1", "postgame 2 0 60 2 0 0 8 0 0 0 20 1 1 10");
    assert!(ui.console_command(&mut imp, 1000).unwrap());

    assert_eq!(ui.uis.activemenu, Some(MenuId::SpPostgame));
    assert_eq!(ui.uis.stack, [MenuId::SpPostgame]);
    assert_eq!(imp.cvars["g_spScores2"], "\\l0\\1");
    let awards = imp.cvars["g_spAwards"].clone();
    assert_eq!(q3_shared::info::value_for_key(&awards, "a0"), "1");
    assert_eq!(q3_shared::info::value_for_key(&awards, "a1"), "2");
    assert_eq!(q3_shared::info::value_for_key(&awards, "a4"), "103");
    let s = &ui.sppostgame;
    // accuracy, impressive, and frags crossing 100
    assert_eq!(s.num_awards, 3);
    assert_eq!(s.awards_earned[..3], [AWARD_ACCURACY, AWARD_IMPRESSIVE, AWARD_FRAGS]);
    assert_eq!(s.awards_levels[..3], [60, 2, 100]);
    assert_eq!(s.won, -1);
    assert_eq!(s.place_names[..2], ["Player".to_string(), "Sarge".to_string()]);
    assert_eq!(s.last_tier, 3);
    assert_eq!(imp.cmds, ["music music/win\n"]);
    // the buttons are inactive until phase 3, so (as in C) the cursor
    // can't be set to NEXT and stays on MENU
    let m = &ui.menus[MenuId::SpPostgame];
    assert_eq!(m.items[m.cursor as usize].generic.id, 12);
    assert_ne!(m.items[0].generic.flags & QMF_INACTIVE, 0);

    // phase 1 (podium); keys are ignored for 1.5 s, then skip to phase 2
    ui.uis.realtime = 1000;
    ui.refresh(&mut imp, 1000).unwrap();
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(ui.sppostgame.phase, 1);
    ui.refresh(&mut imp, 2600).unwrap();
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(ui.sppostgame.phase, 2);
    assert_eq!(imp.cmds.last().unwrap(), "abort_podium\n");

    // the awards are presented one after another, each sound once
    ui.refresh(&mut imp, 2700).unwrap();
    ui.refresh(&mut imp, 2800).unwrap();
    assert_eq!(ui.sppostgame.played_sound, [true, false, false, false, false, false]);
    ui.refresh(&mut imp, 4700).unwrap();
    assert!(ui.sppostgame.played_sound[1]);
    ui.refresh(&mut imp, 2600 + 6000).unwrap();
    assert_eq!(ui.sppostgame.phase, 3);
    assert_eq!(ui.menus[MenuId::SpPostgame].items[0].generic.flags & QMF_INACTIVE, 0);

    // escape does nothing; NEXT starts level 1
    press(&mut ui, &mut imp, K_ESCAPE);
    assert_eq!(ui.uis.activemenu, Some(MenuId::SpPostgame));
    press(&mut ui, &mut imp, K_RIGHTARROW);
    press(&mut ui, &mut imp, K_TAB);
    press(&mut ui, &mut imp, K_TAB);
    let m = &ui.menus[MenuId::SpPostgame];
    assert_eq!(m.items[m.cursor as usize].generic.id, 11);
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(imp.cmds.last().unwrap(), "spmap q3dm2\n");
    assert_eq!(imp.cvars["ui_spSelection"], "1");
}

#[test]
fn postgame_loss_and_tier_video() {
    let (mut ui, mut imp) = sp_ui();
    // lost q3dm3 (rank 2, tied)
    postgame_setup(&mut imp, "q3dm3", &format!("postgame 2 0 10 0 0 0 0 0 1 0 20 0 {} 20", 1 | 0x4000));
    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert_eq!(imp.cvars["g_spScores2"], "\\l2\\2");
    assert_eq!(ui.sppostgame.num_awards, 0);
    assert_eq!(ui.sppostgame.won, -1);
    assert_eq!(imp.cmds, ["music music/loss\n"]);
    ui.refresh(&mut imp, 5000).unwrap();
    ui.refresh(&mut imp, 10000).unwrap();
    ui.refresh(&mut imp, 15000).unwrap();
    assert_eq!(ui.sppostgame.phase, 3);
    // REPLAY
    let again = ui.menus[MenuId::SpPostgame].item_by_id(10).unwrap();
    ui.menus[MenuId::SpPostgame].cursor = again as i32;
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(imp.cmds.last().unwrap(), "map_restart 0\n");
    assert_eq!(ui.uis.activemenu, None);

    // winning the last level of tier 1 shows the tier 2 video once
    let (mut ui, mut imp) = sp_ui();
    imp.cvars.insert("g_spScores2".into(), "\\l0\\1\\l1\\1\\l2\\1".into());
    postgame_setup(&mut imp, "q3dm4", "postgame 2 0 0 0 0 0 0 0 0 0 20 1 1 10");
    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert_eq!(ui.sppostgame.won, 1);
    ui.refresh(&mut imp, 5000).unwrap();
    ui.refresh(&mut imp, 10000).unwrap();
    ui.refresh(&mut imp, 15000).unwrap();
    assert_eq!(imp.cmds.last().unwrap(), "disconnect; cinematic tier2.RoQ\n");
    assert_eq!(imp.cvars["nextmap"], "levelselect");
    assert_eq!(imp.cvars["ui_spSelection"], "4");
    assert_eq!(imp.cvars["g_spVideos"], "\\tier2\\1");

    // a new server id drops the menu
    imp.configstrings.insert(q3_shared::CS_SYSTEMINFO as i32, "\\sv_serverid\\78".into());
    ui.refresh(&mut imp, 16000).unwrap();
    assert_eq!(ui.uis.activemenu, None);
}

#[test]
fn postgame_unknown_map_does_nothing() {
    let (mut ui, mut imp) = sp_ui();
    postgame_setup(&mut imp, "nomap", "postgame 1 0 0 0 0 0 0 0 0 0 1");
    assert!(ui.console_command(&mut imp, 0).unwrap());
    assert_eq!(ui.uis.activemenu, None);
    assert!(imp.cmds.is_empty());
}
