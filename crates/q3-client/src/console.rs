//! The console: text buffer, notify lines, drawing.
//!
//! Port of `code/client/cl_console.c`, plus `Console_Key` and
//! `Message_Key` of `cl_keys.c` which edit the console and chat fields.

use q3_common::common::CmdOwner;
use q3_common::cvar::{flags, CvarRef};
use q3_common::error::Q3Result;
use q3_shared::math::G_COLOR_TABLE;
use q3_shared::strings::color_index;
use q3_shared::{com_printf, MAX_CLIENTS};

use crate::keys::{
    Field, COMMAND_HISTORY, K_CTRL, K_DOWNARROW, K_END, K_ENTER, K_ESCAPE, K_HOME, K_KP_DOWNARROW, K_KP_ENTER,
    K_KP_UPARROW, K_MWHEELDOWN, K_MWHEELUP, K_PGDN, K_PGUP, K_SHIFT, K_TAB, K_UPARROW,
};
use crate::scrn::{ScrState, BIGCHAR_WIDTH, SMALLCHAR_HEIGHT, SMALLCHAR_WIDTH};
use crate::{ClCtx, ConnState, KEYCATCH_CGAME, KEYCATCH_CONSOLE, KEYCATCH_MESSAGE, KEYCATCH_UI};

/// Lines kept for the transparent notify overlay (`NUM_CON_TIMES`).
pub const NUM_CON_TIMES: usize = 4;
/// `CON_TEXTSIZE`.
pub const CON_TEXTSIZE: usize = 32768;
/// `DEFAULT_CONSOLE_WIDTH`.
pub const DEFAULT_CONSOLE_WIDTH: i32 = 78;
/// The virtual screen width (`SCREEN_WIDTH`).
pub const SCREEN_WIDTH: i32 = 640;
/// The virtual screen height (`SCREEN_HEIGHT`).
pub const SCREEN_HEIGHT: i32 = 480;
/// `PM_INTERMISSION` (bg_public.h).
const PM_INTERMISSION: i32 = 5;
/// `COLOR_WHITE` as a color index.
const WHITE: u16 = 7;
/// A blank cell: a white space.
const BLANK: u16 = (WHITE << 13) | b' ' as u16;

// vmMain commands (cg_public.h)
const CG_CROSSHAIR_PLAYER: i32 = 4;
const CG_LAST_ATTACKER: i32 = 5;

/// The commands `Con_Init` registers (`togglemenu` from ioq3).
pub const CONSOLE_COMMANDS: &[&str] =
    &["toggleconsole", "togglemenu", "messagemode", "messagemode2", "messagemode3", "messagemode4", "clear", "condump"];

/// The console cvars, registered by `Con_Init`.
#[derive(Debug, Clone)]
pub struct ConCvars {
    /// `con_notifytime`.
    pub notifytime: CvarRef,
    /// `scr_conspeed`.
    pub conspeed: CvarRef,
    /// `cl_noprint` (registered by `CL_Init` too).
    pub noprint: CvarRef,
    /// `cl_conXOffset` (registered by `CL_Init` too).
    pub con_x_offset: CvarRef,
    /// `cl_running` (`com_cl_running`).
    pub cl_running: CvarRef,
}

/// State of this module (`console_t con`).
#[derive(Debug)]
pub struct Console {
    pub initialized: bool,
    /// Glyph code in the low 13 bits and the three-bit console color above it.
    pub text: Vec<u16>,
    /// Line where the next message will be printed.
    pub current: i32,
    /// Offset in the current line for the next print.
    pub x: i32,
    /// Bottom of the console displays this line.
    pub display: i32,
    /// Characters across the screen.
    pub linewidth: i32,
    /// Total lines in the console scrollback.
    pub totallines: i32,
    /// For wide aspect screens.
    pub xadjust: f32,
    /// Approaches `final_frac` at `scr_conspeed`.
    pub display_frac: f32,
    /// 0.0 to 1.0 lines of console to display.
    pub final_frac: f32,
    /// In scanlines.
    pub vislines: i32,
    /// `cls.realtime` when each notify line was printed.
    pub times: [i32; NUM_CON_TIMES],
    pub color: [f32; 4],
    /// The console cvars, once `con_init` ran.
    pub cvars: Option<ConCvars>,
    /// The screen state (`cl_scrn.c` globals), kept here because the
    /// client has no separate slot for it.
    pub scr: ScrState,
}

impl Default for Console {
    fn default() -> Self {
        Console {
            initialized: false,
            text: vec![BLANK; CON_TEXTSIZE],
            current: 0,
            x: 0,
            display: 0,
            linewidth: 0,
            totallines: 0,
            xadjust: 0.0,
            display_frac: 0.0,
            final_frac: 0.0,
            vislines: 0,
            times: [0; NUM_CON_TIMES],
            color: [1.0; 4],
            cvars: None,
            scr: ScrState::default(),
        }
    }
}

impl Console {
    /// Line `l` of the scrollback (`con.text + (l % totallines) * linewidth`).
    pub fn line(&self, l: i32) -> &[u16] {
        let start = (l.rem_euclid(self.totallines) * self.linewidth) as usize;
        &self.text[start..start + self.linewidth as usize]
    }

    /// Line `l` as plain text, trailing blanks removed.
    pub fn line_text(&self, l: i32) -> String {
        let s: String = self.line(l).iter().map(|&c| char::from_u32(u32::from(c & 0x1fff)).unwrap_or('.')).collect();
        s.trim_end_matches(' ').to_owned()
    }

    /// `CL_ConsolePrint`: adds text to the console (with color codes and
    /// notify times). `realtime` is `cls.realtime`.
    ///
    /// Text starting with `[skipnotify]` shows up in the console but not in
    /// the notify lines.
    pub fn print(&mut self, txt: &str, realtime: i32) {
        let (txt, skipnotify) = match txt.strip_prefix("[skipnotify]") {
            Some(rest) => (rest, true),
            None => (txt, false),
        };
        // for some demos we don't want to ever show anything on the console
        if self.cvars.as_ref().is_some_and(|c| c.noprint.integer() != 0) {
            return;
        }
        if !self.initialized {
            self.color = [1.0; 4];
            self.linewidth = -1;
            self.check_resize(0);
            self.initialized = true;
        }

        // ioq3 fix: characters are unsigned, so Latin-1 text above 127
        // doesn't sign-extend into the color byte
        let chars: Vec<u16> =
            txt.chars().map(|c| if (c as u32) < 256 || q3_shared::charset::cyrillic_slot(c).is_some() { c as u16 } else { b'.' as u16 }).collect();
        let mut color = WHITE;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == b'^' as u16 && i + 1 < chars.len() && chars[i + 1] != b'^' as u16 {
                color = color_index(char::from(chars[i + 1] as u8)) as u16;
                i += 2;
                continue;
            }
            // count word length
            let l = chars[i..].iter().take(self.linewidth as usize).take_while(|&&c| c > b' ' as u16).count() as i32;
            // word wrap
            if l != self.linewidth && self.x + l >= self.linewidth {
                self.linefeed(skipnotify, realtime);
            }
            i += 1;
            match c {
                0x0a => self.linefeed(skipnotify, realtime),
                0x0d => self.x = 0,
                _ => {
                    // display character and advance
                    let y = self.current.rem_euclid(self.totallines);
                    self.text[(y * self.linewidth + self.x) as usize] = (color << 13) | c;
                    self.x += 1;
                    if self.x >= self.linewidth {
                        self.linefeed(skipnotify, realtime);
                    }
                }
            }
        }

        // mark time for transparent overlay
        if self.current >= 0 {
            if skipnotify {
                let prev = (self.current as usize % NUM_CON_TIMES + NUM_CON_TIMES - 1) % NUM_CON_TIMES;
                self.times[prev] = 0;
            } else {
                self.times[self.current as usize % NUM_CON_TIMES] = realtime;
            }
        }
    }

    /// `Con_Linefeed`.
    fn linefeed(&mut self, skipnotify: bool, realtime: i32) {
        // mark time for transparent overlay
        if self.current >= 0 {
            self.times[self.current as usize % NUM_CON_TIMES] = if skipnotify { 0 } else { realtime };
        }
        self.x = 0;
        if self.display == self.current {
            self.display += 1;
        }
        self.current += 1;
        let start = (self.current.rem_euclid(self.totallines) * self.linewidth) as usize;
        self.text[start..start + self.linewidth as usize].fill(BLANK);
    }

    /// `Con_ClearNotify`.
    pub fn clear_notify(&mut self) {
        self.times = [0; NUM_CON_TIMES];
    }

    /// `Con_Clear_f`.
    pub fn clear(&mut self) {
        self.text.fill(BLANK);
        self.bottom();
    }

    /// `Con_CheckResize`: rewraps the text for `vid_width`.
    ///
    /// ioq3 fix: the width follows the video width (1.32 always used 78
    /// columns of the 640 wide virtual screen although the small chars are
    /// drawn in real pixels). A width that isn't known yet (no renderer)
    /// gives the default 78 columns.
    pub fn check_resize(&mut self, vid_width: i32) {
        let mut width = vid_width / SMALLCHAR_WIDTH - 2;
        if width < 1 {
            width = DEFAULT_CONSOLE_WIDTH;
        }
        if width == self.linewidth {
            return;
        }
        if self.linewidth < 1 {
            // first use
            self.linewidth = width;
            self.totallines = CON_TEXTSIZE as i32 / width;
            self.text.fill(BLANK);
        } else {
            let oldwidth = self.linewidth;
            let oldtotallines = self.totallines;
            self.linewidth = width;
            self.totallines = CON_TEXTSIZE as i32 / width;
            let numlines = oldtotallines.min(self.totallines);
            let numchars = oldwidth.min(self.linewidth);
            let old = std::mem::replace(&mut self.text, vec![BLANK; CON_TEXTSIZE]);
            for i in 0..numlines {
                let src = ((self.current - i + oldtotallines).rem_euclid(oldtotallines) * oldwidth) as usize;
                let dst = ((self.totallines - 1 - i) * self.linewidth) as usize;
                let n = numchars as usize;
                self.text[dst..dst + n].copy_from_slice(&old[src..src + n]);
            }
            self.clear_notify();
        }
        self.current = self.totallines - 1;
        self.display = self.current;
    }

    /// `Con_PageUp`.
    pub fn page_up(&mut self) {
        self.display -= 2;
        if self.current - self.display >= self.totallines {
            self.display = self.current - self.totallines + 1;
        }
    }

    /// `Con_PageDown`.
    pub fn page_down(&mut self) {
        self.display = (self.display + 2).min(self.current);
    }

    /// `Con_Top`.
    pub fn top(&mut self) {
        self.display = self.totallines;
        if self.current - self.display >= self.totallines {
            self.display = self.current - self.totallines + 1;
        }
    }

    /// `Con_Bottom`.
    pub fn bottom(&mut self) {
        self.display = self.current;
    }

    /// The text `condump` writes: the lines from the first non-empty one
    /// on, trailing blanks removed.
    pub fn dump_text(&self) -> String {
        if self.totallines <= 0 {
            return String::new();
        }
        // skip empty lines
        let mut l = self.current - self.totallines + 1;
        while l <= self.current && self.line(l).iter().all(|&c| c & 0x1fff == b' ' as u16) {
            l += 1;
        }
        let mut out = String::new();
        for l in l..=self.current {
            out.push_str(&self.line_text(l));
            out.push('\n');
        }
        out
    }
}

/// The color of a console cell.
fn cell_color(c: u16) -> usize {
    ((c >> 13) & 7) as usize
}

impl ClCtx<'_> {
    /// `Con_Init`: registers the console cvars and commands.
    pub fn con_init(&mut self) {
        let cv = &mut self.com.cvars;
        self.cl.con.cvars = Some(ConCvars {
            notifytime: cv.get("con_notifytime", "3", 0),
            conspeed: cv.get("scr_conspeed", "3", 0),
            noprint: cv.get("cl_noprint", "0", 0),
            con_x_offset: cv.get("cl_conXOffset", "0", 0),
            cl_running: cv.get("cl_running", "0", flags::ROM),
        });
        let width = self.cl.keys.console_field_width;
        self.cl.keys.console_field = Field::with_width(width);
        self.cl.keys.history = vec![Field::with_width(width); COMMAND_HISTORY];
        for &name in CONSOLE_COMMANDS {
            self.com.cmds.add(name, Some(CmdOwner::Client));
        }
    }

    /// Executes a console command registered by `con_init` (toggleconsole,
    /// togglemenu, messagemode*, clear, condump); false if `name` isn't
    /// one.
    pub fn execute_console_command(&mut self, name: &str) -> Q3Result<bool> {
        match name.to_ascii_lowercase().as_str() {
            "toggleconsole" => self.con_toggle_console()?,
            "togglemenu" => self.con_toggle_menu()?,
            "messagemode" => self.con_message_mode(-1, false, 30),
            "messagemode2" => self.con_message_mode(-1, true, 25),
            "messagemode3" => {
                let n = self.call_cgame(&[CG_CROSSHAIR_PLAYER])?;
                self.con_message_mode_player(n);
            }
            "messagemode4" => {
                let n = self.call_cgame(&[CG_LAST_ATTACKER])?;
                self.con_message_mode_player(n);
            }
            "clear" => self.cl.con.clear(),
            "condump" => self.con_dump_f(),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `Con_MessageMode_f` / `Con_MessageMode2_f`.
    fn con_message_mode(&mut self, player: i32, team: bool, width: usize) {
        let keys = &mut self.cl.keys;
        keys.chat_player_num = player;
        keys.chat_team = team;
        keys.chat_field = Field::with_width(width);
        self.cl.cls.key_catchers ^= KEYCATCH_MESSAGE;
    }

    /// `Con_MessageMode3_f` / `Con_MessageMode4_f`: tell the player the
    /// cgame named.
    fn con_message_mode_player(&mut self, player: i32) {
        if !(0..MAX_CLIENTS as i32).contains(&player) {
            self.cl.keys.chat_player_num = -1;
            return;
        }
        self.con_message_mode(player, false, 30);
    }

    /// `Con_Dump_f`: saves the console text to a file.
    ///
    /// ioq3 fix: the file gets a default `.txt` extension and other
    /// extensions are refused, so configs or paks can't be overwritten.
    fn con_dump_f(&mut self) {
        if self.com.args.argc() != 2 {
            com_printf!("usage: condump <filename>\n");
            return;
        }
        let filename = q3_shared::strings::default_extension(self.com.args.argv(1), ".txt");
        if !filename.to_ascii_lowercase().ends_with(".txt") {
            com_printf!("Con_Dump_f: Only the \".txt\" extension is supported by this command!\n");
            return;
        }
        com_printf!("Dumped console text to {}.\n", filename);
        let text = self.cl.con.dump_text();
        self.com.fs.write_file(&filename, &q3_shared::latin1::encode_local_text(&text));
    }

    /// `Con_ToggleMenu_f` (ioq3's addition): escape pressed and let go,
    /// so a script or a bind other than escape opens and closes the menu
    /// as escape does.
    pub fn con_toggle_menu(&mut self) -> Q3Result<()> {
        let time = self.com.milliseconds() as u32;
        self.key_event(K_ESCAPE, true, time)?;
        self.key_event(K_ESCAPE, false, time)
    }

    /// `Con_ToggleConsole_f`.
    pub fn con_toggle_console(&mut self) -> Q3Result<()> {
        // closing a full screen console restarts the demo loop
        if self.cl.cls.state == ConnState::Disconnected && self.cl.cls.key_catchers == KEYCATCH_CONSOLE {
            // CL_StartDemoLoop
            self.com.cbuf.add_text("d1\n");
            self.cl.cls.key_catchers = 0;
            return Ok(());
        }
        let width = self.cl.keys.console_field_width;
        self.cl.keys.console_field = Field::with_width(width);
        self.cl.con.clear_notify();
        self.cl.cls.key_catchers ^= KEYCATCH_CONSOLE;
        Ok(())
    }

    /// `Con_RunConsole`: scrolls the console towards its destination.
    pub fn con_run_console(&mut self) {
        let con = &mut self.cl.con;
        // decide on the destination height of the console
        con.final_frac = if self.cl.cls.key_catchers & KEYCATCH_CONSOLE != 0 { 0.5 } else { 0.0 };
        let speed = con.cvars.as_ref().map_or(3.0, |c| c.conspeed.value());
        let step = speed * self.cl.cls.real_frametime as f32 * 0.001;
        // scroll towards the destination height
        if con.final_frac < con.display_frac {
            con.display_frac = (con.display_frac - step).max(con.final_frac);
        } else if con.final_frac > con.display_frac {
            con.display_frac = (con.display_frac + step).min(con.final_frac);
        }
    }

    /// `Con_DrawInput`: the edit line after a `]` prompt.
    fn con_draw_input(&mut self) -> Q3Result<()> {
        if self.cl.cls.state != ConnState::Disconnected && self.cl.cls.key_catchers & KEYCATCH_CONSOLE == 0 {
            return Ok(());
        }
        let y = self.cl.con.vislines - SMALLCHAR_HEIGHT * 2;
        let color = self.cl.con.color;
        self.cl.re.set_color(Some(color));
        let xadjust = self.cl.con.xadjust as i32;
        self.scr_draw_small_char(xadjust + SMALLCHAR_WIDTH, y, ']' as i32);
        let mut field = std::mem::take(&mut self.cl.keys.console_field);
        let r = self.field_draw(&mut field, xadjust + 2 * SMALLCHAR_WIDTH, y, SMALLCHAR_WIDTH, true);
        self.cl.keys.console_field = field;
        r
    }

    /// `Field_VariableSizeDraw` (`Field_Draw` for `size ==
    /// SMALLCHAR_WIDTH`, `Field_BigDraw` for `BIGCHAR_WIDTH`): draws a field
    /// with horizontal scrolling and a blinking cursor. Coordinates are in
    /// pixels for small chars, virtual 640x480 for big ones.
    pub fn field_draw(&mut self, edit: &mut Field, x: i32, y: i32, size: i32, show_cursor: bool) -> Q3Result<()> {
        let chars: Vec<char> = edit.buffer.chars().collect();
        let len = chars.len() + 1;
        let mut draw_len = edit.width_in_chars;
        // guarantee that the cursor will be visible
        let prestep = if len <= draw_len {
            0
        } else {
            if edit.scroll + draw_len > len {
                edit.scroll = len - draw_len;
            }
            edit.scroll
        };
        if prestep + draw_len > len {
            draw_len = len - prestep;
        }
        if draw_len >= q3_shared::MAX_STRING_CHARS {
            q3_common::drop_error!("drawLen >= MAX_STRING_CHARS");
        }
        // the visible part (the extra slot is the terminator)
        let end = (prestep + draw_len).min(chars.len());
        let s: String = chars[prestep.min(end)..end].iter().collect();

        if size == SMALLCHAR_WIDTH {
            self.scr_draw_small_string_ext(x, y, &s, [1.0; 4], false);
        } else {
            // big string with drop shadow
            self.scr_draw_big_string_color(x, y, &s, [1.0; 4], false);
        }

        if !show_cursor || (self.cl.cls.realtime >> 8) & 1 != 0 {
            return Ok(()); // off blink
        }
        let cursor_char = if self.cl.keys.overstrike { 11 } else { 10 };
        // color codes take no room on screen
        let i = draw_len as i32 - (q3_shared::strings::print_strlen(&s) as i32 + 1);
        let cx = x + (edit.cursor as i32 - prestep as i32 - i) * size;
        if size == SMALLCHAR_WIDTH {
            self.scr_draw_small_char(cx, y, cursor_char);
        } else {
            let s = char::from(cursor_char as u8).to_string();
            self.scr_draw_big_string_color(cx, y, &s, [1.0; 4], false);
        }
        Ok(())
    }

    /// `Con_DrawNotify`: the last few lines of output, transparently over
    /// the top of the game view, and the chat line.
    pub fn con_draw_notify(&mut self) -> Q3Result<()> {
        let mut current_color = WHITE as usize;
        self.cl.re.set_color(Some(G_COLOR_TABLE[current_color]));
        let notifytime = self.cl.con.cvars.as_ref().map_or(3.0, |c| c.notifytime.value());
        let x_offset = self.cl.con.cvars.as_ref().map_or(0, |c| c.con_x_offset.integer());
        let catchers = self.cl.cls.key_catchers;

        let mut v = 0;
        let current = self.cl.con.current;
        for i in current - NUM_CON_TIMES as i32 + 1..=current {
            if i < 0 {
                continue;
            }
            let time = self.cl.con.times[i as usize % NUM_CON_TIMES];
            if time == 0 {
                continue;
            }
            if (self.cl.cls.realtime - time) as f32 > notifytime * 1000.0 {
                continue;
            }
            if self.cl.cl.snap.ps.pm_type != PM_INTERMISSION && catchers & (KEYCATCH_UI | KEYCATCH_CGAME) != 0 {
                continue;
            }
            let line = self.cl.con.line(i).to_vec();
            let xadjust = self.cl.con.xadjust as i32;
            for (x, &c) in line.iter().enumerate() {
                if c & 0x1fff == b' ' as u16 {
                    continue;
                }
                if cell_color(c) != current_color {
                    current_color = cell_color(c);
                    self.cl.re.set_color(Some(G_COLOR_TABLE[current_color]));
                }
                self.scr_draw_small_char(x_offset + xadjust + (x as i32 + 1) * SMALLCHAR_WIDTH, v, (c & 0x1fff) as i32);
            }
            v += SMALLCHAR_HEIGHT;
        }
        self.cl.re.set_color(None);

        if catchers & (KEYCATCH_UI | KEYCATCH_CGAME) != 0 {
            return Ok(());
        }

        // the chat line
        if catchers & KEYCATCH_MESSAGE != 0 {
            let skip = if self.cl.keys.chat_team {
                self.scr_draw_big_string_color(8, v, "say_team:", [1.0; 4], false);
                11
            } else {
                self.scr_draw_big_string_color(8, v, "say:", [1.0; 4], false);
                5
            };
            let mut field = std::mem::take(&mut self.cl.keys.chat_field);
            let r = self.field_draw(&mut field, skip * BIGCHAR_WIDTH, v, BIGCHAR_WIDTH, true);
            self.cl.keys.chat_field = field;
            r?;
        }
        Ok(())
    }

    /// `Con_DrawSolidConsole`: the console with its solid background,
    /// `frac` of the screen high.
    pub fn con_draw_solid_console(&mut self, frac: f32) -> Q3Result<()> {
        let vid_width = self.cl.cls.glconfig.vid_width;
        let vid_height = self.cl.cls.glconfig.vid_height;
        let lines = ((vid_height as f32 * frac) as i32).min(vid_height);
        if lines <= 0 {
            return Ok(());
        }

        // on wide screens the text is centered
        self.cl.con.xadjust = self.scr_adjust_from_640(0.0, 0.0, 0.0, 0.0).0;

        // the background
        let mut y = (frac * SCREEN_HEIGHT as f32 - 2.0) as i32;
        if y < 1 {
            y = 0;
        } else {
            let shader = self.cl.cls.console_shader;
            self.scr_draw_pic(0.0, 0.0, SCREEN_WIDTH as f32, y as f32, shader);
        }
        self.scr_fill_rect(0.0, y as f32, SCREEN_WIDTH as f32, 2.0, Some([1.0, 0.0, 0.0, 1.0]));

        // the version number
        self.cl.re.set_color(Some(G_COLOR_TABLE[1]));
        let version = q3_common::product::get().console_version;
        let n = version.len() as i32;
        for (x, c) in version.bytes().enumerate() {
            self.scr_draw_small_char(
                vid_width - (n - x as i32) * SMALLCHAR_WIDTH,
                lines - (SMALLCHAR_HEIGHT + SMALLCHAR_HEIGHT / 2),
                c as i32,
            );
        }

        // the text
        self.cl.con.vislines = lines;
        let mut rows = (lines - SMALLCHAR_WIDTH) / SMALLCHAR_WIDTH;
        let mut y = lines - SMALLCHAR_HEIGHT * 3;
        let xadjust = self.cl.con.xadjust as i32;
        let (linewidth, current, display, totallines) =
            (self.cl.con.linewidth, self.cl.con.current, self.cl.con.display, self.cl.con.totallines);

        // arrows show the buffer is backscrolled
        if display != current {
            self.cl.re.set_color(Some(G_COLOR_TABLE[1]));
            for x in (0..linewidth).step_by(4) {
                self.scr_draw_small_char(xadjust + (x + 1) * SMALLCHAR_WIDTH, y, '^' as i32);
            }
            y -= SMALLCHAR_HEIGHT;
            rows -= 1;
        }

        let mut row = display;
        if self.cl.con.x == 0 {
            row -= 1;
        }
        let mut current_color = WHITE as usize;
        self.cl.re.set_color(Some(G_COLOR_TABLE[current_color]));
        // draw from the bottom up
        for _ in 0..rows {
            if row < 0 {
                break;
            }
            if current - row < totallines {
                let line = self.cl.con.line(row).to_vec();
                for (x, &c) in line.iter().enumerate() {
                    if c & 0x1fff == b' ' as u16 {
                        continue;
                    }
                    if cell_color(c) != current_color {
                        current_color = cell_color(c);
                        self.cl.re.set_color(Some(G_COLOR_TABLE[current_color]));
                    }
                    self.scr_draw_small_char(xadjust + (x as i32 + 1) * SMALLCHAR_WIDTH, y, (c & 0x1fff) as i32);
                }
            }
            // else past the scrollback wrap point
            y -= SMALLCHAR_HEIGHT;
            row -= 1;
        }

        // the input prompt, user text, and cursor
        self.con_draw_input()?;
        self.cl.re.set_color(None);
        Ok(())
    }

    /// `Con_DrawConsole`.
    pub fn con_draw_console(&mut self) -> Q3Result<()> {
        // check for console width changes from a vid mode change
        let vid_width = self.cl.cls.glconfig.vid_width;
        self.cl.con.check_resize(vid_width);

        // if disconnected, render the console full screen
        if self.cl.cls.state == ConnState::Disconnected
            && self.cl.cls.key_catchers & (KEYCATCH_UI | KEYCATCH_CGAME) == 0
        {
            return self.con_draw_solid_console(1.0);
        }
        if self.cl.con.display_frac != 0.0 {
            let frac = self.cl.con.display_frac;
            self.con_draw_solid_console(frac)
        } else if self.cl.cls.state == ConnState::Active {
            // draw notify lines
            self.con_draw_notify()
        } else {
            Ok(())
        }
    }

    /// `Con_Close`.
    pub fn con_close(&mut self) {
        if !self.cl.con.cvars.as_ref().is_some_and(|c| c.cl_running.integer() != 0) {
            return;
        }
        self.cl.keys.console_field.clear();
        self.cl.con.clear_notify();
        self.cl.cls.key_catchers &= !KEYCATCH_CONSOLE;
        self.cl.con.final_frac = 0.0; // none visible
        self.cl.con.display_frac = 0.0;
    }

    /// `Con_PageUp` / `Con_PageDown` / `Con_Top` / `Con_Bottom`.
    pub fn con_scroll(&mut self, how: ConScroll) {
        let con = &mut self.cl.con;
        match how {
            ConScroll::PageUp => con.page_up(),
            ConScroll::PageDown => con.page_down(),
            ConScroll::Top => con.top(),
            ConScroll::Bottom => con.bottom(),
        }
    }

    /// The console key handler (`Console_Key`, cl_keys.c): history,
    /// scrollback, completion and the edit line.
    pub fn console_key(&mut self, key: i32) -> Q3Result<()> {
        let ctrl = self.cl.keys.keys[K_CTRL as usize].down;
        let shift = self.cl.keys.keys[K_SHIFT as usize].down;
        let lower = if (b'A' as i32..=b'Z' as i32).contains(&key) { key + 32 } else { key };

        // ctrl-L clears the screen
        if key == 'l' as i32 && ctrl {
            self.com.cbuf.add_text("clear\n");
            return Ok(());
        }

        // enter finishes the line
        if key == K_ENTER || key == K_KP_ENTER {
            let field = &mut self.cl.keys.console_field;
            // outside a game every line is a command: prepend a slash
            if self.cl.cls.state != ConnState::Active && !field.buffer.starts_with(['\\', '/']) {
                field.buffer.insert(0, '\\');
                field.cursor += 1;
            }
            com_printf!("]{}\n", field.buffer);

            // a leading slash is an explicit command
            if field.buffer.starts_with(['\\', '/']) {
                let cmd = field.buffer[1..].to_owned();
                self.com.cbuf.add_text(&cmd);
                self.com.cbuf.add_text("\n");
            } else if field.buffer.is_empty() {
                // empty lines just scroll the console without adding to history
                return Ok(());
            } else {
                // other text is a chat message
                let text = format!("cmd say {}\n", field.buffer);
                self.com.cbuf.add_text(&text);
            }

            // copy the line to the history buffer
            let keys = &mut self.cl.keys;
            keys.history[keys.next_history_line as usize % COMMAND_HISTORY] = keys.console_field.clone();
            keys.next_history_line += 1;
            keys.history_line = keys.next_history_line;
            keys.console_field = Field::with_width(keys.console_field_width);

            if self.cl.cls.state == ConnState::Disconnected {
                // force an update, because the command may take some time
                self.scr_update_screen()?;
            }
            return Ok(());
        }

        // command completion
        if key == K_TAB {
            let mut names: Vec<String> = self.com.cmds.names().map(str::to_owned).collect();
            names.extend(self.com.cvars.iter().map(|v| v.name().to_owned()));
            let matches = self.cl.keys.console_field.complete_command(names.iter().map(String::as_str));
            if !matches.is_empty() {
                com_printf!("]{}\n", self.cl.keys.console_field.buffer);
                for m in matches {
                    com_printf!("    {}\n", m);
                }
            }
            return Ok(());
        }

        // command history (ctrl-p ctrl-n for unix style)
        if (key == K_MWHEELUP && shift) || key == K_UPARROW || key == K_KP_UPARROW || (lower == 'p' as i32 && ctrl) {
            let keys = &mut self.cl.keys;
            if keys.next_history_line - keys.history_line < COMMAND_HISTORY as i32 && keys.history_line > 0 {
                keys.history_line -= 1;
            }
            keys.console_field = keys.history[keys.history_line as usize % COMMAND_HISTORY].clone();
            return Ok(());
        }
        if (key == K_MWHEELDOWN && shift) || key == K_DOWNARROW || key == K_KP_DOWNARROW || (lower == 'n' as i32 && ctrl)
        {
            let keys = &mut self.cl.keys;
            if keys.history_line == keys.next_history_line {
                return Ok(());
            }
            keys.history_line += 1;
            keys.console_field = keys.history[keys.history_line as usize % COMMAND_HISTORY].clone();
            return Ok(());
        }

        // console scrolling
        let con = &mut self.cl.con;
        match key {
            K_PGUP => con.page_up(),
            K_PGDN => con.page_down(),
            K_MWHEELUP => {
                // hold ctrl to accelerate scrolling
                for _ in 0..if ctrl { 3 } else { 1 } {
                    con.page_up();
                }
            }
            K_MWHEELDOWN => {
                for _ in 0..if ctrl { 3 } else { 1 } {
                    con.page_down();
                }
            }
            K_HOME if ctrl => con.top(),
            K_END if ctrl => con.bottom(),
            // pass to the normal editline routine
            _ => self.cl.keys.console_field_key_down(key),
        }
        Ok(())
    }

    /// The chat field key handler (`Message_Key`, cl_keys.c).
    pub fn message_key(&mut self, key: i32) -> Q3Result<()> {
        if key == K_ESCAPE {
            self.cl.cls.key_catchers &= !KEYCATCH_MESSAGE;
            self.cl.keys.chat_field.clear();
            return Ok(());
        }
        if key == K_ENTER || key == K_KP_ENTER {
            let keys = &self.cl.keys;
            if !keys.chat_field.buffer.is_empty() && self.cl.cls.state == ConnState::Active {
                let text = &keys.chat_field.buffer;
                let cmd = if keys.chat_player_num != -1 {
                    format!("tell {} \"{}\"\n", keys.chat_player_num, text)
                } else if keys.chat_team {
                    format!("say_team \"{text}\"\n")
                } else {
                    format!("say \"{text}\"\n")
                };
                self.cl.add_reliable_command(&cmd)?;
            }
            self.cl.cls.key_catchers &= !KEYCATCH_MESSAGE;
            self.cl.keys.chat_field.clear();
            return Ok(());
        }
        self.cl.keys.chat_field_key_down(key);
        Ok(())
    }
}

/// How `con_scroll` moves the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConScroll {
    PageUp,
    PageDown,
    Top,
    Bottom,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console() -> Console {
        let mut c = Console::default();
        c.print("", 0);
        c
    }

    #[test]
    fn print_and_colors() {
        let mut c = console();
        assert_eq!((c.linewidth, c.totallines), (78, CON_TEXTSIZE as i32 / 78));
        c.print("hello ^1red^7 white\n", 100);
        let l = c.current - 1;
        assert_eq!(c.line_text(l), "hello red white");
        let line = c.line(l);
        assert_eq!(cell_color(line[0]), 7);
        assert_eq!(cell_color(line[6]), 1);
        assert_eq!(cell_color(line[10]), 7);
        assert_eq!(c.x, 0);
        // the notify time is set for the printed line
        assert_eq!(c.times[l as usize % NUM_CON_TIMES], 100);
        // Latin-1 text keeps its byte
        c.print("caf\u{e9}\n", 0);
        assert_eq!(c.line(c.current - 1)[3] & 0x1fff, 0xe9);
        c.print("^2Ёжик\n", 0);
        assert_eq!(c.line_text(c.current - 1), "Ёжик");
        assert_eq!(cell_color(c.line(c.current - 1)[1]), 2);
    }

    #[test]
    fn word_wrap() {
        let mut c = console();
        let word = "x".repeat(70);
        c.print(&format!("{word} abcdefghijkl\n"), 0);
        // the second word doesn't fit and wraps to the next line
        assert_eq!(c.line_text(c.current - 2), word);
        assert_eq!(c.line_text(c.current - 1), "abcdefghijkl");
        // a word longer than the line is broken where its rest fits a line (as in C)
        let long = "y".repeat(100);
        c.print(&format!("{long}\n"), 0);
        assert_eq!(c.line_text(c.current - 2), "y".repeat(23));
        assert_eq!(c.line_text(c.current - 1), "y".repeat(77));
    }

    #[test]
    fn skipnotify_and_scroll() {
        let mut c = console();
        c.print("[skipnotify]quiet\n", 50);
        assert!(c.times.iter().all(|&t| t == 0));
        assert_eq!(c.line_text(c.current - 1), "quiet");
        for i in 0..10 {
            c.print(&format!("line {i}\n"), 0);
        }
        assert_eq!(c.display, c.current);
        c.page_up();
        assert_eq!(c.display, c.current - 2);
        c.page_down();
        c.page_down();
        assert_eq!(c.display, c.current);
        c.top();
        assert_eq!(c.display, c.totallines);
    }

    #[test]
    fn resize_keeps_text() {
        let mut c = console();
        c.print("first\nsecond\n", 0);
        c.check_resize(1280);
        assert_eq!(c.linewidth, 1280 / 8 - 2);
        assert_eq!(c.line_text(c.current - 1), "second");
        assert_eq!(c.line_text(c.current - 2), "first");
        assert!(c.dump_text().starts_with("first\nsecond\n"));
        c.clear();
        assert_eq!(c.dump_text(), "");
    }
}
