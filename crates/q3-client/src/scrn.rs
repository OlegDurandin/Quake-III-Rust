//! Screen updates and 2D drawing helpers.
//!
//! Port of `code/client/cl_scrn.c`. The module state ([`ScrState`]) lives in
//! the console (`Client::con.scr`).

use q3_common::cvar::{flags, CvarRef};
use q3_common::error::{ComError, Q3Result};
use q3_shared::com_dprintf;
use q3_shared::math::G_COLOR_TABLE;
use q3_shared::strings::color_index;

use crate::refapi::StereoFrame;
use crate::{ClCtx, ConnState, KEYCATCH_UI};

/// Width of a big char (`BIGCHAR_WIDTH`).
pub const BIGCHAR_WIDTH: i32 = 16;
pub const BIGCHAR_HEIGHT: i32 = 16;
pub const SMALLCHAR_WIDTH: i32 = 8;
pub const SMALLCHAR_HEIGHT: i32 = 16;

/// Samples kept by the debug graph.
const GRAPH_SAMPLES: usize = 1024;

// vmMain commands (ui_public.h)
const UI_REFRESH: i32 = 5;
const UI_IS_FULLSCREEN: i32 = 6;
const UI_SET_ACTIVE_MENU: i32 = 7;
const UI_DRAW_CONNECT_SCREEN: i32 = 9;
const UIMENU_MAIN: i32 = 1;

/// The `cl_scrn.c` cvars, registered by `SCR_Init`.
#[derive(Debug, Clone)]
pub struct ScrCvars {
    pub timegraph: CvarRef,
    pub debuggraph: CvarRef,
    pub graphheight: CvarRef,
    pub graphscale: CvarRef,
    pub graphshift: CvarRef,
    /// `com_speeds`.
    pub com_speeds: CvarRef,
}

/// State of `cl_scrn.c`.
#[derive(Debug)]
pub struct ScrState {
    /// `scr_initialized`: ready to draw.
    pub initialized: bool,
    pub cvars: Option<ScrCvars>,
    /// The debug graph samples `(value, color)`.
    pub values: Vec<(f32, i32)>,
    /// Next debug graph sample.
    pub current: i32,
    /// `SCR_UpdateScreen` recursion guard.
    recursive: i32,
    /// `time_frontend` / `time_backend` (common.c) of the last frame, set
    /// when `com_speeds` is on.
    pub time_frontend: i32,
    pub time_backend: i32,
}

impl Default for ScrState {
    fn default() -> Self {
        ScrState {
            initialized: false,
            cvars: None,
            values: vec![(0.0, 0); GRAPH_SAMPLES],
            current: 0,
            recursive: 0,
            time_frontend: 0,
            time_backend: 0,
        }
    }
}

/// `SCR_Strlen`: the length without color escapes.
fn scr_strlen(s: &str) -> i32 {
    q3_shared::strings::print_strlen(s) as i32
}

/// `SCR_GetBigStringWidth`: in virtual 640x480 coordinates.
pub fn big_string_width(s: &str) -> i32 {
    scr_strlen(s) * BIGCHAR_WIDTH
}

/// The characters of `s` with the color escapes resolved: `(color index
/// or None, char)` pairs as `SCR_DrawStringExt` walks them.
fn colored_chars(s: &str) -> Vec<(Option<usize>, i32)> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if q3_shared::strings::is_color_string(&chars[i..]) {
            out.push((Some(color_index(chars[i + 1])), 0));
            i += 2;
            continue;
        }
        let c = chars[i] as u32;
        out.push((None, c as i32));
        i += 1;
    }
    out
}

impl ClCtx<'_> {
    /// `SCR_Init`.
    pub fn scr_init(&mut self) {
        let cv = &mut self.com.cvars;
        self.cl.con.scr.cvars = Some(ScrCvars {
            timegraph: cv.get("timegraph", "0", flags::CHEAT),
            debuggraph: cv.get("debuggraph", "0", flags::CHEAT),
            graphheight: cv.get("graphheight", "32", flags::CHEAT),
            graphscale: cv.get("graphscale", "1", flags::CHEAT),
            graphshift: cv.get("graphshift", "0", flags::CHEAT),
            com_speeds: cv.get("com_speeds", "0", 0),
        });
        self.cl.con.scr.initialized = true;
    }

    /// `SCR_DrawScreenField`: one frame (one eye when in stereo).
    ///
    /// ioq3 fixes: the console is drawn even without a ui VM, and the sides
    /// of a wide screen are cleared whenever the ui covers the screen or no
    /// game view is drawn.
    fn scr_draw_screen_field(&mut self, stereo: StereoFrame) -> Q3Result<()> {
        self.cl.re.begin_frame(self.com, stereo)?;

        let ui_loaded = self.cl.uivm.is_some();
        let ui_fullscreen = ui_loaded && self.call_ui(&[UI_IS_FULLSCREEN])? != 0;
        let state = self.cl.cls.state;

        // wide aspect ratio screens need to have the sides cleared unless
        // they are displaying game renderings
        if ui_fullscreen || state < ConnState::Loading {
            let (w, h) = (self.cl.cls.glconfig.vid_width, self.cl.cls.glconfig.vid_height);
            if w * 480 > h * 640 {
                self.cl.re.set_color(Some(G_COLOR_TABLE[0]));
                let white = self.cl.cls.white_shader;
                self.cl.re.draw_stretch_pic(0.0, 0.0, w as f32, h as f32, 0.0, 0.0, 0.0, 0.0, white);
                self.cl.re.set_color(None);
            }
        }

        if !ui_loaded {
            com_dprintf!("draw screen without UI loaded\n");
        } else if !ui_fullscreen {
            // if the menu covers the entire screen nothing under it is drawn
            let realtime = self.cl.cls.realtime;
            match state {
                ConnState::Cinematic => self.scr_draw_cinematic()?,
                ConnState::Disconnected => {
                    // force the menu up
                    self.cl.snd.stop_all_sounds();
                    self.call_ui(&[UI_SET_ACTIVE_MENU, UIMENU_MAIN])?;
                }
                ConnState::Connecting | ConnState::Challenging | ConnState::Connected => {
                    // connecting clients only show the connection dialog,
                    // refreshed to update the time
                    self.call_ui(&[UI_REFRESH, realtime])?;
                    self.call_ui(&[UI_DRAW_CONNECT_SCREEN, 0])?;
                }
                ConnState::Loading | ConnState::Primed => {
                    // the game information screen and loading progress,
                    // with the connection information over it so it
                    // doesn't flash away on local or lan games
                    self.cgame_rendering(stereo)?;
                    self.call_ui(&[UI_REFRESH, realtime])?;
                    self.call_ui(&[UI_DRAW_CONNECT_SCREEN, 1])?;
                }
                ConnState::Active => {
                    self.cgame_rendering(stereo)?;
                    self.scr_draw_demo_recording();
                }
                ConnState::Uninitialized | ConnState::Authorizing => {
                    return Err(ComError::fatal("SCR_DrawScreenField: bad cls.state"));
                }
            }
        }

        // the menu draws next
        if self.cl.cls.key_catchers & KEYCATCH_UI != 0 && self.cl.uivm.is_some() {
            let realtime = self.cl.cls.realtime;
            self.call_ui(&[UI_REFRESH, realtime])?;
        }

        // the console draws next
        self.con_draw_console()?;

        // the debug graph can be drawn on top of anything
        let debug_move = self.cl.input.cvars.as_ref().is_some_and(|c| c.debug_move.integer() != 0);
        if let Some(cv) = &self.cl.con.scr.cvars
            && (cv.debuggraph.integer() != 0 || cv.timegraph.integer() != 0 || debug_move)
        {
            self.scr_draw_debug_graph();
        }
        Ok(())
    }

    /// `SCR_UpdateScreen`: draws the whole frame. Called every frame, and
    /// explicitly to flush text to the screen.
    pub fn scr_update_screen(&mut self) -> Q3Result<()> {
        if !self.cl.con.scr.initialized {
            return Ok(()); // not initialized yet
        }
        self.cl.con.scr.recursive += 1;
        if self.cl.con.scr.recursive > 2 {
            self.cl.con.scr.recursive = 0;
            return Err(ComError::fatal("SCR_UpdateScreen: recursively called"));
        }
        self.cl.con.scr.recursive = 1;

        // in stereo the frame is drawn twice
        let r = if self.cl.cls.glconfig.stereo_enabled != 0 {
            self.scr_draw_screen_field(StereoFrame::Left).and_then(|()| self.scr_draw_screen_field(StereoFrame::Right))
        } else {
            self.scr_draw_screen_field(StereoFrame::Center)
        };
        if r.is_err() {
            self.cl.con.scr.recursive = 0;
            return r;
        }

        let (front, back) = self.cl.re.end_frame(self.com)?;
        let scr = &mut self.cl.con.scr;
        if scr.cvars.as_ref().is_some_and(|c| c.com_speeds.integer() != 0) {
            scr.time_frontend = front;
            scr.time_backend = back;
        }
        scr.recursive = 0;
        Ok(())
    }

    /// `SCR_DebugGraph`.
    pub fn scr_debug_graph(&mut self, value: f32, color: i32) {
        let scr = &mut self.cl.con.scr;
        scr.values[scr.current as usize & (GRAPH_SAMPLES - 1)] = (value, color);
        scr.current = scr.current.wrapping_add(1) & i32::MAX;
    }

    /// `SCR_DrawDebugGraph`.
    fn scr_draw_debug_graph(&mut self) {
        let Some(cv) = self.cl.con.scr.cvars.clone() else { return };
        let w = self.cl.cls.glconfig.vid_width;
        let y = self.cl.cls.glconfig.vid_height as f32;
        let height = cv.graphheight.integer();
        let white = self.cl.cls.white_shader;
        self.cl.re.set_color(Some(G_COLOR_TABLE[0]));
        self.cl.re.draw_stretch_pic(0.0, y - height as f32, w as f32, height as f32, 0.0, 0.0, 0.0, 0.0, white);
        self.cl.re.set_color(None);
        if height <= 0 {
            return;
        }
        let current = self.cl.con.scr.current;
        for a in 0..w {
            let i = (current - 1 - a + GRAPH_SAMPLES as i32) as usize & (GRAPH_SAMPLES - 1);
            let (value, _color) = self.cl.con.scr.values[i];
            let mut v = value * cv.graphscale.integer() as f32 + cv.graphshift.integer() as f32;
            if v < 0.0 {
                v += (height * (1 + (-v / height as f32) as i32)) as f32;
            }
            let h = (v as i32) % height;
            self.cl.re.draw_stretch_pic((w - 1 - a) as f32, y - h as f32, 1.0, h as f32, 0.0, 0.0, 0.0, 0.0, white);
        }
    }

    /// `SCR_DrawDemoRecording`: the "RECORDING name: size" line.
    fn scr_draw_demo_recording(&mut self) {
        let clc = &self.cl.clc;
        if !clc.demorecording || clc.sp_demo_recording {
            return;
        }
        let pos = clc.demofile.as_ref().map_or(0, |f| f.data.len());
        let s = format!("RECORDING {}: {}k", clc.demo_name, pos / 1024);
        self.scr_draw_string_ext(320 - s.len() as i32 * 4, 20, 8.0, &s, G_COLOR_TABLE[7], true);
    }

    /// `SCR_AdjustFrom640`: (x, y, w, h) scaled to the screen.
    pub fn scr_adjust_from_640(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let xscale = self.cl.cls.glconfig.vid_width as f32 / 640.0;
        let yscale = self.cl.cls.glconfig.vid_height as f32 / 480.0;
        (x * xscale, y * yscale, w * xscale, h * yscale)
    }

    /// `SCR_FillRect`.
    pub fn scr_fill_rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: Option<[f32; 4]>) {
        self.cl.re.set_color(color);
        let (x, y, w, h) = self.scr_adjust_from_640(x, y, width, height);
        let white = self.cl.cls.white_shader;
        self.cl.re.draw_stretch_pic(x, y, w, h, 0.0, 0.0, 0.0, 0.0, white);
        self.cl.re.set_color(None);
    }

    /// `SCR_DrawPic`.
    pub fn scr_draw_pic(&mut self, x: f32, y: f32, width: f32, height: f32, shader: i32) {
        let (x, y, w, h) = self.scr_adjust_from_640(x, y, width, height);
        self.cl.re.draw_stretch_pic(x, y, w, h, 0.0, 0.0, 1.0, 1.0, shader);
    }

    /// `SCR_DrawNamedPic`.
    pub fn scr_draw_named_pic(&mut self, x: f32, y: f32, width: f32, height: f32, picname: &str) -> Q3Result<()> {
        let shader = self.cl.re.register_shader(self.com, picname)?;
        self.scr_draw_pic(x, y, width, height, shader);
        Ok(())
    }

    /// `SCR_DrawChar`: a char at the 640x480 virtual screen size.
    fn scr_draw_char(&mut self, x: i32, y: i32, size: f32, ch: i32) {
        if ch == ' ' as i32 || (y as f32) < -size {
            return;
        }
        let (ax, ay, aw, ah) = self.scr_adjust_from_640(x as f32, y as f32, size, size);
        let (ch, shader) = match char::from_u32(ch as u32).and_then(q3_shared::charset::cyrillic_slot) {
            Some(slot) => (i32::from(slot), self.cl.cls.cyrillic_shader),
            None => (ch & 255, self.cl.cls.char_set_shader),
        };
        let frow = (ch >> 4) as f32 * 0.0625;
        let fcol = (ch & 15) as f32 * 0.0625;
        self.cl.re.draw_stretch_pic(ax, ay, aw, ah, fcol, frow, fcol + 0.0625, frow + 0.0625, shader);
    }

    /// `SCR_DrawSmallChar`: small chars are drawn at native screen
    /// resolution.
    pub fn scr_draw_small_char(&mut self, x: i32, y: i32, ch: i32) {
        if ch == ' ' as i32 || y < -SMALLCHAR_HEIGHT {
            return;
        }
        let (ch, shader) = match char::from_u32(ch as u32).and_then(q3_shared::charset::cyrillic_slot) {
            Some(slot) => (i32::from(slot), self.cl.cls.cyrillic_shader),
            None => (ch & 255, self.cl.cls.char_set_shader),
        };
        let frow = (ch >> 4) as f32 * 0.0625;
        let fcol = (ch & 15) as f32 * 0.0625;
        self.cl.re.draw_stretch_pic(
            x as f32,
            y as f32,
            SMALLCHAR_WIDTH as f32,
            SMALLCHAR_HEIGHT as f32,
            fcol,
            frow,
            fcol + 0.0625,
            frow + 0.0625,
            shader,
        );
    }

    /// `SCR_DrawStringExt`: a multi-colored string with a drop shadow,
    /// optionally forced to one color. Coordinates are 640x480 virtual.
    pub fn scr_draw_string_ext(&mut self, x: i32, y: i32, size: f32, s: &str, set_color: [f32; 4], force_color: bool) {
        let chars = colored_chars(s);
        // the drop shadow
        self.cl.re.set_color(Some([0.0, 0.0, 0.0, set_color[3]]));
        let mut xx = x;
        for &(esc, c) in &chars {
            if esc.is_none() {
                self.scr_draw_char(xx + 2, y + 2, size, c);
                xx += size as i32;
            }
        }
        // the colored text
        self.cl.re.set_color(Some(set_color));
        let mut xx = x;
        for &(esc, c) in &chars {
            match esc {
                Some(idx) => {
                    if !force_color {
                        let mut color = G_COLOR_TABLE[idx];
                        color[3] = set_color[3];
                        self.cl.re.set_color(Some(color));
                    }
                }
                None => {
                    self.scr_draw_char(xx, y, size, c);
                    xx += size as i32;
                }
            }
        }
        self.cl.re.set_color(None);
    }

    /// `SCR_DrawSmallStringExt`: a multi-colored string of small chars (no
    /// drop shadow), optionally forced to one color.
    pub fn scr_draw_small_string_ext(&mut self, x: i32, y: i32, s: &str, color: [f32; 4], force_color: bool) {
        self.cl.re.set_color(Some(color));
        let mut xx = x;
        for (esc, c) in colored_chars(s) {
            match esc {
                Some(idx) => {
                    if !force_color {
                        let mut c = G_COLOR_TABLE[idx];
                        c[3] = color[3];
                        self.cl.re.set_color(Some(c));
                    }
                }
                None => {
                    self.scr_draw_small_char(xx, y, c);
                    xx += SMALLCHAR_WIDTH;
                }
            }
        }
        self.cl.re.set_color(None);
    }

    /// `SCR_DrawBigString` (`alpha` fade, embedded colors) /
    /// `SCR_DrawBigStringColor` (`force_color`).
    pub fn scr_draw_big_string_color(&mut self, x: i32, y: i32, s: &str, color: [f32; 4], force_color: bool) {
        self.scr_draw_string_ext(x, y, BIGCHAR_WIDTH as f32, s, color, force_color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_widths() {
        assert_eq!(big_string_width("abc"), 48);
        assert_eq!(big_string_width("^1a^7bc"), 48);
        assert_eq!(big_string_width(""), 0);
        let c = colored_chars("^3x^^");
        assert_eq!(c, [(Some(3), 0), (None, 120), (None, 94), (None, 94)]);
    }
}
