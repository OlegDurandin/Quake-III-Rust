//! The engine side of the game module interface: [`GameImport`] on the
//! server.
//!
//! Port of the work done by `SV_GameSystemCalls` (`code/server/sv_game.c`)
//! and the botlib export table it forwards to (`code/botlib/be_interface.c`),
//! with typed arguments. This is the single implementation of the game
//! system calls: a native game calls it directly, and the QVM syscall
//! handler (`game.rs`, `botlib_aas.rs`, `botlib_ai.rs`) reads the VM
//! arguments, calls the same methods (or the `Ctx` functions they wrap) and
//! writes the results back into VM memory.
//!
//! Server errors (C `Com_Error` inside a trap) are recorded in
//! [`ServerGameImport::error`] and a neutral value is returned; the caller
//! raises the error when the call (QVM syscall) or the export (native game)
//! returns.

use q3_botlib::aas::entity::BotEntityState;
use q3_botlib::aas::{AasAltRouteGoal, AasAreaInfo, AasClientMove, AasEntityInfo, AasPredictRoute};
use q3_botlib::ai::chat::{BotConsoleMessage, BotMatch};
use q3_botlib::ai::ea::BotInput;
use q3_botlib::ai::goal::BotGoal;
use q3_botlib::ai::movement::{BotInitMove, BotMoveResult};
use q3_botlib::ai::weapon::WeaponInfo;
use q3_botlib::precomp::PcToken;
use q3_common::error::{ComError, Q3Result};
use q3_common::fs::{FileHandle, FsMode, FsOrigin};
use q3_game::{VmCvar, GameImport, QTime, SharedData};
use q3_shared::game::SharedEntity;
use q3_shared::math::Vec3;
use q3_shared::state::{PlayerState, Trace, UserCmd};
use q3_shared::{ExecWhen, MAX_CVAR_VALUE_STRING, MAX_GENTITIES, com_printf};

use crate::Ctx;

/// The server as the game module's import (`gameImport_t`).
pub(crate) struct ServerGameImport<'c, 'a> {
    pub ctx: &'c mut Ctx<'a>,
    /// The first server error of the call, raised when it returns.
    pub error: Option<ComError>,
}

impl<'c, 'a> ServerGameImport<'c, 'a> {
    pub fn new(ctx: &'c mut Ctx<'a>) -> Self {
        ServerGameImport { ctx, error: None }
    }

    /// The value of `r`, or a neutral value with the error recorded.
    fn ok<T: Default>(&mut self, r: Q3Result<T>) -> T {
        r.unwrap_or_else(|e| {
            self.error.get_or_insert(e);
            T::default()
        })
    }

    fn maxclients(&self) -> usize {
        self.ctx.sv.maxclients()
    }

    /// Runs `f` on the botlib ([`Ctx::with_botlib`]).
    fn botlib<R: Default>(
        &mut self,
        f: impl FnOnce(&mut q3_botlib::Botlib, &mut crate::bot::ServerBotImport<'_, '_>) -> R,
    ) -> R {
        let r = self.ctx.with_botlib(f);
        self.ok(r)
    }
}

impl Ctx<'_> {
    /// Runs `f` with the server as the game import, returning the first
    /// server error it recorded (the QVM syscall handler's way in).
    pub(crate) fn import<R>(&mut self, f: impl FnOnce(&mut ServerGameImport<'_, '_>) -> R) -> Q3Result<R> {
        let mut imp = ServerGameImport::new(self);
        let r = f(&mut imp);
        match imp.error {
            Some(e) => Err(e),
            None => Ok(r),
        }
    }
}

impl GameImport for ServerGameImport<'_, '_> {
    // shared entity data

    /// `SV_LocateGameData` for a native game: only the count changes, the
    /// arrays are the server's.
    fn locate_game_data(&mut self, num_entities: usize) {
        self.ctx.sv.sv.game_data.num_entities = num_entities.min(MAX_GENTITIES) as i32;
    }

    fn entities(&self) -> &[SharedEntity] {
        self.ctx.sv.sv.game_data.native.as_ref().map_or(&[], |n| &n.entities)
    }

    fn entities_mut(&mut self) -> &mut [SharedEntity] {
        match &mut self.ctx.sv.sv.game_data.native {
            Some(n) => &mut n.entities,
            None => &mut [],
        }
    }

    fn player_states(&self) -> &[PlayerState] {
        self.ctx.sv.sv.game_data.native.as_ref().map_or(&[], |n| &n.clients)
    }

    fn player_states_mut(&mut self) -> &mut [PlayerState] {
        match &mut self.ctx.sv.sv.game_data.native {
            Some(n) => &mut n.clients,
            None => &mut [],
        }
    }

    fn shared_mut(&mut self) -> SharedData<'_> {
        match &mut self.ctx.sv.sv.game_data.native {
            Some(n) => SharedData { entities: &mut n.entities, clients: &mut n.clients },
            None => SharedData { entities: &mut [], clients: &mut [] },
        }
    }

    // general Quake services

    fn print(&mut self, msg: &str) {
        com_printf!("{}", msg);
    }

    fn milliseconds(&mut self) -> i32 {
        self.ctx.com.milliseconds()
    }

    /// `Cvar_Register` (the native twin of `q3_vm::traps::cvar_register`).
    fn cvar_register(&mut self, cv: Option<&mut VmCvar>, name: &str, default: &str, flags: u32) {
        let var = self.ctx.com.cvars.get(name, default, flags);
        if let Some(cv) = cv {
            cv.handle = self.ctx.com.cvars.handle_of(&var) as i32;
            cv.modification_count = -1;
            self.cvar_update(cv);
        }
    }

    /// `Cvar_Update`.
    fn cvar_update(&mut self, cv: &mut VmCvar) {
        let var = match self.ctx.com.cvars.by_handle(cv.handle) {
            Ok(v) => v,
            Err(e) => {
                self.error.get_or_insert(e);
                return;
            }
        };
        if var.modification_count() == cv.modification_count {
            return; // variable might have been cleared by a cvar_restart
        }
        let s = var.string();
        if s.len() + 1 > MAX_CVAR_VALUE_STRING {
            q3_shared::com_dprintf!("Cvar_Update: src {} length {} exceeds MAX_CVAR_VALUE_STRING\n", s, s.len());
        }
        cv.modification_count = var.modification_count();
        cv.value = var.value();
        cv.integer = var.integer();
        cv.string = crate::init::truncate(&s, MAX_CVAR_VALUE_STRING);
    }

    fn cvar_set(&mut self, name: &str, value: &str) {
        self.ctx.com.cvars.set(name, value);
    }

    fn cvar_variable_integer_value(&mut self, name: &str) -> i32 {
        self.ctx.com.cvars.variable_integer(name)
    }

    fn cvar_variable_string(&mut self, name: &str) -> String {
        self.ctx.com.cvars.variable_string(name)
    }

    fn argc(&mut self) -> usize {
        self.ctx.com.args.argc()
    }

    fn argv(&mut self, n: usize) -> String {
        self.ctx.com.args.argv(n).to_owned()
    }

    fn fs_fopen_file(&mut self, qpath: &str, mode: FsMode) -> (FileHandle, i32) {
        let r = self.ctx.com.fs.fopen_by_mode(qpath, mode);
        self.ok(r)
    }

    fn fs_read(&mut self, buf: &mut [u8], f: FileHandle) -> usize {
        let r = self.ctx.com.fs.read(buf, f);
        self.ok(r)
    }

    fn fs_write(&mut self, data: &[u8], f: FileHandle) {
        let r = self.ctx.com.fs.write(data, f);
        self.ok(r);
    }

    fn fs_fclose_file(&mut self, f: FileHandle) {
        self.ctx.com.fs.fclose(f);
    }

    fn fs_get_file_list(&mut self, path: &str, extension: &str, bufsize: usize) -> Vec<String> {
        let (count, bytes) = self.ctx.com.fs.get_file_list(path, extension, bufsize);
        bytes.split(|&b| b == 0).take(count).map(q3_shared::latin1::decode).collect()
    }

    fn fs_seek(&mut self, f: FileHandle, offset: i64, origin: FsOrigin) -> i32 {
        let r = self.ctx.com.fs.seek(f, offset, origin);
        self.ok(r)
    }

    fn send_console_command(&mut self, when: ExecWhen, text: &str) {
        self.ctx.send_console_command(when, text);
    }

    // server specific functionality

    fn drop_client(&mut self, client: usize, reason: &str) {
        if client < self.maxclients() {
            let r = self.ctx.drop_client(client, reason);
            self.ok(r);
        }
    }

    /// `SV_GameSendServerCommand`.
    fn send_server_command(&mut self, client: Option<usize>, text: &str) {
        match client {
            None => self.ctx.sv.send_server_command(None, text),
            Some(n) if n < self.maxclients() => self.ctx.sv.send_server_command(Some(n), text),
            Some(_) => {}
        }
    }

    fn set_configstring(&mut self, num: usize, value: &str) {
        let r = self.ctx.set_configstring(num.min(i32::MAX as usize) as i32, value);
        self.ok(r);
    }

    fn get_configstring(&mut self, num: usize) -> String {
        let r = self.ctx.sv.get_configstring(num.min(i32::MAX as usize) as i32, i32::MAX);
        self.ok(r)
    }

    fn get_userinfo(&mut self, client: usize) -> String {
        let r = self.ctx.sv.get_userinfo(client.min(i32::MAX as usize) as i32, i32::MAX);
        self.ok(r)
    }

    fn set_userinfo(&mut self, client: usize, userinfo: &str) {
        let r = self.ctx.sv.set_userinfo(client.min(i32::MAX as usize) as i32, userinfo);
        self.ok(r);
    }

    /// `SV_GetServerinfo`.
    fn get_serverinfo(&mut self) -> String {
        self.ctx.com.cvars.info_string(q3_common::cvar::flags::SERVERINFO)
    }

    fn set_brush_model(&mut self, ent: usize, name: &str) {
        let r = self.ctx.set_brush_model(ent as i32, name);
        self.ok(r);
    }

    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, pass_entity_num: i32, contentmask: i32) -> Trace {
        let r = self.ctx.trace(start, mins, maxs, end, pass_entity_num, contentmask, false);
        self.ok(r)
    }

    fn trace_capsule(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity_num: i32,
        contentmask: i32,
    ) -> Trace {
        let r = self.ctx.trace(start, mins, maxs, end, pass_entity_num, contentmask, true);
        self.ok(r)
    }

    fn point_contents(&mut self, point: Vec3, pass_entity_num: i32) -> i32 {
        let r = self.ctx.point_contents(point, pass_entity_num);
        self.ok(r)
    }

    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
        let r = self.ctx.in_pvs(p1, p2, true);
        self.ok(r)
    }

    fn in_pvs_ignore_portals(&mut self, p1: Vec3, p2: Vec3) -> bool {
        let r = self.ctx.in_pvs(p1, p2, false);
        self.ok(r)
    }

    fn adjust_area_portal_state(&mut self, ent: usize, open: bool) {
        let r = self.ctx.adjust_area_portal_state(ent as i32, open);
        self.ok(r);
    }

    fn areas_connected(&mut self, area1: i32, area2: i32) -> bool {
        let r = self.ctx.com.cm.areas_connected(area1, area2);
        self.ok(r)
    }

    fn link_entity(&mut self, ent: usize) {
        let r = self.ctx.link_entity(ent as i32);
        self.ok(r);
    }

    fn unlink_entity(&mut self, ent: usize) {
        let r = self.ctx.unlink_entity(ent as i32);
        self.ok(r);
    }

    fn entities_in_box(&mut self, mins: Vec3, maxs: Vec3, maxcount: usize) -> Vec<usize> {
        let r = self.ctx.area_entities(mins, maxs, maxcount);
        self.ok(r).into_iter().map(|e| e as usize).collect()
    }

    fn entity_contact(&mut self, mins: Vec3, maxs: Vec3, ent: usize) -> bool {
        let r = self.ctx.gentity(ent as i32).and_then(|e| self.ctx.entity_contact(mins, maxs, &e, false));
        self.ok(r)
    }

    fn entity_contact_capsule(&mut self, mins: Vec3, maxs: Vec3, ent: usize) -> bool {
        let r = self.ctx.gentity(ent as i32).and_then(|e| self.ctx.entity_contact(mins, maxs, &e, true));
        self.ok(r)
    }

    fn bot_allocate_client(&mut self) -> Option<usize> {
        let r = self.ctx.bot_allocate_client();
        usize::try_from(self.ok(r)).ok()
    }

    fn bot_free_client(&mut self, client: usize) {
        let r = self.ctx.bot_free_client(client.min(i32::MAX as usize) as i32);
        self.ok(r);
    }

    fn get_usercmd(&mut self, client: usize) -> UserCmd {
        let r = self.ctx.get_usercmd(client.min(i32::MAX as usize) as i32);
        self.ok(r)
    }

    fn get_entity_token(&mut self) -> Option<String> {
        let (token, more) = self.ctx.next_entity_token();
        more.then_some(token)
    }

    fn real_time(&mut self) -> (QTime, i32) {
        let (fields, secs) = q3_common::common::real_time();
        (QTime::from_fields(fields), secs as i32)
    }

    // botlib

    fn bot_lib_setup(&mut self) -> i32 {
        let r = self.ctx.bot_lib_setup();
        self.ok(r)
    }

    fn bot_lib_shutdown(&mut self) -> i32 {
        let r = self.ctx.bot_lib_shutdown();
        self.ok(r)
    }

    fn bot_lib_var_set(&mut self, name: &str, value: &str) -> i32 {
        self.botlib(|lib, _| lib.lib_var_set(name, value))
    }

    fn bot_lib_var_get(&mut self, name: &str, size: usize) -> String {
        if size == 0 {
            return String::new();
        }
        self.botlib(|lib, _| lib.lib_var_get(name, size))
    }

    fn bot_lib_define(&mut self, define: &str) -> i32 {
        q3_botlib::precomp::add_global_define(define) as i32
    }

    fn bot_lib_start_frame(&mut self, time: f32) -> i32 {
        self.botlib(|lib, imp| lib.lib_start_frame(imp, time))
    }

    fn bot_lib_load_map(&mut self, mapname: Option<&str>) -> i32 {
        self.botlib(|lib, imp| lib.lib_load_map(imp, mapname))
    }

    fn bot_lib_update_entity(&mut self, ent: i32, state: Option<&BotEntityState>) -> i32 {
        self.botlib(|lib, imp| lib.lib_update_entity(imp, ent, state))
    }

    fn bot_get_snapshot_entity(&mut self, client: usize, sequence: i32) -> i32 {
        if client >= self.maxclients() {
            return -1;
        }
        self.ctx.bot_get_snapshot_entity(client, sequence)
    }

    fn bot_get_server_command(&mut self, client: usize, size: usize) -> Option<String> {
        if client >= self.maxclients() || size < 1 {
            return None;
        }
        self.ctx.bot_get_console_message(client, size)
    }

    fn bot_user_command(&mut self, client: usize, cmd: &UserCmd) {
        if client < self.maxclients() {
            let r = self.ctx.client_think(client, cmd);
            self.ok(r);
        }
    }

    // AAS

    fn aas_entity_info(&mut self, entnum: i32) -> AasEntityInfo {
        self.botlib(|lib, _| lib.aas.entity_info(entnum))
    }

    fn aas_initialized(&mut self) -> bool {
        self.botlib(|lib, _| lib.aas.initialized())
    }

    fn aas_presence_type_bounding_box(&mut self, presencetype: i32) -> (Vec3, Vec3) {
        self.botlib(|lib, _| lib.aas.presence_type_bounding_box(presencetype))
    }

    fn aas_time(&mut self) -> f32 {
        self.botlib(|lib, _| lib.aas.time())
    }

    fn aas_point_area_num(&mut self, point: Vec3) -> i32 {
        self.botlib(|lib, _| lib.aas.point_area_num(point))
    }

    fn aas_point_reachability_area_index(&mut self, point: Option<Vec3>) -> i32 {
        self.botlib(|lib, _| lib.aas.point_reachability_area_index(point))
    }

    fn aas_trace_areas(&mut self, start: Vec3, end: Vec3, maxareas: i32) -> (Vec<i32>, Vec<Vec3>) {
        self.botlib(|lib, _| lib.aas.trace_areas(start, end, maxareas))
    }

    fn aas_bbox_areas(&mut self, absmins: Vec3, absmaxs: Vec3, maxareas: i32) -> Vec<i32> {
        self.botlib(|lib, _| lib.aas.bbox_areas(absmins, absmaxs, maxareas))
    }

    fn aas_area_info(&mut self, areanum: i32) -> Option<AasAreaInfo> {
        self.botlib(|lib, _| lib.aas.area_info(areanum))
    }

    fn aas_point_contents(&mut self, point: Vec3) -> i32 {
        self.botlib(|lib, imp| lib.aas.point_contents(imp, point))
    }

    fn aas_next_bsp_entity(&mut self, ent: i32) -> i32 {
        self.botlib(|lib, _| lib.aas.next_bsp_entity(ent))
    }

    fn aas_value_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<String> {
        self.botlib(|lib, _| lib.aas.value_for_bsp_epair_key(ent, key))
    }

    fn aas_vector_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<Vec3> {
        self.botlib(|lib, _| lib.aas.vector_for_bsp_epair_key(ent, key))
    }

    fn aas_float_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<f32> {
        self.botlib(|lib, _| lib.aas.float_for_bsp_epair_key(ent, key))
    }

    fn aas_int_for_bsp_epair_key(&mut self, ent: i32, key: &str) -> Option<i32> {
        self.botlib(|lib, _| lib.aas.int_for_bsp_epair_key(ent, key))
    }

    fn aas_area_reachability(&mut self, areanum: i32) -> i32 {
        self.botlib(|lib, _| lib.aas.area_reachability(areanum))
    }

    fn aas_area_travel_time_to_goal_area(
        &mut self,
        areanum: i32,
        origin: Option<Vec3>,
        goalareanum: i32,
        travelflags: i32,
    ) -> i32 {
        self.botlib(|lib, _| lib.aas.area_travel_time_to_goal_area(areanum, origin, goalareanum, travelflags))
    }

    fn aas_enable_routing_area(&mut self, areanum: i32, enable: i32) -> i32 {
        self.botlib(|lib, _| lib.aas.enable_routing_area(areanum, enable))
    }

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
    ) -> (bool, AasPredictRoute) {
        self.botlib(|lib, _| {
            lib.aas.predict_route(
                areanum,
                origin,
                goalareanum,
                travelflags,
                maxareas,
                maxtime,
                stopevent,
                stopcontents,
                stoptfl,
                stopareanum,
            )
        })
    }

    fn aas_alternative_route_goals(
        &mut self,
        start: Vec3,
        startareanum: i32,
        goal: Vec3,
        goalareanum: i32,
        travelflags: i32,
        maxaltroutegoals: usize,
        kind: i32,
    ) -> Vec<AasAltRouteGoal> {
        self.botlib(|lib, _| {
            lib.aas.alternative_route_goals(start, startareanum, goal, goalareanum, travelflags, maxaltroutegoals, kind)
        })
    }

    fn aas_swimming(&mut self, origin: Vec3) -> bool {
        self.botlib(|lib, imp| lib.aas.swimming(imp, origin))
    }

    /// `AAS_PredictClientMovement`: `AAS_ClientMovementPrediction` without a
    /// target box (C passes uninitialized bounds, which only
    /// `SE_HITBOUNDINGBOX` reads).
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
    ) -> (bool, AasClientMove) {
        self.botlib(|lib, imp| {
            lib.aas.client_movement_prediction(
                imp,
                entnum,
                origin,
                presencetype,
                onground,
                velocity,
                cmdmove,
                cmdframes,
                maxframes,
                frametime,
                stopevent,
                stopareanum,
                Vec3::ZERO,
                Vec3::ZERO,
                visualize,
            )
        })
    }

    // elementary actions

    fn ea_say(&mut self, client: i32, text: &str) {
        self.botlib(|lib, imp| lib.ea_say(imp, client, text))
    }
    fn ea_say_team(&mut self, client: i32, text: &str) {
        self.botlib(|lib, imp| lib.ea_say_team(imp, client, text))
    }
    fn ea_command(&mut self, client: i32, command: &str) {
        self.botlib(|lib, imp| lib.ea_command(imp, client, command))
    }
    fn ea_action(&mut self, client: i32, action: i32) {
        self.botlib(|lib, _| lib.ea_action(client, action))
    }
    fn ea_gesture(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_gesture(client))
    }
    fn ea_talk(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_talk(client))
    }
    fn ea_attack(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_attack(client))
    }
    fn ea_use(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_use(client))
    }
    fn ea_respawn(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_respawn(client))
    }
    fn ea_crouch(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_crouch(client))
    }
    fn ea_move_up(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_move_up(client))
    }
    fn ea_move_down(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_move_down(client))
    }
    fn ea_move_forward(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_move_forward(client))
    }
    fn ea_move_back(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_move_back(client))
    }
    fn ea_move_left(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_move_left(client))
    }
    fn ea_move_right(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_move_right(client))
    }
    fn ea_select_weapon(&mut self, client: i32, weapon: i32) {
        self.botlib(|lib, _| lib.ea_select_weapon(client, weapon))
    }
    fn ea_jump(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_jump(client))
    }
    fn ea_delayed_jump(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_delayed_jump(client))
    }
    fn ea_move(&mut self, client: i32, dir: Vec3, speed: f32) {
        self.botlib(|lib, _| lib.ea_move(client, dir, speed))
    }
    fn ea_view(&mut self, client: i32, viewangles: Vec3) {
        self.botlib(|lib, _| lib.ea_view(client, viewangles))
    }
    fn ea_end_regular(&mut self, client: i32, thinktime: f32) {
        self.botlib(|lib, _| lib.ea_end_regular(client, thinktime))
    }
    fn ea_get_input(&mut self, client: i32, thinktime: f32) -> BotInput {
        self.botlib(|lib, _| lib.ea_get_input(client, thinktime))
    }
    fn ea_reset_input(&mut self, client: i32) {
        self.botlib(|lib, _| lib.ea_reset_input(client))
    }

    // characters

    fn bot_load_character(&mut self, charfile: &str, skill: f32) -> i32 {
        self.botlib(|lib, imp| lib.bot_load_character(imp, charfile, skill))
    }
    fn bot_free_character(&mut self, character: i32) {
        self.botlib(|lib, _| lib.bot_free_character(character))
    }
    fn characteristic_float(&mut self, character: i32, index: i32) -> f32 {
        self.botlib(|lib, _| lib.characteristic_float(character, index))
    }
    fn characteristic_bfloat(&mut self, character: i32, index: i32, min: f32, max: f32) -> f32 {
        self.botlib(|lib, _| lib.characteristic_bfloat(character, index, min, max))
    }
    fn characteristic_integer(&mut self, character: i32, index: i32) -> i32 {
        self.botlib(|lib, _| lib.characteristic_integer(character, index))
    }
    fn characteristic_binteger(&mut self, character: i32, index: i32, min: i32, max: i32) -> i32 {
        self.botlib(|lib, _| lib.characteristic_binteger(character, index, min, max))
    }
    fn characteristic_string(&mut self, character: i32, index: i32, size: usize) -> Option<String> {
        if size == 0 {
            return None;
        }
        self.botlib(|lib, _| lib.characteristic_string(character, index, size))
    }

    // chat

    fn bot_alloc_chat_state(&mut self) -> i32 {
        self.botlib(|lib, _| lib.bot_alloc_chat_state())
    }
    fn bot_free_chat_state(&mut self, handle: i32) {
        self.botlib(|lib, _| lib.bot_free_chat_state(handle))
    }
    fn bot_queue_console_message(&mut self, chatstate: i32, kind: i32, message: &str) {
        self.botlib(|lib, _| lib.bot_queue_console_message(chatstate, kind, message))
    }
    fn bot_remove_console_message(&mut self, chatstate: i32, handle: i32) {
        self.botlib(|lib, _| lib.bot_remove_console_message(chatstate, handle))
    }
    fn bot_next_console_message(&mut self, chatstate: i32) -> Option<BotConsoleMessage> {
        self.botlib(|lib, _| lib.bot_next_console_message(chatstate))
    }
    fn bot_num_console_messages(&mut self, chatstate: i32) -> i32 {
        self.botlib(|lib, _| lib.bot_num_console_messages(chatstate))
    }
    fn bot_initial_chat(&mut self, chatstate: i32, kind: &str, mcontext: u32, vars: &[Option<&str>]) {
        self.botlib(|lib, _| lib.bot_initial_chat(chatstate, kind, mcontext, vars))
    }
    fn bot_num_initial_chats(&mut self, chatstate: i32, kind: &str) -> i32 {
        self.botlib(|lib, _| lib.bot_num_initial_chats(chatstate, kind))
    }
    fn bot_reply_chat(
        &mut self,
        chatstate: i32,
        message: &str,
        mcontext: u32,
        vcontext: u32,
        vars: &[Option<&str>],
    ) -> bool {
        self.botlib(|lib, _| lib.bot_reply_chat(chatstate, message, mcontext, vcontext, vars))
    }
    fn bot_chat_length(&mut self, chatstate: i32) -> i32 {
        self.botlib(|lib, _| lib.bot_chat_length(chatstate))
    }
    fn bot_enter_chat(&mut self, chatstate: i32, client: i32, sendto: i32) {
        self.botlib(|lib, imp| lib.bot_enter_chat(imp, chatstate, client, sendto))
    }
    /// The pending message is taken even if the buffer is unusable.
    fn bot_get_chat_message(&mut self, chatstate: i32, size: usize) -> String {
        self.botlib(|lib, _| lib.bot_get_chat_message(chatstate, size))
    }
    fn string_contains(&mut self, s1: &str, s2: &str, casesensitive: bool) -> i32 {
        self.botlib(|lib, _| lib.string_contains(s1, s2, casesensitive))
    }
    fn bot_find_match(&mut self, text: &str, context: u32) -> (bool, BotMatch) {
        self.botlib(|lib, _| lib.bot_find_match(text, context))
    }
    fn bot_match_variable(&mut self, m: &BotMatch, variable: i32, size: usize) -> String {
        self.botlib(|lib, _| lib.bot_match_variable(m, variable, size))
    }
    fn unify_white_spaces(&mut self, text: &mut String) {
        self.botlib(|lib, _| lib.unify_white_spaces(text))
    }
    fn bot_replace_synonyms(&mut self, text: &mut String, context: u32) {
        self.botlib(|lib, _| lib.bot_replace_synonyms(text, context))
    }
    fn bot_load_chat_file(&mut self, chatstate: i32, chatfile: &str, chatname: &str) -> i32 {
        self.botlib(|lib, imp| lib.bot_load_chat_file(imp, chatstate, chatfile, chatname))
    }
    fn bot_set_chat_gender(&mut self, chatstate: i32, gender: i32) {
        self.botlib(|lib, _| lib.bot_set_chat_gender(chatstate, gender))
    }
    fn bot_set_chat_name(&mut self, chatstate: i32, name: &str, client: i32) {
        self.botlib(|lib, _| lib.bot_set_chat_name(chatstate, name, client))
    }

    // goals

    fn bot_reset_goal_state(&mut self, goalstate: i32) {
        self.botlib(|lib, _| lib.bot_reset_goal_state(goalstate))
    }
    fn bot_reset_avoid_goals(&mut self, goalstate: i32) {
        self.botlib(|lib, _| lib.bot_reset_avoid_goals(goalstate))
    }
    fn bot_remove_from_avoid_goals(&mut self, goalstate: i32, number: i32) {
        self.botlib(|lib, _| lib.bot_remove_from_avoid_goals(goalstate, number))
    }
    fn bot_push_goal(&mut self, goalstate: i32, goal: &BotGoal) {
        self.botlib(|lib, _| lib.bot_push_goal(goalstate, goal))
    }
    fn bot_pop_goal(&mut self, goalstate: i32) {
        self.botlib(|lib, _| lib.bot_pop_goal(goalstate))
    }
    fn bot_empty_goal_stack(&mut self, goalstate: i32) {
        self.botlib(|lib, _| lib.bot_empty_goal_stack(goalstate))
    }
    /// C writes the dump to the bot log.
    fn bot_dump_avoid_goals(&mut self, goalstate: i32) {
        self.botlib(|lib, _| {
            let s = lib.bot_dump_avoid_goals(goalstate);
            lib.log.write(&s);
        })
    }
    fn bot_dump_goal_stack(&mut self, goalstate: i32) {
        self.botlib(|lib, _| {
            let s = lib.bot_dump_goal_stack(goalstate);
            lib.log.write(&s);
        })
    }
    fn bot_goal_name(&mut self, number: i32, size: usize) -> Option<String> {
        if size == 0 {
            return None;
        }
        self.botlib(|lib, _| lib.goal.itemconfig.is_some().then(|| lib.bot_goal_name(number, size)))
    }
    fn bot_get_top_goal(&mut self, goalstate: i32) -> Option<BotGoal> {
        self.botlib(|lib, _| lib.bot_get_top_goal(goalstate))
    }
    fn bot_get_second_goal(&mut self, goalstate: i32) -> Option<BotGoal> {
        self.botlib(|lib, _| lib.bot_get_second_goal(goalstate))
    }
    fn bot_choose_ltg_item(&mut self, goalstate: i32, origin: Vec3, inventory: &[i32], travelflags: i32) -> bool {
        self.botlib(|lib, imp| lib.bot_choose_ltg_item(imp, goalstate, origin, inventory, travelflags))
    }
    fn bot_choose_nbg_item(
        &mut self,
        goalstate: i32,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
        ltg: Option<&BotGoal>,
        maxtime: f32,
    ) -> bool {
        self.botlib(|lib, imp| lib.bot_choose_nbg_item(imp, goalstate, origin, inventory, travelflags, ltg, maxtime))
    }
    fn bot_touching_goal(&mut self, origin: Vec3, goal: &BotGoal) -> bool {
        self.botlib(|lib, _| lib.bot_touching_goal(origin, goal))
    }
    fn bot_item_goal_in_vis_but_not_visible(&mut self, viewer: i32, eye: Vec3, viewangles: Vec3, goal: &BotGoal) -> bool {
        self.botlib(|lib, imp| lib.bot_item_goal_in_vis_but_not_visible(imp, viewer, eye, viewangles, goal))
    }
    fn bot_get_level_item_goal(&mut self, index: i32, classname: &str) -> Option<BotGoal> {
        self.botlib(|lib, _| lib.bot_get_level_item_goal(index, classname))
    }
    fn bot_get_next_camp_spot_goal(&mut self, num: i32) -> Option<(i32, BotGoal)> {
        self.botlib(|lib, _| lib.bot_get_next_camp_spot_goal(num))
    }
    fn bot_get_map_location_goal(&mut self, name: &str) -> Option<BotGoal> {
        self.botlib(|lib, _| lib.bot_get_map_location_goal(name))
    }
    fn bot_avoid_goal_time(&mut self, goalstate: i32, number: i32) -> f32 {
        self.botlib(|lib, _| lib.bot_avoid_goal_time(goalstate, number))
    }
    fn bot_set_avoid_goal_time(&mut self, goalstate: i32, number: i32, avoidtime: f32) {
        self.botlib(|lib, _| lib.bot_set_avoid_goal_time(goalstate, number, avoidtime))
    }
    fn bot_init_level_items(&mut self) {
        self.botlib(|lib, imp| lib.bot_init_level_items(imp))
    }
    fn bot_update_entity_items(&mut self) {
        self.botlib(|lib, imp| lib.bot_update_entity_items(imp))
    }
    fn bot_load_item_weights(&mut self, goalstate: i32, filename: &str) -> i32 {
        self.botlib(|lib, imp| lib.bot_load_item_weights(imp, goalstate, filename))
    }
    fn bot_free_item_weights(&mut self, goalstate: i32) {
        self.botlib(|lib, _| lib.bot_free_item_weights(goalstate))
    }
    fn bot_interbreed_goal_fuzzy_logic(&mut self, parent1: i32, parent2: i32, child: i32) {
        self.botlib(|lib, _| lib.bot_interbreed_goal_fuzzy_logic(parent1, parent2, child))
    }
    fn bot_save_goal_fuzzy_logic(&mut self, goalstate: i32, filename: &str) {
        self.botlib(|lib, _| lib.bot_save_goal_fuzzy_logic(goalstate, filename))
    }
    fn bot_mutate_goal_fuzzy_logic(&mut self, goalstate: i32, range: f32) {
        self.botlib(|lib, _| lib.bot_mutate_goal_fuzzy_logic(goalstate, range))
    }
    fn bot_alloc_goal_state(&mut self, client: i32) -> i32 {
        self.botlib(|lib, _| lib.bot_alloc_goal_state(client))
    }
    fn bot_free_goal_state(&mut self, handle: i32) {
        self.botlib(|lib, _| lib.bot_free_goal_state(handle))
    }

    // movement

    fn bot_reset_move_state(&mut self, movestate: i32) {
        self.botlib(|lib, _| lib.bot_reset_move_state(movestate))
    }
    fn bot_add_avoid_spot(&mut self, movestate: i32, origin: Vec3, radius: f32, kind: i32) {
        self.botlib(|lib, _| lib.bot_add_avoid_spot(movestate, origin, radius, kind))
    }
    fn bot_move_to_goal(&mut self, movestate: i32, goal: Option<&BotGoal>, travelflags: i32) -> BotMoveResult {
        self.botlib(|lib, imp| lib.bot_move_to_goal(imp, movestate, goal, travelflags))
    }
    fn bot_move_in_direction(&mut self, movestate: i32, dir: Vec3, speed: f32, kind: i32) -> bool {
        self.botlib(|lib, imp| lib.bot_move_in_direction(imp, movestate, dir, speed, kind))
    }
    fn bot_reset_avoid_reach(&mut self, movestate: i32) {
        self.botlib(|lib, _| lib.bot_reset_avoid_reach(movestate))
    }
    fn bot_reset_last_avoid_reach(&mut self, movestate: i32) {
        self.botlib(|lib, _| lib.bot_reset_last_avoid_reach(movestate))
    }
    fn bot_reachability_area(&mut self, origin: Vec3, testground: i32) -> i32 {
        self.botlib(|lib, imp| lib.bot_reachability_area(imp, origin, testground))
    }
    fn bot_movement_view_target(
        &mut self,
        movestate: i32,
        goal: Option<&BotGoal>,
        travelflags: i32,
        lookahead: f32,
    ) -> Option<Vec3> {
        self.botlib(|lib, _| lib.bot_movement_view_target(movestate, goal, travelflags, lookahead))
    }
    fn bot_predict_visible_position(
        &mut self,
        origin: Vec3,
        areanum: i32,
        goal: Option<&BotGoal>,
        travelflags: i32,
    ) -> Option<Vec3> {
        self.botlib(|lib, imp| lib.bot_predict_visible_position(imp, origin, areanum, goal, travelflags))
    }
    fn bot_alloc_move_state(&mut self) -> i32 {
        self.botlib(|lib, _| lib.bot_alloc_move_state())
    }
    fn bot_free_move_state(&mut self, handle: i32) {
        self.botlib(|lib, _| lib.bot_free_move_state(handle))
    }
    fn bot_init_move_state(&mut self, handle: i32, initmove: &BotInitMove) {
        self.botlib(|lib, _| lib.bot_init_move_state(handle, initmove))
    }

    // weapons

    fn bot_choose_best_fight_weapon(&mut self, weaponstate: i32, inventory: &[i32]) -> i32 {
        self.botlib(|lib, _| lib.bot_choose_best_fight_weapon(weaponstate, inventory))
    }
    fn bot_get_weapon_info(&mut self, weaponstate: i32, weapon: i32) -> Option<WeaponInfo> {
        self.botlib(|lib, _| lib.bot_get_weapon_info(weaponstate, weapon))
    }
    fn bot_load_weapon_weights(&mut self, weaponstate: i32, filename: &str) -> i32 {
        self.botlib(|lib, imp| lib.bot_load_weapon_weights(imp, weaponstate, filename))
    }
    fn bot_alloc_weapon_state(&mut self) -> i32 {
        self.botlib(|lib, _| lib.bot_alloc_weapon_state())
    }
    fn bot_free_weapon_state(&mut self, weaponstate: i32) {
        self.botlib(|lib, _| lib.bot_free_weapon_state(weaponstate))
    }
    fn bot_reset_weapon_state(&mut self, weaponstate: i32) {
        self.botlib(|lib, _| lib.bot_reset_weapon_state(weaponstate))
    }

    // genetic selection

    fn genetic_parents_and_child_selection(&mut self, ranks: &[f32]) -> Option<(i32, i32, i32)> {
        self.botlib(|lib, _| lib.bot_genetic_parents_and_child_selection(ranks))
    }

    // script parser

    fn pc_load_source(&mut self, filename: &str) -> i32 {
        self.botlib(|lib, imp| lib.sources.load_source(imp, filename))
    }
    fn pc_free_source(&mut self, handle: i32) -> bool {
        self.botlib(|lib, _| lib.sources.free_source(handle))
    }
    fn pc_read_token(&mut self, handle: i32) -> Option<PcToken> {
        self.botlib(|lib, imp| lib.sources.read_token_handle(imp, handle))
    }
    fn pc_source_file_and_line(&mut self, handle: i32) -> Option<(String, i32)> {
        self.botlib(|lib, _| lib.sources.source_file_and_line(handle))
    }
}
