//! Single player tournament end: postgame info and the victory podium
//! (port of `code/game/g_arenas.c`).

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_arenas.c statics (`podium1..3`, `podium`, `offsetFirst`...).
#[derive(Debug, Default)]
pub struct State {}

/// `UpdateTournamentInfo`.
pub fn update_tournament_info(_g: &mut Game, _imp: &mut dyn GameImport) {
    // TODO port
}

/// `SpawnModelsOnVictoryPads`.
pub fn spawn_models_on_victory_pads(_g: &mut Game, _imp: &mut dyn GameImport) -> Q3Result<()> {
    Ok(()) // TODO port
}

/// `Svcmd_AbortPodium_f`.
pub fn svcmd_abort_podium_f(_g: &mut Game, _imp: &mut dyn GameImport) {
    // TODO port
}
