//! Main control for any streaming sound output device (`snd_dma.c`).
//!
//! Channels, spatialization, looping sounds, raw (cinematic / music)
//! samples, background music, registration and the console commands. The
//! mixer is in [`crate::mix`], loading in [`crate::mem`].

use crate::adpcm::adpcm_encode_sound;
use crate::device::{DmaInfo, SoundDevice};
use crate::mem::{self, SndBuffer, SndMemory, WAV_FORMAT_PCM, WavInfo};
use crate::mix::{PAINTBUFFER_SIZE, SamplePair, Scratch};
use q3_common::common::{CmdOwner, Common};
use q3_common::cvar::{CvarRef, Cvars, flags};
use q3_common::error::{ComError, Q3Result};
use q3_shared::math::Vec3;
use q3_shared::{MAX_GENTITIES, MAX_QPATH, com_dprintf, com_printf};
use std::time::Instant;

/// `MAX_CHANNELS`.
pub const MAX_CHANNELS: usize = 96;
/// `MAX_RAW_SAMPLES`: the raw sample ring buffer, in pairs.
pub const MAX_RAW_SAMPLES: usize = 16384;
/// `MAX_SFX`: may be larger than `MAX_SOUNDS` because of custom player
/// sounds.
pub const MAX_SFX: usize = 4096;
/// `LOOP_HASH`: buckets of the sfx name hash.
const LOOP_HASH: usize = 128;
/// `START_SAMPLE_IMMEDIATE`: set on the next mix.
pub const START_SAMPLE_IMMEDIATE: i32 = 0x7fff_ffff;
/// `SOUND_FULLVOLUME`: only begin attenuating outside this range.
const SOUND_FULLVOLUME: f32 = 80.0;
/// `SOUND_ATTENUATE`.
const SOUND_ATTENUATE: f32 = 0.0008;
/// `DistanceSquared` as evaluated by the macOS arm64 C mixer. A one-ULP
/// change in dopplerScale can select another PCM sample after accumulation.
fn distance_squared(p1: Vec3, p2: Vec3) -> f32 {
    let Vec3([x, y, z]) = p2 - p1;
    z.mul_add(z, x.mul_add(x, y * y))
}

/// ioq3 `MAX_DOPPLER_SCALE`.
const MAX_DOPPLER_SCALE: f32 = 50.0;
/// ioq3 `THIRD_PERSON_THRESHOLD_SQ`.
const THIRD_PERSON_THRESHOLD_SQ: f32 = 48.0 * 48.0;

/// `CHAN_LOCAL_SOUND` (`q_shared.h` `soundChannel_t`).
pub const CHAN_LOCAL_SOUND: i32 = 6;
/// `CHAN_ANNOUNCER`.
pub const CHAN_ANNOUNCER: i32 = 7;

/// The commands `S_Init` adds (owner [`CmdOwner::Client`]).
pub const SOUND_COMMANDS: [&str; 5] = ["play", "music", "s_list", "s_info", "s_stop"];

/// `channel_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Channel {
    pub alloc_time: i32,
    /// [`START_SAMPLE_IMMEDIATE`] = set immediately on next mix.
    pub start_sample: i32,
    /// To allow overriding a specific sound.
    pub entnum: i32,
    pub entchannel: i32,
    /// 0-255 volume after spatialization.
    pub leftvol: i32,
    pub rightvol: i32,
    /// 0-255 volume before spatialization.
    pub master_vol: i32,
    pub doppler_scale: f32,
    pub old_doppler_scale: f32,
    /// Only used if `fixed_origin` is set.
    pub origin: Vec3,
    /// Use `origin` instead of fetching `entnum`'s origin.
    pub fixed_origin: bool,
    /// The sound (index into the known sfx); `None` = free.
    pub thesfx: Option<usize>,
    pub doppler: bool,
    /// ioq3: local and first person sounds are always full volume.
    pub full_volume: bool,
}

/// `loopSound_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoopSound {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub sfx: Option<usize>,
    pub merge_frame: i32,
    pub active: bool,
    pub kill: bool,
    pub doppler: bool,
    pub doppler_scale: f32,
    pub old_doppler_scale: f32,
    pub framenum: i32,
}

/// `sfx_t`. The chunk list is `sound_data` (empty = `soundData == NULL`).
#[derive(Debug, Clone, Default)]
pub struct Sfx {
    pub sound_data: Vec<SndBuffer>,
    /// Couldn't be loaded, so use the default.
    pub default_sound: bool,
    /// Not paged out.
    pub in_memory: bool,
    pub sound_compressed: bool,
    /// 0 = 16 bit, 1 = ADPCM, 2 = wavelet, 3 = mu-law.
    pub sound_compression_method: i32,
    pub sound_length: i32,
    pub sound_name: String,
    pub last_time_used: i32,
    /// The next sound in the hash bucket.
    pub next: Option<usize>,
}

/// The cvars `S_Init` registers.
#[derive(Clone)]
pub struct SoundCvars {
    pub s_volume: CvarRef,
    pub s_muted: CvarRef,
    pub s_mute_when_minimized: CvarRef,
    pub s_mute_when_unfocused: CvarRef,
    pub com_minimized: CvarRef,
    pub com_unfocused: CvarRef,
    pub s_musicvolume: CvarRef,
    pub s_separation: CvarRef,
    pub s_doppler: CvarRef,
    pub s_khz: CvarRef,
    pub s_mixahead: CvarRef,
    pub s_mix_pre_step: CvarRef,
    pub s_show: CvarRef,
    pub s_testsound: CvarRef,
}

impl SoundCvars {
    pub fn register(cvars: &mut Cvars) -> SoundCvars {
        SoundCvars {
            s_muted: cvars.get("s_muted", "0", flags::ROM),
            s_mute_when_minimized: cvars.get("s_muteWhenMinimized", "0", flags::ARCHIVE),
            s_mute_when_unfocused: cvars.get("s_muteWhenUnfocused", "0", flags::ARCHIVE),
            com_minimized: cvars.get("com_minimized", "0", flags::ROM),
            com_unfocused: cvars.get("com_unfocused", "0", flags::ROM),
            s_volume: cvars.get("s_volume", "0.8", flags::ARCHIVE),
            s_musicvolume: cvars.get("s_musicvolume", "0.25", flags::ARCHIVE),
            s_separation: cvars.get("s_separation", "0.5", flags::ARCHIVE),
            s_doppler: cvars.get("s_doppler", "1", flags::ARCHIVE),
            s_khz: cvars.get("s_khz", "22", flags::ARCHIVE),
            s_mixahead: cvars.get("s_mixahead", "0.2", flags::ARCHIVE),
            s_mix_pre_step: cvars.get("s_mixPreStep", "0.05", flags::ARCHIVE),
            s_show: cvars.get("s_show", "0", flags::CHEAT),
            s_testsound: cvars.get("s_testsound", "0", flags::CHEAT),
        }
    }
}

/// A WAV file being streamed by the background music (C streams from the
/// file; here the whole file is read when the track starts).
#[derive(Debug, Clone)]
pub struct BackgroundStream {
    pub name: String,
    pub info: WavInfo,
    pub data: Vec<u8>,
    /// Read position in `data`.
    pub pos: usize,
    /// End of the sample data in `data`.
    pub end: usize,
}

/// The sound system: the C globals of `snd_*.c`.
pub struct Sound {
    pub device: Box<dyn SoundDevice>,
    /// `dma`: the device's format.
    pub dma: DmaInfo,
    pub(crate) cvars: Option<SoundCvars>,
    /// `s_soundStarted`.
    pub started: bool,
    /// `s_soundMuted`.
    pub muted: bool,

    pub channels: [Channel; MAX_CHANNELS],
    /// `freelist`: free channel indices, the next one last.
    pub(crate) free_channels: Vec<usize>,
    pub loop_channels: [Channel; MAX_CHANNELS],
    pub num_loop_channels: usize,
    pub loop_sounds: Vec<LoopSound>,
    /// `loopFrame` of `S_AddLoopSounds`.
    loop_frame: i32,

    pub listener_number: i32,
    pub listener_origin: Vec3,
    pub listener_axis: [Vec3; 3],

    /// `s_soundtime`: sample pairs.
    pub soundtime: i32,
    /// `s_paintedtime`: sample pairs.
    pub paintedtime: i32,
    /// `buffers` / `oldsamplepos` of `S_GetSoundtime`.
    buffers: i32,
    oldsamplepos: i32,
    /// `lastTime` / `ot` of `S_Update_`.
    last_time: f32,
    ot: i32,

    /// `s_knownSfx` (`s_numSfx` is its length).
    pub known_sfx: Vec<Sfx>,
    sfx_hash: [Option<usize>; LOOP_HASH],
    pub(crate) mem: SndMemory,
    pub(crate) scratch: Scratch,

    /// `s_rawend`.
    pub rawend: i32,
    pub rawsamples: Vec<SamplePair>,
    pub(crate) paintbuffer: Vec<SamplePair>,
    pub(crate) snd_vol: i32,

    pub background: Option<BackgroundStream>,
    /// `s_backgroundLoop`.
    pub background_loop: String,
    /// The loop track, read when the track starts so the loop can restart
    /// from `S_Update` without the file system.
    background_loop_stream: Option<BackgroundStream>,

    clock: Instant,
    /// Test override of `Com_Milliseconds`.
    pub(crate) fake_time: Option<i32>,
}

/// `S_HashSFXName`: a hash of the name without its extension.
fn hash_sfx_name(name: &str) -> usize {
    let mut hash: i64 = 0;
    for (i, c) in name.chars().enumerate() {
        let mut letter = (c as u32 as u8).to_ascii_lowercase() as i8;
        if letter == b'.' as i8 {
            break; // don't include extension
        }
        if letter == b'\\' as i8 {
            letter = b'/' as i8; // damn path names
        }
        hash = hash.wrapping_add(i64::from(letter) * (i as i64 + 119));
    }
    (hash & (LOOP_HASH as i64 - 1)) as usize
}

/// `COM_DefaultExtension`.
fn default_extension(name: &str, ext: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    if base.contains('.') { name.to_owned() } else { format!("{name}{ext}") }
}

impl Sound {
    /// The sound system on `device`; nothing happens until
    /// [`Sound::s_init`] (the client's `SoundSystem::init`).
    pub fn new(device: Box<dyn SoundDevice>) -> Sound {
        Sound {
            device,
            dma: DmaInfo::default(),
            cvars: None,
            started: false,
            muted: false,
            channels: [Channel::default(); MAX_CHANNELS],
            free_channels: Vec::new(),
            loop_channels: [Channel::default(); MAX_CHANNELS],
            num_loop_channels: 0,
            loop_sounds: vec![LoopSound::default(); MAX_GENTITIES],
            loop_frame: 0,
            listener_number: 0,
            listener_origin: Vec3::ZERO,
            listener_axis: [Vec3::ZERO; 3],
            soundtime: 0,
            paintedtime: 0,
            buffers: 0,
            oldsamplepos: 0,
            last_time: 0.0,
            ot: -1,
            known_sfx: Vec::new(),
            sfx_hash: [None; LOOP_HASH],
            mem: SndMemory::default(),
            scratch: Scratch::default(),
            rawend: 0,
            rawsamples: vec![SamplePair::default(); MAX_RAW_SAMPLES],
            paintbuffer: vec![SamplePair::default(); PAINTBUFFER_SIZE],
            snd_vol: 0,
            background: None,
            background_loop: String::new(),
            background_loop_stream: None,
            clock: Instant::now(),
            fake_time: None,
        }
    }

    /// `Com_Milliseconds` (the sound system only compares its own times).
    pub(crate) fn milliseconds(&self) -> i32 {
        self.fake_time.or_else(|| self.device.mixer_milliseconds()).unwrap_or_else(|| self.clock.elapsed().as_millis() as i32)
    }

    fn cv(&self) -> &SoundCvars {
        self.cvars.as_ref().expect("sound cvars registered in S_Init")
    }

    /// `S_SoundInfo_f`.
    pub fn sound_info(&self) {
        com_printf!("----- Sound Info -----\n");
        if !self.started {
            com_printf!("sound system not started\n");
        } else {
            if self.muted {
                com_printf!("sound system is muted\n");
            }
            com_printf!("{:5} stereo\n", self.dma.channels - 1);
            com_printf!("{:5} samples\n", self.dma.samples);
            com_printf!("{:5} samplebits\n", self.dma.samplebits);
            com_printf!("{:5} submission_chunk\n", self.dma.submission_chunk);
            com_printf!("{:5} speed\n", self.dma.speed);
            if self.background.is_some() {
                com_printf!("Background file: {}\n", self.background_loop);
            } else {
                com_printf!("No background file.\n");
            }
        }
        com_printf!("----------------------\n");
    }

    /// `S_Init`: registers the cvars and commands and opens the device.
    pub fn s_init(&mut self, com: &mut Common) {
        com_printf!("\n------- sound initialization -------\n");
        self.cvars = Some(SoundCvars::register(&mut com.cvars));

        let cv = com.cvars.get("s_initsound", "1", 0);
        if cv.integer() == 0 {
            com_printf!("not initializing.\n");
            com_printf!("------------------------------------\n");
            return;
        }

        for name in SOUND_COMMANDS {
            com.cmds.add(name, Some(CmdOwner::Client));
        }

        let info = self.device.init(self.cv().s_khz.integer());
        com_printf!("------------------------------------\n");

        if let Some(info) = info {
            self.dma = info;
            self.started = true;
            self.muted = true;
            self.sfx_hash = [None; LOOP_HASH];
            self.soundtime = 0;
            self.paintedtime = 0;
            self.stop_all_sounds();
            self.sound_info();
        }
    }

    /// `S_ChannelFree`.
    fn channel_free(&mut self, i: usize) {
        self.channels[i].thesfx = None;
        self.free_channels.push(i);
    }

    /// `S_ChannelMalloc`.
    fn channel_malloc(&mut self) -> Option<usize> {
        let i = self.free_channels.pop()?;
        self.channels[i].alloc_time = self.milliseconds();
        Some(i)
    }

    /// `S_ChannelSetup`: clears all the channels and frees them.
    fn channel_setup(&mut self) {
        self.channels = [Channel::default(); MAX_CHANNELS];
        // the first one handed out is the last channel, as C
        self.free_channels = (0..MAX_CHANNELS).collect();
        com_dprintf!("Channel memory manager started\n");
    }

    /// `S_Shutdown`.
    ///
    /// Fix: removes the commands `S_Init` added (C removes "stopsound",
    /// "soundlist" and "soundinfo", which don't exist). ioq3 fix: the
    /// known sounds and their memory are freed, so a restart registers
    /// them again.
    pub fn s_shutdown(&mut self, com: &mut Common) {
        if !self.started {
            return;
        }
        self.device.shutdown();
        self.started = false;
        self.known_sfx.clear();
        self.sfx_hash = [None; LOOP_HASH];
        self.mem = SndMemory::default();
        self.scratch = Scratch::default();
        self.background = None;
        self.background_loop_stream = None;
        for name in SOUND_COMMANDS {
            com.cmds.remove(name);
        }
    }

    // ==================================================================
    // load a sound

    /// `S_FindName`: finds or allocates the sfx for `name`.
    fn find_name(&mut self, name: &str) -> Q3Result<usize> {
        if name.is_empty() {
            return Err(ComError::fatal("S_FindName: empty name\n"));
        }
        if name.len() >= MAX_QPATH {
            return Err(ComError::fatal(format!("Sound name too long: {name}")));
        }
        let hash = hash_sfx_name(name);

        // see if already loaded
        let mut sfx = self.sfx_hash[hash];
        while let Some(i) = sfx {
            if self.known_sfx[i].sound_name.eq_ignore_ascii_case(name) {
                return Ok(i);
            }
            sfx = self.known_sfx[i].next;
        }

        // find a free sfx
        let i = match self.known_sfx.iter().position(|s| s.sound_name.is_empty()) {
            Some(i) => i,
            None => {
                if self.known_sfx.len() == MAX_SFX {
                    return Err(ComError::fatal("S_FindName: out of sfx_t"));
                }
                self.known_sfx.push(Sfx::default());
                self.known_sfx.len() - 1
            }
        };
        self.known_sfx[i] = Sfx { sound_name: name.to_owned(), next: self.sfx_hash[hash], ..Sfx::default() };
        self.sfx_hash[hash] = Some(i);
        Ok(i)
    }

    /// `S_DefaultSound`: a 512 sample ramp. (Unused by C as well: a
    /// sound that fails to load plays handle 0, `sound/feedback/hit.wav`.)
    #[allow(dead_code)]
    fn default_sound(&mut self, i: usize) {
        self.reserve_chunks(1);
        let mut chunk = SndBuffer::new();
        for (k, s) in chunk.snd_chunk.iter_mut().take(512).enumerate() {
            *s = k as i16;
        }
        let sfx = &mut self.known_sfx[i];
        sfx.sound_length = 512;
        sfx.sound_data = vec![chunk];
    }

    /// `S_DisableSounds`: disables sounds until the next
    /// `S_BeginRegistration` (the hunk is cleared and the sounds are no
    /// longer valid).
    pub fn disable_sounds(&mut self) {
        self.stop_all_sounds();
        self.muted = true;
    }

    /// `S_BeginRegistration`.
    pub fn begin_registration(&mut self, com: &mut Common) -> Q3Result<()> {
        self.muted = false; // we can play again
        if self.known_sfx.is_empty() {
            let megs = com.cvars.get("com_soundMegs", mem::DEF_COMSOUNDMEGS, flags::LATCH | flags::ARCHIVE);
            self.mem.setup(megs.integer());
            self.scratch = Scratch::default();
            self.known_sfx.clear();
            self.sfx_hash = [None; LOOP_HASH];
            self.register_sound(com, "sound/feedback/hit.wav", false)?; // changed to a sound in baseq3
        }
        Ok(())
    }

    /// `S_RegisterSound`: the handle of `name`, loaded now. A sound that
    /// can't be loaded gets handle 0 (the default), with a warning each
    /// time it is registered.
    ///
    /// `compressed` is ignored as in 1.32: every sound is kept as 16-bit
    /// PCM (the ADPCM path stays for [`Sound::load_sound`]'s callers).
    pub fn register_sound(&mut self, com: &mut Common, name: &str, compressed: bool) -> Q3Result<i32> {
        let _ = compressed;
        let compressed = false;
        if !self.started {
            return Ok(0);
        }
        if name.len() >= MAX_QPATH {
            com_printf!("Sound name exceeds MAX_QPATH\n");
            return Ok(0);
        }

        let i = self.find_name(name)?;
        if !self.known_sfx[i].sound_data.is_empty() {
            if self.known_sfx[i].default_sound {
                com_printf!("^3WARNING: could not find {} - using default\n", self.known_sfx[i].sound_name);
                return Ok(0);
            }
            return Ok(i as i32);
        }

        self.known_sfx[i].in_memory = false;
        self.known_sfx[i].sound_compressed = compressed;
        self.memory_load(com, i);

        if self.known_sfx[i].default_sound {
            com_printf!("^3WARNING: could not find {} - using default\n", self.known_sfx[i].sound_name);
            return Ok(0);
        }
        Ok(i as i32)
    }

    /// `S_memoryLoad`.
    fn memory_load(&mut self, com: &mut Common, i: usize) {
        // load the sound file
        if !self.load_sound(com, i) {
            self.known_sfx[i].default_sound = true;
        }
        self.known_sfx[i].in_memory = true;
    }

    /// `SND_malloc` for `n` chunks: pages out the least recently used
    /// sounds while the budget is exhausted.
    fn reserve_chunks(&mut self, n: usize) {
        for _ in 0..n {
            while !self.mem.has_free() {
                if !self.free_oldest_sound() {
                    // C loops forever when nothing can be freed; go over
                    // the budget instead
                    break;
                }
            }
            self.mem.take();
        }
    }

    /// `S_LoadSound`: reads, resamples and stores a mono WAV file.
    pub fn load_sound(&mut self, com: &mut Common, i: usize) -> bool {
        let name = self.known_sfx[i].sound_name.clone();
        // player specific sounds are never directly loaded
        if name.starts_with('*') {
            return false;
        }
        // load it in
        let Some(data) = com.fs.read_file(&name) else {
            return false;
        };

        let info = mem::get_wavinfo(&name, &data);
        if info.channels != 1 {
            com_printf!("{} is a stereo wav file\n", name);
            return false;
        }
        if info.width == 1 {
            com_dprintf!("^3WARNING: {} is a 8 bit wav file\n", name);
        }
        if info.rate != 22050 {
            com_dprintf!("^3WARNING: {} is not a 22kHz wav file\n", name);
        }

        self.known_sfx[i].last_time_used = self.milliseconds() + 1;

        // each of these compression schemes works just fine but the 16bit
        // quality is much nicer
        let pcm = data.get(info.dataofs as usize..).unwrap_or(&[]);
        let samples = mem::resample_sfx_raw(info.rate, info.width, info.samples, pcm, self.dma.speed);
        let (method, chunks) = if self.known_sfx[i].sound_compressed {
            let n = samples.len().div_ceil(crate::adpcm::ADPCM_CHUNK_SAMPLES);
            self.reserve_chunks(n);
            (1, adpcm_encode_sound(&samples, SndBuffer::new))
        } else {
            self.reserve_chunks(samples.len().div_ceil(mem::SND_CHUNK_SIZE));
            (0, mem::chunk_samples(&samples, SndBuffer::new))
        };
        let sfx = &mut self.known_sfx[i];
        sfx.sound_compression_method = method;
        sfx.sound_length = samples.len() as i32;
        sfx.sound_data = chunks;
        if self.scratch.pointer == Some(i) {
            self.scratch.pointer = None;
        }
        true
    }

    /// `S_FreeOldestSound`: pages out the least recently used sound;
    /// `false` if there was nothing to free.
    fn free_oldest_sound(&mut self) -> bool {
        let mut oldest = self.milliseconds();
        let mut used = 0;
        for (i, sfx) in self.known_sfx.iter().enumerate().skip(1) {
            if sfx.in_memory && sfx.last_time_used < oldest {
                used = i;
                oldest = sfx.last_time_used;
            }
        }
        let Some(sfx) = self.known_sfx.get_mut(used) else { return false };
        com_dprintf!("S_FreeOldestSound: freeing sound {}\n", sfx.sound_name);
        let n = sfx.sound_data.len();
        sfx.sound_data = Vec::new();
        sfx.in_memory = false;
        self.mem.give_back(n);
        if self.scratch.pointer == Some(used) {
            self.scratch.pointer = None;
        }
        n > 0
    }

    // ==================================================================

    /// `S_SpatializeOrigin`: the left and right volumes of a sound at
    /// `origin` (stereo separation and distance attenuation).
    pub fn spatialize_origin(&self, origin: Vec3, master_vol: i32) -> (i32, i32) {
        // calculate stereo separation and distance attenuation
        let mut source_vec = origin - self.listener_origin;
        let mut dist = source_vec.normalize();
        dist -= SOUND_FULLVOLUME;
        if dist < 0.0 {
            dist = 0.0; // close enough to be at full volume
        }
        dist *= SOUND_ATTENUATE; // different attenuation levels

        let vec = source_vec.rotate(&self.listener_axis);
        let dot = -vec[1];

        let (rscale, lscale) = if self.dma.channels == 1 {
            // no attenuation = no spatialization
            (1.0f32, 1.0f32)
        } else {
            let r = (0.5 * (1.0 + f64::from(dot))) as f32;
            let l = (0.5 * (1.0 - f64::from(dot))) as f32;
            (r.max(0.0), l.max(0.0))
        };

        // add in distance effect
        let scale = ((1.0 - f64::from(dist)) * f64::from(rscale)) as f32;
        let right = ((master_vol as f32 * scale) as i32).max(0);
        let scale = ((1.0 - f64::from(dist)) * f64::from(lscale)) as f32;
        let left = ((master_vol as f32 * scale) as i32).max(0);
        (left, right)
    }

    // ==================================================================
    // start a sound effect

    /// ioq3 `S_Base_HearingThroughEntity`: whether a sound from
    /// `entity_num` is the listener's own, heard in first person (a
    /// listener further than 48 units from its entity is in third person).
    fn hearing_through_entity(&self, entity_num: i32, origin: Option<Vec3>) -> bool {
        if self.listener_number != entity_num {
            return false;
        }
        let sorigin = origin.unwrap_or_else(|| self.loop_origin(entity_num));
        sorigin.distance_squared(self.listener_origin) <= THIRD_PERSON_THRESHOLD_SQ
    }

    /// `loopSounds[entnum].origin`, zero when out of range.
    fn loop_origin(&self, entnum: i32) -> Vec3 {
        usize::try_from(entnum).ok().and_then(|e| self.loop_sounds.get(e)).map_or(Vec3::ZERO, |l| l.origin)
    }

    /// `S_StartSound`: plays `sfx_handle` from `origin`, or (`None`) from
    /// the entity's current position. Entchannel 0 never overrides a
    /// playing sound.
    ///
    /// ioq3 fixes: the in-play scan reads each channel once (C indexes
    /// `ch[i]` while advancing `ch`, reading past the array), the last
    /// fallback scans from the first channel, entity numbers are checked
    /// against `MAX_GENTITIES` exclusive, and sounds from the listener are
    /// full volume only in first person (`fullVolume`, set at start)
    /// instead of whenever `entnum == listener_number`.
    pub fn start_sound(&mut self, com: &mut Common, origin: Option<Vec3>, entity_num: i32, entchannel: i32, sfx_handle: i32) -> Q3Result<()> {
        self.start_sound_ex(com, origin, entity_num, entchannel, sfx_handle, false)
    }

    /// ioq3 `S_Base_StartSoundEx`.
    fn start_sound_ex(
        &mut self,
        com: &mut Common,
        origin: Option<Vec3>,
        entity_num: i32,
        entchannel: i32,
        sfx_handle: i32,
        local_sound: bool,
    ) -> Q3Result<()> {
        if !self.started || self.muted {
            return Ok(());
        }
        if origin.is_none() && (entity_num < 0 || entity_num >= MAX_GENTITIES as i32) {
            return Err(ComError::drop(format!("S_StartSound: bad entitynum {entity_num}")));
        }
        if sfx_handle < 0 || sfx_handle as usize >= self.known_sfx.len() {
            com_printf!("^3S_StartSound: handle {} out of range\n", sfx_handle);
            return Ok(());
        }
        let sfx = sfx_handle as usize;

        if !self.known_sfx[sfx].in_memory {
            self.memory_load(com, sfx);
        }

        if self.cv().s_show.integer() == 1 {
            com_printf!("{} : {}\n", self.paintedtime, self.known_sfx[sfx].sound_name);
        }

        let time = self.milliseconds();

        // pick a channel to play on
        let allowed = if entity_num == self.listener_number { 8 } else { 4 };
        let full_volume = local_sound || self.hearing_through_entity(entity_num, origin);

        let mut inplay = 0;
        for ch in &self.channels {
            if ch.entnum == entity_num && ch.thesfx == Some(sfx) {
                if time - ch.alloc_time < 50 {
                    return Ok(());
                }
                inplay += 1;
            }
        }
        if inplay > allowed {
            return Ok(());
        }

        self.known_sfx[sfx].last_time_used = time;

        let chosen = match self.channel_malloc() {
            Some(i) => i,
            None => {
                let listener = self.listener_number;
                let mut oldest = time;
                let mut chosen = None;
                for (i, ch) in self.channels.iter().enumerate() {
                    if ch.entnum != listener && ch.entnum == entity_num && ch.alloc_time < oldest && ch.entchannel != CHAN_ANNOUNCER {
                        oldest = ch.alloc_time;
                        chosen = Some(i);
                    }
                }
                if chosen.is_none() {
                    for (i, ch) in self.channels.iter().enumerate() {
                        if ch.entnum != listener && ch.alloc_time < oldest && ch.entchannel != CHAN_ANNOUNCER {
                            oldest = ch.alloc_time;
                            chosen = Some(i);
                        }
                    }
                }
                if chosen.is_none() && self.channels[0].entnum == listener {
                    for (i, ch) in self.channels.iter().enumerate() {
                        if ch.alloc_time < oldest {
                            oldest = ch.alloc_time;
                            chosen = Some(i);
                        }
                    }
                }
                let Some(chosen) = chosen else {
                    com_dprintf!("dropping sound\n");
                    return Ok(());
                };
                self.channels[chosen].alloc_time = time;
                chosen
            }
        };

        let ch = &mut self.channels[chosen];
        match origin {
            Some(o) => {
                ch.origin = o;
                ch.fixed_origin = true;
            }
            None => ch.fixed_origin = false,
        }
        ch.master_vol = 127;
        ch.entnum = entity_num;
        ch.thesfx = Some(sfx);
        ch.start_sample = START_SAMPLE_IMMEDIATE;
        ch.entchannel = entchannel;
        // these will get calced at next spatialize unless the game isn't
        // running
        ch.leftvol = ch.master_vol;
        ch.rightvol = ch.master_vol;
        ch.doppler = false;
        ch.full_volume = full_volume;
        Ok(())
    }

    /// `S_StartLocalSound`.
    pub fn start_local_sound(&mut self, com: &mut Common, sfx_handle: i32, channel_num: i32) -> Q3Result<()> {
        if !self.started || self.muted {
            return Ok(());
        }
        if sfx_handle < 0 || sfx_handle as usize >= self.known_sfx.len() {
            com_printf!("^3S_StartLocalSound: handle {} out of range\n", sfx_handle);
            return Ok(());
        }
        let listener = self.listener_number;
        self.start_sound_ex(com, None, listener, channel_num, sfx_handle, true)
    }

    /// `S_ClearSoundBuffer`: stops the looping sounds and the channels and
    /// silences the device (before file access, so sound doesn't stutter).
    pub fn clear_sound_buffer(&mut self) {
        if !self.started {
            return;
        }
        // stop looping sounds
        self.loop_sounds.fill(LoopSound::default());
        self.loop_channels = [Channel::default(); MAX_CHANNELS];
        self.num_loop_channels = 0;

        self.channel_setup();

        self.rawend = 0;

        let clear = if self.dma.samplebits == 8 { 0x80 } else { 0 };
        self.device.paint(&mut |buf| buf.fill(clear));
    }

    /// `S_StopAllSounds`: the background music too.
    pub fn stop_all_sounds(&mut self) {
        if !self.started {
            return;
        }
        // stop the background music
        self.stop_background_track();
        self.clear_sound_buffer();
    }

    // ==================================================================
    // continuous looping sounds are added each frame

    /// `S_StopLoopingSound`.
    pub fn stop_looping_sound(&mut self, entity_num: i32) {
        if let Some(l) = usize::try_from(entity_num).ok().and_then(|e| self.loop_sounds.get_mut(e)) {
            l.active = false;
            l.kill = false;
        }
    }

    /// `S_ClearLoopingSounds`.
    pub fn clear_looping_sounds(&mut self, killall: bool) {
        for i in 0..MAX_GENTITIES {
            let l = &self.loop_sounds[i];
            let empty = l.sfx.is_some_and(|s| self.known_sfx.get(s).is_none_or(|s| s.sound_length == 0));
            if killall || l.kill || empty {
                self.stop_looping_sound(i as i32);
            }
        }
        self.num_loop_channels = 0;
    }

    /// The checks of `S_AddLoopingSound` / `S_AddRealLoopingSound`.
    fn loop_sfx(&mut self, com: &mut Common, what: &str, entity_num: i32, sfx_handle: i32) -> Q3Result<Option<usize>> {
        if !self.started || self.muted {
            return Ok(None);
        }
        if sfx_handle < 0 || sfx_handle as usize >= self.known_sfx.len() {
            com_printf!("^3{}: handle {} out of range\n", what, sfx_handle);
            return Ok(None);
        }
        // C writes loopSounds[entityNum] unchecked
        if entity_num < 0 || entity_num >= MAX_GENTITIES as i32 {
            return Err(ComError::drop(format!("{what}: bad entitynum {entity_num}")));
        }
        let sfx = sfx_handle as usize;
        if !self.known_sfx[sfx].in_memory {
            self.memory_load(com, sfx);
        }
        if self.known_sfx[sfx].sound_length == 0 {
            return Err(ComError::drop(format!("{} has length 0", self.known_sfx[sfx].sound_name)));
        }
        Ok(Some(sfx))
    }

    /// `S_AddLoopingSound`: called during entity generation for a frame;
    /// `framecount` is `cls.framecount` (doppler needs consecutive frames).
    ///
    /// As C, `dopplerScale` is reset to 1 before it is saved as
    /// `oldDopplerScale`, so the old scale is always 1. ioq3 fix: the
    /// doppler scale is capped at `MAX_DOPPLER_SCALE`.
    pub fn add_looping_sound(
        &mut self,
        com: &mut Common,
        entity_num: i32,
        origin: Vec3,
        velocity: Vec3,
        sfx_handle: i32,
        framecount: i32,
    ) -> Q3Result<()> {
        let Some(sfx) = self.loop_sfx(com, "S_AddLoopingSound", entity_num, sfx_handle)? else {
            return Ok(());
        };
        let doppler_on = self.cv().s_doppler.integer() != 0;
        let listener_origin = self.loop_origin(self.listener_number);
        let l = &mut self.loop_sounds[entity_num as usize];
        l.origin = origin;
        l.velocity = velocity;
        l.active = true;
        l.kill = true;
        l.doppler = false;
        l.old_doppler_scale = 1.0;
        l.doppler_scale = 1.0;
        l.sfx = Some(sfx);

        if doppler_on && velocity.length_squared() > 0.0 {
            l.doppler = true;
            let lena = distance_squared(listener_origin, l.origin);
            let out = l.origin + l.velocity;
            let lenb = distance_squared(listener_origin, out);
            if l.framenum + 1 != framecount {
                l.old_doppler_scale = 1.0;
            } else {
                l.old_doppler_scale = l.doppler_scale;
            }
            l.doppler_scale = lenb / (lena * 100.0);
            if l.doppler_scale <= 1.0 {
                l.doppler = false; // don't bother doing the math
            } else if l.doppler_scale > MAX_DOPPLER_SCALE {
                l.doppler_scale = MAX_DOPPLER_SCALE;
            }
        }
        l.framenum = framecount;
        Ok(())
    }

    /// `S_AddRealLoopingSound`: a looping sound heard as a sphere (no
    /// doppler, volume 90).
    pub fn add_real_looping_sound(&mut self, com: &mut Common, entity_num: i32, origin: Vec3, velocity: Vec3, sfx_handle: i32) -> Q3Result<()> {
        let Some(sfx) = self.loop_sfx(com, "S_AddRealLoopingSound", entity_num, sfx_handle)? else {
            return Ok(());
        };
        let l = &mut self.loop_sounds[entity_num as usize];
        l.origin = origin;
        l.velocity = velocity;
        l.sfx = Some(sfx);
        l.active = true;
        l.kill = false;
        l.doppler = false;
        Ok(())
    }

    /// `S_AddLoopSounds`: spatializes the looping sounds into the loop
    /// channels. All sounds are on the same cycle, so duplicates just sum
    /// up the channel multipliers.
    fn add_loop_sounds(&mut self) {
        self.num_loop_channels = 0;
        let time = self.milliseconds();
        self.loop_frame += 1;
        let loop_frame = self.loop_frame;

        for i in 0..MAX_GENTITIES {
            let lp = self.loop_sounds[i];
            let Some(sfx) = lp.sfx else { continue };
            if !lp.active || lp.merge_frame == loop_frame {
                continue; // already merged into an earlier sound
            }
            let (mut left_total, mut right_total) =
                self.spatialize_origin(lp.origin, if lp.kill { 127 } else { 90 }); // 3d / sphere
            self.known_sfx[sfx].last_time_used = time;

            for j in i + 1..MAX_GENTITIES {
                let l2 = self.loop_sounds[j];
                if !l2.active || l2.doppler || l2.sfx != lp.sfx {
                    continue;
                }
                self.loop_sounds[j].merge_frame = loop_frame;
                let (left, right) = self.spatialize_origin(l2.origin, if l2.kill { 127 } else { 90 });
                left_total += left;
                right_total += right;
            }
            if left_total == 0 && right_total == 0 {
                continue; // not audible
            }

            // allocate a channel
            let ch = &mut self.loop_channels[self.num_loop_channels];
            ch.master_vol = 127;
            ch.leftvol = left_total.min(255);
            ch.rightvol = right_total.min(255);
            ch.thesfx = Some(sfx);
            ch.doppler = lp.doppler;
            ch.doppler_scale = lp.doppler_scale;
            ch.old_doppler_scale = lp.old_doppler_scale;
            ch.full_volume = false;
            self.num_loop_channels += 1;
            if self.num_loop_channels == MAX_CHANNELS {
                return;
            }
        }
    }

    // ==================================================================

    /// `S_RawSamples`: queues `samples` frames of `width`-byte,
    /// `channels`-channel audio at `rate` Hz (cinematics and music),
    /// resampled (nearest) to the output rate. `data` is native-endian.
    ///
    /// ioq3 fix: scaled by `s_volume` too.
    pub fn raw_samples(&mut self, samples: i32, rate: i32, width: i32, channels: i32, data: &[u8], volume: f32) {
        if !self.started || self.muted || rate <= 0 || self.dma.speed <= 0 {
            return;
        }
        let s_volume = if self.cv().s_muted.is_set() { 0.0 } else { self.cv().s_volume.value() };
        let mut int_volume = (256.0 * volume * s_volume) as i32;

        if self.rawend < self.soundtime {
            com_dprintf!("S_RawSamples: resetting minimum: {} < {}\n", self.rawend, self.soundtime);
            self.rawend = self.soundtime;
        }

        let scale = rate as f32 / self.dma.speed as f32;
        let short = |k: usize| data.get(k * 2..k * 2 + 2).map(|b| i32::from(i16::from_ne_bytes([b[0], b[1]])));
        let push = |me: &mut Sound, l: i32, r: i32| {
            let dst = (me.rawend as usize) & (MAX_RAW_SAMPLES - 1);
            me.rawend += 1;
            me.rawsamples[dst] = SamplePair { left: l, right: r };
        };

        // the source frame of output sample i, until past the end
        let src_of = |i: i32| (i as f32 * scale) as i32;
        let mut i = 0;
        match (channels, width) {
            (2, 2) if scale == 1.0 => {
                // optimized case
                for k in 0..samples.max(0) as usize {
                    let (Some(l), Some(r)) = (short(k * 2), short(k * 2 + 1)) else { break };
                    push(self, l.wrapping_mul(int_volume), r.wrapping_mul(int_volume));
                }
            }
            (2, 2) => loop {
                let src = src_of(i);
                if src >= samples {
                    break;
                }
                let (Some(l), Some(r)) = (short(src as usize * 2), short(src as usize * 2 + 1)) else { break };
                push(self, l.wrapping_mul(int_volume), r.wrapping_mul(int_volume));
                i += 1;
            },
            (1, 2) => loop {
                let src = src_of(i);
                if src >= samples {
                    break;
                }
                let Some(s) = short(src as usize) else { break };
                push(self, s.wrapping_mul(int_volume), s.wrapping_mul(int_volume));
                i += 1;
            },
            (2, 1) => {
                int_volume = int_volume.wrapping_mul(256);
                loop {
                    let src = src_of(i);
                    if src >= samples {
                        break;
                    }
                    // signed bytes, as C's (char *) cast
                    let (Some(&l), Some(&r)) = (data.get(src as usize * 2), data.get(src as usize * 2 + 1)) else { break };
                    push(self, i32::from(l as i8).wrapping_mul(int_volume), i32::from(r as i8).wrapping_mul(int_volume));
                    i += 1;
                }
            }
            (1, 1) => {
                int_volume = int_volume.wrapping_mul(256);
                loop {
                    let src = src_of(i);
                    if src >= samples {
                        break;
                    }
                    let Some(&b) = data.get(src as usize) else { break };
                    let s = i32::from(b) - 128;
                    push(self, s.wrapping_mul(int_volume), s.wrapping_mul(int_volume));
                    i += 1;
                }
            }
            _ => {}
        }

        if self.rawend > self.soundtime + MAX_RAW_SAMPLES as i32 {
            com_dprintf!("S_RawSamples: overflowed {} > {}\n", self.rawend, self.soundtime);
        }
    }

    /// `s_rawend = s_soundtime`: what `cl_cin.c` does when a video starts.
    pub fn reset_raw_end(&mut self) {
        self.rawend = self.soundtime;
    }

    // ==================================================================

    /// `S_UpdateEntityPosition`: where an entity currently is.
    pub fn update_entity_position(&mut self, entity_num: i32, origin: Vec3) -> Q3Result<()> {
        // ioq3 fix: MAX_GENTITIES is out of range
        if entity_num < 0 || entity_num >= MAX_GENTITIES as i32 {
            return Err(ComError::drop(format!("S_UpdateEntityPosition: bad entitynum {entity_num}")));
        }
        self.loop_sounds[entity_num as usize].origin = origin;
        Ok(())
    }

    /// `S_Respatialize`: recomputes the volumes of the playing sounds for
    /// the listener at `head` looking along `axis`, and the loop channels.
    pub fn respatialize(&mut self, entity_num: i32, head: Vec3, axis: [Vec3; 3], _inwater: i32) {
        if !self.started || self.muted {
            return;
        }
        self.listener_number = entity_num;
        self.listener_origin = head;
        self.listener_axis = axis;

        // update spatialization for dynamic sounds
        for i in 0..MAX_CHANNELS {
            let ch = self.channels[i];
            if ch.thesfx.is_none() {
                continue;
            }
            // local and first person sounds will always be full volume
            let (l, r) = if ch.full_volume {
                (ch.master_vol, ch.master_vol)
            } else {
                let origin = if ch.fixed_origin { ch.origin } else { self.loop_origin(ch.entnum) };
                self.spatialize_origin(origin, ch.master_vol)
            };
            self.channels[i].leftvol = l;
            self.channels[i].rightvol = r;
        }

        // add loopsounds
        self.add_loop_sounds();
    }

    /// `S_ScanChannelStarts`: starts the new channels at the painted time
    /// and frees the finished ones; whether any started.
    fn scan_channel_starts(&mut self) -> bool {
        let mut new_samples = false;
        for i in 0..MAX_CHANNELS {
            let Some(sfx) = self.channels[i].thesfx else { continue };
            // if this channel was just started this frame, set the sample
            // count to it begins mixing into the very first sample
            if self.channels[i].start_sample == START_SAMPLE_IMMEDIATE {
                self.channels[i].start_sample = self.paintedtime;
                new_samples = true;
                continue;
            }
            // if it is completely finished by now, clear it
            let len = self.known_sfx.get(sfx).map_or(0, |s| s.sound_length);
            if self.channels[i].start_sample.wrapping_add(len) <= self.paintedtime {
                self.channel_free(i);
            }
        }
        new_samples
    }

    /// `S_Update`: called once each time through the main loop.
    pub fn update(&mut self) {
        if !self.started || self.muted {
            return;
        }

        // debugging output
        if self.cv().s_show.integer() == 2 {
            let mut total = 0;
            for ch in &self.channels {
                if let Some(s) = ch.thesfx
                    && (ch.leftvol != 0 || ch.rightvol != 0)
                {
                    com_printf!("{} {} {}\n", ch.leftvol, ch.rightvol, self.known_sfx[s].sound_name);
                    total += 1;
                }
            }
            com_printf!("----({})---- painted: {}\n", total, self.paintedtime);
        }

        // add raw data from streamed samples
        self.update_background_track();

        // mix some sound
        self.update_();
    }

    /// `S_GetSoundtime`: the play position in sample pairs since the
    /// start, counting the ring buffer's wraps; sets the painted time to
    /// just ahead of it.
    pub(crate) fn get_soundtime(&mut self) {
        let fullsamples = self.dma.samples / self.dma.channels.max(1);

        // it is possible to miscount buffers if it has wrapped twice
        // between calls to S_Update. Oh well.
        let samplepos = self.device.get_dma_pos();
        if samplepos < self.oldsamplepos {
            self.buffers += 1; // buffer wrapped
            if self.paintedtime > 0x4000_0000 {
                // time to chop things off to avoid 32 bit limits
                self.buffers = 0;
                self.paintedtime = fullsamples;
                self.stop_all_sounds();
            }
        }
        self.oldsamplepos = samplepos;

        self.soundtime = self.buffers.wrapping_mul(fullsamples) + samplepos / self.dma.channels.max(1);

        if self.dma.submission_chunk < 256 {
            let pre_step = self.cv().s_mix_pre_step.value();
            self.paintedtime = (self.soundtime as f32 + pre_step * self.dma.speed as f32) as i32;
        } else {
            self.paintedtime = self.soundtime + self.dma.submission_chunk;
        }
    }

    /// `S_Update_`: mixes ahead of the play position into the device.
    pub(crate) fn update_(&mut self) {
        if !self.started || self.muted {
            return;
        }
        let this_time = self.milliseconds() as f32;

        // updates s_soundtime
        self.get_soundtime();
        if self.soundtime == self.ot {
            return;
        }
        self.ot = self.soundtime;

        // clear any sound effects that end before the current time, and
        // start any new sounds
        self.scan_channel_starts();

        let sane = (this_time - self.last_time).max(11.0); // 85hz

        let cv = self.cv();
        let speed = self.dma.speed;
        let mut ma = cv.s_mixahead.value() * speed as f32;
        // C adds s_mixPreStep (not times the speed) here
        let op = (f64::from(cv.s_mix_pre_step.value()) + f64::from(sane * speed as f32) * 0.01) as f32;
        if op < ma {
            ma = op;
        }

        // mix ahead of current position
        let mut endtime = (self.soundtime as f32 + ma) as u32;

        // mix to an even submission block size
        let chunk = self.dma.submission_chunk.max(1) as u32;
        endtime = endtime.wrapping_add(chunk - 1) & !(chunk - 1);

        // never mix more than the complete buffer
        let samps = (self.dma.samples / self.dma.channels.max(1)) as u32;
        if endtime.wrapping_sub(self.soundtime as u32) > samps {
            endtime = (self.soundtime as u32).wrapping_add(samps);
        }

        self.paint_channels(endtime as i32);

        self.last_time = this_time;
    }

    // ==================================================================
    // background music functions

    /// `S_StopBackgroundTrack`.
    pub fn stop_background_track(&mut self) {
        if self.background.is_none() {
            return;
        }
        self.background = None;
        self.background_loop_stream = None;
        self.rawend = 0;
    }

    /// Opens a music file: the `fmt ` / `data` scan of
    /// `S_StartBackgroundTrack` (ioq3 `S_OpenBackgroundStream`).
    ///
    /// ioq3 fix (`S_CodecOpenStream`): a missing file is looked for with
    /// the other supported extensions, and Ogg Vorbis is decoded. The
    /// stream keeps the requested name so the loop check still matches.
    fn open_background_stream(com: &mut Common, name: &str) -> Option<BackgroundStream> {
        let name = default_extension(name, ".wav");
        let stem = name.rfind('.').map_or(name.as_str(), |dot| &name[..dot]);
        let found = [name.clone(), format!("{stem}.wav"), format!("{stem}.ogg")]
            .into_iter()
            .find_map(|n| com.fs.read_file(&n).map(|data| (n, data)));
        let Some((file, data)) = found else {
            com_printf!("^3WARNING: couldn't open music file {}\n", name);
            return None;
        };
        if file.to_ascii_lowercase().ends_with(".ogg") {
            let Some((info, data)) = crate::ogg::decode(&data) else {
                com_printf!("^3WARNING: couldn't decode Ogg Vorbis music {}\n", file);
                return None;
            };
            let end = (info.samples * info.width) as usize;
            return Some(BackgroundStream { name, info, data, pos: 0, end });
        }
        let info = mem::get_wavinfo(&file, &data);
        if info.format != WAV_FORMAT_PCM || info.width <= 0 || info.channels <= 0 {
            com_printf!("Not a microsoft PCM format wav: {}\n", name);
            return None;
        }
        if info.channels != 2 || info.rate != 22050 {
            com_printf!("^3WARNING: music file {} is not 22k stereo\n", name);
        }
        let pos = info.dataofs as usize;
        let end = (pos + (info.samples * info.width) as usize).min(data.len());
        Some(BackgroundStream { name, info, data, pos, end })
    }

    /// Whether a music track exists as named or with another supported
    /// extension (see [`Sound::open_background_stream`]).
    fn music_exists(com: &Common, name: &str) -> bool {
        let name = default_extension(name, ".wav");
        let stem = name.rfind('.').map_or(name.as_str(), |dot| &name[..dot]);
        [name.clone(), format!("{stem}.wav"), format!("{stem}.ogg")].iter().any(|n| com.fs.file_exists(n))
    }

    /// Not in C or ioq3: on game data other than baseq3 (`fs_basegame`),
    /// maps often name music the data doesn't have (OpenArena's maps keep
    /// the retail track names). If neither `intro` nor `looped` exists, a
    /// track from `music/` is picked by a hash of the name, so a map always
    /// gets the same one. Retail data keeps the C behaviour (silence).
    fn fallback_music(com: &Common, intro: &str, looped: &str) -> Option<String> {
        if com.cvars.variable_string("fs_basegame").is_empty() {
            return None;
        }
        if Self::music_exists(com, intro) || (!looped.is_empty() && Self::music_exists(com, looped)) {
            return None;
        }
        let mut tracks: Vec<String> = [".ogg", ".wav"]
            .iter()
            .flat_map(|ext| com.fs.list_files("music", ext))
            .map(|f| format!("music/{f}"))
            .collect();
        tracks.sort_by_key(|t| t.to_ascii_lowercase());
        tracks.dedup_by_key(|t| t.to_ascii_lowercase());
        if tracks.is_empty() {
            return None;
        }
        // FNV-1a of the lower case name: stable across runs and platforms
        let hash = intro
            .bytes()
            .fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0193));
        Some(tracks.swap_remove(hash as usize % tracks.len()))
    }

    /// `S_StartBackgroundTrack`: plays `intro` once, then `looped`
    /// (default: `intro`) forever.
    ///
    /// ioq3 fix: an empty intro stops the music. The loop track is read
    /// here too (C reopens it when the intro ends).
    pub fn start_background_track(&mut self, com: &mut Common, intro: &str, looped: &str) {
        let looped = if looped.is_empty() { intro } else { looped };
        com_dprintf!("S_StartBackgroundTrack( {}, {} )\n", intro, looped);
        if intro.is_empty() {
            self.stop_background_track();
            return;
        }
        // missing music on other game data gets a stand-in track
        let (intro, looped) = match Self::fallback_music(com, intro, looped) {
            Some(track) => {
                com_printf!("music {} missing, playing {} instead\n", intro, track);
                (track.clone(), track)
            }
            None => (intro.to_owned(), looped.to_owned()),
        };
        let (intro, looped) = (intro.as_str(), looped.as_str());
        self.background_loop = looped.chars().take(MAX_QPATH - 1).collect();

        // close the background track, but DON'T reset s_rawend if
        // restarting the same back ground track
        self.background = Self::open_background_stream(com, intro);
        self.background_loop_stream = match &self.background {
            None => None,
            Some(b) if default_extension(looped, ".wav").eq_ignore_ascii_case(&b.name) => Some(b.clone()),
            Some(_) => Self::open_background_stream(com, looped),
        };
    }

    /// `S_UpdateBackgroundTrack`: feeds the music into the raw samples up
    /// to a full raw buffer ahead.
    ///
    /// ioq3 fixes: the volume is `s_musicvolume` (C runs it through an
    /// odd running average); a read that rounds to zero frames ends the
    /// update instead of looping forever; a short read at the end of the
    /// file is used, then the loop starts.
    pub(crate) fn update_background_track(&mut self) {
        if self.background.is_none() {
            return;
        }
        let music_volume = self.cv().s_musicvolume.value();
        // don't bother playing anything if musicvolume is 0
        if music_volume <= 0.0 {
            return;
        }

        // see how many samples should be copied into the raw buffer
        if self.rawend < self.soundtime {
            self.rawend = self.soundtime;
        }

        const RAW_BYTES: i32 = 30000; // just enough to fit in a mac stack frame
        while self.rawend < self.soundtime + MAX_RAW_SAMPLES as i32 {
            let Some(bg) = self.background.as_mut() else { return };
            let buffer_samples = MAX_RAW_SAMPLES as i32 - (self.rawend - self.soundtime);
            let info = bg.info;
            let frame = info.width * info.channels;

            // decide how much data needs to be read from the file
            let mut file_samples = (i64::from(buffer_samples) * i64::from(info.rate) / i64::from(self.dma.speed)) as i32;
            if file_samples == 0 {
                return;
            }
            // our max buffer size
            let mut file_bytes = file_samples * frame;
            if file_bytes > RAW_BYTES {
                file_bytes = RAW_BYTES;
                file_samples = file_bytes / frame;
            }

            // read
            let r = (file_bytes as usize).min(bg.end.saturating_sub(bg.pos));
            let mut raw = bg.data[bg.pos..bg.pos + r].to_vec();
            bg.pos += r;
            if (r as i32) < file_bytes {
                file_samples = r as i32 / frame;
            }

            if r > 0 {
                // the file is little-endian (S_ByteSwapRawSamples)
                if info.width == 2 && cfg!(target_endian = "big") {
                    for s in raw.as_chunks_mut::<2>().0 {
                        s.swap(0, 1);
                    }
                }
                self.raw_samples(file_samples, info.rate, info.width, info.channels, &raw, music_volume);
            } else if !self.background_loop.is_empty() {
                // loop
                match &self.background_loop_stream {
                    Some(l) => {
                        let mut l = l.clone();
                        l.pos = l.info.dataofs as usize;
                        self.background = Some(l);
                    }
                    None => {
                        self.background = None;
                        return;
                    }
                }
            } else {
                self.stop_background_track();
                return;
            }
        }
    }

    // ==================================================================
    // console functions

    /// The sound commands; `false` if `name` isn't one.
    pub fn execute_command(&mut self, com: &mut Common, name: &str) -> Q3Result<bool> {
        let Some(&cmd) = SOUND_COMMANDS.iter().find(|c| c.eq_ignore_ascii_case(name)) else {
            return Ok(false);
        };
        match cmd {
            "play" => self.play_cmd(com)?,
            "music" => self.music_cmd(com),
            "s_list" => self.sound_list(),
            "s_info" => self.sound_info(),
            "s_stop" => self.stop_all_sounds(),
            _ => unreachable!(),
        }
        Ok(true)
    }

    /// `S_Play_f`. Fix: the `.wav` default applies to each argument (C
    /// appends it to the first one for all).
    fn play_cmd(&mut self, com: &mut Common) -> Q3Result<()> {
        let args: Vec<String> = com.args.as_slice().iter().skip(1).cloned().collect();
        for arg in args {
            let name = if arg.contains('.') { arg } else { format!("{arg}.wav") };
            let h = self.register_sound(com, &name, false)?;
            if h != 0 {
                self.start_local_sound(com, h, CHAN_LOCAL_SOUND)?;
            }
        }
        Ok(())
    }

    /// `S_Music_f`: `music <musicfile> [loopfile]`.
    fn music_cmd(&mut self, com: &mut Common) {
        let c = com.args.argc();
        if c == 2 {
            let a = com.args.argv(1).to_owned();
            self.start_background_track(com, &a, &a);
            // play once
            self.background_loop.clear();
            self.background_loop_stream = None;
        } else if c == 3 {
            let (a, b) = (com.args.argv(1).to_owned(), com.args.argv(2).to_owned());
            self.start_background_track(com, &a, &b);
        } else {
            com_printf!("music <musicfile> [loopfile]\n");
        }
    }

    /// `S_SoundList_f`.
    pub fn sound_list(&self) {
        const TYPE: [&str; 4] = ["16bit", "adpcm", "daub4", "mulaw"];
        const MEM: [&str; 2] = ["paged out", "resident "];
        let mut total = 0;
        for sfx in &self.known_sfx {
            let size = sfx.sound_length;
            total += size;
            com_printf!(
                "{:6}[{}] : {}[{}]\n",
                size,
                TYPE[(sfx.sound_compression_method & 3) as usize],
                sfx.sound_name,
                MEM[sfx.in_memory as usize]
            );
        }
        com_printf!("Total resident: {}\n", total);
        self.mem.display();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash() {
        assert_eq!(hash_sfx_name("sound/a.wav"), hash_sfx_name("SOUND\\A.ogg"));
        assert!(hash_sfx_name("sound/feedback/hit.wav") < LOOP_HASH);
    }

    #[test]
    fn extension() {
        assert_eq!(default_extension("music/x", ".wav"), "music/x.wav");
        assert_eq!(default_extension("music/x.wav", ".wav"), "music/x.wav");
        assert_eq!(default_extension("mu.sic/x", ".wav"), "mu.sic/x.wav");
    }
}
