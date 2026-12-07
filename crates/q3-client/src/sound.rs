//! The sound system interface.
//!
//! The `S_*` functions of `snd_public.h` the client calls; the mixer is
//! `q3-sound`. [`NullSound`] plays nothing. Methods that need the engine
//! (file system, cvars, commands) get `com`, as the renderer's do.

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

/// `snd_public.h`: what the client needs from the sound system. Sound
/// handles are `sfxHandle_t` (0 = the default sound).
pub trait SoundSystem {
    /// `S_Init`: registers the cvars and commands and opens the device.
    fn init(&mut self, _com: &mut Common) {}
    /// `S_StartSound`; `origin == None` uses the entity's position.
    fn start_sound(&mut self, com: &mut Common, origin: Option<Vec3>, entnum: i32, entchannel: i32, sfx: i32) -> Q3Result<()>;
    fn start_local_sound(&mut self, com: &mut Common, sfx: i32, channel_num: i32) -> Q3Result<()>;
    fn start_background_track(&mut self, com: &mut Common, intro: &str, looped: &str);
    fn stop_background_track(&mut self);
    /// `S_RawSamples`: cinematic audio (native-endian samples).
    fn raw_samples(&mut self, samples: i32, rate: i32, width: i32, channels: i32, data: &[u8], volume: f32);
    /// `s_rawend = s_soundtime`: restarts the raw stream at the play
    /// position (what `cl_cin.c` does when a video starts).
    fn reset_raw_end(&mut self) {}
    fn stop_all_sounds(&mut self);
    fn clear_looping_sounds(&mut self, killall: bool);
    /// `S_AddLoopingSound`; `framecount` is `cls.framecount`.
    fn add_looping_sound(
        &mut self,
        com: &mut Common,
        entity_num: i32,
        origin: Vec3,
        velocity: Vec3,
        sfx: i32,
        framecount: i32,
    ) -> Q3Result<()>;
    fn add_real_looping_sound(&mut self, com: &mut Common, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32) -> Q3Result<()>;
    fn stop_looping_sound(&mut self, entity_num: i32);
    fn respatialize(&mut self, entity_num: i32, origin: Vec3, axis: [Vec3; 3], inwater: i32);
    fn update_entity_position(&mut self, entity_num: i32, origin: Vec3) -> Q3Result<()>;
    /// `S_Update`: mixes the next chunk.
    fn update(&mut self);
    /// `S_Update` from CL_Frame, including ioquake3's window mute policy.
    fn update_frame(&mut self, _com: &mut Common) {
        self.update();
    }
    fn disable_sounds(&mut self);
    fn begin_registration(&mut self, com: &mut Common) -> Q3Result<()>;
    fn register_sound(&mut self, com: &mut Common, sample: &str, compressed: bool) -> Q3Result<i32>;
    fn clear_sound_buffer(&mut self);
    /// `S_Shutdown`.
    fn shutdown(&mut self, com: &mut Common);
    /// Runs the sound system's console command `name` (`play`, `music`,
    /// `s_list`, ...); `false` if it isn't one.
    fn execute_command(&mut self, _com: &mut Common, _name: &str) -> Q3Result<bool> {
        Ok(false)
    }
}

/// A sound system that plays nothing.
#[derive(Debug, Default)]
pub struct NullSound {
    next_handle: i32,
}

impl SoundSystem for NullSound {
    fn start_sound(&mut self, _: &mut Common, _: Option<Vec3>, _: i32, _: i32, _: i32) -> Q3Result<()> {
        Ok(())
    }
    fn start_local_sound(&mut self, _: &mut Common, _: i32, _: i32) -> Q3Result<()> {
        Ok(())
    }
    fn start_background_track(&mut self, _: &mut Common, _: &str, _: &str) {}
    fn stop_background_track(&mut self) {}
    fn raw_samples(&mut self, _: i32, _: i32, _: i32, _: i32, _: &[u8], _: f32) {}
    fn stop_all_sounds(&mut self) {}
    fn clear_looping_sounds(&mut self, _: bool) {}
    fn add_looping_sound(&mut self, _: &mut Common, _: i32, _: Vec3, _: Vec3, _: i32, _: i32) -> Q3Result<()> {
        Ok(())
    }
    fn add_real_looping_sound(&mut self, _: &mut Common, _: i32, _: Vec3, _: Vec3, _: i32) -> Q3Result<()> {
        Ok(())
    }
    fn stop_looping_sound(&mut self, _: i32) {}
    fn respatialize(&mut self, _: i32, _: Vec3, _: [Vec3; 3], _: i32) {}
    fn update_entity_position(&mut self, _: i32, _: Vec3) -> Q3Result<()> {
        Ok(())
    }
    fn update(&mut self) {}
    fn disable_sounds(&mut self) {}
    fn begin_registration(&mut self, _: &mut Common) -> Q3Result<()> {
        Ok(())
    }
    fn register_sound(&mut self, _: &mut Common, _: &str, _: bool) -> Q3Result<i32> {
        self.next_handle += 1;
        Ok(self.next_handle)
    }
    fn clear_sound_buffer(&mut self) {}
    fn shutdown(&mut self, _: &mut Common) {}
}
