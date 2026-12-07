//! `gameImport_t`: the engine services the game module calls.
//!
//! One method per system call of `code/game/g_syscalls.c` (the `trap_*`
//! functions), in `g_public.h` order. Each doc names the trap and the
//! server function that implements it (`code/server/sv_game.c`,
//! `sv_world.c`, `sv_bot.c`, or the botlib export in
//! `code/botlib/be_interface.c`).
//!
//! VM pointers become Rust values: strings are `&str` / `String`, output
//! buffers become return values, `NULL`-able pointers become `Option`,
//! `gentity_t *` becomes an entity number. Where C copies a result into a
//! caller buffer of `size` bytes and the truncation is part of the
//! behaviour (botlib strings), the method keeps a `size` parameter.

use q3_botlib::aas::entity::BotEntityState;
use q3_botlib::aas::{AasAltRouteGoal, AasAreaInfo, AasClientMove, AasEntityInfo, AasPredictRoute};
use q3_botlib::ai::chat::{BotConsoleMessage, BotMatch};
use q3_botlib::ai::ea::BotInput;
use q3_botlib::ai::goal::BotGoal;
use q3_botlib::ai::movement::{BotInitMove, BotMoveResult};
use q3_botlib::ai::weapon::WeaponInfo;
use q3_botlib::precomp::PcToken;
use q3_common::error::ComError;
use q3_common::fs::{FileHandle, FsMode, FsOrigin};
use q3_shared::ExecWhen;
use q3_shared::game::SharedEntity;
use q3_shared::math::Vec3;
use q3_shared::state::{PlayerState, Trace, UserCmd};

use crate::{VmCvar, QTime, SharedData};

/// The engine as the game module sees it (`gameImport_t`).
///
/// Implemented by `q3-server`. See the crate docs for entity ownership,
/// re-entrancy and error handling.
#[allow(clippy::too_many_arguments)]
pub trait GameImport {
    // ------------------------------------------------------------------
    // shared entity data (trap_LocateGameData and direct memory access)
    // ------------------------------------------------------------------

    /// `trap_LocateGameData` (`G_LOCATE_GAME_DATA`, `SV_LocateGameData`):
    /// the number of entities in use (`level.num_entities`); the server
    /// looks at entities `0..num_entities` when building snapshots and
    /// baselines. Call it whenever `level.num_entities` changes.
    fn locate_game_data(&mut self, num_entities: usize);

    /// The shared head of every game entity (`g_entities[i].s` / `.r`,
    /// `SV_GentityNum`), `MAX_GENTITIES` long.
    fn entities(&self) -> &[SharedEntity];

    /// Mutable [`GameImport::entities`].
    fn entities_mut(&mut self) -> &mut [SharedEntity];

    /// The player state of every client slot (`level.clients[i].ps`,
    /// `SV_GameClientNum`), `sv_maxclients` long.
    fn player_states(&self) -> &[PlayerState];

    /// Mutable [`GameImport::player_states`].
    fn player_states_mut(&mut self) -> &mut [PlayerState];

    /// Entities and player states borrowed together.
    fn shared_mut(&mut self) -> SharedData<'_>;

    /// Entity `n` (`&g_entities[n]`, shared part).
    fn gentity(&self, n: usize) -> &SharedEntity {
        &self.entities()[n]
    }

    /// Mutable entity `n`.
    fn gentity_mut(&mut self, n: usize) -> &mut SharedEntity {
        &mut self.entities_mut()[n]
    }

    /// The player state of client `n` (`level.clients[n].ps`).
    fn player_state(&self, n: usize) -> &PlayerState {
        &self.player_states()[n]
    }

    /// Mutable player state of client `n`.
    fn player_state_mut(&mut self, n: usize) -> &mut PlayerState {
        &mut self.player_states_mut()[n]
    }

    // ------------------------------------------------------------------
    // general Quake services
    // ------------------------------------------------------------------

    /// `trap_Printf` (`G_PRINT`, `Com_Printf`).
    fn print(&mut self, msg: &str);

    /// `trap_Error` (`G_ERROR`, `Com_Error( ERR_DROP )`): the error for the
    /// export to return (`return Err(imp.error(msg))`); it ends the level.
    fn error(&mut self, msg: &str) -> ComError {
        ComError::drop(msg)
    }

    /// `trap_Milliseconds` (`G_MILLISECONDS`, `Sys_Milliseconds`): for
    /// profiling only, it is not journaled.
    fn milliseconds(&mut self) -> i32;

    /// `trap_Cvar_Register` (`G_CVAR_REGISTER`, `Cvar_Register`): creates
    /// the cvar if needed and fills in `cv` (when given).
    fn cvar_register(&mut self, cv: Option<&mut VmCvar>, name: &str, default: &str, flags: u32);

    /// `trap_Cvar_Update` (`G_CVAR_UPDATE`, `Cvar_Update`): refreshes `cv`
    /// if the cvar changed.
    fn cvar_update(&mut self, cv: &mut VmCvar);

    /// `trap_Cvar_Set` (`G_CVAR_SET`, `Cvar_Set`).
    fn cvar_set(&mut self, name: &str, value: &str);

    /// `trap_Cvar_VariableIntegerValue` (`G_CVAR_VARIABLE_INTEGER_VALUE`).
    fn cvar_variable_integer_value(&mut self, name: &str) -> i32;

    /// `trap_Cvar_VariableStringBuffer` (`G_CVAR_VARIABLE_STRING_BUFFER`):
    /// the whole value; truncate it to the C buffer size where it matters.
    fn cvar_variable_string(&mut self, name: &str) -> String;

    /// `trap_Argc` (`G_ARGC`, `Cmd_Argc`): of the current client or console
    /// command.
    fn argc(&mut self) -> usize;

    /// `trap_Argv` (`G_ARGV`, `Cmd_Argv`): empty past the last argument.
    fn argv(&mut self, n: usize) -> String;

    /// `trap_FS_FOpenFile` (`G_FS_FOPEN_FILE`, `FS_FOpenFileByMode`): the
    /// handle (0 on failure) and the file length (-1 if not found, for
    /// reads).
    fn fs_fopen_file(&mut self, qpath: &str, mode: FsMode) -> (FileHandle, i32);

    /// `trap_FS_Read` (`G_FS_READ`, `FS_Read2`): fills `buf`; returns the
    /// number of bytes read.
    fn fs_read(&mut self, buf: &mut [u8], f: FileHandle) -> usize;

    /// `trap_FS_Write` (`G_FS_WRITE`, `FS_Write`).
    fn fs_write(&mut self, data: &[u8], f: FileHandle);

    /// `trap_FS_FCloseFile` (`G_FS_FCLOSE_FILE`, `FS_FCloseFile`).
    fn fs_fclose_file(&mut self, f: FileHandle);

    /// `trap_FS_GetFileList` (`G_FS_GETFILELIST`, `FS_GetFileList`): the
    /// names that fit in a C buffer of `bufsize` bytes.
    fn fs_get_file_list(&mut self, path: &str, extension: &str, bufsize: usize) -> Vec<String>;

    /// `trap_FS_Seek` (`G_FS_SEEK`, `FS_Seek`).
    fn fs_seek(&mut self, f: FileHandle, offset: i64, origin: FsOrigin) -> i32;

    /// `trap_SendConsoleCommand` (`G_SEND_CONSOLE_COMMAND`,
    /// `Cbuf_ExecuteText`): `ExecWhen::Now` is inserted like
    /// `ExecWhen::Insert` (running it at once could free the running game,
    /// e.g. on a map change).
    fn send_console_command(&mut self, when: ExecWhen, text: &str);

    // ------------------------------------------------------------------
    // server specific functionality
    // ------------------------------------------------------------------

    /// `trap_DropClient` (`G_DROP_CLIENT`, `SV_DropClient`): kicks a
    /// client. Deferred until the current export returns (crate docs,
    /// "Re-entrancy"); out of range numbers are ignored.
    fn drop_client(&mut self, client: usize, reason: &str);

    /// `trap_SendServerCommand` (`G_SEND_SERVER_COMMAND`,
    /// `SV_GameSendServerCommand`): a reliable command to one client, or to
    /// all with `None` (C: -1).
    fn send_server_command(&mut self, client: Option<usize>, text: &str);

    /// `trap_SetConfigstring` (`G_SET_CONFIGSTRING`, `SV_SetConfigstring`).
    fn set_configstring(&mut self, num: usize, value: &str);

    /// `trap_GetConfigstring` (`G_GET_CONFIGSTRING`, `SV_GetConfigstring`).
    fn get_configstring(&mut self, num: usize) -> String;

    /// `trap_GetUserinfo` (`G_GET_USERINFO`, `SV_GetUserinfo`).
    fn get_userinfo(&mut self, client: usize) -> String;

    /// `trap_SetUserinfo` (`G_SET_USERINFO`, `SV_SetUserinfo`).
    fn set_userinfo(&mut self, client: usize, userinfo: &str);

    /// `trap_GetServerinfo` (`G_GET_SERVERINFO`, `SV_GetServerinfo`): the
    /// `CVAR_SERVERINFO` info string.
    fn get_serverinfo(&mut self) -> String;

    /// `trap_SetBrushModel` (`G_SET_BRUSH_MODEL`, `SV_SetBrushModel`): sets
    /// the entity's model index, bounds, `bmodel` and contents from the
    /// inline model `name` (`"*N"`), and links it.
    fn set_brush_model(&mut self, ent: usize, name: &str);

    /// `trap_Trace` (`G_TRACE`, `SV_Trace`): a box move through the world
    /// and all linked entities, skipping `pass_entity_num` and its missiles
    /// (`ENTITYNUM_NONE` skips nothing).
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, pass_entity_num: i32, contentmask: i32) -> Trace;

    /// `trap_TraceCapsule` (`G_TRACECAPSULE`, `SV_Trace` with capsule).
    fn trace_capsule(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity_num: i32,
        contentmask: i32,
    ) -> Trace;

    /// `trap_PointContents` (`G_POINT_CONTENTS`, `SV_PointContents`).
    fn point_contents(&mut self, point: Vec3, pass_entity_num: i32) -> i32;

    /// `trap_InPVS` (`G_IN_PVS`, `SV_inPVS`): also false when a closed area
    /// portal (door) separates the points.
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool;

    /// `trap_InPVSIgnorePortals` (`G_IN_PVS_IGNORE_PORTALS`,
    /// `SV_inPVSIgnorePortals`).
    fn in_pvs_ignore_portals(&mut self, p1: Vec3, p2: Vec3) -> bool;

    /// `trap_AdjustAreaPortalState` (`G_ADJUST_AREA_PORTAL_STATE`,
    /// `SV_AdjustAreaPortalState`): opens or closes the area portal the
    /// (linked) entity straddles.
    fn adjust_area_portal_state(&mut self, ent: usize, open: bool);

    /// `trap_AreasConnected` (`G_AREAS_CONNECTED`, `CM_AreasConnected`).
    fn areas_connected(&mut self, area1: i32, area2: i32) -> bool;

    /// `trap_LinkEntity` (`G_LINKENTITY`, `SV_LinkEntity`): must be called
    /// whenever the entity's origin, size or solidity changes; an unlinked
    /// entity is never sent to clients nor collided with. Sets `r.absmin`,
    /// `r.absmax`, `r.linked`, `r.linkcount` and `s.solid`.
    fn link_entity(&mut self, ent: usize);

    /// `trap_UnlinkEntity` (`G_UNLINKENTITY`, `SV_UnlinkEntity`).
    fn unlink_entity(&mut self, ent: usize);

    /// `trap_EntitiesInBox` (`G_ENTITIES_IN_BOX`, `SV_AreaEntities`): the
    /// linked entities whose absolute bounds touch the box (brush models
    /// by their bounding box; use [`GameImport::entity_contact`] for an
    /// exact test). At most `maxcount`.
    fn entities_in_box(&mut self, mins: Vec3, maxs: Vec3, maxcount: usize) -> Vec<usize>;

    /// `trap_EntityContact` (`G_ENTITY_CONTACT`, `SV_EntityContact`).
    fn entity_contact(&mut self, mins: Vec3, maxs: Vec3, ent: usize) -> bool;

    /// `trap_EntityContactCapsule` (`G_ENTITY_CONTACTCAPSULE`).
    fn entity_contact_capsule(&mut self, mins: Vec3, maxs: Vec3, ent: usize) -> bool;

    /// `trap_BotAllocateClient` (`G_BOT_ALLOCATE_CLIENT`,
    /// `SV_BotAllocateClient`): a free client slot made active for a bot,
    /// or `None` if the server is full.
    fn bot_allocate_client(&mut self) -> Option<usize>;

    /// `trap_BotFreeClient` (`G_BOT_FREE_CLIENT`, `SV_BotFreeClient`).
    fn bot_free_client(&mut self, client: usize);

    /// `trap_GetUsercmd` (`G_GET_USERCMD`, `SV_GetUsercmd`): the client's
    /// latest usercmd.
    fn get_usercmd(&mut self, client: usize) -> UserCmd;

    /// `trap_GetEntityToken` (`G_GET_ENTITY_TOKEN`): the next token of the
    /// map's entity string, `None` once all have been parsed. Only valid
    /// during [`GameExport::init`](crate::GameExport::init).
    fn get_entity_token(&mut self) -> Option<String>;

    /// `trap_DebugPolygonCreate` (`G_DEBUG_POLYGON_CREATE`): no renderer on
    /// the server; returns 0 as the dedicated server does.
    fn debug_polygon_create(&mut self, _color: i32, _points: &[Vec3]) -> i32 {
        0
    }

    /// `trap_DebugPolygonDelete` (`G_DEBUG_POLYGON_DELETE`).
    fn debug_polygon_delete(&mut self, _id: i32) {}

    /// `trap_RealTime` (`G_REAL_TIME`, `Com_RealTime`): the wall clock and
    /// the seconds since the epoch.
    fn real_time(&mut self) -> (QTime, i32);

    /// `trap_SnapVector` (`G_SNAPVECTOR`, `Sys_SnapVector`): rounds each
    /// component to the nearest integer (ties to even, like `rint`).
    fn snap_vector(&mut self, v: &mut Vec3) {
        for i in 0..3 {
            v[i] = v[i].round_ties_even();
        }
    }

    // ------------------------------------------------------------------
    // botlib (botlib_export_t)
    // ------------------------------------------------------------------

    /// `trap_BotLibSetup` (`BOTLIB_SETUP`, `SV_BotLibSetup`): 0 when
    /// `bot_enable` is off.
    fn bot_lib_setup(&mut self) -> i32;

    /// `trap_BotLibShutdown` (`BOTLIB_SHUTDOWN`, `SV_BotLibShutdown`).
    fn bot_lib_shutdown(&mut self) -> i32;

    /// `trap_BotLibVarSet` (`BOTLIB_LIBVAR_SET`, `Export_BotLibVarSet`).
    fn bot_lib_var_set(&mut self, name: &str, value: &str) -> i32;

    /// `trap_BotLibVarGet` (`BOTLIB_LIBVAR_GET`, `Export_BotLibVarGet`):
    /// the value as copied into a buffer of `size` bytes.
    fn bot_lib_var_get(&mut self, name: &str, size: usize) -> String;

    /// `trap_BotLibDefine` (`BOTLIB_PC_ADD_GLOBAL_DEFINE`,
    /// `PC_AddGlobalDefine`).
    fn bot_lib_define(&mut self, define: &str) -> i32;

    /// `trap_BotLibStartFrame` (`BOTLIB_START_FRAME`,
    /// `Export_BotLibStartFrame`).
    fn bot_lib_start_frame(&mut self, time: f32) -> i32;

    /// `trap_BotLibLoadMap` (`BOTLIB_LOAD_MAP`, `Export_BotLibLoadMap`).
    fn bot_lib_load_map(&mut self, mapname: Option<&str>) -> i32;

    /// `trap_BotLibUpdateEntity` (`BOTLIB_UPDATENTITY`,
    /// `Export_BotLibUpdateEntity`): `None` frees the entity.
    fn bot_lib_update_entity(&mut self, ent: i32, state: Option<&BotEntityState>) -> i32;

    /// `trap_BotLibTest` (`BOTLIB_TEST`, `BotExportTest`): a developer hook
    /// that does nothing in 1.32.
    fn bot_lib_test(&mut self, _parm0: i32, _parm1: &str, _parm2: Vec3, _parm3: Vec3) -> i32 {
        0
    }

    /// `trap_BotGetSnapshotEntity` (`BOTLIB_GET_SNAPSHOT_ENTITY`,
    /// `SV_BotGetSnapshotEntity`): entity number `sequence` of the bot's
    /// current snapshot, or -1.
    fn bot_get_snapshot_entity(&mut self, client: usize, sequence: i32) -> i32;

    /// `trap_BotGetServerCommand` (`BOTLIB_GET_CONSOLE_MESSAGE`,
    /// `SV_BotGetConsoleMessage`): the next reliable command sent to the
    /// bot, truncated to `size` bytes.
    fn bot_get_server_command(&mut self, client: usize, size: usize) -> Option<String>;

    /// `trap_BotUserCommand` (`BOTLIB_USER_COMMAND`, `SV_ClientThink`):
    /// stores the bot's usercmd now; the resulting
    /// [`GameExport::client_think`](crate::GameExport::client_think) runs
    /// when the current export returns (crate docs, "Re-entrancy").
    fn bot_user_command(&mut self, client: usize, cmd: &UserCmd);

    // AAS (be_aas_*.c)

    /// `trap_AAS_EntityInfo` (`BOTLIB_AAS_ENTITY_INFO`, `AAS_EntityInfo`).
    fn aas_entity_info(&mut self, entnum: i32) -> AasEntityInfo;

    /// `trap_AAS_Initialized` (`BOTLIB_AAS_INITIALIZED`).
    fn aas_initialized(&mut self) -> bool;

    /// `trap_AAS_PresenceTypeBoundingBox`
    /// (`BOTLIB_AAS_PRESENCE_TYPE_BOUNDING_BOX`): `(mins, maxs)`.
    fn aas_presence_type_bounding_box(&mut self, presencetype: i32) -> (Vec3, Vec3);

    /// `trap_AAS_Time` (`BOTLIB_AAS_TIME`).
    fn aas_time(&mut self) -> f32;

    /// `trap_AAS_PointAreaNum` (`BOTLIB_AAS_POINT_AREA_NUM`).
    fn aas_point_area_num(&mut self, point: Vec3) -> i32;

    /// `trap_AAS_PointReachabilityAreaIndex`
    /// (`BOTLIB_AAS_POINT_REACHABILITY_AREA_INDEX`): `None` asks for the
    /// number of reachability areas.
    fn aas_point_reachability_area_index(&mut self, point: Option<Vec3>) -> i32;

    /// `trap_AAS_TraceAreas` (`BOTLIB_AAS_TRACE_AREAS`): the areas the line
    /// passes through and the entry points, at most `maxareas`.
    fn aas_trace_areas(&mut self, start: Vec3, end: Vec3, maxareas: i32) -> (Vec<i32>, Vec<Vec3>);

    /// `trap_AAS_BBoxAreas` (`BOTLIB_AAS_BBOX_AREAS`).
    fn aas_bbox_areas(&mut self, absmins: Vec3, absmaxs: Vec3, maxareas: i32) -> Vec<i32>;

    /// `trap_AAS_AreaInfo` (`BOTLIB_AAS_AREA_INFO`).
    fn aas_area_info(&mut self, areanum: i32) -> Option<AasAreaInfo>;

    /// `trap_AAS_PointContents` (`BOTLIB_AAS_POINT_CONTENTS`).
    fn aas_point_contents(&mut self, point: Vec3) -> i32;

    /// `trap_AAS_NextBSPEntity` (`BOTLIB_AAS_NEXT_BSP_ENTITY`).
    fn aas_next_bsp_entity(&mut self, ent: i32) -> i32;

    /// `trap_AAS_ValueForBSPEpairKey` (`BOTLIB_AAS_VALUE_FOR_BSP_EPAIR_KEY`).
    fn aas_value_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<String>;

    /// `trap_AAS_VectorForBSPEpairKey`.
    fn aas_vector_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<Vec3>;

    /// `trap_AAS_FloatForBSPEpairKey`.
    fn aas_float_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<f32>;

    /// `trap_AAS_IntForBSPEpairKey`.
    fn aas_int_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<i32>;

    /// `trap_AAS_AreaReachability` (`BOTLIB_AAS_AREA_REACHABILITY`).
    fn aas_area_reachability(&mut self, areanum: i32) -> i32;

    /// `trap_AAS_AreaTravelTimeToGoalArea`
    /// (`BOTLIB_AAS_AREA_TRAVEL_TIME_TO_GOAL_AREA`).
    fn aas_area_travel_time_to_goal_area(
        &mut self,
        areanum: i32,
        origin: Option<Vec3>,
        goalareanum: i32,
        travelflags: i32,
    ) -> i32;

    /// `trap_AAS_EnableRoutingArea` (`BOTLIB_AAS_ENABLE_ROUTING_AREA`).
    fn aas_enable_routing_area(&mut self, areanum: i32, enable: i32) -> i32;

    /// `trap_AAS_PredictRoute` (`BOTLIB_AAS_PREDICT_ROUTE`): whether the
    /// route stopped on a stop event, and the route (C never sets
    /// `numareas`; the game's own value is meaningless here too).
    fn aas_predict_route(
        &mut self,
        areanum: i32,
        origin: Vec3,
        goalareanum: i32,
        travelflags: i32,
        maxareas: i32,
        maxtime: i32,
        stopevent: i32,
        stopcontents: i32,
        stoptfl: i32,
        stopareanum: i32,
    ) -> (bool, AasPredictRoute);

    /// `trap_AAS_AlternativeRouteGoals` (`BOTLIB_AAS_ALTERNATIVE_ROUTE_GOAL`).
    fn aas_alternative_route_goals(
        &mut self,
        start: Vec3,
        startareanum: i32,
        goal: Vec3,
        goalareanum: i32,
        travelflags: i32,
        maxaltroutegoals: usize,
        kind: i32,
    ) -> Vec<AasAltRouteGoal>;

    /// `trap_AAS_Swimming` (`BOTLIB_AAS_SWIMMING`).
    fn aas_swimming(&mut self, origin: Vec3) -> bool;

    /// `trap_AAS_PredictClientMovement`
    /// (`BOTLIB_AAS_PREDICT_CLIENT_MOVEMENT`): whether a stop event
    /// happened, and the predicted move.
    fn aas_predict_client_movement(
        &mut self,
        entnum: i32,
        origin: Vec3,
        presencetype: i32,
        onground: bool,
        velocity: Vec3,
        cmdmove: Vec3,
        cmdframes: i32,
        maxframes: i32,
        frametime: f32,
        stopevent: i32,
        stopareanum: i32,
        visualize: bool,
    ) -> (bool, AasClientMove);

    // elementary actions (be_ea.c)

    /// `trap_EA_Say` (`BOTLIB_EA_SAY`): the resulting client command runs
    /// when the current export returns.
    fn ea_say(&mut self, client: i32, text: &str);
    /// `trap_EA_SayTeam` (`BOTLIB_EA_SAY_TEAM`).
    fn ea_say_team(&mut self, client: i32, text: &str);
    /// `trap_EA_Command` (`BOTLIB_EA_COMMAND`).
    fn ea_command(&mut self, client: i32, command: &str);
    /// `trap_EA_Action` (`BOTLIB_EA_ACTION`).
    fn ea_action(&mut self, client: i32, action: i32);
    /// `trap_EA_Gesture` (`BOTLIB_EA_GESTURE`).
    fn ea_gesture(&mut self, client: i32);
    /// `trap_EA_Talk` (`BOTLIB_EA_TALK`).
    fn ea_talk(&mut self, client: i32);
    /// `trap_EA_Attack` (`BOTLIB_EA_ATTACK`).
    fn ea_attack(&mut self, client: i32);
    /// `trap_EA_Use` (`BOTLIB_EA_USE`).
    fn ea_use(&mut self, client: i32);
    /// `trap_EA_Respawn` (`BOTLIB_EA_RESPAWN`).
    fn ea_respawn(&mut self, client: i32);
    /// `trap_EA_Crouch` (`BOTLIB_EA_CROUCH`).
    fn ea_crouch(&mut self, client: i32);
    /// `trap_EA_MoveUp` (`BOTLIB_EA_MOVE_UP`).
    fn ea_move_up(&mut self, client: i32);
    /// `trap_EA_MoveDown` (`BOTLIB_EA_MOVE_DOWN`).
    fn ea_move_down(&mut self, client: i32);
    /// `trap_EA_MoveForward` (`BOTLIB_EA_MOVE_FORWARD`).
    fn ea_move_forward(&mut self, client: i32);
    /// `trap_EA_MoveBack` (`BOTLIB_EA_MOVE_BACK`).
    fn ea_move_back(&mut self, client: i32);
    /// `trap_EA_MoveLeft` (`BOTLIB_EA_MOVE_LEFT`).
    fn ea_move_left(&mut self, client: i32);
    /// `trap_EA_MoveRight` (`BOTLIB_EA_MOVE_RIGHT`).
    fn ea_move_right(&mut self, client: i32);
    /// `trap_EA_SelectWeapon` (`BOTLIB_EA_SELECT_WEAPON`).
    fn ea_select_weapon(&mut self, client: i32, weapon: i32);
    /// `trap_EA_Jump` (`BOTLIB_EA_JUMP`).
    fn ea_jump(&mut self, client: i32);
    /// `trap_EA_DelayedJump` (`BOTLIB_EA_DELAYED_JUMP`).
    fn ea_delayed_jump(&mut self, client: i32);
    /// `trap_EA_Move` (`BOTLIB_EA_MOVE`).
    fn ea_move(&mut self, client: i32, dir: Vec3, speed: f32);
    /// `trap_EA_View` (`BOTLIB_EA_VIEW`).
    fn ea_view(&mut self, client: i32, viewangles: Vec3);
    /// `trap_EA_EndRegular` (`BOTLIB_EA_END_REGULAR`).
    fn ea_end_regular(&mut self, client: i32, thinktime: f32);
    /// `trap_EA_GetInput` (`BOTLIB_EA_GET_INPUT`).
    fn ea_get_input(&mut self, client: i32, thinktime: f32) -> BotInput;
    /// `trap_EA_ResetInput` (`BOTLIB_EA_RESET_INPUT`).
    fn ea_reset_input(&mut self, client: i32);

    // characters (be_ai_char.c)

    /// `trap_BotLoadCharacter` (`BOTLIB_AI_LOAD_CHARACTER`).
    fn bot_load_character(&mut self, charfile: &str, skill: f32) -> i32;
    /// `trap_BotFreeCharacter` (`BOTLIB_AI_FREE_CHARACTER`).
    fn bot_free_character(&mut self, character: i32);
    /// `trap_Characteristic_Float` (`BOTLIB_AI_CHARACTERISTIC_FLOAT`).
    fn characteristic_float(&mut self, character: i32, index: i32) -> f32;
    /// `trap_Characteristic_BFloat` (`BOTLIB_AI_CHARACTERISTIC_BFLOAT`).
    fn characteristic_bfloat(&mut self, character: i32, index: i32, min: f32, max: f32) -> f32;
    /// `trap_Characteristic_Integer` (`BOTLIB_AI_CHARACTERISTIC_INTEGER`).
    fn characteristic_integer(&mut self, character: i32, index: i32) -> i32;
    /// `trap_Characteristic_BInteger` (`BOTLIB_AI_CHARACTERISTIC_BINTEGER`).
    fn characteristic_binteger(&mut self, character: i32, index: i32, min: i32, max: i32) -> i32;
    /// `trap_Characteristic_String` (`BOTLIB_AI_CHARACTERISTIC_STRING`):
    /// `None` on error (C leaves the buffer alone).
    fn characteristic_string(&mut self, character: i32, index: i32, size: usize) -> Option<String>;

    // chat (be_ai_chat.c)

    /// `trap_BotAllocChatState` (`BOTLIB_AI_ALLOC_CHAT_STATE`).
    fn bot_alloc_chat_state(&mut self) -> i32;
    /// `trap_BotFreeChatState` (`BOTLIB_AI_FREE_CHAT_STATE`).
    fn bot_free_chat_state(&mut self, handle: i32);
    /// `trap_BotQueueConsoleMessage` (`BOTLIB_AI_QUEUE_CONSOLE_MESSAGE`).
    fn bot_queue_console_message(&mut self, chatstate: i32, kind: i32, message: &str);
    /// `trap_BotRemoveConsoleMessage` (`BOTLIB_AI_REMOVE_CONSOLE_MESSAGE`).
    fn bot_remove_console_message(&mut self, chatstate: i32, handle: i32);
    /// `trap_BotNextConsoleMessage` (`BOTLIB_AI_NEXT_CONSOLE_MESSAGE`): C
    /// returns the message handle (`cm.handle`) or 0.
    fn bot_next_console_message(&mut self, chatstate: i32) -> Option<BotConsoleMessage>;
    /// `trap_BotNumConsoleMessages` (`BOTLIB_AI_NUM_CONSOLE_MESSAGE`).
    fn bot_num_console_messages(&mut self, chatstate: i32) -> i32;
    /// `trap_BotInitialChat` (`BOTLIB_AI_INITIAL_CHAT`): `vars` are the
    /// eight match variables (`var0`..`var7`, `None` for NULL).
    fn bot_initial_chat(&mut self, chatstate: i32, kind: &str, mcontext: u32, vars: &[Option<&str>]);
    /// `trap_BotNumInitialChats` (`BOTLIB_AI_NUM_INITIAL_CHATS`).
    fn bot_num_initial_chats(&mut self, chatstate: i32, kind: &str) -> i32;
    /// `trap_BotReplyChat` (`BOTLIB_AI_REPLY_CHAT`).
    fn bot_reply_chat(&mut self, chatstate: i32, message: &str, mcontext: u32, vcontext: u32, vars: &[Option<&str>])
    -> bool;
    /// `trap_BotChatLength` (`BOTLIB_AI_CHAT_LENGTH`).
    fn bot_chat_length(&mut self, chatstate: i32) -> i32;
    /// `trap_BotEnterChat` (`BOTLIB_AI_ENTER_CHAT`): the chat command runs
    /// when the current export returns.
    fn bot_enter_chat(&mut self, chatstate: i32, client: i32, sendto: i32);
    /// `trap_BotGetChatMessage` (`BOTLIB_AI_GET_CHAT_MESSAGE`).
    fn bot_get_chat_message(&mut self, chatstate: i32, size: usize) -> String;
    /// `trap_StringContains` (`BOTLIB_AI_STRING_CONTAINS`): the index of
    /// `s2` in `s1`, or -1.
    fn string_contains(&mut self, s1: &str, s2: &str, casesensitive: bool) -> i32;
    /// `trap_BotFindMatch` (`BOTLIB_AI_FIND_MATCH`): C fills in the match
    /// whether or not a template matched.
    fn bot_find_match(&mut self, text: &str, context: u32) -> (bool, BotMatch);
    /// `trap_BotMatchVariable` (`BOTLIB_AI_MATCH_VARIABLE`).
    fn bot_match_variable(&mut self, m: &BotMatch, variable: i32, size: usize) -> String;
    /// `trap_UnifyWhiteSpaces` (`BOTLIB_AI_UNIFY_WHITE_SPACES`): in place.
    fn unify_white_spaces(&mut self, text: &mut String);
    /// `trap_BotReplaceSynonyms` (`BOTLIB_AI_REPLACE_SYNONYMS`): in place.
    fn bot_replace_synonyms(&mut self, text: &mut String, context: u32);
    /// `trap_BotLoadChatFile` (`BOTLIB_AI_LOAD_CHAT_FILE`).
    fn bot_load_chat_file(&mut self, chatstate: i32, chatfile: &str, chatname: &str) -> i32;
    /// `trap_BotSetChatGender` (`BOTLIB_AI_SET_CHAT_GENDER`).
    fn bot_set_chat_gender(&mut self, chatstate: i32, gender: i32);
    /// `trap_BotSetChatName` (`BOTLIB_AI_SET_CHAT_NAME`).
    fn bot_set_chat_name(&mut self, chatstate: i32, name: &str, client: i32);

    // goals (be_ai_goal.c)

    /// `trap_BotResetGoalState` (`BOTLIB_AI_RESET_GOAL_STATE`).
    fn bot_reset_goal_state(&mut self, goalstate: i32);
    /// `trap_BotResetAvoidGoals` (`BOTLIB_AI_RESET_AVOID_GOALS`).
    fn bot_reset_avoid_goals(&mut self, goalstate: i32);
    /// `trap_BotRemoveFromAvoidGoals` (`BOTLIB_AI_REMOVE_FROM_AVOID_GOALS`).
    fn bot_remove_from_avoid_goals(&mut self, goalstate: i32, number: i32);
    /// `trap_BotPushGoal` (`BOTLIB_AI_PUSH_GOAL`).
    fn bot_push_goal(&mut self, goalstate: i32, goal: &BotGoal);
    /// `trap_BotPopGoal` (`BOTLIB_AI_POP_GOAL`).
    fn bot_pop_goal(&mut self, goalstate: i32);
    /// `trap_BotEmptyGoalStack` (`BOTLIB_AI_EMPTY_GOAL_STACK`).
    fn bot_empty_goal_stack(&mut self, goalstate: i32);
    /// `trap_BotDumpAvoidGoals` (`BOTLIB_AI_DUMP_AVOID_GOALS`): to the bot
    /// log.
    fn bot_dump_avoid_goals(&mut self, goalstate: i32);
    /// `trap_BotDumpGoalStack` (`BOTLIB_AI_DUMP_GOAL_STACK`): to the bot
    /// log.
    fn bot_dump_goal_stack(&mut self, goalstate: i32);
    /// `trap_BotGoalName` (`BOTLIB_AI_GOAL_NAME`): `None` when no item
    /// config is loaded (C leaves the buffer alone).
    fn bot_goal_name(&mut self, number: i32, size: usize) -> Option<String>;
    /// `trap_BotGetTopGoal` (`BOTLIB_AI_GET_TOP_GOAL`).
    fn bot_get_top_goal(&mut self, goalstate: i32) -> Option<BotGoal>;
    /// `trap_BotGetSecondGoal` (`BOTLIB_AI_GET_SECOND_GOAL`).
    fn bot_get_second_goal(&mut self, goalstate: i32) -> Option<BotGoal>;
    /// `trap_BotChooseLTGItem` (`BOTLIB_AI_CHOOSE_LTG_ITEM`): `inventory`
    /// is the bot's `MAX_ITEMS` (256) inventory.
    fn bot_choose_ltg_item(&mut self, goalstate: i32, origin: Vec3, inventory: &[i32], travelflags: i32) -> bool;
    /// `trap_BotChooseNBGItem` (`BOTLIB_AI_CHOOSE_NBG_ITEM`).
    fn bot_choose_nbg_item(
        &mut self,
        goalstate: i32,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
        ltg: Option<&BotGoal>,
        maxtime: f32,
    ) -> bool;
    /// `trap_BotTouchingGoal` (`BOTLIB_AI_TOUCHING_GOAL`).
    fn bot_touching_goal(&mut self, origin: Vec3, goal: &BotGoal) -> bool;
    /// `trap_BotItemGoalInVisButNotVisible`
    /// (`BOTLIB_AI_ITEM_GOAL_IN_VIS_BUT_NOT_VISIBLE`).
    fn bot_item_goal_in_vis_but_not_visible(&mut self, viewer: i32, eye: Vec3, viewangles: Vec3, goal: &BotGoal) -> bool;
    /// `trap_BotGetLevelItemGoal` (`BOTLIB_AI_GET_LEVEL_ITEM_GOAL`): C
    /// returns the goal's number, or -1.
    fn bot_get_level_item_goal(&mut self, index: i32, classname: &str) -> Option<BotGoal>;
    /// `trap_BotGetNextCampSpotGoal` (`BOTLIB_AI_GET_NEXT_CAMP_SPOT_GOAL`):
    /// the next index and the goal; C returns 0 for none.
    fn bot_get_next_camp_spot_goal(&mut self, num: i32) -> Option<(i32, BotGoal)>;
    /// `trap_BotGetMapLocationGoal` (`BOTLIB_AI_GET_MAP_LOCATION_GOAL`).
    fn bot_get_map_location_goal(&mut self, name: &str) -> Option<BotGoal>;
    /// `trap_BotAvoidGoalTime` (`BOTLIB_AI_AVOID_GOAL_TIME`).
    fn bot_avoid_goal_time(&mut self, goalstate: i32, number: i32) -> f32;
    /// `trap_BotSetAvoidGoalTime` (`BOTLIB_AI_SET_AVOID_GOAL_TIME`).
    fn bot_set_avoid_goal_time(&mut self, goalstate: i32, number: i32, avoidtime: f32);
    /// `trap_BotInitLevelItems` (`BOTLIB_AI_INIT_LEVEL_ITEMS`).
    fn bot_init_level_items(&mut self);
    /// `trap_BotUpdateEntityItems` (`BOTLIB_AI_UPDATE_ENTITY_ITEMS`).
    fn bot_update_entity_items(&mut self);
    /// `trap_BotLoadItemWeights` (`BOTLIB_AI_LOAD_ITEM_WEIGHTS`).
    fn bot_load_item_weights(&mut self, goalstate: i32, filename: &str) -> i32;
    /// `trap_BotFreeItemWeights` (`BOTLIB_AI_FREE_ITEM_WEIGHTS`).
    fn bot_free_item_weights(&mut self, goalstate: i32);
    /// `trap_BotInterbreedGoalFuzzyLogic`
    /// (`BOTLIB_AI_INTERBREED_GOAL_FUZZY_LOGIC`).
    fn bot_interbreed_goal_fuzzy_logic(&mut self, parent1: i32, parent2: i32, child: i32);
    /// `trap_BotSaveGoalFuzzyLogic` (`BOTLIB_AI_SAVE_GOAL_FUZZY_LOGIC`).
    fn bot_save_goal_fuzzy_logic(&mut self, goalstate: i32, filename: &str);
    /// `trap_BotMutateGoalFuzzyLogic` (`BOTLIB_AI_MUTATE_GOAL_FUZZY_LOGIC`).
    fn bot_mutate_goal_fuzzy_logic(&mut self, goalstate: i32, range: f32);
    /// `trap_BotAllocGoalState` (`BOTLIB_AI_ALLOC_GOAL_STATE`).
    fn bot_alloc_goal_state(&mut self, client: i32) -> i32;
    /// `trap_BotFreeGoalState` (`BOTLIB_AI_FREE_GOAL_STATE`).
    fn bot_free_goal_state(&mut self, handle: i32);

    // movement (be_ai_move.c)

    /// `trap_BotResetMoveState` (`BOTLIB_AI_RESET_MOVE_STATE`).
    fn bot_reset_move_state(&mut self, movestate: i32);
    /// `trap_BotAddAvoidSpot` (`BOTLIB_AI_ADD_AVOID_SPOT`).
    fn bot_add_avoid_spot(&mut self, movestate: i32, origin: Vec3, radius: f32, kind: i32);
    /// `trap_BotMoveToGoal` (`BOTLIB_AI_MOVE_TO_GOAL`).
    fn bot_move_to_goal(&mut self, movestate: i32, goal: Option<&BotGoal>, travelflags: i32) -> BotMoveResult;
    /// `trap_BotMoveInDirection` (`BOTLIB_AI_MOVE_IN_DIRECTION`).
    fn bot_move_in_direction(&mut self, movestate: i32, dir: Vec3, speed: f32, kind: i32) -> bool;
    /// `trap_BotResetAvoidReach` (`BOTLIB_AI_RESET_AVOID_REACH`).
    fn bot_reset_avoid_reach(&mut self, movestate: i32);
    /// `trap_BotResetLastAvoidReach` (`BOTLIB_AI_RESET_LAST_AVOID_REACH`).
    fn bot_reset_last_avoid_reach(&mut self, movestate: i32);
    /// `trap_BotReachabilityArea` (`BOTLIB_AI_REACHABILITY_AREA`).
    fn bot_reachability_area(&mut self, origin: Vec3, testground: i32) -> i32;
    /// `trap_BotMovementViewTarget` (`BOTLIB_AI_MOVEMENT_VIEW_TARGET`).
    fn bot_movement_view_target(
        &mut self,
        movestate: i32,
        goal: Option<&BotGoal>,
        travelflags: i32,
        lookahead: f32,
    ) -> Option<Vec3>;
    /// `trap_BotPredictVisiblePosition` (`BOTLIB_AI_PREDICT_VISIBLE_POSITION`).
    fn bot_predict_visible_position(
        &mut self,
        origin: Vec3,
        areanum: i32,
        goal: Option<&BotGoal>,
        travelflags: i32,
    ) -> Option<Vec3>;
    /// `trap_BotAllocMoveState` (`BOTLIB_AI_ALLOC_MOVE_STATE`).
    fn bot_alloc_move_state(&mut self) -> i32;
    /// `trap_BotFreeMoveState` (`BOTLIB_AI_FREE_MOVE_STATE`).
    fn bot_free_move_state(&mut self, handle: i32);
    /// `trap_BotInitMoveState` (`BOTLIB_AI_INIT_MOVE_STATE`).
    fn bot_init_move_state(&mut self, handle: i32, initmove: &BotInitMove);

    // weapons (be_ai_weap.c)

    /// `trap_BotChooseBestFightWeapon` (`BOTLIB_AI_CHOOSE_BEST_FIGHT_WEAPON`).
    fn bot_choose_best_fight_weapon(&mut self, weaponstate: i32, inventory: &[i32]) -> i32;
    /// `trap_BotGetWeaponInfo` (`BOTLIB_AI_GET_WEAPON_INFO`): `None` for a
    /// bad weapon or state (C leaves the struct alone).
    fn bot_get_weapon_info(&mut self, weaponstate: i32, weapon: i32) -> Option<WeaponInfo>;
    /// `trap_BotLoadWeaponWeights` (`BOTLIB_AI_LOAD_WEAPON_WEIGHTS`).
    fn bot_load_weapon_weights(&mut self, weaponstate: i32, filename: &str) -> i32;
    /// `trap_BotAllocWeaponState` (`BOTLIB_AI_ALLOC_WEAPON_STATE`).
    fn bot_alloc_weapon_state(&mut self) -> i32;
    /// `trap_BotFreeWeaponState` (`BOTLIB_AI_FREE_WEAPON_STATE`).
    fn bot_free_weapon_state(&mut self, weaponstate: i32);
    /// `trap_BotResetWeaponState` (`BOTLIB_AI_RESET_WEAPON_STATE`).
    fn bot_reset_weapon_state(&mut self, weaponstate: i32);

    // genetic selection (be_ai_gen.c)

    /// `trap_GeneticParentsAndChildSelection`
    /// (`BOTLIB_AI_GENETIC_PARENTS_AND_CHILD_SELECTION`): `(parent1,
    /// parent2, child)`; C sets all three to 0 on failure.
    fn genetic_parents_and_child_selection(&mut self, ranks: &[f32]) -> Option<(i32, i32, i32)>;

    // script parser (l_precomp.c)

    /// `trap_PC_LoadSource` (`BOTLIB_PC_LOAD_SOURCE`, `PC_LoadSourceHandle`).
    fn pc_load_source(&mut self, filename: &str) -> i32;
    /// `trap_PC_FreeSource` (`BOTLIB_PC_FREE_SOURCE`, `PC_FreeSourceHandle`).
    fn pc_free_source(&mut self, handle: i32) -> bool;
    /// `trap_PC_ReadToken` (`BOTLIB_PC_READ_TOKEN`, `PC_ReadTokenHandle`).
    fn pc_read_token(&mut self, handle: i32) -> Option<PcToken>;
    /// `trap_PC_SourceFileAndLine` (`BOTLIB_PC_SOURCE_FILE_AND_LINE`).
    fn pc_source_file_and_line(&mut self, handle: i32) -> Option<(String, i32)>;
}
