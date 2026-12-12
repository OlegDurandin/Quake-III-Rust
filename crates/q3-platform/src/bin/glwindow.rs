//! Smoke test of the platform layer: opens the game window through
//! `GlWindow::set_mode`, prints the GL strings, checks that fixed-function
//! entry points exist, and clears the window to a pulsing color each frame.
//! Keys, characters and mouse motion are printed as engine events.
//!
//! Usage: `glwindow [seconds] [--glutin] [--fullscreen]` (default: until the
//! window is closed or escape is pressed).

use std::ffi::{CStr, c_char, c_void};
use std::time::{Duration, Instant};

use q3_client::keys::{K_ESCAPE, keynum_to_string};
use q3_platform::{GlBackend, Input, InputFrame, PlatformApp, PlatformWindow, SharedWindow, SysEventKind};
use q3_renderer::glimp::{GlWindow, VideoMode};

const GL_VENDOR: u32 = 0x1F00;
const GL_RENDERER: u32 = 0x1F01;
const GL_VERSION: u32 = 0x1F02;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;

type ClearColorFn = unsafe extern "system" fn(f32, f32, f32, f32);
type ClearFn = unsafe extern "system" fn(u32);
type GetStringFn = unsafe extern "system" fn(u32) -> *const c_char;

struct Gl {
    clear_color: ClearColorFn,
    clear: ClearFn,
}

struct Smoke {
    start: Instant,
    limit: Option<Duration>,
    fullscreen: bool,
    window: PlatformWindow,
    input: Input,
    gl: Option<Gl>,
    frames: u32,
    failed: bool,
}

fn load<T: Copy>(w: &PlatformWindow, name: &str) -> Option<T> {
    let p = w.get_proc_address(name);
    // SAFETY: T is the function pointer type of `name`
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*const c_void, T>(&p) })
}

impl Smoke {
    fn init_gl(&mut self) -> bool {
        let mode = VideoMode {
            width: 640,
            height: 480,
            fullscreen: self.fullscreen,
            color_bits: 0,
            depth_bits: 24,
            stencil_bits: 8,
            high_dpi: true,
            samples: 0,
            fbo: false,
            supersample: 1,
        };
        let Some(info) = self.window.set_mode(mode) else {
            eprintln!("set_mode failed");
            return false;
        };
        println!("context: {info:?}");
        let w = &self.window;
        let Some(get_string) = load::<GetStringFn>(w, "glGetString") else {
            eprintln!("no glGetString");
            return false;
        };
        for (name, e) in [("GL_VENDOR", GL_VENDOR), ("GL_RENDERER", GL_RENDERER), ("GL_VERSION", GL_VERSION)] {
            // SAFETY: a current context; glGetString returns a static string
            let s = unsafe { get_string(e) };
            let s = if s.is_null() { "(null)".into() } else { unsafe { CStr::from_ptr(s) }.to_string_lossy() };
            println!("{name}: {s}");
        }
        for f in ["glBegin", "glEnd", "glVertex3f", "glTexEnvf", "glMatrixMode", "glLoadMatrixf"] {
            println!("{f}: {}", if w.get_proc_address(f).is_null() { "MISSING" } else { "ok" });
        }
        let (Some(clear_color), Some(clear)) = (load::<ClearColorFn>(w, "glClearColor"), load::<ClearFn>(w, "glClear"))
        else {
            eprintln!("no glClear");
            return false;
        };
        self.gl = Some(Gl { clear_color, clear });
        true
    }
}

impl PlatformApp for Smoke {
    fn input(&mut self) -> Option<&mut Input> {
        Some(&mut self.input)
    }

    fn milliseconds(&self) -> i32 {
        self.start.elapsed().as_millis() as i32
    }

    fn frame(&mut self) -> bool {
        if self.gl.is_none() && !self.init_gl() {
            self.failed = true;
            return false;
        }
        self.input.frame(&InputFrame {
            mouse_enabled: true,
            nograb: false,
            fullscreen: self.fullscreen,
            console_down: false,
            loading: false,
        });
        while let Some(ev) = self.input.get_event() {
            match ev.kind {
                SysEventKind::Quit => return false,
                SysEventKind::Key { key, down, repeat } => {
                    println!("{:6} key {} {}{}", ev.time, keynum_to_string(key), down, if repeat { " (repeat)" } else { "" });
                    if key == K_ESCAPE && down {
                        return false;
                    }
                }
                SysEventKind::Char(c) => println!("{:6} char {c} {:?}", ev.time, char::from_u32(c as u32)),
                other => println!("{:6} {other:?}", ev.time),
            }
        }
        let t = self.start.elapsed().as_secs_f32();
        if let Some(gl) = &self.gl {
            // SAFETY: entry points of the current context
            unsafe {
                (gl.clear_color)(0.5 + 0.5 * (t * 2.0).sin(), 0.2, 0.4, 1.0);
                (gl.clear)(GL_COLOR_BUFFER_BIT);
            }
        }
        self.window.swap_buffers();
        self.frames += 1;
        std::thread::sleep(Duration::from_millis(5));
        self.limit.is_none_or(|l| self.start.elapsed() < l)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let limit = args.iter().find_map(|a| a.parse::<f64>().ok()).map(Duration::from_secs_f64);
    let backend = if args.iter().any(|a| a == "--glutin") { GlBackend::Glutin } else { GlBackend::default() };
    let shared = SharedWindow::default();
    let mut app = Smoke {
        start: Instant::now(),
        limit,
        fullscreen: args.iter().any(|a| a == "--fullscreen"),
        window: PlatformWindow::with_backend(shared.clone(), backend),
        input: Input::new(shared),
        gl: None,
        frames: 0,
        failed: false,
    };
    if let Err(e) = q3_platform::run(&mut app) {
        eprintln!("event loop: {e}");
        std::process::exit(1);
    }
    app.input.shutdown();
    app.window.shutdown(true);
    let secs = app.start.elapsed().as_secs_f32();
    println!("{} frames in {:.1}s", app.frames, secs);
    if app.failed {
        std::process::exit(1);
    }
}
