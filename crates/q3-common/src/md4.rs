//! MD4 message digest (RFC 1320) and the checksums built on it (`md4.c`).
//!
//! Pak checksums and the pure-server handshake depend on these values, so
//! they must match the original bit for bit.

struct Md4 {
    state: [u32; 4],
    buffer: Vec<u8>,
    length: u64,
}

impl Md4 {
    fn new() -> Self {
        Self { state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476], buffer: Vec::new(), length: 0 }
    }

    fn update(&mut self, data: &[u8]) {
        self.length += data.len() as u64;
        self.buffer.extend_from_slice(data);
        let full = self.buffer.len() / 64 * 64;
        let blocks: Vec<u8> = self.buffer.drain(..full).collect();
        for block in blocks.as_chunks::<64>().0.iter() {
            self.transform(block);
        }
    }

    fn finalize(mut self) -> [u8; 16] {
        let bits = self.length.wrapping_mul(8);
        let mut pad = vec![0x80u8];
        let rem = (self.buffer.len() + 1) % 64;
        let zeros = if rem <= 56 { 56 - rem } else { 120 - rem };
        pad.extend(std::iter::repeat_n(0u8, zeros));
        pad.extend_from_slice(&bits.to_le_bytes());
        let len = self.length;
        self.update(&pad);
        self.length = len;
        debug_assert!(self.buffer.is_empty());
        let mut out = [0u8; 16];
        for (i, s) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&s.to_le_bytes());
        }
        out
    }

    fn transform(&mut self, block: &[u8]) {
        let x: [u32; 16] =
            std::array::from_fn(|i| u32::from_le_bytes(block[i * 4..i * 4 + 4].try_into().unwrap()));
        let [mut a, mut b, mut c, mut d] = self.state;

        let f = |x: u32, y: u32, z: u32| (x & y) | (!x & z);
        let g = |x: u32, y: u32, z: u32| (x & y) | (x & z) | (y & z);
        let h = |x: u32, y: u32, z: u32| x ^ y ^ z;

        macro_rules! round {
            ($fun:expr, $add:expr, $a:ident, $b:ident, $c:ident, $d:ident, $k:expr, $s:expr) => {
                $a = $a.wrapping_add($fun($b, $c, $d)).wrapping_add(x[$k]).wrapping_add($add).rotate_left($s);
            };
        }

        for &i in &[0usize, 4, 8, 12] {
            round!(f, 0, a, b, c, d, i, 3);
            round!(f, 0, d, a, b, c, i + 1, 7);
            round!(f, 0, c, d, a, b, i + 2, 11);
            round!(f, 0, b, c, d, a, i + 3, 19);
        }
        for &i in &[0usize, 1, 2, 3] {
            round!(g, 0x5a82_7999, a, b, c, d, i, 3);
            round!(g, 0x5a82_7999, d, a, b, c, i + 4, 5);
            round!(g, 0x5a82_7999, c, d, a, b, i + 8, 9);
            round!(g, 0x5a82_7999, b, c, d, a, i + 12, 13);
        }
        for &i in &[0usize, 2, 1, 3] {
            round!(h, 0x6ed9_eba1, a, b, c, d, i, 3);
            round!(h, 0x6ed9_eba1, d, a, b, c, i + 8, 9);
            round!(h, 0x6ed9_eba1, c, d, a, b, i + 4, 11);
            round!(h, 0x6ed9_eba1, b, c, d, a, i + 12, 15);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
    }
}

/// The raw MD4 digest.
pub fn md4(data: &[u8]) -> [u8; 16] {
    let mut m = Md4::new();
    m.update(data);
    m.finalize()
}

fn fold(digest: [u8; 16]) -> u32 {
    digest.as_chunks::<4>().0.iter().map(|&c| u32::from_le_bytes(c)).fold(0, |a, b| a ^ b)
}

/// `Com_BlockChecksum`: the four digest words xor'ed together.
pub fn block_checksum(data: &[u8]) -> u32 {
    fold(md4(data))
}

/// `Com_BlockChecksumKey`: like [`block_checksum`] with a 4-byte key
/// hashed first.
pub fn block_checksum_key(data: &[u8], key: i32) -> u32 {
    let mut m = Md4::new();
    m.update(&key.to_le_bytes());
    m.update(data);
    fold(m.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(d: [u8; 16]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn rfc1320_vectors() {
        assert_eq!(hex(md4(b"")), "31d6cfe0d16ae931b73c59d7e0c089c0");
        assert_eq!(hex(md4(b"abc")), "a448017aaf21d8525fc10ae87aa6729d");
        assert_eq!(hex(md4(b"message digest")), "d9130a8164549fe818874806e1c7014b");
        assert_eq!(
            hex(md4(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890")),
            "e33b4ddc9c38f2199c3e7b164fcc0536"
        );
    }
}
