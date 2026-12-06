//! The bot library: navigation (AAS) and bot AI.
//!
//! Port of `code/botlib`. The C globals (`aasworld`, `botlibglobals`, the
//! libvar list, the AI state arrays) become fields of the structs here; the
//! engine side (`botlib_import_t`) is the [`BotImport`] trait, passed into
//! the calls that need it.
//!
//! Layering:
//! - parsing: [`script`] (`l_script.c`), [`precomp`] (`l_precomp.c`),
//!   [`structs`] (`l_struct.c`), [`crc`], [`log`]
//! - [`libvar`]: library variables
//! - [`aasfile`], [`aas`]: the navigation world

pub mod aas;
pub mod aasfile;
pub mod crc;
pub mod interface;
pub mod libvar;
pub mod log;
pub mod precomp;
pub mod script;
pub mod structs;

use q3_shared::math::{Plane, Vec3};

// print types (`PRT_*`, botlib.h)
pub const PRT_MESSAGE: i32 = 1;
pub const PRT_WARNING: i32 = 2;
pub const PRT_ERROR: i32 = 3;
pub const PRT_FATAL: i32 = 4;
pub const PRT_EXIT: i32 = 5;

// botlib error codes (`BLERR_*`, botlib.h)
pub const BLERR_NOERROR: i32 = 0;
pub const BLERR_LIBRARYNOTSETUP: i32 = 1;
pub const BLERR_INVALIDENTITYNUMBER: i32 = 2;
pub const BLERR_NOAASFILE: i32 = 3;
pub const BLERR_CANNOTOPENAASFILE: i32 = 4;
pub const BLERR_WRONGAASFILEID: i32 = 5;
pub const BLERR_WRONGAASFILEVERSION: i32 = 6;
pub const BLERR_CANNOTREADAASLUMP: i32 = 7;
pub const BLERR_CANNOTLOADICHAT: i32 = 8;
pub const BLERR_CANNOTLOADITEMWEIGHTS: i32 = 9;
pub const BLERR_CANNOTLOADITEMCONFIG: i32 = 10;
pub const BLERR_CANNOTLOADWEAPONWEIGHTS: i32 = 11;
pub const BLERR_CANNOTLOADWEAPONCONFIG: i32 = 12;

/// `botimport.Print`: botlib messages go to the engine console, with the
/// prefixes the server's `BotImport_Print` adds.
pub fn print(kind: i32, text: &str) {
    let prefix = match kind {
        PRT_WARNING => "^3Warning: ",
        PRT_ERROR => "^1Error: ",
        PRT_FATAL => "^1Fatal: ",
        PRT_EXIT => "^1Exit: ",
        _ => "",
    };
    q3_shared::print::print(&format!("{prefix}{text}"));
}

/// `botimport.Print` with a format string.
#[macro_export]
macro_rules! bot_print {
    ($kind:expr, $($arg:tt)*) => {
        $crate::print($kind, &::std::format!($($arg)*))
    };
}

/// `bsp_surface_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BspSurface {
    pub name: String,
    pub flags: i32,
    pub value: i32,
}

/// `bsp_trace_t`: a trace through the engine's collision world.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BspTrace {
    pub allsolid: bool,
    pub startsolid: bool,
    pub fraction: f32,
    pub endpos: Vec3,
    pub plane: Plane,
    /// Expanded plane distance.
    pub exp_dist: f32,
    pub sidenum: i32,
    pub surface: BspSurface,
    pub contents: i32,
    /// Number of the entity hit.
    pub ent: i32,
}

/// `botlib_import_t`: what the botlib needs from the engine.
///
/// The memory functions are gone (Rust owns its memory) and file access is
/// whole-file reads and writes.
pub trait BotImport {
    /// `Trace`.
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, passent: i32, contentmask: i32) -> BspTrace;
    /// `EntityTrace`: a trace against one entity only.
    fn entity_trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        entnum: i32,
        contentmask: i32,
    ) -> BspTrace;
    /// `PointContents`.
    fn point_contents(&mut self, point: Vec3) -> i32;
    /// `inPVS`.
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool;
    /// `BSPEntityData`: the map's entity string.
    fn bsp_entity_data(&mut self) -> String;
    /// `BSPModelMinsMaxsOrigin`: bounds of inline model `modelnum` rotated
    /// by `angles`, and its origin: `(mins, maxs, origin)`.
    fn bsp_model_mins_maxs_origin(&mut self, modelnum: i32, angles: Vec3) -> (Vec3, Vec3, Vec3);
    /// `BotClientCommand`: executes a client command for a bot.
    fn bot_client_command(&mut self, client: i32, command: &str);
    /// Reads a whole file through the engine file system
    /// (`FS_FOpenFile` + `FS_Read`).
    fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>>;
    /// Writes a whole file (`FS_FOpenFile` + `FS_Write`), for AAS files
    /// and logs.
    fn write_file(&mut self, qpath: &str, data: &[u8]) -> bool;

    /// `DebugLineCreate`.
    fn debug_line_create(&mut self) -> i32 {
        0
    }
    /// `DebugLineDelete`.
    fn debug_line_delete(&mut self, _line: i32) {}
    /// `DebugLineShow`.
    fn debug_line_show(&mut self, _line: i32, _start: Vec3, _end: Vec3, _color: i32) {}
    /// `DebugPolygonCreate`.
    fn debug_polygon_create(&mut self, _color: i32, _points: &[Vec3]) -> i32 {
        0
    }
    /// `DebugPolygonDelete`.
    fn debug_polygon_delete(&mut self, _id: i32) {}
}

pub mod ai;

/// Highest client number + 1 the AI state arrays hold (`MAX_CLIENTS`).
pub const MAX_CLIENTS: usize = 64;

/// The whole bot library: the C globals of `code/botlib`.
///
/// AI functions are `Botlib` methods (each in the module of its C file),
/// since most of them use several parts at once: the AAS world, libvars
/// and other AI states.
#[derive(Default)]
pub struct Botlib {
    /// `botlibglobals.botlibsetup`.
    pub setup: bool,
    /// `botlibglobals.maxclients` / `maxentities`.
    pub maxclients: i32,
    pub maxentities: i32,
    /// The `botlib.log` log (`l_log.c`).
    pub log: log::BotLog,
    pub libvars: libvar::LibVars,
    pub aas: aas::AasWorld,
    /// Script sources opened by the game (`PC_LoadSourceHandle`).
    pub sources: precomp::SourceHandles,
    /// Elementary actions per client ([`ai::ea`]).
    pub ea: ai::ea::EaState,
    /// Loaded characters ([`ai::character`]).
    pub characters: ai::character::CharacterState,
    /// Fuzzy weight configurations ([`ai::weight`]).
    pub weights: ai::weight::WeightState,
    /// Chat states and files ([`ai::chat`]).
    pub chat: ai::chat::ChatState,
    /// Goal states and level items ([`ai::goal`]).
    pub goal: ai::goal::GoalState,
    /// Movement states ([`ai::movement`]).
    pub movement: ai::movement::MoveState,
    /// Weapon states and configuration ([`ai::weapon`]).
    pub weapon: ai::weapon::WeaponState,
}
