//! Extra local menu and console glyphs. Retail byte strings keep their
//! original character numbers. The extra slots are private to the native UI.
pub const CYRILLIC_SHADER: &str = "*cyrillic.tga";

pub fn cyrillic_slot(c: char) -> Option<u8> {
    match c {
        'А'..='я' => Some((c as u32 - 'А' as u32) as u8),
        'Ё' => Some(64),
        'ё' => Some(65),
        _ => None,
    }
}

pub fn cyrillic_char(slot: u8) -> Option<char> {
    match slot {
        0..=63 => char::from_u32('А' as u32 + u32::from(slot)),
        64 => Some('Ё'),
        65 => Some('ё'),
        _ => None,
    }
}
