//! The game's memory pool (port of `code/game/g_mem.c`).
//!
//! The QVM has no `malloc`, so C carves every long-lived allocation
//! (`G_NewString`, the bot / arena info strings, bot states) out of a
//! static 256 KiB pool. The Rust game owns its data normally, but keeps the
//! pool's bookkeeping: [`g_alloc`] advances `allocPoint` by the same 32-byte
//! rounded sizes and fails with the same `G_Error` when the pool would
//! overflow, so `g_debugAlloc`, `game_memory` and the overflow limit behave
//! as in C.

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use crate::game::Game;
use crate::main::g_printf;
use crate::{GameImport, Q3Result};

/// `POOLSIZE`.
pub const POOLSIZE: i32 = 256 * 1024;

/// g_mem.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `allocPoint`: bytes of `memoryPool` handed out.
    pub alloc_point: i32,
}

/// `G_Alloc`: account for `size` bytes of the pool. The caller allocates
/// the actual Rust value itself.
///
/// ioq3 fix: the error message has no trailing newline.
pub fn g_alloc(g: &mut Game, imp: &mut dyn GameImport, size: i32) -> Q3Result<()> {
    if g.cv.g_debug_alloc.integer != 0 {
        g_printf(
            imp,
            &format!(
                "G_Alloc of {} bytes ({} left)\n",
                size,
                POOLSIZE - g.mem.alloc_point - ((size + 31) & !31)
            ),
        );
    }

    if g.mem.alloc_point + size > POOLSIZE {
        return Err(imp.error(&format!("G_Alloc: failed on allocation of {size} bytes")));
    }

    g.mem.alloc_point += (size + 31) & !31;
    Ok(())
}

/// `G_InitMemory`.
pub fn g_init_memory(g: &mut Game) {
    g.mem.alloc_point = 0;
}

/// `Svcmd_GameMem_f`.
pub fn svcmd_game_mem_f(g: &Game, imp: &mut dyn GameImport) {
    g_printf(
        imp,
        &format!("Game memory status: {} out of {} bytes allocated\n", g.mem.alloc_point, POOLSIZE),
    );
}
