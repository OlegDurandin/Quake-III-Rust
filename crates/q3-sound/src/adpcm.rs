//! Intel/DVI (IMA) ADPCM coder (`snd_adpcm.c`).
//!
//! 4 bits per sample; each sound chunk starts with the coder state
//! (`adpcm_state_t`) so it can be decoded on its own.

use crate::mem::{SND_CHUNK_SIZE, SND_CHUNK_SIZE_BYTE, SndBuffer, WavInfo};
use crate::mix::PAINTBUFFER_SIZE;

/// `adpcm_state_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdpcmState {
    /// Previous output value.
    pub sample: i16,
    /// Index into the step size table.
    pub index: i8,
}

/// Intel ADPCM step variation table (`indexTable`).
const INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// `stepsizeTable`.
const STEPSIZE_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

/// `S_AdpcmEncode`: encodes `indata` into `outdata` (two samples a byte,
/// high nibble first); `outdata` needs `(len + 1) / 2` bytes.
pub fn adpcm_encode(indata: &[i16], outdata: &mut [u8], state: &mut AdpcmState) {
    let mut valpred = i32::from(state.sample);
    let mut index = i32::from(state.index);
    let mut step = STEPSIZE_TABLE[index as usize];
    let mut outputbuffer = 0i32;
    let mut bufferstep = true;
    let mut outp = 0usize;

    for &val in indata {
        let val = i32::from(val);

        // Step 1 - compute difference with previous value
        let mut diff = val - valpred;
        let sign = if diff < 0 { 8 } else { 0 };
        if sign != 0 {
            diff = -diff;
        }

        // Step 2 - divide and clamp (approximately delta = diff*4/step)
        let mut delta = 0;
        let mut vpdiff = step >> 3;
        if diff >= step {
            delta = 4;
            diff -= step;
            vpdiff += step;
        }
        step >>= 1;
        if diff >= step {
            delta |= 2;
            diff -= step;
            vpdiff += step;
        }
        step >>= 1;
        if diff >= step {
            delta |= 1;
            vpdiff += step;
        }

        // Step 3 - update previous value
        if sign != 0 {
            valpred -= vpdiff;
        } else {
            valpred += vpdiff;
        }

        // Step 4 - clamp previous value to 16 bits
        valpred = valpred.clamp(-32768, 32767);

        // Step 5 - assemble value, update index and step values
        delta |= sign;
        index = (index + INDEX_TABLE[delta as usize]).clamp(0, 88);
        step = STEPSIZE_TABLE[index as usize];

        // Step 6 - output value
        if bufferstep {
            outputbuffer = (delta << 4) & 0xf0;
        } else {
            outdata[outp] = ((delta & 0x0f) | outputbuffer) as u8;
            outp += 1;
        }
        bufferstep = !bufferstep;
    }

    // output last step, if needed
    if !bufferstep {
        outdata[outp] = outputbuffer as u8;
    }

    state.sample = valpred as i16;
    state.index = index as i8;
}

/// `S_AdpcmDecode`: decodes `outdata.len()` samples from `indata`.
pub fn adpcm_decode(indata: &[u8], outdata: &mut [i16], state: &mut AdpcmState) {
    let mut valpred = i32::from(state.sample);
    let mut index = i32::from(state.index);
    let mut step = STEPSIZE_TABLE[index as usize];
    let mut bufferstep = false;
    let mut inputbuffer = 0i32;
    let mut inp = 0usize;

    for out in outdata.iter_mut() {
        // Step 1 - get the delta value
        let mut delta;
        if bufferstep {
            delta = inputbuffer & 0xf;
        } else {
            inputbuffer = i32::from(indata.get(inp).copied().unwrap_or(0) as i8);
            inp += 1;
            delta = (inputbuffer >> 4) & 0xf;
        }
        bufferstep = !bufferstep;

        // Step 2 - find new index value (for later)
        index = (index + INDEX_TABLE[delta as usize]).clamp(0, 88);

        // Step 3 - separate sign and magnitude
        let sign = delta & 8;
        delta &= 7;

        // Step 4 - compute difference and new predicted value
        let mut vpdiff = step >> 3;
        if delta & 4 != 0 {
            vpdiff += step;
        }
        if delta & 2 != 0 {
            vpdiff += step >> 1;
        }
        if delta & 1 != 0 {
            vpdiff += step >> 2;
        }
        if sign != 0 {
            valpred -= vpdiff;
        } else {
            valpred += vpdiff;
        }

        // Step 5 - clamp output value
        valpred = valpred.clamp(-32768, 32767);

        // Step 6 - update step value
        step = STEPSIZE_TABLE[index as usize];

        // Step 7 - output value
        *out = valpred as i16;
    }

    state.sample = valpred as i16;
    state.index = index as i8;
}

/// `S_AdpcmMemoryNeeded`: bytes needed to store `info` in the ADPCM format
/// at `speed` Hz.
pub fn adpcm_memory_needed(info: &WavInfo, speed: i32) -> i32 {
    // scale to convert from input sampling rate to desired sampling rate
    let scale = info.rate as f32 / speed as f32;
    // number of samples at playback sampling rate
    let scaled_sample_count = (info.samples as f32 / scale) as i32;
    // 4 bits per sample
    let sample_memory = scaled_sample_count / 2;
    // sample blocks of PAINTBUFFER_SIZE
    let mut block_count = scaled_sample_count / PAINTBUFFER_SIZE as i32;
    if scaled_sample_count % PAINTBUFFER_SIZE as i32 != 0 {
        block_count += 1;
    }
    // memory for the block headers (sizeof(adpcm_state_t) == 4)
    let header_memory = block_count * 4;
    sample_memory + header_memory
}

/// Samples in one ADPCM chunk (`SND_CHUNK_SIZE_BYTE * 2`).
pub const ADPCM_CHUNK_SAMPLES: usize = SND_CHUNK_SIZE_BYTE * 2;

/// `S_AdpcmGetSamples`: decodes a whole chunk (4096 samples) into `to`.
pub fn adpcm_get_samples(chunk: &SndBuffer, to: &mut [i16]) {
    let mut state = chunk.adpcm;
    let bytes = chunk.bytes();
    adpcm_decode(&bytes, &mut to[..ADPCM_CHUNK_SAMPLES], &mut state);
}

/// `S_AdpcmEncodeSound`: encodes `samples` into chunks of 4096 samples,
/// each starting with the coder state. `alloc` is `SND_malloc`.
pub fn adpcm_encode_sound(samples: &[i16], mut alloc: impl FnMut() -> SndBuffer) -> Vec<SndBuffer> {
    let mut chunks = Vec::new();
    let mut state = AdpcmState { sample: samples.first().copied().unwrap_or(0), index: 0 };
    let mut out = [0u8; SND_CHUNK_SIZE_BYTE];
    for block in samples.chunks(ADPCM_CHUNK_SAMPLES) {
        let mut chunk = alloc();
        // output the header
        chunk.adpcm = state;
        out.fill(0);
        adpcm_encode(block, &mut out, &mut state);
        chunk.set_bytes(&out);
        chunks.push(chunk);
    }
    debug_assert_eq!(SND_CHUNK_SIZE * 2, SND_CHUNK_SIZE_BYTE);
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(n: usize) -> Vec<i16> {
        (0..n).map(|i| ((i as f64 * 0.05).sin() * 12000.0) as i16).collect()
    }

    #[test]
    fn round_trip_is_close() {
        let input = sine(1000);
        let mut enc = vec![0u8; 500];
        let mut st = AdpcmState { sample: input[0], index: 0 };
        let start = st;
        adpcm_encode(&input, &mut enc, &mut st);
        let mut dec = vec![0i16; 1000];
        let mut st2 = start;
        adpcm_decode(&enc, &mut dec, &mut st2);
        // the decoder tracks the encoder's prediction exactly
        assert_eq!(st, st2);
        let err: i64 = input.iter().zip(&dec).skip(16).map(|(a, b)| (i64::from(*a) - i64::from(*b)).abs()).max().unwrap();
        assert!(err < 600, "max error {err}");
    }

    #[test]
    fn known_values() {
        // a step from 0 to 1000: the coder saturates the delta and grows
        // the step size
        let mut enc = [0u8; 2];
        let mut st = AdpcmState::default();
        adpcm_encode(&[1000, 1000, 1000, 1000], &mut enc, &mut st);
        assert_eq!(enc, [0x77, 0x77]);
        let mut dec = [0i16; 4];
        let mut st2 = AdpcmState::default();
        adpcm_decode(&enc, &mut dec, &mut st2);
        // 7*... vpdiff = 7>>3 + 7 + 3 + 1 = 11; then step 16: 2+16+8+4 = 30
        assert_eq!(dec[0], 11);
        assert_eq!(dec[1], 41);
        assert_eq!(st, st2);
    }

    #[test]
    fn encode_sound_chunks() {
        let input = sine(ADPCM_CHUNK_SAMPLES * 2 + 100);
        let chunks = adpcm_encode_sound(&input, SndBuffer::new);
        assert_eq!(chunks.len(), 3);
        let mut out = vec![0i16; ADPCM_CHUNK_SAMPLES];
        let mut all = Vec::new();
        for c in &chunks {
            adpcm_get_samples(c, &mut out);
            all.extend_from_slice(&out);
        }
        let err = input.iter().zip(&all).skip(16).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap();
        assert!(err < 600, "max error {err}");
    }

    #[test]
    fn memory_needed() {
        let info = WavInfo { format: 1, rate: 22050, width: 2, channels: 1, samples: 10000, dataofs: 0 };
        // 5000 bytes + 3 blocks * 4
        assert_eq!(adpcm_memory_needed(&info, 22050), 5012);
    }
}
