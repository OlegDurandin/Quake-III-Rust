//! Port of `code/q3_ui/ui_sparena.c`: starting a single player arena.

use q3_bg::ARENAS_PER_TIER;
use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::strings::{atoi, eq_nocase};
use q3_shared::ExecWhen;

use crate::gameinfo::ui_get_num_sp_tiers;
use crate::local::*;
use crate::UiImport;

/// ui_sparena.c has no globals.
#[derive(Debug, Clone, Default)]
pub struct State;

/// `UI_SPArena_Start`: makes room for the bots, records the selection
/// (`ui_spSelection`, -4 for the training map) and runs `spmap`.
pub fn ui_sp_arena_start(ui: &mut Ui, imp: &mut dyn UiImport, arena_info: &str) -> Q3Result<()> {
    let n = imp.cvar_variable_value("sv_maxclients") as i32;
    if n < 8 {
        imp.cvar_set_value("sv_maxclients", 8.0);
    }

    let mut level = atoi(info::value_for_key(arena_info, "num"));
    let txt = info::value_for_key(arena_info, "special");
    if !txt.is_empty() {
        if eq_nocase(txt, "training") {
            level = -4;
        } else if eq_nocase(txt, "final") {
            level = ui_get_num_sp_tiers(ui) * ARENAS_PER_TIER;
        }
    }
    imp.cvar_set_value("ui_spSelection", level as f32);

    let map = info::value_for_key(arena_info, "map");
    imp.cmd_execute_text(ExecWhen::Append, &format!("spmap {map}\n"));
    Ok(())
}
