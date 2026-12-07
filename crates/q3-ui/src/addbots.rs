//! Port of `code/q3_ui/ui_addbots.c`: the in-game ADD BOTS menu
//! (`addbot <name> <skill> <team> <delay>`).

use q3_bg::{GT_TEAM, MAX_BOTS};
use q3_common::error::Q3Result;
use q3_shared::math::Vec4;
use q3_shared::info;
use q3_shared::strings::{atoi, cmp_nocase};
use q3_shared::{ExecWhen, CS_SERVERINFO};

use crate::atoms::{ui_pop_menu, ui_push_menu};
use crate::gameinfo::{ui_get_bot_info_by_number, ui_get_num_bots};
use crate::local::*;
use crate::UiImport;

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FIGHT0: &str = "menu/art/accept_0";
const ART_FIGHT1: &str = "menu/art/accept_1";
const ART_BACKGROUND: &str = "menu/art/addbotframe";
const ART_ARROWS: &str = "menu/art/arrows_vert_0";
const ART_ARROWUP: &str = "menu/art/arrows_vert_top";
const ART_ARROWDOWN: &str = "menu/art/arrows_vert_bot";

const ID_BACK: i32 = 10;
const ID_GO: i32 = 11;
const ID_UP: i32 = 13;
const ID_DOWN: i32 = 14;
const ID_SKILL: i32 = 15;
const ID_TEAM: i32 = 16;
const ID_BOTNAME0: i32 = 20;

/// `skillNames`.
const SKILL_NAMES: [&str; 5] = ["I Can Win", "Bring It On", "Hurt Me Plenty", "Hardcore", "Nightmare!"];
/// `teamNames1`.
const TEAM_NAMES1: [&str; 1] = ["Free"];
/// `teamNames2`.
const TEAM_NAMES2: [&str; 2] = ["Red", "Blue"];

/// The non-menu fields of `addBotsMenuInfo`.
#[derive(Debug, Clone)]
pub struct State {
    pub num_bots: i32,
    pub delay: i32,
    pub base_bot_num: i32,
    pub selected_bot_num: i32,
    /// `sortedBotNums[MAX_BOTS]`: bot numbers sorted by name; the entries
    /// past `num_bots` are 0, like the zeroed C array.
    pub sorted_bot_nums: Vec<i32>,
    /// `botnames[7]`: the names shown by the bot entries.
    pub botnames: [String; 7],
    /// The item indices of `bots[0..count]`, `skill` and `team`.
    bots: Vec<usize>,
    skill: usize,
    team: usize,
}

impl Default for State {
    fn default() -> Self {
        State {
            num_bots: 0,
            delay: 0,
            base_bot_num: 0,
            selected_bot_num: 0,
            sorted_bot_nums: vec![0; MAX_BOTS],
            botnames: Default::default(),
            bots: Vec::new(),
            skill: 0,
            team: 0,
        }
    }
}

/// Sets the colour of bot entry `n` (`bots[n].color`), if it exists.
fn set_bot_color(ui: &mut Ui, n: i32, color: Vec4) {
    if let Some(&idx) = usize::try_from(n).ok().and_then(|n| ui.addbots.bots.get(n)) {
        ui.menus[MenuId::AddBots].items[idx].text_mut().color = color;
    }
}

/// `UI_AddBotsMenu_FightEvent`.
fn ui_add_bots_menu_fight_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    let m = &ui.menus[MenuId::AddBots];
    let t = m.items[ui.addbots.team].list();
    let team = t.name(t.curvalue).to_owned();
    let skill = m.items[ui.addbots.skill].list().curvalue + 1;

    let st = &mut ui.addbots;
    let name = usize::try_from(st.selected_bot_num).ok().and_then(|n| st.botnames.get(n)).map_or("", |s| s.as_str());
    imp.cmd_execute_text(ExecWhen::Append, &format!("addbot {} {} {} {}\n", name, skill, team, st.delay));

    st.delay += 1500;
    Ok(())
}

/// `UI_AddBotsMenu_BotEvent`.
fn ui_add_bots_menu_bot_event(ui: &mut Ui, _imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    set_bot_color(ui, ui.addbots.selected_bot_num, COLOR_ORANGE);
    ui.addbots.selected_bot_num = r.id - ID_BOTNAME0;
    set_bot_color(ui, ui.addbots.selected_bot_num, COLOR_WHITE);
    Ok(())
}

/// `UI_AddBotsMenu_BackEvent`.
fn ui_add_bots_menu_back_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }
    ui_pop_menu(ui, imp)
}

/// `UI_AddBotsMenu_SetBotNames`: fills `botnames` from `baseBotNum` (and
/// the entries' strings, which point at them in C).
fn ui_add_bots_menu_set_bot_names(ui: &mut Ui, imp: &mut dyn UiImport) {
    for n in 0..7 {
        let num = ui.addbots.sorted_bot_nums.get((ui.addbots.base_bot_num + n) as usize).copied().unwrap_or(0);
        let info = ui_get_bot_info_by_number(ui, imp, num).unwrap_or_default();
        ui.addbots.botnames[n as usize] = info::value_for_key(&info, "name").chars().take(32 - 1).collect();
    }

    for (n, &idx) in ui.addbots.bots.iter().enumerate() {
        ui.menus[MenuId::AddBots].items[idx].text_mut().string = ui.addbots.botnames[n].clone();
    }
}

/// `UI_AddBotsMenu_UpEvent`.
fn ui_add_bots_menu_up_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    if ui.addbots.base_bot_num > 0 {
        ui.addbots.base_bot_num -= 1;
        ui_add_bots_menu_set_bot_names(ui, imp);
    }
    Ok(())
}

/// `UI_AddBotsMenu_DownEvent`.
fn ui_add_bots_menu_down_event(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef, event: i32) -> Q3Result<()> {
    if event != QM_ACTIVATED {
        return Ok(());
    }

    if ui.addbots.base_bot_num + 7 < ui.addbots.num_bots {
        ui.addbots.base_bot_num += 1;
        ui_add_bots_menu_set_bot_names(ui, imp);
    }
    Ok(())
}

/// `UI_AddBotsMenu_SortCompare`: by name, ignoring case.
fn ui_add_bots_menu_sort_compare(ui: &Ui, imp: &mut dyn UiImport, num1: i32, num2: i32) -> std::cmp::Ordering {
    let info1 = ui_get_bot_info_by_number(ui, imp, num1).unwrap_or_default();
    let info2 = ui_get_bot_info_by_number(ui, imp, num2).unwrap_or_default();
    let name1 = info::value_for_key(&info1, "name");
    let name2 = info::value_for_key(&info2, "name");

    cmp_nocase(name1, name2)
}

/// `UI_AddBotsMenu_GetSortedBotNums` (a stable sort where C used
/// `qsort`).
fn ui_add_bots_menu_get_sorted_bot_nums(ui: &mut Ui, imp: &mut dyn UiImport) {
    // initialize the array
    let n = ui.addbots.num_bots.clamp(0, MAX_BOTS as i32) as usize;
    let mut nums: Vec<i32> = (0..n as i32).collect();

    nums.sort_by(|&a, &b| ui_add_bots_menu_sort_compare(ui, imp, a, b));
    ui.addbots.sorted_bot_nums[..n].copy_from_slice(&nums);
}

// `UI_AddBotsMenu_Draw` (the banner and the frame drawn under the menu):
// ioq3 fix, they are menu items instead, see `ui_add_bots_menu_init`.

/// `UI_AddBotsMenu_Init`.
///
/// ioq3 fix: the "ADD BOTS" banner and the frame are menu items (added
/// first, so they are drawn under the rest) instead of being drawn by a
/// menu draw function (`UI_AddBotsMenu_Draw`); the screen looks the same.
fn ui_add_bots_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let info = imp.get_config_string(CS_SERVERINFO as i32).unwrap_or_default();
    let gametype = atoi(info::value_for_key(&info, "g_gametype"));

    ui.addbots = State::default();
    ui.menus[MenuId::AddBots] = Menu::default();
    let m = &mut ui.menus[MenuId::AddBots];
    m.fullscreen = false;
    m.wrap_around = true;
    ui.addbots.delay = 1000;

    ui_add_bots_cache(ui, imp)?;

    ui.addbots.num_bots = ui_get_num_bots(ui);
    let count = ui.addbots.num_bots.min(7);

    let banner = MenuItem::new(
        MenuCommon { x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "ADD BOTS".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let background = MenuItem::new(
        MenuCommon {
            name: Some(ART_BACKGROUND.into()),
            flags: QMF_INACTIVE,
            x: 320 - 233,
            y: 240 - 166,
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 466, height: 332, ..Default::default() }),
    );

    let arrows = MenuItem::new(
        MenuCommon { name: Some(ART_ARROWS.into()), flags: QMF_INACTIVE, x: 200, y: 128, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 64, height: 128, ..Default::default() }),
    );
    let arrow = |id, callback: ItemCallback, y, focuspic: &str| {
        MenuItem::new(
            MenuCommon {
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                x: 200,
                y,
                id,
                callback: Some(callback),
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 64, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };
    let up = arrow(ID_UP, ui_add_bots_menu_up_event, 128, ART_ARROWUP);
    let down = arrow(ID_DOWN, ui_add_bots_menu_down_event, 128 + 64, ART_ARROWDOWN);

    let mut bots = Vec::new();
    let mut y = 120;
    for n in 0..count {
        bots.push(MenuItem::new(
            MenuCommon {
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                id: ID_BOTNAME0 + n,
                x: 320 - 56,
                y,
                callback: Some(ui_add_bots_menu_bot_event),
                ..Default::default()
            },
            ItemKind::PText(MenuText { string: String::new(), color: COLOR_ORANGE, style: UI_LEFT | UI_SMALLFONT }),
        ));
        y += 20;
    }

    y += 12;
    let skill_value = (imp.cvar_variable_value("g_spSkill") as i32 - 1).clamp(0, 4);
    let skill = MenuItem::new(
        MenuCommon {
            flags: QMF_PULSEIFFOCUS | QMF_SMALLFONT,
            x: 320,
            y,
            name: Some("Skill:".into()),
            id: ID_SKILL,
            ..Default::default()
        },
        ItemKind::SpinControl(MenuList {
            itemnames: SKILL_NAMES.iter().map(|&s| s.into()).collect(),
            curvalue: skill_value,
            ..Default::default()
        }),
    );

    y += SMALLCHAR_HEIGHT;
    let (team_flags, team_names): (u32, &[&str]) = if gametype >= GT_TEAM {
        (QMF_PULSEIFFOCUS | QMF_SMALLFONT, &TEAM_NAMES2)
    } else {
        (QMF_GRAYED, &TEAM_NAMES1)
    };
    let team = MenuItem::new(
        MenuCommon { flags: team_flags, x: 320, y, name: Some("Team: ".into()), id: ID_TEAM, ..Default::default() },
        ItemKind::SpinControl(MenuList { itemnames: team_names.iter().map(|&s| s.into()).collect(), ..Default::default() }),
    );

    let button = |name: &str, focuspic: &str, id, callback: ItemCallback, x| {
        MenuItem::new(
            MenuCommon {
                name: Some(name.into()),
                flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
                id,
                callback: Some(callback),
                x,
                y: 256 + 128 - 64,
                ..Default::default()
            },
            ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(focuspic.into()), ..Default::default() }),
        )
    };
    let go = button(ART_FIGHT0, ART_FIGHT1, ID_GO, ui_add_bots_menu_fight_event, 320 + 128 - 128);
    let back = button(ART_BACK0, ART_BACK1, ID_BACK, ui_add_bots_menu_back_event, 320 - 128);

    ui.addbots.base_bot_num = 0;
    ui.addbots.selected_bot_num = 0;

    let m = &mut ui.menus[MenuId::AddBots];
    m.add_item(imp, background)?;
    m.add_item(imp, banner)?;
    m.add_item(imp, arrows)?;
    m.add_item(imp, up)?;
    m.add_item(imp, down)?;
    for bot in bots {
        let idx = m.add_item(imp, bot)?;
        ui.addbots.bots.push(idx);
    }
    ui.addbots.skill = m.add_item(imp, skill)?;
    ui.addbots.team = m.add_item(imp, team)?;
    m.add_item(imp, go)?;
    m.add_item(imp, back)?;

    set_bot_color(ui, 0, COLOR_WHITE);
    ui_add_bots_menu_get_sorted_bot_nums(ui, imp);
    ui_add_bots_menu_set_bot_names(ui, imp);
    Ok(())
}

/// `UI_AddBots_Cache`.
pub fn ui_add_bots_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    for name in [ART_BACK0, ART_BACK1, ART_FIGHT0, ART_FIGHT1, ART_BACKGROUND, ART_ARROWS, ART_ARROWUP, ART_ARROWDOWN] {
        imp.r_register_shader_no_mip(name)?;
    }
    Ok(())
}

/// `UI_AddBotsMenu`.
pub fn ui_add_bots_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui_add_bots_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::AddBots)
}
