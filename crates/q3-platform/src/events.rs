//! The system event queue (`sysEvent_t`, `Sys_GetEvent`, `Com_QueueEvent`).
//!
//! Window and input callbacks of the platform convert what they get into
//! engine events; `Com_EventLoop` pulls them each frame.

use std::collections::VecDeque;

/// `sysEventType_t` (the input part; network packets and console lines
/// have their own paths in the engine).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SysEventKind {
    /// `SE_KEY`: a key or button went down or up. `repeat` marks the
    /// keyboard's auto-repeat (`CL_KeyEvent` counts them; ioq3 drops them
    /// when nothing catches keys, so held keys don't retrigger binds).
    Key { key: i32, down: bool, repeat: bool },
    /// `SE_CHAR`: a typed character from the active keyboard layout.
    Char(i32),
    /// `SE_MOUSE`: relative mouse motion while the mouse is grabbed.
    Mouse { dx: i32, dy: i32 },
    /// The window was closed (ioq3: `SDL_QUIT` → `quit`).
    Quit,
    /// The window's drawable size changed, in pixels.
    Resize { width: i32, height: i32 },
    /// The window gained or lost the keyboard focus (`com_unfocused`).
    Focus(bool),
    /// The window was hidden or shown again (`com_minimized`).
    Minimized(bool),
}

/// `sysEvent_t`: an event with its time in engine milliseconds
/// (`Sys_Milliseconds`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SysEvent {
    pub time: i32,
    pub kind: SysEventKind,
}

/// `eventQueue`: events waiting for `Com_EventLoop`.
#[derive(Debug, Default)]
pub struct EventQueue {
    events: VecDeque<SysEvent>,
}

/// `MAX_QUED_EVENTS`: older events are dropped past this.
pub const MAX_QUEUED_EVENTS: usize = 256;

impl EventQueue {
    /// `Com_QueueEvent` (ioq3: overflowing drops the oldest event).
    pub fn push(&mut self, time: i32, kind: SysEventKind) {
        if self.events.len() >= MAX_QUEUED_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(SysEvent { time, kind });
    }

    /// `Sys_GetEvent`: the next event, oldest first.
    pub fn pop(&mut self) -> Option<SysEvent> {
        self.events.pop_front()
    }

    /// Drops queued mouse motion (`IN_GobbleMotionEvents`).
    pub fn gobble_motion(&mut self) {
        self.events.retain(|e| !matches!(e.kind, SysEventKind::Mouse { .. }));
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifo_with_overflow_and_gobble() {
        let mut q = EventQueue::default();
        for i in 0..MAX_QUEUED_EVENTS as i32 + 2 {
            q.push(i, SysEventKind::Char('a' as i32));
        }
        assert_eq!(q.len(), MAX_QUEUED_EVENTS);
        assert_eq!(q.pop().unwrap().time, 2);
        let mut q = EventQueue::default();
        q.push(1, SysEventKind::Mouse { dx: 1, dy: 2 });
        q.push(2, SysEventKind::Key { key: 13, down: true, repeat: false });
        q.push(3, SysEventKind::Mouse { dx: 3, dy: 4 });
        q.gobble_motion();
        assert_eq!(q.pop().map(|e| e.time), Some(2));
        assert!(q.is_empty());
    }
}
