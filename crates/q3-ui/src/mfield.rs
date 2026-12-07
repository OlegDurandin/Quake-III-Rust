//! Port of `code/q3_ui/ui_mfield.c`: edit fields (`mfield_t`) and the
//! field menu item.

use q3_common::error::Q3Result;
use q3_shared::math::Vec4;

use crate::local::keys::*;
use crate::local::*;
use crate::UiImport;

/// `MField_Draw`: handles horizontal scrolling and cursor blinking; `x`,
/// `y` are in virtual pixels.
#[allow(clippy::too_many_arguments)]
pub fn mfield_draw(
    uis: &UiStatic,
    imp: &mut dyn UiImport,
    edit: &mut MField,
    mut x: i32,
    y: i32,
    mut style: i32,
    color: Vec4,
) -> Q3Result<()> {
    let mut draw_len = edit.width_in_chars;
    let len = edit.len() as i32 + 1;

    // guarantee that cursor will be visible
    let prestep = if len <= draw_len {
        0
    } else {
        if edit.scroll + draw_len > len {
            edit.scroll = len - draw_len;
            if edit.scroll < 0 {
                edit.scroll = 0;
            }
        }
        edit.scroll
    };

    if prestep + draw_len > len {
        draw_len = len - prestep;
    }

    // extract <drawLen> characters from the field at <prestep>
    if draw_len as usize >= q3_shared::MAX_STRING_CHARS {
        return Err(imp.error("drawLen >= MAX_STRING_CHARS"));
    }
    let start = prestep.clamp(0, MAX_EDIT_LINE as i32) as usize;
    let end = (prestep + draw_len).clamp(start as i32, MAX_EDIT_LINE as i32) as usize;
    let s: String = edit.buffer[start..end].iter().take_while(|&&c| c != '\0').collect();

    uis.draw_string(imp, x, y, &s, style, color);

    // draw the cursor
    if style & UI_PULSE == 0 {
        return Ok(());
    }

    let cursor_char = if imp.key_get_overstrike_mode() { 11 } else { 10 };

    style &= !UI_PULSE;
    style |= UI_BLINK;

    let charw = if style & UI_SMALLFONT != 0 {
        SMALLCHAR_WIDTH
    } else if style & UI_GIANTFONT != 0 {
        GIANTCHAR_WIDTH
    } else {
        BIGCHAR_WIDTH
    };

    let slen = s.chars().count() as i32;
    if style & UI_CENTER != 0 {
        x -= slen * charw / 2;
    } else if style & UI_RIGHT != 0 {
        x -= slen * charw;
    }

    uis.draw_char(imp, x + (edit.cursor - prestep) * charw, y, cursor_char, style & !(UI_CENTER | UI_RIGHT), color);
    Ok(())
}

/// `MField_Paste`.
pub fn mfield_paste(imp: &mut dyn UiImport, edit: &mut MField) {
    // the C buffer holds 63 characters
    let paste = imp.get_clipboard_data();

    // send as if typed, so insert / overstrike works properly
    for c in paste.chars().take(63).take_while(|&c| c != '\0') {
        mfield_char_event(imp, edit, c as i32);
    }
}

/// `MField_KeyDownEvent`: the line editing keys (the printable characters
/// come as char events).
pub fn mfield_key_down_event(imp: &mut dyn UiImport, edit: &mut MField, key: i32) {
    // shift-insert is paste
    if (key == K_INS || key == K_KP_INS) && imp.key_is_down(K_SHIFT) {
        mfield_paste(imp, edit);
        return;
    }

    let len = edit.len() as i32;

    if key == K_DEL || key == K_KP_DEL {
        if edit.cursor < len {
            let c = edit.cursor as usize;
            edit.buffer.copy_within(c + 1..=len as usize, c);
        }
        return;
    }

    if key == K_RIGHTARROW || key == K_KP_RIGHTARROW {
        if edit.cursor < len {
            edit.cursor += 1;
        }
        if edit.cursor >= edit.scroll + edit.width_in_chars && edit.cursor <= len {
            edit.scroll += 1;
        }
        return;
    }

    if key == K_LEFTARROW || key == K_KP_LEFTARROW {
        if edit.cursor > 0 {
            edit.cursor -= 1;
        }
        if edit.cursor < edit.scroll {
            edit.scroll -= 1;
        }
        return;
    }

    let lower = if (0..256).contains(&key) { (key as u8).to_ascii_lowercase() as i32 } else { key };
    if key == K_HOME || key == K_KP_HOME || (lower == 'a' as i32 && imp.key_is_down(K_CTRL)) {
        edit.cursor = 0;
        edit.scroll = 0;
        return;
    }

    if key == K_END || key == K_KP_END || (lower == 'e' as i32 && imp.key_is_down(K_CTRL)) {
        edit.cursor = len;
        edit.scroll = (len - edit.width_in_chars + 1).max(0);
        return;
    }

    if key == K_INS || key == K_KP_INS {
        let mode = imp.key_get_overstrike_mode();
        imp.key_set_overstrike_mode(!mode);
    }
}

/// `ctrl-<c>`.
const fn ctrl(c: u8) -> i32 {
    (c - b'a' + 1) as i32
}

/// `MField_CharEvent`.
/// ioq3 fix: insert text when overstrike mode is off.
pub fn mfield_char_event(imp: &mut dyn UiImport, edit: &mut MField, ch: i32) {
    if ch == ctrl(b'v') {
        // ctrl-v is paste
        mfield_paste(imp, edit);
        return;
    }

    if ch == ctrl(b'c') {
        // ctrl-c clears the field
        mfield_clear(edit);
        return;
    }

    let len = edit.len() as i32;

    if ch == ctrl(b'h') {
        // ctrl-h is backspace
        if edit.cursor > 0 {
            let c = edit.cursor as usize;
            edit.buffer.copy_within(c..=len as usize, c - 1);
            edit.cursor -= 1;
            if edit.cursor < edit.scroll {
                edit.scroll -= 1;
            }
        }
        return;
    }

    if ch == ctrl(b'a') {
        // ctrl-a is home
        edit.cursor = 0;
        edit.scroll = 0;
        return;
    }

    if ch == ctrl(b'e') {
        // ctrl-e is end
        edit.cursor = len;
        edit.scroll = (edit.cursor - edit.width_in_chars + 1).max(0);
        return;
    }

    // ignore any other non printable chars
    if ch < 32 {
        return;
    }

    let max = MAX_EDIT_LINE as i32 - 1;
    if imp.key_get_overstrike_mode() {
        if edit.cursor == max || (edit.maxchars != 0 && edit.cursor >= edit.maxchars) {
            return;
        }
    } else {
        // insert mode
        if len == max || (edit.maxchars != 0 && len >= edit.maxchars) {
            return;
        }
        let c = edit.cursor as usize;
        edit.buffer.copy_within(c..=len as usize, c + 1);
    }

    edit.buffer[edit.cursor as usize] = char::from_u32(ch as u32).unwrap_or('?');
    if edit.maxchars == 0 || edit.cursor < edit.maxchars - 1 {
        edit.cursor += 1;
    }

    if edit.cursor >= edit.width_in_chars {
        edit.scroll += 1;
    }

    if edit.cursor == len + 1 {
        edit.buffer[edit.cursor as usize] = '\0';
    }
}

/// `MField_Clear`.
pub fn mfield_clear(edit: &mut MField) {
    edit.buffer[0] = '\0';
    edit.cursor = 0;
    edit.scroll = 0;
}

/// `MenuField_Init`.
pub fn menu_field_init(m: &mut MenuItem) {
    let g = &m.generic;
    let (w, h) = if g.flags & QMF_SMALLFONT != 0 {
        (SMALLCHAR_WIDTH, SMALLCHAR_HEIGHT)
    } else {
        (BIGCHAR_WIDTH, BIGCHAR_HEIGHT)
    };

    let l = g.name.as_deref().map_or(0, |n| (n.chars().count() as i32 + 1) * w);

    let field = m.field_mut();
    mfield_clear(field);
    let width_in_chars = field.width_in_chars;

    let g = &mut m.generic;
    g.left = g.x - l;
    g.top = g.y;
    g.right = g.x + w + width_in_chars * w;
    g.bottom = g.y + h;
}

/// `MenuField_Draw`.
pub fn menu_field_draw(uis: &UiStatic, imp: &mut dyn UiImport, cursor: i32, f: &mut MenuItem) -> Q3Result<()> {
    let g = &f.generic;
    let (x, y) = (g.x, g.y);

    let (w, mut style) = if g.flags & QMF_SMALLFONT != 0 {
        (SMALLCHAR_WIDTH, UI_SMALLFONT)
    } else {
        (BIGCHAR_WIDTH, UI_BIGFONT)
    };

    let focus = cursor == g.menu_position;
    if focus {
        style |= UI_PULSE;
    }

    let color = if g.flags & QMF_GRAYED != 0 {
        TEXT_COLOR_DISABLED
    } else if focus {
        TEXT_COLOR_HIGHLIGHT
    } else {
        TEXT_COLOR_NORMAL
    };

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
        uis.draw_char(imp, x, y, 13, UI_CENTER | UI_BLINK | style, color);
    }

    if let Some(name) = &g.name {
        uis.draw_string(imp, x - w, y, name, style | UI_RIGHT, color);
    }

    mfield_draw(uis, imp, f.field_mut(), x + w, y, style, color)
}

/// `MenuField_Key`: `key` may be changed (enter moves to the next item as
/// a tab). Returns the buzz sound for a letter in a numbers-only field.
pub fn menu_field_key(imp: &mut dyn UiImport, buzz_sound: SfxHandle, m: &mut MenuItem, key: &mut i32) -> SfxHandle {
    let mut keycode = *key;

    match keycode {
        K_KP_ENTER | K_ENTER | K_JOY1 | K_JOY2 | K_JOY3 | K_JOY4 => {
            // have enter go to next cursor point
            *key = K_TAB;
        }

        K_TAB | K_KP_DOWNARROW | K_DOWNARROW | K_KP_UPARROW | K_UPARROW => {}

        _ => {
            if keycode & K_CHAR_FLAG != 0 {
                keycode &= !K_CHAR_FLAG;
                if let Some(c) = keycode.checked_sub(256).and_then(|n| u8::try_from(n).ok()).and_then(q3_shared::charset::cyrillic_char) {
                    keycode = c as i32;
                }
                let flags = m.generic.flags;
                let is = |f: fn(&u8) -> bool| (0..256).contains(&keycode) && f(&(keycode as u8));

                if flags & QMF_UPPERCASE != 0 && is(u8::is_ascii_lowercase) {
                    keycode -= ('a' as i32) - ('A' as i32);
                } else if flags & QMF_LOWERCASE != 0 && is(u8::is_ascii_uppercase) {
                    keycode -= ('A' as i32) - ('a' as i32);
                } else if flags & QMF_NUMBERSONLY != 0 && (is(u8::is_ascii_alphabetic) || keycode > 255) {
                    return buzz_sound;
                }

                mfield_char_event(imp, m.field_mut(), keycode);
            } else {
                mfield_key_down_event(imp, m.field_mut(), keycode);
            }
        }
    }

    0
}
