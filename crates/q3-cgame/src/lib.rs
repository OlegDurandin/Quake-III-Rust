//! Native Rust implementation of the baseq3 client game and its engine interface.
//!
//! Port of `code/cgame/cg_public.h` and the trap list of
//! `code/cgame/cg_syscalls.c` as Rust traits, so the cgame can run natively
//! instead of as `vm/cgame.qvm`:
//!
//! - [`CgameImport`] (`cgameImport_t`, the `trap_*` functions): what the
//!   engine (q3-client) provides to the cgame. One typed method per
//!   `CG_*` system call; pointers become `&str`, slices, return values and
//!   `&mut` out-parameters.
//! - [`CgameExport`] (`cgameExport_t`, the `vmMain` commands): what the
//!   cgame provides to the engine.
//!
//! Every export method gets the engine as `&mut dyn CgameImport` for the
//! duration of the call; a module must not keep it. Errors the C code
//! raises with `Com_Error` (from the engine or from `trap_Error`) are
//! returned as [`ComError`] and propagated with `?`; the engine drops the
//! connection on them, as it does for a QVM.
//!
//! Re-entry: a few imports call back into the calling module
//! (`trap_UpdateScreen` draws the loading screen with
//! `CG_DRAW_ACTIVE_FRAME`). The module can't be borrowed twice, so those
//! imports take the module itself as `this`: `imp.update_screen(self)?`.
//!
//! The math system calls (`CG_MEMSET`, `CG_SQRT`, `CG_ACOS`,
//! `CG_SNAPVECTOR`, ...) exist only for the QVM and have no counterpart
//! here: a native module uses Rust (`Sys_SnapVector` is
//! `f32::round_ties_even` per component).

// `main` is cg_main.c (autobins is off), not a binary entry point
#![allow(special_module_name)]

// The native cgame (port of code/cgame/cg_*.c, retail baseq3): one module
// per C file, all `impl Cg` blocks over the state in `local`.
pub mod local;

pub mod consolecmds;
pub mod draw;
pub mod drawtools;
pub mod effects;
pub mod ents;
pub mod event;
pub mod info;
pub mod localents;
pub mod main;
pub mod marks;
pub mod particles;
pub mod players;
pub mod playerstate;
pub mod predict;
pub mod scoreboard;
pub mod servercmds;
pub mod snapshot;
pub mod view;
pub mod weapons;

pub use local::Cg;

use q3_botlib::precomp::PcToken;
use q3_common::error::{ComError, Q3Result};
use q3_common::fs::{FsMode, FsOrigin};
use q3_shared::math::Vec3;
use q3_shared::modules::{GameState, QTime, VmCvar};
use q3_shared::state::{EntityState, PlayerState, Pod, Trace, UserCmd};
use q3_shared::tr_types::{FontInfo, GlConfig, MarkFragment, Orientation, PolyVert, RefDef, RefEntity, StereoFrame};
use q3_shared::MAX_MAP_AREA_BYTES;

/// `CGAME_IMPORT_API_VERSION`.
pub const CGAME_IMPORT_API_VERSION: i32 = 4;

/// `MAX_ENTITIES_IN_SNAPSHOT`.
pub const MAX_ENTITIES_IN_SNAPSHOT: usize = 256;

/// `CGAME_EVENT_*`: the argument of [`CgameExport::event_handling`].
pub const CGAME_EVENT_NONE: i32 = 0;
pub const CGAME_EVENT_TEAMMENU: i32 = 1;
pub const CGAME_EVENT_SCOREBOARD: i32 = 2;
pub const CGAME_EVENT_EDITHUD: i32 = 3;

/// `e_status` of the cinematic calls (`FMV_*`).
pub mod fmv {
    pub const FMV_IDLE: i32 = 0;
    pub const FMV_PLAY: i32 = 1;
    pub const FMV_EOF: i32 = 2;
    pub const FMV_ID_BLT: i32 = 3;
    pub const FMV_ID_IDLE: i32 = 4;
    pub const FMV_LOOPED: i32 = 5;
    pub const FMV_ID_WAIT: i32 = 6;
}

/// `snapshot_t`: a view of the server at a given time, as the cgame sees
/// it. Keeps the C layout (it is also copied into QVM memory).
///
/// Snapshots are generated at regular time intervals by the server, but
/// they may not be sent if a client's rate level is exceeded, or they may
/// be dropped by the network.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snapshot {
    /// `SNAPFLAG_RATE_DELAYED`, etc.
    pub snap_flags: i32,
    pub ping: i32,
    /// Server time the message is valid for (in msec).
    pub server_time: i32,
    /// Portal area visibility bits.
    pub areamask: [u8; MAX_MAP_AREA_BYTES],
    /// Complete information about the current player at this time.
    pub ps: PlayerState,
    /// All of the entities that need to be presented.
    pub num_entities: i32,
    /// At the time of this snapshot.
    pub entities: [EntityState; MAX_ENTITIES_IN_SNAPSHOT],
    /// Text based server commands to execute when this snapshot becomes
    /// current.
    pub num_server_commands: i32,
    pub server_command_sequence: i32,
}

impl Default for Snapshot {
    fn default() -> Self {
        // SAFETY: all-zero is a valid Snapshot (Pod)
        unsafe { std::mem::zeroed() }
    }
}
// SAFETY: repr(C), 4-byte fields, a 32-byte array and Pod structs; no padding.
unsafe impl Pod for Snapshot {}

impl Snapshot {
    /// The entities in use (`entities[..numEntities]`).
    pub fn entities(&self) -> &[EntityState] {
        &self.entities[..(self.num_entities.clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32) as usize)]
    }
}

/// `cgameImport_t`: the system calls of the cgame (`trap_*` in
/// `cg_syscalls.c`), implemented by the client (`CL_CgameSystemCalls`).
///
/// Handles are the engine's: `qhandle_t` for renderer models / skins /
/// shaders (0 = none / default), `sfxHandle_t` for sounds, `clipHandle_t`
/// for collision models, `fileHandle_t` for files.
pub trait CgameImport {
    // ---- console, errors, time ------------------------------------------

    /// `trap_Print` (`CG_PRINT`).
    fn print(&mut self, text: &str);
    /// `trap_Error` (`CG_ERROR`): the drop error for the module to return
    /// (`return Err(imp.error("..."))`); C never returns from it.
    fn error(&mut self, text: &str) -> ComError;
    /// `trap_Milliseconds` (`CG_MILLISECONDS`).
    fn milliseconds(&mut self) -> i32;
    /// `trap_RealTime` (`CG_REAL_TIME`): the local time and the seconds
    /// since the epoch.
    fn real_time(&mut self) -> (QTime, i64);

    // ---- cvars ----------------------------------------------------------

    /// `trap_Cvar_Register` (`CG_CVAR_REGISTER`): creates the cvar and, if
    /// given, binds `vm_cvar` to it and fills it.
    fn cvar_register(&mut self, vm_cvar: Option<&mut VmCvar>, name: &str, default: &str, flags: i32) -> Q3Result<()>;
    /// `trap_Cvar_Update` (`CG_CVAR_UPDATE`): refreshes `vm_cvar` if the
    /// cvar changed.
    fn cvar_update(&mut self, vm_cvar: &mut VmCvar) -> Q3Result<()>;
    /// `trap_Cvar_Set` (`CG_CVAR_SET`).
    fn cvar_set(&mut self, name: &str, value: &str);
    /// `trap_Cvar_VariableStringBuffer` (`CG_CVAR_VARIABLESTRINGBUFFER`):
    /// the value, "" if the cvar doesn't exist.
    fn cvar_variable_string(&mut self, name: &str) -> String;

    // ---- command arguments ----------------------------------------------

    /// `trap_Argc` (`CG_ARGC`): of the command being executed
    /// ([`CgameExport::console_command`]) or the last server command
    /// fetched with [`get_server_command`](Self::get_server_command).
    fn argc(&mut self) -> i32;
    /// `trap_Argv` (`CG_ARGV`); "" past the end.
    fn argv(&mut self, n: i32) -> String;
    /// `trap_Args` (`CG_ARGS`): all arguments after the command name.
    fn args(&mut self) -> String;

    // ---- files ----------------------------------------------------------

    /// `trap_FS_FOpenFile` (`CG_FS_FOPENFILE`): `(handle, length)`; the
    /// handle is 0 and the length -1 if a file to read doesn't exist.
    fn fs_fopen_file(&mut self, qpath: &str, mode: FsMode) -> Q3Result<(i32, i32)>;
    /// `trap_FS_Read` (`CG_FS_READ`): the number of bytes read.
    fn fs_read(&mut self, buf: &mut [u8], f: i32) -> Q3Result<usize>;
    /// `trap_FS_Write` (`CG_FS_WRITE`).
    fn fs_write(&mut self, buf: &[u8], f: i32) -> Q3Result<()>;
    /// `trap_FS_FCloseFile` (`CG_FS_FCLOSEFILE`).
    fn fs_fclose_file(&mut self, f: i32);
    /// `trap_FS_Seek` (`CG_FS_SEEK`).
    fn fs_seek(&mut self, f: i32, offset: i64, origin: FsOrigin) -> Q3Result<i32>;

    // ---- commands -------------------------------------------------------

    /// `trap_SendConsoleCommand` (`CG_SENDCONSOLECOMMAND`): appends `text`
    /// to the command buffer.
    fn send_console_command(&mut self, text: &str);
    /// `trap_AddCommand` (`CG_ADDCOMMAND`): a console command the cgame
    /// handles in [`CgameExport::console_command`].
    fn add_command(&mut self, name: &str);
    /// `trap_RemoveCommand` (`CG_REMOVECOMMAND`); only the cgame's own
    /// commands may be removed (ioq3).
    fn remove_command(&mut self, name: &str) -> Q3Result<()>;
    /// `trap_SendClientCommand` (`CG_SENDCLIENTCOMMAND`): a reliable
    /// command to the server.
    fn send_client_command(&mut self, text: &str) -> Q3Result<()>;
    /// `trap_UpdateScreen` (`CG_UPDATESCREEN`): draws a whole frame now
    /// (used during level loading). The frame re-enters the cgame with
    /// [`CgameExport::draw_active_frame`], so the calling module passes
    /// itself: `imp.update_screen(self)?`.
    fn update_screen(&mut self, this: &mut (dyn CgameExport + 'static)) -> Q3Result<()>;

    // ---- collision ------------------------------------------------------

    /// `trap_CM_LoadMap` (`CG_CM_LOADMAP`).
    fn cm_load_map(&mut self, name: &str) -> Q3Result<()>;
    /// `trap_CM_NumInlineModels` (`CG_CM_NUMINLINEMODELS`).
    fn cm_num_inline_models(&mut self) -> i32;
    /// `trap_CM_InlineModel` (`CG_CM_INLINEMODEL`).
    fn cm_inline_model(&mut self, index: i32) -> Q3Result<i32>;
    /// `trap_CM_TempBoxModel` (`CG_CM_TEMPBOXMODEL`).
    fn cm_temp_box_model(&mut self, mins: Vec3, maxs: Vec3) -> i32;
    /// `trap_CM_TempCapsuleModel` (`CG_CM_TEMPCAPSULEMODEL`).
    fn cm_temp_capsule_model(&mut self, mins: Vec3, maxs: Vec3) -> i32;
    /// `trap_CM_PointContents` (`CG_CM_POINTCONTENTS`).
    fn cm_point_contents(&mut self, p: Vec3, model: i32) -> Q3Result<i32>;
    /// `trap_CM_TransformedPointContents`
    /// (`CG_CM_TRANSFORMEDPOINTCONTENTS`).
    fn cm_transformed_point_contents(&mut self, p: Vec3, model: i32, origin: Vec3, angles: Vec3) -> Q3Result<i32>;
    /// `trap_CM_BoxTrace` (`CG_CM_BOXTRACE`).
    #[allow(clippy::too_many_arguments)]
    fn cm_box_trace(&mut self, start: Vec3, end: Vec3, mins: Vec3, maxs: Vec3, model: i32, brushmask: i32) -> Q3Result<Trace>;
    /// `trap_CM_CapsuleTrace` (`CG_CM_CAPSULETRACE`).
    #[allow(clippy::too_many_arguments)]
    fn cm_capsule_trace(&mut self, start: Vec3, end: Vec3, mins: Vec3, maxs: Vec3, model: i32, brushmask: i32) -> Q3Result<Trace>;
    /// `trap_CM_TransformedBoxTrace` (`CG_CM_TRANSFORMEDBOXTRACE`).
    #[allow(clippy::too_many_arguments)]
    fn cm_transformed_box_trace(
        &mut self,
        start: Vec3,
        end: Vec3,
        mins: Vec3,
        maxs: Vec3,
        model: i32,
        brushmask: i32,
        origin: Vec3,
        angles: Vec3,
    ) -> Q3Result<Trace>;
    /// `trap_CM_TransformedCapsuleTrace` (`CG_CM_TRANSFORMEDCAPSULETRACE`).
    #[allow(clippy::too_many_arguments)]
    fn cm_transformed_capsule_trace(
        &mut self,
        start: Vec3,
        end: Vec3,
        mins: Vec3,
        maxs: Vec3,
        model: i32,
        brushmask: i32,
        origin: Vec3,
        angles: Vec3,
    ) -> Q3Result<Trace>;
    /// `trap_CM_MarkFragments` (`CG_CM_MARKFRAGMENTS`, done by the
    /// renderer): clips the polygon `points` projected along `projection`
    /// against the world, filling `point_buffer` and `fragment_buffer` up
    /// to their lengths; returns the number of fragments.
    fn cm_mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32;

    // ---- sound ----------------------------------------------------------

    /// `trap_S_StartSound` (`CG_S_STARTSOUND`); `origin == None` follows
    /// the entity.
    fn s_start_sound(&mut self, origin: Option<Vec3>, entity_num: i32, entchannel: i32, sfx: i32) -> Q3Result<()>;
    /// `trap_S_StartLocalSound` (`CG_S_STARTLOCALSOUND`).
    fn s_start_local_sound(&mut self, sfx: i32, channel_num: i32) -> Q3Result<()>;
    /// `trap_S_ClearLoopingSounds` (`CG_S_CLEARLOOPINGSOUNDS`).
    fn s_clear_looping_sounds(&mut self, killall: bool);
    /// `trap_S_AddLoopingSound` (`CG_S_ADDLOOPINGSOUND`).
    fn s_add_looping_sound(&mut self, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32) -> Q3Result<()>;
    /// `trap_S_AddRealLoopingSound` (`CG_S_ADDREALLOOPINGSOUND`).
    fn s_add_real_looping_sound(&mut self, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32) -> Q3Result<()>;
    /// `trap_S_StopLoopingSound` (`CG_S_STOPLOOPINGSOUND`).
    fn s_stop_looping_sound(&mut self, entity_num: i32);
    /// `trap_S_UpdateEntityPosition` (`CG_S_UPDATEENTITYPOSITION`).
    fn s_update_entity_position(&mut self, entity_num: i32, origin: Vec3) -> Q3Result<()>;
    /// `trap_S_Respatialize` (`CG_S_RESPATIALIZE`): the listener.
    fn s_respatialize(&mut self, entity_num: i32, origin: Vec3, axis: [Vec3; 3], inwater: i32);
    /// `trap_S_RegisterSound` (`CG_S_REGISTERSOUND`).
    fn s_register_sound(&mut self, sample: &str, compressed: bool) -> Q3Result<i32>;
    /// `trap_S_StartBackgroundTrack` (`CG_S_STARTBACKGROUNDTRACK`).
    fn s_start_background_track(&mut self, intro: &str, looped: &str);
    /// `trap_S_StopBackgroundTrack` (`CG_S_STOPBACKGROUNDTRACK`).
    fn s_stop_background_track(&mut self);

    // ---- renderer -------------------------------------------------------

    /// `trap_R_LoadWorldMap` (`CG_R_LOADWORLDMAP`).
    fn r_load_world_map(&mut self, name: &str) -> Q3Result<()>;
    /// `trap_R_RegisterModel` (`CG_R_REGISTERMODEL`).
    fn r_register_model(&mut self, name: &str) -> Q3Result<i32>;
    /// `trap_R_RegisterSkin` (`CG_R_REGISTERSKIN`).
    fn r_register_skin(&mut self, name: &str) -> Q3Result<i32>;
    /// `trap_R_RegisterShader` (`CG_R_REGISTERSHADER`).
    fn r_register_shader(&mut self, name: &str) -> Q3Result<i32>;
    /// `trap_R_RegisterShaderNoMip` (`CG_R_REGISTERSHADERNOMIP`).
    fn r_register_shader_no_mip(&mut self, name: &str) -> Q3Result<i32>;
    /// `trap_R_RegisterFont` (`CG_R_REGISTERFONT`).
    fn r_register_font(&mut self, name: &str, point_size: i32) -> Q3Result<Box<FontInfo>>;
    /// `trap_R_ClearScene` (`CG_R_CLEARSCENE`).
    fn r_clear_scene(&mut self);
    /// `trap_R_AddRefEntityToScene` (`CG_R_ADDREFENTITYTOSCENE`).
    fn r_add_ref_entity_to_scene(&mut self, re: &RefEntity) -> Q3Result<()>;
    /// `trap_R_AddPolyToScene` (`CG_R_ADDPOLYTOSCENE`): one polygon.
    fn r_add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert]) -> Q3Result<()>;
    /// `trap_R_AddPolysToScene` (`CG_R_ADDPOLYSTOSCENE`): `num` polygons of
    /// `verts.len() / num` vertexes each.
    fn r_add_polys_to_scene(&mut self, shader: i32, verts: &[PolyVert], num: i32) -> Q3Result<()>;
    /// `trap_R_LightForPoint` (`CG_R_LIGHTFORPOINT`): `(ambient,
    /// directed, dir)`, `None` without a light grid.
    fn r_light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)>;
    /// `trap_R_AddLightToScene` (`CG_R_ADDLIGHTTOSCENE`).
    fn r_add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32);
    /// `trap_R_AddAdditiveLightToScene` (`CG_R_ADDADDITIVELIGHTTOSCENE`).
    fn r_add_additive_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32);
    /// `trap_R_RenderScene` (`CG_R_RENDERSCENE`).
    fn r_render_scene(&mut self, fd: &RefDef) -> Q3Result<()>;
    /// `trap_R_SetColor` (`CG_R_SETCOLOR`); `None` = white.
    fn r_set_color(&mut self, rgba: Option<[f32; 4]>);
    /// `trap_R_DrawStretchPic` (`CG_R_DRAWSTRETCHPIC`), in screen pixels.
    #[allow(clippy::too_many_arguments)]
    fn r_draw_stretch_pic(&mut self, x: f32, y: f32, w: f32, h: f32, s1: f32, t1: f32, s2: f32, t2: f32, shader: i32);
    /// `trap_R_ModelBounds` (`CG_R_MODELBOUNDS`): `(mins, maxs)`.
    fn r_model_bounds(&mut self, model: i32) -> (Vec3, Vec3);
    /// `trap_R_LerpTag` (`CG_R_LERPTAG`): `None` if the tag isn't found
    /// (C returns qfalse and [`Orientation::IDENTITY`]).
    fn r_lerp_tag(&mut self, model: i32, start_frame: i32, end_frame: i32, frac: f32, tag_name: &str) -> Option<Orientation>;
    /// `trap_R_RemapShader` (`CG_R_REMAP_SHADER`).
    fn r_remap_shader(&mut self, old_shader: &str, new_shader: &str, time_offset: &str) -> Q3Result<()>;
    /// `trap_R_inPVS` (`CG_R_INPVS`).
    fn r_in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool;
    /// `trap_GetEntityToken` (`CG_GET_ENTITY_TOKEN`): the next token of the
    /// world's entity string, `None` at its end.
    fn get_entity_token(&mut self) -> Option<String>;

    // ---- client state ---------------------------------------------------

    /// `trap_GetGlconfig` (`CG_GETGLCONFIG`).
    fn get_glconfig(&mut self) -> GlConfig;
    /// `trap_GetGameState` (`CG_GETGAMESTATE`): the configstrings.
    fn get_game_state(&mut self) -> GameState;
    /// `trap_GetCurrentSnapshotNumber` (`CG_GETCURRENTSNAPSHOTNUMBER`):
    /// `(snapshotNumber, serverTime)` of the latest snapshot received.
    fn get_current_snapshot_number(&mut self) -> (i32, i32);
    /// `trap_GetSnapshot` (`CG_GETSNAPSHOT`): fills `snapshot`; false if
    /// the snapshot has fallen out of the buffers or wasn't valid.
    fn get_snapshot(&mut self, snapshot_number: i32, snapshot: &mut Snapshot) -> Q3Result<bool>;
    /// `trap_GetServerCommand` (`CG_GETSERVERCOMMAND`): tokenizes reliable
    /// server command `n` into [`argv`](Self::argv); false if the cgame
    /// should ignore it.
    fn get_server_command(&mut self, n: i32) -> Q3Result<bool>;
    /// `trap_GetCurrentCmdNumber` (`CG_GETCURRENTCMDNUMBER`).
    fn get_current_cmd_number(&mut self) -> i32;
    /// `trap_GetUserCmd` (`CG_GETUSERCMD`): `None` if it has been
    /// overwritten.
    fn get_user_cmd(&mut self, cmd_number: i32) -> Q3Result<Option<UserCmd>>;
    /// `trap_SetUserCmdValue` (`CG_SETUSERCMDVALUE`): the weapon and the
    /// mouse sensitivity scale (zoom) for the next usercmds.
    fn set_user_cmd_value(&mut self, user_cmd_value: i32, sensitivity_scale: f32);
    /// `trap_MemoryRemaining` (`CG_MEMORY_REMAINING`).
    fn memory_remaining(&mut self) -> i32;

    // ---- keys -----------------------------------------------------------

    /// `trap_Key_IsDown` (`CG_KEY_ISDOWN`).
    fn key_is_down(&mut self, keynum: i32) -> bool;
    /// `trap_Key_GetCatcher` (`CG_KEY_GETCATCHER`): `KEYCATCH_*` bits.
    fn key_get_catcher(&mut self) -> i32;
    /// `trap_Key_SetCatcher` (`CG_KEY_SETCATCHER`); the console bit can't
    /// be changed (ioq3).
    fn key_set_catcher(&mut self, catcher: i32);
    /// `trap_Key_GetKey` (`CG_KEY_GETKEY`): the first key bound to
    /// `binding`, -1 if none.
    fn key_get_key(&mut self, binding: &str) -> i32;

    // ---- precompiler (botlib) -------------------------------------------

    /// `trap_PC_AddGlobalDefine` (`CG_PC_ADD_GLOBAL_DEFINE`).
    fn pc_add_global_define(&mut self, define: &str) -> bool;
    /// `trap_PC_LoadSource` (`CG_PC_LOAD_SOURCE`): a handle, 0 on failure.
    fn pc_load_source(&mut self, filename: &str) -> i32;
    /// `trap_PC_FreeSource` (`CG_PC_FREE_SOURCE`).
    fn pc_free_source(&mut self, handle: i32) -> bool;
    /// `trap_PC_ReadToken` (`CG_PC_READ_TOKEN`): `None` at the end.
    fn pc_read_token(&mut self, handle: i32) -> Option<PcToken>;
    /// `trap_PC_SourceFileAndLine` (`CG_PC_SOURCE_FILE_AND_LINE`).
    fn pc_source_file_and_line(&mut self, handle: i32) -> Option<(String, i32)>;

    // ---- cinematics -----------------------------------------------------

    /// `trap_CIN_PlayCinematic` (`CG_CIN_PLAYCINEMATIC`): a handle, -1 on
    /// failure.
    fn cin_play_cinematic(&mut self, name: &str, x: i32, y: i32, w: i32, h: i32, bits: i32) -> Q3Result<i32>;
    /// `trap_CIN_StopCinematic` (`CG_CIN_STOPCINEMATIC`): an
    /// [`fmv`] status.
    fn cin_stop_cinematic(&mut self, handle: i32) -> i32;
    /// `trap_CIN_RunCinematic` (`CG_CIN_RUNCINEMATIC`): an [`fmv`] status.
    fn cin_run_cinematic(&mut self, handle: i32) -> Q3Result<i32>;
    /// `trap_CIN_DrawCinematic` (`CG_CIN_DRAWCINEMATIC`).
    fn cin_draw_cinematic(&mut self, handle: i32) -> Q3Result<()>;
    /// `trap_CIN_SetExtents` (`CG_CIN_SETEXTENTS`).
    fn cin_set_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32);
}

/// `cgameExport_t`: the cgame's entry points (`vmMain` in `cg_main.c`),
/// called by the client (`VM_Call( cgvm, CG_* )`).
pub trait CgameExport {
    /// `CG_Init` (`CG_INIT`): called when the level loads or when the
    /// renderer is restarted; all media is registered here. The
    /// `server_message_num` / `server_command_sequence` are where the
    /// cgame starts reading snapshots and server commands.
    fn init(
        &mut self,
        imp: &mut dyn CgameImport,
        server_message_num: i32,
        server_command_sequence: i32,
        client_num: i32,
    ) -> Q3Result<()>;
    /// `CG_Shutdown` (`CG_SHUTDOWN`): opportunity to flush and close open
    /// files.
    fn shutdown(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()>;
    /// `CG_ConsoleCommand` (`CG_CONSOLE_COMMAND`): a console command the
    /// cgame may handle (arguments through [`CgameImport::argv`]); false if
    /// it isn't one.
    fn console_command(&mut self, imp: &mut dyn CgameImport) -> Q3Result<bool>;
    /// `CG_DrawActiveFrame` (`CG_DRAW_ACTIVE_FRAME`): generates and draws
    /// a game scene and status information at the given time.
    fn draw_active_frame(
        &mut self,
        imp: &mut dyn CgameImport,
        server_time: i32,
        stereo_view: StereoFrame,
        demo_playback: bool,
    ) -> Q3Result<()>;
    /// `CG_CrosshairPlayer` (`CG_CROSSHAIR_PLAYER`): the client number of
    /// the player under the crosshair, -1 if none.
    fn crosshair_player(&mut self, imp: &mut dyn CgameImport) -> Q3Result<i32>;
    /// `CG_LastAttacker` (`CG_LAST_ATTACKER`): the client number of the
    /// last attacker, -1 if none.
    fn last_attacker(&mut self, imp: &mut dyn CgameImport) -> Q3Result<i32>;
    /// `CG_KeyEvent` (`CG_KEY_EVENT`): a key event while the cgame has
    /// `KEYCATCH_CGAME`.
    fn key_event(&mut self, imp: &mut dyn CgameImport, key: i32, down: bool) -> Q3Result<()>;
    /// `CG_MouseEvent` (`CG_MOUSE_EVENT`): mouse movement while the cgame
    /// has `KEYCATCH_CGAME`.
    fn mouse_event(&mut self, imp: &mut dyn CgameImport, dx: i32, dy: i32) -> Q3Result<()>;
    /// `CG_EventHandling` (`CG_EVENT_HANDLING`): `CGAME_EVENT_*`.
    fn event_handling(&mut self, imp: &mut dyn CgameImport, kind: i32) -> Q3Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_sizes() {
        assert_eq!(size_of::<Snapshot>(), 3 * 4 + 32 + 468 + 4 + 256 * 208 + 2 * 4);
        assert_eq!(std::mem::offset_of!(Snapshot, entities), 3 * 4 + 32 + 468 + 4);
    }

    #[test]
    fn snapshot_entities() {
        let mut s = Box::<Snapshot>::default();
        assert!(s.entities().is_empty());
        s.num_entities = 3;
        s.entities[2].number = 7;
        assert_eq!(s.entities()[2].number, 7);
        s.num_entities = 9999;
        assert_eq!(s.entities().len(), MAX_ENTITIES_IN_SNAPSHOT);
    }
}
