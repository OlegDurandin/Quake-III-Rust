//! The cgame's types and module state (port of `code/cgame/cg_local.h`,
//! retail baseq3: no `MISSIONPACK`).
//!
//! The C globals (`cg`, `cgs`, `cg_entities`, `cg_weapons`, `cg_items`, the
//! cvar table, the local entity and mark pools, ...) all live in one
//! [`Cg`], which implements [`CgameExport`](crate::CgameExport). The
//! functions of each `cg_*.c` file are `impl Cg` blocks in the module of
//! the same name; they take the engine as `imp: &mut dyn CgameImport` for
//! the duration of the call.
//!
//! Pointer conventions:
//! - `centity_t *` is an index into [`Cg::cg_entities`]; the extra slot
//!   [`PREDICTED_ENTITY`] is `cg.predictedPlayerEntity`.
//! - `cg.snap` / `cg.nextSnap` are indices into `cg.active_snapshots`
//!   ([`CgState::snap`], [`CgState::next_snap`]).
//! - `localEntity_t *` / `markPoly_t *` are indices into their pools.
//! - `animation_t *` in a [`LerpFrame`] is a copy of the animation.
//! - `weaponInfo_t` function pointers are the enums [`MissileTrail`] and
//!   [`EjectBrass`].

use q3_bg::items::GItem;
use q3_bg::{Animation, MAX_ITEMS, MAX_ITEM_MODELS, MAX_TOTALANIMATIONS, TEAM_MAXOVERLAY};
use q3_common::cvar::flags;
use q3_shared::math::{Vec3, Vec4};
use q3_shared::modules::{GameState, VmCvar};
use q3_shared::state::{EntityState, PlayerState, Trajectory};
use q3_shared::tr_types::{GlConfig, PolyVert, RefDef, RefEntity};
use q3_shared::{MAX_CLIENTS, MAX_GENTITIES, MAX_MODELS, MAX_SOUNDS, MAX_WEAPONS};

use crate::Snapshot;

// ---------------------------------------------------------------------------
// constants

pub const POWERUP_BLINKS: i32 = 5;
pub const POWERUP_BLINK_TIME: i32 = 1000;
pub const FADE_TIME: i32 = 200;
pub const PULSE_TIME: i32 = 200;
pub const DAMAGE_DEFLECT_TIME: i32 = 100;
pub const DAMAGE_RETURN_TIME: i32 = 400;
pub const DAMAGE_TIME: i32 = 500;
pub const LAND_DEFLECT_TIME: i32 = 150;
pub const LAND_RETURN_TIME: i32 = 300;
pub const STEP_TIME: i32 = 200;
pub const DUCK_TIME: i32 = 100;
pub const PAIN_TWITCH_TIME: i32 = 200;
pub const WEAPON_SELECT_TIME: i32 = 1400;
pub const ITEM_SCALEUP_TIME: i32 = 1000;
pub const ZOOM_TIME: i32 = 150;
pub const ITEM_BLOB_TIME: i32 = 200;
pub const MUZZLE_FLASH_TIME: i32 = 20;
/// Time for fragments to sink into ground before going away.
pub const SINK_TIME: i32 = 1000;
pub const ATTACKER_HEAD_TIME: i32 = 10000;
pub const REWARD_TIME: i32 = 3000;

/// Amount to scale up the icons when activating.
pub const PULSE_SCALE: f32 = 1.5;

pub const MAX_STEP_CHANGE: f32 = 32.0;

pub const MAX_VERTS_ON_POLY: usize = 10;
pub const MAX_MARK_POLYS: usize = 256;

/// Num frame for '-' stats digit.
pub const STAT_MINUS: usize = 10;

pub const ICON_SIZE: i32 = 48;
pub const CHAR_WIDTH: i32 = 32;
pub const CHAR_HEIGHT: i32 = 48;
pub const TEXT_ICON_SPACE: i32 = 4;

pub const TEAMCHAT_WIDTH: usize = 80;
pub const TEAMCHAT_HEIGHT: usize = 8;

/// Very large characters.
pub const GIANT_WIDTH: i32 = 32;
pub const GIANT_HEIGHT: i32 = 48;

pub const NUM_CROSSHAIRS: usize = 10;

pub const TEAM_OVERLAY_MAXNAME_WIDTH: usize = 12;
pub const TEAM_OVERLAY_MAXLOCATION_WIDTH: usize = 16;

pub const DEFAULT_MODEL: &str = "sarge";
pub const DEFAULT_TEAM_MODEL: &str = "sarge";
pub const DEFAULT_TEAM_HEAD: &str = "sarge";

/// Ferrovane's player model (GAME.md): the maintenance drone, made by
/// `fv-content`; its skins colour the pilot and each opponent.
pub const FV_DEFAULT_MODEL: &str = "drone";

/// [`DEFAULT_MODEL`] of the running profile.
pub fn default_model() -> &'static str {
    if q3_bg::profile::ferrovane() { FV_DEFAULT_MODEL } else { DEFAULT_MODEL }
}

/// [`DEFAULT_TEAM_MODEL`] of the running profile.
pub fn default_team_model() -> &'static str {
    if q3_bg::profile::ferrovane() { FV_DEFAULT_MODEL } else { DEFAULT_TEAM_MODEL }
}

/// [`DEFAULT_TEAM_HEAD`] of the running profile.
pub fn default_team_head() -> &'static str {
    if q3_bg::profile::ferrovane() { FV_DEFAULT_MODEL } else { DEFAULT_TEAM_HEAD }
}

pub const DEFAULT_REDTEAM_NAME: &str = "Stroggs";
pub const DEFAULT_BLUETEAM_NAME: &str = "Pagans";

/// `MAX_TEAMNAME` (q_shared.h).
pub const MAX_TEAMNAME: usize = 32;

/// `MAX_CUSTOM_SOUNDS`.
pub const MAX_CUSTOM_SOUNDS: usize = 32;

pub const MAX_SKULLTRAIL: usize = 10;
pub const MAX_REWARDSTACK: usize = 10;
pub const MAX_SOUNDBUFFER: usize = 20;
pub const MAX_PREDICTED_EVENTS: usize = 16;

/// `cg.predictedPlayerEntity`'s index in [`Cg::cg_entities`] (one past
/// the `MAX_GENTITIES` real entities).
pub const PREDICTED_ENTITY: usize = MAX_GENTITIES;

// footstep_t
pub const FOOTSTEP_NORMAL: usize = 0;
pub const FOOTSTEP_BOOT: usize = 1;
pub const FOOTSTEP_FLESH: usize = 2;
pub const FOOTSTEP_MECH: usize = 3;
pub const FOOTSTEP_ENERGY: usize = 4;
pub const FOOTSTEP_METAL: usize = 5;
pub const FOOTSTEP_SPLASH: usize = 6;
pub const FOOTSTEP_TOTAL: usize = 7;

// impactSound_t
pub const IMPACTSOUND_DEFAULT: i32 = 0;
pub const IMPACTSOUND_METAL: i32 = 1;
pub const IMPACTSOUND_FLESH: i32 = 2;

// leType_t
pub const LE_MARK: i32 = 0;
pub const LE_EXPLOSION: i32 = 1;
pub const LE_SPRITE_EXPLOSION: i32 = 2;
pub const LE_FRAGMENT: i32 = 3;
pub const LE_MOVE_SCALE_FADE: i32 = 4;
pub const LE_FALL_SCALE_FADE: i32 = 5;
pub const LE_FADE_RGB: i32 = 6;
pub const LE_SCALE_FADE: i32 = 7;
pub const LE_SCOREPLUM: i32 = 8;

// leFlag_t
/// Do not scale size over time.
pub const LEF_PUFF_DONT_SCALE: i32 = 0x0001;
/// Tumble over time, used for ejecting shells.
pub const LEF_TUMBLE: i32 = 0x0002;
/// Sound 1 for kamikaze.
pub const LEF_SOUND1: i32 = 0x0004;
/// Sound 2 for kamikaze.
pub const LEF_SOUND2: i32 = 0x0008;

// leMarkType_t: fragment local entities can leave marks on walls
pub const LEMT_NONE: i32 = 0;
pub const LEMT_BURN: i32 = 1;
pub const LEMT_BLOOD: i32 = 2;

// leBounceSoundType_t: fragment local entities can make sounds on impacts
pub const LEBS_NONE: i32 = 0;
pub const LEBS_BLOOD: i32 = 1;
pub const LEBS_BRASS: i32 = 2;

// q3print_t
pub const SYSTEM_PRINT: i32 = 0;
pub const CHAT_PRINT: i32 = 1;
pub const TEAMCHAT_PRINT: i32 = 2;

// sound channels (soundChannel_t, q_shared.h)
pub const CHAN_AUTO: i32 = 0;
/// Menu sounds, etc.
pub const CHAN_LOCAL: i32 = 1;
pub const CHAN_WEAPON: i32 = 2;
pub const CHAN_VOICE: i32 = 3;
pub const CHAN_ITEM: i32 = 4;
pub const CHAN_BODY: i32 = 5;
/// Chat messages, etc.
pub const CHAN_LOCAL_SOUND: i32 = 6;
/// Announcer voices, etc.
pub const CHAN_ANNOUNCER: i32 = 7;

// key catchers (keycatch, q_shared.h)
pub const KEYCATCH_CONSOLE: i32 = 0x0001;
pub const KEYCATCH_UI: i32 = 0x0002;
pub const KEYCATCH_MESSAGE: i32 = 0x0004;
pub const KEYCATCH_CGAME: i32 = 0x0008;

// UI_DrawProportionalString styles (q_shared.h)
pub const UI_LEFT: i32 = 0x0000_0000;
pub const UI_CENTER: i32 = 0x0000_0001;
pub const UI_RIGHT: i32 = 0x0000_0002;
pub const UI_FORMATMASK: i32 = 0x0000_0007;
pub const UI_SMALLFONT: i32 = 0x0000_0010;
pub const UI_BIGFONT: i32 = 0x0000_0020;
pub const UI_GIANTFONT: i32 = 0x0000_0040;
pub const UI_DROPSHADOW: i32 = 0x0000_0800;
pub const UI_BLINK: i32 = 0x0000_1000;
pub const UI_INVERSE: i32 = 0x0000_2000;
pub const UI_PULSE: i32 = 0x0000_4000;

// screen layout (q_shared.h)
pub const SCREEN_WIDTH: i32 = 640;
pub const SCREEN_HEIGHT: i32 = 480;
pub const TINYCHAR_WIDTH: i32 = SMALLCHAR_WIDTH;
pub const TINYCHAR_HEIGHT: i32 = SMALLCHAR_HEIGHT / 2;
pub const SMALLCHAR_WIDTH: i32 = 8;
pub const SMALLCHAR_HEIGHT: i32 = 16;
pub const BIGCHAR_WIDTH: i32 = 16;
pub const BIGCHAR_HEIGHT: i32 = 16;
pub const GIANTCHAR_WIDTH: i32 = 32;
pub const GIANTCHAR_HEIGHT: i32 = 48;

/// `CVAR_*` flags as the cvar table uses them.
pub const CVAR_ARCHIVE: i32 = flags::ARCHIVE as i32;
pub const CVAR_USERINFO: i32 = flags::USERINFO as i32;
pub const CVAR_SERVERINFO: i32 = flags::SERVERINFO as i32;
pub const CVAR_SYSTEMINFO: i32 = flags::SYSTEMINFO as i32;
pub const CVAR_ROM: i32 = flags::ROM as i32;
pub const CVAR_CHEAT: i32 = flags::CHEAT as i32;

// ---------------------------------------------------------------------------
// entities

/// `lerpFrame_t`: when changing animation, set `animation_time` to
/// `frame_time` + lerping time. The current lerp will finish out, then it
/// will lerp to the new animation.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LerpFrame {
    pub old_frame: i32,
    /// Time when `old_frame` was exactly on.
    pub old_frame_time: i32,
    pub frame: i32,
    /// Time when `frame` will be exactly on.
    pub frame_time: i32,
    pub backlerp: f32,
    pub yaw_angle: f32,
    pub yawing: bool,
    pub pitch_angle: f32,
    pub pitching: bool,
    /// May include `ANIM_TOGGLEBIT`.
    pub animation_number: i32,
    /// `animation`: a copy of the client's animation (`None` = NULL).
    pub animation: Option<Animation>,
    /// Time when the first frame of the animation will be exact.
    pub animation_time: i32,
}

/// `playerEntity_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerEntity {
    pub legs: LerpFrame,
    pub torso: LerpFrame,
    pub flag: LerpFrame,
    pub pain_time: i32,
    /// Flip from 0 to 1.
    pub pain_direction: i32,
    pub lightning_firing: i32,
    // railgun trail spawning
    pub railgun_impact: Vec3,
    pub railgun_flash: bool,
    pub rail_fire_time: i32,
    // machinegun spinning
    pub barrel_angle: f32,
    pub barrel_time: i32,
    pub barrel_spinning: bool,
}

/// `centity_t`: has a direct correspondence with `gentity_t` in the game,
/// but only the `entityState_t` is directly communicated to the cgame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CEntity {
    /// From cg.frame.
    pub current_state: EntityState,
    /// From cg.nextFrame, if available.
    pub next_state: EntityState,
    /// True if next is valid to interpolate to.
    pub interpolate: bool,
    /// True if cg.frame holds this entity.
    pub current_valid: bool,
    pub muzzle_flash_time: i32,
    pub previous_event: i32,
    pub teleport_flag: i32,
    /// So missile trails can handle dropped initial packets.
    pub trail_time: i32,
    pub dust_trail_time: i32,
    pub misc_time: i32,
    pub item_respawn_time: Option<i32>,
    /// Last time this entity was found in a snapshot.
    pub snap_shot_time: i32,
    pub pe: PlayerEntity,
    /// Decay the error from this time.
    pub error_time: i32,
    pub error_origin: Vec3,
    pub error_angles: Vec3,
    /// False if origin / angles is an interpolation.
    pub extrapolated: bool,
    pub raw_origin: Vec3,
    pub raw_angles: Vec3,
    pub beam_end: Vec3,
    /// Exact interpolated position of entity on this frame.
    pub lerp_origin: Vec3,
    pub lerp_angles: Vec3,
}

/// `markPoly_t` (the links are pool indices, see `marks.rs`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MarkPoly {
    pub prev_mark: usize,
    pub next_mark: usize,
    pub time: i32,
    pub mark_shader: i32,
    /// Fade alpha instead of rgb.
    pub alpha_fade: bool,
    pub color: [f32; 4],
    /// `poly.numVerts`.
    pub num_verts: usize,
    pub verts: [PolyVert; MAX_VERTS_ON_POLY],
}

/// `localEntity_t` (the links are pool indices, see `localents.rs`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LocalEntity {
    pub prev: usize,
    pub next: usize,
    /// `LE_*`.
    pub le_type: i32,
    /// `LEF_*`.
    pub le_flags: i32,
    pub start_time: i32,
    pub end_time: i32,
    pub fade_in_time: i32,
    /// 1.0 / (end_time - start_time).
    pub life_rate: f32,
    pub pos: Trajectory,
    pub angles: Trajectory,
    /// 0.0 = no bounce, 1.0 = perfect.
    pub bounce_factor: f32,
    pub color: [f32; 4],
    pub radius: f32,
    pub light: f32,
    pub light_color: Vec3,
    /// `LEMT_*`: mark to leave on fragment impact.
    pub le_mark_type: i32,
    /// `LEBS_*`.
    pub le_bounce_sound_type: i32,
    pub ref_entity: RefEntity,
}

// ---------------------------------------------------------------------------

/// `score_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Score {
    pub client: i32,
    pub score: i32,
    pub ping: i32,
    pub time: i32,
    pub score_flags: i32,
    pub power_ups: i32,
    pub accuracy: i32,
    pub impressive_count: i32,
    pub excellent_count: i32,
    pub guantlet_count: i32,
    pub defend_count: i32,
    pub assist_count: i32,
    pub captures: i32,
    pub perfect: bool,
    pub team: i32,
}

/// `clientInfo_t`: each client has an associated clientInfo_t that
/// contains media references necessary to present the client model and
/// other color coded effects. Regenerated each time a client's
/// configstring changes, usually as a result of a userinfo (name, model,
/// etc) change.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientInfo {
    pub info_valid: bool,
    pub name: String,
    /// `team_t`.
    pub team: i32,
    /// 0 = not bot, 1-5 = bot.
    pub bot_skill: i32,
    pub color1: Vec3,
    pub color2: Vec3,
    /// Updated by score servercmds.
    pub score: i32,
    /// Location index for team mode.
    pub location: i32,
    /// You only get this info about your teammates.
    pub health: i32,
    pub armor: i32,
    pub cur_weapon: i32,
    pub handicap: i32,
    /// In tourney mode.
    pub wins: i32,
    pub losses: i32,
    /// Task in teamplay (offence/defence).
    pub team_task: i32,
    /// True when this is a team leader.
    pub team_leader: bool,
    /// So can display quad/flag status.
    pub powerups: i32,
    pub medkit_usage_time: i32,
    pub invulnerability_start_time: i32,
    pub invulnerability_stop_time: i32,
    pub breath_puff_time: i32,
    // when clientinfo is changed, the loading of models/skins/sounds can be
    // deferred until you are dead, to prevent hitches in gameplay
    pub model_name: String,
    pub skin_name: String,
    pub head_model_name: String,
    pub head_skin_name: String,
    pub red_team: String,
    pub blue_team: String,
    pub deferred: bool,
    /// True if using the new mission pack animations.
    pub new_anims: bool,
    /// True if legs yaw is always the same as torso yaw.
    pub fixedlegs: bool,
    /// True if torso never changes yaw.
    pub fixedtorso: bool,
    /// Move head in icon views.
    pub head_offset: Vec3,
    /// `footstep_t` (`FOOTSTEP_*`).
    pub footsteps: usize,
    /// `gender_t` (from model).
    pub gender: i32,
    pub legs_model: i32,
    pub legs_skin: i32,
    pub torso_model: i32,
    pub torso_skin: i32,
    pub head_model: i32,
    pub head_skin: i32,
    pub model_icon: i32,
    pub animations: [Animation; MAX_TOTALANIMATIONS as usize],
    pub sounds: [i32; MAX_CUSTOM_SOUNDS],
}

impl Default for ClientInfo {
    fn default() -> Self {
        ClientInfo {
            info_valid: false,
            name: String::new(),
            team: 0,
            bot_skill: 0,
            color1: Vec3::ZERO,
            color2: Vec3::ZERO,
            score: 0,
            location: 0,
            health: 0,
            armor: 0,
            cur_weapon: 0,
            handicap: 0,
            wins: 0,
            losses: 0,
            team_task: 0,
            team_leader: false,
            powerups: 0,
            medkit_usage_time: 0,
            invulnerability_start_time: 0,
            invulnerability_stop_time: 0,
            breath_puff_time: 0,
            model_name: String::new(),
            skin_name: String::new(),
            head_model_name: String::new(),
            head_skin_name: String::new(),
            red_team: String::new(),
            blue_team: String::new(),
            deferred: false,
            new_anims: false,
            fixedlegs: false,
            fixedtorso: false,
            head_offset: Vec3::ZERO,
            footsteps: FOOTSTEP_NORMAL,
            gender: 0,
            legs_model: 0,
            legs_skin: 0,
            torso_model: 0,
            torso_skin: 0,
            head_model: 0,
            head_skin: 0,
            model_icon: 0,
            animations: [Animation::default(); MAX_TOTALANIMATIONS as usize],
            sounds: [0; MAX_CUSTOM_SOUNDS],
        }
    }
}

/// `weaponInfo_t.missileTrailFunc`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MissileTrail {
    #[default]
    None,
    /// `CG_RocketTrail`.
    Rocket,
    /// `CG_GrenadeTrail`.
    Grenade,
    /// `CG_PlasmaTrail`.
    Plasma,
    /// `CG_GrappleTrail`.
    Grapple,
}

/// `weaponInfo_t.ejectBrassFunc`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EjectBrass {
    #[default]
    None,
    /// `CG_MachineGunEjectBrass`.
    MachineGun,
    /// `CG_ShotgunEjectBrass`.
    Shotgun,
}

/// `weaponInfo_t`: each `WP_*` weapon has one, with the media references
/// necessary to present the weapon and its effects.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WeaponInfo {
    pub registered: bool,
    pub item: Option<&'static GItem>,
    /// The hands don't actually draw, they just position the weapon.
    pub hands_model: i32,
    pub weapon_model: i32,
    pub barrel_model: i32,
    pub flash_model: i32,
    /// So it will rotate centered instead of by tag.
    pub weapon_midpoint: Vec3,
    pub flash_dlight: f32,
    pub flash_dlight_color: Vec3,
    /// Fast firing weapons randomly choose.
    pub flash_sound: [i32; 4],
    pub weapon_icon: i32,
    pub ammo_icon: i32,
    pub ammo_model: i32,
    pub missile_model: i32,
    pub missile_sound: i32,
    pub missile_trail_func: MissileTrail,
    pub missile_dlight: f32,
    pub missile_dlight_color: Vec3,
    pub missile_renderfx: i32,
    pub eject_brass_func: EjectBrass,
    pub trail_radius: f32,
    pub wi_trail_time: f32,
    pub ready_sound: i32,
    pub firing_sound: i32,
    pub loop_fire_sound: bool,
}

/// `itemInfo_t`: each `IT_*` item has one, with the media references
/// necessary to present the item and its effects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ItemInfo {
    pub registered: bool,
    pub models: [i32; MAX_ITEM_MODELS],
    pub icon: i32,
}

/// `skulltrail_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SkullTrail {
    pub positions: [Vec3; MAX_SKULLTRAIL],
    pub numpositions: i32,
}

// ---------------------------------------------------------------------------

/// `cg_t`: all `cg.stepTime`, `cg.duckTime`, `cg.landTime`, etc are set to
/// `cg.time` when the action occurs, and they will have visible effects
/// for `STEP_TIME` or whatever msec after.
#[derive(Debug, Clone)]
pub struct CgState {
    /// Incremented each frame.
    pub client_frame: i32,
    pub client_num: i32,
    pub demo_playback: bool,
    /// Taking a level menu screenshot.
    pub level_shot: bool,
    pub deferred_player_loading: i32,
    /// Don't defer players at initial startup.
    pub loading: bool,
    /// Don't play voice rewards, because game will end shortly.
    pub intermission_started: bool,

    // there are only one or two snapshot_t that are relevant at a time
    /// The number of snapshots the client system has received.
    pub latest_snapshot_num: i32,
    /// The time from `latest_snapshot_num`, so we don't need to read the
    /// snapshot yet.
    pub latest_snapshot_time: i32,
    /// `cg.snap` (`snap.serverTime <= cg.time`): index into
    /// `active_snapshots`, `None` = NULL.
    pub snap: Option<usize>,
    /// `cg.nextSnap` (`nextSnap.serverTime > cg.time`), or `None`.
    pub next_snap: Option<usize>,
    pub active_snapshots: Box<[Snapshot; 2]>,

    /// `(cg.time - cg.frame->serverTime) / (cg.nextFrame->serverTime -
    /// cg.frame->serverTime)`.
    pub frame_interpolation: f32,
    pub this_frame_teleport: bool,
    pub next_frame_teleport: bool,
    /// cg.time - cg.oldTime.
    pub frametime: i32,
    /// The time value that the client is rendering at.
    pub time: i32,
    /// Time at last frame, used for missile trails and prediction checking.
    pub old_time: i32,
    /// Either cg.snap->time or cg.nextSnap->time.
    pub physics_time: i32,
    /// 5 min, 1 min, overtime.
    pub timelimit_warnings: i32,
    pub fraglimit_warnings: i32,
    /// Set on a map restart to set back the weapon.
    pub map_restart: bool,
    /// During deaths, chasecams, etc.
    pub rendering_third_person: bool,

    // prediction state
    /// True if prediction has hit a trigger_teleport.
    pub hyperspace: bool,
    pub predicted_player_state: PlayerState,
    // predictedPlayerEntity: cg_entities[PREDICTED_ENTITY]
    /// Clear until the first call to `CG_PredictPlayerState`.
    pub valid_pps: bool,
    pub predicted_error_time: i32,
    pub predicted_error: Vec3,
    pub event_sequence: i32,
    pub predictable_events: [i32; MAX_PREDICTED_EVENTS],
    /// For stair up smoothing.
    pub step_change: f32,
    pub step_time: i32,
    /// For duck viewheight smoothing.
    pub duck_change: f32,
    pub duck_time: i32,
    /// For landing hard.
    pub land_change: f32,
    pub land_time: i32,

    // input state sent to server
    pub weapon_select: i32,

    // auto rotating items
    pub auto_angles: Vec3,
    pub auto_axis: [Vec3; 3],
    pub auto_angles_fast: Vec3,
    pub auto_axis_fast: [Vec3; 3],

    // view rendering
    pub refdef: RefDef,
    /// Will be converted to refdef.viewaxis.
    pub refdef_view_angles: Vec3,

    // zoom key
    pub zoomed: bool,
    pub zoom_time: i32,
    pub zoom_sensitivity: f32,

    /// Information screen text during loading.
    pub info_screen_text: String,

    // scoreboard
    pub scores_request_time: i32,
    pub num_scores: i32,
    pub selected_score: i32,
    pub team_scores: [i32; 2],
    pub scores: [Score; MAX_CLIENTS],
    pub show_scores: bool,
    pub score_board_showing: bool,
    pub score_fade_time: i32,
    pub killer_name: String,
    /// List of names.
    pub spectator_list: String,
    /// Length of list.
    pub spectator_len: i32,
    /// Width in device units.
    pub spectator_width: f32,
    /// Next time to offset.
    pub spectator_time: i32,
    /// Current paint x.
    pub spectator_paint_x: i32,
    pub spectator_paint_x2: i32,
    /// Current offset from start.
    pub spectator_offset: i32,
    pub spectator_paint_len: i32,

    // skull trails
    pub skulltrails: [SkullTrail; MAX_CLIENTS],

    // centerprinting
    pub center_print_time: i32,
    pub center_print_char_width: i32,
    pub center_print_y: i32,
    pub center_print: String,
    pub center_print_lines: i32,

    /// Low ammo warning state: 1 = low, 2 = empty.
    pub low_ammo_warning: i32,
    /// Kill timers for carnage reward.
    pub last_kill_time: i32,

    // crosshair client ID
    pub crosshair_client_num: i32,
    pub crosshair_client_time: i32,

    // powerup active flashing
    pub powerup_active: i32,
    pub powerup_time: i32,

    // attacking player
    pub attacker_time: i32,
    pub voice_time: i32,

    // reward medals
    pub reward_stack: i32,
    pub reward_time: i32,
    pub reward_count: [i32; MAX_REWARDSTACK],
    pub reward_shader: [i32; MAX_REWARDSTACK],
    pub reward_sound: [i32; MAX_REWARDSTACK],

    // sound buffer mainly for announcer sounds
    pub sound_buffer_in: i32,
    pub sound_buffer_out: i32,
    pub sound_time: i32,
    pub sound_buffer: [i32; MAX_SOUNDBUFFER],

    // for voice chat buffer
    pub voice_chat_time: i32,
    pub voice_chat_buffer_in: i32,
    pub voice_chat_buffer_out: i32,

    // warmup countdown
    pub warmup: i32,
    pub warmup_count: i32,

    pub item_pickup: i32,
    pub item_pickup_time: i32,
    /// The pulse around the crosshair is timed separately.
    pub item_pickup_blend_time: i32,

    pub weapon_select_time: i32,
    pub weapon_animation: i32,
    pub weapon_animation_time: i32,

    // blend blobs
    pub damage_time: f32,
    pub damage_x: f32,
    pub damage_y: f32,
    pub damage_value: f32,

    // status bar head
    pub head_yaw: f32,
    pub head_end_pitch: f32,
    pub head_end_yaw: f32,
    pub head_end_time: i32,
    pub head_start_pitch: f32,
    pub head_start_yaw: f32,
    pub head_start_time: i32,

    // view movement
    pub v_dmg_time: f32,
    pub v_dmg_pitch: f32,
    pub v_dmg_roll: f32,

    /// Weapon kicks.
    pub kick_angles: Vec3,
    pub kick_origin: Vec3,

    // temp working variables for player view
    pub bobfracsin: f32,
    pub bobcycle: i32,
    pub xyspeed: f32,
    pub next_orbit_time: i32,

    // development tool
    pub test_model_entity: RefEntity,
    pub test_model_name: String,
    pub test_gun: bool,
}

impl Default for CgState {
    fn default() -> Self {
        CgState {
            client_frame: 0,
            client_num: 0,
            demo_playback: false,
            level_shot: false,
            deferred_player_loading: 0,
            loading: false,
            intermission_started: false,
            latest_snapshot_num: 0,
            latest_snapshot_time: 0,
            snap: None,
            next_snap: None,
            active_snapshots: Box::new([Snapshot::default(); 2]),
            frame_interpolation: 0.0,
            this_frame_teleport: false,
            next_frame_teleport: false,
            frametime: 0,
            time: 0,
            old_time: 0,
            physics_time: 0,
            timelimit_warnings: 0,
            fraglimit_warnings: 0,
            map_restart: false,
            rendering_third_person: false,
            hyperspace: false,
            predicted_player_state: PlayerState::default(),
            valid_pps: false,
            predicted_error_time: 0,
            predicted_error: Vec3::ZERO,
            event_sequence: 0,
            predictable_events: [0; MAX_PREDICTED_EVENTS],
            step_change: 0.0,
            step_time: 0,
            duck_change: 0.0,
            duck_time: 0,
            land_change: 0.0,
            land_time: 0,
            weapon_select: 0,
            auto_angles: Vec3::ZERO,
            auto_axis: [Vec3::ZERO; 3],
            auto_angles_fast: Vec3::ZERO,
            auto_axis_fast: [Vec3::ZERO; 3],
            refdef: RefDef::default(),
            refdef_view_angles: Vec3::ZERO,
            zoomed: false,
            zoom_time: 0,
            zoom_sensitivity: 0.0,
            info_screen_text: String::new(),
            scores_request_time: 0,
            num_scores: 0,
            selected_score: 0,
            team_scores: [0; 2],
            scores: [Score::default(); MAX_CLIENTS],
            show_scores: false,
            score_board_showing: false,
            score_fade_time: 0,
            killer_name: String::new(),
            spectator_list: String::new(),
            spectator_len: 0,
            spectator_width: 0.0,
            spectator_time: 0,
            spectator_paint_x: 0,
            spectator_paint_x2: 0,
            spectator_offset: 0,
            spectator_paint_len: 0,
            skulltrails: [SkullTrail::default(); MAX_CLIENTS],
            center_print_time: 0,
            center_print_char_width: 0,
            center_print_y: 0,
            center_print: String::new(),
            center_print_lines: 0,
            low_ammo_warning: 0,
            last_kill_time: 0,
            crosshair_client_num: 0,
            crosshair_client_time: 0,
            powerup_active: 0,
            powerup_time: 0,
            attacker_time: 0,
            voice_time: 0,
            reward_stack: 0,
            reward_time: 0,
            reward_count: [0; MAX_REWARDSTACK],
            reward_shader: [0; MAX_REWARDSTACK],
            reward_sound: [0; MAX_REWARDSTACK],
            sound_buffer_in: 0,
            sound_buffer_out: 0,
            sound_time: 0,
            sound_buffer: [0; MAX_SOUNDBUFFER],
            voice_chat_time: 0,
            voice_chat_buffer_in: 0,
            voice_chat_buffer_out: 0,
            warmup: 0,
            warmup_count: 0,
            item_pickup: 0,
            item_pickup_time: 0,
            item_pickup_blend_time: 0,
            weapon_select_time: 0,
            weapon_animation: 0,
            weapon_animation_time: 0,
            damage_time: 0.0,
            damage_x: 0.0,
            damage_y: 0.0,
            damage_value: 0.0,
            head_yaw: 0.0,
            head_end_pitch: 0.0,
            head_end_yaw: 0.0,
            head_end_time: 0,
            head_start_pitch: 0.0,
            head_start_yaw: 0.0,
            head_start_time: 0,
            v_dmg_time: 0.0,
            v_dmg_pitch: 0.0,
            v_dmg_roll: 0.0,
            kick_angles: Vec3::ZERO,
            kick_origin: Vec3::ZERO,
            bobfracsin: 0.0,
            bobcycle: 0,
            xyspeed: 0.0,
            next_orbit_time: 0,
            test_model_entity: RefEntity::default(),
            test_model_name: String::new(),
            test_gun: false,
        }
    }
}

/// `cgMedia_t`: all of the model, shader, and sound references that are
/// loaded at gamestate time. Other media that can be tied to clients,
/// weapons, or items are stored in the [`ClientInfo`], [`ItemInfo`] and
/// [`WeaponInfo`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CgMedia {
    pub charset_shader: i32,
    pub charset_prop: i32,
    pub charset_prop_glow: i32,
    pub charset_prop_b: i32,
    pub white_shader: i32,

    pub red_cube_model: i32,
    pub blue_cube_model: i32,
    pub red_cube_icon: i32,
    pub blue_cube_icon: i32,
    pub red_flag_model: i32,
    pub blue_flag_model: i32,
    pub neutral_flag_model: i32,
    pub red_flag_shader: [i32; 3],
    pub blue_flag_shader: [i32; 3],
    pub flag_shader: [i32; 4],

    pub flag_pole_model: i32,
    pub flag_flap_model: i32,

    pub red_flag_flap_skin: i32,
    pub blue_flag_flap_skin: i32,
    pub neutral_flag_flap_skin: i32,

    pub red_flag_base_model: i32,
    pub blue_flag_base_model: i32,
    pub neutral_flag_base_model: i32,

    pub armor_model: i32,
    pub armor_icon: i32,

    pub team_status_bar: i32,

    pub defer_shader: i32,

    // gib explosions
    pub gib_abdomen: i32,
    pub gib_arm: i32,
    pub gib_chest: i32,
    pub gib_fist: i32,
    pub gib_foot: i32,
    pub gib_forearm: i32,
    pub gib_intestine: i32,
    pub gib_leg: i32,
    pub gib_skull: i32,
    pub gib_brain: i32,

    pub smoke2: i32,

    pub machinegun_brass_model: i32,
    pub shotgun_brass_model: i32,

    pub rail_rings_shader: i32,
    pub rail_core_shader: i32,

    pub lightning_shader: i32,

    pub friend_shader: i32,

    pub balloon_shader: i32,
    pub connection_shader: i32,

    pub select_shader: i32,
    pub view_blood_shader: i32,
    pub tracer_shader: i32,
    pub crosshair_shader: [i32; NUM_CROSSHAIRS],
    pub lagometer_shader: i32,
    pub back_tile_shader: i32,
    pub noammo_shader: i32,

    pub smoke_puff_shader: i32,
    pub smoke_puff_rage_pro_shader: i32,
    pub shotgun_smoke_puff_shader: i32,
    pub plasma_ball_shader: i32,
    pub water_bubble_shader: i32,
    pub blood_trail_shader: i32,

    pub number_shaders: [i32; 11],

    pub shadow_mark_shader: i32,

    pub bot_skill_shaders: [i32; 5],

    // wall mark shaders
    pub wake_mark_shader: i32,
    pub blood_mark_shader: i32,
    pub bullet_mark_shader: i32,
    pub burn_mark_shader: i32,
    pub hole_mark_shader: i32,
    pub energy_mark_shader: i32,

    // powerup shaders
    pub quad_shader: i32,
    pub red_quad_shader: i32,
    pub quad_weapon_shader: i32,
    pub invis_shader: i32,
    pub regen_shader: i32,
    pub battle_suit_shader: i32,
    pub battle_weapon_shader: i32,
    pub haste_puff_shader: i32,
    pub red_kamikaze_shader: i32,
    pub blue_kamikaze_shader: i32,

    // weapon effect models
    pub bullet_flash_model: i32,
    pub ring_flash_model: i32,
    pub dish_flash_model: i32,
    pub lightning_explosion_model: i32,

    // weapon effect shaders
    pub rail_explosion_shader: i32,
    pub plasma_explosion_shader: i32,
    pub bullet_explosion_shader: i32,
    pub rocket_explosion_shader: i32,
    pub grenade_explosion_shader: i32,
    pub bfg_explosion_shader: i32,
    pub blood_explosion_shader: i32,

    // special effects models
    pub teleport_effect_model: i32,
    pub teleport_effect_shader: i32,
    pub invulnerability_powerup_model: i32,

    // scoreboard headers
    pub scoreboard_name: i32,
    pub scoreboard_ping: i32,
    pub scoreboard_score: i32,
    pub scoreboard_time: i32,

    // medals shown during gameplay
    pub medal_impressive: i32,
    pub medal_excellent: i32,
    pub medal_gauntlet: i32,
    pub medal_defend: i32,
    pub medal_assist: i32,
    pub medal_capture: i32,

    // sounds
    pub quad_sound: i32,
    pub tracer_sound: i32,
    pub select_sound: i32,
    pub use_nothing_sound: i32,
    pub wear_off_sound: i32,
    pub footsteps: [[i32; 4]; FOOTSTEP_TOTAL],
    pub sfx_lghit1: i32,
    pub sfx_lghit2: i32,
    pub sfx_lghit3: i32,
    pub sfx_ric1: i32,
    pub sfx_ric2: i32,
    pub sfx_ric3: i32,
    pub sfx_railg: i32,
    pub sfx_rockexp: i32,
    pub sfx_plasmaexp: i32,
    pub gib_sound: i32,
    pub gib_bounce1_sound: i32,
    pub gib_bounce2_sound: i32,
    pub gib_bounce3_sound: i32,
    pub tele_in_sound: i32,
    pub tele_out_sound: i32,
    pub no_ammo_sound: i32,
    pub respawn_sound: i32,
    pub talk_sound: i32,
    pub land_sound: i32,
    pub fall_sound: i32,
    pub jump_pad_sound: i32,

    pub one_minute_sound: i32,
    pub five_minute_sound: i32,
    pub sudden_death_sound: i32,

    pub three_frag_sound: i32,
    pub two_frag_sound: i32,
    pub one_frag_sound: i32,

    pub hit_sound: i32,
    pub hit_sound_high_armor: i32,
    pub hit_sound_low_armor: i32,
    pub hit_team_sound: i32,
    pub impressive_sound: i32,
    pub excellent_sound: i32,
    pub denied_sound: i32,
    pub humiliation_sound: i32,
    pub assist_sound: i32,
    pub defend_sound: i32,
    pub first_impressive_sound: i32,
    pub first_excellent_sound: i32,
    pub first_humiliation_sound: i32,

    pub taken_lead_sound: i32,
    pub tied_lead_sound: i32,
    pub lost_lead_sound: i32,

    pub vote_now: i32,
    pub vote_passed: i32,
    pub vote_failed: i32,

    pub watr_in_sound: i32,
    pub watr_out_sound: i32,
    pub watr_un_sound: i32,

    pub flight_sound: i32,
    pub medkit_sound: i32,

    pub weapon_hover_sound: i32,

    // teamplay sounds
    pub capture_award_sound: i32,
    pub red_scored_sound: i32,
    pub blue_scored_sound: i32,
    pub red_leads_sound: i32,
    pub blue_leads_sound: i32,
    pub teams_tied_sound: i32,

    pub capture_your_team_sound: i32,
    pub capture_opponent_sound: i32,
    pub return_your_team_sound: i32,
    pub return_opponent_sound: i32,
    pub taken_your_team_sound: i32,
    pub taken_opponent_sound: i32,

    pub red_flag_returned_sound: i32,
    pub blue_flag_returned_sound: i32,
    pub neutral_flag_returned_sound: i32,
    pub enemy_took_your_flag_sound: i32,
    pub enemy_took_the_flag_sound: i32,
    pub your_team_took_enemy_flag_sound: i32,
    pub your_team_took_the_flag_sound: i32,
    pub you_have_flag_sound: i32,
    pub your_base_is_under_attack_sound: i32,
    pub holy_shit_sound: i32,

    // tournament sounds
    pub count3_sound: i32,
    pub count2_sound: i32,
    pub count1_sound: i32,
    pub count_fight_sound: i32,
    pub count_prepare_sound: i32,

    pub cursor: i32,
    pub select_cursor: i32,
    pub size_cursor: i32,

    pub regen_sound: i32,
    pub protect_sound: i32,
    pub n_health_sound: i32,
    pub hgrenb1a_sound: i32,
    pub hgrenb2a_sound: i32,
    pub wstbimpl_sound: i32,
    pub wstbimpm_sound: i32,
    pub wstbimpd_sound: i32,
    pub wstbactv_sound: i32,
}

/// `cgs_t`: the client game static structure holds everything loaded or
/// calculated from the gamestate. It will NOT be cleared when a
/// tournament restart is done, allowing all clients to begin playing
/// instantly.
#[derive(Debug, Clone)]
pub struct Cgs {
    /// Gamestate from server.
    pub game_state: GameState,
    /// Rendering configuration.
    pub glconfig: Box<GlConfig>,
    /// Derived from glconfig.
    pub screen_x_scale: f32,
    pub screen_y_scale: f32,
    pub screen_x_bias: f32,

    /// Reliable command stream counter.
    pub server_command_sequence: i32,
    /// The number of snapshots cgame has requested.
    pub processed_snapshot_num: i32,

    /// Detected on startup by checking sv_running.
    pub local_server: bool,

    // parsed from serverinfo
    /// `gametype_t` (`GT_*`).
    pub gametype: i32,
    pub dmflags: i32,
    pub teamflags: i32,
    pub fraglimit: i32,
    pub capturelimit: i32,
    pub timelimit: i32,
    pub maxclients: i32,
    pub mapname: String,
    pub red_team: String,
    pub blue_team: String,

    pub vote_time: i32,
    pub vote_yes: i32,
    pub vote_no: i32,
    /// Beep whenever changed.
    pub vote_modified: bool,
    pub vote_string: String,

    pub team_vote_time: [i32; 2],
    pub team_vote_yes: [i32; 2],
    pub team_vote_no: [i32; 2],
    /// Beep whenever changed.
    pub team_vote_modified: [bool; 2],
    pub team_vote_string: [String; 2],

    pub level_start_time: i32,

    /// From configstrings.
    pub scores1: i32,
    pub scores2: i32,
    /// Flag status from configstrings.
    pub redflag: i32,
    pub blueflag: i32,
    pub flag_status: i32,

    pub new_hud: bool,

    // locally derived information from gamestate
    pub game_models: [i32; MAX_MODELS],
    pub game_sounds: [i32; MAX_SOUNDS],

    pub num_inline_models: i32,
    pub inline_draw_model: [i32; MAX_MODELS],
    pub inline_model_midpoints: [Vec3; MAX_MODELS],

    pub clientinfo: Vec<ClientInfo>,

    /// Teamchat width is *3 because of embedded color codes.
    pub team_chat_msgs: [String; TEAMCHAT_HEIGHT],
    pub team_chat_msg_times: [i32; TEAMCHAT_HEIGHT],
    pub team_chat_pos: i32,
    pub team_last_chat_pos: i32,

    pub cursor_x: i32,
    pub cursor_y: i32,
    pub event_handling: bool,
    pub mouse_captured: bool,
    pub sizing_hud: bool,
    pub active_cursor: i32,

    // orders
    pub current_order: i32,
    pub order_pending: bool,
    pub order_time: i32,
    pub current_voice_client: i32,
    pub accept_order_time: i32,
    pub accept_task: i32,
    pub accept_leader: i32,
    pub accept_voice: String,

    // media
    pub media: CgMedia,
}

impl Default for Cgs {
    fn default() -> Self {
        Cgs {
            game_state: GameState::default(),
            glconfig: Box::default(),
            screen_x_scale: 0.0,
            screen_y_scale: 0.0,
            screen_x_bias: 0.0,
            server_command_sequence: 0,
            processed_snapshot_num: 0,
            local_server: false,
            gametype: 0,
            dmflags: 0,
            teamflags: 0,
            fraglimit: 0,
            capturelimit: 0,
            timelimit: 0,
            maxclients: 0,
            mapname: String::new(),
            red_team: String::new(),
            blue_team: String::new(),
            vote_time: 0,
            vote_yes: 0,
            vote_no: 0,
            vote_modified: false,
            vote_string: String::new(),
            team_vote_time: [0; 2],
            team_vote_yes: [0; 2],
            team_vote_no: [0; 2],
            team_vote_modified: [false; 2],
            team_vote_string: Default::default(),
            level_start_time: 0,
            scores1: 0,
            scores2: 0,
            redflag: 0,
            blueflag: 0,
            flag_status: 0,
            new_hud: false,
            game_models: [0; MAX_MODELS],
            game_sounds: [0; MAX_SOUNDS],
            num_inline_models: 0,
            inline_draw_model: [0; MAX_MODELS],
            inline_model_midpoints: [Vec3::ZERO; MAX_MODELS],
            clientinfo: vec![ClientInfo::default(); MAX_CLIENTS],
            team_chat_msgs: Default::default(),
            team_chat_msg_times: [0; TEAMCHAT_HEIGHT],
            team_chat_pos: 0,
            team_last_chat_pos: 0,
            cursor_x: 0,
            cursor_y: 0,
            event_handling: false,
            mouse_captured: false,
            sizing_hud: false,
            active_cursor: 0,
            current_order: 0,
            order_pending: false,
            order_time: 0,
            current_voice_client: 0,
            accept_order_time: 0,
            accept_task: 0,
            accept_leader: 0,
            accept_voice: String::new(),
            media: CgMedia::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// cvars (the cvarTable of cg_main.c)

macro_rules! cvar_table {
    ($( $field:ident : $name:literal, $default:literal, $flags:expr; )*) => {
        /// The cgame's `vmCvar_t`s (`cvarTable` in `cg_main.c`, in its
        /// order).
        #[derive(Debug, Clone, Default)]
        pub struct CgCvars {
            $( pub $field: VmCvar, )*
        }

        impl CgCvars {
            /// Calls `f(vm_cvar, name, default, flags)` for every table
            /// entry, in table order.
            pub fn for_each<E>(
                &mut self,
                mut f: impl FnMut(&mut VmCvar, &'static str, &'static str, i32) -> Result<(), E>,
            ) -> Result<(), E> {
                $( f(&mut self.$field, $name, $default, $flags)?; )*
                Ok(())
            }
        }
    };
}

cvar_table! {
    cg_ignore: "cg_ignore", "0", 0; // used for debugging
    cg_autoswitch: "cg_autoswitch", "1", CVAR_ARCHIVE;
    cg_draw_gun: "cg_drawGun", "1", CVAR_ARCHIVE;
    cg_zoom_fov: "cg_zoomfov", "22.5", CVAR_ARCHIVE;
    cg_fov: "cg_fov", "90", CVAR_ARCHIVE;
    cg_viewsize: "cg_viewsize", "100", CVAR_ARCHIVE;
    cg_stereo_separation: "cg_stereoSeparation", "0.4", CVAR_ARCHIVE;
    cg_shadows: "cg_shadows", "1", CVAR_ARCHIVE;
    cg_gibs: "cg_gibs", "1", CVAR_ARCHIVE;
    cg_draw_2d: "cg_draw2D", "1", CVAR_ARCHIVE;
    cg_draw_status: "cg_drawStatus", "1", CVAR_ARCHIVE;
    cg_draw_timer: "cg_drawTimer", "0", CVAR_ARCHIVE;
    cg_draw_fps: "cg_drawFPS", "0", CVAR_ARCHIVE;
    cg_draw_snapshot: "cg_drawSnapshot", "0", CVAR_ARCHIVE;
    cg_draw_3d_icons: "cg_draw3dIcons", "1", CVAR_ARCHIVE;
    cg_draw_icons: "cg_drawIcons", "1", CVAR_ARCHIVE;
    cg_draw_ammo_warning: "cg_drawAmmoWarning", "1", CVAR_ARCHIVE;
    cg_draw_attacker: "cg_drawAttacker", "1", CVAR_ARCHIVE;
    cg_draw_crosshair: "cg_drawCrosshair", "4", CVAR_ARCHIVE;
    cg_draw_crosshair_names: "cg_drawCrosshairNames", "1", CVAR_ARCHIVE;
    cg_draw_rewards: "cg_drawRewards", "1", CVAR_ARCHIVE;
    cg_crosshair_size: "cg_crosshairSize", "24", CVAR_ARCHIVE;
    cg_crosshair_health: "cg_crosshairHealth", "1", CVAR_ARCHIVE;
    cg_crosshair_x: "cg_crosshairX", "0", CVAR_ARCHIVE;
    cg_crosshair_y: "cg_crosshairY", "0", CVAR_ARCHIVE;
    cg_brass_time: "cg_brassTime", "2500", CVAR_ARCHIVE;
    cg_simple_items: "cg_simpleItems", "0", CVAR_ARCHIVE;
    cg_add_marks: "cg_marks", "1", CVAR_ARCHIVE;
    cg_lagometer: "cg_lagometer", "1", CVAR_ARCHIVE;
    cg_rail_trail_time: "cg_railTrailTime", "400", CVAR_ARCHIVE;
    cg_gun_x: "cg_gunX", "0", CVAR_CHEAT;
    cg_gun_y: "cg_gunY", "0", CVAR_CHEAT;
    cg_gun_z: "cg_gunZ", "0", CVAR_CHEAT;
    cg_centertime: "cg_centertime", "3", CVAR_CHEAT;
    cg_runpitch: "cg_runpitch", "0.002", CVAR_ARCHIVE;
    cg_runroll: "cg_runroll", "0.005", CVAR_ARCHIVE;
    cg_bobup: "cg_bobup", "0.005", CVAR_CHEAT;
    cg_bobpitch: "cg_bobpitch", "0.002", CVAR_ARCHIVE;
    cg_bobroll: "cg_bobroll", "0.002", CVAR_ARCHIVE;
    cg_swing_speed: "cg_swingSpeed", "0.3", CVAR_CHEAT;
    cg_anim_speed: "cg_animspeed", "1", CVAR_CHEAT;
    cg_debug_anim: "cg_debuganim", "0", CVAR_CHEAT;
    cg_debug_position: "cg_debugposition", "0", CVAR_CHEAT;
    cg_debug_events: "cg_debugevents", "0", CVAR_CHEAT;
    cg_error_decay: "cg_errordecay", "100", 0;
    cg_nopredict: "cg_nopredict", "0", 0;
    cg_no_player_anims: "cg_noplayeranims", "0", CVAR_CHEAT;
    cg_showmiss: "cg_showmiss", "0", 0;
    cg_footsteps: "cg_footsteps", "1", CVAR_CHEAT;
    cg_tracer_chance: "cg_tracerchance", "0.4", CVAR_CHEAT;
    cg_tracer_width: "cg_tracerwidth", "1", CVAR_CHEAT;
    cg_tracer_length: "cg_tracerlength", "100", CVAR_CHEAT;
    cg_third_person_range: "cg_thirdPersonRange", "40", CVAR_CHEAT;
    cg_third_person_angle: "cg_thirdPersonAngle", "0", CVAR_CHEAT;
    cg_third_person: "cg_thirdPerson", "0", 0;
    cg_team_chat_time: "cg_teamChatTime", "3000", CVAR_ARCHIVE;
    cg_team_chat_height: "cg_teamChatHeight", "0", CVAR_ARCHIVE;
    cg_force_model: "cg_forceModel", "0", CVAR_ARCHIVE;
    cg_predict_items: "cg_predictItems", "1", CVAR_ARCHIVE;
    cg_defer_players: "cg_deferPlayers", "1", CVAR_ARCHIVE;
    cg_draw_team_overlay: "cg_drawTeamOverlay", "0", CVAR_ARCHIVE;
    cg_team_overlay_userinfo: "teamoverlay", "0", CVAR_ROM | CVAR_USERINFO;
    cg_stats: "cg_stats", "0", 0;
    cg_draw_friend: "cg_drawFriend", "1", CVAR_ARCHIVE;
    cg_team_chats_only: "cg_teamChatsOnly", "0", CVAR_ARCHIVE;
    cg_no_voice_chats: "cg_noVoiceChats", "0", CVAR_ARCHIVE;
    cg_no_voice_text: "cg_noVoiceText", "0", CVAR_ARCHIVE;
    // the following variables are created in other parts of the system,
    // but we also reference them here
    cg_build_script: "com_buildScript", "0", 0; // force loading of all possible data and error on failures
    cg_paused: "cl_paused", "0", CVAR_ROM;
    cg_blood: "com_blood", "1", CVAR_ARCHIVE;
    cg_synchronous_clients: "g_synchronousClients", "0", CVAR_SYSTEMINFO; // communicated by systeminfo
    cg_camera_orbit: "cg_cameraOrbit", "0", CVAR_CHEAT;
    cg_camera_orbit_delay: "cg_cameraOrbitDelay", "50", CVAR_ARCHIVE;
    cg_timescale_fade_end: "cg_timescaleFadeEnd", "1", 0;
    cg_timescale_fade_speed: "cg_timescaleFadeSpeed", "0", 0;
    cg_timescale: "timescale", "1", 0;
    cg_score_plum: "cg_scorePlums", "1", CVAR_USERINFO | CVAR_ARCHIVE;
    cg_smooth_clients: "cg_smoothClients", "0", CVAR_USERINFO | CVAR_ARCHIVE;
    cg_camera_mode: "com_cameraMode", "0", CVAR_CHEAT;
    pmove_fixed: "pmove_fixed", "0", CVAR_SYSTEMINFO;
    pmove_msec: "pmove_msec", "8", CVAR_SYSTEMINFO;
    cg_no_taunt: "cg_noTaunt", "0", CVAR_ARCHIVE;
    cg_no_projectile_trail: "cg_noProjectileTrail", "0", CVAR_ARCHIVE;
    cg_small_font: "ui_smallFont", "0.25", CVAR_ARCHIVE;
    cg_big_font: "ui_bigFont", "0.4", CVAR_ARCHIVE;
    cg_old_rail: "cg_oldRail", "1", CVAR_ARCHIVE;
    cg_old_rocket: "cg_oldRocket", "1", CVAR_ARCHIVE;
    cg_old_plasma: "cg_oldPlasma", "1", CVAR_ARCHIVE;
    cg_true_lightning: "cg_trueLightning", "0.0", CVAR_ARCHIVE;
}

// ---------------------------------------------------------------------------
// the module

/// The whole cgame: every C global of the module. Created empty by
/// [`Cg::new`]; `CG_Init` clears and fills it.
pub struct Cg {
    /// `cg`.
    pub cg: Box<CgState>,
    /// `cgs`.
    pub cgs: Box<Cgs>,
    /// `cg_entities[MAX_GENTITIES]` plus `cg.predictedPlayerEntity` at
    /// [`PREDICTED_ENTITY`].
    pub cg_entities: Vec<CEntity>,
    /// `cg_weapons[MAX_WEAPONS]`.
    pub cg_weapons: Vec<WeaponInfo>,
    /// `cg_items[MAX_ITEMS]`.
    pub cg_items: Vec<ItemInfo>,
    /// The cvar table.
    pub cv: Box<CgCvars>,
    /// `forceModelModificationCount` (cg_main.c).
    pub force_model_modification_count: i32,
    /// The local entity pool (cg_localents.c).
    pub local_ents: crate::localents::LocalEntities,
    /// The mark poly pool (cg_marks.c).
    pub marks: crate::marks::MarkPolys,
    /// The particle system (the copy in cg_marks.c retail compiles).
    pub particles: crate::particles::Particles,
    /// The solid / trigger entity lists of the snapshot (cg_predict.c).
    pub predict: crate::predict::PredictLists,
    /// cg_draw.c's globals (lagometer, team overlay sorting, ...).
    pub draw: crate::draw::DrawState,
    /// cg_scoreboard.c's `localClient`.
    pub scoreboard_local_client: bool,
    /// bg_lib.c's `randSeed` (the QVM `rand()`).
    pub rand_seed: i32,
    pub last_plum_height: f32,
    pub(crate) puff_seed: i32,
}

impl Default for Cg {
    fn default() -> Self {
        Self::new()
    }
}

impl Cg {
    /// A cgame before `CG_Init` (all zero, as the C globals start).
    pub fn new() -> Self {
        Cg {
            cg: Box::default(),
            cgs: Box::default(),
            cg_entities: vec![CEntity::default(); MAX_GENTITIES + 1],
            cg_weapons: vec![WeaponInfo::default(); MAX_WEAPONS],
            cg_items: vec![ItemInfo::default(); MAX_ITEMS],
            cv: Box::default(),
            force_model_modification_count: -1,
            local_ents: Default::default(),
            marks: Default::default(),
            particles: Default::default(),
            predict: Default::default(),
            draw: Default::default(),
            scoreboard_local_client: false,
            rand_seed: 0,
            last_plum_height: 0.,
            puff_seed: 0x92,
        }
    }

    /// `rand()` of the QVM's bg_lib.c: `randSeed = 69069 * randSeed + 1`,
    /// 15 bits.
    pub fn rand(&mut self) -> i32 {
        self.rand_seed = self.rand_seed.wrapping_mul(69069).wrapping_add(1);
        self.rand_seed & 0x7fff
    }

    /// `random()` (q_shared.h): 0.0 to 1.0.
    pub fn random(&mut self) -> f32 {
        (self.rand() & 0x7fff) as f32 / 0x7fff as f32
    }

    /// `crandom()` (q_shared.h): -1.0 to 1.0.
    pub fn crandom(&mut self) -> f32 {
        2.0 * (self.random() - 0.5)
    }

    /// `cg.snap`: the current snapshot (the first buffer if there is none
    /// yet; callers check [`CgState::snap`] where C checks for NULL).
    pub fn snap(&self) -> &Snapshot {
        &self.cg.active_snapshots[self.cg.snap.unwrap_or(0)]
    }

    /// `cg.nextSnap`: the next snapshot (callers check
    /// [`CgState::next_snap`]).
    pub fn next_snap(&self) -> &Snapshot {
        &self.cg.active_snapshots[self.cg.next_snap.unwrap_or(1)]
    }

    /// `cg.predictedPlayerEntity`.
    pub fn predicted_player_entity(&mut self) -> &mut CEntity {
        &mut self.cg_entities[PREDICTED_ENTITY]
    }

    /// `CG_ConfigString`: configstring `index`, "" out of range (C errors).
    pub fn config_string(&self, index: usize) -> &str {
        self.cgs.game_state.get(index)
    }
}

/// `TEAM_MAXOVERLAY` as a length.
pub const TEAM_MAXOVERLAY_LEN: usize = TEAM_MAXOVERLAY as usize;

/// A neutral color for draw calls.
pub const COLOR_WHITE: Vec4 = [1.0, 1.0, 1.0, 1.0];
