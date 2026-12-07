//! Bot team commands from chat (port of `code/game/ai_cmd.c`, with
//! `ai_cmd.h`).
//!
//! Not ported yet. Functions take `(g: &mut Game, imp: &mut dyn
//! GameImport, ...)`; this file's statics go in [`State`].

/// ai_cmd.c statics (`notleader[]`).
#[derive(Debug, Default)]
pub struct State {}
