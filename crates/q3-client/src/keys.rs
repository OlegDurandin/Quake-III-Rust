//! Key bindings, key events and the edit fields.
//!
//! Port of `code/client/cl_keys.c` (and the key numbers of `keycodes.h`).
//! The console and chat key handlers (`Console_Key`, `Message_Key`) live in
//! [`crate::console`] since they edit the console state.

use q3_common::common::CmdOwner;
use q3_common::cmd::CmdArgs;
use q3_common::cvar::flags;
use q3_common::error::{ComError, ErrorKind, Q3Result};
use q3_shared::com_printf;

use crate::{ClCtx, ConnState, KEYCATCH_CGAME, KEYCATCH_CONSOLE, KEYCATCH_MESSAGE, KEYCATCH_UI};

/// `MAX_EDIT_LINE`.
pub const MAX_EDIT_LINE: usize = 256;
/// `MAX_KEYS`.
pub const MAX_KEYS: usize = 256;
/// `COMMAND_HISTORY`: console lines remembered.
pub const COMMAND_HISTORY: usize = 32;
/// `DEFAULT_CONSOLE_WIDTH` / initial `g_console_field_width`.
pub const DEFAULT_CONSOLE_FIELD_WIDTH: usize = 78;

// key numbers (`keyNum_t`, keycodes.h); normal keys are lowercase ascii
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
/// `K_AUX1`; `K_AUX1 + n` for the 16 aux buttons.
pub const K_AUX1: i32 = 217;
/// `K_LAST_KEY`.
pub const K_LAST_KEY: i32 = 233;
/// Or'ed into char events passed to the ui (`K_CHAR_FLAG`).
pub const K_CHAR_FLAG: i32 = 1024;

// vmMain commands used here (ui_public.h, cg_public.h)
const UI_KEY_EVENT: i32 = 3;
const UI_SET_ACTIVE_MENU: i32 = 7;
const UIMENU_MAIN: i32 = 1;
const UIMENU_INGAME: i32 = 2;
const CG_KEY_EVENT: i32 = 6;
const CG_EVENT_HANDLING: i32 = 8;
const CGAME_EVENT_NONE: i32 = 0;

/// The named keys (`keynames[]`); other keys are a lowercase ascii
/// character or a `0xnn` hex code.
const KEY_NAMES: &[(&str, i32)] = &[
    ("TAB", K_TAB),
    ("ENTER", K_ENTER),
    ("ESCAPE", K_ESCAPE),
    ("SPACE", K_SPACE),
    ("BACKSPACE", K_BACKSPACE),
    ("UPARROW", K_UPARROW),
    ("DOWNARROW", K_DOWNARROW),
    ("LEFTARROW", K_LEFTARROW),
    ("RIGHTARROW", K_RIGHTARROW),
    ("ALT", K_ALT),
    ("CTRL", K_CTRL),
    ("SHIFT", K_SHIFT),
    ("COMMAND", K_COMMAND),
    ("CAPSLOCK", K_CAPSLOCK),
    ("F1", K_F1),
    ("F2", K_F2),
    ("F3", K_F3),
    ("F4", K_F4),
    ("F5", K_F5),
    ("F6", K_F6),
    ("F7", K_F7),
    ("F8", K_F8),
    ("F9", K_F9),
    ("F10", K_F10),
    ("F11", K_F11),
    ("F12", K_F12),
    ("INS", K_INS),
    ("DEL", K_DEL),
    ("PGDN", K_PGDN),
    ("PGUP", K_PGUP),
    ("HOME", K_HOME),
    ("END", K_END),
    ("MOUSE1", K_MOUSE1),
    ("MOUSE2", K_MOUSE2),
    ("MOUSE3", K_MOUSE3),
    ("MOUSE4", K_MOUSE4),
    ("MOUSE5", K_MOUSE5),
    ("MWHEELUP", K_MWHEELUP),
    ("MWHEELDOWN", K_MWHEELDOWN),
    ("JOY1", K_JOY1),
    ("JOY2", K_JOY1 + 1),
    ("JOY3", K_JOY1 + 2),
    ("JOY4", K_JOY1 + 3),
    ("JOY5", K_JOY1 + 4),
    ("JOY6", K_JOY1 + 5),
    ("JOY7", K_JOY1 + 6),
    ("JOY8", K_JOY1 + 7),
    ("JOY9", K_JOY1 + 8),
    ("JOY10", K_JOY1 + 9),
    ("JOY11", K_JOY1 + 10),
    ("JOY12", K_JOY1 + 11),
    ("JOY13", K_JOY1 + 12),
    ("JOY14", K_JOY1 + 13),
    ("JOY15", K_JOY1 + 14),
    ("JOY16", K_JOY1 + 15),
    ("JOY17", K_JOY1 + 16),
    ("JOY18", K_JOY1 + 17),
    ("JOY19", K_JOY1 + 18),
    ("JOY20", K_JOY1 + 19),
    ("JOY21", K_JOY1 + 20),
    ("JOY22", K_JOY1 + 21),
    ("JOY23", K_JOY1 + 22),
    ("JOY24", K_JOY1 + 23),
    ("JOY25", K_JOY1 + 24),
    ("JOY26", K_JOY1 + 25),
    ("JOY27", K_JOY1 + 26),
    ("JOY28", K_JOY1 + 27),
    ("JOY29", K_JOY1 + 28),
    ("JOY30", K_JOY1 + 29),
    ("JOY31", K_JOY1 + 30),
    ("JOY32", K_JOY1 + 31),
    ("AUX1", K_AUX1),
    ("AUX2", K_AUX1 + 1),
    ("AUX3", K_AUX1 + 2),
    ("AUX4", K_AUX1 + 3),
    ("AUX5", K_AUX1 + 4),
    ("AUX6", K_AUX1 + 5),
    ("AUX7", K_AUX1 + 6),
    ("AUX8", K_AUX1 + 7),
    ("AUX9", K_AUX1 + 8),
    ("AUX10", K_AUX1 + 9),
    ("AUX11", K_AUX1 + 10),
    ("AUX12", K_AUX1 + 11),
    ("AUX13", K_AUX1 + 12),
    ("AUX14", K_AUX1 + 13),
    ("AUX15", K_AUX1 + 14),
    ("AUX16", K_AUX1 + 15),
    ("KP_HOME", K_KP_HOME),
    ("KP_UPARROW", K_KP_UPARROW),
    ("KP_PGUP", K_KP_PGUP),
    ("KP_LEFTARROW", K_KP_LEFTARROW),
    ("KP_5", K_KP_5),
    ("KP_RIGHTARROW", K_KP_RIGHTARROW),
    ("KP_END", K_KP_END),
    ("KP_DOWNARROW", K_KP_DOWNARROW),
    ("KP_PGDN", K_KP_PGDN),
    ("KP_ENTER", K_KP_ENTER),
    ("KP_INS", K_KP_INS),
    ("KP_DEL", K_KP_DEL),
    ("KP_SLASH", K_KP_SLASH),
    ("KP_MINUS", K_KP_MINUS),
    ("KP_PLUS", K_KP_PLUS),
    ("KP_NUMLOCK", K_KP_NUMLOCK),
    ("KP_STAR", K_KP_STAR),
    ("KP_EQUALS", K_KP_EQUALS),
    ("PAUSE", K_PAUSE),
    // a raw semicolon separates commands
    ("SEMICOLON", ';' as i32),
];

/// The commands `CL_InitKeyCommands` registers.
pub const KEY_COMMANDS: &[&str] = &["bind", "unbind", "unbindall", "bindlist"];

/// `qkey_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QKey {
    pub down: bool,
    /// If > 1, it is autorepeating.
    pub repeats: i32,
    /// `None` = never bound (C `NULL`); unbinding stores `""`.
    pub binding: Option<String>,
}

/// State of this module (C globals of `cl_keys.c`).
#[derive(Debug)]
pub struct Keys {
    /// `keys[MAX_KEYS]`.
    pub keys: Vec<QKey>,
    /// Number of keys held down (`anykeydown`).
    pub anykeydown: i32,
    /// `key_overstrikeMode`.
    pub overstrike: bool,
    /// `historyEditLines`.
    pub history: Vec<Field>,
    /// The last line in the history buffer, not masked.
    pub next_history_line: i32,
    /// The line being displayed from the history buffer (<= next).
    pub history_line: i32,
    /// `g_consoleField`.
    pub console_field: Field,
    /// `g_console_field_width`: set by `CL_InitRenderer` from the video
    /// width.
    pub console_field_width: usize,
    /// `chatField`.
    pub chat_field: Field,
    /// `chat_team`.
    pub chat_team: bool,
    /// `chat_playerNum`: -1 for a normal say.
    pub chat_player_num: i32,
    /// `Sys_GetClipboardData`, installed by the platform layer.
    pub clipboard: Option<fn() -> Option<String>>,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            keys: vec![QKey::default(); MAX_KEYS],
            anykeydown: 0,
            overstrike: false,
            history: vec![Field::default(); COMMAND_HISTORY],
            next_history_line: 0,
            history_line: 0,
            console_field: Field::default(),
            console_field_width: DEFAULT_CONSOLE_FIELD_WIDTH,
            chat_field: Field::default(),
            chat_team: false,
            chat_player_num: -1,
            clipboard: None,
        }
    }
}

/// `field_t`: an edit line (console input, chat, ui fields).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    pub cursor: usize,
    pub scroll: usize,
    pub width_in_chars: usize,
    pub buffer: String,
}

/// The modifier keys `Field_KeyDownEvent` looks at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub command: bool,
}

/// Lowercases an ascii key number (`tolower` on a key).
fn key_lower(key: i32) -> i32 {
    if (b'A' as i32..=b'Z' as i32).contains(&key) { key + 32 } else { key }
}

impl Field {
    /// A cleared field `width` characters wide.
    pub fn with_width(width: usize) -> Self {
        Field { width_in_chars: width, ..Default::default() }
    }

    /// `Field_Clear`.
    pub fn clear(&mut self) {
        self.buffer.clear();
        self.cursor = 0;
        self.scroll = 0;
    }

    fn chars(&self) -> Vec<char> {
        self.buffer.chars().collect()
    }

    /// `Field_KeyDownEvent`: the editing keys that are not characters
    /// (arrows, home/end, delete, insert). Returns true for a paste request
    /// (shift-insert, command-v), which the caller serves with
    /// [`Field::paste`].
    ///
    /// ioq3 fix: the scroll position is recomputed at the end so it always
    /// keeps the cursor visible and never underflows.
    pub fn key_down_event(&mut self, key: i32, mods: KeyMods, overstrike: &mut bool) -> bool {
        if ((key == K_INS || key == K_KP_INS) && mods.shift) || (key == 'v' as i32 && mods.command) {
            return true;
        }
        let mut b = self.chars();
        let len = b.len();
        self.cursor = self.cursor.min(len);
        let lower = key_lower(key);
        if key == K_DEL {
            if self.cursor < len {
                b.remove(self.cursor);
                self.buffer = b.into_iter().collect();
            }
        } else if key == K_RIGHTARROW {
            if self.cursor < len {
                self.cursor += 1;
            }
        } else if key == K_LEFTARROW {
            self.cursor = self.cursor.saturating_sub(1);
        } else if key == K_HOME || (lower == 'a' as i32 && mods.ctrl) {
            self.cursor = 0;
        } else if key == K_END || (lower == 'e' as i32 && mods.ctrl) {
            self.cursor = len;
        } else if key == K_INS {
            *overstrike = !*overstrike;
            return false;
        }
        let len = self.buffer.chars().count();
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        } else if self.cursor >= self.scroll + self.width_in_chars && self.cursor <= len {
            self.scroll = (self.cursor + 1).saturating_sub(self.width_in_chars);
        }
        false
    }

    /// `Field_CharEvent`: a typed character. Returns true for a paste
    /// request (ctrl-v).
    ///
    /// ioq3 fix: the line is limited to `MAX_EDIT_LINE - 2` characters so
    /// the console can still prepend its `\`.
    pub fn char_event(&mut self, ch: i32, overstrike: bool) -> bool {
        const fn ctrl(c: u8) -> i32 {
            (c - b'a' + 1) as i32
        }
        if ch == ctrl(b'v') {
            return true;
        }
        if ch == ctrl(b'c') {
            self.clear();
            return false;
        }
        let mut b = self.chars();
        let len = b.len();
        self.cursor = self.cursor.min(len);
        if ch == ctrl(b'h') {
            // backspace
            if self.cursor > 0 {
                b.remove(self.cursor - 1);
                self.buffer = b.into_iter().collect();
                self.cursor -= 1;
                if self.cursor < self.scroll {
                    self.scroll -= 1;
                }
            }
            return false;
        }
        if ch == ctrl(b'a') {
            self.cursor = 0;
            self.scroll = 0;
            return false;
        }
        if ch == ctrl(b'e') {
            self.cursor = len;
            self.scroll = self.cursor.saturating_sub(self.width_in_chars);
            return false;
        }
        // ignore any other non printable chars
        if ch < 32 {
            return false;
        }
        let Some(c) = char::from_u32(ch as u32) else { return false };
        if overstrike {
            if self.cursor == MAX_EDIT_LINE - 2 {
                return false;
            }
            if self.cursor < len {
                b[self.cursor] = c;
            } else {
                b.push(c);
            }
        } else {
            if len == MAX_EDIT_LINE - 2 {
                return false; // all full
            }
            b.insert(self.cursor, c);
        }
        self.cursor += 1;
        self.buffer = b.into_iter().collect();
        if self.cursor >= self.width_in_chars {
            self.scroll += 1;
        }
        false
    }

    /// `Field_Paste`: inserts `text` as if typed.
    pub fn paste(&mut self, text: &str, overstrike: bool) {
        for c in text.chars() {
            // a pasted ctrl-v doesn't paste again
            let _ = self.char_event(c as i32, overstrike);
        }
    }

    /// `Field_CompleteCommand`: tab completion of the first token against
    /// `candidates` (command and cvar names). Returns the matches to list
    /// when the completion is ambiguous (the caller prints them).
    ///
    /// Unlike the C version this doesn't clobber the current command's
    /// arguments (`Cmd_TokenizeString`).
    pub fn complete_command<'a>(&mut self, candidates: impl Iterator<Item = &'a str> + Clone) -> Vec<String> {
        let original = self.buffer.clone();
        let args = CmdArgs::tokenize(&original);
        let first = args.argv(0);
        let completion = first.strip_prefix(['\\', '/']).unwrap_or(first);
        if completion.is_empty() {
            return Vec::new();
        }
        let completion_len = completion.chars().count();
        let starts_with = |s: &str, prefix: &str, n: usize| {
            s.chars().take(n).map(|c| c.to_ascii_lowercase()).eq(prefix.chars().take(n).map(|c| c.to_ascii_lowercase()))
                && s.chars().count() >= n.min(prefix.chars().count())
        };
        let mut count = 0;
        let mut shortest: Vec<char> = Vec::new();
        for s in candidates.clone() {
            if !starts_with(s, completion, completion_len) {
                continue;
            }
            count += 1;
            if count == 1 {
                shortest = s.chars().collect();
                continue;
            }
            // cut the shortest match to what it has in common with s
            let sc: Vec<char> = s.chars().collect();
            let common = shortest
                .iter()
                .zip(sc.iter())
                .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                .count();
            shortest.truncate(common);
        }
        if count == 0 {
            return Vec::new();
        }
        let shortest: String = shortest.into_iter().collect();

        // the rest of the line after the completed word
        let remaining = |field: &mut Field| match original.find(completion) {
            Some(i) => field.buffer.push_str(&original[i + completion.len()..]),
            None => {
                for i in 1..args.argc() {
                    let a = args.argv(i);
                    field.buffer.push(' ');
                    if a.contains(' ') {
                        field.buffer.push('"');
                        field.buffer.push_str(a);
                        field.buffer.push('"');
                    } else {
                        field.buffer.push_str(a);
                    }
                }
            }
        };

        self.buffer = format!("\\{shortest}");
        if count == 1 {
            if args.argc() == 1 {
                self.buffer.push(' ');
            } else {
                remaining(self);
            }
            self.truncate_to_max();
            self.cursor = self.buffer.chars().count();
            return Vec::new();
        }
        // multiple matches: complete to the shortest and list them
        self.cursor = self.buffer.chars().count();
        remaining(self);
        self.truncate_to_max();
        let n = shortest.chars().count();
        candidates.filter(|s| starts_with(s, &shortest, n)).map(str::to_owned).collect()
    }

    fn truncate_to_max(&mut self) {
        if self.buffer.chars().count() > MAX_EDIT_LINE - 1 {
            self.buffer = self.buffer.chars().take(MAX_EDIT_LINE - 1).collect();
        }
        self.cursor = self.cursor.min(self.buffer.chars().count());
    }
}

/// `Key_StringToKeynum`: a key name ("ENTER", "a", "0x41") to its number,
/// -1 if unknown.
pub fn string_to_keynum(s: &str) -> i32 {
    let b = q3_shared::latin1::encode(s);
    match b.len() {
        0 => return -1,
        1 => return b[0] as i32,
        _ => {}
    }
    // check for hex code
    if b.len() == 4 && b[0] == b'0' && b[1] == b'x' {
        let nibble = |c: u8| match c {
            b'0'..=b'9' => (c - b'0') as i32,
            b'a'..=b'f' => (c - b'a' + 10) as i32,
            _ => 0,
        };
        return nibble(b[2]) * 16 + nibble(b[3]);
    }
    KEY_NAMES.iter().find(|(name, _)| name.eq_ignore_ascii_case(s)).map_or(-1, |&(_, k)| k)
}

/// `Key_KeynumToString`.
pub fn keynum_to_string(keynum: i32) -> String {
    if keynum == -1 {
        return "<KEY NOT FOUND>".to_owned();
    }
    if !(0..=255).contains(&keynum) {
        return "<OUT OF RANGE>".to_owned();
    }
    // printable ascii, except the quote and the command separator
    if keynum > 32 && keynum < 127 && keynum != '"' as i32 && keynum != ';' as i32 {
        return char::from(keynum as u8).to_string();
    }
    if let Some((name, _)) = KEY_NAMES.iter().find(|&&(_, k)| k == keynum) {
        return (*name).to_owned();
    }
    format!("0x{keynum:02x}")
}

/// A key number usable as an index into `keys`.
fn key_index(keynum: i32) -> Option<usize> {
    usize::try_from(keynum).ok().filter(|&k| k < MAX_KEYS)
}

/// Splits a binding into its `;`-separated commands the way
/// `CL_KeyEvent` / `CL_AddKeyUpCommands` walk it: whitespace after a
/// separator is skipped and empty commands are dropped.
fn binding_commands(kb: &str) -> impl Iterator<Item = &str> {
    kb.split(';')
        .enumerate()
        .map(|(i, s)| if i == 0 { s } else { s.trim_start_matches(|c: char| c <= ' ') })
        .filter(|s| !s.is_empty())
}

impl Keys {
    /// The modifier state for the field editors.
    pub fn mods(&self) -> KeyMods {
        KeyMods {
            shift: self.keys[K_SHIFT as usize].down,
            ctrl: self.keys[K_CTRL as usize].down,
            command: self.keys[K_COMMAND as usize].down,
        }
    }

    /// `Key_SetBinding`. The caller marks the config as modified (C:
    /// `cvar_modifiedFlags |= CVAR_ARCHIVE`, done by the commands here).
    ///
    /// ioq3 fix: out of range key numbers are ignored.
    pub fn set_binding(&mut self, keynum: i32, binding: &str) {
        if let Some(k) = key_index(keynum) {
            self.keys[k].binding = Some(binding.to_owned());
        }
    }

    /// `Key_GetBinding`: "" if unbound.
    pub fn get_binding(&self, keynum: i32) -> &str {
        key_index(keynum).and_then(|k| self.keys[k].binding.as_deref()).unwrap_or("")
    }

    /// `Key_GetKey`: the first key bound to `binding`, -1 if none.
    pub fn get_key(&self, binding: &str) -> i32 {
        self.keys
            .iter()
            .position(|k| k.binding.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(binding)))
            .map_or(-1, |i| i as i32)
    }

    /// `Key_IsDown`. ioq3 fix: range checked.
    pub fn is_down(&self, keynum: i32) -> bool {
        key_index(keynum).is_some_and(|k| self.keys[k].down)
    }

    /// `Key_GetOverstrikeMode`.
    pub fn overstrike_mode(&self) -> bool {
        self.overstrike
    }

    /// `Key_SetOverstrikeMode`.
    pub fn set_overstrike_mode(&mut self, state: bool) {
        self.overstrike = state;
    }

    /// `Key_WriteBindings`: the `bind` lines for the config file.
    pub fn write_bindings(&self) -> String {
        let mut out = String::from("unbindall\n");
        for (i, k) in self.keys.iter().enumerate() {
            if let Some(b) = k.binding.as_deref().filter(|b| !b.is_empty()) {
                out.push_str(&format!("bind {} \"{}\"\n", keynum_to_string(i as i32), b));
            }
        }
        out
    }

    /// `Key_Bindlist_f`.
    pub fn bind_list(&self) {
        for (i, k) in self.keys.iter().enumerate() {
            if let Some(b) = k.binding.as_deref().filter(|b| !b.is_empty()) {
                com_printf!("{} \"{}\"\n", keynum_to_string(i as i32), b);
            }
        }
    }

    /// Runs `f` on a field with the clipboard paste wired up.
    fn paste_into(&self, field: &mut Field) {
        if let Some(text) = self.clipboard.and_then(|get| get()) {
            field.paste(&text, self.overstrike);
        }
    }

    /// `Field_KeyDownEvent` on the console field.
    pub fn console_field_key_down(&mut self, key: i32) {
        let mods = self.mods();
        let mut field = std::mem::take(&mut self.console_field);
        if field.key_down_event(key, mods, &mut self.overstrike) {
            self.paste_into(&mut field);
        }
        self.console_field = field;
    }

    /// `Field_KeyDownEvent` on the chat field.
    pub fn chat_field_key_down(&mut self, key: i32) {
        let mods = self.mods();
        let mut field = std::mem::take(&mut self.chat_field);
        if field.key_down_event(key, mods, &mut self.overstrike) {
            self.paste_into(&mut field);
        }
        self.chat_field = field;
    }

    /// `Field_CharEvent` on the console field (`chat == false`) or the
    /// chat field.
    pub fn field_char_event(&mut self, chat: bool, ch: i32) {
        let mut field = std::mem::take(if chat { &mut self.chat_field } else { &mut self.console_field });
        if field.char_event(ch, self.overstrike) {
            self.paste_into(&mut field);
        }
        *(if chat { &mut self.chat_field } else { &mut self.console_field }) = field;
    }
}

impl ClCtx<'_> {
    /// `CL_InitKeyCommands`: registers bind / unbind / unbindall /
    /// bindlist.
    pub fn init_key_commands(&mut self) {
        for &name in KEY_COMMANDS {
            self.com.cmds.add(name, Some(CmdOwner::Client));
        }
    }

    /// Executes a key command registered by `init_key_commands`; false if
    /// `name` isn't one.
    pub fn execute_key_command(&mut self, name: &str) -> bool {
        match name.to_ascii_lowercase().as_str() {
            "bind" => self.key_bind_f(),
            "unbind" => self.key_unbind_f(),
            "unbindall" => {
                // Key_Unbindall_f
                for k in 0..MAX_KEYS {
                    if self.cl.keys.keys[k].binding.is_some() {
                        self.cl.keys.set_binding(k as i32, "");
                    }
                }
                self.com.cvars.modified_flags |= flags::ARCHIVE;
            }
            "bindlist" => self.cl.keys.bind_list(),
            _ => return false,
        }
        true
    }

    /// `Key_Unbind_f`.
    fn key_unbind_f(&mut self) {
        if self.com.args.argc() != 2 {
            com_printf!("unbind <key> : remove commands from a key\n");
            return;
        }
        let b = string_to_keynum(self.com.args.argv(1));
        if b == -1 {
            com_printf!("\"{}\" isn't a valid key\n", self.com.args.argv(1));
            return;
        }
        self.cl.keys.set_binding(b, "");
        self.com.cvars.modified_flags |= flags::ARCHIVE;
    }

    /// `Key_Bind_f`.
    fn key_bind_f(&mut self) {
        let c = self.com.args.argc();
        if c < 2 {
            com_printf!("bind <key> [command] : attach a command to a key\n");
            return;
        }
        let b = string_to_keynum(self.com.args.argv(1));
        if b == -1 {
            com_printf!("\"{}\" isn't a valid key\n", self.com.args.argv(1));
            return;
        }
        if c == 2 {
            match key_index(b).and_then(|k| self.cl.keys.keys[k].binding.as_deref()) {
                Some(kb) => com_printf!("\"{}\" = \"{}\"\n", self.com.args.argv(1), kb),
                None => com_printf!("\"{}\" is not bound\n", self.com.args.argv(1)),
            }
            return;
        }
        // the rest of the command line
        let cmd = (2..c).map(|i| self.com.args.argv(i)).collect::<Vec<_>>().join(" ");
        self.cl.keys.set_binding(b, &cmd);
        self.com.cvars.modified_flags |= flags::ARCHIVE;
    }

    /// `CL_AddKeyUpCommands`: on key release, each `+button` of the
    /// binding becomes `-button key time`; plain commands following a
    /// button command are run again.
    ///
    /// ioq3 fix: the release time is passed in (1.32 printed the address
    /// of the C library's `time` function).
    fn add_key_up_commands(&mut self, key: i32, time: u32) {
        let Some(kb) = key_index(key).and_then(|k| self.cl.keys.keys[k].binding.clone()) else { return };
        let mut keyevent = false;
        for button in binding_commands(&kb) {
            if let Some(rest) = button.strip_prefix('+') {
                // button commands add the key number and time so several
                // sources can be told apart and subframe corrected
                self.com.cbuf.add_text(&format!("-{rest} {key} {}\n", time as i32));
                keyevent = true;
            } else if keyevent {
                // down-only command
                self.com.cbuf.add_text(button);
                self.com.cbuf.add_text("\n");
            }
        }
    }

    /// `CL_Disconnect_f` (cl_main.c), which escape runs to leave a demo or a
    /// connection attempt.
    fn escape_disconnect(&mut self) -> Q3Result<()> {
        self.scr_stop_cinematic();
        self.com.cvars.set("ui_singlePlayerActive", "0");
        if self.cl.cls.state != ConnState::Disconnected && self.cl.cls.state != ConnState::Cinematic {
            // the reason only shows with `developer 1` (handle_error)
            return Err(ComError::new(ErrorKind::Disconnect, "Disconnected from server: escape key"));
        }
        Ok(())
    }

    /// `CL_KeyEvent`: a key went down or up.
    ///
    /// ioq3 fixes: key numbers out of range are ignored; alt-enter toggles
    /// `r_fullscreen` on every platform (1.32: Linux only) and doesn't
    /// repeat while held.
    pub fn key_event(&mut self, key: i32, down: bool, time: u32) -> Q3Result<()> {
        let Some(k) = key_index(key) else { return Ok(()) };
        let mut key = key;

        // update auto-repeat status and BUTTON_ANY status
        {
            let keys = &mut self.cl.keys;
            keys.keys[k].down = down;
            if down {
                keys.keys[k].repeats += 1;
                if keys.keys[k].repeats == 1 {
                    keys.anykeydown += 1;
                }
            } else {
                keys.keys[k].repeats = 0;
                keys.anykeydown = (keys.anykeydown - 1).max(0);
            }
        }

        if key == K_ENTER && down && self.cl.keys.keys[K_ALT as usize].down {
            if self.cl.keys.keys[k].repeats > 1 {
                return Ok(());
            }
            self.key_clear_states()?;
            if self.com.cvars.variable_value("r_fullscreen") == 0.0 {
                com_printf!("Switching to fullscreen rendering\n");
                self.com.cvars.set("r_fullscreen", "1");
            } else {
                com_printf!("Switching to windowed rendering\n");
                self.com.cvars.set("r_fullscreen", "0");
            }
            self.com.cbuf.add_text("vid_restart\n");
            return Ok(());
        }

        // the console key is hardcoded, so it can never be unbound
        if key == '`' as i32 || key == '~' as i32 {
            if down {
                self.con_toggle_console()?;
            }
            return Ok(());
        }

        let catchers = self.cl.cls.key_catchers;
        let state = self.cl.cls.state;

        // any key leaves a demo or cinematic (bound actions still work)
        if down
            && (key < 128 || key == K_MOUSE1)
            && (self.cl.clc.demoplaying || state == ConnState::Cinematic)
            && catchers == 0
            && self.com.cvars.variable_value("com_cameraMode") == 0.0
        {
            self.com.cvars.set("nextdemo", "");
            key = K_ESCAPE;
        }

        // escape is always handled specially
        if key == K_ESCAPE && down {
            if catchers & KEYCATCH_MESSAGE != 0 {
                // clear message mode
                return self.message_key(key);
            }
            // escape always gets out of cgame stuff
            if catchers & KEYCATCH_CGAME != 0 {
                self.cl.cls.key_catchers &= !KEYCATCH_CGAME;
                self.call_cgame(&[CG_EVENT_HANDLING, CGAME_EVENT_NONE])?;
                return Ok(());
            }
            if catchers & KEYCATCH_UI == 0 {
                if state == ConnState::Active && !self.cl.clc.demoplaying {
                    self.call_ui(&[UI_SET_ACTIVE_MENU, UIMENU_INGAME])?;
                } else {
                    self.escape_disconnect()?;
                    self.cl.snd.stop_all_sounds();
                    self.call_ui(&[UI_SET_ACTIVE_MENU, UIMENU_MAIN])?;
                }
                return Ok(());
            }
            self.call_ui(&[UI_KEY_EVENT, key, down as i32])?;
            return Ok(());
        }

        // key up events only perform actions if the binding is a button
        // command (leading +); they are processed even in console and menu
        // mode so an action started before a mode switch stops
        if !down {
            self.add_key_up_commands(key, time);
            if catchers & KEYCATCH_UI != 0 && self.cl.uivm.is_some() {
                self.call_ui(&[UI_KEY_EVENT, key, 0])?;
            } else if catchers & KEYCATCH_CGAME != 0 && self.cl.cgvm.is_some() {
                self.call_cgame(&[CG_KEY_EVENT, key, 0])?;
            }
            return Ok(());
        }

        // distribute the key down event to the appropriate handler
        if catchers & KEYCATCH_CONSOLE != 0 {
            self.console_key(key)?;
        } else if catchers & KEYCATCH_UI != 0 {
            if self.cl.uivm.is_some() {
                self.call_ui(&[UI_KEY_EVENT, key, 1])?;
            }
        } else if catchers & KEYCATCH_CGAME != 0 {
            if self.cl.cgvm.is_some() {
                self.call_cgame(&[CG_KEY_EVENT, key, 1])?;
            }
        } else if catchers & KEYCATCH_MESSAGE != 0 {
            self.message_key(key)?;
        } else if state == ConnState::Disconnected {
            self.console_key(key)?;
        } else {
            // send the bound action
            match self.cl.keys.keys[k].binding.clone() {
                None => {
                    if key >= 200 {
                        com_printf!("{} is unbound, use controls menu to set.\n", keynum_to_string(key));
                    }
                }
                Some(kb) if kb.starts_with('+') => {
                    for button in binding_commands(&kb) {
                        if button.starts_with('+') {
                            self.com.cbuf.add_text(&format!("{button} {key} {}\n", time as i32));
                        } else {
                            // down-only command
                            self.com.cbuf.add_text(button);
                            self.com.cbuf.add_text("\n");
                        }
                    }
                }
                Some(kb) => {
                    // down-only command
                    self.com.cbuf.add_text(&kb);
                    self.com.cbuf.add_text("\n");
                }
            }
        }
        Ok(())
    }

    /// `CL_CharEvent`: a typed character.
    ///
    /// ioq3 fix: DEL (127) is not a printable character.
    pub fn char_event(&mut self, key: i32) -> Q3Result<()> {
        // the console key should never be used as a char
        if key == '`' as i32 || key == '~' as i32 || key == 127 {
            return Ok(());
        }
        let catchers = self.cl.cls.key_catchers;
        if catchers & KEYCATCH_CONSOLE != 0 {
            self.cl.keys.field_char_event(false, key);
        } else if catchers & KEYCATCH_UI != 0 {
            // Retail UI_KEY_EVENT has an eight-bit character payload.
            // Keep the extension below K_CHAR_FLAG and local to the native UI.
            let payload = if key < 256 {
                key
            } else if self.cl.uivm.as_ref().is_some_and(|ui| ui.is_native())
                && let Some(slot) = char::from_u32(key as u32).and_then(q3_shared::charset::cyrillic_slot)
            {
                256 + i32::from(slot)
            } else {
                return Ok(());
            };
            self.call_ui(&[UI_KEY_EVENT, payload | K_CHAR_FLAG, 1])?;
        } else if catchers & KEYCATCH_MESSAGE != 0 {
            self.cl.keys.field_char_event(true, key);
        } else if self.cl.cls.state == ConnState::Disconnected {
            self.cl.keys.field_char_event(false, key);
        }
        Ok(())
    }

    /// `Key_ClearStates`.
    pub fn key_clear_states(&mut self) -> Q3Result<()> {
        self.cl.keys.anykeydown = 0;
        for k in 0..MAX_KEYS {
            if self.cl.keys.keys[k].down {
                self.key_event(k as i32, false, 0)?;
            }
            self.cl.keys.keys[k].down = false;
            self.cl.keys.keys[k].repeats = 0;
        }
        Ok(())
    }

    /// `Key_GetCatcher`.
    pub fn key_get_catcher(&self) -> i32 {
        self.cl.cls.key_catchers
    }

    /// `Key_SetCatcher`.
    pub fn key_set_catcher(&mut self, catcher: i32) {
        self.cl.cls.key_catchers = catcher;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_round_trip() {
        for k in 0..256 {
            let name = keynum_to_string(k);
            assert_eq!(string_to_keynum(&name), k, "key {k} -> {name}");
        }
        assert_eq!(string_to_keynum("enter"), K_ENTER);
        assert_eq!(string_to_keynum("MOUSE1"), K_MOUSE1);
        assert_eq!(string_to_keynum("JOY32"), K_JOY1 + 31);
        assert_eq!(string_to_keynum("AUX16"), K_AUX1 + 15);
        assert_eq!(string_to_keynum("0x41"), 0x41);
        assert_eq!(string_to_keynum("a"), 'a' as i32);
        assert_eq!(string_to_keynum("nonsense"), -1);
        assert_eq!(string_to_keynum(""), -1);
        assert_eq!(keynum_to_string(';' as i32), "SEMICOLON");
        assert_eq!(keynum_to_string('"' as i32), "0x22");
        assert_eq!(keynum_to_string(-1), "<KEY NOT FOUND>");
        assert_eq!(keynum_to_string(300), "<OUT OF RANGE>");
        assert_eq!(K_AUX1 + 16, K_LAST_KEY);
    }

    #[test]
    fn bindings() {
        let mut keys = Keys::default();
        assert_eq!(keys.get_binding(K_SPACE), "");
        keys.set_binding(K_SPACE, "+moveup");
        keys.set_binding('w' as i32, "+forward");
        keys.set_binding(K_F1, "");
        assert_eq!(keys.get_binding(K_SPACE), "+moveup");
        assert_eq!(keys.get_key("+FORWARD"), 'w' as i32);
        assert_eq!(keys.get_key("nothing"), -1);
        assert_eq!(keys.write_bindings(), "unbindall\nbind SPACE \"+moveup\"\nbind w \"+forward\"\n");
        keys.set_binding(999, "x");
        assert!(!keys.is_down(999) && !keys.is_down(-1));
    }

    #[test]
    fn binding_split() {
        let v: Vec<_> = binding_commands("+attack; echo hi;; +zoom;").collect();
        assert_eq!(v, ["+attack", "echo hi", "+zoom"]);
    }

    #[test]
    fn field_editing() {
        let mut f = Field::with_width(10);
        let mut ov = false;
        for c in "hello".chars() {
            f.char_event(c as i32, ov);
        }
        assert_eq!((f.buffer.as_str(), f.cursor), ("hello", 5));
        f.key_down_event(K_LEFTARROW, KeyMods::default(), &mut ov);
        f.key_down_event(K_LEFTARROW, KeyMods::default(), &mut ov);
        f.char_event('X' as i32, ov);
        assert_eq!((f.buffer.as_str(), f.cursor), ("helXlo", 4));
        f.char_event(8, ov); // ctrl-h
        assert_eq!((f.buffer.as_str(), f.cursor), ("hello", 3));
        f.key_down_event(K_DEL, KeyMods::default(), &mut ov);
        assert_eq!(f.buffer, "helo");
        f.key_down_event(K_INS, KeyMods::default(), &mut ov);
        assert!(ov);
        f.char_event('L' as i32, ov);
        assert_eq!((f.buffer.as_str(), f.cursor), ("helL", 4));
        f.char_event('!' as i32, ov);
        assert_eq!(f.buffer, "helL!");
        f.key_down_event(K_HOME, KeyMods::default(), &mut ov);
        assert_eq!(f.cursor, 0);
        f.key_down_event('e' as i32, KeyMods { ctrl: true, ..Default::default() }, &mut ov);
        assert_eq!(f.cursor, 5);
        assert!(f.key_down_event(K_INS, KeyMods { shift: true, ..Default::default() }, &mut ov));
        assert!(f.char_event(22, ov)); // ctrl-v
        f.char_event(3, ov); // ctrl-c
        assert_eq!((f.buffer.as_str(), f.cursor, f.scroll), ("", 0, 0));
        // control chars are ignored, the line has a maximum length
        f.char_event(1, false);
        for _ in 0..300 {
            f.char_event('a' as i32, false);
        }
        assert_eq!(f.buffer.len(), MAX_EDIT_LINE - 2);
        assert!(f.cursor >= f.scroll && f.cursor - f.scroll <= f.width_in_chars);
        // scrolling keeps the cursor visible
        f.key_down_event(K_HOME, KeyMods::default(), &mut ov);
        f.key_down_event(K_RIGHTARROW, KeyMods::default(), &mut ov);
        assert_eq!((f.cursor, f.scroll), (1, 0));
    }

    #[test]
    fn completion() {
        let names = ["map", "map_restart", "maxclients", "quit"];
        let mut f = Field::with_width(78);
        f.buffer = "qu".into();
        assert!(f.complete_command(names.iter().copied()).is_empty());
        assert_eq!((f.buffer.as_str(), f.cursor), ("\\quit ", 6));
        f.buffer = "/map_r q3dm17".into();
        f.complete_command(names.iter().copied());
        assert_eq!(f.buffer, "\\map_restart q3dm17");
        f.buffer = "ma".into();
        let list = f.complete_command(names.iter().copied());
        assert_eq!(f.buffer, "\\ma");
        assert_eq!(list, ["map", "map_restart", "maxclients"]);
        f.buffer = "zz".into();
        assert!(f.complete_command(names.iter().copied()).is_empty());
        assert_eq!(f.buffer, "zz");
    }
}
