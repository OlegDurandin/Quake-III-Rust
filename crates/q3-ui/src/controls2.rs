//! Port of `code/q3_ui/ui_controls2.c`: the CONTROLS menu (key bindings
//! in four sections, the mouse / joystick / run options, and the player
//! model acting out the focused binding).
//!
//! `g_bindings` and `g_configcvars` are static in C (they survive the
//! menu's memset); here they are [`State::bindings`] / [`State::configcvars`],
//! which [`controls_menu_init`] doesn't reset either.
//!
//! The ioq3 "toggle menu" binding (`togglemenu` on escape) isn't adopted:
//! the retail client keeps escape hard-wired to the menu (the command
//! itself exists, `Con_ToggleMenu_f`).

use q3_bg::items::BG_ITEMLIST;
use q3_bg::*;
use q3_common::error::Q3Result;
use q3_shared::math::{Vec3, PITCH, YAW};
use q3_shared::strings::{clean_str, eq_nocase};
use q3_shared::ExecWhen;

use crate::atoms::{ui_clamp_cvar, ui_cvar_variable_string, ui_pop_menu, ui_push_menu};
use crate::local::keys::*;
use crate::local::*;
use crate::players::{self, PlayerInfo};
use crate::{qmenu, UiImport};

const ART_BACK0: &str = "menu/art/back_0";
const ART_BACK1: &str = "menu/art/back_1";
const ART_FRAMEL: &str = "menu/art/frame2_l";
const ART_FRAMER: &str = "menu/art/frame1_r";

/// `bind_t`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub command: &'static str,
    pub label: &'static str,
    pub id: i32,
    pub anim: i32,
    pub defaultbind1: i32,
    pub defaultbind2: i32,
    pub bind1: i32,
    pub bind2: i32,
}

/// `configcvar_t`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigCvar {
    pub name: &'static str,
    pub defaultvalue: f32,
    pub value: f32,
}

// control sections
const C_MOVEMENT: i32 = 0;
const C_LOOKING: i32 = 1;
const C_WEAPONS: i32 = 2;
const C_MISC: i32 = 3;
const C_MAX: usize = 4;

const ID_MOVEMENT: i32 = 100;
const ID_LOOKING: i32 = 101;
const ID_WEAPONS: i32 = 102;
const ID_MISC: i32 = 103;
const ID_DEFAULTS: i32 = 104;
const ID_BACK: i32 = 105;
const ID_SAVEANDEXIT: i32 = 106;
const ID_EXIT: i32 = 107;

// bindable actions
const ID_SHOWSCORES: i32 = 0;
const ID_USEITEM: i32 = 1;
const ID_SPEED: i32 = 2;
const ID_FORWARD: i32 = 3;
const ID_BACKPEDAL: i32 = 4;
const ID_MOVELEFT: i32 = 5;
const ID_MOVERIGHT: i32 = 6;
const ID_MOVEUP: i32 = 7;
const ID_MOVEDOWN: i32 = 8;
const ID_LEFT: i32 = 9;
const ID_RIGHT: i32 = 10;
const ID_STRAFE: i32 = 11;
const ID_LOOKUP: i32 = 12;
const ID_LOOKDOWN: i32 = 13;
const ID_MOUSELOOK: i32 = 14;
const ID_CENTERVIEW: i32 = 15;
const ID_ZOOMVIEW: i32 = 16;
const ID_WEAPON1: i32 = 17;
const ID_WEAPON2: i32 = 18;
const ID_WEAPON3: i32 = 19;
const ID_WEAPON4: i32 = 20;
const ID_WEAPON5: i32 = 21;
const ID_WEAPON6: i32 = 22;
const ID_WEAPON7: i32 = 23;
const ID_WEAPON8: i32 = 24;
const ID_WEAPON9: i32 = 25;
const ID_ATTACK: i32 = 26;
const ID_WEAPPREV: i32 = 27;
const ID_WEAPNEXT: i32 = 28;
const ID_GESTURE: i32 = 29;
const ID_CHAT: i32 = 30;
const ID_CHAT2: i32 = 31;
const ID_CHAT3: i32 = 32;
const ID_CHAT4: i32 = 33;

// all others
const ID_FREELOOK: i32 = 34;
const ID_INVERTMOUSE: i32 = 35;
const ID_ALWAYSRUN: i32 = 36;
const ID_AUTOSWITCH: i32 = 37;
const ID_MOUSESPEED: i32 = 38;
const ID_JOYENABLE: i32 = 39;
const ID_JOYTHRESHOLD: i32 = 40;
const ID_SMOOTHMOUSE: i32 = 41;

/// The number of control ids (`ID_SHOWSCORES` .. `ID_SMOOTHMOUSE`).
const NUM_CONTROL_IDS: usize = 42;

const ANIM_IDLE: i32 = 0;
const ANIM_RUN: i32 = 1;
const ANIM_WALK: i32 = 2;
const ANIM_BACK: i32 = 3;
const ANIM_JUMP: i32 = 4;
const ANIM_CROUCH: i32 = 5;
const ANIM_STEPLEFT: i32 = 6;
const ANIM_STEPRIGHT: i32 = 7;
const ANIM_TURNLEFT: i32 = 8;
const ANIM_TURNRIGHT: i32 = 9;
const ANIM_LOOKUP: i32 = 10;
const ANIM_LOOKDOWN: i32 = 11;
const ANIM_WEAPON1: i32 = 12;
const ANIM_WEAPON2: i32 = 13;
const ANIM_WEAPON3: i32 = 14;
const ANIM_WEAPON4: i32 = 15;
const ANIM_WEAPON5: i32 = 16;
const ANIM_WEAPON6: i32 = 17;
const ANIM_WEAPON7: i32 = 18;
const ANIM_WEAPON8: i32 = 19;
const ANIM_WEAPON9: i32 = 20;
const ANIM_WEAPON10: i32 = 21;
const ANIM_ATTACK: i32 = 22;
const ANIM_GESTURE: i32 = 23;
const ANIM_DIE: i32 = 24;
const ANIM_CHAT: i32 = 25;

/// `controls_binding_color`.
const CONTROLS_BINDING_COLOR: [f32; 4] = [1.00, 0.43, 0.00, 1.00];

/// `{command, label, id, anim, defaultbind1}` of `g_bindings` (the other
/// fields start at -1).
#[rustfmt::skip]
const G_BINDINGS: [(&str, &str, i32, i32, i32); 34] = [
    ("+scores",       "show scores",      ID_SHOWSCORES, ANIM_IDLE,      K_TAB),
    ("+button2",      "use item",         ID_USEITEM,    ANIM_IDLE,      K_ENTER),
    ("+speed",        "run / walk",       ID_SPEED,      ANIM_RUN,       K_SHIFT),
    ("+forward",      "walk forward",     ID_FORWARD,    ANIM_WALK,      K_UPARROW),
    ("+back",         "backpedal",        ID_BACKPEDAL,  ANIM_BACK,      K_DOWNARROW),
    ("+moveleft",     "step left",        ID_MOVELEFT,   ANIM_STEPLEFT,  ',' as i32),
    ("+moveright",    "step right",       ID_MOVERIGHT,  ANIM_STEPRIGHT, '.' as i32),
    ("+moveup",       "up / jump",        ID_MOVEUP,     ANIM_JUMP,      K_SPACE),
    ("+movedown",     "down / crouch",    ID_MOVEDOWN,   ANIM_CROUCH,    'c' as i32),
    ("+left",         "turn left",        ID_LEFT,       ANIM_TURNLEFT,  K_LEFTARROW),
    ("+right",        "turn right",       ID_RIGHT,      ANIM_TURNRIGHT, K_RIGHTARROW),
    ("+strafe",       "sidestep / turn",  ID_STRAFE,     ANIM_IDLE,      K_ALT),
    ("+lookup",       "look up",          ID_LOOKUP,     ANIM_LOOKUP,    K_PGDN),
    ("+lookdown",     "look down",        ID_LOOKDOWN,   ANIM_LOOKDOWN,  K_DEL),
    ("+mlook",        "mouse look",       ID_MOUSELOOK,  ANIM_IDLE,      '/' as i32),
    ("centerview",    "center view",      ID_CENTERVIEW, ANIM_IDLE,      K_END),
    ("+zoom",         "zoom view",        ID_ZOOMVIEW,   ANIM_IDLE,      -1),
    ("weapon 1",      "gauntlet",         ID_WEAPON1,    ANIM_WEAPON1,   '1' as i32),
    ("weapon 2",      "machinegun",       ID_WEAPON2,    ANIM_WEAPON2,   '2' as i32),
    ("weapon 3",      "shotgun",          ID_WEAPON3,    ANIM_WEAPON3,   '3' as i32),
    ("weapon 4",      "grenade launcher", ID_WEAPON4,    ANIM_WEAPON4,   '4' as i32),
    ("weapon 5",      "rocket launcher",  ID_WEAPON5,    ANIM_WEAPON5,   '5' as i32),
    ("weapon 6",      "lightning",        ID_WEAPON6,    ANIM_WEAPON6,   '6' as i32),
    ("weapon 7",      "railgun",          ID_WEAPON7,    ANIM_WEAPON7,   '7' as i32),
    ("weapon 8",      "plasma gun",       ID_WEAPON8,    ANIM_WEAPON8,   '8' as i32),
    ("weapon 9",      "BFG",              ID_WEAPON9,    ANIM_WEAPON9,   '9' as i32),
    ("+attack",       "attack",           ID_ATTACK,     ANIM_ATTACK,    K_CTRL),
    ("weapprev",      "prev weapon",      ID_WEAPPREV,   ANIM_IDLE,      '[' as i32),
    ("weapnext",      "next weapon",      ID_WEAPNEXT,   ANIM_IDLE,      ']' as i32),
    ("+button3",      "gesture",          ID_GESTURE,    ANIM_GESTURE,   K_MOUSE3),
    ("messagemode",   "chat",             ID_CHAT,       ANIM_CHAT,      't' as i32),
    ("messagemode2",  "chat - team",      ID_CHAT2,      ANIM_CHAT,      -1),
    ("messagemode3",  "chat - target",    ID_CHAT3,      ANIM_CHAT,      -1),
    ("messagemode4",  "chat - attacker",  ID_CHAT4,      ANIM_CHAT,      -1),
];

/// The names of `g_configcvars`.
const G_CONFIGCVARS: [&str; 8] =
    ["cl_run", "m_pitch", "cg_autoswitch", "sensitivity", "in_joystick", "joy_threshold", "m_filter", "cl_freelook"];

/// `g_movement_controls` (by control id).
const G_MOVEMENT_CONTROLS: [i32; 11] = [
    ID_ALWAYSRUN,
    ID_SPEED,
    ID_FORWARD,
    ID_BACKPEDAL,
    ID_MOVELEFT,
    ID_MOVERIGHT,
    ID_MOVEUP,
    ID_MOVEDOWN,
    ID_LEFT,
    ID_RIGHT,
    ID_STRAFE,
];

/// `g_weapons_controls`.
const G_WEAPONS_CONTROLS: [i32; 13] = [
    ID_ATTACK,
    ID_WEAPNEXT,
    ID_WEAPPREV,
    ID_AUTOSWITCH,
    ID_WEAPON1,
    ID_WEAPON2,
    ID_WEAPON3,
    ID_WEAPON4,
    ID_WEAPON5,
    ID_WEAPON6,
    ID_WEAPON7,
    ID_WEAPON8,
    ID_WEAPON9,
];

/// `g_looking_controls`.
const G_LOOKING_CONTROLS: [i32; 11] = [
    ID_MOUSESPEED,
    ID_SMOOTHMOUSE,
    ID_INVERTMOUSE,
    ID_LOOKUP,
    ID_LOOKDOWN,
    ID_MOUSELOOK,
    ID_FREELOOK,
    ID_CENTERVIEW,
    ID_ZOOMVIEW,
    ID_JOYENABLE,
    ID_JOYTHRESHOLD,
];

/// `g_misc_controls`.
const G_MISC_CONTROLS: [i32; 7] = [ID_SHOWSCORES, ID_USEITEM, ID_GESTURE, ID_CHAT, ID_CHAT2, ID_CHAT3, ID_CHAT4];

/// `g_controls`.
const G_CONTROLS: [&[i32]; C_MAX] = [&G_MOVEMENT_CONTROLS, &G_LOOKING_CONTROLS, &G_WEAPONS_CONTROLS, &G_MISC_CONTROLS];

/// The order the controls are added to the menu (`Menu_AddItem` from
/// `sensitivity` to `chat4`), by control id.
const CONTROLS_ADD_ORDER: [i32; 42] = [
    ID_MOUSESPEED,
    ID_SMOOTHMOUSE,
    ID_INVERTMOUSE,
    ID_LOOKUP,
    ID_LOOKDOWN,
    ID_MOUSELOOK,
    ID_FREELOOK,
    ID_CENTERVIEW,
    ID_ZOOMVIEW,
    ID_JOYENABLE,
    ID_JOYTHRESHOLD,
    ID_ALWAYSRUN,
    ID_SPEED,
    ID_FORWARD,
    ID_BACKPEDAL,
    ID_MOVELEFT,
    ID_MOVERIGHT,
    ID_MOVEUP,
    ID_MOVEDOWN,
    ID_LEFT,
    ID_RIGHT,
    ID_STRAFE,
    ID_ATTACK,
    ID_WEAPNEXT,
    ID_WEAPPREV,
    ID_AUTOSWITCH,
    ID_WEAPON1,
    ID_WEAPON2,
    ID_WEAPON3,
    ID_WEAPON4,
    ID_WEAPON5,
    ID_WEAPON6,
    ID_WEAPON7,
    ID_WEAPON8,
    ID_WEAPON9,
    ID_SHOWSCORES,
    ID_USEITEM,
    ID_GESTURE,
    ID_CHAT,
    ID_CHAT2,
    ID_CHAT3,
    ID_CHAT4,
];

/// The globals of ui_controls2.c: the non-menu fields of `s_controls`
/// (and the indices of its items), `g_bindings` and `g_configcvars`.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `g_bindings` (without the NULL terminator).
    pub bindings: Vec<Bind>,
    /// `g_configcvars` (without the NULL terminator).
    pub configcvars: Vec<ConfigCvar>,

    pub playerinfo: PlayerInfo,
    pub changesmade: bool,
    pub section: i32,
    pub waitingforkey: bool,
    /// `playerModel`.
    pub player_model: String,
    pub player_viewangles: Vec3,
    pub player_moveangles: Vec3,
    pub player_legs: i32,
    pub player_torso: i32,
    /// [`WP_NUM_WEAPONS`] for "keep the weapon" (ioq3; -1 in the
    /// original).
    pub player_weapon: i32,
    pub player_chat: bool,

    /// The menu index of each control (`walkforward`, `freelook`, ...) by
    /// its id.
    pub controls: Vec<usize>,
    pub movement: usize,
    pub looking: usize,
    pub weapons: usize,
    pub misc: usize,
    pub name: usize,
}

/// The menu (`s_controls.menu`).
fn cmenu(ui: &mut Ui) -> &mut Menu {
    &mut ui.menus[MenuId::Controls]
}

/// The item of control `id`.
fn control(ui: &mut Ui, id: i32) -> &mut MenuItem {
    let i = ui.controls2.controls[id as usize];
    &mut ui.menus[MenuId::Controls].items[i]
}

/// The initial `g_bindings`.
fn default_bindings() -> Vec<Bind> {
    G_BINDINGS
        .iter()
        .map(|&(command, label, id, anim, defaultbind1)| Bind {
            command,
            label,
            id,
            anim,
            defaultbind1,
            defaultbind2: -1,
            bind1: -1,
            bind2: -1,
        })
        .collect()
}

/// `Controls_InitCvars`.
fn controls_init_cvars(ui: &mut Ui, imp: &mut dyn UiImport) {
    if ui.controls2.configcvars.is_empty() {
        ui.controls2.configcvars =
            G_CONFIGCVARS.iter().map(|&name| ConfigCvar { name, defaultvalue: 0.0, value: 0.0 }).collect();
    }

    for cvarptr in &mut ui.controls2.configcvars {
        // get current value
        cvarptr.value = imp.cvar_variable_value(cvarptr.name);

        // get default value
        imp.cvar_reset(cvarptr.name);
        cvarptr.defaultvalue = imp.cvar_variable_value(cvarptr.name);

        // restore current value
        imp.cvar_set_value(cvarptr.name, cvarptr.value);
    }
}

/// `Controls_GetCvarDefault`.
fn controls_get_cvar_default(ui: &Ui, name: &str) -> f32 {
    ui.controls2.configcvars.iter().find(|c| c.name == name).map_or(0.0, |c| c.defaultvalue)
}

/// `Controls_GetCvarValue`.
fn controls_get_cvar_value(ui: &Ui, name: &str) -> f32 {
    ui.controls2.configcvars.iter().find(|c| c.name == name).map_or(0.0, |c| c.value)
}

/// `Controls_UpdateModel`.
fn controls_update_model(ui: &mut Ui, imp: &mut dyn UiImport, anim: i32) -> Q3Result<()> {
    let s = &mut ui.controls2;
    s.player_viewangles = Vec3::ZERO;
    s.player_moveangles = Vec3::ZERO;
    s.player_viewangles[YAW] = 180.0 - 30.0;
    s.player_moveangles[YAW] = s.player_viewangles[YAW];
    s.player_legs = LEGS_IDLE;
    s.player_torso = TORSO_STAND;
    s.player_weapon = WP_NUM_WEAPONS;
    s.player_chat = false;

    match anim {
        ANIM_RUN => s.player_legs = LEGS_RUN,
        ANIM_WALK => s.player_legs = LEGS_WALK,
        ANIM_BACK => s.player_legs = LEGS_BACK,
        ANIM_JUMP => s.player_legs = LEGS_JUMP,
        ANIM_CROUCH => s.player_legs = LEGS_IDLECR,
        ANIM_TURNLEFT => s.player_viewangles[YAW] += 90.0,
        ANIM_TURNRIGHT => s.player_viewangles[YAW] -= 90.0,
        ANIM_STEPLEFT => {
            s.player_legs = LEGS_WALK;
            s.player_moveangles[YAW] = s.player_viewangles[YAW] + 90.0;
        }
        ANIM_STEPRIGHT => {
            s.player_legs = LEGS_WALK;
            s.player_moveangles[YAW] = s.player_viewangles[YAW] - 90.0;
        }
        ANIM_LOOKUP => s.player_viewangles[PITCH] = -45.0,
        ANIM_LOOKDOWN => s.player_viewangles[PITCH] = 45.0,
        ANIM_WEAPON1 => s.player_weapon = WP_GAUNTLET,
        ANIM_WEAPON2 => s.player_weapon = WP_MACHINEGUN,
        ANIM_WEAPON3 => s.player_weapon = WP_SHOTGUN,
        ANIM_WEAPON4 => s.player_weapon = WP_GRENADE_LAUNCHER,
        ANIM_WEAPON5 => s.player_weapon = WP_ROCKET_LAUNCHER,
        ANIM_WEAPON6 => s.player_weapon = WP_LIGHTNING,
        ANIM_WEAPON7 => s.player_weapon = WP_RAILGUN,
        ANIM_WEAPON8 => s.player_weapon = WP_PLASMAGUN,
        ANIM_WEAPON9 => s.player_weapon = WP_BFG,
        ANIM_WEAPON10 => s.player_weapon = WP_GRAPPLING_HOOK,
        ANIM_ATTACK => s.player_torso = TORSO_ATTACK,
        ANIM_GESTURE => s.player_torso = TORSO_GESTURE,
        ANIM_DIE => {
            s.player_legs = BOTH_DEATH1;
            s.player_torso = BOTH_DEATH1;
            s.player_weapon = WP_NONE;
        }
        ANIM_CHAT => s.player_chat = true,
        _ => {}
    }

    players::ui_player_info_set_info(
        &mut ui.players,
        imp,
        &mut s.playerinfo,
        s.player_legs,
        s.player_torso,
        s.player_viewangles,
        s.player_moveangles,
        s.player_weapon,
        s.player_chat,
    )
}

/// `Controls_Update`.
fn controls_update(ui: &mut Ui) {
    // disable all controls in all groups
    for controls in G_CONTROLS {
        for &id in controls {
            control(ui, id).generic.flags |= QMF_HIDDEN | QMF_INACTIVE;
        }
    }

    let controls = G_CONTROLS[ui.controls2.section as usize];

    // enable controls in active group (and count number of items for vertical centering)
    for &id in controls {
        control(ui, id).generic.flags &= !(QMF_GRAYED | QMF_HIDDEN | QMF_INACTIVE);
    }
    let j = controls.len() as i32;

    // position controls
    let mut y = (SCREEN_HEIGHT - j * SMALLCHAR_HEIGHT) / 2;
    for &id in controls {
        let g = &mut control(ui, id).generic;
        g.x = 320;
        g.y = y;
        g.left = 320 - 19 * SMALLCHAR_WIDTH;
        g.right = 320 + 21 * SMALLCHAR_WIDTH;
        g.top = y;
        g.bottom = y + SMALLCHAR_HEIGHT;
        y += SMALLCHAR_HEIGHT;
    }

    let s = &ui.controls2;
    let (looking, movement, weapons, misc, name) = (s.looking, s.movement, s.weapons, s.misc, s.name);
    let waitingforkey = s.waitingforkey;
    let m = cmenu(ui);

    if waitingforkey {
        // disable everybody
        for it in &mut m.items {
            it.generic.flags |= QMF_GRAYED;
        }

        // enable action item
        if let Some(c) = m.item_at_cursor() {
            m.items[c].generic.flags &= !QMF_GRAYED;
        }

        // don't gray out player's name
        m.items[name].generic.flags &= !QMF_GRAYED;

        return;
    }

    // enable everybody
    for it in &mut m.items {
        it.generic.flags &= !QMF_GRAYED;
    }

    // makes sure flags are right on the group selection controls
    for i in [looking, movement, weapons, misc] {
        m.items[i].generic.flags &= !(QMF_GRAYED | QMF_HIGHLIGHT | QMF_HIGHLIGHT_IF_FOCUS);
    }

    for i in [looking, movement, weapons, misc] {
        m.items[i].generic.flags |= QMF_PULSEIFFOCUS;
    }

    // set buttons
    let button = match ui.controls2.section {
        C_MOVEMENT => Some(movement),
        C_LOOKING => Some(looking),
        C_WEAPONS => Some(weapons),
        C_MISC => Some(misc),
        _ => None,
    };
    if let Some(i) = button {
        let g = &mut cmenu(ui).items[i].generic;
        g.flags &= !QMF_PULSEIFFOCUS;
        g.flags |= QMF_HIGHLIGHT | QMF_HIGHLIGHT_IF_FOCUS;
    }
}

/// `Controls_DrawKeyBinding`.
fn controls_draw_key_binding(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    let m = &ui.menus[r.menu];
    let a = &m.items[r.index];

    let x = a.generic.x;
    let y = a.generic.y;

    let c = m.item_at_cursor() == Some(r.index);

    let Some(binding) = ui.controls2.bindings.get(a.generic.id as usize) else { return Ok(()) };
    let b1 = binding.bind1;
    let name = if b1 == -1 {
        "???".to_owned()
    } else {
        let mut name = imp.key_keynum_to_string(b1).to_ascii_uppercase();

        let b2 = binding.bind2;
        if b2 != -1 {
            let name2 = imp.key_keynum_to_string(b2).to_ascii_uppercase();

            name.push_str(" or ");
            name.push_str(&name2);
        }
        name
    };

    let uis = &ui.uis;
    let label = binding.label;
    if c {
        let g = &a.generic;
        uis.fill_rect(
            imp,
            g.left as f32,
            g.top as f32,
            (g.right - g.left + 1) as f32,
            (g.bottom - g.top + 1) as f32,
            LISTBAR_COLOR,
        );

        uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, label, UI_RIGHT | UI_SMALLFONT, TEXT_COLOR_HIGHLIGHT);
        uis.draw_string(imp, x + SMALLCHAR_WIDTH, y, &name, UI_LEFT | UI_SMALLFONT | UI_PULSE, TEXT_COLOR_HIGHLIGHT);

        let (cx, sh) = ((SCREEN_WIDTH as f64 * 0.50) as i32, SCREEN_HEIGHT as f64);
        if ui.controls2.waitingforkey {
            uis.draw_char(imp, x, y, '=' as i32, UI_CENTER | UI_BLINK | UI_SMALLFONT, TEXT_COLOR_HIGHLIGHT);
            uis.draw_string(
                imp,
                cx,
                (sh * 0.80) as i32,
                "Waiting for new key ... ESCAPE to cancel",
                UI_SMALLFONT | UI_CENTER | UI_PULSE,
                COLOR_WHITE,
            );
        } else {
            uis.draw_char(imp, x, y, 13, UI_CENTER | UI_BLINK | UI_SMALLFONT, TEXT_COLOR_HIGHLIGHT);
            uis.draw_string(imp, cx, (sh * 0.78) as i32, "Press ENTER or CLICK to change", UI_SMALLFONT | UI_CENTER, COLOR_WHITE);
            uis.draw_string(imp, cx, (sh * 0.82) as i32, "Press BACKSPACE to clear", UI_SMALLFONT | UI_CENTER, COLOR_WHITE);
        }
    } else if a.generic.flags & QMF_GRAYED != 0 {
        uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, label, UI_RIGHT | UI_SMALLFONT, TEXT_COLOR_DISABLED);
        uis.draw_string(imp, x + SMALLCHAR_WIDTH, y, &name, UI_LEFT | UI_SMALLFONT, TEXT_COLOR_DISABLED);
    } else {
        uis.draw_string(imp, x - SMALLCHAR_WIDTH, y, label, UI_RIGHT | UI_SMALLFONT, CONTROLS_BINDING_COLOR);
        uis.draw_string(imp, x + SMALLCHAR_WIDTH, y, &name, UI_LEFT | UI_SMALLFONT, CONTROLS_BINDING_COLOR);
    }
    Ok(())
}

/// `Controls_StatusBar`.
fn controls_status_bar(ui: &mut Ui, imp: &mut dyn UiImport, _r: ItemRef) -> Q3Result<()> {
    let (x, y) = ((SCREEN_WIDTH as f64 * 0.50) as i32, (SCREEN_HEIGHT as f64 * 0.80) as i32);
    ui.uis.draw_string(imp, x, y, "Use Arrow Keys or CLICK to change", UI_SMALLFONT | UI_CENTER, COLOR_WHITE);
    Ok(())
}

/// `Controls_DrawPlayer`.
fn controls_draw_player(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef) -> Q3Result<()> {
    // trap_Cvar_VariableStringBuffer( "model", buf, MAX_QPATH )
    let buf: String = imp.cvar_variable_string("model").chars().take(q3_shared::MAX_QPATH - 1).collect();
    if buf != ui.controls2.player_model {
        players::ui_player_info_set_model(imp, &mut ui.controls2.playerinfo, &buf)?;
        ui.controls2.player_model = buf.chars().take(63).collect();
        controls_update_model(ui, imp, ANIM_IDLE)?;
    }

    let b = &ui.menus[r];
    let (x, y) = (b.generic.x as f32, b.generic.y as f32);
    let (w, h) = (b.bitmap().width as f32, b.bitmap().height as f32);
    let Ui { uis, players, controls2, .. } = ui;
    players::ui_draw_player(uis, players, imp, x, y, w, h, &mut controls2.playerinfo, uis.realtime / 2)
}

/// `Controls_GetKeyAssignment`: the first two keys bound to `command`
/// (-1 for none).
fn controls_get_key_assignment(imp: &mut dyn UiImport, command: &str) -> [i32; 2] {
    let mut twokeys = [-1, -1];
    let mut count = 0;

    for j in 0..256 {
        // trap_Key_GetBindingBuf( j, b, 256 )
        let b: String = imp.key_get_binding(j).chars().take(255).collect();
        if b.is_empty() {
            continue;
        }
        if eq_nocase(&b, command) {
            twokeys[count] = j;
            count += 1;
            if count == 2 {
                break;
            }
        }
    }
    twokeys
}

/// `Controls_GetConfig`.
fn controls_get_config(ui: &mut Ui, imp: &mut dyn UiImport) {
    // put the bindings into a local store
    // iterate each command, get its numeric binding
    for bindptr in &mut ui.controls2.bindings {
        let twokeys = controls_get_key_assignment(imp, bindptr.command);

        bindptr.bind1 = twokeys[0];
        bindptr.bind2 = twokeys[1];
    }

    let invertmouse = (controls_get_cvar_value(ui, "m_pitch") < 0.0) as i32;
    let smoothmouse = ui_clamp_cvar(0.0, 1.0, controls_get_cvar_value(ui, "m_filter")) as i32;
    let alwaysrun = ui_clamp_cvar(0.0, 1.0, controls_get_cvar_value(ui, "cl_run")) as i32;
    let autoswitch = ui_clamp_cvar(0.0, 1.0, controls_get_cvar_value(ui, "cg_autoswitch")) as i32;
    let sensitivity = ui_clamp_cvar(2.0, 30.0, controls_get_cvar_value(ui, "sensitivity"));
    let joyenable = ui_clamp_cvar(0.0, 1.0, controls_get_cvar_value(ui, "in_joystick")) as i32;
    let joythreshold = ui_clamp_cvar(0.05, 0.75, controls_get_cvar_value(ui, "joy_threshold"));
    let freelook = ui_clamp_cvar(0.0, 1.0, controls_get_cvar_value(ui, "cl_freelook")) as i32;

    control(ui, ID_INVERTMOUSE).radio_mut().curvalue = invertmouse;
    control(ui, ID_SMOOTHMOUSE).radio_mut().curvalue = smoothmouse;
    control(ui, ID_ALWAYSRUN).radio_mut().curvalue = alwaysrun;
    control(ui, ID_AUTOSWITCH).radio_mut().curvalue = autoswitch;
    control(ui, ID_MOUSESPEED).slider_mut().curvalue = sensitivity;
    control(ui, ID_JOYENABLE).radio_mut().curvalue = joyenable;
    control(ui, ID_JOYTHRESHOLD).slider_mut().curvalue = joythreshold;
    control(ui, ID_FREELOOK).radio_mut().curvalue = freelook;
}

/// `Controls_SetConfig`.
fn controls_set_config(ui: &mut Ui, imp: &mut dyn UiImport) {
    // set the bindings from the local store
    // iterate each command, get its numeric binding
    for bindptr in &ui.controls2.bindings {
        if bindptr.bind1 != -1 {
            imp.key_set_binding(bindptr.bind1, bindptr.command);

            if bindptr.bind2 != -1 {
                imp.key_set_binding(bindptr.bind2, bindptr.command);
            }
        }
    }

    if control(ui, ID_INVERTMOUSE).radio().curvalue != 0 {
        let v = -imp.cvar_variable_value("m_pitch").abs();
        imp.cvar_set_value("m_pitch", v);
    } else {
        let v = imp.cvar_variable_value("m_pitch").abs();
        imp.cvar_set_value("m_pitch", v);
    }

    imp.cvar_set_value("m_filter", control(ui, ID_SMOOTHMOUSE).radio().curvalue as f32);
    imp.cvar_set_value("cl_run", control(ui, ID_ALWAYSRUN).radio().curvalue as f32);
    imp.cvar_set_value("cg_autoswitch", control(ui, ID_AUTOSWITCH).radio().curvalue as f32);
    imp.cvar_set_value("sensitivity", control(ui, ID_MOUSESPEED).slider().curvalue);
    imp.cvar_set_value("in_joystick", control(ui, ID_JOYENABLE).radio().curvalue as f32);
    imp.cvar_set_value("joy_threshold", control(ui, ID_JOYTHRESHOLD).slider().curvalue);
    imp.cvar_set_value("cl_freelook", control(ui, ID_FREELOOK).radio().curvalue as f32);
    imp.cmd_execute_text(ExecWhen::Append, "in_restart\n");
}

/// `Controls_SetDefaults`.
fn controls_set_defaults(ui: &mut Ui) {
    // set the bindings from the local store
    // iterate each command, set its default binding
    for bindptr in &mut ui.controls2.bindings {
        bindptr.bind1 = bindptr.defaultbind1;
        bindptr.bind2 = bindptr.defaultbind2;
    }

    let invertmouse = (controls_get_cvar_default(ui, "m_pitch") < 0.0) as i32;
    let smoothmouse = controls_get_cvar_default(ui, "m_filter") as i32;
    let alwaysrun = controls_get_cvar_default(ui, "cl_run") as i32;
    let autoswitch = controls_get_cvar_default(ui, "cg_autoswitch") as i32;
    let sensitivity = controls_get_cvar_default(ui, "sensitivity");
    let joyenable = controls_get_cvar_default(ui, "in_joystick") as i32;
    let joythreshold = controls_get_cvar_default(ui, "joy_threshold");
    let freelook = controls_get_cvar_default(ui, "cl_freelook") as i32;

    control(ui, ID_INVERTMOUSE).radio_mut().curvalue = invertmouse;
    control(ui, ID_SMOOTHMOUSE).radio_mut().curvalue = smoothmouse;
    control(ui, ID_ALWAYSRUN).radio_mut().curvalue = alwaysrun;
    control(ui, ID_AUTOSWITCH).radio_mut().curvalue = autoswitch;
    control(ui, ID_MOUSESPEED).slider_mut().curvalue = sensitivity;
    control(ui, ID_JOYENABLE).radio_mut().curvalue = joyenable;
    control(ui, ID_JOYTHRESHOLD).slider_mut().curvalue = joythreshold;
    control(ui, ID_FREELOOK).radio_mut().curvalue = freelook;
}

/// `Controls_MenuKey`.
fn controls_menu_key(ui: &mut Ui, imp: &mut dyn UiImport, mut key: i32) -> Q3Result<SfxHandle> {
    let ignorekey = |ui: &mut Ui, imp: &mut dyn UiImport, key| qmenu::menu_default_key(ui, imp, MenuId::Controls, key);

    if !ui.controls2.waitingforkey {
        match key {
            K_BACKSPACE | K_DEL | K_KP_DEL => key = -1,
            K_MOUSE2 | K_ESCAPE => {
                if ui.controls2.changesmade {
                    controls_set_config(ui, imp);
                }
                return ignorekey(ui, imp, key);
            }
            _ => return ignorekey(ui, imp, key),
        }
    } else {
        if key & K_CHAR_FLAG != 0 {
            return ignorekey(ui, imp, key);
        }

        match key {
            K_ESCAPE => {
                ui.controls2.waitingforkey = false;
                controls_update(ui);
                return Ok(ui.uis.menu_out_sound);
            }
            k if k == '`' as i32 => return ignorekey(ui, imp, key),
            _ => {}
        }
    }

    ui.controls2.changesmade = true;

    if key != -1 {
        // remove from any other bind
        for bindptr in &mut ui.controls2.bindings {
            if bindptr.bind2 == key {
                bindptr.bind2 = -1;
            }

            if bindptr.bind1 == key {
                bindptr.bind1 = bindptr.bind2;
                bindptr.bind2 = -1;
            }
        }
    }

    // assign key to local store
    let m = &ui.menus[MenuId::Controls];
    let id = m.item_at_cursor().map(|c| m.items[c].generic.id);
    let mut found = false;
    if let Some(bindptr) = ui.controls2.bindings.iter_mut().find(|b| Some(b.id) == id) {
        found = true;
        if key == -1 {
            if bindptr.bind1 != -1 {
                imp.key_set_binding(bindptr.bind1, "");
                bindptr.bind1 = -1;
            }
            if bindptr.bind2 != -1 {
                imp.key_set_binding(bindptr.bind2, "");
                bindptr.bind2 = -1;
            }
        } else if bindptr.bind1 == -1 {
            bindptr.bind1 = key;
        } else if bindptr.bind1 != key && bindptr.bind2 == -1 {
            bindptr.bind2 = key;
        } else {
            imp.key_set_binding(bindptr.bind1, "");
            imp.key_set_binding(bindptr.bind2, "");
            bindptr.bind1 = key;
            bindptr.bind2 = -1;
        }
    }

    ui.controls2.waitingforkey = false;

    if found {
        controls_update(ui);
        return Ok(ui.uis.menu_out_sound);
    }

    ignorekey(ui, imp, key)
}

/// `Controls_ResetDefaults_Action`.
fn controls_reset_defaults_action(ui: &mut Ui, _imp: &mut dyn UiImport, result: bool) -> Q3Result<()> {
    if !result {
        return Ok(());
    }

    ui.controls2.changesmade = true;
    controls_set_defaults(ui);
    controls_update(ui);
    Ok(())
}

/// `Controls_ResetDefaults_Draw`.
fn controls_reset_defaults_draw(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    let style = UI_CENTER | UI_SMALLFONT;
    let x = SCREEN_WIDTH / 2;
    ui.uis.draw_proportional_string(imp, x, 356, "WARNING: This will reset all", style, COLOR_YELLOW);
    ui.uis.draw_proportional_string(imp, x, 356 + PROP_HEIGHT, "controls to their default values.", style, COLOR_YELLOW);
    Ok(())
}

/// `Controls_MenuEvent`.
fn controls_menu_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    let activated = event == QM_ACTIVATED;
    match r.id {
        ID_MOVEMENT if activated => {
            ui.controls2.section = C_MOVEMENT;
            controls_update(ui);
        }
        ID_LOOKING if activated => {
            ui.controls2.section = C_LOOKING;
            controls_update(ui);
        }
        ID_WEAPONS if activated => {
            ui.controls2.section = C_WEAPONS;
            controls_update(ui);
        }
        ID_MISC if activated => {
            ui.controls2.section = C_MISC;
            controls_update(ui);
        }
        ID_DEFAULTS if activated => {
            crate::confirm::ui_confirm_menu(
                ui,
                imp,
                "SET TO DEFAULTS?",
                Some(controls_reset_defaults_draw),
                Some(controls_reset_defaults_action),
            )?;
        }
        ID_BACK if activated => {
            if ui.controls2.changesmade {
                controls_set_config(ui, imp);
            }
            ui_pop_menu(ui, imp)?;
        }
        ID_SAVEANDEXIT if activated => {
            controls_set_config(ui, imp);
            ui_pop_menu(ui, imp)?;
        }
        ID_EXIT if activated => ui_pop_menu(ui, imp)?,
        ID_FREELOOK | ID_MOUSESPEED | ID_INVERTMOUSE | ID_SMOOTHMOUSE | ID_ALWAYSRUN | ID_AUTOSWITCH | ID_JOYENABLE
        | ID_JOYTHRESHOLD
            if activated =>
        {
            ui.controls2.changesmade = true;
        }
        _ => {}
    }
    Ok(())
}

/// `Controls_ActionEvent`.
fn controls_action_event(ui: &mut Ui, imp: &mut dyn UiImport, r: ItemRef, event: i32) -> Q3Result<()> {
    if event == QM_LOSTFOCUS {
        controls_update_model(ui, imp, ANIM_IDLE)?;
    } else if event == QM_GOTFOCUS {
        let anim = ui.controls2.bindings.get(r.id as usize).map_or(ANIM_IDLE, |b| b.anim);
        controls_update_model(ui, imp, anim)?;
    } else if event == QM_ACTIVATED && !ui.controls2.waitingforkey {
        ui.controls2.waitingforkey = true;
        controls_update(ui);
    }
    Ok(())
}

/// `Controls_InitModel`.
fn controls_init_model(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    ui.controls2.playerinfo = PlayerInfo::default();

    let model = ui_cvar_variable_string(imp, "model");
    players::ui_player_info_set_model(imp, &mut ui.controls2.playerinfo, &model)?;

    controls_update_model(ui, imp, ANIM_IDLE)
}

/// `Controls_InitWeapons`.
fn controls_init_weapons(imp: &mut dyn UiImport) -> Q3Result<()> {
    for item in BG_ITEMLIST[1..].iter().take_while(|item| item.classname.is_some()) {
        if item.gi_type != IT_WEAPON {
            continue;
        }
        if let Some(model) = item.world_model[0] {
            imp.r_register_model(model)?;
        }
    }
    Ok(())
}

/// The menu item of control `id` (the `s_controls.walkforward` ...
/// initializers of `Controls_MenuInit`).
fn control_item(id: i32) -> MenuItem {
    let radio = |name: &str| {
        MenuItem::new(
            MenuCommon {
                flags: QMF_SMALLFONT,
                x: SCREEN_WIDTH / 2,
                name: Some(name.into()),
                id,
                callback: Some(controls_menu_event),
                statusbar: Some(controls_status_bar),
                ..Default::default()
            },
            ItemKind::RadioButton(MenuRadioButton::default()),
        )
    };
    let slider = |name: &str, minvalue, maxvalue| {
        MenuItem::new(
            MenuCommon {
                x: SCREEN_WIDTH / 2,
                flags: QMF_SMALLFONT,
                name: Some(name.into()),
                id,
                callback: Some(controls_menu_event),
                statusbar: Some(controls_status_bar),
                ..Default::default()
            },
            ItemKind::Slider(MenuSlider { minvalue, maxvalue, ..Default::default() }),
        )
    };

    match id {
        ID_FREELOOK => radio("free look"),
        ID_INVERTMOUSE => radio("invert mouse"),
        ID_SMOOTHMOUSE => radio("smooth mouse"),
        ID_ALWAYSRUN => radio("always run"),
        ID_AUTOSWITCH => radio("autoswitch weapons"),
        ID_JOYENABLE => radio("joystick"),
        ID_MOUSESPEED => slider("mouse speed", 2.0, 30.0),
        ID_JOYTHRESHOLD => slider("joystick threshold", 0.05, 0.75),
        _ => {
            let focus = if id == ID_MOUSELOOK { QMF_HIGHLIGHT_IF_FOCUS } else { QMF_PULSEIFFOCUS };
            MenuItem::new(
                MenuCommon {
                    flags: QMF_LEFT_JUSTIFY | focus | QMF_GRAYED | QMF_HIDDEN,
                    callback: Some(controls_action_event),
                    ownerdraw: Some(controls_draw_key_binding),
                    id,
                    ..Default::default()
                },
                ItemKind::Action,
            )
        }
    }
}

/// `Controls_MenuInit`.
pub fn controls_menu_init(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    // zero set all our globals
    ui.menus[MenuId::Controls] = Menu::default();
    let bindings = std::mem::take(&mut ui.controls2.bindings);
    let configcvars = std::mem::take(&mut ui.controls2.configcvars);
    ui.controls2 = State { bindings, configcvars, ..Default::default() };
    if ui.controls2.bindings.is_empty() {
        ui.controls2.bindings = default_bindings();
    }

    controls_cache(ui, imp)?;

    let m = &mut ui.menus[MenuId::Controls];
    m.key = Some(controls_menu_key);
    m.wrap_around = true;
    m.fullscreen = true;

    let bitmap = |name: &str, x, y, width, height| {
        MenuItem::new(
            MenuCommon { name: Some(name.into()), flags: QMF_LEFT_JUSTIFY | QMF_INACTIVE, x, y, ..Default::default() },
            ItemKind::Bitmap(MenuBitmap { width, height, ..Default::default() }),
        )
    };
    let tab = |id, y, string: &str| {
        MenuItem::new(
            MenuCommon {
                flags: QMF_RIGHT_JUSTIFY | QMF_PULSEIFFOCUS,
                id,
                callback: Some(controls_menu_event),
                x: 152,
                y,
                ..Default::default()
            },
            ItemKind::PText(MenuText { string: string.into(), style: UI_RIGHT, color: COLOR_RED }),
        )
    };

    let banner = MenuItem::new(
        MenuCommon { flags: QMF_CENTER_JUSTIFY, x: 320, y: 16, ..Default::default() },
        ItemKind::BText(MenuText { string: "CONTROLS".into(), color: COLOR_WHITE, style: UI_CENTER }),
    );
    let framel = bitmap(ART_FRAMEL, 0, 78, 256, 329);
    let framer = bitmap(ART_FRAMER, 376, 76, 256, 334);

    let looking = tab(ID_LOOKING, 240 - 2 * PROP_HEIGHT, "LOOK");
    let movement = tab(ID_MOVEMENT, 240 - PROP_HEIGHT, "MOVE");
    let weapons = tab(ID_WEAPONS, 240, "SHOOT");
    let misc = tab(ID_MISC, 240 + PROP_HEIGHT, "MISC");

    let back = MenuItem::new(
        MenuCommon {
            name: Some(ART_BACK0.into()),
            flags: QMF_LEFT_JUSTIFY | QMF_PULSEIFFOCUS,
            x: 0,
            y: 480 - 64,
            id: ID_BACK,
            callback: Some(controls_menu_event),
            ..Default::default()
        },
        ItemKind::Bitmap(MenuBitmap { width: 128, height: 64, focuspic: Some(ART_BACK1.into()), ..Default::default() }),
    );

    let mut player = MenuItem::new(
        MenuCommon { flags: QMF_INACTIVE, x: 400, y: -40, ..Default::default() },
        ItemKind::Bitmap(MenuBitmap { width: 32 * 10, height: 56 * 10, ..Default::default() }),
    );
    player.generic.ownerdraw = Some(controls_draw_player);

    let name = MenuItem::new(
        MenuCommon { flags: QMF_CENTER_JUSTIFY | QMF_INACTIVE, x: 320, y: 440, ..Default::default() },
        ItemKind::PText(MenuText { string: String::new(), style: UI_CENTER, color: TEXT_COLOR_NORMAL }),
    );

    m.add_item(imp, banner)?;
    m.add_item(imp, framel)?;
    m.add_item(imp, framer)?;
    m.add_item(imp, player)?;
    let name = m.add_item(imp, name)?;
    let looking = m.add_item(imp, looking)?;
    let movement = m.add_item(imp, movement)?;
    let weapons = m.add_item(imp, weapons)?;
    let misc = m.add_item(imp, misc)?;
    let mut controls = vec![0; NUM_CONTROL_IDS];
    for id in CONTROLS_ADD_ORDER {
        controls[id as usize] = m.add_item(imp, control_item(id))?;
    }
    m.add_item(imp, back)?;

    // trap_Cvar_VariableStringBuffer( "name", s_controls.name.string, 16 )
    let playername: String = imp.cvar_variable_string("name").chars().take(15).collect();
    m.items[name].text_mut().string = clean_str(&playername);

    let s = &mut ui.controls2;
    (s.name, s.looking, s.movement, s.weapons, s.misc, s.controls) = (name, looking, movement, weapons, misc, controls);

    // initialize the configurable cvars
    controls_init_cvars(ui, imp);

    // initialize the current config
    controls_get_config(ui, imp);

    // intialize the model
    controls_init_model(ui, imp)?;

    // intialize the weapons
    controls_init_weapons(imp)?;

    // initial default section
    ui.controls2.section = C_LOOKING;

    // update the ui
    controls_update(ui);
    Ok(())
}

/// `Controls_Cache`.
pub fn controls_cache(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    imp.r_register_shader_no_mip(ART_BACK0)?;
    imp.r_register_shader_no_mip(ART_BACK1)?;
    imp.r_register_shader_no_mip(ART_FRAMEL)?;
    imp.r_register_shader_no_mip(ART_FRAMER)?;
    Ok(())
}

/// `UI_ControlsMenu`.
pub fn ui_controls_menu(ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    controls_menu_init(ui, imp)?;
    ui_push_menu(ui, imp, MenuId::Controls)
}
