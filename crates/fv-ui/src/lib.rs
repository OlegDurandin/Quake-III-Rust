//! Ferrovane's menus (GAME.md, stage 5): a native ui module behind the
//! engine's [`UiExport`] interface, in place of the original menus.
//!
//! The pages are lists of rows on a 640×480 virtual screen, drawn with the
//! game's dot-matrix character sheet. Keys: arrows, Enter, Escape; the
//! mouse hovers and clicks, the wheel moves the selection. Settings are
//! cvars, read every frame and written when a row changes.

pub mod pages;

use q3_common::error::Q3Result;
use q3_shared::ExecWhen;
use q3_shared::modules::ConnState;
use q3_ui::{UiExport, UiImport, ui_menu};

use pages::{Action, Page, Row};

/// Key numbers (`keyNum_t`, keycodes.h).
pub mod keys {
    pub const K_TAB: i32 = 9;
    pub const K_ENTER: i32 = 13;
    pub const K_ESCAPE: i32 = 27;
    pub const K_BACKSPACE: i32 = 127;
    pub const K_UPARROW: i32 = 132;
    pub const K_DOWNARROW: i32 = 133;
    pub const K_LEFTARROW: i32 = 134;
    pub const K_RIGHTARROW: i32 = 135;
    pub const K_KP_ENTER: i32 = 169;
    pub const K_MOUSE1: i32 = 178;
    pub const K_MOUSE2: i32 = 179;
    pub const K_MWHEELDOWN: i32 = 183;
    pub const K_MWHEELUP: i32 = 184;
    pub const K_LAST_KEY: i32 = 233;
    pub const K_CHAR_FLAG: i32 = 1024;
}

/// `KEYCATCH_UI`.
const KEYCATCH_UI: i32 = 0x0002;

/// The virtual screen.
pub const VIRTUAL_W: f32 = 640.0;
pub const VIRTUAL_H: f32 = 480.0;

/// Where the rows of a page are: left edge, first baseline, row pitch,
/// character size and the column of the values.
pub const ROWS_X: f32 = 72.0;
pub const ROWS_Y: f32 = 176.0;
pub const ROW_PITCH: f32 = 26.0;
pub const CHAR_W: f32 = 11.0;
pub const CHAR_H: f32 = 18.0;
pub const VALUE_X: f32 = 360.0;

/// Colours: molten amber for what is selected, cool grey for the rest.
pub const AMBER: [f32; 4] = [1.0, 0.62, 0.18, 1.0];
pub const DIM: [f32; 4] = [0.62, 0.66, 0.70, 1.0];
pub const PALE: [f32; 4] = [0.85, 0.88, 0.90, 1.0];

/// Maps the 640×480 virtual screen into the window, keeping its aspect
/// and centring it (the background still fills the window).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub scale: f32,
    pub x0: f32,
    pub y0: f32,
    pub width: f32,
    pub height: f32,
}

impl Screen {
    /// The mapping for a window of `width`×`height` pixels.
    pub fn new(width: i32, height: i32) -> Screen {
        let (w, h) = (width.max(1) as f32, height.max(1) as f32);
        let scale = (w / VIRTUAL_W).min(h / VIRTUAL_H);
        Screen { scale, x0: (w - VIRTUAL_W * scale) * 0.5, y0: (h - VIRTUAL_H * scale) * 0.5, width: w, height: h }
    }

    /// A virtual rectangle in pixels.
    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        (self.x0 + x * self.scale, self.y0 + y * self.scale, w * self.scale, h * self.scale)
    }
}

/// The row of a page under the virtual point (`x`, `y`), if any.
pub fn row_at(rows: usize, x: f32, y: f32) -> Option<usize> {
    if !(ROWS_X - 16.0..VIRTUAL_W - 40.0).contains(&x) {
        return None;
    }
    let i = ((y - ROWS_Y + ROW_PITCH * 0.5 + CHAR_H * 0.5) / ROW_PITCH).floor();
    (i >= 0.0 && (i as usize) < rows).then_some(i as usize)
}

/// Shaders and sounds the menus use.
#[derive(Debug, Default, Clone, Copy)]
struct Media {
    chars: i32,
    white: i32,
    back: i32,
    move_sound: i32,
    select_sound: i32,
}

/// The ui module.
#[derive(Debug)]
pub struct Ui {
    media: Media,
    screen: Screen,
    /// The open pages, the active one last.
    stack: Vec<Page>,
    /// The selected row of each open page.
    selected: Vec<usize>,
    /// Whether the menus cover the screen (opened from the main menu,
    /// not over a running game).
    fullscreen: bool,
    /// The mouse cursor on the virtual screen.
    cursor: (f32, f32),
    realtime: i32,
    /// The match being set up.
    pub setup: pages::MatchSetup,
    /// The control waiting for a key, if any (its row on the controls page).
    binding: Option<usize>,
}

impl Default for Ui {
    fn default() -> Ui {
        Ui {
            media: Media::default(),
            screen: Screen::new(640, 480),
            stack: Vec::new(),
            selected: Vec::new(),
            fullscreen: false,
            cursor: (VIRTUAL_W * 0.5, VIRTUAL_H * 0.5),
            realtime: 0,
            setup: pages::MatchSetup::default(),
            binding: None,
        }
    }
}

impl Ui {
    /// A ui module, made at every `CL_InitUI`.
    pub fn new() -> Ui {
        Ui::default()
    }

    fn open(&mut self, page: Page) {
        self.stack.push(page);
        self.selected.push(0);
    }

    fn back(&mut self, imp: &mut dyn UiImport) {
        if self.stack.len() > 1 {
            self.stack.pop();
            self.selected.pop();
        } else if self.stack.last() == Some(&Page::InGame) {
            self.close(imp);
        }
    }

    /// `UI_ForceMenuOff`.
    fn close(&mut self, imp: &mut dyn UiImport) {
        self.stack.clear();
        self.selected.clear();
        self.binding = None;
        let catcher = imp.key_get_catcher();
        imp.key_set_catcher(catcher & !KEYCATCH_UI);
        imp.cvar_set("cl_paused", "0");
    }

    fn page(&self) -> Option<Page> {
        self.stack.last().copied()
    }

    fn rows(&self, imp: &mut dyn UiImport) -> Vec<Row> {
        match self.page() {
            Some(p) => pages::rows(p, &self.setup, imp),
            None => Vec::new(),
        }
    }

    fn play(&self, imp: &mut dyn UiImport, sound: i32) {
        if sound != 0 {
            imp.s_start_local_sound(sound, 0).ok();
        }
    }

    /// Moves the selection by `by` rows, skipping labels.
    fn step(&mut self, imp: &mut dyn UiImport, by: i32) {
        let rows = self.rows(imp);
        let Some(sel) = self.selected.last_mut() else { return };
        if rows.is_empty() {
            return;
        }
        let n = rows.len() as i32;
        let mut i = *sel as i32;
        for _ in 0..n {
            i = (i + by).rem_euclid(n);
            if rows[i as usize].action != Action::None {
                break;
            }
        }
        if *sel != i as usize {
            *sel = i as usize;
            self.play(imp, self.media.move_sound);
        }
    }

    /// Runs the selected row's action; `dir` is +1 / -1 for value rows
    /// (Enter and a click go forward).
    fn activate(&mut self, imp: &mut dyn UiImport, dir: i32) {
        let rows = self.rows(imp);
        let Some(&sel) = self.selected.last() else { return };
        let Some(row) = rows.get(sel) else { return };
        let action = row.action.clone();
        match action {
            Action::None => return,
            Action::Open(p) => self.open(p),
            Action::Back => self.back(imp),
            Action::Resume => self.close(imp),
            Action::Cycle(setting) => pages::cycle(setting, dir, &mut self.setup, imp),
            Action::Bind(_) => self.binding = Some(sel),
            Action::Begin => {
                let text = pages::begin_commands(&self.setup, imp);
                self.close(imp);
                imp.cmd_execute_text(ExecWhen::Append, &text);
            }
            Action::Command(c) => imp.cmd_execute_text(ExecWhen::Append, &format!("{c}\n")),
        }
        self.play(imp, self.media.select_sound);
    }

    /// Draws `text` with its first character's baseline at `[x, y]`, each
    /// character `[.., .., w, h]`.
    fn draw_text(&self, imp: &mut dyn UiImport, [x, y, w, h]: [f32; 4], text: &str, color: [f32; 4]) {
        imp.r_set_color(Some(color));
        for (i, c) in text.bytes().enumerate() {
            if c == b' ' {
                continue;
            }
            let (col, row) = ((c & 15) as f32 * 0.0625, (c >> 4) as f32 * 0.0625);
            let (px, py, pw, ph) = self.screen.rect(x + i as f32 * w, y - h, w, h);
            imp.r_draw_stretch_pic(px, py, pw, ph, col, row, col + 0.0625, row + 0.0625, self.media.chars);
        }
        imp.r_set_color(None);
    }

    fn fill(&self, imp: &mut dyn UiImport, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        imp.r_set_color(Some(color));
        let (px, py, pw, ph) = self.screen.rect(x, y, w, h);
        imp.r_draw_stretch_pic(px, py, pw, ph, 0.0, 0.0, 1.0, 1.0, self.media.white);
        imp.r_set_color(None);
    }

    fn draw_background(&self, imp: &mut dyn UiImport, dim: bool) {
        if dim {
            imp.r_set_color(Some([0.0, 0.0, 0.0, 0.6]));
            imp.r_draw_stretch_pic(0.0, 0.0, self.screen.width, self.screen.height, 0.0, 0.0, 1.0, 1.0, self.media.white);
            imp.r_set_color(None);
        } else {
            imp.r_draw_stretch_pic(0.0, 0.0, self.screen.width, self.screen.height, 0.0, 0.0, 1.0, 1.0, self.media.back);
        }
    }

    fn draw_title(&self, imp: &mut dyn UiImport, subtitle: &str) {
        let title = ferro_title();
        let (w, h) = (34.0, 52.0);
        let x = (VIRTUAL_W - w * title.len() as f32) * 0.5;
        // a soft furnace glow behind the letters, then the letters
        let pulse = 0.85 + 0.15 * ((self.realtime as f32) * 0.002).sin();
        self.draw_text(imp, [x + 2.0, 104.0, w, h], title, [0.5 * pulse, 0.16 * pulse, 0.02, 0.6]);
        self.draw_text(imp, [x, 102.0, w, h], title, [AMBER[0], AMBER[1] * pulse, AMBER[2], 1.0]);
        let sx = (VIRTUAL_W - 9.0 * subtitle.len() as f32) * 0.5;
        self.draw_text(imp, [sx, 128.0, 9.0, 14.0], subtitle, DIM);
        self.fill(imp, ROWS_X - 16.0, 142.0, VIRTUAL_W - 2.0 * (ROWS_X - 16.0), 2.0, [0.9, 0.45, 0.1, 0.7]);
    }

    fn draw_page(&self, imp: &mut dyn UiImport, page: Page) {
        self.draw_title(imp, page.subtitle());
        let rows = self.rows(imp);
        let sel = self.selected.last().copied().unwrap_or(0);
        for (i, row) in rows.iter().enumerate() {
            let y = ROWS_Y + i as f32 * ROW_PITCH;
            let selected = i == sel && row.action != Action::None;
            let color = if row.action == Action::None { PALE } else if selected { AMBER } else { DIM };
            if selected {
                // a lit bar at the left of the selected row
                self.fill(imp, ROWS_X - 16.0, y - CHAR_H, 6.0, CHAR_H, AMBER);
            }
            self.draw_text(imp, [ROWS_X, y, CHAR_W, CHAR_H], &row.label, color);
            let value = if self.binding == Some(i) && selected {
                if (self.realtime / 300) % 2 == 0 { "press a key".to_owned() } else { String::new() }
            } else {
                row.value.clone()
            };
            if !value.is_empty() {
                let shown = if matches!(row.action, Action::Cycle(_)) && selected { format!("< {value} >") } else { value };
                self.draw_text(imp, [VALUE_X, y, CHAR_W, CHAR_H], &shown, color);
            }
        }
        if let Some(hint) = page.hint(self.binding.is_some()) {
            let x = (VIRTUAL_W - 8.0 * hint.len() as f32) * 0.5;
            self.draw_text(imp, [x, VIRTUAL_H - 24.0, 8.0, 12.0], hint, DIM);
        }
    }

    fn draw_cursor(&self, imp: &mut dyn UiImport) {
        let (x, y) = self.cursor;
        self.fill(imp, x - 1.0, y - 1.0, 9.0, 9.0, [0.0, 0.0, 0.0, 0.6]);
        self.fill(imp, x, y, 7.0, 7.0, AMBER);
    }

    fn key_binding(&mut self, imp: &mut dyn UiImport, key: i32) {
        let Some(sel) = self.binding.take() else { return };
        let rows = self.rows(imp);
        let Some(Action::Bind(command)) = rows.get(sel).map(|r| r.action.clone()) else { return };
        match key {
            keys::K_ESCAPE => {}
            keys::K_BACKSPACE => {
                for k in pages::keys_bound_to(imp, &command) {
                    imp.key_set_binding(k, "");
                }
            }
            _ => {
                let bound = pages::keys_bound_to(imp, &command);
                if bound.len() >= 2 {
                    for k in bound {
                        imp.key_set_binding(k, "");
                    }
                }
                imp.key_set_binding(key, &command);
            }
        }
        self.play(imp, self.media.select_sound);
    }
}

/// The title drawn at the top of every page.
pub fn ferro_title() -> &'static str {
    "FERROVANE"
}

impl UiExport for Ui {
    fn init(&mut self, imp: &mut dyn UiImport, _in_game_load: bool) -> Q3Result<()> {
        let gl = imp.get_glconfig();
        self.screen = Screen::new(gl.vid_width, gl.vid_height);
        self.media.chars = imp.r_register_shader_no_mip("gfx/2d/bigchars")?;
        self.media.white = imp.r_register_shader_no_mip("white")?;
        self.media.back = imp.r_register_shader_no_mip("fv/menuback")?;
        self.media.move_sound = imp.s_register_sound("sound/fv/ui_move.wav", false)?;
        self.media.select_sound = imp.s_register_sound("sound/fv/ui_select.wav", false)?;
        self.setup = pages::MatchSetup::from_cvars(imp);
        Ok(())
    }

    fn shutdown(&mut self, _imp: &mut dyn UiImport) -> Q3Result<()> {
        Ok(())
    }

    fn key_event(&mut self, imp: &mut dyn UiImport, key: i32, down: bool) -> Q3Result<()> {
        if !down || key & keys::K_CHAR_FLAG != 0 || self.stack.is_empty() {
            return Ok(());
        }
        if self.binding.is_some() {
            self.key_binding(imp, key);
            return Ok(());
        }
        match key {
            keys::K_ESCAPE | keys::K_MOUSE2 if key == keys::K_ESCAPE || !self.on_value_row(imp) => self.back(imp),
            keys::K_UPARROW | keys::K_MWHEELUP => self.step(imp, -1),
            keys::K_DOWNARROW | keys::K_MWHEELDOWN | keys::K_TAB => self.step(imp, 1),
            keys::K_LEFTARROW => self.cycle_selected(imp, -1),
            keys::K_RIGHTARROW => self.cycle_selected(imp, 1),
            keys::K_ENTER | keys::K_KP_ENTER => self.activate(imp, 1),
            keys::K_MOUSE1 | keys::K_MOUSE2 => {
                let rows = self.rows(imp);
                if let Some(i) = row_at(rows.len(), self.cursor.0, self.cursor.1)
                    && rows[i].action != Action::None
                {
                    if let Some(sel) = self.selected.last_mut() {
                        *sel = i;
                    }
                    self.activate(imp, if key == keys::K_MOUSE1 { 1 } else { -1 });
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn mouse_event(&mut self, imp: &mut dyn UiImport, dx: i32, dy: i32) -> Q3Result<()> {
        let k = 1.0 / self.screen.scale.max(0.01);
        self.cursor.0 = (self.cursor.0 + dx as f32 * k).clamp(0.0, VIRTUAL_W);
        self.cursor.1 = (self.cursor.1 + dy as f32 * k).clamp(0.0, VIRTUAL_H);
        let rows = self.rows(imp);
        if let Some(i) = row_at(rows.len(), self.cursor.0, self.cursor.1)
            && rows[i].action != Action::None
            && self.binding.is_none()
            && let Some(sel) = self.selected.last_mut()
            && *sel != i
        {
            *sel = i;
            self.play(imp, self.media.move_sound);
        }
        Ok(())
    }

    fn refresh(&mut self, imp: &mut dyn UiImport, realtime: i32) -> Q3Result<()> {
        self.realtime = realtime;
        if imp.key_get_catcher() & KEYCATCH_UI == 0 {
            return Ok(());
        }
        let Some(page) = self.page() else { return Ok(()) };
        // a page opened with a row on a label moves to the first real row
        let rows = self.rows(imp);
        if let Some(sel) = self.selected.last()
            && rows.get(*sel).is_some_and(|r| r.action == Action::None)
        {
            self.step(imp, 1);
        }
        self.draw_background(imp, !self.fullscreen);
        self.draw_page(imp, page);
        self.draw_cursor(imp);
        Ok(())
    }

    fn is_fullscreen(&mut self, _imp: &mut dyn UiImport) -> Q3Result<bool> {
        Ok(self.fullscreen && !self.stack.is_empty())
    }

    fn set_active_menu(&mut self, imp: &mut dyn UiImport, menu: i32) -> Q3Result<()> {
        self.stack.clear();
        self.selected.clear();
        self.binding = None;
        match menu {
            ui_menu::UIMENU_NONE => {
                self.close(imp);
                return Ok(());
            }
            ui_menu::UIMENU_INGAME => {
                self.fullscreen = false;
                imp.cvar_set("cl_paused", "1");
                self.open(Page::InGame);
            }
            _ => {
                self.fullscreen = true;
                self.open(Page::Main);
                imp.s_start_background_track("music/fv_theme.wav", "music/fv_theme.wav");
            }
        }
        imp.key_set_catcher(KEYCATCH_UI);
        Ok(())
    }

    fn console_command(&mut self, _imp: &mut dyn UiImport, _realtime: i32) -> Q3Result<bool> {
        Ok(false)
    }

    fn draw_connect_screen(&mut self, imp: &mut dyn UiImport, overlay: bool) -> Q3Result<()> {
        if overlay {
            return Ok(());
        }
        let gl = imp.get_glconfig();
        self.screen = Screen::new(gl.vid_width, gl.vid_height);
        self.draw_background(imp, false);
        let state = imp.get_client_state();
        let what = match state.conn_state {
            ConnState::Connecting | ConnState::Challenging | ConnState::Connected => "Connecting",
            _ => "Preparing the trial",
        };
        self.draw_title(imp, "the foundry trials");
        let dots = ".".repeat(((self.realtime / 400) % 4) as usize);
        let text = format!("{what}{dots}");
        self.draw_text(imp, [ROWS_X, 240.0, CHAR_W, CHAR_H], &text, AMBER);
        if !state.message_string.is_empty() {
            self.draw_text(imp, [ROWS_X, 270.0, 8.0, 12.0], &state.message_string, DIM);
        }
        Ok(())
    }

    fn has_unique_cdkey(&mut self, _imp: &mut dyn UiImport) -> Q3Result<bool> {
        Ok(true)
    }
}

impl Ui {
    fn on_value_row(&self, imp: &mut dyn UiImport) -> bool {
        let rows = self.rows(imp);
        let (x, y) = self.cursor;
        row_at(rows.len(), x, y).is_some_and(|i| matches!(rows[i].action, Action::Cycle(_)))
    }

    fn cycle_selected(&mut self, imp: &mut dyn UiImport, dir: i32) {
        let rows = self.rows(imp);
        let Some(&sel) = self.selected.last() else { return };
        if let Some(Row { action: Action::Cycle(s), .. }) = rows.get(sel) {
            pages::cycle(*s, dir, &mut self.setup, imp);
            self.play(imp, self.media.move_sound);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_keeps_the_aspect_and_centres() {
        let s = Screen::new(2560, 1440);
        assert_eq!(s.scale, 3.0);
        assert_eq!(s.y0, 0.0);
        assert_eq!(s.x0, (2560.0 - 1920.0) / 2.0);
        assert_eq!(s.rect(0.0, 0.0, 640.0, 480.0), (320.0, 0.0, 1920.0, 1440.0));
    }

    #[test]
    fn rows_are_hit_by_their_text() {
        // the baseline of row 1, half a character above it
        let y = ROWS_Y + ROW_PITCH - CHAR_H * 0.5;
        assert_eq!(row_at(4, ROWS_X + 10.0, y), Some(1));
        assert_eq!(row_at(4, ROWS_X + 10.0, ROWS_Y - CHAR_H * 0.5), Some(0));
        assert_eq!(row_at(4, ROWS_X + 10.0, ROWS_Y + 10.0 * ROW_PITCH), None);
        assert_eq!(row_at(4, 4.0, y), None);
    }
}
