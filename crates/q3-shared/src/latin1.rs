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
    fn cstr() {
        assert_eq!(decode_cstr(b"abc\0def"), "abc");
        let mut buf = [0xffu8; 4];
        encode_into("hello", &mut buf);
        assert_eq!(&buf, b"hel\0");
    }
}
