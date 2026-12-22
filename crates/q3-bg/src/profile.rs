//! The rule set the game and cgame run: the original baseq3 rules, or the
//! rules of Ferrovane, the original game of stage 5 (GAME.md).
//!
//! Movement physics is the same in both (the stage 1 behaviour lock).
//! The weapons, items and their numbers differ; the game and cgame ask
//! [`get`] where they do. The `quake3` binary never sets a profile, so the
//! original behaviour and its golden tests are untouched. A process runs
//! one profile: server and client of a local game must agree, and a
//! remote server is the same binary.

use std::sync::atomic::{AtomicU8, Ordering};

/// A rule set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// The original game (retail 1.32 baseq3).
    Baseq3,
    /// Ferrovane (GAME.md).
    Ferrovane,
}

static PROFILE: AtomicU8 = AtomicU8::new(0);

/// Selects the profile of this process, before the game modules start.
pub fn set(profile: Profile) {
    PROFILE.store(profile as u8, Ordering::Relaxed);
}

/// The profile of this process: [`Profile::Baseq3`] unless [`set`] chose
/// another.
pub fn get() -> Profile {
    match PROFILE.load(Ordering::Relaxed) {
        1 => Profile::Ferrovane,
        _ => Profile::Baseq3,
    }
}

/// Whether the Ferrovane rules are in force.
pub fn ferrovane() -> bool {
    get() == Profile::Ferrovane
}
