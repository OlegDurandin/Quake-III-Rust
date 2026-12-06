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
