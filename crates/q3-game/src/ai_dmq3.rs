//! Deathmatch bot logic: enemies, goals, weapons, aiming (port of
//! `code/game/ai_dmq3.c`, with `ai_dmq3.h`).
//!
//! Not ported yet. Functions take `(g: &mut Game, imp: &mut dyn
//! GameImport, ...)` like the rest of the crate; the bot state lives in
//! `g.ai_main`, this file's statics in [`State`].

/// ai_dmq3.c statics (`gametype`, `maxclients`, the `bot_*` cvars, flag
/// and obelisk goals, ...).
#[derive(Debug, Default)]
pub struct State {}
