//! Lossless conversion between Quake's byte strings and Rust `String`s.
//!
//! Quake treats text as raw bytes (high-ASCII characters appear in player
//! names and fonts). Each byte is mapped to the Unicode code point with the
//! same value (ISO-8859-1), so decoding and encoding round-trip exactly.

/// Decodes bytes up to the first NUL (or the end of the slice).
pub fn decode_cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    decode(&bytes[..end])
}

/// Decodes every byte of `bytes`.
pub fn decode(bytes: &[u8]) -> String {
    // fast path: plain ASCII is already valid UTF-8
    if bytes.is_ascii() {
        // SAFETY-free path: ASCII is valid UTF-8
        return String::from_utf8(bytes.to_vec()).unwrap_or_default();
    }
    bytes.iter().map(|&b| b as char).collect()
}

/// Encodes a string back to bytes; characters outside Latin-1 become `?`.
pub fn encode(s: &str) -> Vec<u8> {
    s.chars().map(char_to_byte).collect()
}

/// Local configuration and console dumps keep the retail encoding whenever
/// possible. Mark UTF-8 explicitly so legacy Latin-1 files stay unambiguous.
pub fn encode_local_text(s: &str) -> Vec<u8> {
    if s.chars().all(|c| u32::from(c) <= 255) {
        return encode(s);
    }
    let mut bytes = Vec::with_capacity(3 + s.len());
    bytes.extend_from_slice(b"\xef\xbb\xbf");
    bytes.extend_from_slice(s.as_bytes());
    bytes
}

pub fn decode_local_text(bytes: &[u8]) -> String {
    if let Some(text) = bytes.strip_prefix(b"\xef\xbb\xbf").and_then(|b| std::str::from_utf8(b).ok()) {
        return text.to_owned();
    }
    decode(bytes)
}

/// Encodes into `buf` as a NUL-terminated string, truncating like
/// `Q_strncpyz`. Does nothing if `buf` is empty.
pub fn encode_into(s: &str, buf: &mut [u8]) {
    if buf.is_empty() {
        return;
    }
    let max = buf.len() - 1;
    let mut n = 0;
    for c in s.chars().take(max) {
        buf[n] = char_to_byte(c);
        n += 1;
    }
    buf[n] = 0;
}

#[inline]
pub fn char_to_byte(c: char) -> u8 {
    let v = c as u32;
    if v <= 0xFF { v as u8 } else { b'?' }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let bytes: Vec<u8> = (1..=255).collect();
        assert_eq!(encode(&decode(&bytes)), bytes);
    }

    #[test]
    fn local_config_round_trip() {
        assert_eq!(encode_local_text("café"), b"caf\xe9");
        assert_eq!(decode_local_text(b"caf\xc3\xa9"), "cafÃ©");
        assert_eq!(decode_local_text(&encode_local_text("имя Ёж")), "имя Ёж");
    }

    #[test]
    fn cstr() {
        assert_eq!(decode_cstr(b"abc\0def"), "abc");
        let mut buf = [0xffu8; 4];
        encode_into("hello", &mut buf);
        assert_eq!(&buf, b"hel\0");
    }
}
