//! Keyboard and mouse input (`IN_*`).
//!
//! Port of ioq3's `code/sdl/sdl_input.c` (`IN_ProcessEvents`, `IN_Frame`,
//! `IN_ActivateMouse`, `IN_DeactivateMouse`) on top of winit: window and
//! device events become [`SysEvent`]s in the queue `Com_EventLoop` reads.

use winit::dpi::PhysicalPosition;
use winit::event::{DeviceEvent, ElementState, Ime, MouseScrollDelta, WindowEvent};
use winit::window::{CursorGrabMode, Window};

use q3_client::keys::{K_BACKSPACE, K_MWHEELDOWN, K_MWHEELUP};

use crate::events::{EventQueue, SysEvent, SysEventKind};
use crate::keymap::{CONSOLE_KEY, ctrl, mouse_button_to_q3, translate_key};
use crate::window::SharedWindow;

/// Pixel-precise scrolling (trackpads) produces one wheel click per this
/// many pixels.
const WHEEL_PIXELS_PER_CLICK: f64 = 32.0;

/// What `IN_Frame` needs to know about the client this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputFrame {
    /// `in_mouse`: 0 disables the mouse.
    pub mouse_enabled: bool,
    /// `in_nograb` (ioq3): don't grab the pointer in a window.
    pub nograb: bool,
    /// `r_fullscreen`.
    pub fullscreen: bool,
    /// `Key_GetCatcher() & KEYCATCH_CONSOLE`.
    pub console_down: bool,
    /// The client is neither disconnected (main menu) nor active (in game).
    pub loading: bool,
}

/// The input state: the event queue and the mouse grab.
pub struct Input {
    window: SharedWindow,
    queue: EventQueue,
    /// Either control key is down (for `CTRL(key)` char events).
    ctrl_down: bool,
    /// `lastKeyDown`: the text of the console key is swallowed.
    last_key_down: Option<i32>,
    /// `mouseActive`: the pointer is ours and motion becomes mouse events.
    mouse_active: bool,
    /// Whether the pointer is currently grabbed and hidden.
    grabbed: bool,
    focused: bool,
    first_window_event: bool,
    occluded: bool,
    minimized: bool,
    mouse_enabled: bool,
    cursor_inside: bool,
    /// Sub-pixel motion carried to the next event.
    motion_frac: (f64, f64),
    wheel_pixels: f64,
}

impl Input {
    /// `IN_Init`.
    pub fn new(window: SharedWindow) -> Self {
        Input {
            window,
            queue: EventQueue::default(),
            ctrl_down: false,
            last_key_down: None,
            mouse_active: false,
            grabbed: false,
            focused: true,
            first_window_event: false,
            occluded: false,
            minimized: false,
            mouse_enabled: true,
            cursor_inside: false,
            motion_frac: (0.0, 0.0),
            wheel_pixels: 0.0,
        }
    }

    pub(crate) fn owns_window(&self, id: winit::window::WindowId) -> bool {
        self.window.get().is_some_and(|window| window.id() == id)
    }

    /// Let AppKit order the initial window before starting a command-line
    /// map or demo. A hidden or closing window must also make progress.
    pub fn window_ready(&self) -> bool {
        !cfg!(target_os = "macos") || self.first_window_event || self.window.get().is_none()
    }

    /// `Sys_GetEvent`: the next queued event.
    pub fn get_event(&mut self) -> Option<SysEvent> {
        self.queue.pop()
    }

    /// Whether the mouse is active (grabbed for the game).
    pub fn mouse_active(&self) -> bool {
        self.mouse_active
    }

    /// `IN_Frame`: activates or releases the mouse for this frame. In a
    /// window the mouse is released while the console is down, while
    /// loading, and when the window loses the focus; the ui and cgame read
    /// relative motion, so they keep it.
    pub fn frame(&mut self, st: &InputFrame) {
        // AppKit sends occlusion notifications both for miniaturization
        // and for a window covered by another app. SDL only sets
        // com_minimized for a window actually minimized to the Dock.
        let minimized = if cfg!(target_os = "macos") && (self.occluded || !self.focused || self.minimized) {
            self.window.get().and_then(|w| w.is_minimized()).unwrap_or(self.occluded)
        } else {
            self.occluded
        };
        if minimized != self.minimized {
            self.minimized = minimized;
            self.queue.push(0, SysEventKind::Minimized(minimized));
        }
        self.mouse_enabled = st.mouse_enabled;
        let release = self.occluded || (!st.fullscreen && st.console_down) || (!st.fullscreen && st.loading) || !self.focused;
        if release || !st.mouse_enabled {
            self.deactivate_mouse(st.fullscreen);
        } else {
            self.activate_mouse(st.fullscreen, st.nograb);
        }
    }

    /// `IN_Shutdown`: gives the pointer back.
    pub fn shutdown(&mut self) {
        self.deactivate_mouse(false);
    }

    /// `IN_ActivateMouse`.
    fn activate_mouse(&mut self, fullscreen: bool, nograb: bool) {
        let Some(window) = self.window.get() else { return };
        if !self.mouse_active {
            self.queue.gobble_motion();
            self.motion_frac = (0.0, 0.0);
        }
        // in_nograb makes no sense in fullscreen mode
        let grab = fullscreen || !nograb;
        if grab != self.grabbed || !self.mouse_active {
            set_grab(&window, grab);
            self.grabbed = grab;
        }
        self.mouse_active = true;
    }

    /// `IN_DeactivateMouse`.
    fn deactivate_mouse(&mut self, fullscreen: bool) {
        let Some(window) = self.window.get() else {
            self.mouse_active = false;
            return;
        };
        if !self.mouse_active {
            return;
        }
        self.queue.gobble_motion();
        set_grab(&window, false);
        self.grabbed = false;
        // always show the cursor when the mouse is released in a window;
        // don't warp it unless it's inside the window
        if !fullscreen && self.cursor_inside {
            let size = window.inner_size();
            let _ = window.set_cursor_position(PhysicalPosition::new(size.width / 2, size.height / 2));
        }
        self.mouse_active = false;
    }

    /// `IN_ProcessEvents` for a window event.
    ///
    /// Not in SDL (ioq3): winit makes up a press of every key held when
    /// the window gains focus; see [`takes_key_event`].
    pub fn handle_window_event(&mut self, event: &WindowEvent, time: i32) {
        match event {
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                let down = event.state == ElementState::Pressed;
                if !takes_key_event(down, *is_synthetic) {
                    return;
                }
                let key = translate_key(event.physical_key, &event.logical_key);
                let text = if down { event.text.as_deref() } else { None };
                for kind in key_events(key, down, event.repeat, text, self.ctrl_down, &mut self.last_key_down) {
                    self.queue.push(time, kind);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                if self.last_key_down != Some(CONSOLE_KEY) {
                    for c in text_chars(text) {
                        self.queue.push(time, SysEventKind::Char(c));
                    }
                }
            }
            WindowEvent::ModifiersChanged(m) => self.ctrl_down = m.state().control_key(),
            WindowEvent::MouseInput { state, button, .. } if self.mouse_enabled || *state == ElementState::Released => {
                // Release a button held across a change to in_mouse.
                let down = *state == ElementState::Pressed;
                self.queue.push(time, SysEventKind::Key { key: mouse_button_to_q3(*button), down, repeat: false });
            }
            WindowEvent::MouseWheel { delta, .. } if self.mouse_enabled => {
                let clicks = match *delta {
                    // IN_ProcessEvents only emits wheel keys for a vertical delta.
                    MouseScrollDelta::LineDelta(_, 0.0) => (0, 0),
                    MouseScrollDelta::LineDelta(_, y) => (y.signum() as i32, 1),
                    MouseScrollDelta::PixelDelta(p) => {
                        self.wheel_pixels += p.y;
                        let n = (self.wheel_pixels / WHEEL_PIXELS_PER_CLICK).trunc();
                        self.wheel_pixels -= n * WHEEL_PIXELS_PER_CLICK;
                        (n.signum() as i32, n.abs() as usize)
                    }
                };
                if clicks.0 != 0 {
                    let key = if clicks.0 > 0 { K_MWHEELUP } else { K_MWHEELDOWN };
                    for _ in 0..clicks.1 {
                        self.queue.push(time, SysEventKind::Key { key, down: true, repeat: false });
                        self.queue.push(time, SysEventKind::Key { key, down: false, repeat: false });
                    }
                }
            }
            WindowEvent::CloseRequested => {
                self.first_window_event = true;
                self.queue.push(time, SysEventKind::Quit);
            }
            WindowEvent::Resized(size) => {
                let (width, height) = (size.width as i32, size.height as i32);
                self.queue.push(time, SysEventKind::Resize { width, height });
            }
            WindowEvent::Focused(f) => {
                self.focused = *f;
                if !f {
                    self.ctrl_down = false;
                    self.deactivate_mouse(false);
                }
                self.queue.push(time, SysEventKind::Focus(*f));
            }
            WindowEvent::Occluded(o) => {
                self.first_window_event = true;
                self.occluded = *o;
                if *o {
                    self.deactivate_mouse(false);
                }
            }
            WindowEvent::RedrawRequested => self.first_window_event = true,
            WindowEvent::CursorEntered { .. } => self.cursor_inside = true,
            WindowEvent::CursorLeft { .. } => self.cursor_inside = false,
            _ => {}
        }
    }

    /// `IN_ProcessEvents` for a device event: raw mouse motion while the
    /// mouse is active.
    pub fn handle_device_event(&mut self, event: &DeviceEvent, time: i32) {
        if let DeviceEvent::MouseMotion { delta } = event {
            if !self.mouse_active {
                return;
            }
            let x = self.motion_frac.0 + delta.0;
            let y = self.motion_frac.1 + delta.1;
            let (dx, dy) = (x.trunc(), y.trunc());
            self.motion_frac = (x - dx, y - dy);
            if dx != 0.0 || dy != 0.0 {
                self.queue.push(time, SysEventKind::Mouse { dx: dx as i32, dy: dy as i32 });
            }
        }
    }
}

/// Grabs and hides the pointer, or releases and shows it. Locking is
/// relative mode (macOS, Wayland); where only confining exists (Windows,
/// X11) the raw motion still arrives.
fn set_grab(window: &Window, grab: bool) {
    if grab {
        if window.set_cursor_grab(CursorGrabMode::Locked).is_err() {
            let _ = window.set_cursor_grab(CursorGrabMode::Confined);
        }
    } else {
        let _ = window.set_cursor_grab(CursorGrabMode::None);
    }
    window.set_cursor_visible(!grab);
}

/// The events of one keyboard event (`SDL_KEYDOWN`/`SDL_KEYUP` and the
/// `SDL_TEXTINPUT` that follows): the key, then its characters.
///
/// As in ioq3, backspace types `CTRL('h')` and ctrl+letter types the
/// control character (the console's ctrl-v, ctrl-a, ctrl-e, ...), and the
/// console key types nothing.
pub fn key_events(
    key: Option<i32>,
    down: bool,
    repeat: bool,
    text: Option<&str>,
    ctrl_down: bool,
    last_key_down: &mut Option<i32>,
) -> Vec<SysEventKind> {
    let mut out = Vec::new();
    if let Some(key) = key {
        out.push(SysEventKind::Key { key, down, repeat });
    }
    if !down {
        *last_key_down = None;
        return out;
    }
    *last_key_down = key;
    match key {
        Some(K_BACKSPACE) => out.push(SysEventKind::Char(ctrl('h' as i32))),
        Some(k) if ctrl_down && ('a' as i32..='z' as i32).contains(&k) => out.push(SysEventKind::Char(ctrl(k))),
        Some(CONSOLE_KEY) => {}
        _ if ctrl_down => {}
        _ => out.extend(text_chars(text.unwrap_or("")).map(SysEventKind::Char)),
    }
    out
}

/// Characters supported by the retail atlas and the native Cyrillic atlas.
fn text_chars(text: &str) -> impl Iterator<Item = i32> + '_ {
    text.chars().filter(|&c| (' '..='ÿ').contains(&c) && c != '\x7f' || q3_shared::charset::cyrillic_slot(c).is_some()).map(|c| c as i32)
}

/// Whether a key event reaches the game. winit marks as synthetic the
/// presses it makes up for keys already held when the window gains focus,
/// and the releases for keys held when it loses it. The releases are
/// kept, so no key stays down; the presses are dropped: SDL (ioq3) sends
/// none, and in the game any press stops a demo or fires a bind, which
/// typing in another window must not do when the game's window opens.
fn takes_key_event(down: bool, is_synthetic: bool) -> bool {
    !(down && is_synthetic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_client::keys::{K_ENTER, K_SHIFT};

    fn ev(key: Option<i32>, down: bool, text: Option<&str>, ctrl_down: bool) -> Vec<SysEventKind> {
        let mut last = None;
        key_events(key, down, false, text, ctrl_down, &mut last)
    }

    fn key(key: i32, down: bool) -> SysEventKind {
        SysEventKind::Key { key, down, repeat: false }
    }

    #[test]
    fn letters_type_their_layout_text() {
        let a = 'a' as i32;
        assert_eq!(ev(Some(a), true, Some("A"), false), vec![key(a, true), SysEventKind::Char('A' as i32)]);
        assert_eq!(ev(Some(a), false, None, false), vec![key(a, false)]);
        // a key without a number can still type (dead keys, other layouts)
        assert_eq!(ev(Some('a' as i32), true, Some("ф"), false),
            vec![key('a' as i32, true), SysEventKind::Char('ф' as i32)]);
        assert_eq!(ev(Some(CONSOLE_KEY), true, Some("ё"), false), vec![key(CONSOLE_KEY, true)]);
        assert_eq!(ev(None, true, Some("é"), false), vec![SysEventKind::Char(0xe9)]);
        // Unsupported glyphs and control characters are dropped
        assert_eq!(ev(None, true, Some("\u{3b1}\r\t"), false), vec![]);
        assert_eq!(ev(Some(K_ENTER), true, Some("\r"), false), vec![key(K_ENTER, true)]);
        assert_eq!(ev(Some(K_SHIFT), true, None, false), vec![key(K_SHIFT, true)]);
    }

    #[test]
    fn made_up_presses_are_dropped_and_releases_kept() {
        assert!(takes_key_event(true, false));
        assert!(takes_key_event(false, false));
        assert!(takes_key_event(false, true));
        assert!(!takes_key_event(true, true));
    }

    #[test]
    fn ctrl_letters_and_backspace_type_control_characters() {
        let v = 'v' as i32;
        assert_eq!(ev(Some(v), true, Some("\u{16}"), true), vec![key(v, true), SysEventKind::Char(22)]);
        assert_eq!(ev(Some(v), true, Some("v"), true), vec![key(v, true), SysEventKind::Char(22)]);
        assert_eq!(ev(Some(K_BACKSPACE), true, Some("\u{8}"), false), vec![key(K_BACKSPACE, true), SysEventKind::Char(8)]);
        // ctrl with other keys types nothing
        assert_eq!(ev(Some('1' as i32), true, Some("1"), true), vec![key('1' as i32, true)]);
    }

    #[test]
    fn trackpad_scroll_wheel_buttons_and_in_mouse() {
        use winit::event::{DeviceId, MouseButton, TouchPhase};
        let wheel = |delta| WindowEvent::MouseWheel { device_id: DeviceId::dummy(), delta, phase: TouchPhase::Moved };
        let button = |state| WindowEvent::MouseInput { device_id: DeviceId::dummy(), state, button: MouseButton::Left };
        let mut input = Input::new(SharedWindow::default());
        let take = |input: &mut Input| std::iter::from_fn(|| input.get_event().map(|e| e.kind)).collect::<Vec<_>>();
        let half = wheel(MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, WHEEL_PIXELS_PER_CLICK / 2.0)));
        input.handle_window_event(&half, 1);
        assert!(take(&mut input).is_empty());
        input.handle_window_event(&half, 2);
        assert_eq!(take(&mut input), [key(K_MWHEELUP, true), key(K_MWHEELUP, false)]);
        let down = wheel(MouseScrollDelta::LineDelta(0.0, -1.0));
        input.handle_window_event(&wheel(MouseScrollDelta::LineDelta(1.0, 0.0)), 3);
        assert!(take(&mut input).is_empty());
        input.handle_window_event(&down, 3);
        assert_eq!(take(&mut input), [key(K_MWHEELDOWN, true), key(K_MWHEELDOWN, false)]);
        input.handle_window_event(&button(ElementState::Pressed), 4);
        assert_eq!(take(&mut input), [key(q3_client::keys::K_MOUSE1, true)]);
        input.frame(&InputFrame { mouse_enabled: false, nograb: false, fullscreen: false, console_down: false, loading: false });
        input.handle_window_event(&button(ElementState::Released), 5);
        assert_eq!(take(&mut input), [key(q3_client::keys::K_MOUSE1, false)]);
        input.handle_window_event(&button(ElementState::Pressed), 6);
        input.handle_window_event(&down, 7);
        input.handle_device_event(&DeviceEvent::MouseMotion { delta: (8.0, 3.0) }, 8);
        assert!(take(&mut input).is_empty());
    }

    #[test]
    fn the_console_key_types_nothing() {
        let mut last = None;
        let out = key_events(Some(CONSOLE_KEY), true, false, Some("^"), false, &mut last);
        assert_eq!(out, vec![key(CONSOLE_KEY, true)]);
        assert_eq!(last, Some(CONSOLE_KEY));
        key_events(Some(CONSOLE_KEY), false, false, None, false, &mut last);
        assert_eq!(last, None);
    }

    #[test]
    fn repeats_are_marked() {
        let mut last = None;
        let out = key_events(Some('w' as i32), true, true, Some("w"), false, &mut last);
        assert_eq!(out[0], SysEventKind::Key { key: 'w' as i32, down: true, repeat: true });
    }
}
