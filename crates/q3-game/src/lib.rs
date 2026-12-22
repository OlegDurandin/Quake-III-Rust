//! The native server game module interface.
//!
//! Port of the interface half of `code/game/g_public.h`: the system calls
//! the game makes into the engine (`gameImport_t`, the `trap_*` functions of
//! `g_syscalls.c`) become the [`GameImport`] trait, and the entry points the
//! engine calls (`vmMain`'s `gameExport_t` commands) become the
//! [`GameExport`] trait. A Rust game module implements [`GameExport`];
//! `q3-server` implements [`GameImport`] and runs either that module or the
//! retail `qagame.qvm` (`vm_game` cvar, see `q3-server`).
//!
//! # Entity ownership
//!
//! In C the game owns `g_entities[]` and `level.clients[]`; it tells the
//! server where they are with `trap_LocateGameData`, and from then on the
//! server reads and writes the `sharedEntity_t` head (`entityState_t s` +
//! `entityShared_t r`) of every `gentity_t` and the `playerState_t` head of
//! every `gclient_t` directly, at any time: during game system calls
//! (`SV_LinkEntity`, `SV_Trace` walking every linked entity, botlib traces
//! called back from inside a botlib call) and between game calls (snapshot
//! building, baselines, pings).
//!
//! Here the **server owns those shared heads** and the game borrows them
//! through the import:
//!
//! - [`GameImport::entities`] / [`GameImport::entities_mut`]: the
//!   `MAX_GENTITIES` [`SharedEntity`] array (`g_entities[i].s` / `.r`);
//! - [`GameImport::player_states`] / [`GameImport::player_states_mut`]: one
//!   [`PlayerState`] per client slot (`level.clients[i].ps`);
//! - [`GameImport::shared_mut`]: both at once (e.g.
//!   `BG_PlayerStateToEntityState(&client->ps, &ent->s)`).
//!
//! The game keeps everything else of `gentity_t` / `gclient_t` (classname,
//! think functions, inventory, session data...) in its own arrays, indexed
//! by the same entity / client numbers. `trap_LocateGameData` reduces to
//! [`GameImport::locate_game_data`], which only says how many entities are
//! in use (`level.num_entities`).
//!
//! Why this way round: every server operation that needs entity data
//! (linking, area queries, traces, point contents, entity contact, snapshot
//! building, and the botlib's own traces made while the game is inside a
//! botlib call) then finds it in the server without any borrow of the game,
//! so the borrow checker never sees game → import → server → game. The
//! alternative (the game owns the arrays and hands a view to the server)
//! would need that view passed into every trace, every botlib call that may
//! trace, and every export call, and would still not work for server code
//! running inside a nested import call. The cost is on the game side: shared
//! fields are reached through `imp` (`imp.gentity_mut(n).r.current_origin`)
//! and references into them can't be held across another import call; copy
//! the values out (`let origin = imp.gentity(n).r.current_origin;`) or copy a
//! `PlayerState` out and back around `Pmove`.
//!
//! Entity references in the import are entity numbers (`usize` indexes into
//! [`GameImport::entities`]) where C passes `gentity_t *`. As in C, the
//! server finds the entity's `svEntity_t` from `s.number`, so the game must
//! keep `s.number == index` (`G_InitGentity`).
//!
//! # Re-entrancy
//!
//! A few system calls re-enter the game in C: `trap_DropClient` runs
//! `ClientDisconnect`, `trap_BotUserCommand` runs `ClientThink`, and bot
//! commands (`trap_EA_Say`, `trap_EA_SayTeam`, `trap_EA_Command`) run
//! `ClientCommand` (or `ClientUserinfoChanged`, or a drop). A native module
//! is `&mut` borrowed while one of its exports runs, so the server can't call
//! it again: those calls (the whole `SV_DropClient` for a drop) are queued
//! and run, in order, as soon as the export that made them returns. Game
//! code ported from C must not rely on, for example, `ClientDisconnect`
//! having run when `trap_DropClient` returns. The QVM path keeps the nested
//! C behaviour.
//!
//! # Errors
//!
//! Export methods return [`Q3Result`]: `G_Error` / `trap_Error` becomes
//! `return Err(imp.error(msg))`. A server-side error inside a system call
//! (C `Com_Error` from the trap, e.g. a bad configstring index) can't unwind
//! through the game: the import records the first one, returns a neutral
//! value (0, empty, `None`), and the server raises the recorded error once
//! the export returns, ending the level as the C error would.
//!
//! # Not in the interface
//!
//! The VM math and memory traps (`trap_Memset`, `trap_Memcpy`,
//! `trap_Strncpy`, `trap_Sin`, `trap_Cos`, `trap_Atan2`, `trap_Sqrt`,
//! `trap_MatrixMultiply`, `trap_AngleVectors`, `trap_PerpendicularVector`,
//! `trap_Floor`, `trap_Ceil`, syscalls 100..=111) exist only because the QVM
//! has no libc; native code uses `std` and `q3_shared::math`. The VM-pointer
//! sizes of `trap_LocateGameData` are gone (see above).

mod active;
mod ai_chat;
mod ai_cmd;
mod ai_dmnet;
mod ai_dmq3;
pub mod ai_local;
mod ai_main;
mod ai_team;
mod arenas;
mod bot;
mod client;
mod cmds;
mod combat;
mod game;
mod q_math;
mod import;
mod items;
mod local;
mod mem;
mod misc;
mod missile;
mod mover;
mod session;
mod spawn;
mod svcmds;
mod target;
mod team;
mod trigger;
mod utils;
mod weapon;
mod fv_weapon;
#[path = "main.rs"]
mod main;
pub use game::Game;
pub mod test_game;

pub use import::GameImport;
pub use q3_common::error::{ComError, Q3Result};
pub use q3_shared::game::{EntityShared, GAME_API_VERSION, SharedEntity};
/// `vmCvar_t` and `qtime_t`, shared with the cgame / ui interfaces.
pub use q3_shared::modules::{QTime, VmCvar};
pub use q3_shared::state::{EntityState, PlayerState, Trace, UserCmd};

/// The server's view of the game's shared data, both arrays borrowed at
/// once ([`GameImport::shared_mut`]).
pub struct SharedData<'a> {
    /// `g_entities[i].s` / `.r`, `MAX_GENTITIES` long.
    pub entities: &'a mut [SharedEntity],
    /// `level.clients[i].ps`, `sv_maxclients` long.
    pub clients: &'a mut [PlayerState],
}

/// `gameExport_t`: the entry points of the game module (`vmMain`).
///
/// Every method gets the engine as `imp`. Client numbers are server client
/// slots (`0..sv_maxclients`), equal to the client's entity number.
pub trait GameExport {
    /// `GAME_INIT` (`G_InitGame`): called every level, and again with
    /// `restart` on a `map_restart`. The game should call
    /// [`GameImport::locate_game_data`] and spawn the map's entities from
    /// [`GameImport::get_entity_token`]. The server clears the shared
    /// entity and player state arrays before each init.
    fn init(&mut self, imp: &mut dyn GameImport, level_time: i32, random_seed: i32, restart: bool) -> Q3Result<()>;

    /// `GAME_SHUTDOWN` (`G_ShutdownGame`): before every level change or
    /// `map_restart` (`restart` true), and when the server goes down.
    fn shutdown(&mut self, imp: &mut dyn GameImport, restart: bool) -> Q3Result<()>;

    /// `GAME_CLIENT_CONNECT` (`ClientConnect`): `None` admits the client,
    /// `Some(reason)` denies it. Called again with `first_time` false for
    /// every connected client after a level change or `map_restart`.
    fn client_connect(
        &mut self,
        imp: &mut dyn GameImport,
        client: usize,
        first_time: bool,
        is_bot: bool,
    ) -> Q3Result<Option<String>>;

    /// `GAME_CLIENT_BEGIN` (`ClientBegin`): the client has the gamestate and
    /// enters the world.
    fn client_begin(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()>;

    /// `GAME_CLIENT_USERINFO_CHANGED` (`ClientUserinfoChanged`).
    fn client_userinfo_changed(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()>;

    /// `GAME_CLIENT_DISCONNECT` (`ClientDisconnect`).
    fn client_disconnect(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()>;

    /// `GAME_CLIENT_COMMAND` (`ClientCommand`): the command is in
    /// [`GameImport::argc`] / [`GameImport::argv`].
    fn client_command(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()>;

    /// `GAME_CLIENT_THINK` (`ClientThink`): run the client's latest usercmd
    /// ([`GameImport::get_usercmd`]).
    fn client_think(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()>;

    /// `GAME_RUN_FRAME` (`G_RunFrame`): advance the world to `level_time`.
    fn run_frame(&mut self, imp: &mut dyn GameImport, level_time: i32) -> Q3Result<()>;

    /// `GAME_CONSOLE_COMMAND` (`ConsoleCommand`): a console command the
    /// engine doesn't know, in [`GameImport::argv`]. True if the game
    /// handled it.
    fn console_command(&mut self, imp: &mut dyn GameImport) -> Q3Result<bool>;

    /// `BOTAI_START_FRAME` (`BotAIStartFrame`): run the bots.
    fn botai_start_frame(&mut self, imp: &mut dyn GameImport, time: i32) -> Q3Result<i32>;
}
