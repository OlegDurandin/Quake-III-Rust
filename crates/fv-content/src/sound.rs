//! Ferrovane's sounds and music (GAME.md, stage 5, step 6), synthesized
//! here from oscillators, noise, filters and envelopes: no recording and
//! no sample is taken from anywhere. Every file the engine asks for under
//! `sound/` gets one of ours; the announcer speaks in a foundry's signals
//! (horns, bells, pips), not in words. The two music tracks are our own
//! compositions, rendered note by note.
//!
//! Files are 16-bit mono WAV at [`RATE`] Hz, which `S_LoadSound` takes as
//! they are. Looping sounds (a weapon's hum, the music) are cross-faded
//! end into start, so they loop without a click.

use std::f32::consts::{PI, TAU};

/// The sample rate of every file.
pub const RATE: f32 = 22050.0;

fn samples(secs: f32) -> usize {
    (secs * RATE).round().max(0.0) as usize
}

/// A note's frequency (MIDI number, A4 = 69).
fn midi(n: f32) -> f32 {
    440.0 * 2f32.powf((n - 69.0) / 12.0)
}

/// A small xorshift: the same noise on every run.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Rng {
        Rng(seed.wrapping_mul(2_654_435_761).max(1))
    }
    /// In [-1, 1].
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
    /// In [0, 1].
    fn u(&mut self) -> f32 {
        self.f() * 0.5 + 0.5
    }
}

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Saw,
    Square,
    Tri,
}

fn osc(w: Wave, phase: f32) -> f32 {
    let p = phase.fract();
    match w {
        Wave::Sine => (p * TAU).sin(),
        Wave::Saw => 2.0 * p - 1.0,
        Wave::Square => {
            if p < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        Wave::Tri => 1.0 - 4.0 * (p - 0.5).abs(),
    }
}

/// An exponential decay with time constant `tau` seconds.
fn decay(tau: f32) -> impl Fn(f32) -> f32 + Copy {
    move |t| (-t / tau).exp()
}

/// A linear attack of `a` seconds, then an exponential decay.
fn ad(a: f32, tau: f32) -> impl Fn(f32) -> f32 + Copy {
    move |t| if t < a { t / a } else { (-(t - a) / tau).exp() }
}

/// A tone gliding exponentially from `f0` to `f1` Hz over `len` seconds.
fn tone(len: f32, f0: f32, f1: f32, w: Wave, env: impl Fn(f32) -> f32) -> Vec<f32> {
    let n = samples(len);
    let mut phase = 0.0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / RATE;
            let f = f0 * (f1 / f0).powf(t / len);
            phase += f / RATE;
            osc(w, phase) * env(t)
        })
        .collect()
}

/// Several detuned voices of one tone, for thickness.
fn chorus(len: f32, f: f32, w: Wave, detune: f32, voices: usize, env: impl Fn(f32) -> f32 + Copy) -> Vec<f32> {
    let mut out = vec![0.0; samples(len)];
    for v in 0..voices {
        let d = 1.0 + detune * (v as f32 - (voices as f32 - 1.0) * 0.5);
        mix(&mut out, &tone(len, f * d, f * d, w, env), 0.0, 1.0 / voices as f32);
    }
    out
}

/// White noise under an envelope.
fn noise(len: f32, seed: u32, env: impl Fn(f32) -> f32) -> Vec<f32> {
    let mut r = Rng::new(seed);
    (0..samples(len)).map(|i| r.f() * env(i as f32 / RATE)).collect()
}

/// Partials (frequency, amplitude, decay) of something struck: a bell, an
/// anvil, a plate.
fn ring(len: f32, partials: &[(f32, f32, f32)]) -> Vec<f32> {
    let mut out = vec![0.0; samples(len)];
    for &(f, a, tau) in partials {
        mix(&mut out, &tone(len, f, f, Wave::Sine, decay(tau)), 0.0, a);
    }
    out
}

/// A struck metal body of fundamental `f`: inharmonic partials.
fn clang(len: f32, f: f32, tau: f32) -> Vec<f32> {
    ring(len, &[(f, 1.0, tau), (f * 2.76, 0.6, tau * 0.6), (f * 5.40, 0.4, tau * 0.4), (f * 8.93, 0.25, tau * 0.25)])
}

#[derive(Clone, Copy)]
enum Pass {
    Low,
    Band,
    High,
}

/// A state-variable filter (Simper's trapezoidal form, stable at every
/// setting), its cutoff a function of time.
fn filter(x: &mut [f32], pass: Pass, cutoff: impl Fn(f32) -> f32, q: f32) {
    let (mut ic1, mut ic2) = (0.0f32, 0.0f32);
    let k = 1.0 / q;
    for (i, s) in x.iter_mut().enumerate() {
        let fc = cutoff(i as f32 / RATE).clamp(10.0, RATE * 0.49);
        let g = (PI * fc / RATE).tan();
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = *s - ic2;
        let v1 = a1 * ic1 + a2 * v3;
        let v2 = ic2 + a2 * ic1 + a3 * v3;
        ic1 = 2.0 * v1 - ic1;
        ic2 = 2.0 * v2 - ic2;
        *s = match pass {
            Pass::Low => v2,
            Pass::Band => v1,
            Pass::High => *s - k * v1 - v2,
        };
    }
}

fn lp(mut x: Vec<f32>, fc: f32) -> Vec<f32> {
    filter(&mut x, Pass::Low, |_| fc, 0.707);
    x
}
fn hp(mut x: Vec<f32>, fc: f32) -> Vec<f32> {
    filter(&mut x, Pass::High, |_| fc, 0.707);
    x
}
fn bp(mut x: Vec<f32>, fc: f32, q: f32) -> Vec<f32> {
    filter(&mut x, Pass::Band, |_| fc, q);
    x
}
/// A low pass sweeping exponentially from `f0` to `f1` over `len` seconds.
fn sweep(mut x: Vec<f32>, f0: f32, f1: f32, len: f32, q: f32) -> Vec<f32> {
    filter(&mut x, Pass::Low, |t| f0 * (f1 / f0).powf((t / len).min(1.0)), q);
    x
}

/// Adds `src` into `dst` at `at` seconds, growing `dst` if needed.
fn mix(dst: &mut Vec<f32>, src: &[f32], at: f32, gain: f32) {
    let o = samples(at);
    if dst.len() < o + src.len() {
        dst.resize(o + src.len(), 0.0);
    }
    for (d, s) in dst[o..].iter_mut().zip(src) {
        *d += s * gain;
    }
}

/// Soft saturation.
fn drive(x: Vec<f32>, k: f32) -> Vec<f32> {
    let n = k.tanh();
    x.into_iter().map(|s| (s * k).tanh() / n).collect()
}

/// Multiplies by a function of time.
fn shape(x: Vec<f32>, env: impl Fn(f32) -> f32) -> Vec<f32> {
    x.into_iter().enumerate().map(|(i, s)| s * env(i as f32 / RATE)).collect()
}

/// A Schroeder reverb (four damped combs, two all-passes): returns the wet
/// signal with `tail` seconds added.
fn reverb(x: &[f32], size: f32, damp: f32, tail: f32) -> Vec<f32> {
    let n = x.len() + samples(tail);
    let mut wet = vec![0.0f32; n];
    for (k, &d) in [1116usize, 1188, 1277, 1356, 1422, 1491].iter().enumerate() {
        let d = d / 2 + k * 7;
        let mut buf = vec![0.0f32; d];
        let (mut p, mut lpf) = (0usize, 0.0f32);
        for (i, w) in wet.iter_mut().enumerate() {
            let input = x.get(i).copied().unwrap_or(0.0);
            let out = buf[p];
            lpf = out * (1.0 - damp) + lpf * damp;
            buf[p] = input + lpf * size;
            p = (p + 1) % d;
            *w += out / 6.0;
        }
    }
    for d in [278usize, 220] {
        let mut buf = vec![0.0f32; d];
        let mut p = 0;
        for w in wet.iter_mut() {
            let b = buf[p];
            let out = -*w + b;
            buf[p] = *w + b * 0.5;
            p = (p + 1) % d;
            *w = out;
        }
    }
    wet
}

/// Dry plus `amount` of reverb.
fn room(x: Vec<f32>, amount: f32, size: f32, tail: f32) -> Vec<f32> {
    let mut wet = reverb(&x, size, 0.35, tail);
    for (w, d) in wet.iter_mut().zip(&x) {
        *w = *w * amount + d;
    }
    for w in wet[x.len()..].iter_mut() {
        *w *= amount;
    }
    wet
}

/// Folds what runs past `len` seconds back onto the start, cross-fading
/// the seam: the result loops without a click.
fn looped(mut x: Vec<f32>, len: f32) -> Vec<f32> {
    let n = samples(len);
    x.resize(x.len().max(n), 0.0);
    let tail = x.split_off(n);
    for (i, t) in tail.iter().enumerate() {
        x[i % n] += t;
    }
    x
}

/// Cross-fades the last `fade` seconds of a sustained sound into its start
/// and drops them: a seamless loop of `len - fade` seconds.
fn seamless(mut x: Vec<f32>, fade: f32) -> Vec<f32> {
    let f = samples(fade).min(x.len() / 2);
    let n = x.len() - f;
    for i in 0..f {
        let a = i as f32 / f as f32;
        x[i] = x[i] * a + x[n + i] * (1.0 - a);
    }
    x.truncate(n);
    x
}

/// Scales to a peak of `peak`, with 2 ms fades so nothing clicks (unless
/// `looping`).
fn finish(mut x: Vec<f32>, peak: f32, looping: bool) -> Vec<f32> {
    let m = x.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if m > 0.0 {
        let g = peak / m;
        x.iter_mut().for_each(|s| *s *= g);
    }
    if !looping {
        let f = samples(0.002).min(x.len() / 2);
        let n = x.len();
        for i in 0..f {
            let a = i as f32 / f as f32;
            x[i] *= a;
            x[n - 1 - i] *= a;
        }
    }
    x
}

/// A 16-bit mono WAV file.
pub fn wav(x: &[f32]) -> Vec<u8> {
    wav_channels(x, 1)
}

/// A 16-bit stereo WAV file of a mono signal, as the music streamer
/// expects (`S_OpenBackgroundStream`: 22 kHz stereo).
pub fn wav_stereo(x: &[f32]) -> Vec<u8> {
    wav_channels(x, 2)
}

fn wav_channels(x: &[f32], channels: u16) -> Vec<u8> {
    let c = u32::from(channels);
    let data = x.len() as u32 * 2 * c;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&channels.to_le_bytes());
    w.extend_from_slice(&(RATE as u32).to_le_bytes());
    w.extend_from_slice(&(RATE as u32 * 2 * c).to_le_bytes());
    w.extend_from_slice(&(2 * channels).to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for s in x {
        let v = ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes();
        for _ in 0..channels {
            w.extend_from_slice(&v);
        }
    }
    w
}

// ---------------------------------------------------------------------
// The weapons (cgame `register_fv_weapon` names them)
// ---------------------------------------------------------------------

/// A low body thump: a sine dropping in pitch.
fn thump(len: f32, f0: f32, f1: f32, tau: f32) -> Vec<f32> {
    tone(len, f0, f1, Wave::Sine, ad(0.002, tau))
}

/// The Rivet Punch's motor while the trigger is held: a pneumatic hiss over
/// a rattling piston (loops).
fn punch_hiss() -> Vec<f32> {
    let len = 1.2;
    let hiss = bp(noise(len, 11, |_| 1.0), 2600.0, 0.8);
    let piston = shape(lp(tone(len, 55.0, 55.0, Wave::Saw, |_| 1.0), 400.0), |t| 0.6 + 0.4 * (t * TAU * 20.0).sin());
    let mut x = shape(hiss, |t| 0.55 + 0.25 * (t * TAU * 20.0).sin());
    mix(&mut x, &piston, 0.0, 0.8);
    finish(seamless(x, 0.2), 0.45, true)
}

/// The Rivet Punch striking: a hard thump and a clank of the die.
fn punch_hit() -> Vec<f32> {
    let mut x = thump(0.35, 130.0, 45.0, 0.08);
    mix(&mut x, &clang(0.4, 520.0, 0.09), 0.0, 0.45);
    mix(&mut x, &hp(noise(0.05, 12, decay(0.012)), 1500.0), 0.0, 0.7);
    mix(&mut x, &bp(noise(0.25, 13, ad(0.03, 0.05)), 2200.0, 1.0), 0.04, 0.25);
    finish(drive(x, 2.0), 0.95, false)
}

/// A Pulse Carbine shot: a snapped electric pulse over a short thump.
fn carbine(v: u32) -> Vec<f32> {
    let p = [1.0, 0.94, 1.07][v as usize];
    let mut zap = tone(0.09, 1400.0 * p, 260.0 * p, Wave::Square, decay(0.025));
    zap = lp(zap, 3200.0);
    let mut x = thump(0.16, 180.0 * p, 60.0, 0.035);
    mix(&mut x, &zap, 0.0, 0.5);
    mix(&mut x, &hp(noise(0.06, 20 + v, decay(0.01)), 2500.0), 0.0, 0.8);
    mix(&mut x, &bp(noise(0.2, 30 + v, decay(0.05)), 900.0 * p, 2.0), 0.005, 0.35);
    finish(room(drive(x, 2.5), 0.12, 0.6, 0.25), 0.9, false)
}

/// The Scatter Coil: a deep discharge, a falling zap and a long boom.
fn scatter() -> Vec<f32> {
    let mut x = thump(0.6, 110.0, 32.0, 0.14);
    mix(&mut x, &sweep(noise(0.7, 40, ad(0.002, 0.11)), 7000.0, 250.0, 0.4, 0.9), 0.0, 1.2);
    mix(&mut x, &lp(tone(0.25, 1800.0, 140.0, Wave::Saw, decay(0.06)), 2600.0), 0.0, 0.35);
    mix(&mut x, &bp(noise(0.5, 41, ad(0.04, 0.12)), 400.0, 1.5), 0.05, 0.4);
    finish(room(drive(x, 3.0), 0.2, 0.7, 0.5), 0.98, false)
}

/// The Slag Lobber: a heavy, wet thunk and a hiss of the hot glob.
fn slag_lob() -> Vec<f32> {
    let wobble = |t: f32| 1.0 + 0.12 * (t * TAU * 28.0).sin();
    let mut x = shape(tone(0.4, 210.0, 60.0, Wave::Sine, ad(0.004, 0.09)), wobble);
    mix(&mut x, &sweep(noise(0.3, 50, ad(0.002, 0.05)), 3000.0, 300.0, 0.2, 1.2), 0.0, 0.8);
    mix(&mut x, &hp(noise(0.6, 51, ad(0.05, 0.2)), 3500.0), 0.04, 0.18);
    mix(&mut x, &clang(0.2, 310.0, 0.05), 0.0, 0.2);
    finish(room(drive(x, 2.0), 0.15, 0.6, 0.3), 0.9, false)
}

/// Crackle: noise gated into random sparks.
fn crackle(len: f32, seed: u32, density: f32) -> Vec<f32> {
    let mut r = Rng::new(seed);
    let mut gate = 0.0f32;
    let raw = noise(len, seed + 1, |_| 1.0);
    raw.into_iter()
        .map(|s| {
            if r.u() < density / RATE {
                gate = 1.0;
            }
            gate *= 0.995;
            s * gate
        })
        .collect()
}

/// The Arc Welder ready: a low transformer hum (loops).
fn arc_idle() -> Vec<f32> {
    let len = 1.2;
    let mut x = tone(len, 100.0, 100.0, Wave::Sine, |_| 0.7);
    mix(&mut x, &tone(len, 200.0, 200.0, Wave::Sine, |_| 0.3), 0.0, 1.0);
    mix(&mut x, &lp(tone(len, 300.0, 300.0, Wave::Saw, |_| 0.15), 900.0), 0.0, 1.0);
    mix(&mut x, &hp(crackle(len, 60, 6.0), 3000.0), 0.0, 0.15);
    finish(seamless(x, 0.2), 0.22, true)
}

/// The Arc Welder firing: a harsh, crackling buzz (loops).
fn arc_buzz() -> Vec<f32> {
    let len = 1.2;
    let mut x = lp(tone(len, 100.0, 100.0, Wave::Saw, |_| 1.0), 2400.0);
    mix(&mut x, &tone(len, 150.0, 150.0, Wave::Square, |_| 0.3), 0.0, 1.0);
    mix(&mut x, &bp(crackle(len, 61, 40.0), 3000.0, 0.7), 0.0, 1.4);
    mix(&mut x, &hp(noise(len, 62, |t| 0.3 + 0.2 * (t * TAU * 50.0).sin().abs()), 4000.0), 0.0, 0.4);
    finish(seamless(drive(x, 3.0), 0.2), 0.4, true)
}

/// The Arc Welder striking its arc.
fn arc_strike() -> Vec<f32> {
    let mut x = hp(noise(0.12, 63, decay(0.02)), 2000.0);
    mix(&mut x, &lp(tone(0.15, 2500.0, 200.0, Wave::Saw, decay(0.04)), 4000.0), 0.0, 0.5);
    mix(&mut x, &bp(crackle(0.25, 64, 80.0), 2500.0, 0.8), 0.02, 0.8);
    finish(drive(x, 2.0), 0.8, false)
}

/// The arc sizzling on a surface.
fn arc_hit(v: u32) -> Vec<f32> {
    let mut x = bp(crackle(0.3, 70 + v, 60.0), 2000.0 + 600.0 * v as f32, 0.9);
    x = shape(x, decay(0.12));
    mix(&mut x, &hp(noise(0.2, 75 + v, decay(0.05)), 5000.0), 0.0, 0.3);
    finish(x, 0.5, false)
}

/// The Coil Lance ready: a high, thin whine with a slow beat (loops).
fn lance_idle() -> Vec<f32> {
    let len = 2.0;
    let mut x = tone(len, 2200.0, 2200.0, Wave::Sine, |t| 0.6 + 0.4 * (t * TAU * 1.5).sin());
    mix(&mut x, &tone(len, 1103.0, 1103.0, Wave::Sine, |_| 0.4), 0.0, 1.0);
    mix(&mut x, &tone(len, 55.0, 55.0, Wave::Sine, |_| 0.5), 0.0, 1.0);
    finish(seamless(x, 0.5), 0.12, true)
}

/// The Coil Lance: a hard crack, a ringing barrel, and the coils winding
/// back up over the reload.
fn lance_fire() -> Vec<f32> {
    let mut x = hp(noise(0.03, 80, decay(0.006)), 1000.0);
    mix(&mut x, &tone(0.5, 3200.0, 70.0, Wave::Sine, decay(0.08)), 0.0, 0.8);
    mix(&mut x, &thump(0.5, 90.0, 35.0, 0.12), 0.0, 0.9);
    mix(&mut x, &sweep(noise(0.6, 81, ad(0.002, 0.1)), 9000.0, 400.0, 0.3, 0.8), 0.0, 0.6);
    mix(&mut x, &clang(1.4, 880.0, 0.35), 0.0, 0.12);
    let wind = tone(1.2, 300.0, 2200.0, Wave::Sine, |t| (t / 1.2).min(1.0) * (1.0 - (t / 1.2).powi(6)));
    mix(&mut x, &wind, 0.25, 0.12);
    finish(room(drive(x, 2.5), 0.25, 0.75, 0.6), 1.0, false)
}

/// The slag glob bursting (the cgame's rocket explosion slot).
fn explosion(seed: u32) -> Vec<f32> {
    let mut x = thump(1.0, 80.0, 25.0, 0.25);
    mix(&mut x, &sweep(noise(1.4, seed, ad(0.003, 0.3)), 5000.0, 150.0, 0.9, 0.8), 0.0, 1.4);
    mix(&mut x, &hp(crackle(1.0, seed + 1, 30.0), 2500.0), 0.1, 0.3);
    finish(room(drive(x, 3.0), 0.3, 0.8, 1.0), 1.0, false)
}

/// A slug striking (the plasma explosion slot): a snap and a ring.
fn slug_hit() -> Vec<f32> {
    let mut x = hp(noise(0.05, 90, decay(0.01)), 1500.0);
    mix(&mut x, &clang(0.6, 1200.0, 0.12), 0.0, 0.4);
    mix(&mut x, &thump(0.25, 150.0, 60.0, 0.05), 0.0, 0.6);
    finish(room(x, 0.2, 0.6, 0.4), 0.95, false)
}

/// A pulse striking metal (ricochets).
fn ricochet(v: u32) -> Vec<f32> {
    let f = [2400.0, 3100.0, 1900.0][v as usize];
    let mut x = hp(noise(0.03, 100 + v, decay(0.006)), 2000.0);
    mix(&mut x, &tone(0.18, f, f * 0.8, Wave::Sine, decay(0.04)), 0.0, 0.35);
    finish(x, 0.45, false)
}

/// The slag glob bouncing.
fn glob_bounce(v: u32) -> Vec<f32> {
    let mut x = thump(0.2, 160.0 + 30.0 * v as f32, 70.0, 0.04);
    mix(&mut x, &hp(noise(0.25, 110 + v, ad(0.01, 0.06)), 3000.0), 0.0, 0.3);
    finish(x, 0.55, false)
}

/// A shot passing close by.
fn whizz() -> Vec<f32> {
    let x = sweep(noise(0.25, 120, |t| (t / 0.25 * PI).sin()), 1200.0, 5000.0, 0.25, 3.0);
    finish(x, 0.3, false)
}

/// Switching weapons: two mechanical clicks.
fn change() -> Vec<f32> {
    let mut x = hp(noise(0.02, 130, decay(0.004)), 1800.0);
    mix(&mut x, &clang(0.08, 1400.0, 0.015), 0.0, 0.5);
    mix(&mut x, &hp(noise(0.03, 131, decay(0.006)), 1200.0), 0.09, 0.8);
    mix(&mut x, &clang(0.1, 900.0, 0.02), 0.09, 0.5);
    finish(x, 0.5, false)
}

/// Out of ammo: a dry click.
fn no_ammo() -> Vec<f32> {
    let mut x = hp(noise(0.015, 140, decay(0.003)), 2500.0);
    mix(&mut x, &tone(0.05, 600.0, 400.0, Wave::Square, decay(0.008)), 0.0, 0.2);
    finish(x, 0.5, false)
}

// ---------------------------------------------------------------------
// The drones (sound/player/drone) and other players' sounds
// ---------------------------------------------------------------------

/// A drone hit: a glitching electronic squawk; `level` 0-3 is how hurt.
fn drone_pain(level: u32) -> Vec<f32> {
    let l = level as f32;
    let len = 0.22 + 0.05 * l;
    let f0 = 900.0 - 120.0 * l;
    let mut r = Rng::new(150 + level);
    let steps: Vec<f32> = (0..8).map(|_| f0 * (0.7 + 0.6 * r.u())).collect();
    let n = samples(len);
    let mut phase = 0.0;
    let x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / RATE;
            let f = steps[((t / len) * 8.0) as usize % 8];
            phase += f / RATE;
            osc(Wave::Square, phase) * (-t / (len * 0.6)).exp()
        })
        .collect();
    let mut x = lp(x, 3000.0);
    mix(&mut x, &hp(crackle(len, 160 + level, 50.0 + 20.0 * l), 2000.0), 0.0, 0.4);
    finish(drive(x, 1.5), 0.42, false)
}

/// A drone destroyed: servos winding down, sparks, a clunk.
fn drone_death(v: u32) -> Vec<f32> {
    let len = 1.1 + 0.15 * v as f32;
    let mut x = lp(tone(len, 520.0 - 60.0 * v as f32, 35.0, Wave::Saw, |t| 1.0 - t / len), 1800.0);
    mix(&mut x, &hp(crackle(len, 170 + v, 25.0), 2500.0), 0.0, 0.5);
    mix(&mut x, &clang(0.6, 180.0 + 40.0 * v as f32, 0.12), len - 0.35, 0.6);
    mix(&mut x, &thump(0.4, 100.0, 40.0, 0.08), len - 0.35, 0.8);
    finish(room(drive(x, 2.0), 0.15, 0.6, 0.4), 0.85, false)
}

/// A drone's thrusters kicking it up.
fn drone_jump() -> Vec<f32> {
    let mut x = tone(0.18, 320.0, 760.0, Wave::Tri, ad(0.01, 0.06));
    mix(&mut x, &bp(noise(0.25, 180, ad(0.01, 0.07)), 1800.0, 0.7), 0.0, 0.6);
    finish(x, 0.5, false)
}

/// A drone landing hard.
fn drone_land(seed: u32, heavy: f32) -> Vec<f32> {
    let mut x = thump(0.3, 110.0, 40.0, 0.06 * heavy);
    mix(&mut x, &clang(0.35, 260.0, 0.07), 0.0, 0.4 * heavy);
    mix(&mut x, &hp(noise(0.05, seed, decay(0.01)), 1500.0), 0.0, 0.4);
    finish(x, 0.6 * heavy.min(1.4), false)
}

/// A drone falling into a pit: a falling alarm.
fn drone_falling() -> Vec<f32> {
    let x = tone(1.4, 1100.0, 140.0, Wave::Square, |t| 1.0 - t / 1.4);
    finish(lp(x, 2000.0), 0.6, false)
}

/// A drone's taunt: three bright chirps.
fn drone_taunt() -> Vec<f32> {
    let mut x = Vec::new();
    for (k, &(f0, f1)) in [(700.0, 1300.0), (1300.0, 900.0), (900.0, 1600.0)].iter().enumerate() {
        mix(&mut x, &tone(0.09, f0, f1, Wave::Tri, ad(0.005, 0.04)), k as f32 * 0.11, 1.0);
    }
    finish(x, 0.6, false)
}

/// Gurgling under water.
fn bubbles(len: f32, seed: u32, rate: f32) -> Vec<f32> {
    let mut x = vec![0.0; samples(len)];
    let mut r = Rng::new(seed);
    let mut t = 0.0;
    while t < len - 0.08 {
        let f = 300.0 + 700.0 * r.u();
        mix(&mut x, &tone(0.06, f, f * 1.8, Wave::Sine, decay(0.015)), t, 0.4 + 0.6 * r.u());
        t += (0.5 + r.u()) / rate;
    }
    x
}

/// A splash: entering or leaving liquid.
fn splash(seed: u32, len: f32) -> Vec<f32> {
    let mut x = sweep(noise(len, seed, ad(0.005, len * 0.3)), 6000.0, 600.0, len, 0.8);
    mix(&mut x, &bubbles(len, seed + 1, 25.0), 0.02, 0.4);
    finish(x, 0.55, false)
}

/// A footstep: `kind` picks the surface.
fn footstep(kind: &str, v: u32) -> Vec<f32> {
    let s = 200 + v * 7;
    let p = 1.0 + 0.06 * v as f32 - 0.09;
    let mut x = match kind {
        // a drone's servo foot: a thud, a tick and a short whirr
        "mech" => {
            let mut x = thump(0.15, 120.0 * p, 55.0, 0.03);
            mix(&mut x, &clang(0.12, 640.0 * p, 0.02), 0.0, 0.35);
            mix(&mut x, &lp(tone(0.07, 900.0 * p, 1300.0 * p, Wave::Saw, ad(0.01, 0.025)), 2500.0), 0.03, 0.12);
            x
        }
        // steel plate under a hard foot
        "clank" => {
            let mut x = clang(0.25, 420.0 * p, 0.05);
            mix(&mut x, &thump(0.12, 140.0, 70.0, 0.025), 0.0, 0.8);
            x
        }
        "energy" => {
            let mut x = tone(0.15, 600.0 * p, 1200.0 * p, Wave::Sine, decay(0.03));
            mix(&mut x, &hp(noise(0.05, s, decay(0.01)), 3000.0), 0.0, 0.3);
            x
        }
        "splash" => splash(s, 0.2),
        "flesh" => lp(noise(0.08, s, decay(0.015)), 1200.0 * p),
        // concrete (step) and boots: grit and a thud
        _ => {
            let mut x = bp(noise(0.09, s, decay(0.018)), if kind == "boot" { 1500.0 } else { 2200.0 } * p, 0.8);
            mix(&mut x, &thump(0.1, 110.0 * p, 60.0, 0.02), 0.0, 0.6);
            x
        }
    };
    x = finish(x, 1.0, false);
    x.iter_mut().for_each(|s| *s *= 0.4);
    x
}

/// Scrap flying (the gib sounds): a metal tink, or a burst of them.
fn scrap(seed: u32, burst: bool) -> Vec<f32> {
    let mut r = Rng::new(seed);
    let mut x = Vec::new();
    let n = if burst { 9 } else { 1 };
    for _ in 0..n {
        let at = if burst { r.u() * 0.4 } else { 0.0 };
        mix(&mut x, &clang(0.3, 500.0 + 1200.0 * r.u(), 0.04 + 0.04 * r.u()), at, 0.6);
    }
    if burst {
        mix(&mut x, &explosion(seed + 5)[..samples(0.6)], 0.0, 0.5);
    }
    finish(x, if burst { 0.8 } else { 0.4 }, false)
}

// ---------------------------------------------------------------------
// Items, world, announcer, interface
// ---------------------------------------------------------------------

/// A bell or chime note.
fn chime(f: f32, len: f32) -> Vec<f32> {
    ring(len, &[(f, 1.0, len * 0.35), (f * 2.0, 0.35, len * 0.2), (f * 3.01, 0.2, len * 0.12), (f * 4.2, 0.1, len * 0.08)])
}

/// Notes played one after another (MIDI numbers, seconds apart).
fn motif(notes: &[f32], gap: f32, len: f32, voice: fn(f32, f32) -> Vec<f32>) -> Vec<f32> {
    let mut x = Vec::new();
    for (k, &n) in notes.iter().enumerate() {
        mix(&mut x, &voice(midi(n), len), k as f32 * gap, 1.0);
    }
    x
}

/// A foundry horn: a brassy, filtered stack.
fn horn(f: f32, len: f32) -> Vec<f32> {
    let env = move |t: f32| (t / 0.05).min(1.0) * (1.0 - ((t - len + 0.15) / 0.15).clamp(0.0, 1.0));
    let mut x = chorus(len, f, Wave::Saw, 0.006, 3, env);
    mix(&mut x, &chorus(len, f * 1.5, Wave::Saw, 0.006, 2, env), 0.0, 0.5);
    lp(x, 1600.0)
}

/// A short electronic pip.
fn pip(f: f32, len: f32) -> Vec<f32> {
    lp(tone(len, f, f, Wave::Square, |t| if t < len * 0.8 { 1.0 } else { 0.0 }), 3000.0)
}

/// An announcer cue: a motif, with a little room.
fn cue(x: Vec<f32>) -> Vec<f32> {
    finish(room(x, 0.25, 0.7, 0.6), 0.75, false)
}

/// Picking up plating: a plate clunking home and a latch.
fn plating(heavy: bool) -> Vec<f32> {
    let f = if heavy { 180.0 } else { 300.0 };
    let mut x = clang(0.5, f, 0.1);
    mix(&mut x, &thump(0.25, 140.0, 60.0, 0.05), 0.0, 0.8);
    mix(&mut x, &change(), if heavy { 0.12 } else { 0.08 }, 0.6);
    if heavy {
        mix(&mut x, &motif(&[62.0, 69.0], 0.09, 0.5, chime), 0.15, 0.25);
    }
    finish(x, 0.7, false)
}

/// Picking up coolant: a hiss of gas and a glug.
fn coolant(big: bool) -> Vec<f32> {
    let mut x = bp(noise(0.4, 300, ad(0.01, 0.12)), 4000.0, 0.8);
    mix(&mut x, &bubbles(0.35, 301, 30.0), 0.05, 0.8);
    mix(&mut x, &motif(if big { &[67.0, 74.0, 79.0] } else { &[74.0] }, 0.08, 0.6, chime), 0.0, 0.35);
    finish(x, 0.6, false)
}

/// Picking up ammunition: clicks of a magazine seating.
fn ammo() -> Vec<f32> {
    let mut x = no_ammo();
    mix(&mut x, &change(), 0.05, 1.0);
    finish(x, 0.55, false)
}

/// Picking up a weapon: the action racked.
fn weapon_pickup() -> Vec<f32> {
    let mut x = change();
    mix(&mut x, &clang(0.3, 700.0, 0.05), 0.12, 0.5);
    mix(&mut x, &thump(0.15, 160.0, 80.0, 0.03), 0.12, 0.5);
    mix(&mut x, &hp(noise(0.12, 310, ad(0.03, 0.03)), 2000.0), 0.16, 0.3);
    finish(x, 0.7, false)
}

/// The Overclock: a rising whine and a bright stab.
fn overclock() -> Vec<f32> {
    let mut x = lp(tone(0.6, 200.0, 2400.0, Wave::Saw, |t| (t / 0.6).min(1.0)), 3500.0);
    mix(&mut x, &motif(&[74.0, 78.0, 81.0, 86.0], 0.0, 0.8, horn), 0.55, 0.6);
    finish(room(x, 0.2, 0.7, 0.4), 0.8, false)
}

/// An item coming back: a soft shimmer rising.
fn shimmer(seed: u32, big: bool) -> Vec<f32> {
    let mut x = sweep(noise(0.5, seed, |t| (t / 0.5 * PI).sin()), 800.0, 6000.0, 0.5, 4.0);
    let notes: &[f32] = if big { &[62.0, 69.0, 74.0, 81.0] } else { &[79.0, 86.0] };
    mix(&mut x, &motif(notes, 0.07, 0.7, chime), 0.15, 0.4);
    finish(room(x, 0.3, 0.7, 0.5), if big { 0.7 } else { 0.4 }, false)
}

/// A jump pad's blast of air.
fn jump_pad() -> Vec<f32> {
    let mut x = sweep(noise(0.5, 320, ad(0.01, 0.12)), 400.0, 4000.0, 0.25, 1.2);
    mix(&mut x, &thump(0.3, 70.0, 140.0, 0.08), 0.0, 0.8);
    finish(x, 0.75, false)
}

/// A teleporter: a phasing sweep, up on arrival, down on departure.
fn teleport(up: bool) -> Vec<f32> {
    let (f0, f1) = if up { (200.0, 1600.0) } else { (1600.0, 200.0) };
    let mut x = lp(chorus(0.6, f0, Wave::Saw, 0.01, 3, |t| (t / 0.6 * PI).sin()), 3000.0);
    filter(&mut x, Pass::Band, |t| f0 * (f1 / f0).powf(t / 0.6) * 2.0, 2.0);
    let mut x2 = tone(0.6, f0, f1, Wave::Sine, |t| (t / 0.6 * PI).sin());
    mix(&mut x2, &x, 0.0, 1.5);
    finish(room(x2, 0.3, 0.75, 0.5), 0.7, false)
}

/// A machine starting or stopping (movers): hydraulics.
fn hydraulic(start: bool) -> Vec<f32> {
    let mut x = bp(noise(0.5, 330, ad(0.02, 0.15)), 900.0, 1.0);
    mix(&mut x, &thump(0.3, 90.0, 50.0, 0.07), if start { 0.0 } else { 0.1 }, 0.9);
    mix(&mut x, &clang(0.4, 230.0, 0.08), if start { 0.0 } else { 0.1 }, 0.3);
    finish(x, 0.6, false)
}

/// What every file under `sound/` is made of: (path, samples).
pub fn sounds() -> Vec<(String, Vec<f32>)> {
    let mut out: Vec<(String, Vec<f32>)> = Vec::new();
    let mut add = |path: &str, x: Vec<f32>| out.push((format!("sound/{path}.wav"), x));

    // Ferrovane's weapons
    add("fv/weapons/punch_hiss", punch_hiss());
    add("fv/weapons/punch_hit", punch_hit());
    for v in 0..3 {
        add(&format!("fv/weapons/carbine_{}", v + 1), carbine(v));
        add(&format!("fv/weapons/arc_hit_{}", v + 1), arc_hit(v));
        add(&format!("weapons/machinegun/ric{}", v + 1), ricochet(v));
    }
    add("fv/weapons/scatter", scatter());
    add("fv/weapons/slag_lob", slag_lob());
    add("fv/weapons/arc_idle", arc_idle());
    add("fv/weapons/arc_buzz", arc_buzz());
    add("fv/weapons/arc_strike", arc_strike());
    add("fv/weapons/lance_idle", lance_idle());
    add("fv/weapons/lance_fire", lance_fire());
    // the engine's shared weapon slots
    add("weapons/rocket/rocklx1a", explosion(400));
    add("weapons/plasma/plasmx1a", slug_hit());
    add("weapons/railgun/railgf1a", slug_hit());
    add("weapons/grenade/hgrenb1a", glob_bounce(0));
    add("weapons/grenade/hgrenb2a", glob_bounce(1));
    add("weapons/machinegun/buletby1", whizz());
    add("weapons/change", change());
    add("weapons/noammo", no_ammo());

    // the drones
    let d = |f: &str| format!("player/drone/{f}");
    for (k, f) in ["pain25_1", "pain50_1", "pain75_1", "pain100_1"].iter().enumerate() {
        add(&d(f), drone_pain(k as u32));
    }
    for v in 0..3 {
        add(&d(&format!("death{}", v + 1)), drone_death(v));
    }
    add(&d("jump1"), drone_jump());
    add(&d("fall1"), drone_land(500, 1.6));
    add(&d("falling1"), drone_falling());
    add(&d("taunt"), drone_taunt());
    add(&d("gasp"), finish(tone(0.3, 400.0, 900.0, Wave::Tri, ad(0.02, 0.1)), 0.5, false));
    add(&d("drown"), finish(bubbles(0.8, 501, 30.0), 0.6, false));
    for kind in ["step", "boot", "flesh", "mech", "energy", "splash", "clank"] {
        for v in 0..4 {
            add(&format!("player/footsteps/{kind}{}", v + 1), footstep(kind, v));
        }
    }
    add("player/land1", drone_land(510, 1.0));
    add("player/gibsplt1", scrap(520, true));
    for v in 0..3 {
        add(&format!("player/gibimp{}", v + 1), scrap(530 + v, false));
    }
    add("player/fry", finish(hp(crackle(0.8, 540, 40.0), 2000.0), 0.5, false));
    add("player/talk", finish(motif(&[84.0, 91.0], 0.07, 0.12, pip), 0.35, false));
    add("player/watr_in", splash(550, 0.4));
    add("player/watr_out", splash(551, 0.3));
    add("player/watr_un", finish(lp(bubbles(1.0, 552, 12.0), 1500.0), 0.4, false));
    add("player/gurp1", finish(bubbles(0.5, 553, 20.0), 0.5, false));
    add("player/gurp2", finish(bubbles(0.5, 554, 20.0), 0.5, false));

    // items
    add("fv/items/plating", plating(false));
    add("fv/items/plating_heavy", plating(true));
    add("fv/items/coolant", coolant(false));
    add("fv/items/coolant_reserve", coolant(true));
    add("fv/items/ammo", ammo());
    add("fv/items/weapon", weapon_pickup());
    add("fv/items/overclock", overclock());
    add("items/respawn1", shimmer(600, false));
    add("items/poweruprespawn", shimmer(601, true));
    add("items/wearoff", cue(motif(&[81.0, 74.0, 69.0], 0.12, 0.5, chime)));
    add("items/use_nothing", no_ammo());
    add("items/n_health", coolant(false));
    // the engine's power-up slots, unused by Ferrovane's items but asked for
    add("items/use_medkit", coolant(true));
    add("items/regen", finish(motif(&[74.0], 0.0, 0.4, chime), 0.3, false));
    add("items/protect3", plating(false));
    add("items/flight", finish(seamless(bp(noise(1.2, 620, |_| 1.0), 700.0, 1.0), 0.2), 0.25, true));
    add("items/damage3", finish(motif(&[50.0], 0.0, 0.6, horn), 0.6, false));

    // world
    add("world/jumppad", jump_pad());
    add("world/telein", teleport(true));
    add("world/teleout", teleport(false));
    add("world/electro", finish(hp(crackle(0.6, 610, 50.0), 1800.0), 0.5, false));
    add("movers/doors/dr1_strt", hydraulic(true));
    add("movers/doors/dr1_end", hydraulic(false));
    add("movers/plats/pt1_strt", hydraulic(true));
    add("movers/plats/pt1_end", hydraulic(false));
    add("movers/switches/butn2", change());

    // the announcer: the foundry's signals
    add("feedback/hit", finish(tone(0.045, 1750.0, 1650.0, Wave::Tri, decay(0.015)), 0.4, false));
    add("feedback/prepare", cue(motif(&[50.0, 50.0], 0.55, 0.45, horn)));
    add("feedback/three", cue(pip(midi(76.0), 0.16)));
    add("feedback/two", cue(pip(midi(76.0), 0.16)));
    add("feedback/one", cue(pip(midi(76.0), 0.16)));
    add("feedback/fight", {
        let mut x = horn(midi(50.0), 0.9);
        mix(&mut x, &horn(midi(57.0), 0.9), 0.0, 0.8);
        mix(&mut x, &horn(midi(62.0), 0.9), 0.0, 0.6);
        mix(&mut x, &clang(1.5, 330.0, 0.4), 0.0, 0.5);
        cue(x)
    });
    add("feedback/5_minute", cue(motif(&[74.0, 69.0, 74.0, 69.0, 74.0], 0.22, 0.8, chime)));
    add("feedback/1_minute", cue(motif(&[74.0, 69.0], 0.25, 0.9, chime)));
    add("feedback/sudden_death", cue(motif(&[62.0, 63.0, 62.0, 63.0], 0.25, 0.3, horn)));
    for (k, f) in ["1_frag", "2_frags", "3_frags"].iter().enumerate() {
        let notes = vec![86.0; k + 1];
        add(&format!("feedback/{f}"), cue(motif(&notes, 0.16, 0.5, chime)));
    }
    add("feedback/takenlead", cue(motif(&[62.0, 66.0, 69.0, 74.0], 0.09, 0.7, chime)));
    add("feedback/tiedlead", cue(motif(&[69.0, 69.0], 0.15, 0.6, chime)));
    add("feedback/lostlead", cue(motif(&[74.0, 70.0, 67.0, 62.0], 0.11, 0.7, chime)));
    add("feedback/excellent", cue(motif(&[81.0, 88.0], 0.1, 0.9, chime)));
    add("feedback/impressive", cue(motif(&[88.0, 93.0, 100.0], 0.06, 0.8, chime)));
    add("feedback/humiliation", cue(lp(tone(0.9, 160.0, 70.0, Wave::Saw, |t| 1.0 - t / 0.9), 900.0)));
    add("feedback/denied", cue(motif(&[58.0, 52.0], 0.18, 0.3, horn)));
    add("feedback/assist", cue(motif(&[69.0, 76.0], 0.1, 0.6, chime)));
    add("feedback/defense", cue(motif(&[62.0, 69.0], 0.12, 0.6, chime)));
    add("feedback/voc_holyshit", cue(motif(&[62.0, 69.0, 74.0, 78.0, 81.0], 0.07, 0.9, horn)));
    add("feedback/redleads", cue(motif(&[62.0, 69.0], 0.15, 0.5, horn)));
    add("feedback/blueleads", cue(motif(&[67.0, 74.0], 0.15, 0.5, horn)));
    add("feedback/teamstied", cue(motif(&[65.0, 65.0], 0.15, 0.5, horn)));
    // team play
    for (f, notes) in [
        ("flagcapture_yourteam", &[62.0, 66.0, 69.0, 74.0][..]),
        ("flagcapture_opponent", &[69.0, 65.0, 62.0][..]),
        ("flagreturn_yourteam", &[69.0, 74.0][..]),
        ("flagreturn_opponent", &[74.0, 69.0][..]),
        ("flagtaken_yourteam", &[74.0, 74.0, 81.0][..]),
        ("flagtaken_opponent", &[62.0, 62.0, 57.0][..]),
        ("voc_red_returned", &[62.0, 69.0][..]),
        ("voc_blue_returned", &[67.0, 74.0][..]),
        ("voc_red_scores", &[62.0, 66.0, 69.0][..]),
        ("voc_blue_scores", &[67.0, 71.0, 74.0][..]),
        ("voc_enemy_flag", &[60.0, 57.0][..]),
        ("voc_team_flag", &[69.0, 72.0][..]),
        ("voc_enemy_1flag", &[60.0, 57.0, 60.0][..]),
        ("voc_team_1flag", &[69.0, 72.0, 69.0][..]),
        ("voc_you_flag", &[76.0, 79.0, 83.0][..]),
    ] {
        add(&format!("teamplay/{f}"), cue(motif(notes, 0.12, 0.6, chime)));
    }

    // the menus
    add("fv/ui_move", finish(tone(0.035, 2100.0, 1900.0, Wave::Tri, decay(0.01)), 0.25, false));
    add("fv/ui_select", finish(motif(&[79.0, 86.0], 0.05, 0.12, pip), 0.35, false));
    out
}

// ---------------------------------------------------------------------
// Music
// ---------------------------------------------------------------------

fn kick() -> Vec<f32> {
    let mut x = tone(0.35, 150.0, 42.0, Wave::Sine, ad(0.001, 0.12));
    mix(&mut x, &hp(noise(0.01, 700, decay(0.002)), 1500.0), 0.0, 0.3);
    drive(x, 1.6)
}

fn snare(seed: u32) -> Vec<f32> {
    let mut x = bp(noise(0.25, seed, decay(0.06)), 1900.0, 0.7);
    mix(&mut x, &tone(0.12, 200.0, 170.0, Wave::Tri, decay(0.03)), 0.0, 0.6);
    x
}

fn hat(seed: u32, open: bool) -> Vec<f32> {
    hp(noise(if open { 0.2 } else { 0.05 }, seed, decay(if open { 0.06 } else { 0.012 })), 7000.0)
}

/// A bass note: a filtered, slightly driven saw.
fn bass(n: f32, len: f32) -> Vec<f32> {
    let f = midi(n);
    let mut x = chorus(len, f, Wave::Saw, 0.004, 2, ad(0.003, len * 0.6));
    mix(&mut x, &tone(len, f * 0.5, f * 0.5, Wave::Sine, ad(0.003, len)), 0.0, 0.6);
    filter(&mut x, Pass::Low, |t| 180.0 + 1400.0 * (-t / 0.05).exp(), 1.3);
    drive(x, 1.5)
}

/// A pad chord held for `len` seconds.
fn pad(notes: &[f32], len: f32, bright: f32) -> Vec<f32> {
    let env = move |t: f32| (t / 0.6).min(1.0) * (1.0 - ((t - len + 0.5) / 0.5).clamp(0.0, 1.0));
    let mut x = vec![0.0; samples(len)];
    for &n in notes {
        mix(&mut x, &chorus(len, midi(n), Wave::Saw, 0.007, 3, env), 0.0, 0.3);
    }
    filter(&mut x, Pass::Low, |t| bright * (1.0 + 0.3 * (t * TAU * 0.25).sin()), 0.9);
    x
}

/// A stab of a chord, short.
fn stab(notes: &[f32]) -> Vec<f32> {
    let mut x = Vec::new();
    for &n in notes {
        mix(&mut x, &chorus(0.25, midi(n), Wave::Square, 0.006, 2, ad(0.003, 0.07)), 0.0, 0.25);
    }
    lp(x, 2400.0)
}

/// The Pour Hall's track: 126 bpm, 32 bars in D minor, industrial (the
/// arena's worldspawn `music`).
pub fn arena_track() -> Vec<f32> {
    let beat = 60.0 / 126.0;
    let bar = beat * 4.0;
    let bars = 32;
    let len = bar * bars as f32;
    let mut drums = vec![0.0; samples(len)];
    let mut music = vec![0.0; samples(len)];
    // the progression, a chord a bar: Dm Dm Bb A / Dm Dm Gm A
    let roots = [38.0, 38.0, 34.0, 33.0, 38.0, 38.0, 31.0, 33.0];
    let chords: [&[f32]; 8] = [
        &[62.0, 65.0, 69.0],
        &[62.0, 65.0, 69.0],
        &[58.0, 62.0, 65.0],
        &[57.0, 61.0, 64.0],
        &[62.0, 65.0, 69.0],
        &[60.0, 65.0, 69.0],
        &[58.0, 62.0, 67.0],
        &[57.0, 61.0, 64.0],
    ];
    // the bass's sixteenths: 0 rest, 1 root, 2 octave up, 3 the fifth
    let line = [1, 0, 1, 1, 0, 1, 2, 0, 1, 0, 1, 3, 0, 1, 2, 1];
    let k = kick();
    let mut seed = 710;
    for b in 0..bars {
        let t0 = b as f32 * bar;
        let section = b / 8; // 0 intro, 1-2 full, 3 break
        let c = b % 8;
        let full = section == 1 || section == 2;
        music_pad(&mut music, chords[c], t0, bar, if full { 1400.0 } else { 900.0 });
        for (s, &step) in line.iter().enumerate() {
            let t = t0 + s as f32 * beat / 4.0;
            seed += 1;
            // drums
            if (full || section == 0 && b >= 4) && s % 4 == 0 {
                mix(&mut drums, &k, t, 0.9);
            }
            if section == 3 && s == 0 {
                mix(&mut drums, &k, t, 0.7);
            }
            if full && (s == 4 || s == 12) {
                mix(&mut drums, &snare(seed), t, 0.55);
            }
            if full && b % 4 == 3 && s >= 13 {
                mix(&mut drums, &snare(seed), t, 0.25);
            }
            if section != 3 {
                let open = s % 4 == 2;
                mix(&mut drums, &hat(seed, open), t, if open { 0.18 } else { 0.11 });
            }
            // bass
            if step != 0 && (section != 3 || s % 8 == 0) && (section > 0 || b >= 2) {
                let n = roots[c] + [0.0, 0.0, 12.0, 7.0][step];
                mix(&mut music, &bass(n, beat / 4.0 * 0.95), t, 0.42);
            }
            // stabs on the off-beats in the second half
            if section == 2 && (s == 3 || s == 10) {
                mix(&mut music, &stab(chords[c]), t, 0.4);
            }
        }
        // the anvil, every other bar on the third beat
        if b % 2 == 1 {
            let a = room(clang(1.2, midi(roots[c] + 36.0), 0.3), 0.5, 0.8, 1.0);
            mix(&mut music, &a, t0 + 2.0 * beat, 0.18);
        }
    }
    let mut x = room(music, 0.25, 0.75, 1.5);
    mix(&mut x, &room(drums, 0.08, 0.5, 0.6), 0.0, 1.0);
    finish(looped(x, len), 0.6, true)
}

fn music_pad(music: &mut Vec<f32>, chord: &[f32], t0: f32, bar: f32, bright: f32) {
    mix(music, &pad(chord, bar + 0.4, bright), t0, 0.35);
}

/// The menu theme: 80 bpm, 16 bars, slow and wide; a bell melody over
/// pads and a low drone (`fv-ui` plays it).
pub fn menu_theme() -> Vec<f32> {
    let beat = 60.0 / 80.0;
    let bar = beat * 4.0;
    let bars = 16;
    let len = bar * bars as f32;
    let mut x = vec![0.0; samples(len)];
    let chords: [&[f32]; 4] = [&[50.0, 57.0, 62.0, 65.0], &[46.0, 58.0, 62.0, 65.0], &[43.0, 58.0, 62.0, 67.0], &[45.0, 57.0, 61.0, 64.0]];
    // the bell's tune, a note or a rest (0) each half bar
    let tune = [
        74.0, 0.0, 72.0, 69.0, 70.0, 0.0, 69.0, 65.0, 67.0, 0.0, 70.0, 69.0, 69.0, 0.0, 0.0, 0.0, //
        74.0, 77.0, 76.0, 74.0, 74.0, 0.0, 72.0, 70.0, 70.0, 69.0, 67.0, 0.0, 69.0, 0.0, 0.0, 0.0,
    ];
    for b in 0..bars {
        let t0 = b as f32 * bar;
        let c = chords[b % 4];
        mix(&mut x, &pad(&c[1..], bar + 0.6, 700.0), t0, 0.4);
        mix(&mut x, &lp(tone(bar + 0.3, midi(c[0] - 12.0), midi(c[0] - 12.0), Wave::Saw, |t| (t / 0.3).min(1.0)), 220.0), t0, 0.35);
        // a soft pulse on 1 and 3 from the fifth bar
        if b >= 4 {
            for beat_n in [0.0, 2.0] {
                mix(&mut x, &tone(0.5, 80.0, 40.0, Wave::Sine, ad(0.002, 0.15)), t0 + beat_n * beat, 0.35);
            }
        }
        for half in 0..2 {
            let n = tune[(b * 2 + half) % tune.len()];
            if n > 0.0 && b >= 2 {
                mix(&mut x, &clang(2.5, midi(n), 0.7), t0 + half as f32 * beat * 2.0, 0.09);
                mix(&mut x, &chime(midi(n), 2.0), t0 + half as f32 * beat * 2.0, 0.12);
            }
        }
    }
    finish(looped(room(x, 0.45, 0.85, 3.0), len), 0.55, true)
}

/// The music files: (path, samples).
pub fn music() -> Vec<(&'static str, Vec<f32>)> {
    vec![("music/fv_theme.wav", menu_theme()), ("music/fv_arena.wav", arena_track())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_audible_short_and_in_range() {
        let all = sounds();
        let mut names: Vec<&str> = all.iter().map(|(p, _)| p.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len(), "duplicate paths");
        for (path, x) in &all {
            assert!(!x.is_empty() && x.len() < samples(4.0), "{path}: {} samples", x.len());
            let peak = x.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(peak > 0.05 && peak <= 1.0, "{path}: peak {peak}");
            assert!(x.iter().all(|s| s.is_finite()), "{path}");
        }
    }

    #[test]
    fn the_cgame_weapon_sounds_and_drone_sounds_exist() {
        let all = sounds();
        let has = |p: &str| all.iter().any(|(q, _)| q == p);
        for n in ["punch_hiss", "punch_hit", "carbine_1", "scatter", "slag_lob", "arc_idle", "arc_buzz", "arc_strike", "arc_hit_3", "lance_idle", "lance_fire"] {
            assert!(has(&format!("sound/fv/weapons/{n}.wav")), "{n}");
        }
        // q3-cgame players.rs PLAYER_SOUNDS, for the drone model
        for n in ["death1", "death2", "death3", "jump1", "pain25_1", "pain50_1", "pain75_1", "pain100_1", "falling1", "gasp", "drown", "fall1", "taunt"] {
            assert!(has(&format!("sound/player/drone/{n}.wav")), "{n}");
        }
        assert!(has("sound/player/footsteps/mech4.wav") && has("sound/feedback/hit.wav"));
    }

    #[test]
    fn a_looping_sound_has_no_seam() {
        for x in [punch_hiss(), arc_buzz(), lance_idle()] {
            let (a, b) = (x[0], x[x.len() - 1]);
            assert!((a - b).abs() < 0.25, "jump {a} -> {b}");
        }
    }

    #[test]
    fn wav_header_is_16_bit_mono() {
        let w = wav(&[0.0, 0.5, -0.5]);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u16::from_le_bytes([w[22], w[23]]), 1);
        assert_eq!(u32::from_le_bytes([w[24], w[25], w[26], w[27]]), RATE as u32);
        assert_eq!(u16::from_le_bytes([w[34], w[35]]), 16);
        assert_eq!(w.len(), 44 + 6);
    }
}
