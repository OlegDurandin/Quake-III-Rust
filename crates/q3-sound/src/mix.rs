//! Portable code to mix sounds (`snd_mix.c`).
//!
//! Channels are mixed into a paint buffer of 24.8 fixed point stereo
//! pairs, then clamped into the device's ring buffer. Integer math as C,
//! so the output is bit-exact.

use crate::adpcm::{ADPCM_CHUNK_SAMPLES, adpcm_get_samples};
use crate::device::DmaInfo;
use crate::dma::{Channel, MAX_RAW_SAMPLES, Sfx, Sound};
use crate::mem::{SND_CHUNK_SIZE, SND_CHUNK_SIZE_FLOAT};
use crate::wavelet::{MULAW_CHUNK_SAMPLES, decode_wavelet, mulaw_to_short};

/// `PAINTBUFFER_SIZE`: in sample pairs.
pub const PAINTBUFFER_SIZE: usize = 4096;

/// `portable_samplepair_t`: the final values are clamped to +/- 0x00ffff00
/// and shifted down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SamplePair {
    pub left: i32,
    pub right: i32,
}

/// `sfxScratchBuffer` / `sfxScratchPointer` / `sfxScratchIndex`: the last
/// decoded compressed chunk.
#[derive(Debug, Clone)]
pub struct Scratch {
    pub buffer: Vec<i16>,
    /// The sound (index into the known sfx) decoded into `buffer`.
    pub pointer: Option<usize>,
    pub index: i32,
}

impl Default for Scratch {
    fn default() -> Self {
        Scratch { buffer: vec![0; SND_CHUNK_SIZE * 4], pointer: None, index: 0 }
    }
}

/// The next chunk of a sound, wrapping to the first (`chunk->next`, and
/// `if (!chunk) chunk = sc->soundData` where C does that).
#[inline]
fn next_chunk(sc: &Sfx, chunk: usize) -> usize {
    if chunk + 1 < sc.sound_data.len() { chunk + 1 } else { 0 }
}

/// `S_PaintChannelFrom16`.
fn paint_channel_from16(ch: &Channel, sc: &Sfx, count: i32, mut sample_offset: i32, samp: &mut [SamplePair], snd_vol: i32) {
    if sc.sound_data.is_empty() {
        return;
    }
    if ch.doppler {
        sample_offset = (sample_offset as f32 * ch.old_doppler_scale) as i32;
    }

    let mut chunk = 0usize;
    while sample_offset >= SND_CHUNK_SIZE as i32 {
        chunk = next_chunk(sc, chunk);
        sample_offset -= SND_CHUNK_SIZE as i32;
    }
    let mut sample_offset = sample_offset.max(0) as usize;

    if !ch.doppler || ch.doppler_scale == 1.0 {
        let leftvol = ch.leftvol * snd_vol;
        let rightvol = ch.rightvol * snd_vol;
        let length = samp.len().min(count as usize);
        let mut output = &mut samp[..length];
        while !output.is_empty() {
            let samples = &sc.sound_data[chunk].snd_chunk[sample_offset..];
            let length = output.len().min(samples.len());
            let (block, tail) = output.split_at_mut(length);
            for (s, &value) in block.iter_mut().zip(samples) {
                let data = i32::from(value);
                s.left += (data * leftvol) >> 8;
                s.right += (data * rightvol) >> 8;
            }
            output = tail;
            chunk = next_chunk(sc, chunk);
            sample_offset = 0;
        }
    } else {
        let fleftvol = (ch.leftvol * snd_vol) as f32;
        let frightvol = (ch.rightvol * snd_vol) as f32;
        let mut ooff = sample_offset as f32;
        let mut samples = &sc.sound_data[chunk].snd_chunk;
        for s in samp.iter_mut().take(count as usize) {
            let aoff = ooff as i32;
            ooff += ch.doppler_scale;
            let boff = ooff as i32;
            let mut fdata = 0f32;
            for j in aoff..boff {
                if j == SND_CHUNK_SIZE as i32 {
                    chunk = next_chunk(sc, chunk);
                    samples = &sc.sound_data[chunk].snd_chunk;
                    ooff -= SND_CHUNK_SIZE as f32;
                }
                fdata += f32::from(samples[(j as usize) & (SND_CHUNK_SIZE - 1)]);
            }
            let fdiv = (256 * (boff - aoff)) as f32;
            if fdiv == 0.0 {
                continue;
            }
            s.left = (s.left as f32 + (fdata * fleftvol) / fdiv) as i32;
            s.right = (s.right as f32 + (fdata * frightvol) / fdiv) as i32;
        }
    }
}

/// `S_PaintChannelFromWavelet`.
///
/// Fix: C decodes the first chunk with `S_AdpcmGetSamples` (wrong codec);
/// this uses `decodeWavelet`. Unused by retail (wavelet compression is
/// compiled out).
#[allow(clippy::too_many_arguments)]
fn paint_channel_from_wavelet(
    ch: &Channel,
    sc: &Sfx,
    sfx_index: usize,
    count: i32,
    mut sample_offset: i32,
    samp: &mut [SamplePair],
    snd_vol: i32,
    scratch: &mut Scratch,
) {
    if sc.sound_data.is_empty() {
        return;
    }
    let leftvol = ch.leftvol * snd_vol;
    let rightvol = ch.rightvol * snd_vol;

    let mut i = 0;
    let mut chunk = 0usize;
    while sample_offset >= (SND_CHUNK_SIZE_FLOAT * 4) as i32 {
        chunk = next_chunk(sc, chunk);
        sample_offset -= (SND_CHUNK_SIZE_FLOAT * 4) as i32;
        i += 1;
    }

    if i != scratch.index || scratch.pointer != Some(sfx_index) {
        decode_wavelet(&sc.sound_data[chunk], &mut scratch.buffer);
        scratch.index = i;
        scratch.pointer = Some(sfx_index);
    }

    let mut sample_offset = sample_offset.max(0) as usize;
    for s in samp.iter_mut().take(count as usize) {
        let data = i32::from(scratch.buffer[sample_offset]);
        sample_offset += 1;
        s.left += (data * leftvol) >> 8;
        s.right += (data * rightvol) >> 8;
        if sample_offset == SND_CHUNK_SIZE * 2 {
            chunk = next_chunk(sc, chunk);
            decode_wavelet(&sc.sound_data[chunk], &mut scratch.buffer);
            scratch.index += 1;
            sample_offset = 0;
        }
    }
}

/// `S_PaintChannelFromADPCM`.
#[allow(clippy::too_many_arguments)]
fn paint_channel_from_adpcm(
    ch: &Channel,
    sc: &Sfx,
    sfx_index: usize,
    count: i32,
    mut sample_offset: i32,
    samp: &mut [SamplePair],
    snd_vol: i32,
    scratch: &mut Scratch,
) {
    if sc.sound_data.is_empty() {
        return;
    }
    let leftvol = ch.leftvol * snd_vol;
    let rightvol = ch.rightvol * snd_vol;

    if ch.doppler {
        sample_offset = (sample_offset as f32 * ch.old_doppler_scale) as i32;
    }

    let mut i = 0;
    let mut chunk = 0usize;
    while sample_offset >= ADPCM_CHUNK_SAMPLES as i32 {
        chunk = next_chunk(sc, chunk);
        sample_offset -= ADPCM_CHUNK_SAMPLES as i32;
        i += 1;
    }

    if i != scratch.index || scratch.pointer != Some(sfx_index) {
        adpcm_get_samples(&sc.sound_data[chunk], &mut scratch.buffer);
        scratch.index = i;
        scratch.pointer = Some(sfx_index);
    }

    let mut sample_offset = sample_offset.max(0) as usize;
    for s in samp.iter_mut().take(count as usize) {
        let data = i32::from(scratch.buffer[sample_offset]);
        sample_offset += 1;
        s.left += (data * leftvol) >> 8;
        s.right += (data * rightvol) >> 8;
        if sample_offset == ADPCM_CHUNK_SAMPLES {
            chunk = next_chunk(sc, chunk);
            adpcm_get_samples(&sc.sound_data[chunk], &mut scratch.buffer);
            sample_offset = 0;
            scratch.index += 1;
        }
    }
}

/// `S_PaintChannelFromMuLaw`.
fn paint_channel_from_mulaw(ch: &Channel, sc: &Sfx, count: i32, mut sample_offset: i32, samp: &mut [SamplePair], snd_vol: i32) {
    if sc.sound_data.is_empty() {
        return;
    }
    let table = mulaw_to_short();
    let leftvol = ch.leftvol * snd_vol;
    let rightvol = ch.rightvol * snd_vol;

    let mut chunk = 0usize;
    while sample_offset >= MULAW_CHUNK_SAMPLES as i32 {
        chunk = next_chunk(sc, chunk);
        sample_offset -= MULAW_CHUNK_SAMPLES as i32;
    }

    if !ch.doppler {
        let mut pos = sample_offset.max(0) as usize;
        for s in samp.iter_mut().take(count as usize) {
            let data = i32::from(table[sc.sound_data[chunk].byte(pos) as usize]);
            s.left += (data * leftvol) >> 8;
            s.right += (data * rightvol) >> 8;
            pos += 1;
            if pos == MULAW_CHUNK_SAMPLES {
                chunk = next_chunk(sc, chunk);
                pos = 0;
            }
        }
    } else {
        let mut ooff = sample_offset as f32;
        for s in samp.iter_mut().take(count as usize) {
            let pos = (ooff as usize).min(MULAW_CHUNK_SAMPLES - 1);
            let data = i32::from(table[sc.sound_data[chunk].byte(pos) as usize]);
            ooff += ch.doppler_scale;
            s.left += (data * leftvol) >> 8;
            s.right += (data * rightvol) >> 8;
            if ooff >= MULAW_CHUNK_SAMPLES as f32 {
                chunk = next_chunk(sc, chunk);
                ooff = 0.0;
            }
        }
    }
}

/// Dispatches on `soundCompressionMethod`.
#[allow(clippy::too_many_arguments)]
fn paint_channel(
    ch: &Channel,
    sc: &Sfx,
    sfx_index: usize,
    count: i32,
    sample_offset: i32,
    samp: &mut [SamplePair],
    snd_vol: i32,
    scratch: &mut Scratch,
) {
    match sc.sound_compression_method {
        1 => paint_channel_from_adpcm(ch, sc, sfx_index, count, sample_offset, samp, snd_vol, scratch),
        2 => paint_channel_from_wavelet(ch, sc, sfx_index, count, sample_offset, samp, snd_vol, scratch),
        3 => paint_channel_from_mulaw(ch, sc, count, sample_offset, samp, snd_vol),
        _ => paint_channel_from16(ch, sc, count, sample_offset, samp, snd_vol),
    }
}

#[inline]
fn clamp16(val: i32) -> i32 {
    val.clamp(-32768, 0x7fff)
}

#[inline]
fn put16(buf: &mut [u8], idx: usize, val: i32) {
    if let Some(b) = buf.get_mut(idx * 2..idx * 2 + 2) {
        b.copy_from_slice(&(val as i16).to_ne_bytes());
    }
}

/// `S_TransferStereo16` (with `S_WriteLinearBlastStereo16`): writes
/// `paint` from `painted_time` to `endtime` into the 16-bit stereo ring
/// buffer.
///
/// ioq3 fix: the position wraps with `% fullsamples` rather than a mask,
/// so the ring buffer need not be a power of two.
fn transfer_stereo16(paint: &[SamplePair], painted_time: i32, endtime: i32, dma: &DmaInfo, buf: &mut [u8]) {
    let fullsamples = dma.samples / dma.channels;
    if fullsamples <= 0 {
        return;
    }
    let mut p = 0usize;
    let mut ls_paintedtime = painted_time;
    while ls_paintedtime < endtime {
        // handle recirculating buffer issues
        let lpos = ls_paintedtime.rem_euclid(fullsamples);
        let out = (lpos << 1) as usize;
        let mut snd_linear_count = fullsamples - lpos;
        if ls_paintedtime + snd_linear_count > endtime {
            snd_linear_count = endtime - ls_paintedtime;
        }
        // write a linear blast of samples
        let count = snd_linear_count as usize;
        if let Some(dst) = buf.get_mut(out * 2..out * 2 + count * 4) {
            for (dst, sample) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&paint[p..p + count]) {
                let [l0, l1] = (clamp16(sample.left >> 8) as i16).to_ne_bytes();
                let [r0, r1] = (clamp16(sample.right >> 8) as i16).to_ne_bytes();
                *dst = [l0, l1, r0, r1];
            }
        } else {
            for (k, sample) in paint[p..p + count].iter().enumerate() {
                put16(buf, out + 2 * k, clamp16(sample.left >> 8));
                put16(buf, out + 2 * k + 1, clamp16(sample.right >> 8));
            }
        }
        p += snd_linear_count as usize;
        ls_paintedtime += snd_linear_count;
    }
}

/// `S_TransferPaintBuffer`: clamps `paint` (the pairs from `painted_time`
/// to `endtime`) into the device's ring buffer `buf`.
///
/// ioq3 fixes: `%` wrapping instead of masking, and more than two output
/// channels get silence in the extra ones.
pub fn transfer_paint_buffer(paint: &[SamplePair], painted_time: i32, endtime: i32, dma: &DmaInfo, buf: &mut [u8]) {
    if dma.samplebits == 16 && dma.channels == 2 {
        // optimized case
        transfer_stereo16(paint, painted_time, endtime, dma, buf);
        return;
    }
    // general case
    if dma.samples <= 0 || dma.channels <= 0 {
        return;
    }
    let count = (endtime - painted_time) * dma.channels;
    let mut out_idx = ((painted_time as u32).wrapping_mul(dma.channels as u32) % dma.samples as u32) as usize;
    let step = (3 - dma.channels.min(2)) as usize;
    // the paint buffer as ints: left, right, left, right...
    let mut p = 0usize;
    let get = |p: usize| {
        let s = paint[p >> 1];
        if p & 1 == 0 { s.left } else { s.right }
    };
    for i in 0..count.max(0) {
        let val = if i % dma.channels >= 2 {
            0
        } else {
            let v = get(p) >> 8;
            p += step;
            clamp16(v)
        };
        if dma.samplebits == 16 {
            put16(buf, out_idx, val);
        } else if dma.samplebits == 8
            && let Some(b) = buf.get_mut(out_idx)
        {
            *b = ((val >> 8) + 128) as u8;
        }
        out_idx = (out_idx + 1) % dma.samples as usize;
    }
}

impl Sound {
    /// `S_PaintChannels`: mixes the raw samples, the playing channels and
    /// the looping channels from `s_paintedtime` to `endtime` and
    /// transfers them to the device.
    pub(crate) fn paint_channels(&mut self, endtime: i32) {
        let Some(cv) = &self.cvars else { return };
        self.snd_vol = if cv.s_muted.is_set() { 0 } else { (cv.s_volume.value() * 255.0) as i32 };
        let snd_vol = self.snd_vol;

        while self.paintedtime < endtime {
            // if the paint buffer is smaller than the DMA buffer we may
            // need to fill it multiple times
            let mut end = endtime;
            if endtime - self.paintedtime > PAINTBUFFER_SIZE as i32 {
                end = self.paintedtime + PAINTBUFFER_SIZE as i32;
            }
            let n = (end - self.paintedtime) as usize;
            let painted = self.paintedtime;
            let paint = &mut self.paintbuffer[..n];

            // clear the paint buffer to either music or zeros
            if self.rawend < painted {
                paint.fill(SamplePair::default());
            } else {
                // copy from the streaming sound source
                let stop = end.min(self.rawend);
                let len = (stop - painted) as usize;
                let start = painted as usize & (MAX_RAW_SAMPLES - 1);
                let first = len.min(MAX_RAW_SAMPLES - start);
                paint[..first].copy_from_slice(&self.rawsamples[start..start + first]);
                paint[first..len].copy_from_slice(&self.rawsamples[..len - first]);
                paint[len..].fill(SamplePair::default());
            }

            // paint in the channels
            for ch in self.channels.iter() {
                let Some(sfx_index) = ch.thesfx else { continue };
                if ch.leftvol == 0 && ch.rightvol == 0 {
                    // C: leftvol < 0.25 && rightvol < 0.25 on ints
                    continue;
                }
                let sc = &self.known_sfx[sfx_index];
                // ioq3 fix: skip sounds without data (paged out)
                if sc.sound_data.is_empty() || sc.sound_length == 0 {
                    continue;
                }
                let ltime = painted;
                let sample_offset = ltime - ch.start_sample;
                let mut count = end - ltime;
                if sample_offset + count > sc.sound_length {
                    count = sc.sound_length - sample_offset;
                }
                if count > 0 && sample_offset >= 0 {
                    paint_channel(ch, sc, sfx_index, count, sample_offset, paint, snd_vol, &mut self.scratch);
                }
            }

            // paint in the looped channels
            for ch in self.loop_channels[..self.num_loop_channels].iter() {
                let Some(sfx_index) = ch.thesfx else { continue };
                if ch.leftvol == 0 && ch.rightvol == 0 {
                    continue;
                }
                let sc = &self.known_sfx[sfx_index];
                if sc.sound_data.is_empty() || sc.sound_length == 0 {
                    continue;
                }
                // we might have to make two passes if it is a looping
                // sound effect and the end of the sample is hit
                let mut ltime = painted;
                loop {
                    let sample_offset = ltime % sc.sound_length;
                    let mut count = end - ltime;
                    if sample_offset + count > sc.sound_length {
                        count = sc.sound_length - sample_offset;
                    }
                    if count > 0 {
                        let off = (ltime - painted) as usize;
                        paint_channel(ch, sc, sfx_index, count, sample_offset, &mut paint[off..], snd_vol, &mut self.scratch);
                        ltime += count;
                    }
                    if ltime >= end {
                        break;
                    }
                }
            }

            // transfer out according to DMA format
            if cv.s_testsound.integer() != 0 {
                // write a fixed sine wave
                for (i, s) in paint.iter_mut().enumerate() {
                    let v = (((painted + i as i32) as f64 * 0.1).sin() * 20000.0 * 256.0) as i32;
                    s.left = v;
                    s.right = v;
                }
            }
            let dma = self.dma;
            let paint = &self.paintbuffer[..n];
            self.device.paint(&mut |buf| transfer_paint_buffer(paint, painted, end, &dma, buf));
            self.paintedtime = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_clamps_and_wraps() {
        let dma = DmaInfo { channels: 2, samples: 16, submission_chunk: 1, samplebits: 16, speed: 22050 };
        let mut buf = vec![0u8; 32];
        let paint: Vec<SamplePair> = (0..4)
            .map(|i| SamplePair { left: (i * 1000) << 8, right: if i == 3 { 0x7fffffff } else { -(i << 8) } })
            .collect();
        // painted time 6: pairs 6, 7, then wraps to 0, 1
        transfer_paint_buffer(&paint, 6, 10, &dma, &mut buf);
        let s: Vec<i16> = buf.as_chunks::<2>().0.iter().map(|b| i16::from_ne_bytes(*b)).collect();
        assert_eq!(&s[12..16], &[0, 0, 1000, -1]);
        assert_eq!(&s[0..4], &[2000, -2, 3000, 0x7fff]);
        assert_eq!(&s[4..12], &[0; 8]);
    }

    #[test]
    fn transfer_mono8() {
        let dma = DmaInfo { channels: 1, samples: 8, submission_chunk: 1, samplebits: 8, speed: 22050 };
        let mut buf = vec![0u8; 8];
        let paint = [SamplePair { left: 0x4000 << 8, right: 0 }, SamplePair { left: -0x8000 << 8, right: 0 }];
        transfer_paint_buffer(&paint, 7, 9, &dma, &mut buf);
        assert_eq!(buf[7], 0x40 + 128);
        assert_eq!(buf[0], 0);
    }
}
