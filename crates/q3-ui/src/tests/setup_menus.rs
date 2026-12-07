use super::*;

#[test]
fn setup_opens_player_controls_and_system() {
    let (mut ui, mut imp) = init_ui();
    crate::setup::ui_setup_menu(&mut ui, &mut imp).unwrap();
    for (id, expected) in [
        (10, MenuId::PlayerSettings),
        (11, MenuId::Controls),
        (12, MenuId::GraphicsOptions),
    ] {
        let i = ui.menus[MenuId::Setup].item_by_id(id).unwrap();
        qmenu::menu_activate_item(&mut ui, &mut imp, MenuId::Setup, i).unwrap();
        assert_eq!(ui.uis.activemenu, Some(expected));
        press(&mut ui, &mut imp, K_ESCAPE);
        assert_eq!(ui.uis.activemenu, Some(MenuId::Setup));
    }
}

fn action(ui: &mut Ui, imp: &mut MockImp, id: i32) {
    let menu = ui.uis.activemenu.unwrap();
    let index = ui.menus[menu].item_by_id(id).unwrap();
    qmenu::menu_activate_item(ui, imp, menu, index).unwrap();
}

#[test]
fn system_tabs_apply_engine_cvars() {
    let (mut ui, mut imp) = init_ui();
    crate::video::ui_graphics_options_menu(&mut ui, &mut imp).unwrap();
    action(&mut ui, &mut imp, 107);
    assert_eq!(ui.uis.activemenu, Some(MenuId::DisplayOptions));
    let i = ui.display.screensize;
    ui.menus[MenuId::DisplayOptions].items[i].set_curvalue(8);
    action(&mut ui, &mut imp, 15);
    assert_eq!(imp.cvars["cg_viewsize"], "80");
    action(&mut ui, &mut imp, 12);
    assert_eq!(ui.uis.activemenu, Some(MenuId::SoundOptions));
    let i = ui.sound.sfxvolume;
    ui.menus[MenuId::SoundOptions].items[i].set_curvalue(7);
    action(&mut ui, &mut imp, 14);
    assert_eq!(imp.cvars["s_volume"], "0.7");
    action(&mut ui, &mut imp, 13);
    assert_eq!(ui.uis.activemenu, Some(MenuId::NetworkOptions));
    let i = ui.network.rate;
    ui.menus[MenuId::NetworkOptions].items[i].set_curvalue(3);
    action(&mut ui, &mut imp, 14);
    assert_eq!(imp.cvars["rate"], "5000");
}

#[test]
fn custom_resolution_survives_menu_open_and_apply() {
    let (mut ui, mut imp) = init_ui();
    imp.cvar_set("r_availableModes", "1920x1080 640x480");
    imp.cvar_set("r_mode", "-1");
    imp.cvar_set("r_customwidth", "1920");
    imp.cvar_set("r_customheight", "1080");
    crate::video::ui_graphics_options_menu(&mut ui, &mut imp).unwrap();
    let items = &ui.video.items;
    let menu = &ui.menus[MenuId::GraphicsOptions];
    assert_eq!(
        menu.items[items.mode].list().name(menu.items[items.mode].curvalue()),
        "1920x1080"
    );
    assert_eq!(
        menu.items[items.ratio].list().name(menu.items[items.ratio].curvalue()),
        "16:9"
    );
    let apply = items.apply;
    qmenu::menu_activate_item(&mut ui, &mut imp, MenuId::GraphicsOptions, apply).unwrap();
    assert_eq!(imp.cvars["r_mode"], "-1");
    assert_eq!(imp.cmds.last().unwrap(), "vid_restart\n");
    action(&mut ui, &mut imp, 105);
    assert_eq!(ui.uis.activemenu, Some(MenuId::DriverInfo));
}

#[test]
fn player_model_returns_to_settings() {
    let (mut ui, mut imp) = init_ui();
    crate::playersettings::ui_player_settings_menu(&mut ui, &mut imp).unwrap();
    action(&mut ui, &mut imp, 14);
    assert_eq!(ui.uis.activemenu, Some(MenuId::PlayerModel));
    press(&mut ui, &mut imp, K_ESCAPE);
    assert_eq!(ui.uis.activemenu, Some(MenuId::PlayerSettings));
}

#[test]
fn controls_bind_key_and_apply_on_escape() {
    let (mut ui, mut imp) = init_ui();
    crate::controls2::ui_controls_menu(&mut ui, &mut imp).unwrap();
    let item = ui.menus[MenuId::Controls].item_by_id(3).unwrap();
    ui.menus[MenuId::Controls].cursor = item as i32;
    qmenu::menu_activate_item(&mut ui, &mut imp, MenuId::Controls, item).unwrap();
    press(&mut ui, &mut imp, 'w' as i32);
    press(&mut ui, &mut imp, K_ESCAPE);
    assert_eq!(imp.bindings[&('w' as i32)], "+forward");
}

#[test]
fn preferences_updates_simple_items() {
    let (mut ui, mut imp) = init_ui();
    crate::preferences::ui_preferences_menu(&mut ui, &mut imp).unwrap();
    let menu = ui.uis.activemenu.unwrap();
    let i = ui.menus[menu].item_by_id(128).unwrap();
    ui.menus[menu].items[i].set_curvalue(1);
    action(&mut ui, &mut imp, 128);
    assert_eq!(imp.cvar_variable_value("cg_simpleItems"), 1.0);
}

#[test]
fn system_config_dispatches_to_each_page() {
    let (mut ui, mut imp) = init_ui();
    crate::options::ui_system_config_menu(&mut ui, &mut imp).unwrap();
    for (id, menu) in [
        (10, MenuId::GraphicsOptions),
        (11, MenuId::DisplayOptions),
        (12, MenuId::SoundOptions),
        (13, MenuId::NetworkOptions),
    ] {
        action(&mut ui, &mut imp, id);
        assert_eq!(ui.uis.activemenu, Some(menu));
        press(&mut ui, &mut imp, K_ESCAPE);
        assert_eq!(ui.uis.activemenu, Some(MenuId::Options));
    }
}
