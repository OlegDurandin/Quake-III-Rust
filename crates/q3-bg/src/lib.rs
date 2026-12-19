//! Code shared by the server game and the client game ("both games").
//!
//! Port of `code/game/bg_public.h`, `bg_local.h`, `bg_misc.c`,
//! `bg_pmove.c` and `bg_slidemove.c` (Quake III Arena, id Software, GPL).
//! `bg_lib.c` (the libc replacement for QVMs) is not needed in Rust.
//!
//! Built as retail `baseq3` (no `MISSIONPACK`): item indices, weapon and
//! stat numbers are part of the 1.32 protocol.
//!
//! Enumerations are plain `i32` constants with the C names, because they
//! travel in `i32` fields of [`PlayerState`]/[`EntityState`].
//!
//! [`PlayerState`]: q3_shared::state::PlayerState
//! [`EntityState`]: q3_shared::state::EntityState

pub mod fv_items;
pub mod items;
pub mod misc;
pub mod pmove;
pub mod profile;
mod slidemove;

pub use items::{BG_ITEMLIST, BG_NUM_ITEMS, GItem, item_list, num_items};
pub use misc::*;
pub use pmove::{MAXTOUCH, Pmove, PmoveEnv, pm_update_view_angles, pmove};

use q3_shared::{MAX_CLIENTS, MAX_LOCATIONS, MAX_MODELS, MAX_SOUNDS};

/// Game and cgame must agree on this (`GAME_VERSION`).
pub const GAME_VERSION: &str = "baseq3-1";

pub const DEFAULT_GRAVITY: i32 = 800;
pub const GIB_HEALTH: i32 = -40;
pub const ARMOR_PROTECTION: f32 = 0.66;

pub const MAX_ITEMS: usize = 256;

pub const RANK_TIED_FLAG: i32 = 0x4000;

pub const DEFAULT_SHOTGUN_SPREAD: i32 = 700;
pub const DEFAULT_SHOTGUN_COUNT: i32 = 11;

/// Item sizes are needed for client side pickup detection.
pub const ITEM_RADIUS: i32 = 15;

pub const LIGHTNING_RANGE: i32 = 768;

/// For the `CS_SCORES[12]` when only one player is present.
pub const SCORE_NOT_PRESENT: i32 = -9999;

/// 30 seconds before vote times out.
pub const VOTE_TIME: i32 = 30000;

pub const MINS_Z: i32 = -24;
pub const DEFAULT_VIEWHEIGHT: i32 = 26;
pub const CROUCH_VIEWHEIGHT: i32 = 12;
pub const DEAD_VIEWHEIGHT: i32 = -16;
/// ioq3 names for the player box (same values as the C literals).
pub const PLAYER_WIDTH: f32 = 15.0;
pub const DEFAULT_HEIGHT: f32 = 32.0;
pub const CROUCH_HEIGHT: f32 = 16.0;
pub const DEAD_HEIGHT: f32 = -8.0;
pub const INVUL_RADIUS: f32 = 42.0;

// ---------------------------------------------------------------------
// config strings (CS_SERVERINFO / CS_SYSTEMINFO are in q3-shared)

pub const CS_MUSIC: usize = 2;
/// From the map worldspawn's message field.
pub const CS_MESSAGE: usize = 3;
/// `g_motd` string for server message of the day.
pub const CS_MOTD: usize = 4;
/// Server time when the match will be restarted.
pub const CS_WARMUP: usize = 5;
pub const CS_SCORES1: usize = 6;
pub const CS_SCORES2: usize = 7;
pub const CS_VOTE_TIME: usize = 8;
pub const CS_VOTE_STRING: usize = 9;
pub const CS_VOTE_YES: usize = 10;
pub const CS_VOTE_NO: usize = 11;
pub const CS_TEAMVOTE_TIME: usize = 12;
pub const CS_TEAMVOTE_STRING: usize = 14;
pub const CS_TEAMVOTE_YES: usize = 16;
pub const CS_TEAMVOTE_NO: usize = 18;
pub const CS_GAME_VERSION: usize = 20;
/// So the timer only shows the current level.
pub const CS_LEVEL_START_TIME: usize = 21;
/// When 1, fraglimit/timelimit has been hit and intermission will start.
pub const CS_INTERMISSION: usize = 22;
/// String indicating flag status in CTF.
pub const CS_FLAGSTATUS: usize = 23;
pub const CS_SHADERSTATE: usize = 24;
pub const CS_BOTINFO: usize = 25;
/// String of 0's and 1's that tell which items are present.
pub const CS_ITEMS: usize = 27;
pub const CS_MODELS: usize = 32;
pub const CS_SOUNDS: usize = CS_MODELS + MAX_MODELS;
pub const CS_PLAYERS: usize = CS_SOUNDS + MAX_SOUNDS;
pub const CS_LOCATIONS: usize = CS_PLAYERS + MAX_CLIENTS;
pub const CS_PARTICLES: usize = CS_LOCATIONS + MAX_LOCATIONS;
pub const CS_MAX: usize = CS_PARTICLES + MAX_LOCATIONS;
const _: () = assert!(CS_MAX <= q3_shared::MAX_CONFIGSTRINGS);

// ---------------------------------------------------------------------
// gametype_t

/// Free for all.
pub const GT_FFA: i32 = 0;
/// One on one tournament.
pub const GT_TOURNAMENT: i32 = 1;
/// Single player ffa.
pub const GT_SINGLE_PLAYER: i32 = 2;
// -- team games go after this --
/// Team deathmatch.
pub const GT_TEAM: i32 = 3;
/// Capture the flag.
pub const GT_CTF: i32 = 4;
pub const GT_1FCTF: i32 = 5;
pub const GT_OBELISK: i32 = 6;
pub const GT_HARVESTER: i32 = 7;
pub const GT_MAX_GAME_TYPE: i32 = 8;

// gender_t
pub const GENDER_MALE: i32 = 0;
pub const GENDER_FEMALE: i32 = 1;
pub const GENDER_NEUTER: i32 = 2;

// ---------------------------------------------------------------------
// pmtype_t

/// Can accelerate and turn.
pub const PM_NORMAL: i32 = 0;
/// Noclip movement.
pub const PM_NOCLIP: i32 = 1;
/// Still run into walls.
pub const PM_SPECTATOR: i32 = 2;
/// No acceleration or turning, but free falling.
pub const PM_DEAD: i32 = 3;
/// Stuck in place with no control.
pub const PM_FREEZE: i32 = 4;
/// No movement or status bar.
pub const PM_INTERMISSION: i32 = 5;
/// No movement or status bar.
pub const PM_SPINTERMISSION: i32 = 6;

// weaponstate_t
pub const WEAPON_READY: i32 = 0;
pub const WEAPON_RAISING: i32 = 1;
pub const WEAPON_DROPPING: i32 = 2;
pub const WEAPON_FIRING: i32 = 3;

// pmove->pm_flags
pub const PMF_DUCKED: i32 = 1;
pub const PMF_JUMP_HELD: i32 = 2;
/// Go into backwards land.
pub const PMF_BACKWARDS_JUMP: i32 = 8;
/// Coast down to backwards run.
pub const PMF_BACKWARDS_RUN: i32 = 16;
/// `pm_time` is time before rejump.
pub const PMF_TIME_LAND: i32 = 32;
/// `pm_time` is an air-accelerate only time.
pub const PMF_TIME_KNOCKBACK: i32 = 64;
/// `pm_time` is waterjump.
pub const PMF_TIME_WATERJUMP: i32 = 256;
/// Clear after attack and jump buttons come up.
pub const PMF_RESPAWNED: i32 = 512;
pub const PMF_USE_ITEM_HELD: i32 = 1024;
/// Pull towards grapple location.
pub const PMF_GRAPPLE_PULL: i32 = 2048;
/// Spectate following another player.
pub const PMF_FOLLOW: i32 = 4096;
/// Spectate as a scoreboard.
pub const PMF_SCOREBOARD: i32 = 8192;
/// Invulnerability sphere set to full size.
pub const PMF_INVULEXPAND: i32 = 16384;
pub const PMF_ALL_TIMES: i32 = PMF_TIME_WATERJUMP | PMF_TIME_LAND | PMF_TIME_KNOCKBACK;

// usercmd_t->buttons (q_shared.h)
pub const BUTTON_ATTACK: i32 = 1;
/// Displays talk balloon and disables actions.
pub const BUTTON_TALK: i32 = 2;
pub const BUTTON_USE_HOLDABLE: i32 = 4;
pub const BUTTON_GESTURE: i32 = 8;
/// Walking can't just be inferred from `MOVE_RUN`.
pub const BUTTON_WALKING: i32 = 16;
pub const BUTTON_AFFIRMATIVE: i32 = 32;
pub const BUTTON_NEGATIVE: i32 = 64;
pub const BUTTON_GETFLAG: i32 = 128;
pub const BUTTON_GUARDBASE: i32 = 256;
pub const BUTTON_PATROL: i32 = 512;
pub const BUTTON_FOLLOWME: i32 = 1024;
/// Any key whatsoever.
pub const BUTTON_ANY: i32 = 2048;

/// `PS_PMOVEFRAMECOUNTBITS` (q_shared.h).
pub const PS_PMOVEFRAMECOUNTBITS: i32 = 6;

// ---------------------------------------------------------------------
// statIndex_t: player_state->stats[] indexes (retail: no
// STAT_PERSISTANT_POWERUP)

pub const STAT_HEALTH: usize = 0;
pub const STAT_HOLDABLE_ITEM: usize = 1;
/// 16 bit fields.
pub const STAT_WEAPONS: usize = 2;
pub const STAT_ARMOR: usize = 3;
/// Look this direction when dead.
pub const STAT_DEAD_YAW: usize = 4;
/// Bit mask of clients wishing to exit the intermission.
pub const STAT_CLIENTS_READY: usize = 5;
/// Health / armor limit, changeable by handicap.
pub const STAT_MAX_HEALTH: usize = 6;

// persEnum_t: player_state->persistant[] indexes, not cleared on respawn

/// Must not change, server and game both reference it.
pub const PERS_SCORE: usize = 0;
/// Total points damage inflicted so damage beeps can sound on change.
pub const PERS_HITS: usize = 1;
/// Player rank or team rank.
pub const PERS_RANK: usize = 2;
pub const PERS_TEAM: usize = 3;
/// Incremented every respawn.
pub const PERS_SPAWN_COUNT: usize = 4;
/// 16 bits that can be flipped for events.
pub const PERS_PLAYEREVENTS: usize = 5;
/// Clientnum of last damage inflicter.
pub const PERS_ATTACKER: usize = 6;
/// Health/armor of last person we attacked.
pub const PERS_ATTACKEE_ARMOR: usize = 7;
/// Count of the number of times you died.
pub const PERS_KILLED: usize = 8;
/// Two railgun hits in a row.
pub const PERS_IMPRESSIVE_COUNT: usize = 9;
/// Two successive kills in a short amount of time.
pub const PERS_EXCELLENT_COUNT: usize = 10;
pub const PERS_DEFEND_COUNT: usize = 11;
pub const PERS_ASSIST_COUNT: usize = 12;
/// Kills with the gauntlet.
pub const PERS_GAUNTLET_FRAG_COUNT: usize = 13;
pub const PERS_CAPTURES: usize = 14;

// entityState_t->eFlags

/// Don't draw a foe marker over players with `EF_DEAD`.
pub const EF_DEAD: i32 = 0x0000_0001;
/// Used to make players play the prox mine ticking sound (missionpack).
pub const EF_TICKING: i32 = 0x0000_0002;
/// Toggled every time the origin abruptly changes.
pub const EF_TELEPORT_BIT: i32 = 0x0000_0004;
pub const EF_AWARD_EXCELLENT: i32 = 0x0000_0008;
pub const EF_PLAYER_EVENT: i32 = 0x0000_0010;
/// For missiles.
pub const EF_BOUNCE: i32 = 0x0000_0010;
/// For missiles.
pub const EF_BOUNCE_HALF: i32 = 0x0000_0020;
pub const EF_AWARD_GAUNTLET: i32 = 0x0000_0040;
/// May have an event, but no model (unspawned items).
pub const EF_NODRAW: i32 = 0x0000_0080;
/// For lightning gun.
pub const EF_FIRING: i32 = 0x0000_0100;
pub const EF_KAMIKAZE: i32 = 0x0000_0200;
/// Will push otherwise.
pub const EF_MOVER_STOP: i32 = 0x0000_0400;
pub const EF_AWARD_CAP: i32 = 0x0000_0800;
/// Draw a talk balloon.
pub const EF_TALK: i32 = 0x0000_1000;
/// Draw a connection trouble sprite.
pub const EF_CONNECTION: i32 = 0x0000_2000;
/// Already cast a vote.
pub const EF_VOTED: i32 = 0x0000_4000;
pub const EF_AWARD_IMPRESSIVE: i32 = 0x0000_8000;
pub const EF_AWARD_DEFEND: i32 = 0x0001_0000;
pub const EF_AWARD_ASSIST: i32 = 0x0002_0000;
pub const EF_AWARD_DENIED: i32 = 0x0004_0000;
/// Already cast a team vote.
pub const EF_TEAMVOTED: i32 = 0x0008_0000;

// powerup_t (may not have more than 16)
pub const PW_NONE: i32 = 0;
pub const PW_QUAD: i32 = 1;
pub const PW_BATTLESUIT: i32 = 2;
pub const PW_HASTE: i32 = 3;
pub const PW_INVIS: i32 = 4;
pub const PW_REGEN: i32 = 5;
pub const PW_FLIGHT: i32 = 6;
pub const PW_REDFLAG: i32 = 7;
pub const PW_BLUEFLAG: i32 = 8;
pub const PW_NEUTRALFLAG: i32 = 9;
pub const PW_SCOUT: i32 = 10;
pub const PW_GUARD: i32 = 11;
pub const PW_DOUBLER: i32 = 12;
pub const PW_AMMOREGEN: i32 = 13;
pub const PW_INVULNERABILITY: i32 = 14;
pub const PW_NUM_POWERUPS: i32 = 15;

// holdable_t
pub const HI_NONE: i32 = 0;
pub const HI_TELEPORTER: i32 = 1;
pub const HI_MEDKIT: i32 = 2;
pub const HI_KAMIKAZE: i32 = 3;
pub const HI_PORTAL: i32 = 4;
pub const HI_INVULNERABILITY: i32 = 5;
pub const HI_NUM_HOLDABLE: i32 = 6;

// weapon_t (retail: no nailgun/prox launcher/chaingun)
pub const WP_NONE: i32 = 0;
pub const WP_GAUNTLET: i32 = 1;
pub const WP_MACHINEGUN: i32 = 2;
pub const WP_SHOTGUN: i32 = 3;
pub const WP_GRENADE_LAUNCHER: i32 = 4;
pub const WP_ROCKET_LAUNCHER: i32 = 5;
pub const WP_LIGHTNING: i32 = 6;
pub const WP_RAILGUN: i32 = 7;
pub const WP_PLASMAGUN: i32 = 8;
pub const WP_BFG: i32 = 9;
pub const WP_GRAPPLING_HOOK: i32 = 10;
pub const WP_NUM_WEAPONS: i32 = 11;

// reward sounds (stored in ps->persistant[PERS_PLAYEREVENTS])
pub const PLAYEREVENT_DENIEDREWARD: i32 = 0x0001;
pub const PLAYEREVENT_GAUNTLETREWARD: i32 = 0x0002;
pub const PLAYEREVENT_HOLYSHIT: i32 = 0x0004;

// entityState_t->event values. Two bits at the top of the event field are
// incremented with each change so an identical event started twice in a
// row can be distinguished; mask with !EV_EVENT_BITS for the event number.
pub const EV_EVENT_BIT1: i32 = 0x0000_0100;
pub const EV_EVENT_BIT2: i32 = 0x0000_0200;
pub const EV_EVENT_BITS: i32 = EV_EVENT_BIT1 | EV_EVENT_BIT2;

pub const EVENT_VALID_MSEC: i32 = 300;

// entity_event_t
pub const EV_NONE: i32 = 0;
pub const EV_FOOTSTEP: i32 = 1;
pub const EV_FOOTSTEP_METAL: i32 = 2;
pub const EV_FOOTSPLASH: i32 = 3;
pub const EV_FOOTWADE: i32 = 4;
pub const EV_SWIM: i32 = 5;
pub const EV_STEP_4: i32 = 6;
pub const EV_STEP_8: i32 = 7;
pub const EV_STEP_12: i32 = 8;
pub const EV_STEP_16: i32 = 9;
pub const EV_FALL_SHORT: i32 = 10;
pub const EV_FALL_MEDIUM: i32 = 11;
pub const EV_FALL_FAR: i32 = 12;
/// Boing sound at origin, jump sound on player.
pub const EV_JUMP_PAD: i32 = 13;
pub const EV_JUMP: i32 = 14;
/// Foot touches.
pub const EV_WATER_TOUCH: i32 = 15;
/// Foot leaves.
pub const EV_WATER_LEAVE: i32 = 16;
/// Head touches.
pub const EV_WATER_UNDER: i32 = 17;
/// Head leaves.
pub const EV_WATER_CLEAR: i32 = 18;
/// Normal item pickups are predictable.
pub const EV_ITEM_PICKUP: i32 = 19;
/// Powerup / team sounds are broadcast to everyone.
pub const EV_GLOBAL_ITEM_PICKUP: i32 = 20;
pub const EV_NOAMMO: i32 = 21;
pub const EV_CHANGE_WEAPON: i32 = 22;
pub const EV_FIRE_WEAPON: i32 = 23;
pub const EV_USE_ITEM0: i32 = 24;
pub const EV_USE_ITEM1: i32 = 25;
pub const EV_USE_ITEM2: i32 = 26;
pub const EV_USE_ITEM3: i32 = 27;
pub const EV_USE_ITEM4: i32 = 28;
pub const EV_USE_ITEM5: i32 = 29;
pub const EV_USE_ITEM6: i32 = 30;
pub const EV_USE_ITEM7: i32 = 31;
pub const EV_USE_ITEM8: i32 = 32;
pub const EV_USE_ITEM9: i32 = 33;
pub const EV_USE_ITEM10: i32 = 34;
pub const EV_USE_ITEM11: i32 = 35;
pub const EV_USE_ITEM12: i32 = 36;
pub const EV_USE_ITEM13: i32 = 37;
pub const EV_USE_ITEM14: i32 = 38;
pub const EV_USE_ITEM15: i32 = 39;
pub const EV_ITEM_RESPAWN: i32 = 40;
pub const EV_ITEM_POP: i32 = 41;
pub const EV_PLAYER_TELEPORT_IN: i32 = 42;
pub const EV_PLAYER_TELEPORT_OUT: i32 = 43;
/// `event_parm` will be the soundindex.
pub const EV_GRENADE_BOUNCE: i32 = 44;
pub const EV_GENERAL_SOUND: i32 = 45;
/// No attenuation.
pub const EV_GLOBAL_SOUND: i32 = 46;
pub const EV_GLOBAL_TEAM_SOUND: i32 = 47;
pub const EV_BULLET_HIT_FLESH: i32 = 48;
pub const EV_BULLET_HIT_WALL: i32 = 49;
pub const EV_MISSILE_HIT: i32 = 50;
pub const EV_MISSILE_MISS: i32 = 51;
pub const EV_MISSILE_MISS_METAL: i32 = 52;
pub const EV_RAILTRAIL: i32 = 53;
pub const EV_SHOTGUN: i32 = 54;
/// `other_entity_num` is the shooter.
pub const EV_BULLET: i32 = 55;
pub const EV_PAIN: i32 = 56;
pub const EV_DEATH1: i32 = 57;
pub const EV_DEATH2: i32 = 58;
pub const EV_DEATH3: i32 = 59;
pub const EV_OBITUARY: i32 = 60;
pub const EV_POWERUP_QUAD: i32 = 61;
pub const EV_POWERUP_BATTLESUIT: i32 = 62;
pub const EV_POWERUP_REGEN: i32 = 63;
/// Gib a previously living player.
pub const EV_GIB_PLAYER: i32 = 64;
/// Score plum.
pub const EV_SCOREPLUM: i32 = 65;
pub const EV_PROXIMITY_MINE_STICK: i32 = 66;
pub const EV_PROXIMITY_MINE_TRIGGER: i32 = 67;
/// Kamikaze explodes.
pub const EV_KAMIKAZE: i32 = 68;
/// Obelisk explodes.
pub const EV_OBELISKEXPLODE: i32 = 69;
/// Obelisk is in pain.
pub const EV_OBELISKPAIN: i32 = 70;
/// Invulnerability sphere impact.
pub const EV_INVUL_IMPACT: i32 = 71;
/// Invulnerability juiced effect.
pub const EV_JUICED: i32 = 72;
/// Lightning bolt bounced of invulnerability sphere.
pub const EV_LIGHTNINGBOLT: i32 = 73;
pub const EV_DEBUG_LINE: i32 = 74;
pub const EV_STOPLOOPINGSOUND: i32 = 75;
pub const EV_TAUNT: i32 = 76;
pub const EV_TAUNT_YES: i32 = 77;
pub const EV_TAUNT_NO: i32 = 78;
pub const EV_TAUNT_FOLLOWME: i32 = 79;
pub const EV_TAUNT_GETFLAG: i32 = 80;
pub const EV_TAUNT_GUARDBASE: i32 = 81;
pub const EV_TAUNT_PATROL: i32 = 82;

// global_team_sound_t
pub const GTS_RED_CAPTURE: i32 = 0;
pub const GTS_BLUE_CAPTURE: i32 = 1;
pub const GTS_RED_RETURN: i32 = 2;
pub const GTS_BLUE_RETURN: i32 = 3;
pub const GTS_RED_TAKEN: i32 = 4;
pub const GTS_BLUE_TAKEN: i32 = 5;
pub const GTS_REDOBELISK_ATTACKED: i32 = 6;
pub const GTS_BLUEOBELISK_ATTACKED: i32 = 7;
pub const GTS_REDTEAM_SCORED: i32 = 8;
pub const GTS_BLUETEAM_SCORED: i32 = 9;
pub const GTS_REDTEAM_TOOK_LEAD: i32 = 10;
pub const GTS_BLUETEAM_TOOK_LEAD: i32 = 11;
pub const GTS_TEAMS_ARE_TIED: i32 = 12;
pub const GTS_KAMIKAZE: i32 = 13;

// animNumber_t
pub const BOTH_DEATH1: i32 = 0;
pub const BOTH_DEAD1: i32 = 1;
pub const BOTH_DEATH2: i32 = 2;
pub const BOTH_DEAD2: i32 = 3;
pub const BOTH_DEATH3: i32 = 4;
pub const BOTH_DEAD3: i32 = 5;
pub const TORSO_GESTURE: i32 = 6;
pub const TORSO_ATTACK: i32 = 7;
pub const TORSO_ATTACK2: i32 = 8;
pub const TORSO_DROP: i32 = 9;
pub const TORSO_RAISE: i32 = 10;
pub const TORSO_STAND: i32 = 11;
pub const TORSO_STAND2: i32 = 12;
pub const LEGS_WALKCR: i32 = 13;
pub const LEGS_WALK: i32 = 14;
pub const LEGS_RUN: i32 = 15;
pub const LEGS_BACK: i32 = 16;
pub const LEGS_SWIM: i32 = 17;
pub const LEGS_JUMP: i32 = 18;
pub const LEGS_LAND: i32 = 19;
pub const LEGS_JUMPB: i32 = 20;
pub const LEGS_LANDB: i32 = 21;
pub const LEGS_IDLE: i32 = 22;
pub const LEGS_IDLECR: i32 = 23;
pub const LEGS_TURN: i32 = 24;
pub const TORSO_GETFLAG: i32 = 25;
pub const TORSO_GUARDBASE: i32 = 26;
pub const TORSO_PATROL: i32 = 27;
pub const TORSO_FOLLOWME: i32 = 28;
pub const TORSO_AFFIRMATIVE: i32 = 29;
pub const TORSO_NEGATIVE: i32 = 30;
pub const MAX_ANIMATIONS: i32 = 31;
pub const LEGS_BACKCR: i32 = 32;
pub const LEGS_BACKWALK: i32 = 33;
pub const FLAG_RUN: i32 = 34;
pub const FLAG_STAND: i32 = 35;
pub const FLAG_STAND2RUN: i32 = 36;
pub const MAX_TOTALANIMATIONS: i32 = 37;

/// `animation_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Animation {
    pub first_frame: i32,
    pub num_frames: i32,
    /// 0 to `num_frames`.
    pub loop_frames: i32,
    /// Msec between frames.
    pub frame_lerp: i32,
    /// Msec to get to first frame.
    pub initial_lerp: i32,
    /// True if animation is reversed.
    pub reversed: i32,
    /// True if animation should flipflop back to base.
    pub flipflop: i32,
}

/// Flipped every time an animation changes so a restart of the same anim
/// can be detected.
pub const ANIM_TOGGLEBIT: i32 = 128;

// team_t
pub const TEAM_FREE: i32 = 0;
pub const TEAM_RED: i32 = 1;
pub const TEAM_BLUE: i32 = 2;
pub const TEAM_SPECTATOR: i32 = 3;
pub const TEAM_NUM_TEAMS: i32 = 4;

/// Time between location updates.
pub const TEAM_LOCATION_UPDATE_TIME: i32 = 1000;
/// How many players on the overlay.
pub const TEAM_MAXOVERLAY: i32 = 32;

// teamtask_t
pub const TEAMTASK_NONE: i32 = 0;
pub const TEAMTASK_OFFENSE: i32 = 1;
pub const TEAMTASK_DEFENSE: i32 = 2;
pub const TEAMTASK_PATROL: i32 = 3;
pub const TEAMTASK_FOLLOW: i32 = 4;
pub const TEAMTASK_RETRIEVE: i32 = 5;
pub const TEAMTASK_ESCORT: i32 = 6;
pub const TEAMTASK_CAMP: i32 = 7;

// meansOfDeath_t (retail: no missionpack entries)
pub const MOD_UNKNOWN: i32 = 0;
pub const MOD_SHOTGUN: i32 = 1;
pub const MOD_GAUNTLET: i32 = 2;
pub const MOD_MACHINEGUN: i32 = 3;
pub const MOD_GRENADE: i32 = 4;
pub const MOD_GRENADE_SPLASH: i32 = 5;
pub const MOD_ROCKET: i32 = 6;
pub const MOD_ROCKET_SPLASH: i32 = 7;
pub const MOD_PLASMA: i32 = 8;
pub const MOD_PLASMA_SPLASH: i32 = 9;
pub const MOD_RAILGUN: i32 = 10;
pub const MOD_LIGHTNING: i32 = 11;
pub const MOD_BFG: i32 = 12;
pub const MOD_BFG_SPLASH: i32 = 13;
pub const MOD_WATER: i32 = 14;
pub const MOD_SLIME: i32 = 15;
pub const MOD_LAVA: i32 = 16;
pub const MOD_CRUSH: i32 = 17;
pub const MOD_TELEFRAG: i32 = 18;
pub const MOD_FALLING: i32 = 19;
pub const MOD_SUICIDE: i32 = 20;
pub const MOD_TARGET_LASER: i32 = 21;
pub const MOD_TRIGGER_HURT: i32 = 22;
pub const MOD_GRAPPLE: i32 = 23;

// itemType_t (gitem_t->giType)
pub const IT_BAD: i32 = 0;
/// EFX: rotate + upscale + minlight.
pub const IT_WEAPON: i32 = 1;
/// EFX: rotate.
pub const IT_AMMO: i32 = 2;
/// EFX: rotate + minlight.
pub const IT_ARMOR: i32 = 3;
/// EFX: static external sphere + rotating internal.
pub const IT_HEALTH: i32 = 4;
/// Instant on, timer based. EFX: rotate + external ring that rotates.
pub const IT_POWERUP: i32 = 5;
/// Single use, holdable item. EFX: rotate + bob.
pub const IT_HOLDABLE: i32 = 6;
pub const IT_PERSISTANT_POWERUP: i32 = 7;
pub const IT_TEAM: i32 = 8;

pub const MAX_ITEM_MODELS: usize = 4;

// g_dmflags->integer flags
pub const DF_NO_FALLING: i32 = 8;
pub const DF_FIXED_FOV: i32 = 16;
pub const DF_NO_FOOTSTEPS: i32 = 32;

// content masks (also in q3_shared::surfaceflags)
pub use q3_shared::surfaceflags::{
    MASK_ALL, MASK_DEADSOLID, MASK_OPAQUE, MASK_PLAYERSOLID, MASK_SHOT, MASK_SOLID, MASK_WATER,
};

// entityType_t (entityState_t->eType)
pub const ET_GENERAL: i32 = 0;
pub const ET_PLAYER: i32 = 1;
pub const ET_ITEM: i32 = 2;
pub const ET_MISSILE: i32 = 3;
pub const ET_MOVER: i32 = 4;
pub const ET_BEAM: i32 = 5;
pub const ET_PORTAL: i32 = 6;
pub const ET_SPEAKER: i32 = 7;
pub const ET_PUSH_TRIGGER: i32 = 8;
pub const ET_TELEPORT_TRIGGER: i32 = 9;
pub const ET_INVISIBLE: i32 = 10;
/// Grapple hooked on wall.
pub const ET_GRAPPLE: i32 = 11;
pub const ET_TEAM: i32 = 12;
/// Any of the `EV_*` events can be added freestanding by setting `e_type`
/// to `ET_EVENTS + event_num`.
pub const ET_EVENTS: i32 = 13;

pub const ARENAS_PER_TIER: i32 = 4;
pub const MAX_ARENAS: usize = 1024;
pub const MAX_ARENAS_TEXT: usize = 8192;
pub const MAX_BOTS: usize = 1024;
pub const MAX_BOTS_TEXT: usize = 8192;

// Kamikaze: 1st shockwave times
pub const KAMI_SHOCKWAVE_STARTTIME: i32 = 0;
pub const KAMI_SHOCKWAVEFADE_STARTTIME: i32 = 1500;
pub const KAMI_SHOCKWAVE_ENDTIME: i32 = 2000;
// explosion/implosion times
pub const KAMI_EXPLODE_STARTTIME: i32 = 250;
pub const KAMI_IMPLODE_STARTTIME: i32 = 2000;
pub const KAMI_IMPLODE_ENDTIME: i32 = 2250;
// 2nd shockwave times
pub const KAMI_SHOCKWAVE2_STARTTIME: i32 = 2000;
pub const KAMI_SHOCKWAVE2FADE_STARTTIME: i32 = 2500;
pub const KAMI_SHOCKWAVE2_ENDTIME: i32 = 3000;
// radius of the models without scaling
pub const KAMI_SHOCKWAVEMODEL_RADIUS: i32 = 88;
pub const KAMI_BOOMSPHEREMODEL_RADIUS: i32 = 72;
// maximum radius of the models during the effect
pub const KAMI_SHOCKWAVE_MAXRADIUS: i32 = 1320;
pub const KAMI_BOOMSPHERE_MAXRADIUS: i32 = 720;
pub const KAMI_SHOCKWAVE2_MAXRADIUS: i32 = 704;

// ---------------------------------------------------------------------
// bg_local.h

/// Can't walk on very steep slopes.
pub const MIN_WALK_NORMAL: f32 = 0.7;
pub const STEPSIZE: f32 = 18.0;
pub const JUMP_VELOCITY: f32 = 270.0;
pub const TIMER_LAND: i32 = 130;
pub const TIMER_GESTURE: i32 = 34 * 66 + 50;
pub const OVERCLIP: f32 = 1.001;
