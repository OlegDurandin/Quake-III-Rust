//! The game's memory pool (port of `code/game/g_mem.c`).
//!
//! `G_Alloc` / `G_InitMemory` exist because the QVM has no `malloc`; the
//! Rust game allocates normally (`G_NewString` returns a `String`, spawn
//! variables are owned strings), so only the `gamemem` console command is
//! left. It reports nothing allocated from the 256 KiB pool.

use crate::GameImport;

/// `POOLSIZE`.
pub const POOLSIZE: usize = 256 * 1024;

/// `Svcmd_GameMem_f`.
pub fn svcmd_game_mem_f(imp: &mut dyn GameImport) {
    imp.print(&format!("Game memory status: {} out of {} bytes allocated\n", 0, POOLSIZE));
}
