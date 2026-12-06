//! Interface to the game module.
//!
//! Port of `code/server/sv_game.c` (and the client slot part of
//! `sv_bot.c`). The botlib system calls 300 and up are in
//! `botlib_aas.rs` (AAS, elementary actions) and `botlib_ai.rs` (AI).

use q3_common::common::{Common, real_time};
use q3_common::error::{ComError, Q3Result};
use q3_common::fs::{FsMode, FsOrigin};
use q3_shared::game::{SVF_BOT, SharedEntity, VmTrace, exports, imports::*};
use q3_shared::math::Vec3;
use q3_shared::parse::Parser;
use q3_shared::state::Trace;
use q3_shared::{ExecWhen, com_printf};
use q3_vm::{SyscallArgs, SystemCalls, Vm, traps};

use crate::{ClientState, Ctx, GameData, Server, ServerState, VmSlot};

const TRAP_MEMSET: i32 = 100;
const TRAP_MEMCPY: i32 = 101;
const TRAP_STRNCPY: i32 = 102;
const TRAP_SIN: i32 = 103;
const TRAP_COS: i32 = 104;
const TRAP_ATAN2: i32 = 105;
const TRAP_SQRT: i32 = 106;
const TRAP_MATRIXMULTIPLY: i32 = 107;
const TRAP_ANGLEVECTORS: i32 = 108;
const TRAP_PERPENDICULARVECTOR: i32 = 109;
const TRAP_FLOOR: i32 = 110;
const TRAP_CEIL: i32 = 111;

/// The system call handler for the game VM: the server and the engine core
/// (`SV_GameSystemCalls`).
struct GameSyscalls<'a> {
    sv: &'a mut Server,
    com: &'a mut Common,
}

impl SystemCalls for GameSyscalls<'_> {
    fn syscall(&mut self, vm: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
        let mut ctx = Ctx { sv: self.sv, com: self.com, vm: VmSlot::Nested(vm) };
        ctx.game_syscall(a)
    }
}

impl Ctx<'_> {
    /// `VM_Call( gvm, ... )`.
    pub(crate) fn call_game(&mut self, args: &[i32]) -> Q3Result<i32> {
        let Some(vm) = self.vm.get() else {
            q3_common::drop_error!("game module not loaded");
        };
        let mut handler = GameSyscalls { sv: &mut *self.sv, com: &mut *self.com };
        vm.call(&mut handler, args)
    }

    /// A VM pointer argument as a string.
    fn str_arg(&mut self, addr: i32) -> Q3Result<String> {
        self.vm()?.read_cstr(addr)
    }

    fn vec_arg(&mut self, addr: i32) -> Q3Result<Vec3> {
        if addr == 0 {
            return Ok(Vec3::ZERO); // allow NULL for 0,0,0
        }
        self.vm()?.read_vec3(addr)
    }

    fn write_trace(&mut self, addr: i32, t: &Trace) -> Q3Result<()> {
        self.vm()?.write_pod(addr, &VmTrace::from(t))
    }

    /// `SV_GameSystemCalls`.
    fn game_syscall(&mut self, a: &SyscallArgs) -> Q3Result<i32> {
        let i = |n: usize| a.int(n);
        Ok(match a.num() {
            G_PRINT => {
                com_printf!("{}", self.str_arg(i(1))?);
                0
            }
            G_ERROR => return Err(ComError::drop(self.str_arg(i(1))?)),
            G_MILLISECONDS => self.com.milliseconds(),
            G_CVAR_REGISTER => {
                let vm = self.vm.get().expect("nested call");
                traps::cvar_register(vm, &mut self.com.cvars, i(1), i(2), i(3), i(4))?;
                0
            }
            G_CVAR_UPDATE => {
                let vm = self.vm.get().expect("nested call");
                traps::cvar_update(vm, &self.com.cvars, i(1))?;
                0
            }
            G_CVAR_SET => {
                let (name, value) = (self.str_arg(i(1))?, self.str_arg(i(2))?);
                self.com.cvars.set(&name, &value);
                0
            }
            G_CVAR_VARIABLE_INTEGER_VALUE => {
                let name = self.str_arg(i(1))?;
                self.com.cvars.variable_integer(&name)
            }
            G_CVAR_VARIABLE_STRING_BUFFER => {
                let vm = self.vm.get().expect("nested call");
                traps::cvar_string_buffer(vm, &self.com.cvars, i(1), i(2), i(3))?;
                0
            }
            G_ARGC => self.com.args.argc() as i32,
            G_ARGV => {
                let s = self.com.args.argv(i(1).max(0) as usize).to_owned();
                self.vm()?.write_cstr(i(2), &s, i(3).max(0) as usize)?;
                0
            }
            G_SEND_CONSOLE_COMMAND => {
                let text = self.str_arg(i(2))?;
                match ExecWhen::from_i32(i(1)) {
                    // executing immediately could free the running VM
                    // (map changes), so EXEC_NOW runs next, like EXEC_INSERT
                    Some(ExecWhen::Now) | Some(ExecWhen::Insert) => self.com.cbuf.insert_text(&text),
                    Some(ExecWhen::Append) => self.com.cbuf.add_text(&text),
                    None => q3_common::drop_error!("Cbuf_ExecuteText: bad exec_when"),
                }
                0
            }
            G_FS_FOPEN_FILE => {
                let name = self.str_arg(i(1))?;
                let mode = FsMode::from_i32(i(3)).ok_or_else(|| ComError::drop("FSH_FOpenFile: bad mode"))?;
                let (h, len) = self.com.fs.fopen_by_mode(&name, mode)?;
                if i(2) != 0 {
                    self.vm()?.write_i32(i(2), h)?;
                }
                len
            }
            G_FS_READ => {
                let mut buf = vec![0u8; i(2).max(0) as usize];
                let n = self.com.fs.read(&mut buf, i(3))?;
                self.vm()?.write_bytes(i(1), &buf[..n])?;
                0
            }
            G_FS_WRITE => {
                let data = self.vm()?.slice(i(1), i(2).max(0) as usize)?.to_vec();
                self.com.fs.write(&data, i(3))?;
                0
            }
            G_FS_FCLOSE_FILE => {
                self.com.fs.fclose(i(1));
                0
            }
            G_FS_GETFILELIST => {
                let (path, ext) = (self.str_arg(i(1))?, self.str_arg(i(2))?);
                let (count, bytes) = self.com.fs.get_file_list(&path, &ext, i(4).max(0) as usize);
                self.vm()?.write_bytes(i(3), &bytes)?;
                count as i32
            }
            G_FS_SEEK => {
                let origin = FsOrigin::from_i32(i(3)).ok_or_else(|| ComError::drop("Bad origin in FS_Seek"))?;
                self.com.fs.seek(i(1), i(2) as i64, origin)?
            }
            G_LOCATE_GAME_DATA => {
                self.sv.sv.game_data = GameData {
                    gentities: i(1),
                    num_entities: i(2),
                    gentity_size: i(3),
                    game_clients: i(4),
                    game_client_size: i(5),
                };
                0
            }
            G_DROP_CLIENT => {
                let reason = self.str_arg(i(2))?;
                let n = i(1);
                if n >= 0 && (n as usize) < self.sv.maxclients() {
                    self.drop_client(n as usize, &reason)?;
                }
                0
            }
            G_SEND_SERVER_COMMAND => {
                let text = self.str_arg(i(2))?;
                let n = i(1);
                if n == -1 {
                    self.sv.send_server_command(None, &text);
                } else if n >= 0 && (n as usize) < self.sv.maxclients() {
                    self.sv.send_server_command(Some(n as usize), &text);
                }
                0
            }
            G_LINKENTITY => {
                self.link_entity(i(1))?;
                0
            }
            G_UNLINKENTITY => {
                self.unlink_entity(i(1))?;
                0
            }
            G_ENTITIES_IN_BOX => {
                let (mins, maxs) = (self.vec_arg(i(1))?, self.vec_arg(i(2))?);
                let list = self.area_entities(mins, maxs, i(4).max(0) as usize)?;
                let vm = self.vm()?;
                for (k, &e) in list.iter().enumerate() {
                    vm.write_i32(i(3) + 4 * k as i32, e)?;
                }
                list.len() as i32
            }
            G_ENTITY_CONTACT | G_ENTITY_CONTACTCAPSULE => {
                let (mins, maxs) = (self.vec_arg(i(1))?, self.vec_arg(i(2))?);
                let ent = self.read_entity(i(3))?;
                self.entity_contact(mins, maxs, &ent, a.num() == G_ENTITY_CONTACTCAPSULE)? as i32
            }
            G_TRACE | G_TRACECAPSULE => {
                let (start, mins, maxs, end) = (self.vec_arg(i(2))?, self.vec_arg(i(3))?, self.vec_arg(i(4))?, self.vec_arg(i(5))?);
                let t = self.trace(start, mins, maxs, end, i(6), i(7), a.num() == G_TRACECAPSULE)?;
                self.write_trace(i(1), &t)?;
                0
            }
            G_POINT_CONTENTS => {
                let p = self.vec_arg(i(1))?;
                self.point_contents(p, i(2))?
            }
            G_SET_BRUSH_MODEL => {
                let name = self.str_arg(i(2))?;
                self.set_brush_model(i(1), &name)?;
                0
            }
            G_IN_PVS => {
                let (p1, p2) = (self.vec_arg(i(1))?, self.vec_arg(i(2))?);
                self.in_pvs(p1, p2, true)? as i32
            }
            G_IN_PVS_IGNORE_PORTALS => {
                let (p1, p2) = (self.vec_arg(i(1))?, self.vec_arg(i(2))?);
                self.in_pvs(p1, p2, false)? as i32
            }
            G_SET_CONFIGSTRING => {
                let val = self.str_arg(i(2))?;
                self.set_configstring(i(1), &val)?;
                0
            }
            G_GET_CONFIGSTRING => {
                let s = self.sv.get_configstring(i(1), i(3))?;
                self.vm()?.write_cstr(i(2), &s, i(3) as usize)?;
                0
            }
            G_SET_USERINFO => {
                let val = self.str_arg(i(2))?;
                self.sv.set_userinfo(i(1), &val)?;
                0
            }
            G_GET_USERINFO => {
                let s = self.sv.get_userinfo(i(1), i(3))?;
                self.vm()?.write_cstr(i(2), &s, i(3) as usize)?;
                0
            }
            G_GET_SERVERINFO => {
                if i(2) < 1 {
                    q3_common::drop_error!("SV_GetServerinfo: bufferSize == {}", i(2));
                }
                let s = self.com.cvars.info_string(q3_common::cvar::flags::SERVERINFO);
                self.vm()?.write_cstr(i(1), &s, i(2) as usize)?;
                0
            }
            G_ADJUST_AREA_PORTAL_STATE => {
                let ent = self.read_entity(i(1))?;
                let n = ent.s.number;
                if !(0..q3_shared::MAX_GENTITIES as i32).contains(&n) {
                    q3_common::drop_error!("SV_SvEntityForGentity: bad gEnt");
                }
                let sv_ent = self.sv.sv.sv_entities[n as usize];
                if sv_ent.areanum2 != -1 {
                    self.com.cm.adjust_area_portal_state(sv_ent.areanum, sv_ent.areanum2, i(2) != 0)?;
                }
                0
            }
            G_AREAS_CONNECTED => self.com.cm.areas_connected(i(1), i(2))? as i32,
            G_BOT_ALLOCATE_CLIENT => self.bot_allocate_client()?,
            G_BOT_FREE_CLIENT => {
                self.bot_free_client(i(1))?;
                0
            }
            G_GET_USERCMD => {
                let n = i(1);
                if n < 0 || n as usize >= self.sv.maxclients() {
                    q3_common::drop_error!("SV_GetUsercmd: bad clientNum:{n}");
                }
                let cmd = self.sv.clients[n as usize].last_usercmd;
                self.vm()?.write_pod(i(2), &cmd)?;
                0
            }
            G_GET_ENTITY_TOKEN => {
                let (token, more) = self.next_entity_token();
                self.vm()?.write_cstr(i(1), &token, i(2).max(0) as usize)?;
                more as i32
            }
            G_DEBUG_POLYGON_CREATE => 0,
            G_DEBUG_POLYGON_DELETE => 0,
            G_REAL_TIME => {
                let (fields, secs) = real_time();
                if i(1) != 0 {
                    let vm = self.vm()?;
                    for (k, f) in fields.iter().enumerate() {
                        vm.write_i32(i(1) + 4 * k as i32, *f)?;
                    }
                }
                secs as i32
            }
            G_SNAPVECTOR => {
                // Sys_SnapVector: rint() on each component
                let vm = self.vm()?;
                let v = vm.read_vec3(i(1))?;
                vm.write_vec3(i(1), Vec3::new(v[0].round_ties_even(), v[1].round_ties_even(), v[2].round_ties_even()))?;
                0
            }

            // botlib (`botlib_export`)
            BOTLIB_SETUP => self.bot_lib_setup()?,
            BOTLIB_SHUTDOWN => self.bot_lib_shutdown()?,
            BOTLIB_LIBVAR_SET => {
                let (name, value) = (self.str_arg(i(1))?, self.str_arg(i(2))?);
                self.with_botlib(|lib, _| lib.lib_var_set(&name, &value))?
            }
            BOTLIB_LIBVAR_GET => {
                let (name, buf, size) = (self.str_arg(i(1))?, i(2), i(3));
                if size > 0 {
                    let value = self.with_botlib(|lib, _| lib.lib_var_get(&name, size as usize))?;
                    self.vm()?.write_cstr(buf, &value, size as usize)?;
                }
                0
            }
            BOTLIB_PC_ADD_GLOBAL_DEFINE => {
                let s = self.str_arg(i(1))?;
                q3_botlib::precomp::add_global_define(&s) as i32
            }
            BOTLIB_PC_LOAD_SOURCE => {
                let name = self.str_arg(i(1))?;
                self.with_botlib(|lib, imp| lib.sources.load_source(imp, &name))?
            }
            BOTLIB_PC_FREE_SOURCE => self.with_botlib(|lib, _| lib.sources.free_source(i(1)) as i32)?,
            BOTLIB_PC_READ_TOKEN => {
                let token = self.with_botlib(|lib, imp| lib.sources.read_token_handle(imp, i(1)))?;
                let ok = token.is_some();
                self.vm()?.write_pod(i(2), &token.unwrap_or_default())?;
                ok as i32
            }
            BOTLIB_PC_SOURCE_FILE_AND_LINE => {
                match self.with_botlib(|lib, _| lib.sources.source_file_and_line(i(1)))? {
                    Some((file, line)) => {
                        // C: strcpy into a MAX_QPATH buffer
                        self.vm()?.write_cstr(i(2), &file, q3_shared::MAX_QPATH)?;
                        self.vm()?.write_pod(i(3), &line)?;
                        1
                    }
                    None => 0,
                }
            }
            BOTLIB_START_FRAME => {
                let time = a.float(1);
                self.with_botlib(|lib, imp| lib.lib_start_frame(imp, time))?
            }
            BOTLIB_LOAD_MAP => {
                let name = if i(1) == 0 { None } else { Some(self.str_arg(i(1))?) };
                self.with_botlib(|lib, imp| lib.lib_load_map(imp, name.as_deref()))?
            }
            BOTLIB_UPDATENTITY => {
                let state: Option<q3_botlib::aas::entity::BotEntityState> =
                    if i(2) == 0 { None } else { Some(self.vm()?.read_pod(i(2))?) };
                self.with_botlib(|lib, imp| lib.lib_update_entity(imp, i(1), state.as_ref()))?
            }
            // `BotExportTest`: a developer hook that does nothing in 1.32
            BOTLIB_TEST => 0,
            BOTLIB_USER_COMMAND => {
                let n = i(1);
                if n >= 0 && (n as usize) < self.sv.maxclients() {
                    let cmd = self.vm()?.read_pod(i(2))?;
                    self.client_think(n as usize, &cmd)?;
                }
                0
            }
            BOTLIB_GET_SNAPSHOT_ENTITY => {
                let n = i(1);
                if n < 0 || n as usize >= self.sv.maxclients() {
                    -1
                } else {
                    self.bot_get_snapshot_entity(n as usize, i(2))
                }
            }
            BOTLIB_GET_CONSOLE_MESSAGE => {
                let (n, buf, size) = (i(1), i(2), i(3));
                if n < 0 || n as usize >= self.sv.maxclients() || size < 1 {
                    0
                } else if let Some(msg) = self.bot_get_console_message(n as usize, size as usize) {
                    self.vm()?.write_cstr(buf, &msg, size as usize)?;
                    1
                } else {
                    0
                }
            }
            n if (300..500).contains(&n) || n == BOTLIB_AAS_ALTERNATIVE_ROUTE_GOAL || n == BOTLIB_AAS_PREDICT_ROUTE || n == BOTLIB_AAS_POINT_REACHABILITY_AREA_INDEX => {
                self.botlib_aas_ea_syscall(a)?
            }
            n if (500..575).contains(&n) => self.botlib_ai_syscall(a)?,

            TRAP_MEMSET => {
                traps::memset(self.vm()?, i(1), i(2), i(3))?;
                0
            }
            TRAP_MEMCPY => {
                traps::memcpy(self.vm()?, i(1), i(2), i(3))?;
                0
            }
            TRAP_STRNCPY => traps::strncpy(self.vm()?, i(1), i(2), i(3))?,
            TRAP_SIN => traps::sin(a.float(1)),
            TRAP_COS => traps::cos(a.float(1)),
            TRAP_ATAN2 => traps::atan2(a.float(1), a.float(2)),
            TRAP_SQRT => traps::sqrt(a.float(1)),
            TRAP_MATRIXMULTIPLY => {
                traps::matrix_multiply_trap(self.vm()?, i(1), i(2), i(3))?;
                0
            }
            TRAP_ANGLEVECTORS => {
                traps::angle_vectors_trap(self.vm()?, i(1), i(2), i(3), i(4))?;
                0
            }
            TRAP_PERPENDICULARVECTOR => {
                traps::perpendicular_vector_trap(self.vm()?, i(1), i(2))?;
                0
            }
            TRAP_FLOOR => traps::floor(a.float(1)),
            TRAP_CEIL => traps::ceil(a.float(1)),
            n => q3_common::drop_error!("Bad game system trap: {n}"),
        })
    }

    /// `G_GET_ENTITY_TOKEN`: the next token of the map's entity string, and
    /// whether parsing should continue.
    fn next_entity_token(&mut self) -> (String, bool) {
        let Some(pos) = self.sv.sv.entity_parse_point else {
            return (String::new(), false);
        };
        let text = self.com.cm.entity_string();
        let rest = text.get(pos..).unwrap_or("");
        let mut p = Parser::new("entities", rest);
        let token = p.parse().to_owned();
        self.sv.sv.entity_parse_point = p.position().map(|n| pos + n);
        let more = self.sv.sv.entity_parse_point.is_some() || !token.is_empty();
        (token, more)
    }

    /// `SV_SetBrushModel`: sets mins and maxs for inline bmodels.
    fn set_brush_model(&mut self, addr: i32, name: &str) -> Q3Result<()> {
        let Some(num) = name.strip_prefix('*') else {
            q3_common::drop_error!("SV_SetBrushModel: {name} isn't a brush model");
        };
        let mut ent: SharedEntity = self.read_entity(addr)?;
        ent.s.modelindex = q3_shared::strings::atoi(num);
        let h = self.com.cm.inline_model(ent.s.modelindex)?;
        let (mins, maxs) = self.com.cm.model_bounds(h)?;
        ent.r.mins = mins;
        ent.r.maxs = maxs;
        ent.r.bmodel = 1;
        ent.r.contents = -1; // we don't know exactly what is in the brushes
        self.write_entity(addr, &ent)?;
        self.link_entity(addr) // FIXME: remove
    }

    /// `SV_inPVS` (`portals` true) / `SV_inPVSIgnorePortals`: also checks
    /// portal areas so that doors block sight.
    pub(crate) fn in_pvs(&mut self, p1: Vec3, p2: Vec3, portals: bool) -> Q3Result<bool> {
        let cm = &self.com.cm;
        let leafnum = cm.point_leafnum(p1);
        let cluster = cm.leaf_cluster(leafnum)?;
        let area1 = cm.leaf_area(leafnum)?;
        let mask = cm.cluster_pvs(cluster);

        let leafnum = cm.point_leafnum(p2);
        let cluster = cm.leaf_cluster(leafnum)?;
        let area2 = cm.leaf_area(leafnum)?;
        if cluster >= 0 && mask.get((cluster >> 3) as usize).is_some_and(|b| b & (1 << (cluster & 7)) == 0) {
            return Ok(false);
        }
        if portals && !cm.areas_connected(area1, area2)? {
            return Ok(false); // a door blocks sight
        }
        Ok(true)
    }

    /// `SV_EntityContact`.
    fn entity_contact(&mut self, mins: Vec3, maxs: Vec3, ent: &SharedEntity, capsule: bool) -> Q3Result<bool> {
        // check for exact collision
        let origin = ent.r.current_origin;
        let angles = ent.r.current_angles;
        let h = if ent.r.bmodel != 0 {
            self.com.cm.inline_model(ent.s.modelindex)?
        } else {
            let cap = ent.r.sv_flags & q3_shared::game::SVF_CAPSULE != 0;
            self.com.cm.temp_box_model(ent.r.mins, ent.r.maxs, cap)
        };
        let t = self.com.cm.transformed_box_trace(Vec3::ZERO, Vec3::ZERO, mins, maxs, h, -1, origin, angles, capsule)?;
        Ok(t.startsolid)
    }

    /// `SV_BotAllocateClient`.
    fn bot_allocate_client(&mut self) -> Q3Result<i32> {
        // find a client slot
        let Some(i) = self.sv.clients.iter().position(|c| c.state == ClientState::Free) else {
            return Ok(-1);
        };
        let addr = self.sv.sv.game_data.entity_addr(i as i32);
        let time = self.sv.time;
        let cl = &mut self.sv.clients[i];
        cl.gentity = Some(i as i32);
        cl.state = ClientState::Active;
        cl.last_packet_time = time;
        cl.netchan.remote_address.kind = q3_common::net::NetAdrType::Bot;
        cl.rate = 16384;
        let vm = self.vm()?;
        vm.write_i32(addr + std::mem::offset_of!(q3_shared::state::EntityState, number) as i32, i as i32)?;
        Ok(i as i32)
    }

    /// `SV_BotFreeClient`.
    fn bot_free_client(&mut self, n: i32) -> Q3Result<()> {
        if n < 0 || n as usize >= self.sv.maxclients() {
            q3_common::drop_error!("SV_BotFreeClient: bad clientNum: {n}");
        }
        let cl = &mut self.sv.clients[n as usize];
        cl.state = ClientState::Free;
        cl.name.clear();
        if let Some(g) = cl.gentity {
            let addr = self.sv.sv.game_data.entity_addr(g);
            let mut ent = self.read_entity(addr)?;
            ent.r.sv_flags &= !SVF_BOT;
            self.write_entity(addr, &ent)?;
        }
        Ok(())
    }

    /// `SV_ShutdownGameProgs`: called every time a map changes.
    pub(crate) fn shutdown_game_progs(&mut self) -> Q3Result<()> {
        if self.vm.get().is_none() {
            return Ok(());
        }
        let r = self.call_game(&[exports::GAME_SHUTDOWN, 0]);
        if let VmSlot::Top(slot) = &mut self.vm {
            **slot = None;
        }
        r.map(|_| ())
    }

    /// `SV_InitGameVM`: called for both a full init and a restart.
    fn init_game_vm(&mut self, restart: bool) -> Q3Result<()> {
        // start the entity parsing at the beginning
        self.sv.sv.entity_parse_point = Some(0);
        // clear all gentity pointers that might still be set from a
        // previous level
        for cl in &mut self.sv.clients {
            cl.gentity = None;
        }
        // use the current msec count for a random seed
        let (time, seed) = (self.sv.time, self.com.milliseconds());
        self.call_game(&[exports::GAME_INIT, time, seed, restart as i32])?;
        Ok(())
    }

    /// `SV_RestartGameProgs`: called on a map_restart, but not on a normal
    /// map change.
    pub(crate) fn restart_game_progs(&mut self) -> Q3Result<()> {
        if self.vm.get().is_none() {
            return Ok(());
        }
        self.call_game(&[exports::GAME_SHUTDOWN, 1])?;
        // do a restart instead of a free
        self.vm()?.restart();
        self.init_game_vm(true)
    }

    /// `SV_InitGameProgs`: called on a normal map change, not on a
    /// map_restart.
    pub(crate) fn init_game_progs(&mut self) -> Q3Result<()> {
        self.com.cvars.get("bot_enable", "1", q3_common::cvar::flags::LATCH);
        self.sv.bot_enable = self.com.cvars.variable_integer("bot_enable") != 0;
        // load the bytecode
        let Some(image) = self.com.fs.read_file("vm/qagame.qvm") else {
            q3_common::fatal_error!("VM_Create on game failed");
        };
        let vm = Vm::load("qagame", &image)?;
        match &mut self.vm {
            VmSlot::Top(slot) => **slot = Some(vm),
            VmSlot::Nested(_) => q3_common::drop_error!("SV_InitGameProgs: called from inside the game"),
        }
        self.init_game_vm(false)
    }

    /// `SV_GameCommand`: see if the current console command is claimed by
    /// the game.
    pub fn game_command(&mut self) -> Q3Result<bool> {
        if self.sv.sv.state != ServerState::Game {
            return Ok(false);
        }
        Ok(self.call_game(&[exports::GAME_CONSOLE_COMMAND])? != 0)
    }
}
