//! Port of `code/q3_ui/ui_playersettings.c`: the PLAYER SETTINGS menu
//! (name, handicap, rail effects colour, the animated player model).

use q3_bg::{LEGS_IDLE, TORSO_STAND, WP_MACHINEGUN};
use q3_common::error::Q3Result;
use q3_shared::math::{Vec3, G_COLOR_TABLE, YAW};
use q3_shared::strings::{clean_str, color_index, is_color_string};

use crate::atoms::{ui_cvar_variable_string, ui_pop_menu, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::players::{self, PlayerInfo};
use crate::{qmenu, UiImport};

const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";
const ART_MODEL0: &str = "menu/art/model_0";
const ART_MODEL1: &str = "menu/art/model_1";
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FX_BASE: &str = "menu/art/fx_base";
const ART_FX_BLUE: &str = "menu/art/fx_blue";
const ART_FX_CYAN: &str = "menu/art/fx_cyan";
const ART_FX_GREEN: &str = "menu/art/fx_grn";
const ART_FX_RED: &str = "menu/art/fx_red";
const ART_FX_TEAL: &str = "menu/art/fx_teal";
const ART_FX_WHITE: &str = "menu/art/fx_white";
const ART_FX_YELLOW: &str = "menu/art/fx_yel";

const ID_NAME: i32 = 10;
const ID_HANDICAP: i32 = 11;
const ID_EFFECTS: i32 = 12;
const ID_BACK: i32 = 13;
const ID_MODEL: i32 = 14;

const MAX_NAMELENGTH: i32 = 20;

/// `gamecodetoui`.
const GAMECODETOUI: [i32; 7] = [4, 2, 3, 0, 5, 1, 6];
/// `uitogamecode`.
const UITOGAMECODE: [i32; 7] = [4, 6, 2, 3, 1, 5, 7];

/// `handicap_items`.
const HANDICAP_ITEMS: [&str; 20] = [
    "None", "95", "90", "85", "80", "75", "70", "65", "60", "55", "50", "45", "40", "35", "30", "25", "20", "15", "10",
    "5",
];

/// The non-menu fields of `s_playersettings` (and the indices of its
/// items).
#[derive(Debug, Clone, Default)]
pub struct State {
    pub fx_base_pic: QHandle,
    pub fx_pic: [QHandle; 7],
    pub playerinfo: PlayerInfo,
    pub current_fx: i32,
    /// `playerModel`.
    pub player_model: String,
    /// The index of `name` in the menu.
    pub name: usize,
    /// The index of `handicap`.
    pub handicap: usize,
    /// The index of `effects`.
    pub effects: usize,
}

/// Whether item `r` has the cursor (`generic.parent->cursor ==
/// generic.menuPosition`).
fn has_focus(ui: &Ui, r: ItemRef) -> bool {
    ui.menus[r.menu].cursor == ui.menus[r].generic.menu_position
}

/// `PlayerSettings_DrawName`.
fn player_settings_draw_name(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let f = &ui.menus[r];
    let mut basex = f.generic.x;
    let mut y = f.generic.y;
    let focus = has_focus(ui, r);
    let field = f.field();

    let mut style = UI_LEFT | UI_SMALLFONT;
    let mut color = TEXT_COLOR_NORMAL;
    if focus {
        style |= UI_PULSE;
        color = TEXT_COLOR_HIGHLIGHT;
    }

    ui.uis.draw_proportional_string(imp, basex, y, "Name", style, color);

    // draw the actual name
    basex += 64;
    y += PROP_HEIGHT;
    let txt: Vec<char> = field.text().chars().collect();
    let mut color = G_COLOR_TABLE[color_index('7')];
    let mut x = basex;
    let mut i = 0;
    while i < txt.len() {
        let c = txt[i];
        if !focus && is_color_string(&txt[i..]) {
            let mut n = color_index(txt[i + 1]);
            if n == 0 {
                n = 7;
            }
            color = G_COLOR_TABLE[n];
            i += 2;
            continue;
        }
        ui.uis.draw_char(imp, x, y, c as i32, style, color);
        i += 1;
        x += SMALLCHAR_WIDTH;
    }

    // draw cursor if we have focus
    if focus {
        let c = if imp.key_get_overstrike_mode() { 11 } else { 10 };

        style &= !UI_PULSE;
        style |= UI_BLINK;

        ui.uis.draw_char(imp, basex + field.cursor * SMALLCHAR_WIDTH, y, c, style, COLOR_WHITE);
    }

    // draw at bottom also using proportional font
    let name: String = txt.iter().take(31).collect();
    if name.chars().any(|c| q3_shared::charset::cyrillic_slot(c).is_some()) {
        ui.uis.draw_string(imp, 320, 440, &name, UI_CENTER | UI_BIGFONT, TEXT_COLOR_NORMAL);
        return Ok(());
    }
    let name = clean_str(&name);
    ui.uis.draw_proportional_string(imp, 320, 440, &name, UI_CENTER | UI_BIGFONT, TEXT_COLOR_NORMAL);
    Ok(())
}

/// `PlayerSettings_DrawHandicap`.
fn player_settings_draw_handicap(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let item = &ui.menus[r];
    let focus = has_focus(ui, r);

    let mut style = UI_LEFT | UI_SMALLFONT;
    let mut color = TEXT_COLOR_NORMAL;
    if focus {
        style |= UI_PULSE;
        color = TEXT_COLOR_HIGHLIGHT;
    }

    let (x, y) = (item.generic.x, item.generic.y);
    let value = HANDICAP_ITEMS.get(item.list().curvalue as usize).copied().unwrap_or("");
    ui.uis.draw_proportional_string(imp, x, y, "Handicap", style, color);
    ui.uis.draw_proportional_string(imp, x + 64, y + PROP_HEIGHT, value, style, color);
    Ok(())
}

/// `PlayerSettings_DrawEffects`.
fn player_settings_draw_effects(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let item = &ui.menus[r];
    let focus = has_focus(ui, r);

    let mut style = UI_LEFT | UI_SMALLFONT;
    let mut color = TEXT_COLOR_NORMAL;
    if focus {
        style |= UI_PULSE;
        color = TEXT_COLOR_HIGHLIGHT;
    }

    let (x, y) = (item.generic.x, item.generic.y);
    let curvalue = item.list().curvalue;
    ui.uis.draw_proportional_string(imp, x, y, "Effects", style, color);

    let s = &ui.playersettings;
    let fx_pic = s.fx_pic.get(curvalue as usize).copied().unwrap_or(0);
    ui.uis.draw_handle_pic(imp, (x + 64) as f32, (y + PROP_HEIGHT + 8) as f32, 128.0, 8.0, s.fx_base_pic);
    ui.uis.draw_handle_pic(
        imp,
        (x + 64 + curvalue * 16 + 8) as f32,
        (y + PROP_HEIGHT + 6) as f32,
        16.0,
        12.0,
        fx_pic,
    );
    Ok(())
}

/// `PlayerSettings_DrawPlayer`.
fn player_settings_draw_player(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    // trap_Cvar_VariableStringBuffer( "model", buf, MAX_QPATH )
    let buf: String = imp.cvar_variable_string("model").chars().take(q3_shared::MAX_QPATH - 1).collect();
    if buf != ui.playersettings.player_model {
        players::ui_player_info_set_model(imp, &mut ui.playersettings.playerinfo, &buf)?;
        ui.playersettings.player_model = buf;

        let mut viewangles = Vec3::ZERO;
        viewangles[YAW] = 180.0 - 30.0;
        players::ui_player_info_set_info(
            &mut ui.players,
            imp,
            &mut ui.playersettings.playerinfo,
            LEGS_IDLE,
            TORSO_STAND,
            viewangles,
            Vec3::ZERO,
            WP_MACHINEGUN,
            false,
        )?;
    }

    let b = &ui.menus[r];
    let (x, y) = (b.generic.x as f32, b.generic.y as f32);
    let (w, h) = (b.bitmap().width as f32, b.bitmap().height as f32);
    let Ui { uis, players, playersettings, .. } = ui;
    players::ui_draw_player(uis, players, imp, x, y, w, h, &mut playersettings.playerinfo, uis.realtime / 2)
}

/// `PlayerSettings_SaveChanges`.
fn player_settings_save_changes(ui: &mut Ui, imp: &mut dyn UiImport) {
    let m = &ui.menus[MenuId::PlayerSettings];
    let s = &ui.playersettings;

    // name
    imp.cvar_set("name", &m.items[s.name].field().text());

    // handicap
    imp.cvar_set_value("handicap", (100 - m.items[s.handicap].list().curvalue * 5) as f32);

    // effects color
    let fx = m.items[s.effects].list().curvalue;
    imp.cvar_set_value("color1", UITOGAMECODE.get(fx as usize).copied().unwrap_or(0) as f32);
}

/// `PlayerSettings_MenuKey`.
fn player_settings_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    if key == K_MOUSE2 || key == K_ESCAPE {
        player_settings_save_changes(ui, imp);
    }
    qmenu::menu_default_key(ui, imp, MenuId::PlayerSettings, key)
}

/// `PlayerSettings_SetMenuItems`.
fn player_settings_set_menu_items(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let (name, handicap, effects) = (ui.playersettings.name, ui.playersettings.handicap, ui.playersettings.effects);

    // name
    let n = ui_cvar_variable_string(imp, "name");
    ui.menus[MenuId::PlayerSettings].items[name].field_mut().set_text(&n);

    // effects color
    let mut c = (imp.cvar_variable_value("color1") - 1.0) as i32;
    if !(0..=6).contains(&c) {
        c = 6;
    }
    ui.menus[MenuId::PlayerSettings].items[effects].list_mut().curvalue = GAMECODETOUI[c as usize];

    // model/skin
    ui.playersettings.playerinfo = PlayerInfo::default();

    let mut viewangles = Vec3::ZERO;
    viewangles[YAW] = 180.0 - 30.0;

    let model = ui_cvar_variable_string(imp, "model");
    players::ui_player_info_set_model(imp, &mut ui.playersettings.playerinfo, &model)?;
    players::ui_player_info_set_info(
        &mut ui.players,
        imp,
        &mut ui.playersettings.playerinfo,
        LEGS_IDLE,
        TORSO_STAND,
        viewangles,
        Vec3::ZERO,
        WP_MACHINEGUN,
        false,
    )?;

    // handicap
    let h = imp.cvar_variable_value("handicap").clamp(5.0, 100.0) as i32;
    ui.menus[MenuId::PlayerSettings].items[handicap].list_mut().curvalue = 20 - h / 5;
    Ok(())
}

/// `PlayerSettings_MenuEvent`.
fn player_settings_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    match r.id {
        // (the handicap control has no callback in C, so this never runs)
        ID_HANDICAP => {
            let v = ui.menus[MenuId::PlayerSettings].items[ui.playersettings.handicap].list().curvalue;
            imp.cvar_set("handicap", &(100 - 25 * v).to_string());
        }
        ID_MODEL => {
            player_settings_save_changes(ui, imp);
            crate::playermodel::ui_player_model_menu(ui, imp)?;
        }
        ID_BACK => {
            player_settings_save_changes(ui, imp);
            ui_pop_menu(ui, imp)?;
        }
        _ => {}
    }
    Ok(())
}

/// `PlayerSettings_MenuInit`.
fn player_settings_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::PlayerSettings] = Menu::default();
    ui.playersettings = State::default();

    player_settings_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::PlayerSettings];
    m.key = Some(player_settings_menu_key);
    m.wrap_around = true;
    m.fullscreen = true;

    let bitmap = |name: Option<&str>, flags, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: name.map(Into::into), flags, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };

    // banner
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "PLAYER SETTINGS".into(), color: COLOR_WHITE, style: UI_CENTER }),
        ),
    )?;
    m.add_item(imp, bitmap(Some(ART_FRAMEL), QMF_LEFT_JUSTIFY | QMF_INACTIVE, 0, 78, 256, 329))?;
    m.add_item(imp, bitmap(Some(ART_FRAMER), QMF_LEFT_JUSTIFY | QMF_INACTIVE, 376, 76, 256, 334))?;

    let owner_box = |id, ownerdraw: ItemDrawFn, y| MenuCommon {
        flags: QMF_NODEFAULTINIT,
        id,
        ownerdraw: Some(ownerdraw),
        x: 192,
        y,
        left: 192 - 8,
        top: y - 8,
        right: 192 + 200,
        bottom: y + 2 * PROP_HEIGHT,
        ..Default::default()
    };

    let mut y = 144;
    let name = m.add_item(
        imp,
        MenuItem::new(
            owner_box(0, player_settings_draw_name, y),
            ItemKind::Field(MField { width_in_chars: MAX_NAMELENGTH, maxchars: MAX_NAMELENGTH, ..Default::default() }),
        ),
    )?;

    y += 3 * PROP_HEIGHT;
    let handicap = m.add_item(
        imp,
        MenuItem::new(
            owner_box(ID_HANDICAP, player_settings_draw_handicap, y),
            ItemKind::SpinControl(MenuList { numitems: 20, ..Default::default() }),
        ),
    )?;

    y += 3 * PROP_HEIGHT;
    let effects = m.add_item(
        imp,
        MenuItem::new(
            owner_box(ID_EFFECTS, player_settings_draw_effects, y),
            ItemKind::SpinControl(MenuList { numitems: 7, ..Default::default() }),
        ),
    )?;

    // model
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_MODEL0.into()),
                flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
                id: ID_MODEL,
                callback: Some(player_settings_menu_event),
                x: 640,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_MODEL1.into()), ..Default::default() }),
        ),
    )?;

    // back
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_BACK0.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                id: ID_BACK,
                callback: Some(player_settings_menu_event),
                x: 0,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
        ),
    )?;

    // player
    let mut player = bitmap(None, QMF_INACTIVE, 400, -40, 32 * 10, 56 * 10);
    player.generic.ownerdraw = Some(player_settings_draw_player);
    m.add_item(imp, player)?;

    // item_null
    m.add_item(imp, bitmap(None, QMF_LEFT_JUSTIFY | QMF_MOUSEONLY | QMF_SILENT, 0, 0, 640, 480))?;

    let s = &mut ui.playersettings;
    (s.name, s.handicap, s.effects) = (name, handicap, effects);
    let _ = ID_NAME;

    player_settings_set_menu_items(ui, imp)
}

/// `PlayerSettings_Cache`.
pub fn player_settings_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_FRAMEL)?;
    imp.r_register_shader_no_mip(ART_FRAMER)?;
    imp.r_register_shader_no_mip(ART_MODEL0)?;
    imp.r_register_shader_no_mip(ART_MODEL1)?;
    imp.r_register_shader_no_mip(ART_BACK0)?;
    imp.r_register_shader_no_mip(ART_BACK1)?;

    let s = &mut ui.playersettings;
    s.fx_base_pic = imp.r_register_shader_no_mip(ART_FX_BASE)?;
    s.fx_pic[0] = imp.r_register_shader_no_mip(ART_FX_RED)?;
    s.fx_pic[1] = imp.r_register_shader_no_mip(ART_FX_YELLOW)?;
    s.fx_pic[2] = imp.r_register_shader_no_mip(ART_FX_GREEN)?;
    s.fx_pic[3] = imp.r_register_shader_no_mip(ART_FX_TEAL)?;
    s.fx_pic[4] = imp.r_register_shader_no_mip(ART_FX_BLUE)?;
    s.fx_pic[5] = imp.r_register_shader_no_mip(ART_FX_CYAN)?;
    s.fx_pic[6] = imp.r_register_shader_no_mip(ART_FX_WHITE)?;
    Ok(())
}

/// `UI_PlayerSettingsMenu`.
pub fn ui_player_settings_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    player_settings_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::PlayerSettings)
}
