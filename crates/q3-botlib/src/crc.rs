//! 16-bit CRC used by the botlib (chat and goal file checksums).
//!
//! Port of `code/botlib/l_crc.c`: the CCITT polynomial 0x1021, not
//! reflected, initial value 0xffff and no final xor (the XMODEM-style
//! "CRC-16/CCITT-FALSE"). The lookup table is computed at compile time
//! instead of being spelled out.

/// `CRC_INIT_VALUE`.
pub const CRC_INIT_VALUE: u16 = 0xffff;
/// `CRC_XOR_VALUE`.
pub const CRC_XOR_VALUE: u16 = 0x0000;

const fn make_table() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// `crctable`.
pub static CRC_TABLE: [u16; 256] = make_table();

/// `CRC_Init`.
pub fn crc_init() -> u16 {
    CRC_INIT_VALUE
}

/// `CRC_ProcessByte`.
pub fn crc_process_byte(crc: &mut u16, data: u8) {
    *crc = (*crc << 8) ^ CRC_TABLE[((*crc >> 8) as u8 ^ data) as usize];
}

/// `CRC_Value`.
pub fn crc_value(crc: u16) -> u16 {
    crc ^ CRC_XOR_VALUE
}

/// `CRC_ProcessString`: the CRC of `data`.
pub fn crc_process_string(data: &[u8]) -> u16 {
    let mut crc = crc_init();
    crc_continue_process_string(&mut crc, data);
    crc_value(crc)
}

/// `CRC_ContinueProcessString`: feeds more bytes into `crc`. The C version
/// took signed `char`s, which indexed before the table for bytes >= 0x80;
/// bytes are unsigned here.
pub fn crc_continue_process_string(crc: &mut u16, data: &[u8]) {
    for &b in data {
        crc_process_byte(crc, b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_ccitt() {
        assert_eq!(CRC_TABLE[0], 0x0000);
        assert_eq!(CRC_TABLE[1], 0x1021);
        assert_eq!(CRC_TABLE[2], 0x2042);
        assert_eq!(CRC_TABLE[16], 0x1231);
        assert_eq!(CRC_TABLE[128], 0x9188);
        assert_eq!(CRC_TABLE[255], 0x1ef0);
    }

    #[test]
    fn check_values() {
        // the standard check value of CRC-16/CCITT-FALSE
        assert_eq!(crc_process_string(b"123456789"), 0x29b1);
        assert_eq!(crc_process_string(b""), 0xffff);
        let mut crc = crc_init();
        crc_continue_process_string(&mut crc, b"1234");
        crc_continue_process_string(&mut crc, b"56789");
        assert_eq!(crc_value(crc), 0x29b1);
        // high bytes
        let mut a = crc_init();
        crc_process_byte(&mut a, 0xe9);
        assert_eq!(a, crc_process_string(&[0xe9]));
    }
}
