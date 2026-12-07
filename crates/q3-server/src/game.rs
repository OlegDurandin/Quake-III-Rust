//! Interface to the game module.
//!
//! Port of `code/server/sv_game.c` (and the client slot part of
//! `sv_bot.c`). The game module is the QVM or a native
//! [`q3_game::GameExport`] (see the crate docs); the `game_*` functions here
//! are the one way server code calls it, whatever the backend.
//!
//! The QVM system call handler (`SV_GameSystemCalls`) only marshals VM
//! memory: it reads the arguments, calls the shared implementation (the
//! `Ctx` functions below and in `world.rs`, or [`q3_game::GameImport`] on
//! the server, `game_import.rs`) and writes the results back. The botlib
//! system calls 200 and up are in `botlib_aas.rs` (AAS, elementary actions)
//! and `botlib_ai.rs` (AI).

use q3_common::cmd::CmdArgs;
use q3_common::common::{Common, real_time};
use q3_common::error::{ComError, Q3Result};
use q3_common::fs::{FsMode, FsOrigin};
use q3_game::{GameExport, GameImport};
use q3_shared::game::{SVF_BOT, SharedEntity, VmTrace, exports, imports::*};
use q3_shared::math::Vec3;
use q3_shared::parse::Parser;
use q3_shared::state::{Trace, UserCmd};
use q3_shared::{ExecWhen, com_printf};
use q3_vm::{SyscallArgs, SystemCalls, Vm, traps};

use crate::game_import::ServerGameImport;
use crate::{ClientState, Ctx, GameData, GameModule, NativeGameData, Server, ServerState, VmSlot};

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

/// A game call made while a native game module was running one of its
/// exports (it can't be re-entered); run when the export returns, in order.
#[derive(Debug, Clone)]
pub(crate) enum DeferredCall {
    /// The whole `SV_DropClient` (`trap_DropClient`, a bot's `disconnect`).
    DropClient(usize, String),
    ClientBegin(usize),
    ClientUserinfoChanged(usize),
    ClientDisconnect(usize),
    /// `GAME_CLIENT_COMMAND` with the command's arguments.
    ClientCommand(usize, CmdArgs),
    /// `GAME_CLIENT_THINK` (`trap_BotUserCommand`); skipped if the client
    /// is no longer active by then.
    ClientThink(usize),
}

/// Which game backend a call goes to.
enum Backend {
    None,
    Qvm,
    Native,
    /// A native export is running: calls are deferred.
    NativeRunning,
}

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
    /// `VM_Call( gvm, ... )` on the QVM.
    pub(crate) fn call_game(&mut self, args: &[i32]) -> Q3Result<i32> {
        let Some(vm) = self.vm.get() else {
            q3_common::drop_error!("game module not loaded");
        };
        let mut handler = GameSyscalls { sv: &mut *self.sv, com: &mut *self.com };
        vm.call(&mut handler, args)
    }

    fn backend(&self) -> Backend {
        match &self.vm {
            VmSlot::Top(None) => Backend::None,
            VmSlot::Top(Some(GameModule::Qvm(_))) | VmSlot::Nested(_) => Backend::Qvm,
            VmSlot::Top(Some(GameModule::Native(_))) => Backend::Native,
            VmSlot::NativeRunning => Backend::NativeRunning,
        }
    }

    /// True if a game module is loaded.
    pub(crate) fn game_loaded(&self) -> bool {
        self.vm.loaded()
    }

    /// Calls the native game: takes it out of its slot, runs `f` with the
    /// server as import, puts it back, then runs the calls deferred
    /// meanwhile. An error recorded by the import wins over the export's
    /// own result (C would have aborted at the system call).
    fn call_native<R>(
        &mut self,
        f: impl FnOnce(&mut dyn GameExport, &mut dyn GameImport) -> Q3Result<R>,
    ) -> Q3Result<R> {
        let mut game = match &mut self.vm {
            VmSlot::Top(slot) if matches!(slot, Some(GameModule::Native(_))) => match slot.take() {
                Some(GameModule::Native(g)) => g,
                _ => unreachable!(),
            },
            _ => q3_common::drop_error!("native game module not callable here"),
        };
        let r = {
            let mut ctx = Ctx { sv: &mut *self.sv, com: &mut *self.com, vm: VmSlot::NativeRunning };
            let mut imp = ServerGameImport::new(&mut ctx);
            let r = f(game.as_mut(), &mut imp);
            match imp.error.take() {
                Some(e) => Err(e),
                None => r,
            }
        };
        if let VmSlot::Top(slot) = &mut self.vm {
            **slot = Some(GameModule::Native(game));
        }
        if r.is_err() {
            self.sv.deferred_game_calls.clear();
            return r;
        }
        self.run_deferred_game_calls()?;
        r
    }

    /// Queues a call for after the running native export.
    fn defer(&mut self, call: DeferredCall) -> Q3Result<()> {
        self.sv.deferred_game_calls.push_back(call);
        Ok(())
    }

    /// Runs the deferred game calls, in order (they may defer more).
    fn run_deferred_game_calls(&mut self) -> Q3Result<()> {
        while let Some(call) = self.sv.deferred_game_calls.pop_front() {
            match call {
                DeferredCall::DropClient(ci, reason) => self.drop_client(ci, &reason)?,
                DeferredCall::ClientBegin(ci) => self.game_client_begin(ci)?,
                DeferredCall::ClientUserinfoChanged(ci) => self.game_client_userinfo_changed(ci)?,
                DeferredCall::ClientDisconnect(ci) => self.game_client_disconnect(ci)?,
                DeferredCall::ClientCommand(ci, args) => {
                    self.com.args = args;
                    self.game_client_command(ci)?;
                }
                DeferredCall::ClientThink(ci) => {
                    if self.sv.clients[ci].state == ClientState::Active {
                        self.game_client_think(ci)?;
                    }
                }
            }
        }
        Ok(())
    }

    // ----------------------------------------------------------------
    // the game exports (vmMain), whatever the backend
    // ----------------------------------------------------------------

    /// `GAME_INIT`.
    fn game_init(&mut self, level_time: i32, random_seed: i32, restart: bool) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_INIT, level_time, random_seed, restart as i32]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.init(imp, level_time, random_seed, restart)),
            _ => q3_common::drop_error!("GAME_INIT: game module not callable"),
        }
    }

    /// `GAME_SHUTDOWN`.
    fn game_shutdown(&mut self, restart: bool) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_SHUTDOWN, restart as i32]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.shutdown(imp, restart)),
            _ => q3_common::drop_error!("GAME_SHUTDOWN: game module not callable"),
        }
    }

    /// `GAME_CLIENT_CONNECT`: `Some(reason)` if the game denies the client.
    pub(crate) fn game_client_connect(&mut self, ci: usize, first_time: bool, is_bot: bool) -> Q3Result<Option<String>> {
        match self.backend() {
            Backend::Qvm => {
                let denied = self.call_game(&[exports::GAME_CLIENT_CONNECT, ci as i32, first_time as i32, is_bot as i32])?;
                if denied == 0 { Ok(None) } else { self.vm()?.read_cstr(denied).map(Some) }
            }
            Backend::Native => self.call_native(|g, imp| g.client_connect(imp, ci, first_time, is_bot)),
            _ => q3_common::drop_error!("GAME_CLIENT_CONNECT: game module not callable"),
        }
    }

    /// `GAME_CLIENT_BEGIN`.
    pub(crate) fn game_client_begin(&mut self, ci: usize) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_CLIENT_BEGIN, ci as i32]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.client_begin(imp, ci)),
            Backend::NativeRunning => self.defer(DeferredCall::ClientBegin(ci)),
            Backend::None => q3_common::drop_error!("game module not loaded"),
        }
    }

    /// `GAME_CLIENT_USERINFO_CHANGED`.
    pub(crate) fn game_client_userinfo_changed(&mut self, ci: usize) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_CLIENT_USERINFO_CHANGED, ci as i32]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.client_userinfo_changed(imp, ci)),
            Backend::NativeRunning => self.defer(DeferredCall::ClientUserinfoChanged(ci)),
            Backend::None => q3_common::drop_error!("game module not loaded"),
        }
    }

    /// `GAME_CLIENT_DISCONNECT`.
    pub(crate) fn game_client_disconnect(&mut self, ci: usize) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_CLIENT_DISCONNECT, ci as i32]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.client_disconnect(imp, ci)),
            Backend::NativeRunning => self.defer(DeferredCall::ClientDisconnect(ci)),
            Backend::None => q3_common::drop_error!("game module not loaded"),
        }
    }

    /// `GAME_CLIENT_COMMAND`: the command is the current `com.args`.
    pub(crate) fn game_client_command(&mut self, ci: usize) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_CLIENT_COMMAND, ci as i32]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.client_command(imp, ci)),
            Backend::NativeRunning => {
                let args = self.com.args.clone();
                self.defer(DeferredCall::ClientCommand(ci, args))
            }
            Backend::None => q3_common::drop_error!("game module not loaded"),
        }
    }

    /// `GAME_CLIENT_THINK`.
    pub(crate) fn game_client_think(&mut self, ci: usize) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_CLIENT_THINK, ci as i32]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.client_think(imp, ci)),
            Backend::NativeRunning => self.defer(DeferredCall::ClientThink(ci)),
            Backend::None => q3_common::drop_error!("game module not loaded"),
        }
    }

    /// `GAME_RUN_FRAME`.
    pub(crate) fn game_run_frame(&mut self, level_time: i32) -> Q3Result<()> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::GAME_RUN_FRAME, level_time]).map(|_| ()),
            Backend::Native => self.call_native(|g, imp| g.run_frame(imp, level_time)),
            _ => q3_common::drop_error!("GAME_RUN_FRAME: game module not callable"),
        }
    }

    /// `GAME_CONSOLE_COMMAND`: the command is the current `com.args`.
    fn game_console_command(&mut self) -> Q3Result<bool> {
        match self.backend() {
            Backend::Qvm => Ok(self.call_game(&[exports::GAME_CONSOLE_COMMAND])? != 0),
            Backend::Native => self.call_native(|g, imp| g.console_command(imp)),
            _ => q3_common::drop_error!("GAME_CONSOLE_COMMAND: game module not callable"),
        }
    }

    /// `BOTAI_START_FRAME`.
    pub(crate) fn game_bot_start_frame(&mut self, time: i32) -> Q3Result<i32> {
        match self.backend() {
            Backend::Qvm => self.call_game(&[exports::BOTAI_START_FRAME, time]),
            Backend::Native => self.call_native(|g, imp| g.botai_start_frame(imp, time)),
            _ => q3_common::drop_error!("BOTAI_START_FRAME: game module not callable"),
        }
    }

    // ----------------------------------------------------------------
    // QVM system calls
    // ----------------------------------------------------------------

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

    /// `SV_GameSystemCalls`: marshals the VM arguments for the shared
    /// implementation.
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
                let Some(when) = ExecWhen::from_i32(i(1)) else {
                    q3_common::drop_error!("Cbuf_ExecuteText: bad exec_when");
                };
                self.send_console_command(when, &text);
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
                    native: None,
                };
                0
            }
            G_DROP_CLIENT => {
                let reason = self.str_arg(i(2))?;
                if let Ok(n) = usize::try_from(i(1)) {
                    self.import(|imp| imp.drop_client(n, &reason))?;
                }
                0
            }
            G_SEND_SERVER_COMMAND => {
                let text = self.str_arg(i(2))?;
                match i(1) {
                    -1 => self.import(|imp| imp.send_server_command(None, &text))?,
                    n if n >= 0 => self.import(|imp| imp.send_server_command(Some(n as usize), &text))?,
                    _ => {}
                }
                0
            }
            G_LINKENTITY => {
                let idx = self.vm_entity_index(i(1))?;
                self.link_entity(idx)?;
                0
            }
            G_UNLINKENTITY => {
                let idx = self.vm_entity_index(i(1))?;
                self.unlink_entity(idx)?;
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
                let idx = self.vm_entity_index(i(3))?;
                let ent = self.gentity(idx)?;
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
                let idx = self.vm_entity_index(i(1))?;
                self.set_brush_model(idx, &name)?;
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
                let s = self.import(|imp| imp.get_serverinfo())?;
                self.vm()?.write_cstr(i(1), &s, i(2) as usize)?;
                0
            }
            G_ADJUST_AREA_PORTAL_STATE => {
                let idx = self.vm_entity_index(i(1))?;
                self.adjust_area_portal_state(idx, i(2) != 0)?;
                0
            }
            G_AREAS_CONNECTED => self.com.cm.areas_connected(i(1), i(2))? as i32,
            G_BOT_ALLOCATE_CLIENT => self.bot_allocate_client()?,
            G_BOT_FREE_CLIENT => {
                self.bot_free_client(i(1))?;
                0
            }
            G_GET_USERCMD => {
                let cmd = self.get_usercmd(i(1))?;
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
                let mut v = self.vm()?.read_vec3(i(1))?;
                self.import(|imp| imp.snap_vector(&mut v))?;
                self.vm()?.write_vec3(i(1), v)?;
                0
            }

            // botlib (`botlib_export`)
            BOTLIB_SETUP => self.bot_lib_setup()?,
            BOTLIB_SHUTDOWN => self.bot_lib_shutdown()?,
            BOTLIB_LIBVAR_SET => {
                let (name, value) = (self.str_arg(i(1))?, self.str_arg(i(2))?);
                self.import(|imp| imp.bot_lib_var_set(&name, &value))?
            }
            BOTLIB_LIBVAR_GET => {
                let (name, buf, size) = (self.str_arg(i(1))?, i(2), i(3));
                if size > 0 {
                    let value = self.import(|imp| imp.bot_lib_var_get(&name, size as usize))?;
                    self.vm()?.write_cstr(buf, &value, size as usize)?;
                }
                0
            }
            BOTLIB_PC_ADD_GLOBAL_DEFINE => {
                let s = self.str_arg(i(1))?;
                self.import(|imp| imp.bot_lib_define(&s))?
            }
            BOTLIB_PC_LOAD_SOURCE => {
                let name = self.str_arg(i(1))?;
                self.import(|imp| imp.pc_load_source(&name))?
            }
            BOTLIB_PC_FREE_SOURCE => self.import(|imp| imp.pc_free_source(i(1)))? as i32,
            BOTLIB_PC_READ_TOKEN => {
                let token = self.import(|imp| imp.pc_read_token(i(1)))?;
                let ok = token.is_some();
                self.vm()?.write_pod(i(2), &token.unwrap_or_default())?;
                ok as i32
            }
            BOTLIB_PC_SOURCE_FILE_AND_LINE => match self.import(|imp| imp.pc_source_file_and_line(i(1)))? {
                Some((file, line)) => {
                    // C: strcpy into a MAX_QPATH buffer
                    self.vm()?.write_cstr(i(2), &file, q3_shared::MAX_QPATH)?;
                    self.vm()?.write_pod(i(3), &line)?;
                    1
                }
                None => 0,
            },
            BOTLIB_START_FRAME => {
                let time = a.float(1);
                self.import(|imp| imp.bot_lib_start_frame(time))?
            }
            BOTLIB_LOAD_MAP => {
                let name = if i(1) == 0 { None } else { Some(self.str_arg(i(1))?) };
                self.import(|imp| imp.bot_lib_load_map(name.as_deref()))?
            }
            BOTLIB_UPDATENTITY => {
                let state: Option<q3_botlib::aas::entity::BotEntityState> =
                    if i(2) == 0 { None } else { Some(self.vm()?.read_pod(i(2))?) };
                self.import(|imp| imp.bot_lib_update_entity(i(1), state.as_ref()))?
            }
            // `BotExportTest`: a developer hook that does nothing in 1.32
            BOTLIB_TEST => 0,
            BOTLIB_USER_COMMAND => {
                if let Ok(n) = usize::try_from(i(1))
                    && n < self.sv.maxclients()
                {
                    let cmd: UserCmd = self.vm()?.read_pod(i(2))?;
                    self.import(|imp| imp.bot_user_command(n, &cmd))?;
                }
                0
            }
            BOTLIB_GET_SNAPSHOT_ENTITY => match usize::try_from(i(1)) {
                Ok(n) => self.import(|imp| imp.bot_get_snapshot_entity(n, i(2)))?,
                Err(_) => -1,
            },
            BOTLIB_GET_CONSOLE_MESSAGE => {
                let (buf, size) = (i(2), i(3));
                let msg = match (usize::try_from(i(1)), usize::try_from(size)) {
                    (Ok(n), Ok(size)) => self.import(|imp| imp.bot_get_server_command(n, size))?,
                    _ => None,
                };
                match msg {
                    Some(msg) => {
                        self.vm()?.write_cstr(buf, &msg, size as usize)?;
                        1
                    }
                    None => 0,
                }
            }
            n if (300..500).contains(&n)
                || n == BOTLIB_AAS_ALTERNATIVE_ROUTE_GOAL
                || n == BOTLIB_AAS_PREDICT_ROUTE
                || n == BOTLIB_AAS_POINT_REACHABILITY_AREA_INDEX =>
            {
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

    // ----------------------------------------------------------------
    // the shared system call implementations
    // ----------------------------------------------------------------

    /// `G_SEND_CONSOLE_COMMAND` (`Cbuf_ExecuteText`): executing immediately
    /// could free the running game (map changes), so `EXEC_NOW` runs next,
    /// like `EXEC_INSERT`.
    pub(crate) fn send_console_command(&mut self, when: ExecWhen, text: &str) {
        match when {
            ExecWhen::Now | ExecWhen::Insert => self.com.cbuf.insert_text(text),
            ExecWhen::Append => self.com.cbuf.add_text(text),
        }
    }

    /// `SV_GetUsercmd`.
    pub(crate) fn get_usercmd(&mut self, n: i32) -> Q3Result<UserCmd> {
        if n < 0 || n as usize >= self.sv.maxclients() {
            q3_common::drop_error!("SV_GetUsercmd: bad clientNum:{n}");
        }
        Ok(self.sv.clients[n as usize].last_usercmd)
    }

    /// `SV_AdjustAreaPortalState`: opens or closes the portal between the
    /// two areas entity `idx` straddles.
    pub(crate) fn adjust_area_portal_state(&mut self, idx: i32, open: bool) -> Q3Result<()> {
        let n = self.gentity(idx)?.s.number;
        if !(0..q3_shared::MAX_GENTITIES as i32).contains(&n) {
            q3_common::drop_error!("SV_SvEntityForGentity: bad gEnt");
        }
        let sv_ent = self.sv.sv.sv_entities[n as usize];
        if sv_ent.areanum2 != -1 {
            self.com.cm.adjust_area_portal_state(sv_ent.areanum, sv_ent.areanum2, open)?;
        }
        Ok(())
    }

    /// `G_GET_ENTITY_TOKEN`: the next token of the map's entity string, and
    /// whether parsing should continue.
    pub(crate) fn next_entity_token(&mut self) -> (String, bool) {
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
    pub(crate) fn set_brush_model(&mut self, idx: i32, name: &str) -> Q3Result<()> {
        let Some(num) = name.strip_prefix('*') else {
            q3_common::drop_error!("SV_SetBrushModel: {name} isn't a brush model");
        };
        let mut ent: SharedEntity = self.gentity(idx)?;
        ent.s.modelindex = q3_shared::strings::atoi(num);
        let h = self.com.cm.inline_model(ent.s.modelindex)?;
        let (mins, maxs) = self.com.cm.model_bounds(h)?;
        ent.r.mins = mins;
        ent.r.maxs = maxs;
        ent.r.bmodel = 1;
        ent.r.contents = -1; // we don't know exactly what is in the brushes
        self.set_gentity(idx, &ent)?;
        self.link_entity(idx) // FIXME: remove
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
    pub(crate) fn entity_contact(&mut self, mins: Vec3, maxs: Vec3, ent: &SharedEntity, capsule: bool) -> Q3Result<bool> {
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

    /// `SV_BotAllocateClient`: the client slot, or -1.
    pub(crate) fn bot_allocate_client(&mut self) -> Q3Result<i32> {
        // find a client slot
        let Some(i) = self.sv.clients.iter().position(|c| c.state == ClientState::Free) else {
            return Ok(-1);
        };
        let time = self.sv.time;
        let cl = &mut self.sv.clients[i];
        cl.gentity = Some(i as i32);
        cl.state = ClientState::Active;
        cl.last_packet_time = time;
        cl.netchan.remote_address.kind = q3_common::net::NetAdrType::Bot;
        cl.rate = 16384;
        self.update_gentity(i as i32, |e| e.s.number = i as i32)?;
        Ok(i as i32)
    }

    /// `SV_BotFreeClient`.
    pub(crate) fn bot_free_client(&mut self, n: i32) -> Q3Result<()> {
        if n < 0 || n as usize >= self.sv.maxclients() {
            q3_common::drop_error!("SV_BotFreeClient: bad clientNum: {n}");
        }
        let cl = &mut self.sv.clients[n as usize];
        cl.state = ClientState::Free;
        cl.name.clear();
        if let Some(g) = cl.gentity {
            self.update_gentity(g, |e| e.r.sv_flags &= !SVF_BOT)?;
        }
        Ok(())
    }

    // ----------------------------------------------------------------
    // loading and unloading
    // ----------------------------------------------------------------

    /// `SV_ShutdownGameProgs`: called every time a map changes.
    pub(crate) fn shutdown_game_progs(&mut self) -> Q3Result<()> {
        if !self.game_loaded() {
            return Ok(());
        }
        let r = self.game_shutdown(false);
        if let VmSlot::Top(slot) = &mut self.vm {
            **slot = None;
        }
        self.sv.deferred_game_calls.clear();
        r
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
        // a native game gets cleared shared arrays, as a QVM gets a fresh
        // data segment
        if matches!(self.backend(), Backend::Native) {
            let maxclients = self.sv.maxclients();
            self.sv.sv.game_data =
                GameData { native: Some(Box::new(NativeGameData::new(maxclients))), ..GameData::default() };
        }
        // use the current msec count for a random seed
        let (time, seed) = (self.sv.time, self.com.milliseconds());
        #[cfg(any(test, feature = "replay-tests"))]
        let seed = self.com.cvars.variable_string("test_gameInitSeed").parse().unwrap_or(seed);
        self.game_init(time, seed, restart)
    }

    /// `SV_RestartGameProgs`: called on a map_restart, but not on a normal
    /// map change.
    pub(crate) fn restart_game_progs(&mut self) -> Q3Result<()> {
        if !self.game_loaded() {
            return Ok(());
        }
        self.game_shutdown(true)?;
        // do a restart instead of a free
        if let Some(vm) = self.vm.get() {
            vm.restart();
        }
        self.init_game_vm(true)
    }

    /// `SV_InitGameProgs`: called on a normal map change, not on a
    /// map_restart.
    ///
    /// ioq3 `VM_Create` semantics for `vm_game`: 0 loads the native module
    /// (here: the one registered with [`Server::register_native_game`]),
    /// falling back to the QVM when there is none; 1 and 2 load the QVM.
    pub(crate) fn init_game_progs(&mut self) -> Q3Result<()> {
        self.com.cvars.get("bot_enable", "1", q3_common::cvar::flags::LATCH);
        self.sv.bot_enable = self.com.cvars.variable_integer("bot_enable") != 0;
        let want_native = self.com.cvars.variable_integer("vm_game") == 0;
        let native = self.sv.native_game_factory.as_ref()
            .filter(|_| want_native)
            .and_then(|factory| factory(self.com.fs.gamedir()));
        let module = match native {
            Some(game) => {
                com_printf!("Loading native game module.\n");
                GameModule::Native(game)
            }
            _ => {
                if want_native {
                    com_printf!("No native game module; using the QVM.\n");
                }
                // load the bytecode
                let Some(image) = self.com.fs.read_file("vm/qagame.qvm") else {
                    q3_common::fatal_error!("VM_Create on game failed");
                };
                GameModule::Qvm(Vm::load("qagame", &image)?)
            }
        };
        match &mut self.vm {
            VmSlot::Top(slot) => **slot = Some(module),
            _ => q3_common::drop_error!("SV_InitGameProgs: called from inside the game"),
        }
        self.init_game_vm(false)
    }

    /// `SV_GameCommand`: see if the current console command is claimed by
    /// the game.
    pub fn game_command(&mut self) -> Q3Result<bool> {
        if self.sv.sv.state != ServerState::Game {
            return Ok(false);
        }
        self.game_console_command()
    }
}
