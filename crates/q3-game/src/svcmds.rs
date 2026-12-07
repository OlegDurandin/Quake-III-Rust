//! Server console commands and IP filtering (port of
//! `code/game/g_svcmds.c`).

use crate::game::Game;
use crate::{GameImport, Q3Result};

/// g_svcmds.c statics (`ipFilters`).
#[derive(Debug, Default)]
pub struct State {}

/// `G_FilterPacket`: true if the address should be rejected.
pub fn g_filter_packet(_g: &Game, _from: &str) -> bool {
    false // TODO port
}

/// `G_ProcessIPBans`.
pub fn g_process_ip_bans(_g: &mut Game, _imp: &mut dyn GameImport) {
    // TODO port
}

/// `ConsoleCommand`: true if the game handled the command.
pub fn console_command(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<bool> {
    match imp.argv(0).to_ascii_lowercase().as_str() {
        "addbot" => crate::bot::svcmd_add_bot_f(g, imp)?,
        "botlist" => crate::bot::svcmd_bot_list_f(g, imp),
        _ => return Ok(false),
    }
    Ok(true)
}
