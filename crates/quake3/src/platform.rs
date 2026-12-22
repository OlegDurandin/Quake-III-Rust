//! The client's window and input: `Sys_GetEvent`/`IN_Frame` glue between
//! `q3-platform` and the engine, and the renderer construction.
//!
//! Until `q3-renderer` provides its renderer the client keeps the null
//! renderer and this module opens the window itself, clearing it each
//! frame, so the window exists and takes keyboard and mouse input.

use std::ffi::c_void;

use q3_client::refapi::Renderer;
use q3_client::sound::{NullSound, SoundSystem};
use q3_common::cvar::{Cvars, flags};
use q3_platform::{Input, InputFrame, PlatformWindow, SharedWindow, SurfacePlatformWindow};
use q3_renderer::glimp::{GlWindow, VideoMode};
use q3_shared::com_printf;

/// The client's platform state.
pub struct ClientPlatform {
    pub input: Input,
    /// The window while the engine owns it (the null renderer doesn't
    /// draw); a real renderer takes it in [`create_renderer`].
    window: Option<Box<dyn GlWindow>>,
    present: Option<Presenter>,
}

/// `glClearColor` / `glClear` for the blank frames of the null renderer.
struct Presenter {
    clear_color: unsafe extern "system" fn(f32, f32, f32, f32),
    clear: unsafe extern "system" fn(u32),
}

const GL_COLOR_BUFFER_BIT: u32 = 0x4000;

/// The renderer for the client, on the window shared with the input code
/// (`shared`). `cl_renderer` (our extension, latched) picks it: "gl" is
/// the OpenGL renderer on [`PlatformWindow`]; "next" is the new renderer
/// `q3-renderer-next` (DECISIONS.md, D2); anything else (the default
/// "wgpu") is `q3-renderer-wgpu`. Both of these draw on a window without
/// a GL context.
///
/// The renderer calls `set_mode` itself from `BeginRegistration`
/// (`GLimp_Init`), which runs inside the event loop, and presents from
/// `EndFrame`; the window returned is the one the engine still owns (the
/// null renderer's), none here.
///
/// The choice is made when the client starts, before the configs run: a
/// `+set cl_renderer` on the command line (or an earlier `Cvar_Get`)
/// counts, else the last `seta cl_renderer` of `config` (the text of
/// `q3config.cfg` and `autoexec.cfg`, read ahead of their `exec`:
/// [`config_renderer`]). So a change takes effect at the next start; a
/// `vid_restart` keeps the renderer.
pub fn create_renderer(cvars: &mut Cvars, shared: SharedWindow, config: Option<&str>) -> (Box<dyn Renderer>, Option<Box<dyn GlWindow>>) {
    if cvars.find("cl_renderer").is_none()
        && let Some(r) = config.and_then(config_renderer)
    {
        // as a command-line +set would
        cvars.set("cl_renderer", &r);
    }
    let renderer = cvars.get("cl_renderer", "next", flags::ARCHIVE | flags::LATCH).string().clone();
    if renderer.eq_ignore_ascii_case("gl") {
        com_printf!("cl_renderer: gl\n");
        return (Box::new(q3_renderer::TrRenderer::new(Box::new(PlatformWindow::new(shared)))), None);
    }
    if renderer.eq_ignore_ascii_case("next") {
        com_printf!("cl_renderer: next\n");
        return (Box::new(q3_renderer_next::create(Box::new(SurfacePlatformWindow::new(shared)))), None);
    }
    (Box::new(q3_renderer_wgpu::create(Box::new(SurfacePlatformWindow::new(shared)))), None)
}

/// The value of the last `seta cl_renderer` (or `set`) in the config
/// text `cfg`, a minimal parse of what `Cvar_WriteVariables` writes: one
/// command per line or `;`, `//` comments, double quotes.
pub fn config_renderer(cfg: &str) -> Option<String> {
    let mut found = None;
    for line in cfg.lines() {
        let line = line.find("//").map_or(line, |i| &line[..i]);
        let mut tokens: Vec<String> = Vec::new();
        let mut rest = line;
        loop {
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix(';') {
                check_set(&tokens, &mut found);
                tokens.clear();
                rest = r;
            } else if let Some(r) = rest.strip_prefix('"') {
                let end = r.find('"').unwrap_or(r.len());
                tokens.push(r[..end].to_string());
                rest = r.get(end + 1..).unwrap_or("");
            } else if rest.is_empty() {
                break;
            } else {
                let end = rest.find(|c: char| c.is_whitespace() || c == ';' || c == '"').unwrap_or(rest.len());
                tokens.push(rest[..end].to_string());
                rest = &rest[end..];
            }
        }
        check_set(&tokens, &mut found);
    }
    found
}

/// `set[a|s|u] cl_renderer <value>`: records the value in `found`.
fn check_set(tokens: &[String], found: &mut Option<String>) {
    if let [cmd, name, value, ..] = tokens
        && ["set", "seta", "sets", "setu"].iter().any(|c| cmd.eq_ignore_ascii_case(c))
        && name.eq_ignore_ascii_case("cl_renderer")
    {
        *found = Some(value.clone());
    }
}

/// The client's sound system (`S_Init`'s choice of `SNDDMA_*` backend):
/// the mixer playing through the cpal output device (ioq3's
/// `sdl_snd.c`), or the null sound with `+set s_nosound 1`. The device
/// is opened by `S_Init` (`SoundSystem::init`, from `CL_StartHunkUsers`)
/// with `s_khz`; if it can't be, the mixer runs silent.
pub fn create_sound(cvars: &mut Cvars) -> Box<dyn SoundSystem> {
    if cvars.get("s_nosound", "0", 0).integer() != 0 {
        return Box::new(NullSound::default());
    }
    Box::new(q3_sound::Sound::new(Box::new(q3_platform::CpalDevice::new())))
}

/// `R_GetModeInfo`: the size of `r_mode` (-1: `r_customwidth` x
/// `r_customheight`). Registers `r_mode` with the renderer's default.
fn mode_size(cvars: &mut Cvars) -> (i32, i32) {
    const MODES: [(i32, i32); 12] = [
        (320, 240),
        (400, 300),
        (512, 384),
        (640, 480),
        (800, 600),
        (960, 720),
        (1024, 768),
        (1152, 864),
        (1280, 1024),
        (1600, 1200),
        (2048, 1536),
        (856, 480),
    ];
    match cvars.get("r_mode", "3", flags::ARCHIVE | flags::LATCH).integer() {
        -1 => (cvars.variable_integer("r_customwidth"), cvars.variable_integer("r_customheight")),
        m if (0..MODES.len() as i32).contains(&m) => MODES[m as usize],
        _ => MODES[3],
    }
}

impl ClientPlatform {
    /// `IN_Init` and the window (not yet opened); registers the input
    /// cvars. Returns the platform and the renderer for the client
    /// ([`create_renderer`], with the text of the configs to be executed).
    pub fn new(cvars: &mut Cvars, config: Option<&str>) -> (ClientPlatform, Box<dyn Renderer>) {
        cvars.get("in_mouse", "1", flags::ARCHIVE);
        cvars.get("in_nograb", "0", flags::ARCHIVE);
        cvars.get("com_unfocused", "0", flags::ROM);
        cvars.get("com_minimized", "0", flags::ROM);
        let shared = SharedWindow::default();
        let input = Input::new(shared.clone());
        let (re, window) = create_renderer(cvars, shared, config);
        (ClientPlatform { input, window, present: None }, re)
    }

    /// With the null renderer: opens the window for `r_mode` /
    /// `r_fullscreen` (at the end of `Com_Init`, where the real renderer
    /// would have done it in `CL_InitRenderer`).
    pub fn open_window(&mut self, cvars: &mut Cvars) {
        let Some(window) = &mut self.window else { return };
        let (width, height) = mode_size(cvars);
        let mode = VideoMode {
            width,
            height,
            fullscreen: cvars.variable_integer("r_fullscreen") != 0,
            color_bits: cvars.variable_integer("r_colorbits"),
            depth_bits: cvars.variable_integer("r_depthbits"),
            stencil_bits: cvars.variable_integer("r_stencilbits"),
            // the renderer's rule (GLimp_Init); r_allowHighDPI defaults to 1
            high_dpi: cvars.variable_string("r_allowHighDPI") != "0"
                && cvars.variable_integer("vm_ui") == 0
                && cvars.variable_integer("vm_cgame") == 0,
            // the null renderer draws nothing worth antialiasing
            samples: 0,
            fbo: false,
            supersample: 1,
        };
        let Some(info) = window.set_mode(mode) else {
            com_printf!("WARNING: could not open the window\n");
            return;
        };
        com_printf!("window: {} x {} (drawable), {} hz\n", info.width, info.height, info.display_frequency);
        let load = |name: &str| -> *const c_void { window.get_proc_address(name) };
        let (cc, c) = (load("glClearColor"), load("glClear"));
        if !cc.is_null() && !c.is_null() {
            // SAFETY: the entry points of the current context, with their
            // OpenGL 1.0 signatures
            self.present = Some(unsafe {
                Presenter {
                    clear_color: std::mem::transmute::<*const c_void, unsafe extern "system" fn(f32, f32, f32, f32)>(
                        cc,
                    ),
                    clear: std::mem::transmute::<*const c_void, unsafe extern "system" fn(u32)>(c),
                }
            });
        }
    }

    /// With the null renderer: a blank frame (`GLimp_EndFrame`).
    pub fn end_frame(&mut self) {
        let (Some(window), Some(p)) = (&mut self.window, &self.present) else { return };
        // SAFETY: the context of `window` is current on this thread
        unsafe {
            (p.clear_color)(0.0, 0.0, 0.0, 1.0);
            (p.clear)(GL_COLOR_BUFFER_BIT);
        }
        window.swap_buffers();
    }

    /// `IN_Frame`: grabs or releases the mouse for the client's state.
    pub fn input_frame(&mut self, cvars: &Cvars, key_catchers: i32, loading: bool) {
        self.input.frame(&InputFrame {
            mouse_enabled: cvars.variable_integer("in_mouse") != 0,
            nograb: cvars.variable_integer("in_nograb") != 0,
            fullscreen: cvars.variable_integer("r_fullscreen") != 0,
            console_down: key_catchers & q3_client::KEYCATCH_CONSOLE != 0,
            loading,
        });
    }

    /// `IN_Shutdown`, `GLimp_Shutdown`.
    pub fn shutdown(&mut self) {
        self.input.shutdown();
        self.present = None;
        if let Some(w) = &mut self.window {
            w.shutdown(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_renderer_reads_the_last_set() {
        assert_eq!(config_renderer("// generated by quake\nseta cl_renderer \"wgpu\"\nseta r_mode \"4\"\n"), Some("wgpu".into()));
        assert_eq!(config_renderer("seta cl_renderer gl\nset CL_RENDERER wgpu; seta r_mode 3\n"), Some("wgpu".into()));
        assert_eq!(config_renderer("seta cl_rendererx \"wgpu\"\n// seta cl_renderer \"wgpu\"\nbind x \"seta cl_renderer wgpu\"\n"), None);
        assert_eq!(config_renderer("seta cl_renderer \"wgpu\" // trailing\r\n"), Some("wgpu".into()));
        assert_eq!(config_renderer(""), None);
    }
}
