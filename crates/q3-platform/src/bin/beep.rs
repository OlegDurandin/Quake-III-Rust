//! Smoke test of the sound output device: opens [`CpalDevice`] through the
//! `SoundDevice` trait and plays a 440 Hz tone the way the mixer does
//! (`S_GetSoundtime` / `S_Update_`): it reads the play position, counts
//! ring buffer wraps to get the sound time, and paints a little ahead of
//! it each "frame".
//!
//! Usage: `beep [seconds] [khz]` (default 1.5 s at 22 kHz).

use std::time::{Duration, Instant};

use q3_platform::CpalDevice;
use q3_sound::SoundDevice;

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: f64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(1.5);
    let khz: i32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(22);

    let mut device: Box<dyn SoundDevice> = Box::new(CpalDevice::new());
    let Some(dma) = device.init(khz) else {
        eprintln!("beep: no sound device");
        std::process::exit(1);
    };
    println!("DmaInfo: {dma:?}");

    let channels = dma.channels as usize;
    let full = (dma.samples / dma.channels) as i64; // frames in the ring
    let mixahead = (dma.speed as f64 * 0.1) as i64; // s_mixahead 0.1
    let (mut buffers, mut old_pos, mut painted) = (0i64, 0i32, 0i64);
    let mut positions = Vec::new();

    let start = Instant::now();
    let mut last_poll = start;
    while start.elapsed().as_secs_f64() < seconds {
        // S_GetSoundtime: the position only goes backwards on a wrap
        let pos = device.get_dma_pos();
        last_poll = Instant::now();
        if pos < old_pos {
            buffers += 1;
        }
        old_pos = pos;
        let sound_time = buffers * full + (pos as i64 / channels as i64);
        if painted < sound_time {
            painted = sound_time; // the mixer fell behind
        }
        positions.push(pos);

        // S_Update_: paint up to sound_time + mixahead
        let end = sound_time + mixahead;
        device.paint(&mut |buf: &mut [u8]| {
            for t in painted..end {
                let phase = t as f64 * 440.0 * std::f64::consts::TAU / dma.speed as f64;
                let s = ((phase.sin() * 8000.0) as i16).to_ne_bytes();
                let frame = (t % full) as usize * channels;
                for c in 0..channels {
                    buf[(frame + c) * 2..(frame + c) * 2 + 2].copy_from_slice(&s);
                }
            }
        });
        painted = painted.max(end);
        std::thread::sleep(Duration::from_millis(16));
    }
    // fade out: silence the whole ring before closing
    device.paint(&mut |buf: &mut [u8]| buf.fill(0));
    std::thread::sleep(Duration::from_millis(50));
    device.shutdown();

    let elapsed = (last_poll - start).as_secs_f64();
    let played = buffers * full + (old_pos as i64 / channels as i64);
    println!("frames: {} polls, wraps {buffers}, positions {:?} .. {:?}", positions.len(), &positions[..positions.len().min(8)], &positions[positions.len().saturating_sub(4)..]);
    println!(
        "played {played} frames in {elapsed:.2} s = {:.0} Hz (dma.speed {}), painted up to {painted}",
        played as f64 / elapsed,
        dma.speed
    );
}
