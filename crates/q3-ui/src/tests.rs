//! Unit tests of the menu framework (navigation, widgets, edit fields)
//! against a recording [`UiImport`].

use std::collections::HashMap;

use q3_botlib::precomp::PcToken;
use q3_common::error::{ComError, ErrorKind, Q3Result};
use q3_common::fs::{FsMode, FsOrigin};
use q3_shared::math::Vec3;
use q3_shared::modules::{ConnState, QTime, VmCvar};
use q3_shared::tr_types::{FontInfo, GlConfig, Orientation, PolyVert, RefDef, RefEntity};
use q3_shared::ExecWhen;

use crate::local::keys::*;
use crate::local::*;
use crate::{atoms, mfield, qmenu, ui_menu, UiClientState, UiExport, UiImport};

/// An engine that keeps cvars, the key catcher and a log of what the ui
/// asked for.
#[derive(Default)]
struct MockImp {
    cvars: HashMap<String, String>,
    catcher: i32,
    overstrike: bool,
    keys_down: Vec<i32>,
    clipboard: String,
    ping_slots: Vec<(String, i32, String)>,
    cmds: Vec<String>,
    sounds: Vec<i32>,
    shaders: Vec<String>,
    pics: usize,
    prints: Vec<String>,
    cdkey: String,
    conn_state: ConnState,
    /// The command line `trap_Argc` / `trap_Argv` see.
    args: Vec<String>,
    /// The configstrings `trap_GetConfigString` returns.
    configstrings: HashMap<i32, String>,
    /// What `trap_FS_GetFileList( path, extension )` returns.
    file_lists: HashMap<(String, String), Vec<String>>,
    /// The key bindings (`trap_Key_GetBindingBuf` / `trap_Key_SetBinding`).
    bindings: HashMap<i32, String>,
}

/// Tests of the menus of ui_players.c, ui_playermodel.c,
/// ui_playersettings.c, ui_options.c, ui_video.c, ui_sound.c,
/// ui_network.c, ui_display.c, ui_preferences.c and ui_controls2.c.
mod setup_menus;
mod servers;

/// Tests of the menus of ui_demo2.c, ui_cinematics.c, ui_mods.c,
/// ui_loadconfig.c, ui_saveconfig.c, ui_team.c, ui_teamorders.c,
/// ui_addbots.c and ui_removebots.c.
mod misc_menus;

impl UiImport for MockImp {
    fn error(&mut self, text: &str) -> ComError {
        ComError { kind: ErrorKind::Drop, message: text.to_owned() }
    }
    fn print(&mut self, text: &str) {
        self.prints.push(text.to_owned());
    }
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn real_time(&mut self) -> (QTime, i64) {
        (QTime::default(), 0)
    }
    fn cvar_register(&mut self, vm_cvar: Option<&mut VmCvar>, name: &str, default: &str, _flags: i32) -> Q3Result<()> {
        let v = self.cvars.entry(name.to_owned()).or_insert_with(|| default.to_owned()).clone();
        if let Some(cv) = vm_cvar {
            cv.integer = q3_shared::strings::atoi(&v);
            cv.value = q3_shared::strings::atof(&v);
            cv.string = v;
        }
        Ok(())
    }
    fn cvar_update(&mut self, _vm_cvar: &mut VmCvar) -> Q3Result<()> {
        Ok(())
    }
    fn cvar_set(&mut self, name: &str, value: &str) {
        self.cvars.insert(name.to_owned(), value.to_owned());
    }
    fn cvar_variable_value(&mut self, name: &str) -> f32 {
        q3_shared::strings::atof(&self.cvar_variable_string(name))
    }
    fn cvar_variable_string(&mut self, name: &str) -> String {
        self.cvars.get(name).cloned().unwrap_or_default()
    }
    fn cvar_set_value(&mut self, name: &str, value: f32) {
        self.cvar_set(name, &value.to_string());
    }
    fn cvar_reset(&mut self, _name: &str) {}
    fn cvar_create(&mut self, name: &str, value: &str, _flags: i32) {
        self.cvars.entry(name.to_owned()).or_insert_with(|| value.to_owned());
    }
    fn cvar_info_string(&mut self, _bit: i32) -> String {
        String::new()
    }
    fn argc(&mut self) -> i32 {
        self.args.len() as i32
    }
    fn argv(&mut self, n: i32) -> String {
        usize::try_from(n).ok().and_then(|n| self.args.get(n)).cloned().unwrap_or_default()
    }
    fn cmd_execute_text(&mut self, _when: ExecWhen, text: &str) {
        if let Some(address) = text.trim_end().strip_prefix("ping ") {
            self.ping_slots.push((address.to_owned(), 0, String::new()));
        }
        self.cmds.push(text.to_owned());
    }
    fn fs_fopen_file(&mut self, _qpath: &str, _mode: FsMode) -> Q3Result<(i32, i32)> {
        Ok((0, -1))
    }
    fn fs_read(&mut self, _buf: &mut [u8], _f: i32) -> Q3Result<usize> {
        Ok(0)
    }
    fn fs_write(&mut self, _buf: &[u8], _f: i32) -> Q3Result<()> {
        Ok(())
    }
    fn fs_fclose_file(&mut self, _f: i32) {}
    fn fs_seek(&mut self, _f: i32, _offset: i64, _origin: FsOrigin) -> Q3Result<i32> {
        Ok(0)
    }
    fn fs_get_file_list(&mut self, path: &str, extension: &str) -> Vec<String> {
        self.file_lists.get(&(path.to_owned(), extension.to_owned())).cloned().unwrap_or_default()
    }
    fn r_register_model(&mut self, _name: &str) -> Q3Result<i32> {
        Ok(1)
    }
    fn r_register_skin(&mut self, _name: &str) -> Q3Result<i32> {
        Ok(1)
    }
    fn r_register_shader_no_mip(&mut self, name: &str) -> Q3Result<i32> {
        if let Some(i) = self.shaders.iter().position(|s| s == name) {
            return Ok(i as i32 + 1);
        }
        self.shaders.push(name.to_owned());
        Ok(self.shaders.len() as i32)
    }
    fn r_register_font(&mut self, _name: &str, _point_size: i32) -> Q3Result<Box<FontInfo>> {
        Ok(Box::default())
    }
    fn r_clear_scene(&mut self) {}
    fn r_add_ref_entity_to_scene(&mut self, _re: &RefEntity) -> Q3Result<()> {
        Ok(())
    }
    fn r_add_poly_to_scene(&mut self, _shader: i32, _verts: &[PolyVert]) -> Q3Result<()> {
        Ok(())
    }
    fn r_add_light_to_scene(&mut self, _org: Vec3, _intensity: f32, _r: f32, _g: f32, _b: f32) {}
    fn r_render_scene(&mut self, _fd: &RefDef) -> Q3Result<()> {
        Ok(())
    }
    fn r_set_color(&mut self, _rgba: Option<[f32; 4]>) {}
    fn r_draw_stretch_pic(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: i32) {
        self.pics += 1;
    }
    fn r_model_bounds(&mut self, _model: i32) -> (Vec3, Vec3) {
        (Vec3::ZERO, Vec3::ZERO)
    }
    fn r_remap_shader(&mut self, _o: &str, _n: &str, _t: &str) -> Q3Result<()> {
        Ok(())
    }
    fn cm_lerp_tag(&mut self, _m: i32, _s: i32, _e: i32, _f: f32, _t: &str) -> Option<Orientation> {
        None
    }
    fn update_screen(&mut self, _this: &mut (dyn UiExport + 'static)) -> Q3Result<()> {
        Ok(())
    }
    fn s_register_sound(&mut self, sample: &str, _compressed: bool) -> Q3Result<i32> {
        Ok(match sample {
            "sound/misc/menu1.wav" => 101,
            "sound/misc/menu2.wav" => 102,
            "sound/misc/menu3.wav" => 103,
            "sound/misc/menu4.wav" => 104,
            _ => 105,
        })
    }
    fn s_start_local_sound(&mut self, sfx: i32, _channel_num: i32) -> Q3Result<()> {
        self.sounds.push(sfx);
        Ok(())
    }
    fn s_start_background_track(&mut self, _intro: &str, _looped: &str) {}
    fn s_stop_background_track(&mut self) {}
    fn key_keynum_to_string(&mut self, keynum: i32) -> String {
        keynum.to_string()
    }
    fn key_get_binding(&mut self, keynum: i32) -> String {
        self.bindings.get(&keynum).cloned().unwrap_or_default()
    }
    fn key_set_binding(&mut self, keynum: i32, binding: &str) {
        self.bindings.insert(keynum, binding.to_owned());
    }
    fn key_is_down(&mut self, keynum: i32) -> bool {
        self.keys_down.contains(&keynum)
    }
    fn key_get_overstrike_mode(&mut self) -> bool {
        self.overstrike
    }
    fn key_set_overstrike_mode(&mut self, state: bool) {
        self.overstrike = state;
    }
    fn key_clear_states(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<()> {
        // the key up events go back into the ui
        for k in std::mem::take(&mut self.keys_down) {
            this.key_event(self, k, false)?;
        }
        Ok(())
    }
    fn key_get_catcher(&mut self) -> i32 {
        self.catcher
    }
    fn key_set_catcher(&mut self, catcher: i32) {
        self.catcher = catcher;
    }
    fn get_clipboard_data(&mut self) -> String {
        self.clipboard.clone()
    }
    fn get_client_state(&mut self) -> UiClientState {
        UiClientState { conn_state: self.conn_state, ..Default::default() }
    }
    fn get_glconfig(&mut self) -> GlConfig {
        GlConfig { vid_width: 1280, vid_height: 960, ..Default::default() }
    }
    fn get_config_string(&mut self, index: i32) -> Option<String> {
        self.configstrings.get(&index).cloned()
    }
    fn memory_remaining(&mut self) -> i32 {
        0
    }
    fn lan_get_ping_queue_count(&mut self) -> i32 {
        self.ping_slots.iter().filter(|(address,_,_)|!address.is_empty()).count() as i32
    }
    fn lan_clear_ping(&mut self, n: i32) {
        if let Some(slot) = self.ping_slots.get_mut(n as usize) {
            *slot = Default::default();
        }
    }
    fn lan_get_ping(&mut self, n: i32) -> (String, i32) {
        self.ping_slots.get(n as usize).map(|(address, time, _)| (address.clone(), *time)).unwrap_or_default()
    }
    fn lan_get_ping_info(&mut self, n: i32) -> String {
        self.ping_slots.get(n as usize).map(|slot| slot.2.clone()).unwrap_or_default()
    }
    fn lan_get_server_count(&mut self, _source: i32) -> i32 {
        0
    }
    fn lan_get_server_address_string(&mut self, _source: i32, _n: i32) -> String {
        String::new()
    }
    fn lan_get_server_info(&mut self, _source: i32, _n: i32) -> String {
        String::new()
    }
    fn lan_get_server_ping(&mut self, _source: i32, _n: i32) -> i32 {
        0
    }
    fn lan_mark_server_visible(&mut self, _source: i32, _n: i32, _visible: bool) {}
    fn lan_server_is_visible(&mut self, _source: i32, _n: i32) -> bool {
        false
    }
    fn lan_update_visible_pings(&mut self, _source: i32) -> Q3Result<bool> {
        Ok(false)
    }
    fn lan_reset_pings(&mut self, _source: i32) {}
    fn lan_load_cached_servers(&mut self) -> Q3Result<()> {
        Ok(())
    }
    fn lan_save_cached_servers(&mut self) -> Q3Result<()> {
        Ok(())
    }
    fn lan_add_server(&mut self, _source: i32, _name: &str, _address: &str) -> i32 {
        0
    }
    fn lan_remove_server(&mut self, _source: i32, _address: &str) {}
    fn lan_server_status(&mut self, _address: Option<&str>, _max_len: usize) -> Q3Result<(i32, String)> {
        Ok((0, String::new()))
    }
    fn lan_compare_servers(&mut self, _s: i32, _k: i32, _d: i32, _s1: i32, _s2: i32) -> i32 {
        0
    }
    fn get_cd_key(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<String> {
        this.has_unique_cdkey(self)?;
        Ok(self.cdkey.clone())
    }
    fn set_cd_key(&mut self, _this: &mut (dyn UiExport + 'static), key: &str) -> Q3Result<()> {
        self.cdkey = key.chars().take(16).collect();
        Ok(())
    }
    fn verify_cd_key(&mut self, key: &str, _checksum: Option<&str>) -> bool {
        key.len() == 16
    }
    fn set_pb_cl_status(&mut self, _status: i32) {}
    fn pc_add_global_define(&mut self, _define: &str) -> bool {
        false
    }
    fn pc_load_source(&mut self, _filename: &str) -> i32 {
        0
    }
    fn pc_free_source(&mut self, _handle: i32) -> bool {
        false
    }
    fn pc_read_token(&mut self, _handle: i32) -> Option<PcToken> {
        None
    }
    fn pc_source_file_and_line(&mut self, _handle: i32) -> Option<(String, i32)> {
        None
    }
    fn cin_play_cinematic(&mut self, _n: &str, _x: i32, _y: i32, _w: i32, _h: i32, _b: i32) -> Q3Result<i32> {
        Ok(-1)
    }
    fn cin_stop_cinematic(&mut self, _handle: i32) -> i32 {
        0
    }
    fn cin_run_cinematic(&mut self, _handle: i32) -> Q3Result<i32> {
        Ok(0)
    }
    fn cin_draw_cinematic(&mut self, _handle: i32) -> Q3Result<()> {
        Ok(())
    }
    fn cin_set_extents(&mut self, _handle: i32, _x: i32, _y: i32, _w: i32, _h: i32) {}
}

/// A ui after `UI_Init` with a valid cd key.
fn init_ui() -> (Ui, MockImp) {
    let mut imp = MockImp { cdkey: "2373abcdghjlprst".into(), ..Default::default() };
    let mut ui = Ui::new();
    ui.init(&mut imp, false).unwrap();
    (ui, imp)
}

fn press(ui: &mut Ui, imp: &mut MockImp, key: i32) {
    ui.key_event(imp, key, true).unwrap();
}

#[test]
fn init_sets_up_the_virtual_screen() {
    let (ui, imp) = init_ui();
    assert_eq!((ui.uis.xscale, ui.uis.yscale), (2.0, 2.0));
    assert_eq!(ui.uis.bias, 0.0);
    assert!(imp.shaders.iter().any(|s| s == "menuback"));
    assert_eq!(ui.uis.menu_null_sound, -1);
    assert_eq!(imp.cvars["ui_ffa_fraglimit"], "20");
    // no arenas: not the demo (4 single player arenas)
    assert!(!ui.uis.demoversion);
}

#[test]
fn main_menu_navigation() {
    let (mut ui, mut imp) = init_ui();
    ui.set_active_menu(&mut imp, ui_menu::UIMENU_MAIN).unwrap();
    assert_eq!(ui.uis.activemenu, Some(MenuId::Main));
    assert_eq!(imp.catcher, KEYCATCH_UI);
    assert!(ui.is_fullscreen(&mut imp).unwrap());
    assert_eq!(imp.cvars["sv_killserver"], "1");

    let m = &ui.menus[MenuId::Main];
    // single player, multiplayer, setup, demos, cinematics, mods, exit
    assert_eq!(m.items.len(), 7);
    assert_eq!(m.cursor, 0);
    assert_eq!(m.items[6].text().string, "EXIT");
    // PText_Init bounds: centered at 320
    let g = &m.items[0].generic;
    assert!(g.left < 320 && g.right > 320 && g.bottom - g.top == PROP_HEIGHT);

    // down moves, up from the first item wraps around to the last
    press(&mut ui, &mut imp, K_DOWNARROW);
    assert_eq!(ui.menus[MenuId::Main].cursor, 1);
    assert_eq!(imp.sounds.last(), Some(&102));
    press(&mut ui, &mut imp, K_UPARROW);
    press(&mut ui, &mut imp, K_UPARROW);
    assert_eq!(ui.menus[MenuId::Main].cursor, 6);
    press(&mut ui, &mut imp, K_TAB);
    assert_eq!(ui.menus[MenuId::Main].cursor, 0);

    // drawing doesn't fail and plays the enter sound once
    imp.sounds.clear();
    ui.refresh(&mut imp, 1000).unwrap();
    ui.refresh(&mut imp, 1016).unwrap();
    assert_eq!(imp.sounds, [101]);
    assert!(imp.pics > 0);

    // the mouse over "MULTIPLAYER" focuses it
    let g = ui.menus[MenuId::Main].items[1].generic.clone();
    let (cx, cy) = ((g.left + g.right) / 2, (g.top + g.bottom) / 2);
    let (dx, dy) = (cx - ui.uis.cursorx, cy - ui.uis.cursory);
    ui.mouse_event(&mut imp, dx, dy).unwrap();
    assert_eq!(ui.menus[MenuId::Main].cursor, 1);
    assert_ne!(ui.menus[MenuId::Main].items[1].generic.flags & QMF_HASMOUSEFOCUS, 0);
}

#[test]
fn exit_confirmation_and_credits() {
    let (mut ui, mut imp) = init_ui();
    ui.set_active_menu(&mut imp, ui_menu::UIMENU_MAIN).unwrap();

    // EXIT asks; the cursor starts on NO
    ui.menus[MenuId::Main].cursor = 6;
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Confirm));
    assert_eq!(ui.uis.stack, [MenuId::Main, MenuId::Confirm]);
    assert_eq!(ui.menus[MenuId::Confirm].cursor, ui.confirm_no_index());
    ui.refresh(&mut imp, 10).unwrap();

    // 'n' pops back to the main menu
    press(&mut ui, &mut imp, 'n' as i32);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Main));

    // again, 'y': the credits; any key quits
    press(&mut ui, &mut imp, K_ENTER);
    press(&mut ui, &mut imp, 'y' as i32);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Credits));
    ui.refresh(&mut imp, 20).unwrap();
    press(&mut ui, &mut imp, 'x' as i32 | K_CHAR_FLAG);
    assert!(imp.cmds.is_empty());
    press(&mut ui, &mut imp, 'x' as i32);
    assert!(imp.cmds.is_empty());
    ui.refresh(&mut imp, 30).unwrap();
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(imp.cmds, ["quit\n"]);
}

#[test]
fn escape_pops_to_no_menu() {
    let (mut ui, mut imp) = init_ui();
    imp.conn_state = ConnState::Active;
    ui.set_active_menu(&mut imp, ui_menu::UIMENU_INGAME).unwrap();
    assert_eq!(imp.cvars["cl_paused"], "1");
    assert_eq!(ui.uis.activemenu, Some(MenuId::InGame));
    assert!(!ui.is_fullscreen(&mut imp).unwrap());
    // the frame is inactive: the cursor starts on START; grayed items are
    // skipped (no server: add/remove bots, team orders, restart)
    let m = &ui.menus[MenuId::InGame];
    assert_eq!(m.cursor, 1);
    ui.refresh(&mut imp, 5).unwrap();
    press(&mut ui, &mut imp, K_DOWNARROW);
    assert_eq!(ui.menus[MenuId::InGame].items[ui.menus[MenuId::InGame].cursor as usize].text().string, "SETUP");

    imp.keys_down = vec![K_ESCAPE];
    press(&mut ui, &mut imp, K_ESCAPE);
    assert_eq!(ui.uis.activemenu, None);
    assert_eq!(imp.catcher & KEYCATCH_UI, 0);
    assert_eq!(imp.cvars["cl_paused"], "0");
    assert!(imp.keys_down.is_empty());
}

#[test]
fn bad_cd_key_shows_the_cd_key_menu() {
    let mut imp = MockImp::default();
    let mut ui = Ui::new();
    ui.init(&mut imp, false).unwrap();
    ui.set_active_menu(&mut imp, ui_menu::UIMENU_MAIN).unwrap();
    assert_eq!(ui.uis.activemenu, Some(MenuId::CdKey));
    assert_eq!(imp.cvars["ui_cdkeychecked"], "1");
    ui.refresh(&mut imp, 1).unwrap();

    // type a key into the field (the cursor is on it) and accept
    let field = ui.menus[MenuId::CdKey].cursor;
    assert_eq!(ui.menus[MenuId::CdKey].items[field as usize].mtype(), MTYPE_FIELD);
    for c in "2373ABCDGHJLPRST".chars() {
        press(&mut ui, &mut imp, c as i32 | K_CHAR_FLAG);
    }
    // QMF_LOWERCASE
    assert_eq!(ui.menus[MenuId::CdKey].items[field as usize].field().text(), "2373abcdghjlprst");
    // enter moves on to ACCEPT
    press(&mut ui, &mut imp, K_ENTER);
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(imp.cdkey, "2373abcdghjlprst");
    assert_eq!(ui.uis.activemenu, None);
}

#[test]
fn field_editing() {
    let mut imp = MockImp::default();
    let mut f = MField { width_in_chars: 4, ..Default::default() };
    for c in "hello".bytes() {
        mfield::mfield_char_event(&mut imp, &mut f, c as i32);
    }
    assert_eq!(f.text(), "hello");
    assert_eq!((f.cursor, f.scroll), (5, 2));

    // left twice, backspace (ctrl-h), delete
    mfield::mfield_key_down_event(&mut imp, &mut f, K_LEFTARROW);
    mfield::mfield_key_down_event(&mut imp, &mut f, K_LEFTARROW);
    mfield::mfield_char_event(&mut imp, &mut f, 8);
    assert_eq!(f.text(), "helo");
    assert_eq!(f.cursor, 2);
    mfield::mfield_key_down_event(&mut imp, &mut f, K_DEL);
    assert_eq!(f.text(), "heo");

    // insert mode (the default), then overwrite mode
    mfield::mfield_char_event(&mut imp, &mut f, 'X' as i32);
    assert_eq!(f.text(), "heXo");
    mfield::mfield_key_down_event(&mut imp, &mut f, K_INS);
    assert!(imp.overstrike);
    mfield::mfield_key_down_event(&mut imp, &mut f, K_HOME);
    assert_eq!((f.cursor, f.scroll), (0, 0));
    mfield::mfield_char_event(&mut imp, &mut f, '>' as i32);
    assert_eq!(f.text(), ">eXo");

    // end, ctrl-c clears, paste
    mfield::mfield_key_down_event(&mut imp, &mut f, K_END);
    assert_eq!((f.cursor, f.scroll), (4, 1));
    mfield::mfield_char_event(&mut imp, &mut f, 3);
    assert!(f.is_empty());
    imp.clipboard = "abc".into();
    imp.keys_down = vec![K_SHIFT];
    mfield::mfield_key_down_event(&mut imp, &mut f, K_INS);
    assert_eq!(f.text(), "abc");

    // maxchars: the cursor stays on the last character
    let mut f = MField { width_in_chars: 8, maxchars: 3, ..Default::default() };
    for c in "12345".bytes() {
        mfield::mfield_char_event(&mut imp, &mut f, c as i32);
    }
    assert_eq!(f.text(), "125");
}

#[test]
fn menu_field_key_filters() {
    let mut imp = MockImp::default();
    let mut item = MenuItem::new(
        MenuCommon { flags: QMF_NUMBERSONLY, ..Default::default() },
        ItemKind::Field(MField { width_in_chars: 6, ..Default::default() }),
    );
    let mut key = 'a' as i32 | K_CHAR_FLAG;
    assert_eq!(mfield::menu_field_key(&mut imp, 104, &mut item, &mut key), 104);
    let mut key = '7' as i32 | K_CHAR_FLAG;
    assert_eq!(mfield::menu_field_key(&mut imp, 104, &mut item, &mut key), 0);
    assert_eq!(item.field().text(), "7");
    let mut key = K_ENTER;
    mfield::menu_field_key(&mut imp, 104, &mut item, &mut key);
    assert_eq!(key, K_TAB);
    item.generic.flags = 0;
    for c in "Ёж".chars() {
        let slot = i32::from(q3_shared::charset::cyrillic_slot(c).unwrap());
        let mut key = K_CHAR_FLAG | (256 + slot);
        mfield::menu_field_key(&mut imp, 104, &mut item, &mut key);
    }
    assert_eq!(item.field().text(), "7Ёж");
    assert_eq!(item.field().cursor, 3);
}

/// A menu with every widget, for the generic key handling.
fn widget_menu(ui: &mut Ui, imp: &mut MockImp) {
    fn count(ui: &mut Ui, _imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
        if event == QM_ACTIVATED {
            ui.uis.frametime += r.id;
        }
        Ok(())
    }
    let m = &mut ui.menus[MenuId::Options];
    *m = Menu::default();
    let common = |id, y| MenuCommon { id, x: 200, y, callback: Some(count), ..Default::default() };
    m.add_item(imp, MenuItem::new(common(1, 100), ItemKind::Slider(MenuSlider { minvalue: 0.0, maxvalue: 2.0, ..Default::default() })))
        .unwrap();
    m.add_item(
        imp,
        MenuItem::new(
            common(10, 120),
            ItemKind::SpinControl(MenuList { itemnames: vec!["a".into(), "bb".into(), "ccc".into()], ..Default::default() }),
        ),
    )
    .unwrap();
    m.add_item(imp, MenuItem::new(common(100, 140), ItemKind::RadioButton(MenuRadioButton::default()))).unwrap();
    m.add_item(
        imp,
        MenuItem::new(
            common(1000, 160),
            ItemKind::ScrollList(MenuList {
                itemnames: vec!["alpha".into(), "beta".into(), "gamma".into(), "golf".into()],
                numitems: 4,
                width: 10,
                height: 2,
                ..Default::default()
            }),
        ),
    )
    .unwrap();
    atoms::ui_push_menu(ui, imp, MenuId::Options).unwrap();
}

#[test]
fn widgets() {
    let (mut ui, mut imp) = init_ui();
    widget_menu(&mut ui, &mut imp);
    let id = MenuId::Options;

    // spin control: numitems from the names, right of the label
    assert_eq!(ui.menus[id].items[1].list().numitems, 3);
    assert_eq!(ui.menus[id].items[1].generic.right, 200 + 4 * SMALLCHAR_WIDTH);

    // slider: right steps up to the max, then buzzes
    press(&mut ui, &mut imp, K_RIGHTARROW);
    press(&mut ui, &mut imp, K_RIGHTARROW);
    press(&mut ui, &mut imp, K_RIGHTARROW);
    assert_eq!(ui.menus[id].items[0].slider().curvalue, 2.0);
    assert_eq!(imp.sounds[imp.sounds.len() - 3..], [102, 102, 104]);
    // the callback also runs on the buzz (C: any sound)
    assert_eq!(ui.uis.frametime, 3);

    // spin control
    press(&mut ui, &mut imp, K_DOWNARROW);
    press(&mut ui, &mut imp, K_RIGHTARROW);
    press(&mut ui, &mut imp, K_LEFTARROW);
    press(&mut ui, &mut imp, K_LEFTARROW);
    assert_eq!(ui.menus[id].items[1].curvalue(), 2);
    assert_eq!(ui.uis.frametime, 3 + 30);

    // radio button toggles on enter
    press(&mut ui, &mut imp, K_DOWNARROW);
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(ui.menus[id].items[2].radio().curvalue, 1);
    assert_eq!(ui.uis.frametime, 3 + 30 + 100);

    // scroll list: down scrolls, letters jump, end/home
    press(&mut ui, &mut imp, K_DOWNARROW);
    assert_eq!(ui.menus[id].cursor, 3);
    press(&mut ui, &mut imp, K_DOWNARROW);
    press(&mut ui, &mut imp, K_DOWNARROW);
    let l = ui.menus[id].items[3].list();
    assert_eq!((l.curvalue, l.top), (2, 1));
    press(&mut ui, &mut imp, 'G' as i32);
    assert_eq!(ui.menus[id].items[3].list().curvalue, 3);
    press(&mut ui, &mut imp, K_HOME);
    let l = ui.menus[id].items[3].list();
    assert_eq!((l.curvalue, l.top), (0, 0));
    press(&mut ui, &mut imp, K_END);
    let l = ui.menus[id].items[3].list();
    assert_eq!((l.curvalue, l.top), (3, 2));

    // no wrap around: down at the last item stays
    press(&mut ui, &mut imp, K_TAB);
    assert_eq!(ui.menus[id].cursor, 3);

    // all of it draws
    ui.refresh(&mut imp, 100).unwrap();
}

#[test]
fn proportional_text() {
    assert_eq!(atoms::ui_proportional_string_width("A"), 18);
    assert_eq!(atoms::ui_proportional_string_width("AB"), 18 + PROP_GAP_WIDTH + 18);
    assert_eq!(atoms::ui_proportional_string_width("ab"), atoms::ui_proportional_string_width("AB"));
    assert_eq!(atoms::ui_proportional_size_scale(UI_SMALLFONT), PROP_SMALL_SIZE_SCALE);
    assert_eq!(atoms::ui_lerp_color([0.0; 4], [1.0, 2.0, -1.0, 0.5], 0.5), [0.5, 1.0, 0.0, 0.25]);
    assert_eq!(atoms::ui_clamp_cvar(1.0, 2.0, 3.0), 2.0);
}

#[test]
fn menu_overflow_is_an_error() {
    let mut imp = MockImp::default();
    let mut m = Menu::default();
    for _ in 0..MAX_MENUITEMS {
        m.add_item(&mut imp, MenuItem::new(MenuCommon::default(), ItemKind::Action)).unwrap();
    }
    let e = m.add_item(&mut imp, MenuItem::new(MenuCommon::default(), ItemKind::Action)).unwrap_err();
    assert_eq!(e.message, "Menu_AddItem: excessive items");
    assert!(m.add_item(&mut imp, MenuItem::default()).is_err());
    let _ = qmenu::menu_item_at_cursor(&m);
}

#[test]
fn retail_gameinfo() {
    // the arenas and bots of the retail paks, read through the client's
    // filesystem would need q3-client; here only the parser is checked
    let base = std::path::Path::new("/Users/oleg/Research/Quake-III-Arena/build/baseq3");
    if !base.exists() {
        return;
    }
    let mut imp = MockImp::default();
    let mut gi = crate::gameinfo::State::default();
    let infos = gi.parse_infos_for_test(
        &mut imp,
        "{ map \"q3dm1\" longname \"Arena Gate\" type \"single ffa\" }\n{ map q3dm17 }",
    );
    assert_eq!(infos.len(), 2);
    assert_eq!(q3_shared::info::value_for_key(&infos[0], "longname"), "Arena Gate");
}

impl Ui {
    fn confirm_no_index(&self) -> i32 {
        self.menus[MenuId::Confirm].item_by_id(10).unwrap() as i32
    }
}

#[test]
fn setup_menu_and_defaults() {
    let (mut ui, mut imp) = init_ui();
    ui.set_active_menu(&mut imp, ui_menu::UIMENU_MAIN).unwrap();
    ui.menus[MenuId::Main].cursor = 2; // SETUP
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Setup));
    // banner, 2 frames, 6 entries, back
    assert_eq!(ui.menus[MenuId::Setup].items.len(), 10);
    ui.refresh(&mut imp, 1).unwrap();

    // DEFAULTS -> confirm -> yes
    let d = ui.menus[MenuId::Setup].item_by_id(17).unwrap();
    ui.menus[MenuId::Setup].cursor = d as i32;
    press(&mut ui, &mut imp, K_ENTER);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Confirm));
    ui.refresh(&mut imp, 2).unwrap();
    press(&mut ui, &mut imp, 'y' as i32);
    assert_eq!(imp.cmds, ["exec default.cfg\n", "cvar_restart\n", "vid_restart\n"]);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Setup));
    press(&mut ui, &mut imp, K_ESCAPE);
    assert_eq!(ui.uis.activemenu, Some(MenuId::Main));
}

// the tests of the single player menus
mod single_player;

#[test]
fn copyright_line_follows_base_game() {
    let mut imp = MockImp::default();
    assert!(crate::menu::copyright_line(&mut imp).starts_with("Quake III Arena(c)"));
    imp.cvar_set("fs_basegame", "baseoa");
    let line = crate::menu::copyright_line(&mut imp);
    assert!(line.ends_with("Game data: OpenArena"), "{line}");
    assert!(line.len() * SMALLCHAR_WIDTH as usize <= 640);
}
