//! Sound system tests: a recording device instead of audio hardware.

use crate::device::{DmaInfo, SoundDevice};
use crate::dma::{CHAN_LOCAL_SOUND, MAX_RAW_SAMPLES, Sound};
use crate::mem;
use q3_common::common::Common;
use q3_common::cvar::Cvars;
use q3_common::fs::{FileSystem, FsConfig};
use q3_shared::math::Vec3;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A device whose play position the test sets; the ring buffer is shared
/// with the test.
struct TestDevice {
    info: DmaInfo,
    buf: Rc<RefCell<Vec<u8>>>,
    pos: Rc<Cell<i32>>,
}

impl SoundDevice for TestDevice {
    fn init(&mut self, _khz: i32) -> Option<DmaInfo> {
        *self.buf.borrow_mut() = vec![0xaa; (self.info.samples * self.info.samplebits / 8) as usize];
        Some(self.info)
    }
    fn get_dma_pos(&mut self) -> i32 {
        self.pos.get()
    }
    fn paint(&mut self, paint: &mut dyn FnMut(&mut [u8])) {
        paint(&mut self.buf.borrow_mut());
    }
    fn shutdown(&mut self) {}
}

struct Rig {
    snd: Sound,
    com: Common,
    buf: Rc<RefCell<Vec<u8>>>,
    pos: Rc<Cell<i32>>,
    _dir: TempDir,
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir() -> TempDir {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("q3snd-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(dir.join("baseq3/sound")).unwrap();
    std::fs::write(dir.join("baseq3/default.cfg"), "").unwrap();
    TempDir(dir)
}

fn common_at(base: &Path) -> Common {
    let mut cvars = Cvars::new();
    let path = base.to_string_lossy().into_owned();
    let cfg = FsConfig { base_path: path.clone(), home_path: path };
    let fs = FileSystem::new(&mut cvars, &cfg).expect("file system");
    Common::new(cvars, fs)
}

/// A 16-bit mono 22 kHz sound of `samples`.
fn wav16(samples: &[i16]) -> Vec<u8> {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    mem::tests::make_wav(22050, 2, 1, &data)
}

/// A started, registered sound system with `files` in its `baseq3`, on a
/// 16-bit stereo device of `samples` mono samples.
fn rig(files: &[(&str, Vec<u8>)], samples: i32) -> Rig {
    let dir = temp_dir();
    for (name, data) in files {
        let p = dir.0.join("baseq3").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    let mut com = common_at(&dir.0);
    let buf = Rc::new(RefCell::new(Vec::new()));
    let pos = Rc::new(Cell::new(0));
    let info = DmaInfo { channels: 2, samples, submission_chunk: 1, samplebits: 16, speed: 22050 };
    let dev = TestDevice { info, buf: buf.clone(), pos: pos.clone() };
    let mut snd = Sound::new(Box::new(dev));
    snd.fake_time = Some(1000);
    snd.s_init(&mut com);
    assert!(snd.started);
    // s_init clears the ring buffer
    assert!(buf.borrow().iter().all(|&b| b == 0));
    snd.begin_registration(&mut com).unwrap();
    Rig { snd, com, buf, pos, _dir: dir }
}

#[test]
fn window_mute_follows_focus_and_minimize_settings() {
    use q3_client::sound::SoundSystem;
    let mut r = rig(&[], 8192);
    for (focus_lost, minimized, mute_focus, mute_minimized, expected) in [
        ("1", "1", "0", "0", 0), ("1", "0", "1", "0", 1),
        ("0", "0", "1", "0", 0), ("0", "1", "0", "1", 1),
        ("0", "0", "0", "1", 0),
    ] {
        for (name, value) in [("com_unfocused", focus_lost), ("com_minimized", minimized),
            ("s_muteWhenUnfocused", mute_focus), ("s_muteWhenMinimized", mute_minimized)] {
            r.com.cvars.set(name, value);
        }
        r.snd.update_frame(&mut r.com);
        assert_eq!(r.com.cvars.variable_integer("s_muted"), expected);
    }
}

fn stereo(buf: &[u8]) -> Vec<(i16, i16)> {
    buf.as_chunks::<4>()
        .0
        .iter()
        .map(|b| (i16::from_ne_bytes([b[0], b[1]]), i16::from_ne_bytes([b[2], b[3]])))
        .collect()
}

/// The listener at the origin looking down +x (left is +y).
fn listen(snd: &mut Sound, entity: i32) {
    let axis = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
    snd.respatialize(entity, Vec3::ZERO, axis, 0);
}

#[test]
fn register_and_default() {
    let ramp: Vec<i16> = (0..3000).map(|i| (i * 7) as i16).collect();
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 100])), ("sound/ramp.wav", wav16(&ramp))], 1 << 14);
    // hit.wav is handle 0
    assert_eq!(r.snd.known_sfx[0].sound_name, "sound/feedback/hit.wav");
    assert_eq!(r.snd.known_sfx[0].sound_length, 100);
    let h = r.snd.register_sound(&mut r.com, "sound/ramp.wav", true).unwrap();
    assert_eq!(h, 1);
    // compression is ignored as in 1.32: 16-bit chunks
    let sfx = &r.snd.known_sfx[1];
    assert_eq!(sfx.sound_compression_method, 0);
    assert_eq!(sfx.sound_length, 3000);
    assert_eq!(sfx.sound_data.len(), 3);
    assert_eq!(sfx.sound_data[2].snd_chunk[0], (2048 * 7) as i16);
    // same name, other case and slashes: the same handle
    assert_eq!(r.snd.register_sound(&mut r.com, "SOUND/Ramp.wav", false).unwrap(), 1);
    // missing and player sounds: the default
    assert_eq!(r.snd.register_sound(&mut r.com, "sound/missing.wav", false).unwrap(), 0);
    assert_eq!(r.snd.register_sound(&mut r.com, "*falling1.wav", false).unwrap(), 0);
    assert!(r.snd.register_sound(&mut r.com, "", false).is_err());
    // the commands
    r.com.tokenize("s_list");
    assert!(r.snd.execute_command(&mut r.com, "s_list").unwrap());
    assert!(!r.snd.execute_command(&mut r.com, "nope").unwrap());
}

#[test]
fn mix_local_sound_into_ring_buffer() {
    let samples: Vec<i16> = (0..2000).map(|i| ((i % 100) * 200 - 10000) as i16).collect();
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10])), ("sound/s.wav", wav16(&samples))], 1 << 14);
    let h = r.snd.register_sound(&mut r.com, "sound/s.wav", false).unwrap();
    listen(&mut r.snd, 0);
    r.snd.start_local_sound(&mut r.com, h, CHAN_LOCAL_SOUND).unwrap();
    r.com.cvars.set("s_volume", "0.5");

    // the first update: soundtime 0, the channel starts at the painted
    // time (0 + s_mixPreStep * speed = 1102)
    r.pos.set(0);
    r.snd.update();
    let start = (0.05f32 * 22050.0) as i32;
    assert_eq!(r.snd.channels.iter().find(|c| c.thesfx == Some(h as usize)).unwrap().start_sample, start);
    // mixed up to soundtime + min(mixahead, prestep + sane * speed * 0.01)
    let painted = r.snd.paintedtime;
    assert!(painted > start + 100, "painted {painted}");

    let out = stereo(&r.buf.borrow());
    // local sound: full volume 127 on both sides; snd_vol = 127
    let snd_vol = (0.5f32 * 255.0) as i32;
    let vol = 127 * snd_vol;
    for k in 0..((painted - start) as usize).min(samples.len()) {
        let want = ((i32::from(samples[k]) * vol) >> 8 >> 8) as i16;
        assert_eq!(out[start as usize + k], (want, want), "sample {k}");
    }
    // nothing before the start
    assert!(out[..start as usize].iter().all(|&s| s == (0, 0)));

    // the play position moves on: the rest of the sound is mixed, then
    // the channel is freed
    for step in 1..=20 {
        r.pos.set(step * 2 * 300);
        r.snd.update();
    }
    let out = stereo(&r.buf.borrow());
    let k = 1999;
    let want = ((i32::from(samples[k]) * vol) >> 16) as i16;
    assert_eq!(out[start as usize + k], (want, want));
    assert_eq!(out[start as usize + 2000], (0, 0));
    assert!(r.snd.channels.iter().all(|c| c.thesfx.is_none()));
}

#[test]
fn spatialization() {
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1000; 4000]))], 1 << 14);
    listen(&mut r.snd, 0);
    // close: full volume, separation by direction (left is +y)
    assert_eq!(r.snd.spatialize_origin(Vec3::new(10.0, 0.0, 0.0), 127), (63, 63));
    assert_eq!(r.snd.spatialize_origin(Vec3::new(0.0, 50.0, 0.0), 127), (127, 0));
    assert_eq!(r.snd.spatialize_origin(Vec3::new(0.0, -50.0, 0.0), 127), (0, 127));
    // distance: (1 - (d - 80) * 0.0008)
    let (l, rt) = r.snd.spatialize_origin(Vec3::new(0.0, 580.0, 0.0), 127);
    assert_eq!((l, rt), ((127.0f32 * 0.6) as i32, 0));
    // out of range
    assert_eq!(r.snd.spatialize_origin(Vec3::new(5000.0, 0.0, 0.0), 127), (0, 0));

    // a sound from another entity to the left: only the left channel
    r.snd.start_sound(&mut r.com, Some(Vec3::new(0.0, 50.0, 0.0)), 5, 0, 0).unwrap();
    listen(&mut r.snd, 0);
    let ch = r.snd.channels.iter().find(|c| c.thesfx.is_some()).unwrap();
    assert_eq!((ch.leftvol, ch.rightvol), (127, 0));
    r.snd.update();
    let out = stereo(&r.buf.borrow());
    let start = r.snd.channels.iter().find(|c| c.thesfx.is_some()).unwrap().start_sample as usize;
    let snd_vol = (0.8f32 * 255.0) as i32;
    assert_eq!(out[start], (((1000 * 127 * snd_vol) >> 16) as i16, 0));
}

#[test]
fn channel_override_rules() {
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 30000])), ("sound/b.wav", wav16(&[1; 30000]))], 1 << 14);
    let b = r.snd.register_sound(&mut r.com, "sound/b.wav", false).unwrap();
    listen(&mut r.snd, 0);
    // the same sound from the same entity within 50 ms is ignored
    r.snd.start_sound(&mut r.com, None, 3, 1, b).unwrap();
    r.snd.start_sound(&mut r.com, None, 3, 1, b).unwrap();
    assert_eq!(r.snd.channels.iter().filter(|c| c.thesfx.is_some()).count(), 1);
    // more than 4 (+1) copies from one entity are dropped
    for t in 0..10 {
        r.snd.fake_time = Some(2000 + 100 * t);
        r.snd.start_sound(&mut r.com, None, 3, 1, b).unwrap();
    }
    assert_eq!(r.snd.channels.iter().filter(|c| c.thesfx.is_some()).count(), 5);
    // fill all channels from other entities, then steal the oldest
    for e in 10..200 {
        r.snd.fake_time = Some(5000 + e);
        r.snd.start_sound(&mut r.com, None, e, 1, 0).unwrap();
    }
    assert_eq!(r.snd.channels.iter().filter(|c| c.thesfx.is_some()).count(), 96);
    // a bad entity number without an origin is a drop error
    assert!(r.snd.start_sound(&mut r.com, None, 5000, 0, 0).is_err());
    // an out of range handle is ignored
    r.snd.start_sound(&mut r.com, None, 1, 0, 99).unwrap();
}

#[test]
fn looping_sounds_merge_and_wrap() {
    let samples: Vec<i16> = (0..300).map(|i| i as i16 * 10).collect();
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10])), ("sound/loop.wav", wav16(&samples))], 1 << 14);
    let h = r.snd.register_sound(&mut r.com, "sound/loop.wav", false).unwrap();
    listen(&mut r.snd, 0);
    // two entities with the same sound, right in front: merged into one
    // channel with the summed volume
    r.snd.add_looping_sound(&mut r.com, 10, Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, h, 1).unwrap();
    r.snd.add_looping_sound(&mut r.com, 11, Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO, h, 1).unwrap();
    r.snd.add_real_looping_sound(&mut r.com, 12, Vec3::new(0.0, 20.0, 0.0), Vec3::ZERO, h).unwrap();
    listen(&mut r.snd, 0);
    assert_eq!(r.snd.num_loop_channels, 1);
    let ch = r.snd.loop_channels[0];
    // 63 + 63 + sphere (90, all left)
    assert_eq!((ch.leftvol, ch.rightvol), (63 + 63 + 90, 126));

    r.snd.update();
    let out = stereo(&r.buf.borrow());
    let snd_vol = (0.8f32 * 255.0) as i32;
    // the loop is on the global cycle: sample t plays (t % 300)
    for t in [1102usize, 1300, 1500, 1799] {
        let d = i32::from(samples[t % 300]);
        assert_eq!(out[t], (((d * 216 * snd_vol) >> 16) as i16, ((d * 126 * snd_vol) >> 16) as i16), "t {t}");
    }

    // the next frame without re-adding: S_ClearLoopingSounds kills the
    // "kill" ones, the real loop stays
    r.snd.clear_looping_sounds(false);
    listen(&mut r.snd, 0);
    assert_eq!(r.snd.num_loop_channels, 1);
    assert_eq!((r.snd.loop_channels[0].leftvol, r.snd.loop_channels[0].rightvol), (90, 0));
    r.snd.stop_looping_sound(12);
    listen(&mut r.snd, 0);
    assert_eq!(r.snd.num_loop_channels, 0);
}

#[test]
fn doppler_scale() {
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 5000]))], 1 << 14);
    listen(&mut r.snd, 0);
    r.snd.update_entity_position(0, Vec3::ZERO).unwrap();
    // moving away fast: doppler, capped at 50
    r.snd.add_looping_sound(&mut r.com, 3, Vec3::new(10.0, 0.0, 0.0), Vec3::new(1000.0, 0.0, 0.0), 0, 7).unwrap();
    let l = r.snd.loop_sounds[3];
    assert!(l.doppler);
    assert_eq!(l.doppler_scale, 50.0);
    assert_eq!(l.old_doppler_scale, 1.0);
    // consecutive frame: the old scale is the previous one
    r.snd.add_looping_sound(&mut r.com, 3, Vec3::new(10.0, 0.0, 0.0), Vec3::new(200.0, 0.0, 0.0), 0, 8).unwrap();
    let l = r.snd.loop_sounds[3];
    // C resets dopplerScale to 1 before saving it as the old scale, so
    // the old scale is always 1
    assert_eq!(l.old_doppler_scale, 1.0);
    assert_eq!(l.doppler_scale, 44100.0 / (100.0 * 100.0));
    // slow: no doppler
    r.snd.add_looping_sound(&mut r.com, 3, Vec3::new(10.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 0, 9).unwrap();
    assert!(!r.snd.loop_sounds[3].doppler);
    // a doppler loop mixes without panicking
    r.snd.add_looping_sound(&mut r.com, 3, Vec3::new(10.0, 0.0, 0.0), Vec3::new(1000.0, 0.0, 0.0), 0, 10).unwrap();
    listen(&mut r.snd, 0);
    r.snd.update();
}

#[test]
fn raw_samples_resampling() {
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10]))], 1 << 14);
    r.com.cvars.set("s_volume", "1");
    // 11 kHz mono 16 bit -> each sample twice
    let data: Vec<u8> = [100i16, -200, 300].iter().flat_map(|s| s.to_ne_bytes()).collect();
    r.snd.raw_samples(3, 11025, 2, 1, &data, 1.0);
    assert_eq!(r.snd.rawend, 6);
    let got: Vec<i32> = r.snd.rawsamples[..6].iter().map(|s| s.left).collect();
    assert_eq!(got, vec![100 * 256, 100 * 256, -200 * 256, -200 * 256, 300 * 256, 300 * 256]);
    // 22 kHz stereo at half volume (s_volume 0.5 too: ioq3)
    r.com.cvars.set("s_volume", "0.5");
    let data: Vec<u8> = [1000i16, -1000, 2000, -2000].iter().flat_map(|s| s.to_ne_bytes()).collect();
    r.snd.raw_samples(2, 22050, 2, 2, &data, 0.5);
    assert_eq!(r.snd.rawsamples[6].left, 1000 * 64);
    assert_eq!(r.snd.rawsamples[7].right, -2000 * 64);
    // 8 bit mono, 44 kHz -> every other sample
    r.com.cvars.set("s_volume", "1");
    r.snd.raw_samples(4, 44100, 1, 1, &[128, 0, 255, 0], 1.0);
    assert_eq!(r.snd.rawend, 10);
    assert_eq!(r.snd.rawsamples[8].left, 0);
    assert_eq!(r.snd.rawsamples[9].left, 127 * 256 * 256);

    // the raw samples are what's painted (up to s_rawend)
    r.snd.clear_sound_buffer();
    r.snd.reset_raw_end();
    let start = r.snd.soundtime;
    let n = 3000;
    let data: Vec<u8> = (0..n).flat_map(|i| [(i as i16), -(i as i16)]).flat_map(|s| s.to_ne_bytes()).collect();
    // painting starts at the pre-step ahead of the play position
    r.snd.raw_samples(n, 22050, 2, 2, &data, 1.0);
    assert_eq!(r.snd.rawend, start + n);
    r.snd.update();
    let out = stereo(&r.buf.borrow());
    let t = 1500usize;
    assert_eq!(out[t], (t as i16, -(t as i16)));
    // ring of MAX_RAW_SAMPLES
    assert_eq!(MAX_RAW_SAMPLES, 16384);
}

#[test]
fn soundtime_wraps() {
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10]))], 1 << 12);
    // 4096 mono samples = 2048 pairs
    r.pos.set(1000);
    r.snd.get_soundtime();
    assert_eq!(r.snd.soundtime, 500);
    assert_eq!(r.snd.paintedtime, 500 + (0.05f32 * 22050.0) as i32);
    r.pos.set(4000);
    r.snd.get_soundtime();
    assert_eq!(r.snd.soundtime, 2000);
    // wrapped
    r.pos.set(100);
    r.snd.get_soundtime();
    assert_eq!(r.snd.soundtime, 2048 + 50);
    r.pos.set(10);
    r.snd.get_soundtime();
    assert_eq!(r.snd.soundtime, 2 * 2048 + 5);

    // a full update mixes no more than the whole buffer and wraps the
    // ring position
    r.pos.set(4000);
    r.snd.update();
    assert!(r.snd.paintedtime - r.snd.soundtime <= 2048);
}

#[test]
fn soundtime_chops_at_32_bits() {
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10]))], 1 << 12);
    r.pos.set(1000);
    r.snd.get_soundtime();
    r.snd.paintedtime = 0x4000_0001;
    r.pos.set(10);
    r.snd.get_soundtime();
    // buffers reset; soundtime restarts near zero
    assert_eq!(r.snd.soundtime, 5);
}

#[test]
fn background_music_streams_and_loops() {
    // a short stereo 22k track
    let frames = 5000;
    let data: Vec<u8> = (0..frames).flat_map(|i| [(i % 1000) as i16, -((i % 1000) as i16)]).flat_map(|s| s.to_le_bytes()).collect();
    let track = mem::tests::make_wav(22050, 2, 2, &data);
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10])), ("music/t.wav", track)], 1 << 14);
    r.com.cvars.set("s_volume", "1");
    r.com.cvars.set("s_musicvolume", "1");
    r.snd.start_background_track(&mut r.com, "music/t", "");
    assert!(r.snd.background.is_some());
    assert_eq!(r.snd.background_loop, "music/t");
    r.snd.update();
    // the raw buffer is filled a whole MAX_RAW_SAMPLES ahead, looping
    assert!(r.snd.rawend >= r.snd.soundtime + MAX_RAW_SAMPLES as i32);
    assert_eq!(r.snd.rawsamples[1].left, 256);
    assert_eq!(r.snd.rawsamples[frames as usize + 1].left, 256);
    assert_eq!(r.snd.rawsamples[1].right, -256);
    // the music is in the mix
    let out = stereo(&r.buf.borrow());
    assert_eq!(out[1200], (200, -200));

    r.com.tokenize("s_info");
    assert!(r.snd.execute_command(&mut r.com, "s_info").unwrap());
    r.snd.stop_background_track();
    assert!(r.snd.background.is_none());
    assert_eq!(r.snd.rawend, 0);
    // missing file
    r.snd.start_background_track(&mut r.com, "music/none", "music/none");
    assert!(r.snd.background.is_none());
    // music command: once
    r.com.tokenize("music music/t");
    r.snd.execute_command(&mut r.com, "music").unwrap();
    assert!(r.snd.background.is_some());
    assert!(r.snd.background_loop.is_empty());
}

#[test]
fn paging_out_and_reload() {
    let big: Vec<i16> = vec![5; 1024 * 1000];
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10])), ("sound/a.wav", wav16(&big)), ("sound/b.wav", wav16(&big))], 1 << 14);
    // 1 meg = 1536 chunks: a and b (1000 chunks each) don't both fit
    r.com.cvars.set("com_soundMegs", "1");
    r.snd.s_shutdown(&mut r.com);
    r.snd.s_init(&mut r.com);
    r.snd.begin_registration(&mut r.com).unwrap();
    assert_eq!(r.snd.mem.total_chunks, 1536);
    r.snd.fake_time = Some(2000);
    let a = r.snd.register_sound(&mut r.com, "sound/a.wav", false).unwrap() as usize;
    r.snd.fake_time = Some(3000);
    let b = r.snd.register_sound(&mut r.com, "sound/b.wav", false).unwrap() as usize;
    assert!(!r.snd.known_sfx[a].in_memory);
    assert!(r.snd.known_sfx[a].sound_data.is_empty());
    assert!(r.snd.known_sfx[b].in_memory);
    // playing a pages it back in (and b out)
    r.snd.fake_time = Some(4000);
    listen(&mut r.snd, 0);
    r.snd.start_sound(&mut r.com, None, 1, 0, a as i32).unwrap();
    assert!(r.snd.known_sfx[a].in_memory);
    assert_eq!(r.snd.known_sfx[a].sound_data.len(), 1000);
    assert!(!r.snd.known_sfx[b].in_memory);
}

#[test]
fn adpcm_sound_mixes() {
    // force the ADPCM path through load_sound and the ADPCM painter
    let samples: Vec<i16> = (0..9000).map(|i| ((i as f64 * 0.03).sin() * 9000.0) as i16).collect();
    let mut r = rig(&[("sound/feedback/hit.wav", wav16(&[1; 10])), ("sound/c.wav", wav16(&samples))], 1 << 16);
    let i = r.snd.register_sound(&mut r.com, "sound/c.wav", false).unwrap() as usize;
    r.snd.known_sfx[i].sound_compressed = true;
    assert!(r.snd.load_sound(&mut r.com, i));
    assert_eq!(r.snd.known_sfx[i].sound_compression_method, 1);
    assert_eq!(r.snd.known_sfx[i].sound_data.len(), 3);
    listen(&mut r.snd, 0);
    r.snd.start_local_sound(&mut r.com, i as i32, 0).unwrap();
    for step in 0..40 {
        r.pos.set(step * 600);
        r.snd.update();
    }
    let out = stereo(&r.buf.borrow());
    let start = (0.05f32 * 22050.0) as usize;
    let snd_vol = (0.8f32 * 255.0) as i32;
    // close to the 16-bit mix
    for k in [100usize, 4095, 4096, 5000, 8999] {
        let want = (i32::from(samples[k]) * 127 * snd_vol) >> 16;
        assert!((i32::from(out[start + k].0) - want).abs() < 300, "k {k}: {} vs {want}", out[start + k].0);
    }
}

/// `build/` of the C tree, if present.
fn retail_base() -> Option<PathBuf> {
    let build = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    build.join("baseq3/pak0.pk3").is_file().then_some(build)
}

#[test]
fn retail_wavs() {
    let Some(base) = retail_base() else { return };
    let mut com = common_at(&base);
    for name in [
        "sound/weapons/rocket/rocklf1a.wav",
        "sound/feedback/hit.wav",
        "sound/feedback/excellent.wav",
        "sound/feedback/impressive.wav",
        "sound/feedback/fight.wav",
    ] {
        let Some(data) = com.fs.read_file(name) else { panic!("{name} missing") };
        let info = mem::get_wavinfo(name, &data);
        assert_eq!(info.format, 1, "{name}");
        assert_eq!(info.channels, 1, "{name}");
        assert!(info.width == 1 || info.width == 2, "{name}");
        assert!([11025, 22050, 44100].contains(&info.rate), "{name}: {}", info.rate);
        assert!(info.samples > 100, "{name}");
        assert!(info.dataofs as usize + (info.samples * info.width) as usize <= data.len(), "{name}");
    }

    // load them all through the sound system
    let buf = Rc::new(RefCell::new(Vec::new()));
    let pos = Rc::new(Cell::new(0));
    let info = DmaInfo { channels: 2, samples: 1 << 14, submission_chunk: 1, samplebits: 16, speed: 22050 };
    let mut snd = Sound::new(Box::new(TestDevice { info, buf, pos }));
    snd.s_init(&mut com);
    snd.begin_registration(&mut com).unwrap();
    assert!(snd.known_sfx[0].sound_length > 0);
    let h = snd.register_sound(&mut com, "sound/weapons/rocket/rocklf1a.wav", false).unwrap();
    assert!(h > 0);
    let sfx = &snd.known_sfx[h as usize];
    let raw = com.fs.read_file("sound/weapons/rocket/rocklf1a.wav").unwrap();
    let info = mem::get_wavinfo("", &raw);
    assert_eq!(sfx.sound_length, (info.samples as f32 / (info.rate as f32 / 22050.0)) as i32);
    // the first samples are the file's (22 kHz 16 bit: unchanged)
    if info.rate == 22050 && info.width == 2 {
        let o = info.dataofs as usize;
        for k in 0..10 {
            assert_eq!(sfx.sound_data[0].snd_chunk[k], i16::from_le_bytes([raw[o + 2 * k], raw[o + 2 * k + 1]]));
        }
    }
    snd.s_shutdown(&mut com);
}

/// An OpenArena music track decodes to 16-bit PCM (skips without the
/// OpenArena data next to the repository).
#[test]
fn ogg_music_decodes() {
    let pak = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../OpenArena/baseoa/pak6-patch088.pk3");
    let Ok(zip) = q3_common::fs::pk3::ZipArchive::open(&pak) else { return };
    let Some(entry) = zip.find("music/OA02.ogg") else { return };
    let data = zip.read(entry).unwrap();
    let (info, pcm) = crate::ogg::decode(&data).expect("valid Ogg Vorbis");
    assert_eq!((info.format, info.width, info.dataofs), (mem::WAV_FORMAT_PCM, 2, 0));
    assert!(info.channels == 1 || info.channels == 2);
    assert!(info.rate >= 22050);
    assert_eq!(pcm.len(), (info.samples * info.width) as usize);
    // more than ten seconds of sound, not silence
    assert!(info.samples / info.channels > 10 * info.rate);
    assert!(pcm.chunks(2).any(|s| i16::from_le_bytes([s[0], s[1]]).abs() > 1000));
    assert!(crate::ogg::decode(b"not ogg").is_none());
}
