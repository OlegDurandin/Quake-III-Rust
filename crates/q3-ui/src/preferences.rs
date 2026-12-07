//! Port of `code/q3_ui/ui_preferences.c`: the GAME OPTIONS menu
//! (crosshair, simple items, marks, brass, dynamic lights, ...).
//!
//! ioq3 fix: the crosshair is a spin control (`MTYPE_SPINCONTROL` with
//! `numitems = NUM_CROSSHAIRS`) instead of a text item that only cycles
//! on enter / click, so the arrow keys change it too; the event no longer
//! steps the value itself.

use q3_common::error::Q3Result;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::*;
use crate::UiImport;

const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";
const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";

const PREFERENCES_X_POS: i32 = 360;

const ID_CROSSHAIR: i32 = 127;
const ID_SIMPLEITEMS: i32 = 128;
const ID_HIGHQUALITYSKY: i32 = 129;
const ID_EJECTINGBRASS: i32 = 130;
const ID_WALLMARKS: i32 = 131;
const ID_DYNAMICLIGHTS: i32 = 132;
const ID_IDENTIFYTARGET: i32 = 133;
const ID_SYNCEVERYFRAME: i32 = 134;
const ID_FORCEMODEL: i32 = 135;
const ID_DRAWTEAMOVERLAY: i32 = 136;
const ID_ALLOWDOWNLOAD: i32 = 137;
const ID_BACK: i32 = 138;

const NUM_CROSSHAIRS: i32 = 10;

/// `teamoverlay_names`.
const TEAMOVERLAY_NAMES: [&str; 4] = ["off", "upper right", "lower right", "lower left"];

/// The non-menu fields of `s_preferences` (and the indices of its items).
#[derive(Debug, Clone, Default)]
pub struct State {
    pub crosshair_shader: [QHandle; NUM_CROSSHAIRS as usize],
    pub crosshair: usize,
    pub simpleitems: usize,
    pub brass: usize,
    pub wallmarks: usize,
    pub dynamiclights: usize,
    pub identifytarget: usize,
    pub highqualitysky: usize,
    pub synceveryframe: usize,
    pub forcemodel: usize,
    pub drawteamoverlay: usize,
    pub allowdownload: usize,
}

/// `Preferences_SetMenuItems`.
fn preferences_set_menu_items(ui: &mut Ui, imp: &mut dyn UiImport) {
    let s = &ui.preferences;
    let m = &mut ui.menus[MenuId::Preferences];
    let mut set = |i: usize, v: i32| m.items[i].set_curvalue(v);
    let on = |imp: &mut dyn UiImport, name: &str| imp.cvar_variable_value(name) != 0.0;

    set(s.crosshair, imp.cvar_variable_value("cg_drawCrosshair") as i32 % NUM_CROSSHAIRS);
    set(s.simpleitems, on(imp, "cg_simpleItems") as i32);
    set(s.brass, on(imp, "cg_brassTime") as i32);
    set(s.wallmarks, on(imp, "cg_marks") as i32);
    set(s.identifytarget, on(imp, "cg_drawCrosshairNames") as i32);
    set(s.dynamiclights, on(imp, "r_dynamiclight") as i32);
    set(s.highqualitysky, (imp.cvar_variable_value("r_fastsky") == 0.0) as i32);
    set(s.synceveryframe, on(imp, "r_finish") as i32);
    set(s.forcemodel, on(imp, "cg_forcemodel") as i32);
    set(s.drawteamoverlay, imp.cvar_variable_value("cg_drawTeamOverlay").clamp(0.0, 3.0) as i32);
    set(s.allowdownload, on(imp, "cl_allowDownload") as i32);
}

/// `Preferences_Event`.
fn preferences_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    let v = ui.menus[r].curvalue();
    match r.id {
        ID_CROSSHAIR => imp.cvar_set_value("cg_drawCrosshair", v as f32),
        ID_SIMPLEITEMS => imp.cvar_set_value("cg_simpleItems", v as f32),
        ID_HIGHQUALITYSKY => imp.cvar_set_value("r_fastsky", (v == 0) as i32 as f32),
        ID_EJECTINGBRASS => {
            if v != 0 {
                imp.cvar_reset("cg_brassTime");
            } else {
                imp.cvar_set_value("cg_brassTime", 0.0);
            }
        }
        ID_WALLMARKS => imp.cvar_set_value("cg_marks", v as f32),
        ID_DYNAMICLIGHTS => imp.cvar_set_value("r_dynamiclight", v as f32),
        ID_IDENTIFYTARGET => imp.cvar_set_value("cg_drawCrosshairNames", v as f32),
        ID_SYNCEVERYFRAME => imp.cvar_set_value("r_finish", v as f32),
        ID_FORCEMODEL => imp.cvar_set_value("cg_forcemodel", v as f32),
        ID_DRAWTEAMOVERLAY => imp.cvar_set_value("cg_drawTeamOverlay", v as f32),
        ID_ALLOWDOWNLOAD => {
            imp.cvar_set_value("cl_allowDownload", v as f32);
            imp.cvar_set_value("sv_allowDownload", v as f32);
        }
        ID_BACK => ui_pop_menu(ui, imp)?,
        _ => {}
    }
    Ok(())
}

/// `Crosshair_Draw`.
fn crosshair_draw(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let s = &ui.menus[r];
    let g = &s.generic;
    let (x, y) = (g.x, g.y);

    let mut style = UI_SMALLFONT;
    let focus = ui.menus[r.menu].cursor == g.menu_position;

    let color = if g.flags & QMF_GRAYED != 0 {
        TEXT_COLOR_DISABLED
    } else if focus {
        style |= UI_PULSE;
        TEXT_COLOR_HIGHLIGHT
    } else if g.flags & QMF_BLINK != 0 {
        style |= UI_BLINK;
        TEXT_COLOR_HIGHLIGHT
    } else {
        TEXT_COLOR_NORMAL
    };

    let uis = &ui.uis;
    if focus {
        // draw cursor
        uis.fill_rect(
            imp,
            g.left as f32,
            g.top as f32,
            (g.right - g.left + 1) as f32,
            (g.bottom - g.top + 1) as f32,
            LISTBAR_COLOR,
        );
        uis.draw_char(imp, x, y, 13, UI_CENTER | UI_BLINK | UI_SMALLFONT, color);
    }

    uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, g.name.as_deref().unwrap_or(""), style | UI_RIGHT, color);
    let curvalue = s.curvalue();
    if curvalue == 0 {
        return Ok(());
    }
    let shader = ui.preferences.crosshair_shader.get(curvalue as usize).copied().unwrap_or(0);
    uis.draw_handle_pic(imp, (x + SMALLCHAR_WIDTH) as f32, (y - 4) as f32, 24.0, 24.0, shader);
    Ok(())
}

/// `Preferences_MenuInit`.
fn preferences_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::Preferences] = Menu::default();
    ui.preferences = State::default();

    preferences_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::Preferences];
    m.wrap_around = true;
    m.fullscreen = true;

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags: QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };
    let common = |name: &str, id, y| MenuCommon {
        name: Some(name.into()),
        flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
        callback: Some(preferences_event),
        id,
        x: PREFERENCES_X_POS,
        y,
        ..Default::default()
    };
    let radio = |name: &str, id, y| MenuItem::new(common(name, id, y), ItemKind::RadioButton(MenuRadioButton::default()));

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "GAME OPTIONS".into(), color: COLOR_WHITE, style: UI_CENTER }),
        ),
    )?;
    m.add_item(imp, bitmap(ART_FRAMEL, 0, 78, 256, 329))?;
    m.add_item(imp, bitmap(ART_FRAMER, 376, 76, 256, 334))?;

    let mut y = 144;
    let name = "Crosshair:";
    let mut crosshair = common(name, ID_CROSSHAIR, y);
    crosshair.flags = QMF_PULSEIFFOCUS | QMF_SMALLFONT | QMF_NODEFAULTINIT | QMF_OWNERDRAW;
    crosshair.ownerdraw = Some(crosshair_draw);
    crosshair.top = y - 4;
    crosshair.bottom = y + 20;
    crosshair.left = PREFERENCES_X_POS - ((name.len() as i32 + 1) * SMALLCHAR_WIDTH);
    crosshair.right = PREFERENCES_X_POS + 48;
    let crosshair = m.add_item(
        imp,
        MenuItem::new(crosshair, ItemKind::SpinControl(MenuList { numitems: NUM_CROSSHAIRS, ..Default::default() })),
    )?;

    y += BIGCHAR_HEIGHT + 2 + 4;
    let simpleitems = m.add_item(imp, radio("Simple Items:", ID_SIMPLEITEMS, y))?;

    y += BIGCHAR_HEIGHT;
    let wallmarks = m.add_item(imp, radio("Marks on Walls:", ID_WALLMARKS, y))?;

    y += BIGCHAR_HEIGHT + 2;
    let brass = m.add_item(imp, radio("Ejecting Brass:", ID_EJECTINGBRASS, y))?;

    y += BIGCHAR_HEIGHT + 2;
    let dynamiclights = m.add_item(imp, radio("Dynamic Lights:", ID_DYNAMICLIGHTS, y))?;

    y += BIGCHAR_HEIGHT + 2;
    let identifytarget = m.add_item(imp, radio("Identify Target:", ID_IDENTIFYTARGET, y))?;

    y += BIGCHAR_HEIGHT + 2;
    let highqualitysky = m.add_item(imp, radio("High Quality Sky:", ID_HIGHQUALITYSKY, y))?;

    y += BIGCHAR_HEIGHT + 2;
    let synceveryframe = m.add_item(imp, radio("Sync Every Frame:", ID_SYNCEVERYFRAME, y))?;

    y += BIGCHAR_HEIGHT + 2;
    let forcemodel = m.add_item(imp, radio("Force Player Models:", ID_FORCEMODEL, y))?;

    y += BIGCHAR_HEIGHT + 2;
    let drawteamoverlay = m.add_item(
        imp,
        MenuItem::new(
            common("Draw Team Overlay:", ID_DRAWTEAMOVERLAY, y),
            ItemKind::SpinControl(MenuList {
                itemnames: TEAMOVERLAY_NAMES.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            }),
        ),
    )?;

    y += BIGCHAR_HEIGHT + 2;
    let allowdownload = m.add_item(imp, radio("Automatic Downloading:", ID_ALLOWDOWNLOAD, y))?;

    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_BACK0.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                callback: Some(preferences_event),
                id: ID_BACK,
                x: 0,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
        ),
    )?;

    let s = &mut ui.preferences;
    s.crosshair = crosshair;
    s.simpleitems = simpleitems;
    s.wallmarks = wallmarks;
    s.brass = brass;
    s.dynamiclights = dynamiclights;
    s.identifytarget = identifytarget;
    s.highqualitysky = highqualitysky;
    s.synceveryframe = synceveryframe;
    s.forcemodel = forcemodel;
    s.drawteamoverlay = drawteamoverlay;
    s.allowdownload = allowdownload;

    preferences_set_menu_items(ui, imp);
    Ok(())
}

/// `Preferences_Cache`.
pub fn preferences_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_FRAMEL)?;
    imp.r_register_shader_no_mip(ART_FRAMER)?;
    imp.r_register_shader_no_mip(ART_BACK0)?;
    imp.r_register_shader_no_mip(ART_BACK1)?;
    for n in 0..NUM_CROSSHAIRS {
        let name = format!("gfx/2d/crosshair{}", (b'a' + n as u8) as char);
        ui.preferences.crosshair_shader[n as usize] = imp.r_register_shader_no_mip(&name)?;
    }
    Ok(())
}

/// `UI_PreferencesMenu`.
pub fn ui_preferences_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    preferences_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::Preferences)
}
