//! Network messages (`msg.c`): bit-level reading and writing with the static
//! Huffman code, strings, and delta compression of user commands, entity
//! states and player states.
//!
//! The encoding must match the C engine bit for bit (protocol 68).

use std::sync::OnceLock;

use q3_shared::state::{EntityState, PlayerState, UserCmd};
use q3_shared::{BIG_INFO_STRING, GENTITYNUM_BITS, MAX_GENTITIES, MAX_STRING_CHARS, com_printf, latin1};

use crate::error::{ComError, Q3Result};
use crate::huffman::{self, Huff};

/// Maximum length of a message, which may be fragmented into multiple
/// packets.
pub const MAX_MSGLEN: usize = 16384;

const FLOAT_INT_BITS: i32 = 13;
const FLOAT_INT_BIAS: i32 = 1 << (FLOAT_INT_BITS - 1);

/// Byte frequencies the static message Huffman tree is built from
/// (`msg_hData`).
#[rustfmt::skip]
static MSG_HDATA: [u32; 256] = [
    250315, 41193, 6292, 7106, 3730, 3750, 6110, 23283, 33317, 6950, 7838, 9714, 9257, 17259, 3949,
    1778, 8288, 1604, 1590, 1663, 1100, 1213, 1238, 1134, 1749, 1059, 1246, 1149, 1273, 4486, 2805,
    3472, 21819, 1159, 1670, 1066, 1043, 1012, 1053, 1070, 1726, 888, 1180, 850, 960, 780, 1752,
    3296, 10630, 4514, 5881, 2685, 4650, 3837, 2093, 1867, 2584, 1949, 1972, 940, 1134, 1788, 1670,
    1206, 5719, 6128, 7222, 6654, 3710, 3795, 1492, 1524, 2215, 1140, 1355, 971, 2180, 1248, 1328,
    1195, 1770, 1078, 1264, 1266, 1168, 965, 1155, 1186, 1347, 1228, 1529, 1600, 2617, 2048, 2546,
    3275, 2410, 3585, 2504, 2800, 2675, 6146, 3663, 2840, 14253, 3164, 2221, 1687, 3208, 2739,
    3512, 4796, 4091, 3515, 5288, 4016, 7937, 6031, 5360, 3924, 4892, 3743, 4566, 4807, 5852, 6400,
    6225, 8291, 23243, 7838, 7073, 8935, 5437, 4483, 3641, 5256, 5312, 5328, 5370, 3492, 2458,
    1694, 1821, 2121, 1916, 1149, 1516, 1367, 1236, 1029, 1258, 1104, 1245, 1006, 1149, 1025, 1241,
    952, 1287, 997, 1713, 1009, 1187, 879, 1099, 929, 1078, 951, 1656, 930, 1153, 1030, 1262, 1062,
    1214, 1060, 1621, 930, 1106, 912, 1034, 892, 1158, 990, 1175, 850, 1121, 903, 1087, 920, 1144,
    1056, 3462, 2240, 4397, 12136, 7758, 1345, 1307, 3278, 1950, 886, 1023, 1112, 1077, 1042, 1061,
    1071, 1484, 1001, 1096, 915, 1052, 995, 1070, 876, 1111, 851, 1059, 805, 1112, 923, 1103, 817,
    1899, 1872, 976, 841, 1127, 956, 1159, 950, 7791, 954, 1289, 933, 1127, 3207, 1020, 927, 1355,
    768, 1040, 745, 952, 805, 1073, 740, 1013, 805, 1008, 796, 996, 1057, 11457, 13504,
];

/// Prefixes of the immutable MSG_initHuffman tree, least significant bit first.
struct MessageCodes {
    encode: [(u16, u8); 256],
    decode: Box<[(u16, u8)]>,
}

impl MessageCodes {
    /// Huff_offsetTransmit for the fixed message tree.
    #[inline]
    fn transmit(&self, ch: u8, data: &mut [u8], bit: &mut usize) {
        let (prefix, len) = self.encode[ch as usize];
        let offset = *bit & 7;
        let count = (offset + len as usize).div_ceil(8);
        let packed = u32::from(prefix) << offset;
        let byte = *bit >> 3;
        if let Some(window) = data.get_mut(byte..byte + count) {
            let previous = if offset == 0 { 0 } else { window[0] };
            window.copy_from_slice(&packed.to_le_bytes()[..count]);
            window[0] |= previous;
        } else {
            for i in 0..len {
                huffman::put_bit(data, *bit + i as usize, (prefix >> i) as u8);
            }
        }
        *bit += usize::from(len);
    }

    /// Huff_offsetReceive for the fixed message tree. Missing bits read as zero.
    #[inline]
    fn receive(&self, data: &[u8], bit: &mut usize) -> u16 {
        let byte = *bit >> 3;
        let packed = if let Some(bytes) = data.get(byte..byte + 3) {
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])
        } else {
            u32::from_le_bytes(std::array::from_fn(|i| data.get(byte + i).copied().unwrap_or(0)))
        };
        let idx = (packed >> (*bit & 7)) as usize & (self.decode.len() - 1);
        let (ch, len) = self.decode[idx];
        *bit += usize::from(len);
        ch
    }
}

fn msg_huff() -> &'static MessageCodes {
    static HUFF: OnceLock<MessageCodes> = OnceLock::new();
    HUFF.get_or_init(|| {
        let mut h = Huff::new();
        for (i, &n) in MSG_HDATA.iter().enumerate() {
            for _ in 0..n {
                h.add_ref(i as u8);
            }
        }
        let encode = std::array::from_fn(|ch| {
            let mut buf = [0; 2];
            let mut len = 0;
            h.transmit_known(ch as u8, &mut buf, &mut len);
            assert!(len <= 16);
            (u16::from_le_bytes(buf), len as u8)
        });
        // Include NYT, which can occur while decoding a damaged packet.
        let width = encode.iter().map(|&(_, n)| n).max().unwrap() + 1;
        assert!(width <= 16);
        let decode = (0..1u32 << width).map(|prefix| {
            let mut bit = 0;
            let ch = h.receive(&prefix.to_le_bytes(), &mut bit);
            assert!(bit <= usize::from(width));
            (ch as u16, bit as u8)
        }).collect();
        MessageCodes { encode, decode }
    })
}

/// A message buffer (`msg_t`).
#[derive(Debug, Clone)]
pub struct Msg {
    /// Backing storage, always `maxsize` bytes long.
    pub data: Vec<u8>,
    pub maxsize: usize,
    pub cursize: usize,
    pub readcount: usize,
    /// Bit position for bitstream reads and writes.
    pub bit: usize,
    /// Out-of-band messages are plain bytes, not Huffman coded.
    pub oob: bool,
    /// If false, overflowing is an error.
    pub allowoverflow: bool,
    /// Set if the buffer size failed.
    pub overflowed: bool,
}

impl Msg {
    /// `MSG_Init`.
    pub fn new(maxsize: usize) -> Self {
        msg_huff();
        Msg {
            data: vec![0; maxsize],
            maxsize,
            cursize: 0,
            readcount: 0,
            bit: 0,
            oob: false,
            allowoverflow: false,
            overflowed: false,
        }
    }

    /// `MSG_InitOOB`.
    pub fn new_oob(maxsize: usize) -> Self {
        Msg { oob: true, ..Self::new(maxsize) }
    }

    /// A message holding a received packet, ready for reading.
    pub fn from_bytes(bytes: &[u8], maxsize: usize) -> Self {
        let mut m = Self::new(maxsize.max(bytes.len()));
        m.data[..bytes.len()].copy_from_slice(bytes);
        m.cursize = bytes.len();
        m
    }

    /// The written part of the buffer.
    pub fn as_bytes(&self) -> &[u8] {
        &self.data[..self.cursize.min(self.maxsize)]
    }

    /// `MSG_Clear`.
    pub fn clear(&mut self) {
        self.cursize = 0;
        self.overflowed = false;
        self.bit = 0;
    }

    /// `MSG_Bitstream`.
    pub fn bitstream(&mut self) {
        self.oob = false;
    }

    /// `MSG_BeginReading`.
    pub fn begin_reading(&mut self) {
        self.readcount = 0;
        self.bit = 0;
        self.oob = false;
    }

    /// `MSG_BeginReadingOOB`.
    pub fn begin_reading_oob(&mut self) {
        self.readcount = 0;
        self.bit = 0;
        self.oob = true;
    }

    // ------------------------------------------------------------------
    // bit functions

    /// `MSG_WriteBits`: negative `bits` means signed (only for range
    /// diagnostics in the original; the encoding is the same).
    pub fn write_bits(&mut self, value: i32, bits: i32) {
        if self.maxsize - self.cursize.min(self.maxsize) < 4 {
            self.overflowed = true;
            return;
        }
        // the C code raises ERR_DROP here; a bad width is a programming
        // error in the engine, never input-driven
        assert!(bits != 0 && (-31..=32).contains(&bits), "MSG_WriteBits: bad bits {bits}");
        let mut bits = bits.unsigned_abs();
        let mut value = value as u32;

        if self.oob {
            let at = self.cursize;
            match bits {
                8 => {
                    self.data[at] = value as u8;
                    self.cursize += 1;
                    self.bit += 8;
                }
                16 => {
                    self.data[at..at + 2].copy_from_slice(&(value as u16).to_le_bytes());
                    self.cursize += 2;
                    self.bit += 16;
                }
                32 => {
                    self.data[at..at + 4].copy_from_slice(&value.to_le_bytes());
                    self.cursize += 4;
                    // the original advances by 8 here; bit is unused for
                    // out-of-band writes
                    self.bit += 8;
                }
                _ => panic!("can't write {bits} bits out of band"),
            }
            return;
        }

        value &= u32::MAX >> (32 - bits);
        if bits & 7 != 0 {
            let nbits = bits & 7;
            for _ in 0..nbits {
                huffman::put_bit(&mut self.data, self.bit, (value & 1) as u8);
                self.bit += 1;
                value >>= 1;
            }
            bits -= nbits;
        }
        if bits == 0 {
            self.cursize = (self.bit >> 3) + 1;
            return;
        }
        let huff = msg_huff();
        let mut i = 0;
        while i < bits {
            huff.transmit((value & 0xff) as u8, &mut self.data, &mut self.bit);
            value >>= 8;
            i += 8;
        }
        self.cursize = (self.bit >> 3) + 1;
    }

    /// `MSG_ReadBits`: negative `bits` sign-extends the result.
    pub fn read_bits(&mut self, bits: i32) -> i32 {
        if bits == 1 && !self.oob {
            let value = huffman::get_bit(&self.data, self.bit);
            self.bit += 1;
            self.readcount = (self.bit >> 3) + 1;
            return i32::from(value);
        }
        let sgn = bits < 0;
        let mut bits = bits.unsigned_abs();
        let mut value: u32 = 0;

        if self.oob {
            let at = self.readcount;
            let byte = |i: usize| self.data.get(at + i).copied().unwrap_or(0);
            match bits {
                8 => {
                    value = u32::from(byte(0));
                    self.readcount += 1;
                    self.bit += 8;
                }
                16 => {
                    value = u32::from(u16::from_le_bytes([byte(0), byte(1)]));
                    self.readcount += 2;
                    self.bit += 16;
                }
                32 => {
                    value = u32::from_le_bytes([byte(0), byte(1), byte(2), byte(3)]);
                    self.readcount += 4;
                    self.bit += 32;
                }
                _ => panic!("can't read {bits} bits out of band"),
            }
        } else {
            let mut nbits = 0;
            if bits & 7 != 0 {
                nbits = bits & 7;
                for i in 0..nbits {
                    value |= u32::from(huffman::get_bit(&self.data, self.bit)) << i;
                    self.bit += 1;
                }
                bits -= nbits;
            }
            let huff = msg_huff();
            let mut i = 0;
            while i < bits {
                let get = huff.receive(&self.data, &mut self.bit) as u32;
                value |= get.wrapping_shl(i + nbits);
                i += 8;
            }
            self.readcount = (self.bit >> 3) + 1;
            bits += nbits;
        }
        if sgn && bits < 32 && value & (1 << (bits - 1)) != 0 {
            value |= !((1u32 << bits) - 1);
        }
        value as i32
    }

    // ------------------------------------------------------------------
    // writing

    pub fn write_char(&mut self, c: i32) {
        self.write_bits(c, 8);
    }

    pub fn write_byte(&mut self, c: i32) {
        self.write_bits(c, 8);
    }

    pub fn write_data(&mut self, data: &[u8]) {
        for &b in data {
            self.write_byte(i32::from(b));
        }
    }

    pub fn write_short(&mut self, c: i32) {
        self.write_bits(c, 16);
    }

    pub fn write_long(&mut self, c: i32) {
        self.write_bits(c, 32);
    }

    pub fn write_float(&mut self, f: f32) {
        self.write_bits(f.to_bits() as i32, 32);
    }

    fn write_string_impl(&mut self, s: &str, limit: usize, what: &str) {
        let bytes = latin1::encode(s);
        if bytes.len() >= limit {
            com_printf!("MSG_WriteString: {}", what);
            self.write_data(&[0]);
            return;
        }
        // high-bit characters are replaced: they could be mistaken for
        // control codes on the other side
        let mut v: Vec<u8> = bytes.into_iter().map(|b| if b > 127 { b'.' } else { b }).collect();
        v.push(0);
        self.write_data(&v);
    }

    /// `MSG_WriteString`.
    pub fn write_string(&mut self, s: &str) {
        self.write_string_impl(s, MAX_STRING_CHARS, "MAX_STRING_CHARS");
    }

    /// `MSG_WriteBigString`.
    pub fn write_big_string(&mut self, s: &str) {
        self.write_string_impl(s, BIG_INFO_STRING, "BIG_INFO_STRING");
    }

    /// `MSG_WriteAngle`.
    pub fn write_angle(&mut self, f: f32) {
        self.write_byte((f * 256.0 / 360.0) as i32 & 255);
    }

    /// `MSG_WriteAngle16`.
    pub fn write_angle16(&mut self, f: f32) {
        self.write_short(q3_shared::math::angle_to_short(f));
    }

    // ------------------------------------------------------------------
    // reading; past the end of the message these return -1

    fn past_end(&self) -> bool {
        self.readcount > self.cursize
    }

    pub fn read_char(&mut self) -> i32 {
        let c = i32::from(self.read_bits(8) as i8);
        if self.past_end() { -1 } else { c }
    }

    pub fn read_byte(&mut self) -> i32 {
        let c = i32::from(self.read_bits(8) as u8);
        if self.past_end() { -1 } else { c }
    }

    pub fn read_short(&mut self) -> i32 {
        let c = i32::from(self.read_bits(16) as i16);
        if self.past_end() { -1 } else { c }
    }

    pub fn read_long(&mut self) -> i32 {
        let c = self.read_bits(32);
        if self.past_end() { -1 } else { c }
    }

    pub fn read_float(&mut self) -> f32 {
        let v = f32::from_bits(self.read_bits(32) as u32);
        if self.past_end() { -1.0 } else { v }
    }

    fn read_string_impl(&mut self, limit: usize, stop_at_newline: bool, strip_high: bool) -> String {
        let mut out = Vec::new();
        while out.len() < limit - 1 {
            let c = self.read_byte(); // read_byte so -1 is out of bounds
            if c == -1 || c == 0 || (stop_at_newline && c == i32::from(b'\n')) {
                break;
            }
            let mut c = c as u8;
            // don't allow higher ascii values or format characters
            if c == b'%' || (strip_high && c > 127) {
                c = b'.';
            }
            out.push(c);
        }
        latin1::decode(&out)
    }

    /// `MSG_ReadString`.
    pub fn read_string(&mut self) -> String {
        self.read_string_impl(MAX_STRING_CHARS, false, true)
    }

    /// `MSG_ReadBigString`.
    pub fn read_big_string(&mut self) -> String {
        self.read_string_impl(BIG_INFO_STRING, false, false)
    }

    /// `MSG_ReadStringLine`.
    pub fn read_string_line(&mut self) -> String {
        self.read_string_impl(MAX_STRING_CHARS, true, false)
    }

    /// `MSG_ReadAngle16`.
    pub fn read_angle16(&mut self) -> f32 {
        q3_shared::math::short_to_angle(self.read_short())
    }

    /// `MSG_ReadData`.
    pub fn read_data(&mut self, out: &mut [u8]) {
        for b in out {
            *b = self.read_byte() as u8;
        }
    }

    // ------------------------------------------------------------------
    // delta functions

    pub fn write_delta(&mut self, old: i32, new: i32, bits: i32) {
        if old == new {
            self.write_bits(0, 1);
            return;
        }
        self.write_bits(1, 1);
        self.write_bits(new, bits);
    }

    pub fn read_delta(&mut self, old: i32, bits: i32) -> i32 {
        if self.read_bits(1) != 0 { self.read_bits(bits) } else { old }
    }

    pub fn write_delta_float(&mut self, old: f32, new: f32) {
        if old == new {
            self.write_bits(0, 1);
            return;
        }
        self.write_bits(1, 1);
        self.write_bits(new.to_bits() as i32, 32);
    }

    pub fn read_delta_float(&mut self, old: f32) -> f32 {
        if self.read_bits(1) != 0 { f32::from_bits(self.read_bits(32) as u32) } else { old }
    }

    pub fn write_delta_key(&mut self, key: i32, old: i32, new: i32, bits: i32) {
        if old == new {
            self.write_bits(0, 1);
            return;
        }
        self.write_bits(1, 1);
        self.write_bits(new ^ key, bits);
    }

    pub fn read_delta_key(&mut self, key: i32, old: i32, bits: i32) -> i32 {
        if self.read_bits(1) != 0 {
            let mask = (u32::MAX >> (32 - bits)) as i32;
            self.read_bits(bits) ^ (key & mask)
        } else {
            old
        }
    }

    pub fn write_delta_key_float(&mut self, key: i32, old: f32, new: f32) {
        if old == new {
            self.write_bits(0, 1);
            return;
        }
        self.write_bits(1, 1);
        self.write_bits(new.to_bits() as i32 ^ key, 32);
    }

    pub fn read_delta_key_float(&mut self, key: i32, old: f32) -> f32 {
        if self.read_bits(1) != 0 { f32::from_bits((self.read_bits(32) ^ key) as u32) } else { old }
    }

    // ------------------------------------------------------------------
    // usercmd_t

    fn write_cmd_time(&mut self, from: &UserCmd, to: &UserCmd) {
        let dt = to.server_time.wrapping_sub(from.server_time);
        if dt < 256 {
            self.write_bits(1, 1);
            self.write_bits(dt, 8);
        } else {
            self.write_bits(0, 1);
            self.write_bits(to.server_time, 32);
        }
    }

    fn read_cmd_time(&mut self, from: &UserCmd) -> i32 {
        if self.read_bits(1) != 0 {
            from.server_time.wrapping_add(self.read_bits(8))
        } else {
            self.read_bits(32)
        }
    }

    /// `MSG_WriteDeltaUsercmd`.
    pub fn write_delta_usercmd(&mut self, from: &UserCmd, to: &UserCmd) {
        self.write_cmd_time(from, to);
        self.write_delta(from.angles[0], to.angles[0], 16);
        self.write_delta(from.angles[1], to.angles[1], 16);
        self.write_delta(from.angles[2], to.angles[2], 16);
        self.write_delta(i32::from(from.forwardmove), i32::from(to.forwardmove), 8);
        self.write_delta(i32::from(from.rightmove), i32::from(to.rightmove), 8);
        self.write_delta(i32::from(from.upmove), i32::from(to.upmove), 8);
        self.write_delta(from.buttons, to.buttons, 16);
        self.write_delta(i32::from(from.weapon), i32::from(to.weapon), 8);
    }

    /// `MSG_ReadDeltaUsercmd`.
    pub fn read_delta_usercmd(&mut self, from: &UserCmd) -> UserCmd {
        UserCmd {
            server_time: self.read_cmd_time(from),
            angles: [
                self.read_delta(from.angles[0], 16),
                self.read_delta(from.angles[1], 16),
                self.read_delta(from.angles[2], 16),
            ],
            forwardmove: self.read_delta(i32::from(from.forwardmove), 8) as i8,
            rightmove: self.read_delta(i32::from(from.rightmove), 8) as i8,
            upmove: self.read_delta(i32::from(from.upmove), 8) as i8,
            buttons: self.read_delta(from.buttons, 16),
            weapon: self.read_delta(i32::from(from.weapon), 8) as u8,
        }
    }

    /// `MSG_WriteDeltaUsercmdKey`.
    pub fn write_delta_usercmd_key(&mut self, key: i32, from: &UserCmd, to: &UserCmd) {
        self.write_cmd_time(from, to);
        let same = from.angles == to.angles
            && from.forwardmove == to.forwardmove
            && from.rightmove == to.rightmove
            && from.upmove == to.upmove
            && from.buttons == to.buttons
            && from.weapon == to.weapon;
        if same {
            self.write_bits(0, 1); // no change
            return;
        }
        let key = key ^ to.server_time;
        self.write_bits(1, 1);
        self.write_delta_key(key, from.angles[0], to.angles[0], 16);
        self.write_delta_key(key, from.angles[1], to.angles[1], 16);
        self.write_delta_key(key, from.angles[2], to.angles[2], 16);
        self.write_delta_key(key, i32::from(from.forwardmove), i32::from(to.forwardmove), 8);
        self.write_delta_key(key, i32::from(from.rightmove), i32::from(to.rightmove), 8);
        self.write_delta_key(key, i32::from(from.upmove), i32::from(to.upmove), 8);
        self.write_delta_key(key, from.buttons, to.buttons, 16);
        self.write_delta_key(key, i32::from(from.weapon), i32::from(to.weapon), 8);
    }

    /// `MSG_ReadDeltaUsercmdKey`.
    pub fn read_delta_usercmd_key(&mut self, key: i32, from: &UserCmd) -> UserCmd {
        let server_time = self.read_cmd_time(from);
        if self.read_bits(1) == 0 {
            return UserCmd { server_time, ..*from };
        }
        let key = key ^ server_time;
        UserCmd {
            server_time,
            angles: [
                self.read_delta_key(key, from.angles[0], 16),
                self.read_delta_key(key, from.angles[1], 16),
                self.read_delta_key(key, from.angles[2], 16),
            ],
            forwardmove: self.read_delta_key(key, i32::from(from.forwardmove), 8) as i8,
            rightmove: self.read_delta_key(key, i32::from(from.rightmove), 8) as i8,
            upmove: self.read_delta_key(key, i32::from(from.upmove), 8) as i8,
            buttons: self.read_delta_key(key, from.buttons, 16),
            weapon: self.read_delta_key(key, i32::from(from.weapon), 8) as u8,
        }
    }

    // ------------------------------------------------------------------
    // entityState_t

    /// Writes a float field: 0, a small integer in 13 bits, or full 32 bits.
    fn write_float_field(&mut self, bits: i32) {
        let full = f32::from_bits(bits as u32);
        let trunc = full as i32;
        if trunc as f32 == full && trunc + FLOAT_INT_BIAS >= 0 && trunc + FLOAT_INT_BIAS < (1 << FLOAT_INT_BITS) {
            // send as small integer
            self.write_bits(0, 1);
            self.write_bits(trunc + FLOAT_INT_BIAS, FLOAT_INT_BITS);
        } else {
            // send as full floating point value
            self.write_bits(1, 1);
            self.write_bits(bits, 32);
        }
    }

    fn read_float_field(&mut self) -> i32 {
        if self.read_bits(1) == 0 {
            let trunc = self.read_bits(FLOAT_INT_BITS) - FLOAT_INT_BIAS;
            (trunc as f32).to_bits() as i32
        } else {
            self.read_bits(32)
        }
    }

    /// `MSG_WriteDeltaEntity`: writes the entity number and its changes.
    /// `to == None` sends a removal. Without `force`, nothing is written for
    /// an unchanged entity.
    pub fn write_delta_entity(&mut self, from: Option<&EntityState>, to: Option<&EntityState>, force: bool) -> Q3Result<()> {
        let Some(to) = to else {
            if let Some(from) = from {
                self.write_bits(from.number, GENTITYNUM_BITS as i32);
                self.write_bits(1, 1);
            }
            return Ok(());
        };
        if to.number < 0 || to.number as usize >= MAX_GENTITIES {
            return Err(ComError::fatal(format!("MSG_WriteDeltaEntity: Bad entity number: {}", to.number)));
        }
        let zero = EntityState::default();
        let from = from.unwrap_or(&zero);
        let fields = &ENTITY_STATE_FIELDS;
        let old = entity_words(from);
        let new = entity_words(to);
        let lc = old.iter().zip(&new).rposition(|(a, b)| a != b).map_or(0, |i| i + 1);

        if lc == 0 {
            // nothing at all changed
            if !force {
                return Ok(());
            }
            self.write_bits(to.number, GENTITYNUM_BITS as i32);
            self.write_bits(0, 1); // not removed
            self.write_bits(0, 1); // no delta
            return Ok(());
        }

        self.write_bits(to.number, GENTITYNUM_BITS as i32);
        self.write_bits(0, 1); // not removed
        self.write_bits(1, 1); // we have a delta
        self.write_byte(lc as i32); // # of changes

        for ((f, a), b) in fields[..lc].iter().zip(old).zip(new) {
            if a == b {
                self.write_bits(0, 1); // no change
                continue;
            }
            self.write_bits(1, 1); // changed
            if f.bits == 0 {
                if f32::from_bits(b as u32) == 0.0 {
                    self.write_bits(0, 1);
                } else {
                    self.write_bits(1, 1);
                    self.write_float_field(b);
                }
            } else if b == 0 {
                self.write_bits(0, 1);
            } else {
                self.write_bits(1, 1);
                self.write_bits(b, f.bits);
            }
        }
        Ok(())
    }

    /// `MSG_ReadDeltaEntity`: the entity number has already been read. A
    /// removed entity comes back with `number == MAX_GENTITIES - 1`.
    pub fn read_delta_entity(&mut self, from: &EntityState, number: i32) -> Q3Result<EntityState> {
        if number < 0 || number as usize >= MAX_GENTITIES {
            return Err(ComError::drop(format!("Bad delta entity number: {number}")));
        }
        // check for a remove
        if self.read_bits(1) == 1 {
            return Ok(EntityState { number: MAX_GENTITIES as i32 - 1, ..Default::default() });
        }
        // check for no delta
        if self.read_bits(1) == 0 {
            return Ok(EntityState { number, ..*from });
        }
        let fields = &ENTITY_STATE_FIELDS;
        let lc = (self.read_byte().max(0) as usize).min(fields.len());
        let mut to = *from;
        to.number = number;
        for f in &fields[..lc] {
            if self.read_bits(1) == 0 {
                continue; // unchanged: already copied from `from`
            }
            let v = if f.bits == 0 {
                if self.read_bits(1) == 0 { 0.0f32.to_bits() as i32 } else { self.read_float_field() }
            } else if self.read_bits(1) == 0 {
                0
            } else {
                self.read_bits(f.bits)
            };
            f.set(&mut to, v);
        }
        Ok(to)
    }

    // ------------------------------------------------------------------
    // playerState_t

    /// `MSG_WriteDeltaPlayerstate`.
    pub fn write_delta_playerstate(&mut self, from: Option<&PlayerState>, to: &PlayerState) {
        let zero = PlayerState::default();
        let from = from.unwrap_or(&zero);
        let fields = &PLAYER_STATE_FIELDS;
        let lc = fields.iter().rposition(|f| f.get(from) != f.get(to)).map_or(0, |i| i + 1);

        self.write_byte(lc as i32); // # of changes
        for f in &fields[..lc] {
            let (a, b) = (f.get(from), f.get(to));
            if a == b {
                self.write_bits(0, 1); // no change
                continue;
            }
            self.write_bits(1, 1); // changed
            if f.bits == 0 {
                self.write_float_field(b);
            } else {
                self.write_bits(b, f.bits);
            }
        }

        // send the arrays
        let mask = |a: &[i32; 16], b: &[i32; 16]| (0..16).filter(|&i| a[i] != b[i]).fold(0i32, |m, i| m | (1 << i));
        let statsbits = mask(&from.stats, &to.stats);
        let persistantbits = mask(&from.persistant, &to.persistant);
        let ammobits = mask(&from.ammo, &to.ammo);
        let powerupbits = mask(&from.powerups, &to.powerups);

        if statsbits == 0 && persistantbits == 0 && ammobits == 0 && powerupbits == 0 {
            self.write_bits(0, 1); // no change
            return;
        }
        self.write_bits(1, 1); // changed

        let array = |msg: &mut Self, bits: i32, values: &[i32; 16], long: bool| {
            if bits == 0 {
                msg.write_bits(0, 1);
                return;
            }
            msg.write_bits(1, 1);
            msg.write_short(bits);
            for (i, &v) in values.iter().enumerate() {
                if bits & (1 << i) != 0 {
                    if long {
                        msg.write_long(v);
                    } else {
                        msg.write_short(v);
                    }
                }
            }
        };
        array(self, statsbits, &to.stats, false);
        array(self, persistantbits, &to.persistant, false);
        array(self, ammobits, &to.ammo, false);
        array(self, powerupbits, &to.powerups, true);
    }

    /// `MSG_ReadDeltaPlayerstate`.
    pub fn read_delta_playerstate(&mut self, from: Option<&PlayerState>) -> PlayerState {
        let zero = PlayerState::default();
        let from = from.unwrap_or(&zero);
        let mut to = *from;
        let fields = &PLAYER_STATE_FIELDS;
        let lc = (self.read_byte().max(0) as usize).min(fields.len());
        for f in &fields[..lc] {
            if self.read_bits(1) == 0 {
                continue;
            }
            let v = if f.bits == 0 { self.read_float_field() } else { self.read_bits(f.bits) };
            f.set(&mut to, v);
        }

        // read the arrays
        if self.read_bits(1) != 0 {
            let array = |msg: &mut Self, values: &mut [i32; 16], long: bool| {
                if msg.read_bits(1) != 0 {
                    let bits = msg.read_short();
                    for (i, v) in values.iter_mut().enumerate() {
                        if bits & (1 << i) != 0 {
                            *v = if long { msg.read_long() } else { msg.read_short() };
                        }
                    }
                }
            };
            array(self, &mut to.stats, false);
            array(self, &mut to.persistant, false);
            array(self, &mut to.ammo, false);
            array(self, &mut to.powerups, true);
        }
        to
    }
}

/// One field of a delta-compressed structure (`netField_t`): every field is
/// a 32-bit int or float, read and written as raw bits.
pub struct NetField<T> {
    pub name: &'static str,
    /// 0 = float, negative = signed.
    pub bits: i32,
    get: fn(&T) -> i32,
    set: fn(&mut T, i32),
}

impl<T> NetField<T> {
    pub fn get(&self, s: &T) -> i32 {
        (self.get)(s)
    }

    pub fn set(&self, s: &mut T, v: i32) {
        (self.set)(s, v)
    }
}

/// Raw bit access to an int or float field.
trait Bits {
    fn to_raw(&self) -> i32;
    fn from_raw(v: i32) -> Self;
}

impl Bits for i32 {
    fn to_raw(&self) -> i32 {
        *self
    }
    fn from_raw(v: i32) -> Self {
        v
    }
}

impl Bits for f32 {
    fn to_raw(&self) -> i32 {
        self.to_bits() as i32
    }
    fn from_raw(v: i32) -> Self {
        f32::from_bits(v as u32)
    }
}

macro_rules! net_fields {
    ($ty:ty; $( ($($path:tt)+) => $bits:expr ),* $(,)?) => {
        [ $( NetField::<$ty> {
            name: stringify!($($path)+),
            bits: $bits,
            get: |s: &$ty| Bits::to_raw(&s.$($path)+),
            set: |s: &mut $ty, v: i32| s.$($path)+ = Bits::from_raw(v),
        } ),* ]
    };
}

const GBITS: i32 = GENTITYNUM_BITS as i32;

// Keep the wire order in one declaration. Extracting the raw comparison
// words together avoids two indirect getter calls per field.
macro_rules! entity_fields {
    ($( ($($path:tt)+) => $bits:expr ),* $(,)?) => {
        /// Field order of `entityStateFields`, sorted by change frequency.
        pub static ENTITY_STATE_FIELDS: [NetField<EntityState>; 51] =
            net_fields![EntityState; $( ($($path)+) => $bits ),*];
        fn entity_words(state: &EntityState) -> [i32; 51] {
            [$( Bits::to_raw(&state.$($path)+) ),*]
        }
    };
}

entity_fields![
    (pos.tr_time) => 32,
    (pos.tr_base[0]) => 0,
    (pos.tr_base[1]) => 0,
    (pos.tr_delta[0]) => 0,
    (pos.tr_delta[1]) => 0,
    (pos.tr_base[2]) => 0,
    (apos.tr_base[1]) => 0,
    (pos.tr_delta[2]) => 0,
    (apos.tr_base[0]) => 0,
    (event) => 10,
    (angles2[1]) => 0,
    (e_type) => 8,
    (torso_anim) => 8,
    (event_parm) => 8,
    (legs_anim) => 8,
    (ground_entity_num) => GBITS,
    (pos.tr_type) => 8,
    (e_flags) => 19,
    (other_entity_num) => GBITS,
    (weapon) => 8,
    (client_num) => 8,
    (angles[1]) => 0,
    (pos.tr_duration) => 32,
    (apos.tr_type) => 8,
    (origin[0]) => 0,
    (origin[1]) => 0,
    (origin[2]) => 0,
    (solid) => 24,
    (powerups) => 16,
    (modelindex) => 8,
    (other_entity_num2) => GBITS,
    (loop_sound) => 8,
    (generic1) => 8,
    (origin2[2]) => 0,
    (origin2[0]) => 0,
    (origin2[1]) => 0,
    (modelindex2) => 8,
    (angles[0]) => 0,
    (time) => 32,
    (apos.tr_time) => 32,
    (apos.tr_duration) => 32,
    (apos.tr_base[2]) => 0,
    (apos.tr_delta[0]) => 0,
    (apos.tr_delta[1]) => 0,
    (apos.tr_delta[2]) => 0,
    (time2) => 32,
    (angles[2]) => 0,
    (angles2[0]) => 0,
    (angles2[2]) => 0,
    (constant_light) => 32,
    (frame) => 16,
];

/// Field order of `playerStateFields`.
pub static PLAYER_STATE_FIELDS: [NetField<PlayerState>; 48] = net_fields![PlayerState;
    (command_time) => 32,
    (origin[0]) => 0,
    (origin[1]) => 0,
    (bob_cycle) => 8,
    (velocity[0]) => 0,
    (velocity[1]) => 0,
    (viewangles[1]) => 0,
    (viewangles[0]) => 0,
    (weapon_time) => -16,
    (origin[2]) => 0,
    (velocity[2]) => 0,
    (legs_timer) => 8,
    (pm_time) => -16,
    (event_sequence) => 16,
    (torso_anim) => 8,
    (movement_dir) => 4,
    (events[0]) => 8,
    (legs_anim) => 8,
    (events[1]) => 8,
    (pm_flags) => 16,
    (ground_entity_num) => GBITS,
    (weaponstate) => 4,
    (e_flags) => 16,
    (external_event) => 10,
    (gravity) => 16,
    (speed) => 16,
    (delta_angles[1]) => 16,
    (external_event_parm) => 8,
    (viewheight) => -8,
    (damage_event) => 8,
    (damage_yaw) => 8,
    (damage_pitch) => 8,
    (damage_count) => 8,
    (generic1) => 8,
    (pm_type) => 8,
    (delta_angles[0]) => 16,
    (delta_angles[2]) => 16,
    (torso_timer) => 12,
    (event_parms[0]) => 8,
    (event_parms[1]) => 8,
    (client_num) => 8,
    (weapon) => 5,
    (viewangles[2]) => 0,
    (grapple_point[0]) => 0,
    (grapple_point[1]) => 0,
    (grapple_point[2]) => 0,
    (jumppad_ent) => 10,
    (loop_sound) => 16,
];

#[cfg(test)]
mod tests;
