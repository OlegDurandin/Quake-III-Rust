//! The game module's globals as one struct.
//!
//! In C the game is a set of globals spread over its files (`level`,
//! `g_entities`, `g_clients`, the `g_*` cvars and each file's statics).
//! Here they are fields of [`Game`], which implements
//! [`GameExport`](crate::GameExport) (in `main.rs`, `vmMain`).
//!
//! # Conventions for the ported files
//!
//! - Every ported C function is a free function in its file's module whose
//!   first parameters are `g: &mut Game` (or `&Game`) and
//!   `imp: &mut dyn GameImport`, e.g.
//!   `combat::g_damage(g, imp, targ, inflictor, attacker, dir, point, damage, dflags, mod_)`.
//!   Free functions (not methods) so private helpers of different files
//!   can't collide.
//! - Entities are numbers: `g.ents[n]` is the game-private part,
//!   `imp.gentity(n)` / `imp.gentity_mut(n)` the shared `s` / `r` part.
//!   Clients: `g.clients[c]`, and `imp.player_state(c)` /
//!   `imp.player_state_mut(c)` for `client->ps`. `ent->client` is
//!   `g.ents[n].client: Option<usize>` (equal to `n` for players).
//! - Don't hold references into `imp` across another `imp` call: copy the
//!   values out.
//! - `G_Error` is `return Err(imp.error(&msg))`; functions that can error
//!   (or call something that can, including the `q3_bg` trajectory
//!   functions) return `Q3Result`.
//! - `level` is `g.level`, cvars are `g.cv.g_gametype.integer` etc.
//! - A file's own statics go in its module's `State` struct, reached as
//!   `g.<module>` (e.g. `g.mover.pushed`).
//! - `rand()` / `random()` / `crandom()` are [`Game::rand`],
//!   [`Game::random`], [`Game::crandom`] (the QVM's `bg_lib.c` generator,
//!   seeded by `G_InitGame`).

use q3_shared::{MAX_CLIENTS, MAX_GENTITIES};

use crate::local::{Cvars, GClient, GEntity, LevelLocals};

/// The game module (`qagame`): all of its global state.
pub struct Game {
    /// `g_entities[]`, game-private part (`MAX_GENTITIES`).
    pub ents: Vec<GEntity>,
    /// `g_clients[]` / `level.clients[]`, game-private part
    /// (`MAX_CLIENTS`).
    pub clients: Vec<GClient>,
    /// `level`.
    pub level: LevelLocals,
    /// The `g_*` cvars.
    pub cv: Cvars,
    /// `gameCvarTable[i].modificationCount`.
    pub cvar_mod_counts: Vec<i32>,
    /// `randSeed` of bg_lib.c's `rand`.
    pub rand_seed: i32,
    /// Test only, from the `test_retailRules` cvar at `GAME_INIT`: where an
    /// ioq3 fix changes what the game sends, do what the retail QVM does,
    /// so the differential replay can compare the bots past their first
    /// moves. Off in play.
    pub retail_rules: bool,

    // per-file statics
    pub main: crate::main::State,
    pub utils: crate::utils::State,
    pub spawn: crate::spawn::State,
    pub combat: crate::combat::State,
    pub weapon: crate::weapon::State,
    pub missile: crate::missile::State,
    pub items: crate::items::State,
    pub mover: crate::mover::State,
    pub trigger: crate::trigger::State,
    pub target: crate::target::State,
    pub misc: crate::misc::State,
    pub client: crate::client::State,
    pub active: crate::active::State,
    pub cmds: crate::cmds::State,
    pub svcmds: crate::svcmds::State,
    pub session: crate::session::State,
    pub team: crate::team::State,
    pub arenas: crate::arenas::State,
    pub bot: crate::bot::State,
    pub ai_main: crate::ai_main::State,
    pub ai_dmq3: crate::ai_dmq3::State,
    pub ai_dmnet: crate::ai_dmnet::State,
    pub ai_chat: crate::ai_chat::State,
    pub ai_cmd: crate::ai_cmd::State,
    pub ai_team: crate::ai_team::State,
    pub mem: crate::mem::State,
}

impl Default for Game {
    fn default() -> Self {
        Self::new()
    }
}

impl Game {
    /// A game module before `GAME_INIT`.
    pub fn new() -> Self {
        Game {
            ents: vec![GEntity::default(); MAX_GENTITIES],
            clients: vec![GClient::default(); MAX_CLIENTS],
            level: LevelLocals::default(),
            cv: Cvars::default(),
            cvar_mod_counts: Vec::new(),
            rand_seed: 0,
            retail_rules: false,
            main: Default::default(),
            utils: Default::default(),
            spawn: Default::default(),
            combat: Default::default(),
            weapon: Default::default(),
            missile: Default::default(),
            items: Default::default(),
            mover: Default::default(),
            trigger: Default::default(),
            target: Default::default(),
            misc: Default::default(),
            client: Default::default(),
            active: Default::default(),
            cmds: Default::default(),
            svcmds: Default::default(),
            session: Default::default(),
            team: Default::default(),
            arenas: Default::default(),
            bot: Default::default(),
            ai_main: Default::default(),
            ai_dmq3: Default::default(),
            ai_dmnet: Default::default(),
            ai_chat: Default::default(),
            ai_cmd: Default::default(),
            ai_team: Default::default(),
            mem: Default::default(),
        }
    }

    /// Game-private part of entity `n` (`&g_entities[n]`).
    #[inline]
    pub fn ent(&self, n: usize) -> &GEntity {
        &self.ents[n]
    }

    /// Mutable game-private part of entity `n`.
    #[inline]
    pub fn ent_mut(&mut self, n: usize) -> &mut GEntity {
        &mut self.ents[n]
    }

    /// `ent->client`: the client number of entity `n`, if it is a client.
    #[inline]
    pub fn client_of(&self, n: usize) -> Option<usize> {
        self.ents[n].client
    }

    /// `srand` (bg_lib.c): `randSeed = seed`. C takes an `unsigned`; the
    /// bits are those of the `int` the engine passes to `G_InitGame`.
    pub fn srand(&mut self, seed: i32) {
        self.rand_seed = seed;
    }

    /// `rand` as the QVM's bg_lib.c computes it: `randSeed = 69069 *
    /// randSeed + 1; return randSeed & 0x7fff` in 32-bit wrapping
    /// arithmetic: `0..=0x7fff`.
    pub fn rand(&mut self) -> i32 {
        self.rand_seed = self.rand_seed.wrapping_mul(69069).wrapping_add(1);
        self.rand_seed & 0x7fff
    }

    /// `random()` (q_shared.h macro, `(rand() & 0x7fff) / (float)0x7fff`):
    /// `0.0..=1.0`.
    pub fn random(&mut self) -> f32 {
        (self.rand() & 0x7fff) as f32 / 0x7fff as f32
    }

    /// `crandom()` (q_shared.h macro, `2.0 * (random() - 0.5)`; the QVM
    /// computes `double` as `float`): `-1.0..=1.0`.
    pub fn crandom(&mut self) -> f32 {
        2.0 * (self.random() - 0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rand_matches_bg_lib() {
        let mut g = Game::new();
        g.srand(0);
        // randSeed = 69069 * 0 + 1 = 1; then 69070; ...
        assert_eq!(g.rand(), 1);
        assert_eq!(g.rand(), 69070 & 0x7fff);
        // negative and overflowing seeds wrap like the QVM's 32-bit ints
        g.srand(-1);
        assert_eq!(g.rand(), (-69069i32 + 1) & 0x7fff);
        g.srand(0x7fff_ffff);
        assert_eq!(g.rand(), 0x7fff_ffffi32.wrapping_mul(69069).wrapping_add(1) & 0x7fff);
        let r = g.random();
        assert!((0.0..=1.0).contains(&r));
    }
}
