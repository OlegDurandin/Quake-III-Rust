//! Replay an explicit protocol-68 demo with the retail cgame and a clocked DMA ring.
use q3_client::Client;
use q3_common::{
    common::Common,
    cvar::Cvars,
    error::Q3Result,
    fs::{FileSystem, FsConfig},
};
use q3_platform::{Input, PlatformApp, PlatformWindow, SharedWindow};
use q3_sound::{DmaInfo, Sound, SoundDevice};
use std::{cell::RefCell, io::Write, path::PathBuf, rc::Rc};

const RATE: usize = 22_050;
const SAMPLES: usize = 32_768;

struct Ring {
    bytes: Vec<u8>,
    ms: usize,
}

impl Ring {
    fn frames(&self) -> usize {
        self.ms * RATE / 1000
    }

    fn advance(&mut self, out: &mut impl Write) -> std::io::Result<()> {
        let start = self.frames();
        self.ms += 50;
        for i in start..self.frames() {
            let at = i * 4 % self.bytes.len();
            out.write_all(&self.bytes[at..at + 4])?;
        }
        Ok(())
    }
}

struct Device(Rc<RefCell<Ring>>);
impl SoundDevice for Device {
    fn init(&mut self, _: i32) -> Option<DmaInfo> {
        self.0.borrow_mut().bytes.fill(0);
        Some(DmaInfo {
            channels: 2,
            samples: SAMPLES as i32,
            submission_chunk: 1,
            samplebits: 16,
            speed: RATE as i32,
        })
    }
    fn mixer_milliseconds(&self) -> Option<i32> {
        Some(self.0.borrow().ms as i32)
    }
    fn get_dma_pos(&mut self) -> i32 {
        (self.0.borrow().frames() * 2 % SAMPLES) as i32
    }
    fn paint(&mut self, paint: &mut dyn FnMut(&mut [u8])) {
        paint(&mut self.0.borrow_mut().bytes)
    }
    fn shutdown(&mut self) {}
}

fn replay() -> Q3Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(
        args.len(),
        5,
        "demo_mix BASE HOME DEMONAME RAW_PCM MUSIC_VOLUME"
    );
    let mut vars = Cvars::new();
    for (k, v) in [
        ("r_fullscreen", "0"),
        ("r_mode", "3"),
        ("r_swapInterval", "0"),
        ("vm_cgame", "2"),
        ("vm_ui", "2"),
        ("timedemo", "1"),
        ("s_khz", "22"),
        ("s_volume", "0.8"),
        ("s_musicvolume", args[4].as_str()),
        ("timescale", "1"),
    ] {
        vars.set(k, v);
    }
    let fs = FileSystem::new(
        &mut vars,
        &FsConfig {
            base_path: args[0].clone(),
            home_path: args[1].clone(),
        },
    )?;
    let mut com = Common::new(vars, fs);
    let ring = Rc::new(RefCell::new(Ring {
        bytes: vec![0; SAMPLES * 2],
        ms: 0,
    }));
    let mut client = Client::new(
        Box::new(q3_renderer::TrRenderer::new(Box::new(PlatformWindow::new(
            SharedWindow::default(),
        )))),
        Box::new(Sound::new(Box::new(Device(ring.clone())))),
    );
    client.with_ctx(&mut com, |ctx| {
        ctx.init()?;
        ctx.start_hunk_users()
    })?;
    com.tokenize(&format!("demo {}", args[2]));
    client.with_ctx(&mut com, |ctx| {
        ctx.execute_client_command("demo").map(|_| ())
    })?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(PathBuf::from(&args[3])).unwrap());
    assert!(client.clc.demoplaying);
    while client.clc.demoplaying {
        ring.borrow_mut().advance(&mut out).unwrap();
        com.frame_time += 50;
        client.with_ctx(&mut com, |ctx| ctx.frame(50))?;
    }
    out.flush().unwrap();
    Ok(())
}

struct Capture;
impl PlatformApp for Capture {
    fn input(&mut self) -> Option<&mut Input> {
        None
    }
    fn milliseconds(&self) -> i32 {
        0
    }
    fn frame(&mut self) -> bool {
        replay().expect("clocked demo playback");
        false
    }
}
fn main() {
    q3_platform::run(&mut Capture).expect("macOS event loop");
}
