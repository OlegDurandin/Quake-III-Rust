//! The bot AI node network: seek/battle/respawn states (port of
//! `code/game/ai_dmnet.c`, with `ai_dmnet.h`).
//!
//! Not ported yet. Functions take `(g: &mut Game, imp: &mut dyn
//! GameImport, ...)`; this file's statics go in [`State`].

/// ai_dmnet.c statics (`numnodeswitches`, `nodeswitch[]`).
#[derive(Debug, Default)]
pub struct State {}
