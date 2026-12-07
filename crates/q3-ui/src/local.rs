//! Port of `code/q3_ui/ui_local.h`: the menu framework types
//! (`menuframework_s`, `menucommon_s` and the widget structs), `uiStatic_t`
//! and the constants the menus share.
//!
//! See the crate documentation for how the C pointers and callbacks map to
//! Rust ([`Ui`], [`Menu`], [`MenuItem`], [`MenuId`], [`ItemRef`]).

use std::ops::{Index, IndexMut};

use q3_common::error::Q3Result;
use q3_shared::math::Vec4;
use q3_shared::tr_types::GlConfig;

use crate::UiImport;

/// `sfxHandle_t`.
pub type SfxHandle = i32;
/// `qhandle_t`.
pub type QHandle = i32;

// ---- q_shared.h: virtual screen, character sizes, draw styles -----------

pub const SCREEN_WIDTH: i32 = 640;
pub const SCREEN_HEIGHT: i32 = 480;

pub const SMALLCHAR_WIDTH: i32 = 8;
pub const SMALLCHAR_HEIGHT: i32 = 16;
pub const BIGCHAR_WIDTH: i32 = 16;
pub const BIGCHAR_HEIGHT: i32 = 16;
pub const GIANTCHAR_WIDTH: i32 = 32;
pub const GIANTCHAR_HEIGHT: i32 = 48;

pub const PROP_GAP_WIDTH: i32 = 3;
pub const PROP_SPACE_WIDTH: i32 = 8;
pub const PROP_HEIGHT: i32 = 27;
pub const PROP_SMALL_SIZE_SCALE: f32 = 0.75;

pub const BLINK_DIVISOR: i32 = 200;
pub const PULSE_DIVISOR: i32 = 75;

pub const UI_LEFT: i32 = 0x0000_0000;
pub const UI_CENTER: i32 = 0x0000_0001;
pub const UI_RIGHT: i32 = 0x0000_0002;
pub const UI_FORMATMASK: i32 = 0x0000_0007;
pub const UI_SMALLFONT: i32 = 0x0000_0010;
pub const UI_BIGFONT: i32 = 0x0000_0020;
pub const UI_GIANTFONT: i32 = 0x0000_0040;
pub const UI_DROPSHADOW: i32 = 0x0000_0800;
pub const UI_BLINK: i32 = 0x0000_1000;
pub const UI_INVERSE: i32 = 0x0000_2000;
pub const UI_PULSE: i32 = 0x0000_4000;

/// `CHAN_LOCAL_SOUND` (`soundChannel_t`): menu sounds.
pub const CHAN_LOCAL_SOUND: i32 = 6;
/// `CHAN_ANNOUNCER`.
pub const CHAN_ANNOUNCER: i32 = 7;

// cvar flags (`CVAR_*`) as the trap_Cvar_Register argument
pub const CVAR_ARCHIVE: i32 = q3_common::cvar::flags::ARCHIVE as i32;
pub const CVAR_USERINFO: i32 = q3_common::cvar::flags::USERINFO as i32;
pub const CVAR_SERVERINFO: i32 = q3_common::cvar::flags::SERVERINFO as i32;
pub const CVAR_INIT: i32 = q3_common::cvar::flags::INIT as i32;
pub const CVAR_LATCH: i32 = q3_common::cvar::flags::LATCH as i32;
pub const CVAR_ROM: i32 = q3_common::cvar::flags::ROM as i32;
pub const CVAR_TEMP: i32 = q3_common::cvar::flags::TEMP as i32;

/// `GLHW_RAGEPRO` (`glHardwareType_t`).
pub const GLHW_RAGEPRO: i32 = 3;

// key catchers (`KEYCATCH_*`, q_shared.h)
pub const KEYCATCH_CONSOLE: i32 = 0x0001;
pub const KEYCATCH_UI: i32 = 0x0002;
pub const KEYCATCH_MESSAGE: i32 = 0x0004;
pub const KEYCATCH_CGAME: i32 = 0x0008;

/// Key numbers (`keyNum_t`, `q3_ui/keycodes.h`); normal keys are lowercase
/// ASCII.
pub mod keys {
    pub const K_TAB: i32 = 9;
    pub const K_ENTER: i32 = 13;
    pub const K_ESCAPE: i32 = 27;
    pub const K_SPACE: i32 = 32;
    pub const K_BACKSPACE: i32 = 127;
    pub const K_COMMAND: i32 = 128;
    pub const K_CAPSLOCK: i32 = 129;
    pub const K_POWER: i32 = 130;
    pub const K_PAUSE: i32 = 131;
    pub const K_UPARROW: i32 = 132;
    pub const K_DOWNARROW: i32 = 133;
    pub const K_LEFTARROW: i32 = 134;
    pub const K_RIGHTARROW: i32 = 135;
    pub const K_ALT: i32 = 136;
    pub const K_CTRL: i32 = 137;
    pub const K_SHIFT: i32 = 138;
    pub const K_INS: i32 = 139;
    pub const K_DEL: i32 = 140;
    pub const K_PGDN: i32 = 141;
    pub const K_PGUP: i32 = 142;
    pub const K_HOME: i32 = 143;
    pub const K_END: i32 = 144;
    pub const K_F1: i32 = 145;
    pub const K_F2: i32 = 146;
    pub const K_F3: i32 = 147;
    pub const K_F4: i32 = 148;
    pub const K_F5: i32 = 149;
    pub const K_F6: i32 = 150;
    pub const K_F7: i32 = 151;
    pub const K_F8: i32 = 152;
    pub const K_F9: i32 = 153;
    pub const K_F10: i32 = 154;
    pub const K_F11: i32 = 155;
    pub const K_F12: i32 = 156;
    pub const K_F13: i32 = 157;
    pub const K_F14: i32 = 158;
    pub const K_F15: i32 = 159;
    pub const K_KP_HOME: i32 = 160;
    pub const K_KP_UPARROW: i32 = 161;
    pub const K_KP_PGUP: i32 = 162;
    pub const K_KP_LEFTARROW: i32 = 163;
    pub const K_KP_5: i32 = 164;
    pub const K_KP_RIGHTARROW: i32 = 165;
    pub const K_KP_END: i32 = 166;
    pub const K_KP_DOWNARROW: i32 = 167;
    pub const K_KP_PGDN: i32 = 168;
    pub const K_KP_ENTER: i32 = 169;
    pub const K_KP_INS: i32 = 170;
    pub const K_KP_DEL: i32 = 171;
    pub const K_KP_SLASH: i32 = 172;
    pub const K_KP_MINUS: i32 = 173;
    pub const K_KP_PLUS: i32 = 174;
    pub const K_KP_NUMLOCK: i32 = 175;
    pub const K_KP_STAR: i32 = 176;
    pub const K_KP_EQUALS: i32 = 177;
    pub const K_MOUSE1: i32 = 178;
    pub const K_MOUSE2: i32 = 179;
    pub const K_MOUSE3: i32 = 180;
    pub const K_MOUSE4: i32 = 181;
    pub const K_MOUSE5: i32 = 182;
    pub const K_MWHEELDOWN: i32 = 183;
    pub const K_MWHEELUP: i32 = 184;
    /// `K_JOY1`; `K_JOY1 + n` for the 32 joystick buttons.
    pub const K_JOY1: i32 = 185;
    pub const K_JOY2: i32 = 186;
    pub const K_JOY3: i32 = 187;
    pub const K_JOY4: i32 = 188;
    /// `K_AUX1`; `K_AUX1 + n` for the 16 aux buttons.
    pub const K_AUX1: i32 = 217;
    pub const K_AUX16: i32 = 232;
    pub const K_LAST_KEY: i32 = 233;
    /// Or'ed into the key of a character event (`K_CHAR_FLAG`).
    pub const K_CHAR_FLAG: i32 = 1024;
}

// ---- ui_qmenu.c ---------------------------------------------------------

pub const RCOLUMN_OFFSET: i32 = BIGCHAR_WIDTH;
pub const LCOLUMN_OFFSET: i32 = -BIGCHAR_WIDTH;

pub const SLIDER_RANGE: i32 = 10;
pub const MAX_EDIT_LINE: usize = 256;

pub const MAX_MENUDEPTH: usize = 8;
pub const MAX_MENUITEMS: usize = 64;

// `MTYPE_*` (the widget type is the [`ItemKind`] variant; these are what
// [`MenuItem::mtype`] reports)
pub const MTYPE_NULL: i32 = 0;
pub const MTYPE_SLIDER: i32 = 1;
pub const MTYPE_ACTION: i32 = 2;
pub const MTYPE_SPINCONTROL: i32 = 3;
pub const MTYPE_FIELD: i32 = 4;
pub const MTYPE_RADIOBUTTON: i32 = 5;
pub const MTYPE_BITMAP: i32 = 6;
pub const MTYPE_TEXT: i32 = 7;
pub const MTYPE_SCROLLLIST: i32 = 8;
pub const MTYPE_PTEXT: i32 = 9;
pub const MTYPE_BTEXT: i32 = 10;

pub const QMF_BLINK: u32 = 0x0000_0001;
pub const QMF_SMALLFONT: u32 = 0x0000_0002;
pub const QMF_LEFT_JUSTIFY: u32 = 0x0000_0004;
pub const QMF_CENTER_JUSTIFY: u32 = 0x0000_0008;
pub const QMF_RIGHT_JUSTIFY: u32 = 0x0000_0010;
/// Edit field is only numbers.
pub const QMF_NUMBERSONLY: u32 = 0x0000_0020;
pub const QMF_HIGHLIGHT: u32 = 0x0000_0040;
/// Steady focus.
pub const QMF_HIGHLIGHT_IF_FOCUS: u32 = 0x0000_0080;
/// Pulse if focus.
pub const QMF_PULSEIFFOCUS: u32 = 0x0000_0100;
pub const QMF_HASMOUSEFOCUS: u32 = 0x0000_0200;
pub const QMF_NOONOFFTEXT: u32 = 0x0000_0400;
/// Only mouse input allowed.
pub const QMF_MOUSEONLY: u32 = 0x0000_0800;
/// Skips drawing.
pub const QMF_HIDDEN: u32 = 0x0000_1000;
/// Grays and disables.
pub const QMF_GRAYED: u32 = 0x0000_2000;
/// Disables any input.
pub const QMF_INACTIVE: u32 = 0x0000_4000;
/// Skip default initialization.
pub const QMF_NODEFAULTINIT: u32 = 0x0000_8000;
pub const QMF_OWNERDRAW: u32 = 0x0001_0000;
pub const QMF_PULSE: u32 = 0x0002_0000;
/// Edit field is all lower case.
pub const QMF_LOWERCASE: u32 = 0x0004_0000;
/// Edit field is all upper case.
pub const QMF_UPPERCASE: u32 = 0x0008_0000;
pub const QMF_SILENT: u32 = 0x0010_0000;

// callback notifications
pub const QM_GOTFOCUS: i32 = 1;
pub const QM_LOSTFOCUS: i32 = 2;
pub const QM_ACTIVATED: i32 = 3;

// ---- colours (ui_qmenu.c, q_math.c) -------------------------------------

pub const MENU_TEXT_COLOR: Vec4 = [1.0, 1.0, 1.0, 1.0];
pub const MENU_DIM_COLOR: Vec4 = [0.0, 0.0, 0.0, 0.75];
pub const COLOR_BLACK: Vec4 = [0.0, 0.0, 0.0, 1.0];
pub const COLOR_WHITE: Vec4 = [1.0, 1.0, 1.0, 1.0];
pub const COLOR_YELLOW: Vec4 = [1.0, 1.0, 0.0, 1.0];
pub const COLOR_BLUE: Vec4 = [0.0, 0.0, 1.0, 1.0];
pub const COLOR_LIGHT_ORANGE: Vec4 = [1.0, 0.68, 0.0, 1.0];
pub const COLOR_ORANGE: Vec4 = [1.0, 0.43, 0.0, 1.0];
pub const COLOR_RED: Vec4 = [1.0, 0.0, 0.0, 1.0];
pub const COLOR_DIM: Vec4 = [0.0, 0.0, 0.0, 0.25];

/// `pulse_color`.
pub const PULSE_COLOR: Vec4 = [1.0, 1.0, 1.0, 1.0];
/// Light gray.
pub const TEXT_COLOR_DISABLED: Vec4 = [0.5, 0.5, 0.5, 1.0];
/// Light orange.
pub const TEXT_COLOR_NORMAL: Vec4 = [1.0, 0.43, 0.0, 1.0];
/// Bright yellow.
pub const TEXT_COLOR_HIGHLIGHT: Vec4 = [1.0, 1.0, 0.0, 1.0];
/// Transluscent orange.
pub const LISTBAR_COLOR: Vec4 = [1.0, 0.43, 0.0, 0.3];
/// Bright white.
pub const TEXT_COLOR_STATUS: Vec4 = [1.0, 1.0, 1.0, 1.0];

pub use q3_shared::math::{COLOR_MD_GREY, G_COLOR_TABLE};

// ---- ui_gameinfo.c -------------------------------------------------------

// `awardType_t`
pub const AWARD_ACCURACY: i32 = 0;
pub const AWARD_IMPRESSIVE: i32 = 1;
pub const AWARD_EXCELLENT: i32 = 2;
pub const AWARD_GAUNTLET: i32 = 3;
pub const AWARD_FRAGS: i32 = 4;
pub const AWARD_PERFECT: i32 = 5;

// ---- ui_servers2.c --------------------------------------------------------

pub const MAX_FAVORITESERVERS: usize = 16;

// ---------------------------------------------------------------------------
// the menu framework

/// A menu's `draw` function (`void (*draw)(void)`): draws the menu that is
/// active (the C functions draw their own static menu).
pub type MenuDrawFn = fn(&mut Ui, &mut dyn UiImport) -> Q3Result<()>;
/// A menu's `key` function (`sfxHandle_t (*key)(int key)`): the sound to
/// play, 0 for none.
pub type MenuKeyFn = fn(&mut Ui, &mut dyn UiImport, i32) -> Q3Result<SfxHandle>;
/// `menucommon_s.callback` (`void (*callback)(void *self, int event)`);
/// `event` is `QM_*`.
pub type ItemCallback = fn(&mut Ui, &mut dyn UiImport, ItemRef, i32) -> Q3Result<()>;
/// `menucommon_s.statusbar` / `ownerdraw` (`void (*)(void *self)`).
pub type ItemDrawFn = fn(&mut Ui, &mut dyn UiImport, ItemRef) -> Q3Result<()>;

/// The `void *self` handed to item callbacks: which item of which menu,
/// plus its `generic.id` (what most callbacks switch on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemRef {
    pub menu: MenuId,
    /// The position in [`Menu::items`] (`generic.menuPosition`).
    pub index: usize,
    /// `generic.id`.
    pub id: i32,
}

/// The static menu structs of q3_ui (`s_main.menu`, `s_confirm.menu`, ...):
/// one [`Menu`] each in [`Ui::menus`]. The menu stack holds these ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuId {
    /// `s_main` (ui_menu.c).
    Main,
    /// `s_errorMessage` (ui_menu.c).
    ErrorMessage,
    /// `s_ingame` (ui_ingame.c).
    InGame,
    /// `s_confirm` (ui_confirm.c; also `UI_Message`).
    Confirm,
    /// `s_credits` (ui_credits.c).
    Credits,
    /// `setupMenuInfo` (ui_setup.c).
    Setup,
    /// `s_options` (ui_options.c, "SYSTEM SETUP").
    Options,
    /// `s_driverinfo` (ui_video.c).
    DriverInfo,
    /// `s_graphicsoptions` (ui_video.c).
    GraphicsOptions,
    /// `soundOptionsInfo` (ui_sound.c).
    SoundOptions,
    /// `networkOptionsInfo` (ui_network.c).
    NetworkOptions,
    /// `displayOptionsInfo` (ui_display.c).
    DisplayOptions,
    /// `s_preferences` (ui_preferences.c).
    Preferences,
    /// `s_controls` (ui_controls2.c).
    Controls,
    /// `s_playermodel` (ui_playermodel.c).
    PlayerModel,
    /// `s_playersettings` (ui_playersettings.c).
    PlayerSettings,
    /// `g_arenaservers` (ui_servers2.c).
    ArenaServers,
    /// `s_specifyserver` (ui_specifyserver.c).
    SpecifyServer,
    /// `s_startserver` (ui_startserver.c).
    StartServer,
    /// `s_serveroptions` (ui_startserver.c).
    ServerOptions,
    /// `botSelectInfo` (ui_startserver.c).
    BotSelect,
    /// `levelMenuInfo` (ui_splevel.c).
    SpLevel,
    /// `skillMenuInfo` (ui_spskill.c).
    SpSkill,
    /// `s_reset` (ui_spreset.c).
    SpReset,
    /// `postgameMenuInfo` (ui_sppostgame.c).
    SpPostgame,
    /// `s_demos` (ui_demo2.c).
    Demos,
    /// `cinematicsMenuInfo` (ui_cinematics.c).
    Cinematics,
    /// `s_mods` (ui_mods.c).
    Mods,
    /// `s_teammain` (ui_team.c).
    TeamMain,
    /// `teamOrdersMenuInfo` (ui_teamorders.c).
    TeamOrders,
    /// `addBotsMenuInfo` (ui_addbots.c).
    AddBots,
    /// `removeBotsMenuInfo` (ui_removebots.c).
    RemoveBots,
    /// `s_serverinfo` (ui_serverinfo.c).
    ServerInfo,
    /// `s_configs` (ui_loadconfig.c).
    LoadConfig,
    /// `saveConfig` (ui_saveconfig.c).
    SaveConfig,
    /// `cdkeyMenuInfo` (ui_cdkey.c).
    CdKey,
    /// `s_specifyleague` (ui_specifyleague.c, GRank).
    SpecifyLeague,
    /// `s_signup` (ui_signup.c, GRank).
    Signup,
    /// `s_login` (ui_login.c, GRank).
    Login,
    /// `s_rankings` (ui_rankings.c, GRank).
    Rankings,
    /// `s_rankstatus` (ui_rankstatus.c, GRank).
    RankStatus,
}

impl MenuId {
    /// The number of menus.
    pub const COUNT: usize = MenuId::RankStatus as usize + 1;
}

/// `menuframework_s`. The items are owned by the menu (C points at the
/// widget fields of the static menu struct); an item's index is its
/// `generic.menuPosition`, and its `parent` is the menu that holds it.
#[derive(Debug, Clone, Default)]
pub struct Menu {
    pub cursor: i32,
    pub cursor_prev: i32,
    /// `items` / `nitems`, at most [`MAX_MENUITEMS`].
    pub items: Vec<MenuItem>,
    /// `draw`; `None` draws with `Menu_Draw`.
    pub draw: Option<MenuDrawFn>,
    /// `key`; `None` handles keys with `Menu_DefaultKey`.
    pub key: Option<MenuKeyFn>,
    pub wrap_around: bool,
    pub fullscreen: bool,
    pub showlogo: bool,
}

impl Menu {
    /// `nitems`.
    pub fn nitems(&self) -> i32 {
        self.items.len() as i32
    }

    /// `Menu_ItemAtCursor`: the index of the item at the cursor.
    pub fn item_at_cursor(&self) -> Option<usize> {
        usize::try_from(self.cursor).ok().filter(|&c| c < self.items.len())
    }

    /// The item with `generic.id == id`.
    pub fn item_by_id(&self, id: i32) -> Option<usize> {
        self.items.iter().position(|it| it.generic.id == id)
    }
}

/// `menucommon_s` without `type` (the [`ItemKind`] variant) and `parent`
/// (the owning menu).
#[derive(Debug, Clone, Default)]
pub struct MenuCommon {
    /// `name`: a label, or the shader of a bitmap.
    pub name: Option<String>,
    pub id: i32,
    pub x: i32,
    pub y: i32,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    /// `menuPosition`: the index in the parent's items.
    pub menu_position: i32,
    /// `QMF_*`.
    pub flags: u32,
    pub callback: Option<ItemCallback>,
    pub statusbar: Option<ItemDrawFn>,
    pub ownerdraw: Option<ItemDrawFn>,
}

/// `mfield_t`: a NUL-terminated edit line. Native fields also hold the
/// extra Cyrillic glyphs, with cursor and scroll positions measured in glyphs.
#[derive(Debug, Clone)]
pub struct MField {
    pub cursor: i32,
    pub scroll: i32,
    pub width_in_chars: i32,
    pub buffer: Box<[char; MAX_EDIT_LINE]>,
    pub maxchars: i32,
}

impl Default for MField {
    fn default() -> Self {
        MField { cursor: 0, scroll: 0, width_in_chars: 0, buffer: Box::new(['\0'; MAX_EDIT_LINE]), maxchars: 0 }
    }
}

impl MField {
    /// `strlen( buffer )`.
    pub fn len(&self) -> usize {
        self.buffer.iter().position(|&b| b == '\0').unwrap_or(MAX_EDIT_LINE)
    }

    pub fn is_empty(&self) -> bool {
        self.buffer[0] == '\0'
    }

    /// The buffer as a string.
    pub fn text(&self) -> String {
        self.buffer[..self.len()].iter().collect()
    }

    /// `Q_strncpyz( buffer, s, sizeof(buffer) )`.
    pub fn set_text(&mut self, s: &str) {
        let mut count = 0;
        for c in s.chars().take(MAX_EDIT_LINE - 1).take_while(|&c| c != '\0') {
            self.buffer[count] = c;
            count += 1;
        }
        self.buffer[count] = '\0';
    }
}

/// `menuslider_s`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MenuSlider {
    pub minvalue: f32,
    pub maxvalue: f32,
    pub curvalue: f32,
    pub range: f32,
}

/// `menulist_s`: a spin control or a scroll list.
#[derive(Debug, Clone, Default)]
pub struct MenuList {
    pub oldvalue: i32,
    pub curvalue: i32,
    /// For a spin control `SpinControl_Init` sets it to `itemnames.len()`;
    /// a scroll list uses what the menu sets.
    pub numitems: i32,
    pub top: i32,
    pub itemnames: Vec<String>,
    pub width: i32,
    pub height: i32,
    pub columns: i32,
    /// `seperation`.
    pub separation: i32,
}

impl MenuList {
    /// `itemnames[n]`, "" past the end.
    pub fn name(&self, n: i32) -> &str {
        usize::try_from(n).ok().and_then(|n| self.itemnames.get(n)).map_or("", |s| s.as_str())
    }
}

/// `menuradiobutton_s`.
#[derive(Debug, Clone, Copy, Default)]
pub struct MenuRadioButton {
    pub curvalue: i32,
}

/// `menubitmap_s` (the shader is `generic.name`).
#[derive(Debug, Clone, Default)]
pub struct MenuBitmap {
    pub focuspic: Option<String>,
    pub errorpic: Option<String>,
    pub shader: QHandle,
    pub focusshader: QHandle,
    pub width: i32,
    pub height: i32,
    pub focuscolor: Option<Vec4>,
}

/// `menutext_s`.
#[derive(Debug, Clone, Default)]
pub struct MenuText {
    pub string: String,
    pub style: i32,
    pub color: Vec4,
}

/// The widget type (`generic.type`) and its fields.
#[derive(Debug, Clone, Default)]
pub enum ItemKind {
    #[default]
    Null,
    Slider(MenuSlider),
    Action,
    SpinControl(MenuList),
    Field(MField),
    RadioButton(MenuRadioButton),
    Bitmap(MenuBitmap),
    Text(MenuText),
    ScrollList(MenuList),
    PText(MenuText),
    BText(MenuText),
}

/// A menu item: `menucommon_s generic` plus the widget fields.
#[derive(Debug, Clone, Default)]
pub struct MenuItem {
    pub generic: MenuCommon,
    pub kind: ItemKind,
}

macro_rules! accessors {
    ($get:ident, $get_mut:ident, $ty:ty, $what:literal, $($pat:path),+) => {
        #[doc = concat!("The ", $what, " fields; panics on another widget type (a bad cast in C).")]
        pub fn $get(&self) -> &$ty {
            match &self.kind {
                $($pat(v))|+ => v,
                _ => panic!(concat!("menu item ", stringify!($get), ": not a ", $what)),
            }
        }
        #[doc = concat!("The ", $what, " fields, mutable; panics on another widget type.")]
        pub fn $get_mut(&mut self) -> &mut $ty {
            match &mut self.kind {
                $($pat(v))|+ => v,
                _ => panic!(concat!("menu item ", stringify!($get_mut), ": not a ", $what)),
            }
        }
    };
}

impl MenuItem {
    /// An item of `kind` with the common fields `generic`.
    pub fn new(generic: MenuCommon, kind: ItemKind) -> Self {
        MenuItem { generic, kind }
    }

    /// `generic.type` (`MTYPE_*`).
    pub fn mtype(&self) -> i32 {
        match self.kind {
            ItemKind::Null => MTYPE_NULL,
            ItemKind::Slider(_) => MTYPE_SLIDER,
            ItemKind::Action => MTYPE_ACTION,
            ItemKind::SpinControl(_) => MTYPE_SPINCONTROL,
            ItemKind::Field(_) => MTYPE_FIELD,
            ItemKind::RadioButton(_) => MTYPE_RADIOBUTTON,
            ItemKind::Bitmap(_) => MTYPE_BITMAP,
            ItemKind::Text(_) => MTYPE_TEXT,
            ItemKind::ScrollList(_) => MTYPE_SCROLLLIST,
            ItemKind::PText(_) => MTYPE_PTEXT,
            ItemKind::BText(_) => MTYPE_BTEXT,
        }
    }

    accessors!(list, list_mut, MenuList, "spin control / scroll list", ItemKind::SpinControl, ItemKind::ScrollList);
    accessors!(text, text_mut, MenuText, "text", ItemKind::Text, ItemKind::PText, ItemKind::BText);
    accessors!(slider, slider_mut, MenuSlider, "slider", ItemKind::Slider);
    accessors!(field, field_mut, MField, "field", ItemKind::Field);
    accessors!(radio, radio_mut, MenuRadioButton, "radio button", ItemKind::RadioButton);
    accessors!(bitmap, bitmap_mut, MenuBitmap, "bitmap", ItemKind::Bitmap);

    /// `curvalue` of a spin control, scroll list or radio button (0 for
    /// other widgets).
    pub fn curvalue(&self) -> i32 {
        match &self.kind {
            ItemKind::SpinControl(l) | ItemKind::ScrollList(l) => l.curvalue,
            ItemKind::RadioButton(r) => r.curvalue,
            ItemKind::Slider(s) => s.curvalue as i32,
            _ => 0,
        }
    }

    /// Sets `curvalue` of a spin control, scroll list, radio button or
    /// slider.
    pub fn set_curvalue(&mut self, v: i32) {
        match &mut self.kind {
            ItemKind::SpinControl(l) | ItemKind::ScrollList(l) => l.curvalue = v,
            ItemKind::RadioButton(r) => r.curvalue = v,
            ItemKind::Slider(s) => s.curvalue = v as f32,
            _ => {}
        }
    }
}

/// [`Ui::menus`]: one [`Menu`] per [`MenuId`].
#[derive(Debug, Clone)]
pub struct Menus(Vec<Menu>);

impl Default for Menus {
    fn default() -> Self {
        Menus(vec![Menu::default(); MenuId::COUNT])
    }
}

impl Index<MenuId> for Menus {
    type Output = Menu;
    fn index(&self, id: MenuId) -> &Menu {
        &self.0[id as usize]
    }
}

impl IndexMut<MenuId> for Menus {
    fn index_mut(&mut self, id: MenuId) -> &mut Menu {
        &mut self.0[id as usize]
    }
}

impl Index<ItemRef> for Menus {
    type Output = MenuItem;
    fn index(&self, r: ItemRef) -> &MenuItem {
        &self.0[r.menu as usize].items[r.index]
    }
}

impl IndexMut<ItemRef> for Menus {
    fn index_mut(&mut self, r: ItemRef) -> &mut MenuItem {
        &mut self.0[r.menu as usize].items[r.index]
    }
}

/// `uiStatic_t` plus the other globals of ui_atoms.c / ui_qmenu.c that
/// every menu reads (`m_entersound`, the menu sounds, the slider art).
#[derive(Debug, Clone, Default)]
pub struct UiStatic {
    pub frametime: i32,
    pub realtime: i32,
    pub cursorx: i32,
    pub cursory: i32,
    /// `stack[0..menusp]`; `menusp` is `stack.len()`.
    pub stack: Vec<MenuId>,
    pub activemenu: Option<MenuId>,
    pub glconfig: GlConfig,
    pub debug: bool,
    pub white_shader: QHandle,
    pub menu_back_shader: QHandle,
    pub menu_back_no_logo_shader: QHandle,
    pub charset: QHandle,
    pub charset_cyrillic: QHandle,
    pub charset_prop: QHandle,
    pub charset_prop_glow: QHandle,
    pub charset_prop_b: QHandle,
    pub cursor: QHandle,
    pub rb_on: QHandle,
    pub rb_off: QHandle,
    pub xscale: f32,
    pub yscale: f32,
    pub bias: f32,
    pub demoversion: bool,
    pub firstdraw: bool,

    /// `m_entersound`: play the enter sound after the next frame, so
    /// caching won't disrupt it.
    pub m_entersound: bool,
    pub menu_in_sound: SfxHandle,
    pub menu_move_sound: SfxHandle,
    pub menu_out_sound: SfxHandle,
    pub menu_buzz_sound: SfxHandle,
    pub menu_null_sound: SfxHandle,
    pub weapon_change_sound: SfxHandle,
    pub slider_bar: QHandle,
    pub slider_button_0: QHandle,
    pub slider_button_1: QHandle,
}

impl UiStatic {
    /// `uis.menusp`.
    pub fn menusp(&self) -> usize {
        self.stack.len()
    }
}

/// The whole ui module state: the C globals of every q3_ui file. Each
/// `ui_*.c` file is a module of this crate with a `State` struct (its
/// `static` variables apart from the [`Menu`]) held here.
#[derive(Default)]
pub struct Ui {
    pub uis: UiStatic,
    pub menus: Menus,
    pub cvars: crate::ui_main::UiCvars,
    pub gameinfo: crate::gameinfo::State,
    pub main_menu: crate::menu::State,
    pub connect: crate::connect::State,
    pub ingame: crate::ingame::State,
    pub confirm: crate::confirm::State,
    pub credits: crate::credits::State,
    pub players: crate::players::State,
    pub playermodel: crate::playermodel::State,
    pub playersettings: crate::playersettings::State,
    pub setup: crate::setup::State,
    pub options: crate::options::State,
    pub video: crate::video::State,
    pub sound: crate::sound::State,
    pub network: crate::network::State,
    pub display: crate::display::State,
    pub preferences: crate::preferences::State,
    pub controls2: crate::controls2::State,
    pub servers2: crate::servers2::State,
    pub specifyserver: crate::specifyserver::State,
    pub startserver: crate::startserver::State,
    pub splevel: crate::splevel::State,
    pub sparena: crate::sparena::State,
    pub spskill: crate::spskill::State,
    pub spreset: crate::spreset::State,
    pub sppostgame: crate::sppostgame::State,
    pub demo2: crate::demo2::State,
    pub cinematics: crate::cinematics::State,
    pub mods: crate::mods::State,
    pub team: crate::team::State,
    pub teamorders: crate::teamorders::State,
    pub addbots: crate::addbots::State,
    pub removebots: crate::removebots::State,
    pub serverinfo: crate::serverinfo::State,
    pub loadconfig: crate::loadconfig::State,
    pub saveconfig: crate::saveconfig::State,
    pub cdkey: crate::cdkey::State,
    pub specifyleague: crate::specifyleague::State,
    pub signup: crate::signup::State,
    pub login: crate::login::State,
    pub rankings: crate::rankings::State,
    pub rankstatus: crate::rankstatus::State,
}

impl Ui {
    /// A ui before `UI_Init`.
    pub fn new() -> Self {
        Self::default()
    }

    /// The item `r` points at.
    pub fn item(&self, r: ItemRef) -> &MenuItem {
        &self.menus[r]
    }

    /// The item `r` points at, mutable.
    pub fn item_mut(&mut self, r: ItemRef) -> &mut MenuItem {
        &mut self.menus[r]
    }
}
