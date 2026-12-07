//! Sound caching (`snd_mem.c`): WAV parsing, resampling to the output
//! rate, and the sound chunk allocator.
//!
//! C carves `com_soundMegs * 1536` `sndBuffer`s out of one block and pages
//! out the least recently used sound when it runs dry. Here every chunk is
//! an owned [`SndBuffer`] in its sound's `Vec`; [`SndMemory`] keeps the
//! same budget so `S_FreeOldestSound` paging still happens.

use crate::adpcm::AdpcmState;
use q3_shared::com_printf;

/// `SND_CHUNK_SIZE`: samples in one chunk.
pub const SND_CHUNK_SIZE: usize = 1024;
/// `SND_CHUNK_SIZE_FLOAT`.
pub const SND_CHUNK_SIZE_FLOAT: usize = SND_CHUNK_SIZE / 2;
/// `SND_CHUNK_SIZE_BYTE`: bytes in one chunk.
pub const SND_CHUNK_SIZE_BYTE: usize = SND_CHUNK_SIZE * 2;

/// `DEF_COMSOUNDMEGS`.
pub const DEF_COMSOUNDMEGS: &str = "8";

/// `WAV_FORMAT_PCM`.
pub const WAV_FORMAT_PCM: i32 = 1;

/// `sndBuffer`: one chunk of a sound. The chunk list (`next`) is the
/// position in [`crate::dma::Sfx::sound_data`].
#[derive(Clone)]
pub struct SndBuffer {
    /// 16-bit samples, or (ADPCM, mu-law, wavelet) the bytes of the
    /// compressed data stored little-endian, as C's `(byte *)sndChunk`.
    pub snd_chunk: [i16; SND_CHUNK_SIZE],
    /// Samples in the chunk (wavelet / mu-law).
    pub size: i32,
    /// The ADPCM state at the start of the chunk.
    pub adpcm: AdpcmState,
}

impl SndBuffer {
    pub fn new() -> SndBuffer {
        SndBuffer { snd_chunk: [0; SND_CHUNK_SIZE], size: 0, adpcm: AdpcmState::default() }
    }

    /// Byte `k` of the chunk (`((byte *)sndChunk)[k]` on a little-endian
    /// machine).
    #[inline]
    pub fn byte(&self, k: usize) -> u8 {
        (self.snd_chunk[k >> 1] as u16 >> ((k & 1) * 8)) as u8
    }

    /// The chunk as bytes.
    pub fn bytes(&self) -> [u8; SND_CHUNK_SIZE_BYTE] {
        let mut out = [0u8; SND_CHUNK_SIZE_BYTE];
        for (o, s) in out.as_chunks_mut::<2>().0.iter_mut().zip(&self.snd_chunk) {
            o.copy_from_slice(&s.to_le_bytes());
        }
        out
    }

    /// Stores `bytes` (at most [`SND_CHUNK_SIZE_BYTE`]) at the start of
    /// the chunk.
    pub fn set_bytes(&mut self, bytes: &[u8]) {
        for (k, &b) in bytes.iter().enumerate().take(SND_CHUNK_SIZE_BYTE) {
            let s = &mut self.snd_chunk[k >> 1];
            let shift = (k & 1) * 8;
            *s = ((*s as u16 & !(0xff << shift)) | (u16::from(b) << shift)) as i16;
        }
    }
}

impl Default for SndBuffer {
    fn default() -> Self {
        SndBuffer::new()
    }
}

impl std::fmt::Debug for SndBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SndBuffer").field("size", &self.size).field("adpcm", &self.adpcm).finish_non_exhaustive()
    }
}

/// `sizeof(sndBuffer)` for the memory statistics (64-bit C layout).
pub const SND_BUFFER_BYTES: i32 = (SND_CHUNK_SIZE * 2 + 8 + 4 + 4) as i32;

/// The chunk budget of `SND_setup` / `SND_malloc` / `SND_free`.
#[derive(Debug, Default, Clone)]
pub struct SndMemory {
    /// Chunks available (`scs` minus those handed out).
    pub free_chunks: i32,
    /// Total chunks (`scs`).
    pub total_chunks: i32,
    /// `inUse`: free bytes (C's misnomer, printed by `S_DisplayFreeMemory`).
    pub in_use: i32,
    /// `totalInUse`: bytes ever allocated.
    pub total_in_use: i32,
    pub started: bool,
}

impl SndMemory {
    /// `SND_setup`: `megs` is `com_soundMegs`.
    pub fn setup(&mut self, megs: i32) {
        let scs = megs.max(1) * 1536;
        self.total_chunks = scs;
        self.free_chunks = scs;
        self.in_use = scs * SND_BUFFER_BYTES;
        self.total_in_use = 0;
        self.started = true;
        com_printf!("Sound memory manager started\n");
    }

    /// `SND_malloc` without the paging (the caller frees the oldest sound
    /// while this is `false`).
    pub fn has_free(&self) -> bool {
        self.free_chunks > 0
    }

    /// `SND_malloc`'s bookkeeping.
    pub fn take(&mut self) {
        self.free_chunks -= 1;
        self.in_use -= SND_BUFFER_BYTES;
        self.total_in_use += SND_BUFFER_BYTES;
    }

    /// `SND_free` for `n` chunks.
    pub fn give_back(&mut self, n: usize) {
        self.free_chunks += n as i32;
        self.in_use += n as i32 * SND_BUFFER_BYTES;
    }

    /// `S_DisplayFreeMemory`.
    pub fn display(&self) {
        com_printf!("{} bytes free sound buffer memory, {} total used\n", self.in_use, self.total_in_use);
    }
}

/// `wavinfo_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WavInfo {
    pub format: i32,
    pub rate: i32,
    /// Bytes per sample.
    pub width: i32,
    pub channels: i32,
    /// Samples (frames for stereo: see [`get_wavinfo`]).
    pub samples: i32,
    /// The sample data starts this many bytes from the file start.
    pub dataofs: i32,
}

fn le16(wav: &[u8], p: usize) -> i32 {
    match wav.get(p..p + 2) {
        Some(b) => i32::from(i16::from_le_bytes([b[0], b[1]])),
        None => 0,
    }
}

fn le32(wav: &[u8], p: usize) -> i32 {
    match wav.get(p..p + 4) {
        Some(b) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

/// `FindChunk` / `FindNextChunk`: scans the chunks from `start` to `end`
/// for `name`; returns the chunk's offset and length.
///
/// ioq3 fix: a chunk header past the end of the file ends the scan
/// instead of reading out of bounds.
fn find_chunk(wav: &[u8], start: usize, end: usize, name: &[u8; 4]) -> Option<(usize, i32)> {
    let mut last_chunk = start;
    loop {
        let p = last_chunk;
        if p >= end || p + 8 > wav.len() {
            // didn't find the chunk
            return None;
        }
        let len = le32(wav, p + 4);
        if len < 0 {
            return None;
        }
        last_chunk = p.saturating_add(8).saturating_add(((len as usize) + 1) & !1);
        if &wav[p..p + 4] == name {
            return Some((p, len));
        }
    }
}

/// `GetWavinfo`: parses the RIFF header of a WAV file.
///
/// `samples` is the size of the data chunk divided by the sample width
/// (C does not divide by the channels; stereo files are rejected by
/// `S_LoadSound`). ioq3 fix: the data chunk is clamped to the bytes
/// actually in the file, so a truncated file can't make the resampler read
/// past the end.
pub fn get_wavinfo(name: &str, wav: &[u8]) -> WavInfo {
    let mut info = WavInfo::default();
    let _ = name;
    let end = wav.len();

    // find "RIFF" chunk
    let riff = find_chunk(wav, 0, end, b"RIFF");
    let Some((riff, _)) = riff.filter(|&(p, _)| wav.get(p + 8..p + 12) == Some(b"WAVE")) else {
        com_printf!("Missing RIFF/WAVE chunks\n");
        return info;
    };

    // get "fmt " chunk
    let iff_data = riff + 12;
    let Some((fmt, _)) = find_chunk(wav, iff_data, end, b"fmt ") else {
        com_printf!("Missing fmt chunk\n");
        return info;
    };
    let p = fmt + 8;
    info.format = le16(wav, p);
    info.channels = le16(wav, p + 2);
    info.rate = le32(wav, p + 4);
    info.width = le16(wav, p + 14) / 8;

    if info.format != WAV_FORMAT_PCM {
        com_printf!("Microsoft PCM format only\n");
        return info;
    }

    // find data chunk
    let Some((data, len)) = find_chunk(wav, iff_data, end, b"data") else {
        com_printf!("Missing data chunk\n");
        return info;
    };
    let dataofs = data + 8;
    // ioq3 fix: no division by zero for a width below 8 bits
    if info.width <= 0 {
        com_printf!("Less than 8 bit sound is not supported\n");
        info.channels = 0;
        return info;
    }
    let avail = wav.len().saturating_sub(dataofs) as i32;
    info.samples = len.min(avail) / info.width;
    info.dataofs = dataofs as i32;
    info
}

/// One sample of the source data as 16 bits.
#[inline]
fn source_sample(data: &[u8], inwidth: i32, srcsample: usize) -> i32 {
    if inwidth == 2 {
        let p = srcsample * 2;
        match data.get(p..p + 2) {
            Some(b) => i32::from(i16::from_le_bytes([b[0], b[1]])),
            None => 0,
        }
    } else {
        match data.get(srcsample) {
            Some(&b) => (i32::from(b) - 128) << 8,
            None => 0,
        }
    }
}

/// `ResampleSfxRaw`: resamples `samples` mono samples of `data` from
/// `inrate` to `speed` Hz (nearest sample, 8.8 fixed point step).
///
/// ioq3 fix: the source position is accumulated (`srcsample +=
/// samplefrac >> 8`) so long sounds don't overflow the fraction; the
/// result is the same.
pub fn resample_sfx_raw(inrate: i32, inwidth: i32, samples: i32, data: &[u8], speed: i32) -> Vec<i16> {
    let stepscale = inrate as f32 / speed as f32; // this is usually 0.5, 1, or 2
    let outcount = (samples as f32 / stepscale) as i32;
    let fracstep = (stepscale * 256.0) as i32;
    let mut srcsample = 0usize;
    let mut samplefrac = 0i32;
    let mut out = Vec::with_capacity(outcount.max(0) as usize);
    for _ in 0..outcount.max(0) {
        srcsample += (samplefrac >> 8) as usize;
        samplefrac &= 255;
        samplefrac += fracstep;
        out.push(source_sample(data, inwidth, srcsample) as i16);
    }
    out
}

/// `ResampleSfx`: as [`resample_sfx_raw`], split into chunks allocated by
/// `alloc` (`SND_malloc`).
pub fn resample_sfx(
    inrate: i32,
    inwidth: i32,
    samples: i32,
    data: &[u8],
    speed: i32,
    alloc: impl FnMut() -> SndBuffer,
) -> (Vec<SndBuffer>, i32) {
    let raw = resample_sfx_raw(inrate, inwidth, samples, data, speed);
    (chunk_samples(&raw, alloc), raw.len() as i32)
}

/// Copies 16-bit samples into chunks of [`SND_CHUNK_SIZE`].
pub fn chunk_samples(samples: &[i16], mut alloc: impl FnMut() -> SndBuffer) -> Vec<SndBuffer> {
    samples
        .chunks(SND_CHUNK_SIZE)
        .map(|part| {
            let mut chunk = alloc();
            chunk.snd_chunk[..part.len()].copy_from_slice(part);
            chunk
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A mono 16-bit (or 8-bit) PCM WAV file.
    pub fn make_wav(rate: i32, width: i32, channels: i32, data: &[u8]) -> Vec<u8> {
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data.len() as i32).to_le_bytes());
        w.extend_from_slice(b"WAVE");
        // a chunk the parser must skip
        w.extend_from_slice(b"LIST");
        w.extend_from_slice(&3i32.to_le_bytes());
        w.extend_from_slice(&[1, 2, 3, 0]);
        w.extend_from_slice(b"fmt ");
        w.extend_from_slice(&16i32.to_le_bytes());
        w.extend_from_slice(&1i16.to_le_bytes());
        w.extend_from_slice(&(channels as i16).to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * width * channels).to_le_bytes());
        w.extend_from_slice(&((width * channels) as i16).to_le_bytes());
        w.extend_from_slice(&((width * 8) as i16).to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data.len() as i32).to_le_bytes());
        w.extend_from_slice(data);
        w
    }

    #[test]
    fn wavinfo_synthetic() {
        let data: Vec<u8> = (0..200i16).flat_map(|s| s.to_le_bytes()).collect();
        let wav = make_wav(22050, 2, 1, &data);
        let info = get_wavinfo("x", &wav);
        assert_eq!(info.format, 1);
        assert_eq!(info.rate, 22050);
        assert_eq!(info.width, 2);
        assert_eq!(info.channels, 1);
        assert_eq!(info.samples, 200);
        assert_eq!(&wav[info.dataofs as usize..info.dataofs as usize + 4], &[0, 0, 1, 0]);
    }

    #[test]
    fn wavinfo_truncated_and_garbage() {
        let data: Vec<u8> = (0..200i16).flat_map(|s| s.to_le_bytes()).collect();
        let wav = make_wav(22050, 2, 1, &data);
        // cut the data short: samples are clamped to what's there
        let info = get_wavinfo("x", &wav[..wav.len() - 100]);
        assert_eq!(info.samples, 150);
        // cut inside the header
        assert_eq!(get_wavinfo("x", &wav[..30]).channels, 0);
        assert_eq!(get_wavinfo("x", b"").channels, 0);
        assert_eq!(get_wavinfo("x", b"RIFF\xff\xff\xff\x7fWAVE").channels, 0);
    }

    #[test]
    fn resample() {
        let data: Vec<u8> = (0..100i16).flat_map(|s| (s * 10).to_le_bytes()).collect();
        // 11k -> 22k doubles each sample
        let out = resample_sfx_raw(11025, 2, 100, &data, 22050);
        assert_eq!(out.len(), 200);
        assert_eq!(&out[..6], &[0, 0, 10, 10, 20, 20]);
        // 44k -> 22k takes every other one
        let out = resample_sfx_raw(44100, 2, 100, &data, 22050);
        assert_eq!(out.len(), 50);
        assert_eq!(&out[..3], &[0, 20, 40]);
        // 8 bit
        let out = resample_sfx_raw(22050, 1, 3, &[128, 255, 0], 22050);
        assert_eq!(out, vec![0, 127 << 8, -128 << 8]);
        // chunks
        let (chunks, len) = resample_sfx(22050, 2, 100, &data, 22050, SndBuffer::new);
        assert_eq!((chunks.len(), len), (1, 100));
        assert_eq!(chunks[0].snd_chunk[99], 990);
    }

    #[test]
    fn chunk_bytes() {
        let mut c = SndBuffer::new();
        c.set_bytes(&[1, 2, 3]);
        assert_eq!(c.snd_chunk[0], 0x0201);
        assert_eq!(c.byte(2), 3);
        assert_eq!(&c.bytes()[..4], &[1, 2, 3, 0]);
    }
}
