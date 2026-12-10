//! Port of `code/q3_ui/ui_credits.c`: the two credit pages shown on exit.

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;

use crate::UiImport;
use crate::atoms::ui_push_menu;
use crate::local::keys::K_CHAR_FLAG;
use crate::local::*;

/// `s_credits.frame` selects the credits page.
#[derive(Debug, Clone, Default)]
pub struct State {
    frame: i32,
}

/// `UI_CreditMenu_Key`.
/// ioq3 fix: advance to the contributor credits before quitting.
fn ui_credit_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, key: i32) -> Q3Result<SfxHandle> {
    if key & K_CHAR_FLAG != 0 {
        return Ok(0);
    }

    ui.credits.frame += 1;
    if ui.credits.frame == 1 {
        ui.menus[MenuId::Credits].draw = Some(ui_credit_menu_draw_ioq3);
    } else {
        imp.cmd_execute_text(ExecWhen::Append, "quit\n");
    }
    Ok(0)
}

/// `UI_CreditMenu_Draw_ioq3`.
/// ioq3 fix: show the second page of contributors.
fn ui_credit_menu_draw_ioq3(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let names = [
        "Tim Angus",
        "James Canete",
        "Vincent Cojot",
        "Ryan C. Gordon",
        "Aaron Gyes",
        "Zack Middleton",
        "Ludwig Nussel",
        "Julian Priestley",
        "Scirocco Six",
        "Thilo Schulz",
        "Zachary J. Slater",
        "Tony J. White",
        "...and many, many others!",
    ];
    let step = 1.42 * PROP_HEIGHT as f64 * PROP_SMALL_SIZE_SCALE as f64;
    let mut y = ((480.0 - (names.len() + 1) as f64 * step) / 2.0) as i32;
    let style = UI_CENTER | UI_SMALLFONT;
    for text in std::iter::once("ioquake3 contributors:").chain(names) {
        ui.uis.draw_proportional_string(imp, 320, y, text, style, COLOR_WHITE);
        y = (y as f64 + step) as i32;
    }
    ui.uis
        .draw_string(imp, 320, 459, "https://www.ioquake3.org/", style, COLOR_RED);
    Ok(())
}

/// The credit sections: (heading, lines).
const SECTIONS: [(&str, &[&str]); 9] = [
    ("Programming", &["John Carmack, Robert A. Duffy, Jim Dose'"]),
    (
        "Art",
        &[
            "Adrian Carmack, Kevin Cloud,",
            "Kenneth Scott, Seneca Menard, Fred Nilsson",
        ],
    ),
    ("Game Designer", &["Graeme Devine"]),
    ("Level Design", &["Tim Willits, Christian Antkow, Paul Jaquays"]),
    ("CEO", &["Todd Hollenshead"]),
    ("Director of Business Development", &["Marty Stratton"]),
    ("Biz Assist and id Mom", &["Donna Jackson"]),
    ("Development Assistance", &["Eric Webb"]),
    ("", &[]),
];

/// `UI_CreditMenu_Draw`.
fn ui_credit_menu_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let uis = &ui.uis;
    let style = UI_CENTER | UI_SMALLFONT;
    // `y += f * PROP_HEIGHT * PROP_SMALL_SIZE_SCALE` on an int y
    let advance = |y: i32, f: f32| (y as f32 + f * PROP_HEIGHT as f32 * PROP_SMALL_SIZE_SCALE) as i32;

    let mut y = 12;
    uis.draw_proportional_string(imp, 320, y, "id Software is:", style, COLOR_WHITE);

    for (heading, lines) in SECTIONS.iter().filter(|(h, _)| !h.is_empty()) {
        y = advance(y, 1.42);
        uis.draw_proportional_string(imp, 320, y, heading, style, COLOR_WHITE);
        for line in lines.iter() {
            y = advance(y, 1.0);
            uis.draw_proportional_string(imp, 320, y, line, style, COLOR_WHITE);
        }
    }

    y = advance(y, 1.35);
    // on other game data the order line doesn't apply
    if crate::menu::base_game_name(imp).is_none() {
        uis.draw_string(
            imp,
            320,
            y,
            "To order: 1-800-idgames     www.quake3arena.com     www.idsoftware.com",
            style,
            COLOR_RED,
        );
    }
    y += SMALLCHAR_HEIGHT;
    let copyright = crate::menu::copyright_line(imp);
    uis.draw_string(imp, 320, y, &copyright, style, COLOR_RED);
    Ok(())
}

/// `UI_CreditMenu`.
pub fn ui_credit_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.credits.frame = 0;
    let m = &mut ui.menus[MenuId::Credits];
    *m = Menu::default();
    m.draw = Some(ui_credit_menu_draw);
    m.key = Some(ui_credit_menu_key);
    m.fullscreen = true;
    ui_push_menu(ui, imp, MenuId::Credits)
}
