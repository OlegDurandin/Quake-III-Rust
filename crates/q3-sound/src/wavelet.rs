//! Daubechies-4 wavelet and mu-law sound compression (`snd_wavelet.c`).
//!
//! Neither is used by retail 1.32 (`S_LoadSound` has them under `#if 0`);
//! the encoders and decoders are kept so the mixer's decode paths work.

use crate::mem::{SND_CHUNK_SIZE, SndBuffer};
use std::sync::OnceLock;

const C0: f64 = 0.482_962_913_144_534_1;
const C1: f64 = 0.836_516_303_737_807_9;
const C2: f64 = 0.224_143_868_042_013_4;
const C3: f64 = -0.129_409_522_551_260_4;

/// `daub4`: one level of the Daubechies-4 transform of `b[..n]`
/// (forward for `isign >= 0`). C computes in double and stores floats.
pub fn daub4(b: &mut [f32], n: usize, isign: i32) {
    if n < 4 {
        return;
    }
    // numerical recipes: a[1] = b[0]
    let a = |i: usize| f64::from(b[i - 1]);
    let mut wksp = vec![0f32; n + 2];
    let nh = n >> 1;
    let nh1 = nh + 1;
    if isign >= 0 {
        let mut i = 1;
        let mut j = 1;
        while j + 3 <= n {
            wksp[i] = (C0 * a(j) + C1 * a(j + 1) + C2 * a(j + 2) + C3 * a(j + 3)) as f32;
            wksp[i + nh] = (C3 * a(j) - C2 * a(j + 1) + C1 * a(j + 2) - C0 * a(j + 3)) as f32;
            j += 2;
            i += 1;
        }
        wksp[i] = (C0 * a(n - 1) + C1 * a(n) + C2 * a(1) + C3 * a(2)) as f32;
        wksp[i + nh] = (C3 * a(n - 1) - C2 * a(n) + C1 * a(1) - C0 * a(2)) as f32;
    } else {
        wksp[1] = (C2 * a(nh) + C1 * a(n) + C0 * a(1) + C3 * a(nh1)) as f32;
        wksp[2] = (C3 * a(nh) - C0 * a(n) + C1 * a(1) - C2 * a(nh1)) as f32;
        let mut j = 3;
        for i in 1..nh {
            wksp[j] = (C2 * a(i) + C1 * a(i + nh) + C0 * a(i + 1) + C3 * a(i + nh1)) as f32;
            wksp[j + 1] = (C3 * a(i) - C0 * a(i + nh) + C1 * a(i + 1) - C2 * a(i + nh1)) as f32;
            j += 2;
        }
    }
    b[..n].copy_from_slice(&wksp[1..=n]);
}

/// `wt1`: the transform down to (forward) or up from (inverse) a quarter
/// of the length.
pub fn wt1(a: &mut [f32], n: usize, isign: i32) {
    let inverse_start_length = n / 4;
    if n < inverse_start_length || inverse_start_length == 0 {
        // C loops forever on nn >>= 1 reaching 0 when n < 4; daub4 does
        // nothing for n < 4 anyway
        return;
    }
    if isign >= 0 {
        let mut nn = n;
        while nn >= inverse_start_length {
            daub4(a, nn, isign);
            nn >>= 1;
        }
    } else {
        let mut nn = inverse_start_length;
        while nn <= n {
            daub4(a, nn, isign);
            nn <<= 1;
        }
    }
}

/// `numBits`: the number of bits required by each value.
fn num_bits(v: u32) -> u32 {
    32 - v.leading_zeros()
}

/// `MuLawEncode`.
pub fn mulaw_encode(s: i16) -> u8 {
    let sign: u8 = if s < 0 { 0 } else { 0x80 };
    // C negates a short: -32768 stays negative and then clamps below
    let s = if s < 0 { s.wrapping_neg() } else { s };
    let mut adjusted = i64::from(s) as u64;
    adjusted = adjusted.wrapping_add(128 + 4);
    if adjusted > 32767 {
        adjusted = 32767;
    }
    let exponent = (num_bits(((adjusted >> 7) & 0xff) as u32) as u8).wrapping_sub(1);
    let mantissa = ((adjusted >> (u32::from(exponent) + 3)) & 0xf) as u8;
    !(sign | (exponent << 4) | mantissa)
}

/// `MuLawDecode`.
pub fn mulaw_decode(ulaw: u8) -> i16 {
    let ulaw = !ulaw;
    let exponent = (ulaw >> 4) & 0x7;
    let mantissa = i32::from(ulaw & 0xf) + 16;
    let adjusted = (mantissa << (exponent + 3)) - 128 - 4;
    (if ulaw & 0x80 != 0 { adjusted } else { -adjusted }) as i16
}

/// `mulawToShort`.
pub fn mulaw_to_short() -> &'static [i16; 256] {
    static TABLE: OnceLock<[i16; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|i| mulaw_decode(i as u8)))
}

/// Samples in one wavelet / mu-law chunk (`SND_CHUNK_SIZE * 2`).
pub const MULAW_CHUNK_SAMPLES: usize = SND_CHUNK_SIZE * 2;

/// `encodeWavelet`: transforms blocks of 2048 samples and stores the
/// coefficients mu-law encoded.
pub fn encode_wavelet(packets: &[i16], mut alloc: impl FnMut() -> SndBuffer) -> Vec<SndBuffer> {
    let mut chunks = Vec::new();
    let mut pos = 0usize;
    let mut samples = packets.len() as i32;
    while samples > 0 {
        let mut size = samples.min(MULAW_CHUNK_SAMPLES as i32) as usize;
        if size < 4 {
            // C reads past the end of the input here; pad with silence
            size = 4;
        }
        let mut chunk = alloc();
        let mut wksp: Vec<f32> = (0..size).map(|i| f32::from(packets.get(pos + i).copied().unwrap_or(0))).collect();
        pos += size;
        wt1(&mut wksp, size, 1);
        let out: Vec<u8> = wksp.iter().map(|&t| mulaw_encode(t.clamp(-32768.0, 32767.0) as i16)).collect();
        chunk.set_bytes(&out);
        chunk.size = size as i32;
        chunks.push(chunk);
        samples -= size as i32;
    }
    chunks
}

/// `decodeWavelet`: decodes a chunk's `size` samples into `to`.
pub fn decode_wavelet(chunk: &SndBuffer, to: &mut [i16]) {
    let table = mulaw_to_short();
    let size = (chunk.size.max(0) as usize).min(MULAW_CHUNK_SAMPLES);
    let mut wksp: Vec<f32> = (0..size).map(|i| f32::from(table[chunk.byte(i) as usize])).collect();
    wt1(&mut wksp, size, -1);
    for (t, w) in to.iter_mut().zip(&wksp) {
        *t = *w as i16;
    }
}

/// `encodeMuLaw`: mu-law with the quantization error fed into the next
/// sample.
pub fn encode_mulaw(packets: &[i16], mut alloc: impl FnMut() -> SndBuffer) -> Vec<SndBuffer> {
    let table = mulaw_to_short();
    let mut chunks = Vec::new();
    let mut grade = 0i32;
    for block in packets.chunks(MULAW_CHUNK_SAMPLES) {
        let mut chunk = alloc();
        let mut out = Vec::with_capacity(block.len());
        for &p in block {
            let poop = (i32::from(p) + grade).clamp(-32768, 32767);
            let b = mulaw_encode(poop as i16);
            out.push(b);
            grade = poop - i32::from(table[b as usize]);
        }
        chunk.set_bytes(&out);
        chunk.size = block.len() as i32;
        chunks.push(chunk);
    }
    chunks
}

/// `decodeMuLaw`.
pub fn decode_mulaw(chunk: &SndBuffer, to: &mut [i16]) {
    let table = mulaw_to_short();
    let size = (chunk.size.max(0) as usize).min(MULAW_CHUNK_SAMPLES);
    for (i, t) in to.iter_mut().take(size).enumerate() {
        *t = table[chunk.byte(i) as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mulaw_round_trip() {
        // every code decodes to a value that encodes back to it (except
        // the two zeros)
        for b in 0..=255u8 {
            let s = mulaw_decode(b);
            let e = mulaw_encode(s);
            assert_eq!(mulaw_decode(e), s, "code {b:#x}");
        }
        // the error is small relative to the magnitude
        for s in (-32768i32..32768).step_by(97) {
            let d = i32::from(mulaw_decode(mulaw_encode(s as i16)));
            assert!((d - s).abs() <= s.abs() / 8 + 16, "{s} -> {d}");
        }
        // zero comes back as -4 (the bias of the coder)
        assert_eq!(mulaw_decode(mulaw_encode(0)), -4);
        assert_eq!(mulaw_encode(-32768), mulaw_encode(-32767));
        assert_eq!(mulaw_to_short()[0xff], 4);
    }

    #[test]
    fn mulaw_chunks() {
        let input: Vec<i16> = (0..3000).map(|i| ((i as f64 * 0.01).sin() * 20000.0) as i16).collect();
        let chunks = encode_mulaw(&input, SndBuffer::new);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1].size, 3000 - 2048);
        let mut out = vec![0i16; 2048];
        let mut all = Vec::new();
        for c in &chunks {
            decode_mulaw(c, &mut out);
            all.extend_from_slice(&out[..c.size as usize]);
        }
        let err = input.iter().zip(&all).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap();
        assert!(err < 1100, "max error {err}");
    }

    #[test]
    fn daub4_inverts() {
        let orig: Vec<f32> = (0..64).map(|i| ((i * 37) % 23) as f32 - 11.0).collect();
        let mut a = orig.clone();
        daub4(&mut a, 64, 1);
        assert_ne!(a, orig);
        daub4(&mut a, 64, -1);
        for (x, y) in a.iter().zip(&orig) {
            assert!((x - y).abs() < 1e-3, "{x} {y}");
        }
        let mut a = orig.clone();
        wt1(&mut a, 64, 1);
        wt1(&mut a, 64, -1);
        for (x, y) in a.iter().zip(&orig) {
            assert!((x - y).abs() < 1e-3, "{x} {y}");
        }
    }

    #[test]
    fn wavelet_round_trip() {
        let input: Vec<i16> = (0..2048).map(|i| ((i as f64 * 0.02).sin() * 8000.0) as i16).collect();
        let chunks = encode_wavelet(&input, SndBuffer::new);
        assert_eq!(chunks.len(), 1);
        let mut out = vec![0i16; 2048];
        decode_wavelet(&chunks[0], &mut out);
        // lossy (mu-law on the coefficients): compare the signal energy of
        // the error with the input's
        let e: f64 = input.iter().zip(&out).map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2)).sum();
        let s: f64 = input.iter().map(|a| f64::from(*a).powi(2)).sum();
        assert!(e / s < 0.01, "snr {}", e / s);
    }
}
