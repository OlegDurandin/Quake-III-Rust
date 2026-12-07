//! `code/q3_ui/ui_specifyleague.c`: not part of the retail baseq3 ui (it is not in
//! `ui.q3asm` / `q3_ui.q3asm` and nothing calls it), so it is not ported;
//! the entry point only reports that.

use q3_common::error::Q3Result;

use crate::local::*;
use crate::UiImport;

/// The globals of ui_specifyleague.c.
#[derive(Debug, Clone, Default)]
pub struct State;

/// `UI_SpecifyLeagueMenu`: not in the retail build.
pub fn ui_specify_league_menu(_ui: &mut Ui, imp: &mut dyn UiImport) -> Q3Result<()> {
    crate::not_ported(imp, "UI_SpecifyLeagueMenu");
    Ok(())
}
