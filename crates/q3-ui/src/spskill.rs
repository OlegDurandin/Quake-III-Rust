//! Port of `code/q3_ui/ui_spskill.c`: the single player DIFFICULTY menu
//! shown before a single player arena starts.

use q3_common::error::Q3Result;
use q3_shared::math::Vec4;

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::{qmenu, UiImport};

const ART_FRAME: &str = "menu/art/cut_frame";
const ART_BACK: &str = "menu/art/back_0.tga";
const ART_BACK_FOCUS: &str = "menu/art/back_1.tga";
const ART_FIGHT: &str = "menu/art/fight_0";
const ART_FIGHT_FOCUS: &str = "menu/art/fight_1";
const ART_MAP_COMPLETE: [&str; 5] = [
    "menu/art/level_complete1",
    "menu/art/level_complete2",
    "menu/art/level_complete3",
    "menu/art/level_complete4",
    "menu/art/level_complete5",
];

const ID_BABY: i32 = 10;
const ID_EASY: i32 = 11;
const ID_MEDIUM: i32 = 12;
const ID_HARD: i32 = 13;
const ID_NIGHTMARE: i32 = 14;
const ID_BACK: i32 = 15;
const ID_FIGHT: i32 = 16;

// the item indices of `skillMenuInfo`
const ITEM_BABY: usize = 2;
const ITEM_SKILL_PIC: usize = 7;
const ITEM_FIGHT: usize = 9;

/// The non-menu fields of `skillMenuInfo`.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `arenaInfo`.
    pub arena_info: String,
    pub skillpics: [QHandle; 5],
    pub nightmare_sound: SfxHandle,
    pub silence_sound: SfxHandle,
}

/// `SetSkillColor`: colours the entry of `skill` (1..5).
fn set_skill_color(ui: &mut Ui, skill: i32, color: Vec4) {
    if (1..=5).contains(&skill) {
        let idx = ITEM_BABY + (skill - 1) as usize;
        ui.menus[MenuId::SpSkill].items[idx].text_mut().color = color;
    }
}

/// `UI_SPSkillMenu_SkillEvent`.
fn ui_sp_skill_menu_skill_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    let old = imp.cvar_variable_value("g_spSkill") as i32;
    set_skill_color(ui, old, COLOR_RED);

    let id = r.id;
    let skill = id - ID_BABY + 1;
    imp.cvar_set_value("g_spSkill", skill as f32);

    set_skill_color(ui, skill, COLOR_WHITE);
    ui.menus[MenuId::SpSkill].items[ITEM_SKILL_PIC].bitmap_mut().shader = ui.spskill.skillpics[(skill - 1) as usize];

    if id == ID_NIGHTMARE {
        imp.s_start_local_sound(ui.spskill.nightmare_sound, CHAN_ANNOUNCER)?;
    } else {
        imp.s_start_local_sound(ui.spskill.silence_sound, CHAN_ANNOUNCER)?;
    }
    Ok(())
}

/// `UI_SPSkillMenu_FightEvent`.
fn ui_sp_skill_menu_fight_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    let arena_info = ui.spskill.arena_info.clone();
    crate::sparena::ui_sp_arena_start(ui, imp, &arena_info)
}

/// `UI_SPSkillMenu_BackEvent`.
fn ui_sp_skill_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, notification: i32) -> Q3Result<()> {
    if notification != QM_ACTIVATED {
        return Ok(());
    }

    imp.s_start_local_sound(ui.spskill.silence_sound, CHAN_ANNOUNCER)?;
    ui_pop_menu(ui, imp)
}

/// `UI_SPSkillMenu_Key`.
fn ui_sp_skill_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    if key == K_MOUSE2 || key == K_ESCAPE {
        imp.s_start_local_sound(ui.spskill.silence_sound, CHAN_ANNOUNCER)?;
    }
    qmenu::menu_default_key(ui, imp, MenuId::SpSkill, key)
}

/// `UI_SPSkillMenu_Cache`.
pub fn ui_sp_skill_menu_cache(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_FRAME, ART_BACK, ART_BACK_FOCUS, ART_FIGHT, ART_FIGHT_FOCUS] {
        imp.r_register_shader_no_mip(name)?;
    }
    for (n, name) in ART_MAP_COMPLETE.iter().enumerate() {
        ui.spskill.skillpics[n] = imp.r_register_shader_no_mip(name)?;
    }

    ui.spskill.nightmare_sound = imp.s_register_sound("sound/misc/nightmare.wav", false)?;
    ui.spskill.silence_sound = imp.s_register_sound("sound/misc/silence.wav", false)?;
    Ok(())
}

/// `UI_SPSkillMenu_Init`.
fn ui_sp_skill_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.menus[MenuId::SpSkill] = Menu::default();
    ui.spskill = State::default();
    {
        let m = &mut ui.menus[MenuId::SpSkill];
        m.fullscreen = true;
        m.key = Some(ui_sp_skill_menu_key);
    }

    ui_sp_skill_menu_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::SpSkill];

    // art_frame
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_FRAME.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE,
                x: 142,
                y: 118,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 359, height: 256, ..Default::default() }),
        ),
    )?;

    // art_banner
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { flags: QMF_CENTER_JUSTIFY, x: 320, y: 16, ..Default::default() },
            ItemKind::BText(MenuText { string: "DIFFICULTY".into(), color: COLOR_WHITE, style: UI_CENTER }),
        ),
    )?;

    // item_baby .. item_nightmare
    let skills = [
        (ID_BABY, 170, "I Can Win"),
        (ID_EASY, 198, "Bring It On"),
        (ID_MEDIUM, 227, "Hurt Me Plenty"),
        (ID_HARD, 255, "Hardcore"),
        (ID_NIGHTMARE, 283, "NIGHTMARE!"),
    ];
    for (id, y, string) in skills {
        m.add_item(
            imp,
            MenuItem::new(
                MenuCommon {
                    flags: QMF_CENTER_JUSTIFY | QMF_PULSEIFFOCUS,
                    x: 320,
                    y,
                    callback: Some(ui_sp_skill_menu_skill_event),
                    id,
                    ..Default::default()
                },
                ItemKind::PText(MenuText { string: string.into(), color: COLOR_RED, style: UI_CENTER }),
            ),
        )?;
    }

    // art_skillPic
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon { flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE, x: 320 - 64, y: 368, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 96, ..Default::default() }),
        ),
    )?;

    // item_back
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_BACK.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                x: 0,
                y: 480 - 64,
                callback: Some(ui_sp_skill_menu_back_event),
                id: ID_BACK,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 64,
                focuspic: Some(ART_BACK_FOCUS.into()),
                ..Default::default()
            }),
        ),
    )?;

    // item_fight
    m.add_item(
        imp,
        MenuItem::new(
            MenuCommon {
                name: Some(ART_FIGHT.into()),
                flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
                callback: Some(ui_sp_skill_menu_fight_event),
                id: ID_FIGHT,
                x: 640,
                y: 480 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap {
                width: 128,
                height: 64,
                focuspic: Some(ART_FIGHT_FOCUS.into()),
                ..Default::default()
            }),
        ),
    )?;

    // Com_Clamp( 1, 5, g_spSkill )
    let skill = imp.cvar_variable_value("g_spSkill").clamp(1.0, 5.0) as i32;
    set_skill_color(ui, skill, COLOR_WHITE);
    ui.menus[MenuId::SpSkill].items[ITEM_SKILL_PIC].bitmap_mut().shader = ui.spskill.skillpics[(skill - 1) as usize];
    if skill == 5 {
        imp.s_start_local_sound(ui.spskill.nightmare_sound, CHAN_ANNOUNCER)?;
    }
    Ok(())
}

/// `UI_SPSkillMenu`.
pub fn ui_sp_skill_menu(ui: &mut Ui, imp: &mut dyn UiImport, arena_info: &str) -> Q3Result<()> {
    ui_sp_skill_menu_init(ui, imp)?;
    ui.spskill.arena_info = arena_info.to_owned();
    ui_push_menu(ui, imp, MenuId::SpSkill)?;
    qmenu::menu_set_cursor_to_item(ui, imp, MenuId::SpSkill, ITEM_FIGHT)
}
