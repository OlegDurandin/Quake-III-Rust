//! The sound output device (`SNDDMA_*`, `snd_local.h`).
//!
//! The device owns a ring buffer of `samples` mono samples (interleaved
//! when stereo) that the hardware (or the audio callback) plays from in a
//! loop; the mixer writes ahead of the play position. This is the
//! `dma_t` model of the original, kept so the mixer is a direct port.

/// `dma_t` without the buffer pointer: the format of the ring buffer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DmaInfo {
    pub channels: i32,
    /// Mono samples in the buffer (frames * channels); a power of two.
    pub samples: i32,
    /// Don't mix less than this many samples.
    pub submission_chunk: i32,
    /// 8 or 16.
    pub samplebits: i32,
    /// Sample rate in Hz.
    pub speed: i32,
}

/// `SNDDMA_*`: a sound output device.
pub trait SoundDevice {
    /// `SNDDMA_Init`: opens the device; `khz` is `s_khz` (11, 22 or 44).
    /// `None` if there is no sound.
    fn init(&mut self, khz: i32) -> Option<DmaInfo>;
    /// An offline device may drive mixer timing from the same clock as its sample cursor.
    fn mixer_milliseconds(&self) -> Option<i32> { None }
    /// `SNDDMA_GetDMAPos`: the play position in the ring buffer, in mono
    /// samples (0..samples).
    fn get_dma_pos(&mut self) -> i32;
    /// `SNDDMA_BeginPainting` .. `SNDDMA_Submit`: runs `paint` with the
    /// whole ring buffer (locked against the audio thread meanwhile).
    fn paint(&mut self, paint: &mut dyn FnMut(&mut [u8]));
    /// `SNDDMA_Shutdown`.
    fn shutdown(&mut self);
}

/// A device that plays nothing but keeps time, for `s_nosound`, tests
/// and machines without audio output.
#[derive(Debug, Default)]
pub struct NullDevice {
    info: DmaInfo,
    buffer: Vec<u8>,
    start: Option<std::time::Instant>,
}

impl SoundDevice for NullDevice {
    fn init(&mut self, khz: i32) -> Option<DmaInfo> {
        let speed = match khz {
            44 => 44100,
            11 => 11025,
            _ => 22050,
        };
        self.info = DmaInfo { channels: 2, samples: 32768, submission_chunk: 1, samplebits: 16, speed };
        self.buffer = vec![0; self.info.samples as usize * 2];
        self.start = Some(std::time::Instant::now());
        Some(self.info)
    }

    fn get_dma_pos(&mut self) -> i32 {
        let Some(start) = self.start else { return 0 };
        let frames = (start.elapsed().as_secs_f64() * self.info.speed as f64) as i64;
        ((frames * self.info.channels as i64) % self.info.samples.max(1) as i64) as i32
    }

    fn paint(&mut self, paint: &mut dyn FnMut(&mut [u8])) {
        paint(&mut self.buffer);
    }

    fn shutdown(&mut self) {
        self.start = None;
    }
}
