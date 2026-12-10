//! The sound system.
//!
//! Port of `code/client/snd_dma.c` ([`dma`]), `snd_mix.c` ([`mix`]),
//! `snd_mem.c` ([`mem`]), `snd_adpcm.c` ([`adpcm`]) and `snd_wavelet.c`
//! ([`wavelet`]), with ioquake3's fixes. [`Sound`] implements the client's
//! [`q3_client::sound::SoundSystem`]; output goes to a [`SoundDevice`]
//! (`SNDDMA_*`).

pub mod adpcm;
pub mod device;
pub mod dma;
pub mod mem;
pub mod mix;
pub mod ogg;
pub mod wavelet;

pub use device::{DmaInfo, NullDevice, SoundDevice};
pub use dma::Sound;

use q3_client::sound::SoundSystem;
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

impl SoundSystem for Sound {
    fn init(&mut self, com: &mut Common) {
        self.s_init(com);
    }
    fn start_sound(&mut self, com: &mut Common, origin: Option<Vec3>, entnum: i32, entchannel: i32, sfx: i32) -> Q3Result<()> {
        Sound::start_sound(self, com, origin, entnum, entchannel, sfx)
    }
    fn start_local_sound(&mut self, com: &mut Common, sfx: i32, channel_num: i32) -> Q3Result<()> {
        Sound::start_local_sound(self, com, sfx, channel_num)
    }
    fn start_background_track(&mut self, com: &mut Common, intro: &str, looped: &str) {
        Sound::start_background_track(self, com, intro, looped);
    }
    fn stop_background_track(&mut self) {
        Sound::stop_background_track(self);
    }
    fn raw_samples(&mut self, samples: i32, rate: i32, width: i32, channels: i32, data: &[u8], volume: f32) {
        Sound::raw_samples(self, samples, rate, width, channels, data, volume);
    }
    fn reset_raw_end(&mut self) {
        Sound::reset_raw_end(self);
    }
    fn stop_all_sounds(&mut self) {
        Sound::stop_all_sounds(self);
    }
    fn clear_looping_sounds(&mut self, killall: bool) {
        Sound::clear_looping_sounds(self, killall);
    }
    fn add_looping_sound(
        &mut self,
        com: &mut Common,
        entity_num: i32,
        origin: Vec3,
        velocity: Vec3,
        sfx: i32,
        framecount: i32,
    ) -> Q3Result<()> {
        Sound::add_looping_sound(self, com, entity_num, origin, velocity, sfx, framecount)
    }
    fn add_real_looping_sound(&mut self, com: &mut Common, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32) -> Q3Result<()> {
        Sound::add_real_looping_sound(self, com, entity_num, origin, velocity, sfx)
    }
    fn stop_looping_sound(&mut self, entity_num: i32) {
        Sound::stop_looping_sound(self, entity_num);
    }
    fn respatialize(&mut self, entity_num: i32, origin: Vec3, axis: [Vec3; 3], inwater: i32) {
        Sound::respatialize(self, entity_num, origin, axis, inwater);
    }
    fn update_entity_position(&mut self, entity_num: i32, origin: Vec3) -> Q3Result<()> {
        Sound::update_entity_position(self, entity_num, origin)
    }
    fn update(&mut self) {
        Sound::update(self);
    }
    /// `S_Update`. ioq3 fix: mute the mix on focus/minimize according to
    /// the archived switches while keeping music and channel time running.
    fn update_frame(&mut self, com: &mut Common) {
        if let Some(cv) = &self.cvars {
            let mute = (cv.s_mute_when_unfocused.is_set() && cv.com_unfocused.is_set())
                || (cv.s_mute_when_minimized.is_set() && cv.com_minimized.is_set());
            if mute != cv.s_muted.is_set() {
                com.cvars.set("s_muted", if mute { "1" } else { "0" });
            }
        }
        Sound::update(self);
    }
    fn disable_sounds(&mut self) {
        Sound::disable_sounds(self);
    }
    fn begin_registration(&mut self, com: &mut Common) -> Q3Result<()> {
        Sound::begin_registration(self, com)
    }
    fn register_sound(&mut self, com: &mut Common, sample: &str, compressed: bool) -> Q3Result<i32> {
        Sound::register_sound(self, com, sample, compressed)
    }
    fn clear_sound_buffer(&mut self) {
        Sound::clear_sound_buffer(self);
    }
    fn shutdown(&mut self, com: &mut Common) {
        self.s_shutdown(com);
    }
    fn execute_command(&mut self, com: &mut Common, name: &str) -> Q3Result<bool> {
        Sound::execute_command(self, com, name)
    }
}

#[cfg(test)]
mod tests;
