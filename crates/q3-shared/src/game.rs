//! The interface between the server and the game module.
//!
//! Port of the data parts of `code/game/g_public.h`; the import/export
//! numbers are the QVM system call and entry point numbers.

use crate::math::{Plane, Vec3};
use crate::state::{EntityState, Pod, Trace};

pub const GAME_API_VERSION: i32 = 8;

/// Don't send entity to clients, even if it has effects.
pub const SVF_NOCLIENT: i32 = 0x0000_0001;
pub const SVF_CLIENTMASK: i32 = 0x0000_0002;
/// Set if the entity is a bot.
pub const SVF_BOT: i32 = 0x0000_0008;
/// Send to all connected clients.
pub const SVF_BROADCAST: i32 = 0x0000_0020;
/// Merge a second pvs at origin2 into snapshots.
pub const SVF_PORTAL: i32 = 0x0000_0040;
/// `entity->r.currentOrigin` instead of `entity->s.origin`.
pub const SVF_USE_CURRENT_ORIGIN: i32 = 0x0000_0080;
/// Only send to a single client (`singleClient`).
pub const SVF_SINGLECLIENT: i32 = 0x0000_0100;
/// Don't send `CS_SERVERINFO` updates to this client.
pub const SVF_NOSERVERINFO: i32 = 0x0000_0200;
/// Use capsule for collision detection instead of bbox.
pub const SVF_CAPSULE: i32 = 0x0000_0400;
/// Send entity to everyone but one client.
pub const SVF_NOTSINGLECLIENT: i32 = 0x0000_0800;

/// If `entityState->solid == SOLID_BMODEL`, modelindex is an inline model.
pub const SOLID_BMODEL: i32 = 0xffffff;

/// `entityShared_t`: shared by both the server system and the game.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EntityShared {
    /// Communicated by server to clients.
    pub s: EntityState,
    /// False if not in any good cluster.
    pub linked: i32,
    pub linkcount: i32,
    /// `SVF_NOCLIENT`, `SVF_BROADCAST`, etc.
    pub sv_flags: i32,
    pub single_client: i32,
    /// If false, assume an explicit mins / maxs bounding box.
    pub bmodel: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    /// `CONTENTS_TRIGGER`, `CONTENTS_SOLID`, `CONTENTS_BODY`, etc.
    pub contents: i32,
    /// Derived from mins/maxs and origin + rotation.
    pub absmin: Vec3,
    pub absmax: Vec3,
    pub current_origin: Vec3,
    pub current_angles: Vec3,
    pub owner_num: i32,
}

/// `sharedEntity_t`: the start of the game's `gentity_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SharedEntity {
    /// Communicated by server to clients.
    pub s: EntityState,
    /// Shared by both the server system and the game.
    pub r: EntityShared,
}

unsafe impl Pod for EntityShared {}
unsafe impl Pod for SharedEntity {}

/// `trace_t` as laid out in VM memory (qbooleans are ints).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VmTrace {
    pub allsolid: i32,
    pub startsolid: i32,
    pub fraction: f32,
    pub endpos: Vec3,
    pub plane: Plane,
    pub surface_flags: i32,
    pub contents: i32,
    pub entity_num: i32,
}

unsafe impl Pod for VmTrace {}

impl From<&Trace> for VmTrace {
    fn from(t: &Trace) -> Self {
        VmTrace {
            allsolid: t.allsolid as i32,
            startsolid: t.startsolid as i32,
            fraction: t.fraction,
            endpos: t.endpos,
            plane: t.plane,
            surface_flags: t.surface_flags,
            contents: t.contents,
            entity_num: t.entity_num,
        }
    }
}

/// `gameImport_t`: system calls from the game module.
pub mod imports {
    pub const G_PRINT: i32 = 0;
    pub const G_ERROR: i32 = 1;
    pub const G_MILLISECONDS: i32 = 2;
    pub const G_CVAR_REGISTER: i32 = 3;
    pub const G_CVAR_UPDATE: i32 = 4;
    pub const G_CVAR_SET: i32 = 5;
    pub const G_CVAR_VARIABLE_INTEGER_VALUE: i32 = 6;
    pub const G_CVAR_VARIABLE_STRING_BUFFER: i32 = 7;
    pub const G_ARGC: i32 = 8;
    pub const G_ARGV: i32 = 9;
    pub const G_FS_FOPEN_FILE: i32 = 10;
    pub const G_FS_READ: i32 = 11;
    pub const G_FS_WRITE: i32 = 12;
    pub const G_FS_FCLOSE_FILE: i32 = 13;
    pub const G_SEND_CONSOLE_COMMAND: i32 = 14;
    pub const G_LOCATE_GAME_DATA: i32 = 15;
    pub const G_DROP_CLIENT: i32 = 16;
    pub const G_SEND_SERVER_COMMAND: i32 = 17;
    pub const G_SET_CONFIGSTRING: i32 = 18;
    pub const G_GET_CONFIGSTRING: i32 = 19;
    pub const G_GET_USERINFO: i32 = 20;
    pub const G_SET_USERINFO: i32 = 21;
    pub const G_GET_SERVERINFO: i32 = 22;
    pub const G_SET_BRUSH_MODEL: i32 = 23;
    pub const G_TRACE: i32 = 24;
    pub const G_POINT_CONTENTS: i32 = 25;
    pub const G_IN_PVS: i32 = 26;
    pub const G_IN_PVS_IGNORE_PORTALS: i32 = 27;
    pub const G_ADJUST_AREA_PORTAL_STATE: i32 = 28;
    pub const G_AREAS_CONNECTED: i32 = 29;
    pub const G_LINKENTITY: i32 = 30;
    pub const G_UNLINKENTITY: i32 = 31;
    pub const G_ENTITIES_IN_BOX: i32 = 32;
    pub const G_ENTITY_CONTACT: i32 = 33;
    pub const G_BOT_ALLOCATE_CLIENT: i32 = 34;
    pub const G_BOT_FREE_CLIENT: i32 = 35;
    pub const G_GET_USERCMD: i32 = 36;
    pub const G_GET_ENTITY_TOKEN: i32 = 37;
    pub const G_FS_GETFILELIST: i32 = 38;
    pub const G_DEBUG_POLYGON_CREATE: i32 = 39;
    pub const G_DEBUG_POLYGON_DELETE: i32 = 40;
    pub const G_REAL_TIME: i32 = 41;
    pub const G_SNAPVECTOR: i32 = 42;
    pub const G_TRACECAPSULE: i32 = 43;
    pub const G_ENTITY_CONTACTCAPSULE: i32 = 44;
    pub const G_FS_SEEK: i32 = 45;

    pub const BOTLIB_SETUP: i32 = 200;
    pub const BOTLIB_SHUTDOWN: i32 = 201;
    pub const BOTLIB_LIBVAR_SET: i32 = 202;
    pub const BOTLIB_LIBVAR_GET: i32 = 203;
    pub const BOTLIB_PC_ADD_GLOBAL_DEFINE: i32 = 204;
    pub const BOTLIB_START_FRAME: i32 = 205;
    pub const BOTLIB_LOAD_MAP: i32 = 206;
    pub const BOTLIB_UPDATENTITY: i32 = 207;
    pub const BOTLIB_TEST: i32 = 208;
    pub const BOTLIB_GET_SNAPSHOT_ENTITY: i32 = 209;
    pub const BOTLIB_GET_CONSOLE_MESSAGE: i32 = 210;
    pub const BOTLIB_USER_COMMAND: i32 = 211;
    pub const BOTLIB_AAS_ENABLE_ROUTING_AREA: i32 = 300;
    pub const BOTLIB_AAS_BBOX_AREAS: i32 = 301;
    pub const BOTLIB_AAS_AREA_INFO: i32 = 302;
    pub const BOTLIB_AAS_ENTITY_INFO: i32 = 303;
    pub const BOTLIB_AAS_INITIALIZED: i32 = 304;
    pub const BOTLIB_AAS_PRESENCE_TYPE_BOUNDING_BOX: i32 = 305;
    pub const BOTLIB_AAS_TIME: i32 = 306;
    pub const BOTLIB_AAS_POINT_AREA_NUM: i32 = 307;
    pub const BOTLIB_AAS_TRACE_AREAS: i32 = 308;
    pub const BOTLIB_AAS_POINT_CONTENTS: i32 = 309;
    pub const BOTLIB_AAS_NEXT_BSP_ENTITY: i32 = 310;
    pub const BOTLIB_AAS_VALUE_FOR_BSP_EPAIR_KEY: i32 = 311;
    pub const BOTLIB_AAS_VECTOR_FOR_BSP_EPAIR_KEY: i32 = 312;
    pub const BOTLIB_AAS_FLOAT_FOR_BSP_EPAIR_KEY: i32 = 313;
    pub const BOTLIB_AAS_INT_FOR_BSP_EPAIR_KEY: i32 = 314;
    pub const BOTLIB_AAS_AREA_REACHABILITY: i32 = 315;
    pub const BOTLIB_AAS_AREA_TRAVEL_TIME_TO_GOAL_AREA: i32 = 316;
    pub const BOTLIB_AAS_SWIMMING: i32 = 317;
    pub const BOTLIB_AAS_PREDICT_CLIENT_MOVEMENT: i32 = 318;
    pub const BOTLIB_EA_SAY: i32 = 400;
    pub const BOTLIB_EA_SAY_TEAM: i32 = 401;
    pub const BOTLIB_EA_COMMAND: i32 = 402;
    pub const BOTLIB_EA_ACTION: i32 = 403;
    pub const BOTLIB_EA_GESTURE: i32 = 404;
    pub const BOTLIB_EA_TALK: i32 = 405;
    pub const BOTLIB_EA_ATTACK: i32 = 406;
    pub const BOTLIB_EA_USE: i32 = 407;
    pub const BOTLIB_EA_RESPAWN: i32 = 408;
    pub const BOTLIB_EA_CROUCH: i32 = 409;
    pub const BOTLIB_EA_MOVE_UP: i32 = 410;
    pub const BOTLIB_EA_MOVE_DOWN: i32 = 411;
    pub const BOTLIB_EA_MOVE_FORWARD: i32 = 412;
    pub const BOTLIB_EA_MOVE_BACK: i32 = 413;
    pub const BOTLIB_EA_MOVE_LEFT: i32 = 414;
    pub const BOTLIB_EA_MOVE_RIGHT: i32 = 415;
    pub const BOTLIB_EA_SELECT_WEAPON: i32 = 416;
    pub const BOTLIB_EA_JUMP: i32 = 417;
    pub const BOTLIB_EA_DELAYED_JUMP: i32 = 418;
    pub const BOTLIB_EA_MOVE: i32 = 419;
    pub const BOTLIB_EA_VIEW: i32 = 420;
    pub const BOTLIB_EA_END_REGULAR: i32 = 421;
    pub const BOTLIB_EA_GET_INPUT: i32 = 422;
    pub const BOTLIB_EA_RESET_INPUT: i32 = 423;
    pub const BOTLIB_AI_LOAD_CHARACTER: i32 = 500;
    pub const BOTLIB_AI_FREE_CHARACTER: i32 = 501;
    pub const BOTLIB_AI_CHARACTERISTIC_FLOAT: i32 = 502;
    pub const BOTLIB_AI_CHARACTERISTIC_BFLOAT: i32 = 503;
    pub const BOTLIB_AI_CHARACTERISTIC_INTEGER: i32 = 504;
    pub const BOTLIB_AI_CHARACTERISTIC_BINTEGER: i32 = 505;
    pub const BOTLIB_AI_CHARACTERISTIC_STRING: i32 = 506;
    pub const BOTLIB_AI_ALLOC_CHAT_STATE: i32 = 507;
    pub const BOTLIB_AI_FREE_CHAT_STATE: i32 = 508;
    pub const BOTLIB_AI_QUEUE_CONSOLE_MESSAGE: i32 = 509;
    pub const BOTLIB_AI_REMOVE_CONSOLE_MESSAGE: i32 = 510;
    pub const BOTLIB_AI_NEXT_CONSOLE_MESSAGE: i32 = 511;
    pub const BOTLIB_AI_NUM_CONSOLE_MESSAGE: i32 = 512;
    pub const BOTLIB_AI_INITIAL_CHAT: i32 = 513;
    pub const BOTLIB_AI_REPLY_CHAT: i32 = 514;
    pub const BOTLIB_AI_CHAT_LENGTH: i32 = 515;
    pub const BOTLIB_AI_ENTER_CHAT: i32 = 516;
    pub const BOTLIB_AI_STRING_CONTAINS: i32 = 517;
    pub const BOTLIB_AI_FIND_MATCH: i32 = 518;
    pub const BOTLIB_AI_MATCH_VARIABLE: i32 = 519;
    pub const BOTLIB_AI_UNIFY_WHITE_SPACES: i32 = 520;
    pub const BOTLIB_AI_REPLACE_SYNONYMS: i32 = 521;
    pub const BOTLIB_AI_LOAD_CHAT_FILE: i32 = 522;
    pub const BOTLIB_AI_SET_CHAT_GENDER: i32 = 523;
    pub const BOTLIB_AI_SET_CHAT_NAME: i32 = 524;
    pub const BOTLIB_AI_RESET_GOAL_STATE: i32 = 525;
    pub const BOTLIB_AI_RESET_AVOID_GOALS: i32 = 526;
    pub const BOTLIB_AI_PUSH_GOAL: i32 = 527;
    pub const BOTLIB_AI_POP_GOAL: i32 = 528;
    pub const BOTLIB_AI_EMPTY_GOAL_STACK: i32 = 529;
    pub const BOTLIB_AI_DUMP_AVOID_GOALS: i32 = 530;
    pub const BOTLIB_AI_DUMP_GOAL_STACK: i32 = 531;
    pub const BOTLIB_AI_GOAL_NAME: i32 = 532;
    pub const BOTLIB_AI_GET_TOP_GOAL: i32 = 533;
    pub const BOTLIB_AI_GET_SECOND_GOAL: i32 = 534;
    pub const BOTLIB_AI_CHOOSE_LTG_ITEM: i32 = 535;
    pub const BOTLIB_AI_CHOOSE_NBG_ITEM: i32 = 536;
    pub const BOTLIB_AI_TOUCHING_GOAL: i32 = 537;
    pub const BOTLIB_AI_ITEM_GOAL_IN_VIS_BUT_NOT_VISIBLE: i32 = 538;
    pub const BOTLIB_AI_GET_LEVEL_ITEM_GOAL: i32 = 539;
    pub const BOTLIB_AI_AVOID_GOAL_TIME: i32 = 540;
    pub const BOTLIB_AI_INIT_LEVEL_ITEMS: i32 = 541;
    pub const BOTLIB_AI_UPDATE_ENTITY_ITEMS: i32 = 542;
    pub const BOTLIB_AI_LOAD_ITEM_WEIGHTS: i32 = 543;
    pub const BOTLIB_AI_FREE_ITEM_WEIGHTS: i32 = 544;
    pub const BOTLIB_AI_SAVE_GOAL_FUZZY_LOGIC: i32 = 545;
    pub const BOTLIB_AI_ALLOC_GOAL_STATE: i32 = 546;
    pub const BOTLIB_AI_FREE_GOAL_STATE: i32 = 547;
    pub const BOTLIB_AI_RESET_MOVE_STATE: i32 = 548;
    pub const BOTLIB_AI_MOVE_TO_GOAL: i32 = 549;
    pub const BOTLIB_AI_MOVE_IN_DIRECTION: i32 = 550;
    pub const BOTLIB_AI_RESET_AVOID_REACH: i32 = 551;
    pub const BOTLIB_AI_RESET_LAST_AVOID_REACH: i32 = 552;
    pub const BOTLIB_AI_REACHABILITY_AREA: i32 = 553;
    pub const BOTLIB_AI_MOVEMENT_VIEW_TARGET: i32 = 554;
    pub const BOTLIB_AI_ALLOC_MOVE_STATE: i32 = 555;
    pub const BOTLIB_AI_FREE_MOVE_STATE: i32 = 556;
    pub const BOTLIB_AI_INIT_MOVE_STATE: i32 = 557;
    pub const BOTLIB_AI_CHOOSE_BEST_FIGHT_WEAPON: i32 = 558;
    pub const BOTLIB_AI_GET_WEAPON_INFO: i32 = 559;
    pub const BOTLIB_AI_LOAD_WEAPON_WEIGHTS: i32 = 560;
    pub const BOTLIB_AI_ALLOC_WEAPON_STATE: i32 = 561;
    pub const BOTLIB_AI_FREE_WEAPON_STATE: i32 = 562;
    pub const BOTLIB_AI_RESET_WEAPON_STATE: i32 = 563;
    pub const BOTLIB_AI_GENETIC_PARENTS_AND_CHILD_SELECTION: i32 = 564;
    pub const BOTLIB_AI_INTERBREED_GOAL_FUZZY_LOGIC: i32 = 565;
    pub const BOTLIB_AI_MUTATE_GOAL_FUZZY_LOGIC: i32 = 566;
    pub const BOTLIB_AI_GET_NEXT_CAMP_SPOT_GOAL: i32 = 567;
    pub const BOTLIB_AI_GET_MAP_LOCATION_GOAL: i32 = 568;
    pub const BOTLIB_AI_NUM_INITIAL_CHATS: i32 = 569;
    pub const BOTLIB_AI_GET_CHAT_MESSAGE: i32 = 570;
    pub const BOTLIB_AI_REMOVE_FROM_AVOID_GOALS: i32 = 571;
    pub const BOTLIB_AI_PREDICT_VISIBLE_POSITION: i32 = 572;
    pub const BOTLIB_AI_SET_AVOID_GOAL_TIME: i32 = 573;
    pub const BOTLIB_AI_ADD_AVOID_SPOT: i32 = 574;
    pub const BOTLIB_AAS_ALTERNATIVE_ROUTE_GOAL: i32 = 575;
    pub const BOTLIB_AAS_PREDICT_ROUTE: i32 = 576;
    pub const BOTLIB_AAS_POINT_REACHABILITY_AREA_INDEX: i32 = 577;
    pub const BOTLIB_PC_LOAD_SOURCE: i32 = 578;
    pub const BOTLIB_PC_FREE_SOURCE: i32 = 579;
    pub const BOTLIB_PC_READ_TOKEN: i32 = 580;
    pub const BOTLIB_PC_SOURCE_FILE_AND_LINE: i32 = 581;
}

/// `gameExport_t`: entry points of the game module.
pub mod exports {
    /// `( int levelTime, int randomSeed, int restart )`
    pub const GAME_INIT: i32 = 0;
    pub const GAME_SHUTDOWN: i32 = 1;
    /// `( int clientNum, qboolean firstTime, qboolean isBot )`, returns a
    /// denial message or NULL.
    pub const GAME_CLIENT_CONNECT: i32 = 2;
    pub const GAME_CLIENT_BEGIN: i32 = 3;
    pub const GAME_CLIENT_USERINFO_CHANGED: i32 = 4;
    pub const GAME_CLIENT_DISCONNECT: i32 = 5;
    pub const GAME_CLIENT_COMMAND: i32 = 6;
    pub const GAME_CLIENT_THINK: i32 = 7;
    pub const GAME_RUN_FRAME: i32 = 8;
    /// Returns true if the game handled the command.
    pub const GAME_CONSOLE_COMMAND: i32 = 9;
    pub const BOTAI_START_FRAME: i32 = 10;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layouts_match_c() {
        assert_eq!(size_of::<EntityShared>(), 308);
        assert_eq!(size_of::<SharedEntity>(), 516);
        assert_eq!(offset_of!(SharedEntity, r) + offset_of!(EntityShared, current_origin), 488);
        assert_eq!(size_of::<VmTrace>(), 56);
    }
}
