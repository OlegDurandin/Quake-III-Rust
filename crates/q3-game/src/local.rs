//! Local definitions of the game module (port of `code/game/g_local.h` and
//! `g_team.h`).
//!
//! # How the C structures map
//!
//! - `gentity_t` = the server-owned shared head ([`SharedEntity`]: `s` and
//!   `r`, reached through `imp.gentity(n)` / `imp.gentity_mut(n)`) + the
//!   game-private rest, [`GEntity`], in `Game::ents[n]`.
//! - `gclient_t` = the server-owned `playerState_t` (`imp.player_state(c)` /
//!   `imp.player_state_mut(c)`) + the game-private rest, [`GClient`], in
//!   `Game::clients[c]`.
//! - `gentity_t *` fields become entity numbers (`usize`, `Option<usize>`
//!   where C allows NULL); `gclient_t *` becomes the client number
//!   (`GEntity::client`), `gitem_t *` a `&'static GItem` of `BG_ITEMLIST`.
//! - The function pointers (`think`, `touch`, ...) are Rust `fn` pointers
//!   taking the whole game, the engine and the entity numbers: see
//!   [`ThinkFn`] and friends.
//! - `level_locals_t` is [`LevelLocals`] (`Game::level`), the `g_*`
//!   `vmCvar_t`s are fields of [`Cvars`] (`Game::cv`).
//!
//! [`SharedEntity`]: crate::SharedEntity

use q3_bg::GItem;
use q3_common::fs::FileHandle;
use q3_shared::math::Vec3;
use q3_shared::state::{Trace, UserCmd};
use q3_shared::{MAX_CLIENTS, MAX_STRING_CHARS};

use crate::{GameImport, Q3Result, VmCvar};
use crate::game::Game;

// ---------------------------------------------------------------------
// constants

/// `GAMEVERSION`: the "gameversion" client command prints this.
pub const GAMEVERSION: &str = "baseq3";

pub const BODY_QUEUE_SIZE: usize = 8;

/// `INFINITE`.
#[allow(dead_code)] // unused in retail C as well
pub const INFINITE: i32 = 1_000_000;

/// `FRAMETIME`, msec.
pub const FRAMETIME: i32 = 100;
pub const CARNAGE_REWARD_TIME: i32 = 3000;
pub const REWARD_SPRITE_TIME: i32 = 2000;

pub const INTERMISSION_DELAY_TIME: i32 = 1000;
#[allow(dead_code)] // unused in retail C as well
pub const SP_INTERMISSION_DELAY_TIME: i32 = 5000;

// gentity->flags
pub const FL_GODMODE: i32 = 0x0000_0010;
pub const FL_NOTARGET: i32 = 0x0000_0020;
/// Not the first on the team.
pub const FL_TEAMSLAVE: i32 = 0x0000_0400;
pub const FL_NO_KNOCKBACK: i32 = 0x0000_0800;
pub const FL_DROPPED_ITEM: i32 = 0x0000_1000;
/// Spawn point not for bot use.
pub const FL_NO_BOTS: i32 = 0x0000_2000;
/// Spawn point just for bots.
pub const FL_NO_HUMANS: i32 = 0x0000_4000;
/// Force gesture on client.
pub const FL_FORCE_GESTURE: i32 = 0x0000_8000;

pub const SP_PODIUM_MODEL: &str = "models/mapobjects/podium/podium4.md3";

// damage flags
/// Damage was indirect.
pub const DAMAGE_RADIUS: i32 = 0x0000_0001;
/// Armour does not protect from this damage.
pub const DAMAGE_NO_ARMOR: i32 = 0x0000_0002;
/// Do not affect velocity, just view angles.
pub const DAMAGE_NO_KNOCKBACK: i32 = 0x0000_0004;
/// Armor, shields, invulnerability, and godmode have no effect.
pub const DAMAGE_NO_PROTECTION: i32 = 0x0000_0008;

/// The auto following clients don't follow a specific client number, but
/// instead follow the first two active players.
#[allow(dead_code)] // unused in retail C as well
pub const FOLLOW_ACTIVE1: i32 = -1;
#[allow(dead_code)] // unused in retail C as well
pub const FOLLOW_ACTIVE2: i32 = -2;

pub const MAX_NETNAME: usize = 36;
pub const MAX_VOTE_COUNT: i32 = 3;

pub const MAX_SPAWN_VARS: usize = 64;
pub const MAX_SPAWN_VARS_CHARS: usize = 4096;

/// `MAX_FILEPATH` (ai_main.c).
pub const MAX_FILEPATH: usize = 144;

// g_team.h (retail values, not MISSIONPACK)
/// What you get for capture.
pub const CTF_CAPTURE_BONUS: i32 = 5;
/// What your team gets for capture.
#[allow(dead_code)] // unused in retail C as well
pub const CTF_TEAM_BONUS: i32 = 0;
/// What you get for recovery.
pub const CTF_RECOVERY_BONUS: i32 = 1;
/// What you get for picking up enemy flag.
pub const CTF_FLAG_BONUS: i32 = 0;
/// What you get for fragging enemy flag carrier.
pub const CTF_FRAG_CARRIER_BONUS: i32 = 2;
/// Msec until auto return.
#[allow(dead_code)] // unused in retail C as well
pub const CTF_FLAG_RETURN_TIME: i32 = 40000;
pub const CTF_CARRIER_DANGER_PROTECT_BONUS: i32 = 2;
pub const CTF_CARRIER_PROTECT_BONUS: i32 = 1;
pub const CTF_FLAG_DEFENSE_BONUS: i32 = 1;
pub const CTF_RETURN_FLAG_ASSIST_BONUS: i32 = 1;
pub const CTF_FRAG_CARRIER_ASSIST_BONUS: i32 = 2;
pub const CTF_TARGET_PROTECT_RADIUS: f32 = 1000.0;
pub const CTF_ATTACKER_PROTECT_RADIUS: f32 = 1000.0;
pub const CTF_CARRIER_DANGER_PROTECT_TIMEOUT: i32 = 8000;
pub const CTF_FRAG_CARRIER_ASSIST_TIMEOUT: i32 = 10000;
pub const CTF_RETURN_FLAG_ASSIST_TIMEOUT: i32 = 10000;
/// Speed of grapple in flight.
#[allow(dead_code)] // unused in retail C as well
pub const CTF_GRAPPLE_SPEED: f32 = 750.0;
/// Speed player is pulled at.
#[allow(dead_code)] // unused in retail C as well
pub const CTF_GRAPPLE_PULL_SPEED: f32 = 750.0;
#[allow(dead_code)] // unused in retail C as well
pub const OVERLOAD_ATTACK_BASE_SOUND_TIME: i32 = 20000;

// ---------------------------------------------------------------------
// callbacks

/// `void (*think)(gentity_t *self)`; also `reached`.
pub type ThinkFn = fn(&mut Game, &mut dyn GameImport, usize) -> Q3Result<()>;
/// `void (*reached)(gentity_t *self)`: movers call this when hitting an
/// endpoint.
pub type ReachedFn = fn(&mut Game, &mut dyn GameImport, usize) -> Q3Result<()>;
/// `void (*blocked)(gentity_t *self, gentity_t *other)`.
pub type BlockedFn = fn(&mut Game, &mut dyn GameImport, usize, usize) -> Q3Result<()>;
/// `void (*touch)(gentity_t *self, gentity_t *other, trace_t *trace)`.
pub type TouchFn = fn(&mut Game, &mut dyn GameImport, usize, usize, &Trace) -> Q3Result<()>;
/// `void (*use)(gentity_t *self, gentity_t *other, gentity_t *activator)`;
/// `other` and `activator` may be NULL in C.
pub type UseFn = fn(&mut Game, &mut dyn GameImport, usize, Option<usize>, Option<usize>) -> Q3Result<()>;
/// `void (*pain)(gentity_t *self, gentity_t *attacker, int damage)`.
pub type PainFn = fn(&mut Game, &mut dyn GameImport, usize, usize, i32) -> Q3Result<()>;
/// `void (*die)(gentity_t *self, gentity_t *inflictor, gentity_t *attacker,
/// int damage, int mod)`.
pub type DieFn = fn(&mut Game, &mut dyn GameImport, usize, usize, usize, i32, i32) -> Q3Result<()>;

// ---------------------------------------------------------------------
// gentity_t

/// `moverState_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MoverState {
    #[default]
    Pos1,
    Pos2,
    OneToTwo,
    TwoToOne,
}

/// The game-private part of `gentity_t` (everything after `s` and `r`).
#[derive(Debug, Clone, Default)]
pub struct GEntity {
    /// `client`: the client number, `None` if not a client.
    pub client: Option<usize>,

    pub inuse: bool,

    /// Set in QuakeEd. Empty for C NULL.
    pub classname: String,
    /// Set in QuakeEd.
    pub spawnflags: i32,

    /// If true, `G_FreeEntity` will only unlink (bodyque uses this).
    pub never_free: bool,

    /// `FL_*`.
    pub flags: i32,

    pub model: Option<String>,
    pub model2: Option<String>,
    /// `level.time` when the object was freed.
    pub freetime: i32,

    /// Events will be cleared `EVENT_VALID_MSEC` after set.
    pub event_time: i32,
    pub free_after_event: bool,
    pub unlink_after_event: bool,

    /// If true, it can be pushed by movers and fall off edges; all game
    /// items are physics objects.
    pub physics_object: bool,
    /// 1.0 = continuous bounce, 0.0 = no bounce.
    pub physics_bounce: f32,
    /// Brushes with this content value will be collided against when
    /// moving. Items and corpses do not collide against players, for
    /// instance.
    pub clipmask: i32,

    // movers
    pub mover_state: MoverState,
    pub sound_pos1: i32,
    pub sound1to2: i32,
    pub sound2to1: i32,
    pub sound_pos2: i32,
    pub sound_loop: i32,
    pub parent: Option<usize>,
    pub next_train: Option<usize>,
    pub prev_train: Option<usize>,
    pub pos1: Vec3,
    pub pos2: Vec3,

    pub message: Option<String>,

    /// Body queue sinking, etc.
    pub timestamp: i32,

    /// Set in editor, -1 = up, -2 = down.
    pub angle: f32,
    pub target: Option<String>,
    pub targetname: Option<String>,
    pub team: Option<String>,
    pub target_shader_name: Option<String>,
    pub target_shader_new_name: Option<String>,
    pub target_ent: Option<usize>,

    pub speed: f32,
    pub movedir: Vec3,

    pub nextthink: i32,
    pub think: Option<ThinkFn>,
    pub reached: Option<ReachedFn>,
    pub blocked: Option<BlockedFn>,
    pub touch: Option<TouchFn>,
    pub use_: Option<UseFn>,
    pub pain: Option<PainFn>,
    pub die: Option<DieFn>,

    pub pain_debounce_time: i32,
    /// Wind tunnel.
    pub fly_sound_debounce_time: i32,
    pub last_move_time: i32,

    pub health: i32,

    pub takedamage: bool,

    pub damage: i32,
    /// Quad will increase this without increasing radius.
    pub splash_damage: i32,
    pub splash_radius: i32,
    pub method_of_death: i32,
    pub splash_method_of_death: i32,

    pub count: i32,

    pub chain: Option<usize>,
    pub enemy: Option<usize>,
    pub activator: Option<usize>,
    /// Next entity in team.
    pub teamchain: Option<usize>,
    /// Master of the team.
    pub teammaster: Option<usize>,

    pub watertype: i32,
    pub waterlevel: i32,

    pub noise_index: i32,

    // timing variables
    pub wait: f32,
    pub random: f32,

    /// For bonus items.
    pub item: Option<&'static GItem>,
}

// ---------------------------------------------------------------------
// gclient_t

/// `clientConnected_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClientConnected {
    #[default]
    Disconnected,
    Connecting,
    Connected,
}

/// `spectatorState_t`. The numeric values are written to the session cvars.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum SpectatorState {
    #[default]
    Not = 0,
    Free = 1,
    Follow = 2,
    Scoreboard = 3,
}

impl SpectatorState {
    /// From the session cvar number (unknown values become `Not`).
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => SpectatorState::Free,
            2 => SpectatorState::Follow,
            3 => SpectatorState::Scoreboard,
            _ => SpectatorState::Not,
        }
    }
}

/// `playerTeamStateState_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlayerTeamStateState {
    /// Beginning a team game, spawn at base.
    #[default]
    Begin,
    /// Now actively playing.
    Active,
}

/// `playerTeamState_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerTeamState {
    pub state: PlayerTeamStateState,
    pub location: i32,
    pub captures: i32,
    pub basedefense: i32,
    pub carrierdefense: i32,
    pub flagrecovery: i32,
    pub fragcarrier: i32,
    pub assists: i32,
    pub lasthurtcarrier: f32,
    pub lastreturnedflag: f32,
    pub flagsince: f32,
    pub lastfraggedcarrier: f32,
}

/// `clientSession_t`: client data that stays across multiple levels or
/// tournament restarts (written to cvars at shutdown, read back on
/// connect; see `session.rs`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClientSession {
    /// `team_t` (`TEAM_*` of q3-bg).
    pub session_team: i32,
    /// For determining next-in-line to play.
    pub spectator_time: i32,
    pub spectator_state: SpectatorState,
    /// For chasecam and follow mode.
    pub spectator_client: i32,
    /// Tournament stats.
    pub wins: i32,
    pub losses: i32,
    /// True when this client is a team leader.
    pub team_leader: bool,
}

/// `clientPersistant_t`: client data that stays across multiple respawns,
/// but is cleared on each level change or team change at `ClientBegin`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClientPersistant {
    pub connected: ClientConnected,
    /// We would lose angles if not persistant.
    pub cmd: UserCmd,
    /// True if "ip" info key is "localhost".
    pub local_client: bool,
    /// The first spawn should be at a cool location.
    pub initial_spawn: bool,
    /// Based on cg_predictItems userinfo.
    pub predict_item_pickup: bool,
    pub pmove_fixed: bool,
    /// At most `MAX_NETNAME - 1` characters.
    pub netname: String,
    /// For handicapping.
    pub max_health: i32,
    /// `level.time` the client entered the game.
    pub enter_time: i32,
    /// Status in teamplay games.
    pub team_state: PlayerTeamState,
    /// To prevent people from constantly calling votes.
    pub vote_count: i32,
    pub team_vote_count: i32,
    /// Send team overlay updates?
    pub team_info: bool,
}

/// The game-private part of `gclient_t` (everything after `ps`). Cleared
/// on each `ClientSpawn` except `pers` and `sess`.
#[derive(Debug, Clone, Default)]
pub struct GClient {
    pub pers: ClientPersistant,
    pub sess: ClientSession,

    /// Wishes to leave the intermission.
    pub ready_to_exit: bool,

    pub noclip: bool,

    /// `level.time` of last usercmd, for `EF_CONNECTION`.
    pub last_cmd_time: i32,
    pub buttons: i32,
    pub oldbuttons: i32,
    pub latched_buttons: i32,

    pub old_origin: Vec3,

    // sum up damage over an entire frame, so shotgun blasts give a single
    // big kick
    /// Damage absorbed by armor.
    pub damage_armor: i32,
    /// Damage taken out of health.
    pub damage_blood: i32,
    /// Impact damage.
    pub damage_knockback: i32,
    /// Origin for vector calculation.
    pub damage_from: Vec3,
    /// If true, don't use the `damage_from` vector.
    pub damage_from_world: bool,

    /// For "impressive" reward sound.
    pub accurate_count: i32,

    /// Total number of shots.
    pub accuracy_shots: i32,
    /// Total number of hits.
    pub accuracy_hits: i32,

    /// Last client that this client killed.
    pub lastkilled_client: i32,
    /// Last client that damaged this client.
    pub lasthurt_client: i32,
    /// Type of damage the client did.
    pub lasthurt_mod: i32,

    // timers
    /// Can respawn when time > this, force after g_forcerespawn.
    pub respawn_time: i32,
    /// Kick players when time > this.
    pub inactivity_time: i32,
    /// True if the five second warning has been given.
    pub inactivity_warning: bool,
    /// Clear the `EF_AWARD_IMPRESSIVE`, etc when time > this.
    pub reward_time: i32,

    pub air_out_time: i32,

    /// For multiple kill rewards.
    pub last_kill_time: i32,

    /// Used for hook.
    pub fire_held: bool,
    /// Grapple hook if out.
    pub hook: Option<usize>,

    /// Time the player switched teams.
    pub switch_team_time: i32,

    /// Used to handle events that happen every second like health / armor
    /// countdowns and regeneration.
    pub time_residual: i32,
}

// ---------------------------------------------------------------------
// level_locals_t

/// `level_locals_t`: cleared as each map is entered.
#[derive(Debug, Clone)]
pub struct LevelLocals {
    /// Current number of entities, `<= MAX_GENTITIES`. Call
    /// `imp.locate_game_data` whenever it changes.
    pub num_entities: usize,

    /// Restart match at this time.
    pub warmup_time: i32,

    /// 0 when not logging.
    pub log_file: FileHandle,

    /// Latched `sv_maxclients`.
    pub maxclients: usize,

    pub framenum: i32,
    /// In msec.
    pub time: i32,
    /// So movers can back up when blocked.
    pub previous_time: i32,

    /// `level.time` the map was started.
    pub start_time: i32,

    pub team_scores: [i32; q3_bg::TEAM_NUM_TEAMS as usize],
    /// Last time of client team location update.
    pub last_team_location_time: i32,

    /// Don't use any old session data, because we changed gametype.
    pub new_session: bool,

    /// Waiting for a `map_restart` to fire.
    pub restarted: bool,

    pub num_connected_clients: usize,
    /// Includes connecting clients.
    pub num_non_spectator_clients: usize,
    /// Connected, non-spectators.
    pub num_playing_clients: usize,
    /// Sorted by score.
    pub sorted_clients: [usize; MAX_CLIENTS],
    /// Client numbers for auto-follow spectators (-1 = none).
    pub follow1: i32,
    pub follow2: i32,

    /// Sound index for standing in lava.
    pub snd_fry: i32,

    /// For detecting if g_warmup is changed.
    pub warmup_modification_count: i32,

    // voting state
    pub vote_string: String,
    pub vote_display_string: String,
    /// `level.time` the vote was called.
    pub vote_time: i32,
    /// Time the vote is executed.
    pub vote_execute_time: i32,
    pub vote_yes: i32,
    pub vote_no: i32,
    /// Set by `CalculateRanks`.
    pub num_voting_clients: i32,

    // team voting state
    pub team_vote_string: [String; 2],
    pub team_vote_time: [i32; 2],
    pub team_vote_yes: [i32; 2],
    pub team_vote_no: [i32; 2],
    /// Set by `CalculateRanks`.
    pub numteam_voting_clients: [i32; 2],

    // spawn variables
    /// The `G_Spawn*` functions are valid.
    pub spawning: bool,
    /// Key / value pairs (`spawnVars`, `numSpawnVars`).
    pub spawn_vars: Vec<(String, String)>,
    /// `numSpawnVarChars`, for the `MAX_SPAWN_VARS_CHARS` limit.
    pub num_spawn_var_chars: usize,

    // intermission state
    /// Intermission was qualified, but wait `INTERMISSION_DELAY_TIME`
    /// before actually going there so the last frag can be watched.
    pub intermission_queued: i32,
    /// Time the intermission was started.
    pub intermissiontime: i32,
    pub changemap: Option<String>,
    /// At least one client wants to exit.
    pub ready_to_exit: bool,
    pub exit_time: i32,
    /// Also used for spectator spawns.
    pub intermission_origin: Vec3,
    pub intermission_angle: Vec3,

    /// target_locations get linked.
    pub location_linked: bool,
    /// Head of the location list.
    pub location_head: Option<usize>,
    /// Dead bodies.
    pub body_que_index: usize,
    pub body_que: [usize; BODY_QUEUE_SIZE],
}

impl Default for LevelLocals {
    fn default() -> Self {
        LevelLocals {
            num_entities: 0,
            warmup_time: 0,
            log_file: 0,
            maxclients: 0,
            framenum: 0,
            time: 0,
            previous_time: 0,
            start_time: 0,
            team_scores: [0; q3_bg::TEAM_NUM_TEAMS as usize],
            last_team_location_time: 0,
            new_session: false,
            restarted: false,
            num_connected_clients: 0,
            num_non_spectator_clients: 0,
            num_playing_clients: 0,
            sorted_clients: [0; MAX_CLIENTS],
            follow1: 0,
            follow2: 0,
            snd_fry: 0,
            warmup_modification_count: 0,
            vote_string: String::new(),
            vote_display_string: String::new(),
            vote_time: 0,
            vote_execute_time: 0,
            vote_yes: 0,
            vote_no: 0,
            num_voting_clients: 0,
            team_vote_string: [String::new(), String::new()],
            team_vote_time: [0; 2],
            team_vote_yes: [0; 2],
            team_vote_no: [0; 2],
            numteam_voting_clients: [0; 2],
            spawning: false,
            spawn_vars: Vec::new(),
            num_spawn_var_chars: 0,
            intermission_queued: 0,
            intermissiontime: 0,
            changemap: None,
            ready_to_exit: false,
            exit_time: 0,
            intermission_origin: Vec3::ZERO,
            intermission_angle: Vec3::ZERO,
            location_linked: false,
            location_head: None,
            body_que_index: 0,
            body_que: [0; BODY_QUEUE_SIZE],
        }
    }
}

/// `MAX_STRING_CHARS`, the C size of the vote strings.
pub const VOTE_STRING_SIZE: usize = MAX_STRING_CHARS;

// ---------------------------------------------------------------------
// cvars

/// The `g_*` `vmCvar_t` globals of g_main.c (retail: no MISSIONPACK ones).
/// Registered and updated from the table in `main.rs`
/// (`gameCvarTable`).
#[derive(Debug, Clone, Default)]
pub struct Cvars {
    pub g_gametype: VmCvar,
    pub g_dmflags: VmCvar,
    pub g_fraglimit: VmCvar,
    pub g_timelimit: VmCvar,
    pub g_capturelimit: VmCvar,
    pub g_friendly_fire: VmCvar,
    pub g_password: VmCvar,
    pub g_needpass: VmCvar,
    /// `sv_maxclients`.
    pub g_maxclients: VmCvar,
    pub g_max_game_clients: VmCvar,
    pub g_dedicated: VmCvar,
    pub g_speed: VmCvar,
    pub g_gravity: VmCvar,
    /// `sv_cheats`.
    pub g_cheats: VmCvar,
    pub g_knockback: VmCvar,
    pub g_quadfactor: VmCvar,
    pub g_forcerespawn: VmCvar,
    pub g_inactivity: VmCvar,
    pub g_debug_move: VmCvar,
    pub g_debug_damage: VmCvar,
    pub g_debug_alloc: VmCvar,
    pub g_weapon_respawn: VmCvar,
    pub g_weapon_team_respawn: VmCvar,
    pub g_motd: VmCvar,
    pub g_synchronous_clients: VmCvar,
    pub g_warmup: VmCvar,
    pub g_do_warmup: VmCvar,
    pub g_restarted: VmCvar,
    pub g_log: VmCvar,
    pub g_log_sync: VmCvar,
    /// `com_blood`.
    pub g_blood: VmCvar,
    pub g_podium_dist: VmCvar,
    pub g_podium_drop: VmCvar,
    pub g_allow_vote: VmCvar,
    pub g_team_auto_join: VmCvar,
    pub g_team_force_balance: VmCvar,
    pub g_ban_ips: VmCvar,
    pub g_filter_ban: VmCvar,
    pub g_smooth_clients: VmCvar,
    pub pmove_fixed: VmCvar,
    pub pmove_msec: VmCvar,
    pub g_rankings: VmCvar,
    pub g_list_entity: VmCvar,
}

// ---------------------------------------------------------------------
// ai_main.h

/// `bot_settings_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BotSettings {
    pub characterfile: String,
    pub skill: f32,
    pub team: String,
}
