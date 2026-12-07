//! winit keys and buttons → Quake 3 key numbers.
//!
//! Port of `IN_TranslateSDLToQ3Key` (ioq3 `code/sdl/sdl_input.c`), with the
//! layout policy of the retail Windows client (`MapKey` in
//! `win32/win_wndproc.c`): keys are numbered by their *position* on a US
//! keyboard, so default binds (`w a s d`, `` ` `` for the console) work on
//! any layout. Keys the US table doesn't have fall back to the layout's
//! character when it is plain ASCII, like ioq3's `keysym->sym` path.
//! Typed text is separate: it comes from the layout as char events.

use q3_client::keys::*;
use winit::event::MouseButton;
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};

/// The console key: hardcoded in `CL_KeyEvent`, it can't be bound or
/// generate characters.
pub const CONSOLE_KEY: i32 = '`' as i32;

/// `IN_TranslateSDLToQ3Key`: the Q3 key number for a physical key, falling
/// back to the logical key; `None` for keys Quake 3 has no number for.
pub fn translate_key(physical: PhysicalKey, logical: &Key) -> Option<i32> {
    if let PhysicalKey::Code(code) = physical
        && let Some(k) = keycode_to_q3(code)
    {
        return Some(k);
    }
    match logical {
        Key::Character(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if (' '..'\x7f').contains(&c) => Some(c.to_ascii_lowercase() as i32),
                _ => None,
            }
        }
        Key::Named(n) => named_key_to_q3(*n),
        _ => None,
    }
}

/// A physical key (US layout position) → Q3 key number.
pub fn keycode_to_q3(code: KeyCode) -> Option<i32> {
    use KeyCode as C;
    let ascii = |c: u8| Some(c as i32);
    match code {
        C::KeyA => ascii(b'a'),
        C::KeyB => ascii(b'b'),
        C::KeyC => ascii(b'c'),
        C::KeyD => ascii(b'd'),
        C::KeyE => ascii(b'e'),
        C::KeyF => ascii(b'f'),
        C::KeyG => ascii(b'g'),
        C::KeyH => ascii(b'h'),
        C::KeyI => ascii(b'i'),
        C::KeyJ => ascii(b'j'),
        C::KeyK => ascii(b'k'),
        C::KeyL => ascii(b'l'),
        C::KeyM => ascii(b'm'),
        C::KeyN => ascii(b'n'),
        C::KeyO => ascii(b'o'),
        C::KeyP => ascii(b'p'),
        C::KeyQ => ascii(b'q'),
        C::KeyR => ascii(b'r'),
        C::KeyS => ascii(b's'),
        C::KeyT => ascii(b't'),
        C::KeyU => ascii(b'u'),
        C::KeyV => ascii(b'v'),
        C::KeyW => ascii(b'w'),
        C::KeyX => ascii(b'x'),
        C::KeyY => ascii(b'y'),
        C::KeyZ => ascii(b'z'),
        C::Digit0 => ascii(b'0'),
        C::Digit1 => ascii(b'1'),
        C::Digit2 => ascii(b'2'),
        C::Digit3 => ascii(b'3'),
        C::Digit4 => ascii(b'4'),
        C::Digit5 => ascii(b'5'),
        C::Digit6 => ascii(b'6'),
        C::Digit7 => ascii(b'7'),
        C::Digit8 => ascii(b'8'),
        C::Digit9 => ascii(b'9'),
        C::Backquote => Some(CONSOLE_KEY),
        C::Minus => ascii(b'-'),
        C::Equal => ascii(b'='),
        C::BracketLeft => ascii(b'['),
        C::BracketRight => ascii(b']'),
        C::Backslash => ascii(b'\\'),
        C::Semicolon => ascii(b';'),
        C::Quote => ascii(b'\''),
        C::Comma => ascii(b','),
        C::Period => ascii(b'.'),
        C::Slash => ascii(b'/'),
        C::Space => Some(K_SPACE),
        C::Tab => Some(K_TAB),
        C::Enter => Some(K_ENTER),
        C::Escape => Some(K_ESCAPE),
        C::Backspace => Some(K_BACKSPACE),
        C::CapsLock => Some(K_CAPSLOCK),
        C::Pause => Some(K_PAUSE),
        C::Power => Some(K_POWER),
        C::ShiftLeft | C::ShiftRight => Some(K_SHIFT),
        C::ControlLeft | C::ControlRight => Some(K_CTRL),
        C::AltLeft | C::AltRight => Some(K_ALT),
        // the Apple command key (macosx_input.m); 1.32 has no K_SUPER
        C::SuperLeft | C::SuperRight if cfg!(target_os = "macos") => Some(K_COMMAND),
        C::ArrowUp => Some(K_UPARROW),
        C::ArrowDown => Some(K_DOWNARROW),
        C::ArrowLeft => Some(K_LEFTARROW),
        C::ArrowRight => Some(K_RIGHTARROW),
        C::Insert => Some(K_INS),
        C::Delete => Some(K_DEL),
        C::Home => Some(K_HOME),
        C::End => Some(K_END),
        C::PageUp => Some(K_PGUP),
        C::PageDown => Some(K_PGDN),
        C::F1 => Some(K_F1),
        C::F2 => Some(K_F2),
        C::F3 => Some(K_F3),
        C::F4 => Some(K_F4),
        C::F5 => Some(K_F5),
        C::F6 => Some(K_F6),
        C::F7 => Some(K_F7),
        C::F8 => Some(K_F8),
        C::F9 => Some(K_F9),
        C::F10 => Some(K_F10),
        C::F11 => Some(K_F11),
        C::F12 => Some(K_F12),
        C::F13 => Some(K_F13),
        C::F14 => Some(K_F14),
        C::F15 => Some(K_F15),
        // the keypad always reports its navigation keys, whatever numlock
        // says, like the retail scancode tables
        C::Numpad7 => Some(K_KP_HOME),
        C::Numpad8 => Some(K_KP_UPARROW),
        C::Numpad9 => Some(K_KP_PGUP),
        C::Numpad4 => Some(K_KP_LEFTARROW),
        C::Numpad5 => Some(K_KP_5),
        C::Numpad6 => Some(K_KP_RIGHTARROW),
        C::Numpad1 => Some(K_KP_END),
        C::Numpad2 => Some(K_KP_DOWNARROW),
        C::Numpad3 => Some(K_KP_PGDN),
        C::Numpad0 => Some(K_KP_INS),
        C::NumpadDecimal => Some(K_KP_DEL),
        C::NumpadEnter => Some(K_KP_ENTER),
        C::NumpadDivide => Some(K_KP_SLASH),
        C::NumpadMultiply => Some(K_KP_STAR),
        C::NumpadSubtract => Some(K_KP_MINUS),
        C::NumpadAdd => Some(K_KP_PLUS),
        C::NumpadEqual => Some(K_KP_EQUALS),
        C::NumLock => Some(K_KP_NUMLOCK),
        _ => None,
    }
}

/// Named logical keys for physical keys the table above doesn't know
/// (unidentified scancodes on some platforms).
fn named_key_to_q3(n: NamedKey) -> Option<i32> {
    use NamedKey as N;
    Some(match n {
        N::Enter => K_ENTER,
        N::Tab => K_TAB,
        N::Space => K_SPACE,
        N::Escape => K_ESCAPE,
        N::Backspace => K_BACKSPACE,
        N::Delete => K_DEL,
        N::Insert => K_INS,
        N::Home => K_HOME,
        N::End => K_END,
        N::PageUp => K_PGUP,
        N::PageDown => K_PGDN,
        N::ArrowUp => K_UPARROW,
        N::ArrowDown => K_DOWNARROW,
        N::ArrowLeft => K_LEFTARROW,
        N::ArrowRight => K_RIGHTARROW,
        N::Shift => K_SHIFT,
        N::Control => K_CTRL,
        N::Alt => K_ALT,
        N::CapsLock => K_CAPSLOCK,
        N::Pause => K_PAUSE,
        N::Power => K_POWER,
        _ => return None,
    })
}

/// Mouse buttons (`IN_ProcessEvents`: left, right, middle, back, forward;
/// other buttons go to the aux keys).
pub fn mouse_button_to_q3(b: MouseButton) -> i32 {
    match b {
        MouseButton::Left => K_MOUSE1,
        MouseButton::Right => K_MOUSE2,
        MouseButton::Middle => K_MOUSE3,
        MouseButton::Back => K_MOUSE4,
        MouseButton::Forward => K_MOUSE5,
        // winit numbers the extra buttons from 0 like the platform does;
        // buttons 0-4 are the ones above
        MouseButton::Other(n) => K_AUX1 + (n.saturating_sub(5) % 16) as i32,
    }
}

/// `CTRL(a)`: the control character of a letter.
pub fn ctrl(c: i32) -> i32 {
    c - 'a' as i32 + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::{NativeKeyCode, SmolStr};

    fn phys(code: KeyCode) -> Option<i32> {
        translate_key(PhysicalKey::Code(code), &Key::Unidentified(winit::keyboard::NativeKey::Unidentified))
    }

    #[test]
    fn letters_and_digits_are_lowercase_ascii() {
        assert_eq!(phys(KeyCode::KeyA), Some('a' as i32));
        assert_eq!(phys(KeyCode::KeyZ), Some('z' as i32));
        assert_eq!(phys(KeyCode::KeyW), Some('w' as i32));
        assert_eq!(phys(KeyCode::Digit0), Some('0' as i32));
        assert_eq!(phys(KeyCode::Digit9), Some('9' as i32));
    }

    #[test]
    fn punctuation_follows_the_us_layout() {
        for (code, c) in [
            (KeyCode::Minus, '-'),
            (KeyCode::Equal, '='),
            (KeyCode::BracketLeft, '['),
            (KeyCode::BracketRight, ']'),
            (KeyCode::Backslash, '\\'),
            (KeyCode::Semicolon, ';'),
            (KeyCode::Quote, '\''),
            (KeyCode::Comma, ','),
            (KeyCode::Period, '.'),
            (KeyCode::Slash, '/'),
            (KeyCode::Backquote, '`'),
        ] {
            assert_eq!(phys(code), Some(c as i32), "{code:?}");
        }
    }

    #[test]
    fn special_keys() {
        assert_eq!(phys(KeyCode::Escape), Some(K_ESCAPE));
        assert_eq!(phys(KeyCode::Enter), Some(K_ENTER));
        assert_eq!(phys(KeyCode::Tab), Some(K_TAB));
        assert_eq!(phys(KeyCode::Space), Some(K_SPACE));
        assert_eq!(phys(KeyCode::Backspace), Some(K_BACKSPACE));
        assert_eq!(phys(KeyCode::ShiftLeft), Some(K_SHIFT));
        assert_eq!(phys(KeyCode::ShiftRight), Some(K_SHIFT));
        assert_eq!(phys(KeyCode::ControlRight), Some(K_CTRL));
        assert_eq!(phys(KeyCode::AltLeft), Some(K_ALT));
        assert_eq!(phys(KeyCode::ArrowUp), Some(K_UPARROW));
        assert_eq!(phys(KeyCode::ArrowLeft), Some(K_LEFTARROW));
        assert_eq!(phys(KeyCode::PageDown), Some(K_PGDN));
        assert_eq!(phys(KeyCode::Delete), Some(K_DEL));
        assert_eq!(phys(KeyCode::F1), Some(K_F1));
        assert_eq!(phys(KeyCode::F12), Some(K_F12));
        assert_eq!(phys(KeyCode::F15), Some(K_F15));
        assert_eq!(phys(KeyCode::F16), None);
        let super_key = if cfg!(target_os = "macos") { Some(K_COMMAND) } else { None };
        assert_eq!(phys(KeyCode::SuperLeft), super_key);
    }

    #[test]
    fn keypad() {
        assert_eq!(phys(KeyCode::Numpad7), Some(K_KP_HOME));
        assert_eq!(phys(KeyCode::Numpad8), Some(K_KP_UPARROW));
        assert_eq!(phys(KeyCode::Numpad5), Some(K_KP_5));
        assert_eq!(phys(KeyCode::Numpad0), Some(K_KP_INS));
        assert_eq!(phys(KeyCode::NumpadDecimal), Some(K_KP_DEL));
        assert_eq!(phys(KeyCode::NumpadEnter), Some(K_KP_ENTER));
        assert_eq!(phys(KeyCode::NumpadAdd), Some(K_KP_PLUS));
        assert_eq!(phys(KeyCode::NumpadSubtract), Some(K_KP_MINUS));
        assert_eq!(phys(KeyCode::NumpadMultiply), Some(K_KP_STAR));
        assert_eq!(phys(KeyCode::NumpadDivide), Some(K_KP_SLASH));
        assert_eq!(phys(KeyCode::NumpadEqual), Some(K_KP_EQUALS));
        assert_eq!(phys(KeyCode::NumLock), Some(K_KP_NUMLOCK));
    }

    #[test]
    fn mapped_keys_are_valid_bindable_numbers() {
        let codes = [
            KeyCode::KeyA,
            KeyCode::KeyQ,
            KeyCode::Digit5,
            KeyCode::Backquote,
            KeyCode::Slash,
            KeyCode::Tab,
            KeyCode::CapsLock,
            KeyCode::Pause,
            KeyCode::Insert,
            KeyCode::End,
            KeyCode::F7,
            KeyCode::Numpad3,
            KeyCode::NumLock,
            KeyCode::Power,
        ];
        for code in codes {
            let k = keycode_to_q3(code).unwrap_or_else(|| panic!("{code:?} unmapped"));
            assert!(k > 0 && k < K_LAST_KEY, "{code:?} -> {k}");
            assert!(!keynum_to_string(k).is_empty(), "{code:?}");
            assert_eq!(string_to_keynum(&keynum_to_string(k)), k, "{code:?}");
        }
    }

    #[test]
    fn unknown_physical_keys_fall_back_to_the_layout() {
        let unknown = PhysicalKey::Unidentified(NativeKeyCode::Unidentified);
        assert_eq!(translate_key(unknown, &Key::Character(SmolStr::new("Q"))), Some('q' as i32));
        assert_eq!(translate_key(unknown, &Key::Character(SmolStr::new("<"))), Some('<' as i32));
        assert_eq!(translate_key(unknown, &Key::Character(SmolStr::new("é"))), None);
        assert_eq!(translate_key(unknown, &Key::Named(NamedKey::Escape)), Some(K_ESCAPE));
        assert_eq!(translate_key(PhysicalKey::Code(KeyCode::IntlBackslash), &Key::Character(SmolStr::new("<"))), Some('<' as i32));
        // the physical key wins over the layout (AZERTY 'a' is at US 'q')
        assert_eq!(translate_key(PhysicalKey::Code(KeyCode::KeyQ), &Key::Character(SmolStr::new("a"))), Some('q' as i32));
    }

    #[test]
    fn mouse_buttons() {
        assert_eq!(mouse_button_to_q3(MouseButton::Left), K_MOUSE1);
        assert_eq!(mouse_button_to_q3(MouseButton::Right), K_MOUSE2);
        assert_eq!(mouse_button_to_q3(MouseButton::Middle), K_MOUSE3);
        assert_eq!(mouse_button_to_q3(MouseButton::Back), K_MOUSE4);
        assert_eq!(mouse_button_to_q3(MouseButton::Forward), K_MOUSE5);
        assert_eq!(mouse_button_to_q3(MouseButton::Other(5)), K_AUX1);
        assert_eq!(mouse_button_to_q3(MouseButton::Other(6)), K_AUX1 + 1);
    }

    #[test]
    fn ctrl_letters() {
        assert_eq!(ctrl('a' as i32), 1);
        assert_eq!(ctrl('h' as i32), 8);
        assert_eq!(ctrl('v' as i32), 22);
    }
}
