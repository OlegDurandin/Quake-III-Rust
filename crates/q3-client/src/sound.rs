//! The sound system interface.
//!
//! The `S_*` functions of `snd_public.h` the client calls. The mixer
//! (`snd_dma.c` and friends) is phase 8; until then [`NullSound`] plays
//! nothing.

use q3_shared::math::Vec3;

/// `snd_public.h`: what the client needs from the sound system. Sound
/// handles are `sfxHandle_t` (0 = the default sound).
pub trait SoundSystem {
    /// `S_StartSound`; `origin == None` uses the entity's position.
    fn start_sound(&mut self, origin: Option<Vec3>, entnum: i32, entchannel: i32, sfx: i32);
    fn start_local_sound(&mut self, sfx: i32, channel_num: i32);
    fn start_background_track(&mut self, intro: &str, looped: &str);
    fn stop_background_track(&mut self);
    /// `S_RawSamples`: cinematic audio.
    fn raw_samples(&mut self, samples: i32, rate: i32, width: i32, channels: i32, data: &[u8], volume: f32);
    fn stop_all_sounds(&mut self);
    fn clear_looping_sounds(&mut self, killall: bool);
    fn add_looping_sound(&mut self, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32);
    fn add_real_looping_sound(&mut self, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32);
    fn stop_looping_sound(&mut self, entity_num: i32);
    fn respatialize(&mut self, entity_num: i32, origin: Vec3, axis: [Vec3; 3], inwater: i32);
    fn update_entity_position(&mut self, entity_num: i32, origin: Vec3);
    /// `S_Update`: mixes the next chunk.
    fn update(&mut self);
    fn disable_sounds(&mut self);
    fn begin_registration(&mut self);
    fn register_sound(&mut self, sample: &str, compressed: bool) -> i32;
    fn clear_sound_buffer(&mut self);
    fn shutdown(&mut self);
}

/// A sound system that plays nothing.
#[derive(Debug, Default)]
pub struct NullSound {
    next_handle: i32,
}

impl SoundSystem for NullSound {
    fn start_sound(&mut self, _: Option<Vec3>, _: i32, _: i32, _: i32) {}
    fn start_local_sound(&mut self, _: i32, _: i32) {}
    fn start_background_track(&mut self, _: &str, _: &str) {}
    fn stop_background_track(&mut self) {}
    fn raw_samples(&mut self, _: i32, _: i32, _: i32, _: i32, _: &[u8], _: f32) {}
    fn stop_all_sounds(&mut self) {}
    fn clear_looping_sounds(&mut self, _: bool) {}
    fn add_looping_sound(&mut self, _: i32, _: Vec3, _: Vec3, _: i32) {}
    fn add_real_looping_sound(&mut self, _: i32, _: Vec3, _: Vec3, _: i32) {}
    fn stop_looping_sound(&mut self, _: i32) {}
    fn respatialize(&mut self, _: i32, _: Vec3, _: [Vec3; 3], _: i32) {}
    fn update_entity_position(&mut self, _: i32, _: Vec3) {}
    fn update(&mut self) {}
    fn disable_sounds(&mut self) {}
    fn begin_registration(&mut self) {}
    fn register_sound(&mut self, _: &str, _: bool) -> i32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn clear_sound_buffer(&mut self) {}
    fn shutdown(&mut self) {}
}
