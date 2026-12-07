//! Sound output: the `SNDDMA_*` device on top of cpal.
//!
//! Port of ioquake3's `code/sdl/sdl_snd.c` (the original `code/unix`
//! OSS/ALSA and `code/macosx` CoreAudio backends are replaced by cpal, as
//! ioq3 replaced them by SDL). The model is the same: a ring buffer of
//! 16-bit samples that the audio callback plays from in a loop, copying
//! a little each time and advancing the play position (`dmapos`), while
//! the mixer on the main thread writes ahead of that position.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, SampleRate, SizedSample, StreamConfig};
use q3_shared::com_printf;
use q3_sound::{DmaInfo, SoundDevice};

/// Bytes per sample in the ring buffer: it always holds signed 16-bit
/// native-endian samples (`dma.samplebits == 16`).
const RING_SAMPLE_BYTES: usize = 2;

/// What the main thread and the audio callback share: `dma.buffer` and
/// `dmapos`.
#[derive(Default)]
struct Shared {
    /// The ring buffer, `samples * 2` bytes. Locked by the callback while
    /// it copies and by [`SoundDevice::paint`] while the mixer writes
    /// (`SDL_LockAudio` in `SNDDMA_BeginPainting`).
    ring: Mutex<Vec<u8>>,
    /// The play position in mono samples, advanced by the callback.
    pos: AtomicUsize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Vec<u8>> {
        // a panic while painting leaves the buffer usable
        self.ring.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A sample type the device may want, converted from the ring's `i16`.
pub trait FromI16: Copy {
    fn from_i16(s: i16) -> Self;
}

impl FromI16 for i16 {
    fn from_i16(s: i16) -> i16 {
        s
    }
}

impl FromI16 for f32 {
    fn from_i16(s: i16) -> f32 {
        s as f32 / 32768.0
    }
}

impl FromI16 for i32 {
    fn from_i16(s: i16) -> i32 {
        (s as i32) << 16
    }
}

impl FromI16 for u16 {
    fn from_i16(s: i16) -> u16 {
        (s as u16) ^ 0x8000
    }
}

/// `SNDDMA_AudioCallback`: copies `out.len()` samples from the ring
/// buffer (`i16` native-endian bytes) starting at mono sample `pos`,
/// wrapping at the end, converting each to the device's format. Returns
/// the new play position. An empty ring gives silence.
pub fn fill_from_ring<T: FromI16>(ring: &[u8], pos: usize, out: &mut [T]) -> usize {
    let samples = ring.len() / RING_SAMPLE_BYTES;
    if samples == 0 {
        out.fill(T::from_i16(0));
        return 0;
    }
    let mut pos = if pos >= samples { 0 } else { pos };
    for o in out.iter_mut() {
        let b = pos * RING_SAMPLE_BYTES;
        *o = T::from_i16(i16::from_ne_bytes([ring[b], ring[b + 1]]));
        pos += 1;
        if pos == samples {
            pos = 0;
        }
    }
    pos
}

/// The device buffer in frames, as `SNDDMA_Init` picks `desired.samples`
/// when `s_sdlDevSamps` is 0.
pub fn device_frames(speed: u32) -> u32 {
    match speed {
        0..=11025 => 256,
        11026..=22050 => 512,
        22051..=44100 => 1024,
        _ => 2048,
    }
}

/// `dma.samples` as `SNDDMA_Init` picks it when `s_sdlMixSamps` is 0:
/// ten device buffers, rounded up to a power of two because the mixer
/// masks positions with `samples - 1` (`S_TransferStereo16`).
pub fn ring_samples(device_frames: u32, channels: u16) -> usize {
    (device_frames as usize * channels as usize * 10).next_power_of_two()
}

/// `s_khz` to a sample rate.
fn khz_to_speed(khz: i32) -> u32 {
    match khz {
        44 => 44100,
        11 => 11025,
        _ => 22050,
    }
}

/// The cpal output device (`sdl_snd.c`). The stream lives here, on the
/// thread that opened it: it isn't `Send` on every host.
#[derive(Default)]
pub struct CpalDevice {
    shared: Arc<Shared>,
    stream: Option<cpal::Stream>,
    info: DmaInfo,
}

impl CpalDevice {
    pub fn new() -> CpalDevice {
        CpalDevice::default()
    }

    /// Builds and starts a stream for one candidate configuration.
    fn open(&self, device: &cpal::Device, format: SampleFormat, config: &StreamConfig) -> Option<cpal::Stream> {
        let stream = match format {
            SampleFormat::I16 => self.build::<i16>(device, config),
            SampleFormat::F32 => self.build::<f32>(device, config),
            SampleFormat::I32 => self.build::<i32>(device, config),
            SampleFormat::U16 => self.build::<u16>(device, config),
            _ => return None,
        }
        .ok()?;
        stream.play().ok()?;
        Some(stream)
    }

    fn build<T: SizedSample + FromI16>(
        &self,
        device: &cpal::Device,
        config: &StreamConfig,
    ) -> Result<cpal::Stream, cpal::BuildStreamError> {
        let shared = self.shared.clone();
        device.build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                let ring = shared.lock();
                let pos = fill_from_ring(&ring, shared.pos.load(Ordering::Relaxed), out);
                shared.pos.store(pos, Ordering::Release);
            },
            |e| com_printf!("sound stream error: {}\n", e),
            None,
        )
    }
}

impl SoundDevice for CpalDevice {
    /// `SNDDMA_Init`: 16-bit stereo at the `s_khz` rate if the device
    /// takes it, else the device's own rate and format (the callback
    /// converts from the ring's 16-bit samples; the mixer resamples to
    /// `dma.speed`).
    fn init(&mut self, khz: i32) -> Option<DmaInfo> {
        if self.stream.is_some() {
            return Some(self.info);
        }
        let host = cpal::default_host();
        com_printf!("Initializing audio ({:?})... ", host.id());
        let Some(device) = host.default_output_device() else {
            com_printf!("no output device\n");
            return None;
        };
        let speed = khz_to_speed(khz);
        let mut candidates = vec![(SampleFormat::I16, speed, 2), (SampleFormat::F32, speed, 2)];
        if let Ok(def) = device.default_output_config() {
            let (fmt, rate, ch) = (def.sample_format(), def.sample_rate().0, def.channels());
            candidates.push((fmt, rate, 2));
            if ch == 1 {
                candidates.push((fmt, rate, 1));
            }
        }

        for (format, rate, channels) in candidates {
            let frames = device_frames(rate);
            for buffer_size in [BufferSize::Fixed(frames), BufferSize::Default] {
                let config = StreamConfig { channels, sample_rate: SampleRate(rate), buffer_size };
                // the callback may run as soon as the stream plays
                let samples = ring_samples(frames, channels);
                *self.shared.lock() = vec![0; samples * RING_SAMPLE_BYTES];
                self.shared.pos.store(0, Ordering::Release);
                if let Some(stream) = self.open(&device, format, &config) {
                    // SNDDMA_Init reports the driver. On macOS, CPAL 0.15's
                    // name() also allocates a Core Audio CFString it never releases.
                    #[cfg(target_os = "macos")]
                    let name = "system default (CoreAudio)";
                    #[cfg(not(target_os = "macos"))]
                    let name = device.name().unwrap_or_default();
                    com_printf!("OK\n");
                    com_printf!(
                        "  Device:   {}\n  Format:   {:?}\n  Freq:     {}\n  Samples:  {:?}\n  Channels: {}\n",
                        name, format, rate, buffer_size, channels
                    );
                    self.info = DmaInfo {
                        channels: channels as i32,
                        samples: samples as i32,
                        submission_chunk: 1,
                        samplebits: 16,
                        speed: rate as i32,
                    };
                    self.stream = Some(stream);
                    return Some(self.info);
                }
            }
        }
        self.shared.lock().clear();
        com_printf!("FAILED (no usable output stream)\n");
        None
    }

    /// `SNDDMA_GetDMAPos`.
    fn get_dma_pos(&mut self) -> i32 {
        self.shared.pos.load(Ordering::Acquire) as i32
    }

    /// `SNDDMA_BeginPainting` .. `SNDDMA_Submit` (`SDL_LockAudio` ..
    /// `SDL_UnlockAudio`).
    fn paint(&mut self, paint: &mut dyn FnMut(&mut [u8])) {
        if self.stream.is_none() {
            return;
        }
        paint(&mut self.shared.lock());
    }

    /// `SNDDMA_Shutdown`: stops and closes the stream.
    fn shutdown(&mut self) {
        if self.stream.take().is_some() {
            com_printf!("Closing audio playback device...\n");
        }
        self.shared.lock().clear();
        self.shared.pos.store(0, Ordering::Release);
        self.info = DmaInfo::default();
    }
}

impl Drop for CpalDevice {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_ne_bytes()).collect()
    }

    #[test]
    fn copies_without_wrap() {
        let r = ring(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut out = [0i16; 4];
        assert_eq!(fill_from_ring(&r, 2, &mut out), 6);
        assert_eq!(out, [3, 4, 5, 6]);
    }

    #[test]
    fn wraps_at_the_end() {
        let r = ring(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut out = [0i16; 6];
        assert_eq!(fill_from_ring(&r, 6, &mut out), 4);
        assert_eq!(out, [7, 8, 1, 2, 3, 4]);
        // ending exactly on the end gives position 0
        let mut out = [0i16; 2];
        assert_eq!(fill_from_ring(&r, 6, &mut out), 0);
        // longer than the ring: loops around more than once
        let mut out = [0i16; 19];
        assert_eq!(fill_from_ring(&r, 0, &mut out), 3);
        assert_eq!(out[16..], [1, 2, 3]);
    }

    #[test]
    fn out_of_range_position_restarts() {
        let r = ring(&[1, 2, 3, 4]);
        let mut out = [0i16; 2];
        assert_eq!(fill_from_ring(&r, 9, &mut out), 2);
        assert_eq!(out, [1, 2]);
    }

    #[test]
    fn empty_ring_is_silent() {
        let mut out = [1.0f32; 4];
        assert_eq!(fill_from_ring(&[], 3, &mut out), 0);
        assert_eq!(out, [0.0; 4]);
    }

    #[test]
    fn converts_formats() {
        assert_eq!(f32::from_i16(0), 0.0);
        assert_eq!(f32::from_i16(i16::MIN), -1.0);
        assert_eq!(f32::from_i16(16384), 0.5);
        assert!(f32::from_i16(i16::MAX) < 1.0);
        assert_eq!(i32::from_i16(-1), -65536);
        assert_eq!(u16::from_i16(0), 0x8000);
        assert_eq!(u16::from_i16(i16::MIN), 0);
        assert_eq!(u16::from_i16(i16::MAX), 0xffff);
        let r = ring(&[i16::MIN, 0]);
        let mut out = [9.0f32; 3];
        fill_from_ring(&r, 0, &mut out);
        assert_eq!(out, [-1.0, 0.0, -1.0]);
    }

    #[test]
    fn buffer_sizes_follow_sdl_snd() {
        assert_eq!(device_frames(11025), 256);
        assert_eq!(device_frames(22050), 512);
        assert_eq!(device_frames(44100), 1024);
        assert_eq!(device_frames(48000), 2048);
        // 512 * 2 * 10 = 10240 -> 16384
        assert_eq!(ring_samples(512, 2), 16384);
        assert_eq!(ring_samples(1024, 2), 32768);
        assert!(ring_samples(2048, 1).is_power_of_two());
    }

    #[test]
    fn null_until_init() {
        let mut d = CpalDevice::new();
        assert_eq!(d.get_dma_pos(), 0);
        let mut called = false;
        d.paint(&mut |_| called = true);
        assert!(!called);
        d.shutdown();
    }
}
