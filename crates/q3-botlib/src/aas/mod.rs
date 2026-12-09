//! The Area Awareness System: the navigation world bots move in.
//!
//! Port of `code/botlib/be_aas_*.c`. The C global `aasworld`
//! (`be_aas_def.h`) is [`AasWorld`]; each `AAS_Foo` function is an
//! `AasWorld::foo` method (snake_case, `AAS_` prefix dropped). Functions
//! that need the engine take `imp: &mut dyn BotImport` right after `self`.
//! Out-parameters are returned.
//!
//! Module split (one per C file):
//! - [`file`]: loading/writing `.aas` files (`be_aas_file.c`)
//! - [`bspq3`]: the BSP entities and engine traces (`be_aas_bspq3.c`)
//! - [`sample`]: point/area queries, traces, entity linking
//!   (`be_aas_sample.c`)
//! - [`entity`]: entity info updates (`be_aas_entity.c`)
//! - [`main`]: init, frames, string indexes (`be_aas_main.c`)
//! - [`debug`]: debug drawing (`be_aas_debug.c`)
//! - [`route`], [`routealt`]: routing caches and alternative routes
//! - [`movement`]: movement prediction and physics settings
//!   (`be_aas_move.c`)
//! - [`cluster`]: area clustering (`be_aas_cluster.c`)
//! - [`reach`]: reachability calculation (`be_aas_reach.c`)

pub mod bspq3;
pub mod cluster;
pub mod debug;
pub mod entity;
pub mod file;
pub mod main;
pub mod movement;
pub mod reach;
pub mod route;
pub mod routealt;
pub mod sample;
mod vec_math;

use q3_shared::math::Vec3;
use q3_shared::state::Pod;

use crate::aasfile::*;

/// `MAX_CONFIGSTRINGS` as the botlib sees it.
pub const MAX_CONFIGSTRINGS: usize = 1024;

// travel flags (`TFL_*`, be_aas.h)
pub const TFL_INVALID: i32 = 0x0000_0001;
pub const TFL_WALK: i32 = 0x0000_0002;
pub const TFL_CROUCH: i32 = 0x0000_0004;
pub const TFL_BARRIERJUMP: i32 = 0x0000_0008;
pub const TFL_JUMP: i32 = 0x0000_0010;
pub const TFL_LADDER: i32 = 0x0000_0020;
pub const TFL_WALKOFFLEDGE: i32 = 0x0000_0080;
pub const TFL_SWIM: i32 = 0x0000_0100;
pub const TFL_WATERJUMP: i32 = 0x0000_0200;
pub const TFL_TELEPORT: i32 = 0x0000_0400;
pub const TFL_ELEVATOR: i32 = 0x0000_0800;
pub const TFL_ROCKETJUMP: i32 = 0x0000_1000;
pub const TFL_BFGJUMP: i32 = 0x0000_2000;
pub const TFL_GRAPPLEHOOK: i32 = 0x0000_4000;
pub const TFL_DOUBLEJUMP: i32 = 0x0000_8000;
pub const TFL_RAMPJUMP: i32 = 0x0001_0000;
pub const TFL_STRAFEJUMP: i32 = 0x0002_0000;
pub const TFL_JUMPPAD: i32 = 0x0004_0000;
pub const TFL_AIR: i32 = 0x0008_0000;
pub const TFL_WATER: i32 = 0x0010_0000;
pub const TFL_SLIME: i32 = 0x0020_0000;
pub const TFL_LAVA: i32 = 0x0040_0000;
pub const TFL_DONOTENTER: i32 = 0x0080_0000;
pub const TFL_FUNCBOB: i32 = 0x0100_0000;
pub const TFL_FLIGHT: i32 = 0x0200_0000;
pub const TFL_BRIDGE: i32 = 0x0400_0000;
pub const TFL_NOTTEAM1: i32 = 0x0800_0000;
pub const TFL_NOTTEAM2: i32 = 0x1000_0000;
pub const TFL_DEFAULT: i32 = TFL_WALK
    | TFL_CROUCH
    | TFL_BARRIERJUMP
    | TFL_JUMP
    | TFL_LADDER
    | TFL_WALKOFFLEDGE
    | TFL_SWIM
    | TFL_WATERJUMP
    | TFL_TELEPORT
    | TFL_ELEVATOR
    | TFL_AIR
    | TFL_WATER
    | TFL_JUMPPAD
    | TFL_FUNCBOB;

// solid types (`solid_t`)
pub const SOLID_NOT: i32 = 0;
pub const SOLID_TRIGGER: i32 = 1;
pub const SOLID_BBOX: i32 = 2;
pub const SOLID_BSP: i32 = 3;

// client movement stop events (`SE_*`)
pub const SE_NONE: i32 = 0;
pub const SE_HITGROUND: i32 = 1;
pub const SE_LEAVEGROUND: i32 = 2;
pub const SE_ENTERWATER: i32 = 4;
pub const SE_ENTERSLIME: i32 = 8;
pub const SE_ENTERLAVA: i32 = 16;
pub const SE_HITGROUNDDAMAGE: i32 = 32;
pub const SE_GAP: i32 = 64;
pub const SE_TOUCHJUMPPAD: i32 = 128;
pub const SE_TOUCHTELEPORTER: i32 = 256;
pub const SE_ENTERAREA: i32 = 512;
pub const SE_HITGROUNDAREA: i32 = 1024;
pub const SE_HITBOUNDINGBOX: i32 = 2048;
pub const SE_TOUCHCLUSTERPORTAL: i32 = 4096;

pub const ALTROUTEGOAL_ALL: i32 = 1;
pub const ALTROUTEGOAL_CLUSTERPORTALS: i32 = 2;
pub const ALTROUTEGOAL_VIEWPORTALS: i32 = 4;

// route prediction stop events (`RSE_*`)
pub const RSE_NONE: i32 = 0;
pub const RSE_NOROUTE: i32 = 1;
pub const RSE_USETRAVELTYPE: i32 = 2;
pub const RSE_ENTERCONTENTS: i32 = 4;
pub const RSE_ENTERAREA: i32 = 8;

// The structs below cross the game module boundary (the game passes
// pointers to them through the botlib system calls), so they are
// `repr(C)` with the C layout.

/// `aas_trace_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasTrace {
    /// True if started in solid.
    pub startsolid: i32,
    /// Fraction of the trace completed.
    pub fraction: f32,
    pub endpos: Vec3,
    /// Entity hit.
    pub ent: i32,
    /// Last area the trace was in (0 if none).
    pub lastarea: i32,
    /// Area blocking the trace (0 if none).
    pub area: i32,
    /// Plane hit.
    pub planenum: i32,
}

/// `aas_entityinfo_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasEntityInfo {
    pub valid: i32,
    pub kind: i32,
    pub flags: i32,
    /// Local time.
    pub ltime: f32,
    /// Time between the last and current update.
    pub update_time: f32,
    pub number: i32,
    pub origin: Vec3,
    pub angles: Vec3,
    pub old_origin: Vec3,
    /// Last visible origin.
    pub lastvisorigin: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub groundent: i32,
    pub solid: i32,
    pub modelindex: i32,
    pub modelindex2: i32,
    pub frame: i32,
    pub event: i32,
    pub event_parm: i32,
    pub powerups: i32,
    pub weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,
}

/// `aas_areainfo_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasAreaInfo {
    pub contents: i32,
    pub flags: i32,
    pub presencetype: i32,
    pub cluster: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub center: Vec3,
}

/// `aas_clientmove_t`: the result of a movement prediction.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasClientMove {
    pub endpos: Vec3,
    pub endarea: i32,
    pub velocity: Vec3,
    pub trace: AasTrace,
    pub presencetype: i32,
    pub stopevent: i32,
    pub endcontents: i32,
    pub time: f32,
    pub frames: i32,
}

/// `aas_altroutegoal_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasAltRouteGoal {
    pub origin: Vec3i,
    pub areanum: i32,
    pub starttraveltime: u16,
    pub goaltraveltime: u16,
    pub extratraveltime: u16,
}

/// `aas_predictroute_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasPredictRoute {
    /// Position at the end of the prediction.
    pub endpos: Vec3,
    /// Area at the end of the prediction.
    pub endarea: i32,
    /// Event that made the prediction stop.
    pub stopevent: i32,
    /// Contents at the end of the prediction.
    pub endcontents: i32,
    /// Travel flags at the end of the prediction.
    pub endtravelflags: i32,
    /// Number of areas the prediction went through.
    pub numareas: i32,
    /// Time predicted ahead (hundredths of a second).
    pub time: i32,
}

/// A `vec3_t` stored where an `Eq` derive is wanted: the bits of three
/// floats. Only [`AasAltRouteGoal`] uses it.
#[repr(transparent)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Vec3i(pub [u32; 3]);

impl From<Vec3> for Vec3i {
    fn from(v: Vec3) -> Self {
        Vec3i(v.0.map(f32::to_bits))
    }
}

impl From<Vec3i> for Vec3 {
    fn from(v: Vec3i) -> Self {
        Vec3(v.0.map(f32::from_bits))
    }
}

unsafe impl Pod for AasTrace {}
unsafe impl Pod for AasEntityInfo {}
unsafe impl Pod for AasAreaInfo {}
unsafe impl Pod for AasClientMove {}
unsafe impl Pod for AasAltRouteGoal {}
unsafe impl Pod for AasPredictRoute {}

/// `aas_settings_t`: physics and reachability settings, read from libvars
/// by `AAS_InitSettings` (in [`movement`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasSettings {
    pub phys_gravitydirection: Vec3,
    pub phys_friction: f32,
    pub phys_stopspeed: f32,
    pub phys_gravity: f32,
    pub phys_waterfriction: f32,
    pub phys_watergravity: f32,
    pub phys_maxvelocity: f32,
    pub phys_maxwalkvelocity: f32,
    pub phys_maxcrouchvelocity: f32,
    pub phys_maxswimvelocity: f32,
    pub phys_walkaccelerate: f32,
    pub phys_airaccelerate: f32,
    pub phys_swimaccelerate: f32,
    pub phys_maxstep: f32,
    pub phys_maxsteepness: f32,
    pub phys_maxwaterjump: f32,
    pub phys_maxbarrier: f32,
    pub phys_jumpvel: f32,
    pub phys_falldelta5: f32,
    pub phys_falldelta10: f32,
    pub rs_waterjump: f32,
    pub rs_teleport: f32,
    pub rs_barrierjump: f32,
    pub rs_startcrouch: f32,
    pub rs_startgrapple: f32,
    pub rs_startwalkoffledge: f32,
    pub rs_startjump: f32,
    pub rs_rocketjump: f32,
    pub rs_bfgjump: f32,
    pub rs_jumppad: f32,
    pub rs_aircontrolledjumppad: f32,
    pub rs_funcbob: f32,
    pub rs_startelevator: f32,
    pub rs_falldamage5: f32,
    pub rs_falldamage10: f32,
    pub rs_maxfallheight: f32,
    pub rs_maxjumpfallheight: f32,
}

/// `aas_t`: the loaded AAS world and the state of every AAS module.
///
/// The file data uses `Vec`s whose length is the C `num*` count (and
/// `*size` for the index lumps); index 0 is the dummy entry, as in C.
#[derive(Default)]
pub struct AasWorld {
    /// An AAS file is loaded.
    pub loaded: bool,
    /// AAS has been initialized (reachability and routing ready).
    pub initialized: bool,
    /// The file should be written (after computing reachability).
    pub savefile: bool,
    pub bspchecksum: i32,
    /// Current time (`AAS_StartFrame`).
    pub time: f32,
    pub numframes: i32,
    /// Name of the AAS file.
    pub filename: String,
    pub mapname: String,

    // the file lumps
    pub bboxes: Vec<AasBBox>,
    pub vertexes: Vec<Vec3>,
    pub planes: Vec<AasPlane>,
    pub edges: Vec<AasEdge>,
    pub edgeindex: Vec<i32>,
    pub faces: Vec<AasFace>,
    pub faceindex: Vec<i32>,
    pub areas: Vec<AasArea>,
    pub areasettings: Vec<AasAreaSettings>,
    pub reachability: Vec<AasReachability>,
    pub nodes: Vec<AasNode>,
    pub portals: Vec<AasPortal>,
    pub portalindex: Vec<i32>,
    pub clusters: Vec<AasCluster>,

    /// Areas with reachabilities computed so far ([`reach`]).
    pub numreachabilityareas: i32,
    pub reachabilitytime: f32,

    pub settings: AasSettings,

    /// Entities and their links into areas ([`sample`], [`entity`]):
    /// `linkheap`, `freelinks`, `arealinkedentities`, `entities`,
    /// `maxentities`, `maxclients`.
    pub links: sample::LinkState,
    /// Configstring indexes ([`main`]): `configstrings`, `indexessetup`.
    pub strings: main::StringIndexes,
    /// The BSP side ([`bspq3`]: the C `bspworld` global).
    pub bsp: bspq3::BspWorld,
    /// Routing state ([`route`]): travel flags, area/portal updates,
    /// reversed reachability, travel times, caches.
    pub route: route::RouteState,
    /// Alternative route state ([`routealt`]).
    pub routealt: routealt::RouteAltState,
    /// Reachability calculation state ([`reach`]).
    pub reach: reach::ReachState,
    /// Debug drawing state ([`debug`]).
    pub debug: debug::DebugState,
}
