//! The interface to the cgame VM.
//!
//! Port of `code/client/cl_cgame.c`. The module (a QVM or a native
//! [`q3_cgame::CgameExport`], see [`crate::modules`]) runs taken out of
//! [`Client::cgvm`](crate::Client::cgvm); its system calls run on a
//! [`ClCtx`] built from the client and the engine core. The QVM system
//! calls here decode their arguments from VM memory and call the same
//! functions as the native imports ([`crate::modules::CgameImports`]). The
//! machinery shared with the ui VM ([`VmKind`], the system call handler,
//! parking the running VM for nested calls, the botlib precompiler traps,
//! `vmCvar_t` handling) lives here too.

use std::cell::RefCell;

use q3_common::common::{Common, real_time};
use q3_common::error::{ComError, ErrorKind, Q3Result};
use q3_common::fs::{FsMode, FsOrigin};
use q3_common::protocol::{CMD_BACKUP, CMD_MASK, MAX_RELIABLE_COMMANDS, PACKET_BACKUP, PACKET_MASK, SNAPFLAG_NOT_ACTIVE};
use q3_botlib::precomp::PcToken;
use q3_common::cvar::Cvars;
use q3_shared::game::VmTrace;
use q3_shared::math::Vec3;
use q3_shared::modules::VmCvar;
use q3_shared::state::EntityState;
use q3_shared::{BIG_INFO_STRING, CS_SERVERINFO, CS_SYSTEMINFO, MAX_CONFIGSTRINGS, MAX_CVAR_VALUE_STRING, MAX_GAMESTATE_CHARS};
use q3_shared::{com_dprintf, com_printf};
use q3_vm::{SyscallArgs, SystemCalls, Vm, traps};

pub use q3_cgame::{CGAME_IMPORT_API_VERSION, MAX_ENTITIES_IN_SNAPSHOT, Snapshot};

use crate::modules::{CgameKind, Module, ModuleKind, UiKind};
use crate::refapi::{FontInfo, MarkFragment, Orientation, PolyVert, RefDef, RefEntity, StereoFrame};
use crate::{ClCtx, Client, ConnState, KEYCATCH_CGAME, KEYCATCH_CONSOLE, MAX_PARSE_ENTITIES};

/// `cgameImport_t` (cg_public.h): the cgame system call numbers.
pub mod cg_imports {
    pub const CG_PRINT: i32 = 0;
    pub const CG_ERROR: i32 = 1;
    pub const CG_MILLISECONDS: i32 = 2;
    pub const CG_CVAR_REGISTER: i32 = 3;
    pub const CG_CVAR_UPDATE: i32 = 4;
    pub const CG_CVAR_SET: i32 = 5;
    pub const CG_CVAR_VARIABLESTRINGBUFFER: i32 = 6;
    pub const CG_ARGC: i32 = 7;
    pub const CG_ARGV: i32 = 8;
    pub const CG_ARGS: i32 = 9;
    pub const CG_FS_FOPENFILE: i32 = 10;
    pub const CG_FS_READ: i32 = 11;
    pub const CG_FS_WRITE: i32 = 12;
    pub const CG_FS_FCLOSEFILE: i32 = 13;
    pub const CG_SENDCONSOLECOMMAND: i32 = 14;
    pub const CG_ADDCOMMAND: i32 = 15;
    pub const CG_SENDCLIENTCOMMAND: i32 = 16;
    pub const CG_UPDATESCREEN: i32 = 17;
    pub const CG_CM_LOADMAP: i32 = 18;
    pub const CG_CM_NUMINLINEMODELS: i32 = 19;
    pub const CG_CM_INLINEMODEL: i32 = 20;
    pub const CG_CM_LOADMODEL: i32 = 21;
    pub const CG_CM_TEMPBOXMODEL: i32 = 22;
    pub const CG_CM_POINTCONTENTS: i32 = 23;
    pub const CG_CM_TRANSFORMEDPOINTCONTENTS: i32 = 24;
    pub const CG_CM_BOXTRACE: i32 = 25;
    pub const CG_CM_TRANSFORMEDBOXTRACE: i32 = 26;
    pub const CG_CM_MARKFRAGMENTS: i32 = 27;
    pub const CG_S_STARTSOUND: i32 = 28;
    pub const CG_S_STARTLOCALSOUND: i32 = 29;
    pub const CG_S_CLEARLOOPINGSOUNDS: i32 = 30;
    pub const CG_S_ADDLOOPINGSOUND: i32 = 31;
    pub const CG_S_UPDATEENTITYPOSITION: i32 = 32;
    pub const CG_S_RESPATIALIZE: i32 = 33;
    pub const CG_S_REGISTERSOUND: i32 = 34;
    pub const CG_S_STARTBACKGROUNDTRACK: i32 = 35;
    pub const CG_R_LOADWORLDMAP: i32 = 36;
    pub const CG_R_REGISTERMODEL: i32 = 37;
    pub const CG_R_REGISTERSKIN: i32 = 38;
    pub const CG_R_REGISTERSHADER: i32 = 39;
    pub const CG_R_CLEARSCENE: i32 = 40;
    pub const CG_R_ADDREFENTITYTOSCENE: i32 = 41;
    pub const CG_R_ADDPOLYTOSCENE: i32 = 42;
    pub const CG_R_ADDLIGHTTOSCENE: i32 = 43;
    pub const CG_R_RENDERSCENE: i32 = 44;
    pub const CG_R_SETCOLOR: i32 = 45;
    pub const CG_R_DRAWSTRETCHPIC: i32 = 46;
    pub const CG_R_MODELBOUNDS: i32 = 47;
    pub const CG_R_LERPTAG: i32 = 48;
    pub const CG_GETGLCONFIG: i32 = 49;
    pub const CG_GETGAMESTATE: i32 = 50;
    pub const CG_GETCURRENTSNAPSHOTNUMBER: i32 = 51;
    pub const CG_GETSNAPSHOT: i32 = 52;
    pub const CG_GETSERVERCOMMAND: i32 = 53;
    pub const CG_GETCURRENTCMDNUMBER: i32 = 54;
    pub const CG_GETUSERCMD: i32 = 55;
    pub const CG_SETUSERCMDVALUE: i32 = 56;
    pub const CG_R_REGISTERSHADERNOMIP: i32 = 57;
    pub const CG_MEMORY_REMAINING: i32 = 58;
    pub const CG_R_REGISTERFONT: i32 = 59;
    pub const CG_KEY_ISDOWN: i32 = 60;
    pub const CG_KEY_GETCATCHER: i32 = 61;
    pub const CG_KEY_SETCATCHER: i32 = 62;
    pub const CG_KEY_GETKEY: i32 = 63;
    pub const CG_PC_ADD_GLOBAL_DEFINE: i32 = 64;
    pub const CG_PC_LOAD_SOURCE: i32 = 65;
    pub const CG_PC_FREE_SOURCE: i32 = 66;
    pub const CG_PC_READ_TOKEN: i32 = 67;
    pub const CG_PC_SOURCE_FILE_AND_LINE: i32 = 68;
    pub const CG_S_STOPBACKGROUNDTRACK: i32 = 69;
    pub const CG_REAL_TIME: i32 = 70;
    pub const CG_SNAPVECTOR: i32 = 71;
    pub const CG_REMOVECOMMAND: i32 = 72;
    pub const CG_R_LIGHTFORPOINT: i32 = 73;
    pub const CG_CIN_PLAYCINEMATIC: i32 = 74;
    pub const CG_CIN_STOPCINEMATIC: i32 = 75;
    pub const CG_CIN_RUNCINEMATIC: i32 = 76;
    pub const CG_CIN_DRAWCINEMATIC: i32 = 77;
    pub const CG_CIN_SETEXTENTS: i32 = 78;
    pub const CG_R_REMAP_SHADER: i32 = 79;
    pub const CG_S_ADDREALLOOPINGSOUND: i32 = 80;
    pub const CG_S_STOPLOOPINGSOUND: i32 = 81;
    pub const CG_CM_TEMPCAPSULEMODEL: i32 = 82;
    pub const CG_CM_CAPSULETRACE: i32 = 83;
    pub const CG_CM_TRANSFORMEDCAPSULETRACE: i32 = 84;
    pub const CG_R_ADDADDITIVELIGHTTOSCENE: i32 = 85;
    pub const CG_GET_ENTITY_TOKEN: i32 = 86;
    pub const CG_R_ADDPOLYSTOSCENE: i32 = 87;
    pub const CG_R_INPVS: i32 = 88;
    /// 1.32.
    pub const CG_FS_SEEK: i32 = 89;

    pub const CG_MEMSET: i32 = 100;
    pub const CG_MEMCPY: i32 = 101;
    pub const CG_STRNCPY: i32 = 102;
    pub const CG_SIN: i32 = 103;
    pub const CG_COS: i32 = 104;
    pub const CG_ATAN2: i32 = 105;
    pub const CG_SQRT: i32 = 106;
    pub const CG_FLOOR: i32 = 107;
    pub const CG_CEIL: i32 = 108;
    pub const CG_TESTPRINTINT: i32 = 109;
    pub const CG_TESTPRINTFLOAT: i32 = 110;
    pub const CG_ACOS: i32 = 111;
}

/// `cgameExport_t` (cg_public.h): the `vmMain` commands of the cgame.
pub mod cg_exports {
    /// `CG_Init( serverMessageNum, serverCommandSequence, clientNum )`.
    pub const CG_INIT: i32 = 0;
    pub const CG_SHUTDOWN: i32 = 1;
    /// `qboolean CG_ConsoleCommand( void )`.
    pub const CG_CONSOLE_COMMAND: i32 = 2;
    /// `CG_DrawActiveFrame( serverTime, stereoView, demoPlayback )`.
    pub const CG_DRAW_ACTIVE_FRAME: i32 = 3;
    pub const CG_CROSSHAIR_PLAYER: i32 = 4;
    pub const CG_LAST_ATTACKER: i32 = 5;
    /// `CG_KeyEvent( key, down )`.
    pub const CG_KEY_EVENT: i32 = 6;
    /// `CG_MouseEvent( dx, dy )`.
    pub const CG_MOUSE_EVENT: i32 = 7;
    /// `CG_EventHandling( type )`.
    pub const CG_EVENT_HANDLING: i32 = 8;
}

/// `RESET_TIME`: a server time delta further off than this is reset.
const RESET_TIME: i32 = 500;
/// What `Hunk_MemoryRemaining` reports: there is no hunk, memory is not
/// the limit it was (the default `com_hunkMegs` minus a typical level).
pub const MEMORY_REMAINING: i32 = 32 * 1024 * 1024;

/// Which VM a system call or `VM_Call` is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VmKind {
    Cgame,
    Ui,
}

/// The name of the stand-in VM left in the interpreter while the real one
/// is parked (see [`ClCtx::with_vm_parked`]).
const PLACEHOLDER_NAME: &str = "<parked>";

thread_local! {
    /// A spare stand-in VM, so parking doesn't build one every time.
    static SPARE_VM: RefCell<Option<Vm>> = const { RefCell::new(None) };
    /// `bigConfigString` of `CL_GetServerCommand`: a configstring arriving
    /// in `bcs0` / `bcs1` / `bcs2` pieces.
    static BIG_CONFIG_STRING: RefCell<String> = const { RefCell::new(String::new()) };
    /// The precompiler sources the cgame and ui open by handle (the C
    /// engine shares the botlib's table).
    static PC_SOURCES: RefCell<q3_botlib::precomp::SourceHandles> = RefCell::new(Default::default());
}

/// A minimal valid VM that is never run.
fn placeholder_vm() -> Vm {
    if let Some(vm) = SPARE_VM.with(|s| s.borrow_mut().take()) {
        return vm;
    }
    let mut image = Vec::new();
    // magic, instructionCount, codeOffset, codeLength, dataOffset,
    // dataLength, litLength, bssLength, then one OP_UNDEF
    for v in [q3_vm::VM_MAGIC, 1, 32, 1, 33, 0, 0, 0] {
        image.extend_from_slice(&v.to_le_bytes());
    }
    image.push(0);
    Vm::load(PLACEHOLDER_NAME, &image).expect("placeholder VM image")
}

/// The system call handler for the cgame and ui VMs
/// (`CL_CgameSystemCalls` / `CL_UISystemCalls`).
struct ClientSyscalls<'a> {
    cl: &'a mut Client,
    com: &'a mut Common,
    kind: VmKind,
}

impl SystemCalls for ClientSyscalls<'_> {
    fn syscall(&mut self, vm: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
        let mut ctx = ClCtx { cl: &mut *self.cl, com: &mut *self.com };
        match self.kind {
            VmKind::Cgame => ctx.cgame_syscall(vm, a),
            VmKind::Ui => ctx.ui_syscall(vm, a),
        }
    }
}

/// The botlib import the precompiler traps need: only file reads.
struct PcImport<'a> {
    com: &'a mut Common,
}

impl q3_botlib::BotImport for PcImport<'_> {
    fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> q3_botlib::BspTrace {
        q3_botlib::BspTrace::default()
    }
    fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> q3_botlib::BspTrace {
        q3_botlib::BspTrace::default()
    }
    fn point_contents(&mut self, _: Vec3) -> i32 {
        0
    }
    fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
        false
    }
    fn bsp_entity_data(&mut self) -> String {
        String::new()
    }
    fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
        (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO)
    }
    fn bot_client_command(&mut self, _: i32, _: &str) {}
    fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
        self.com.fs.read_file(qpath)
    }
    fn write_file(&mut self, _: &str, _: &[u8]) -> bool {
        false
    }
}

/// `Q_acos`: C `acos`, with the (never taken) clamps of the original.
fn q_acos(c: f32) -> f32 {
    let angle = c.acos();
    if angle > std::f32::consts::PI || angle < -std::f32::consts::PI {
        return std::f32::consts::PI;
    }
    angle
}

/// VM memory access shared by the cgame and ui system calls.
pub(crate) fn str_arg(vm: &Vm, addr: i32) -> Q3Result<String> {
    vm.read_cstr(addr)
}

/// A vector argument; a NULL pointer is the origin.
pub(crate) fn vec_arg(vm: &Vm, addr: i32) -> Q3Result<Vec3> {
    if addr == 0 { Ok(Vec3::ZERO) } else { vm.read_vec3(addr) }
}

/// An optional color (`NULL` = white).
fn color_arg(vm: &Vm, addr: i32) -> Q3Result<Option<[f32; 4]>> {
    if addr == 0 {
        return Ok(None);
    }
    let mut c = [0.0; 4];
    for (k, v) in c.iter_mut().enumerate() {
        *v = vm.read_f32(addr + 4 * k as i32)?;
    }
    Ok(Some(c))
}

impl ClCtx<'_> {
    /// `VM_Call` on the cgame or ui module; 0 when it isn't loaded. The
    /// module is taken out of the client while it runs.
    pub(crate) fn call_vm(&mut self, kind: VmKind, args: &[i32]) -> Q3Result<i32> {
        match kind {
            VmKind::Cgame => self.call_module::<CgameKind>(args),
            VmKind::Ui => self.call_module::<UiKind>(args),
        }
    }

    /// `VM_Call` on the QVM `vm`, taken out of slot `K`; puts it back
    /// unless the slot was refilled meanwhile.
    pub(crate) fn call_qvm<K: ModuleKind>(&mut self, mut vm: Vm, args: &[i32]) -> Q3Result<i32> {
        let r = {
            let mut handler = ClientSyscalls { cl: &mut *self.cl, com: &mut *self.com, kind: K::KIND };
            vm.call(&mut handler, args)
        };
        // a VM freed while parked leaves the placeholder behind
        if vm.name() != PLACEHOLDER_NAME {
            let slot = K::slot(self.cl);
            if slot.is_none() {
                *slot = Some(Module::Qvm(vm));
            }
        }
        r
    }

    /// Runs `f` with the running VM `vm` put back into its slot, so that
    /// code it calls can re-enter the VM (`SCR_UpdateScreen` from inside
    /// the cgame draws the loading screen with `CG_DRAW_ACTIVE_FRAME`,
    /// `Key_ClearStates` sends key events to the ui, ...). The interpreter
    /// keeps a stand-in meanwhile; the VM goes back before it continues.
    /// The native counterpart is
    /// [`with_native_parked`](Self::with_native_parked).
    pub(crate) fn with_vm_parked<R>(
        &mut self,
        kind: VmKind,
        vm: &mut Vm,
        f: impl FnOnce(&mut Self) -> Q3Result<R>,
    ) -> Q3Result<R> {
        match kind {
            VmKind::Cgame => self.with_qvm_parked::<CgameKind, R>(vm, f),
            VmKind::Ui => self.with_qvm_parked::<UiKind, R>(vm, f),
        }
    }

    fn with_qvm_parked<K: ModuleKind, R>(&mut self, vm: &mut Vm, f: impl FnOnce(&mut Self) -> Q3Result<R>) -> Q3Result<R> {
        let real = std::mem::replace(vm, placeholder_vm());
        *K::slot(self.cl) = Some(Module::Qvm(real));
        let r = f(self);
        let slot = K::slot(self.cl);
        match slot.take() {
            Some(Module::Qvm(real)) => {
                let stand_in = std::mem::replace(vm, real);
                SPARE_VM.with(|s| *s.borrow_mut() = Some(stand_in));
                r
            }
            other => {
                *slot = other;
                r?;
                Err(ComError::drop(format!("{:?} VM freed during a system call", K::KIND)))
            }
        }
    }

    /// `PC_AddGlobalDefine`.
    pub(crate) fn pc_add_global_define(define: &str) -> bool {
        q3_botlib::precomp::add_global_define(define)
    }

    /// `PC_LoadSourceHandle`: a handle, 0 on failure.
    pub(crate) fn pc_load_source(&mut self, filename: &str) -> i32 {
        let mut imp = PcImport { com: &mut *self.com };
        PC_SOURCES.with(|s| s.borrow_mut().load_source(&mut imp, filename))
    }

    /// `PC_FreeSourceHandle`.
    pub(crate) fn pc_free_source(handle: i32) -> bool {
        PC_SOURCES.with(|s| s.borrow_mut().free_source(handle))
    }

    /// `PC_ReadTokenHandle`: `None` at the end of the source.
    pub(crate) fn pc_read_token(&mut self, handle: i32) -> Option<PcToken> {
        let mut imp = PcImport { com: &mut *self.com };
        PC_SOURCES.with(|s| s.borrow_mut().read_token_handle(&mut imp, handle))
    }

    /// `PC_SourceFileAndLine`.
    pub(crate) fn pc_source_file_and_line(handle: i32) -> Option<(String, i32)> {
        PC_SOURCES.with(|s| s.borrow().source_file_and_line(handle))
    }

    /// The precompiler traps (`PC_*`) shared by the cgame and ui: the
    /// botlib's `PC_LoadSourceHandle` etc.
    pub(crate) fn pc_syscall(&mut self, vm: &mut Vm, which: PcCall, a: &SyscallArgs) -> Q3Result<i32> {
        let i = |n: usize| a.int(n);
        Ok(match which {
            PcCall::AddGlobalDefine => Self::pc_add_global_define(&str_arg(vm, i(1))?) as i32,
            PcCall::LoadSource => self.pc_load_source(&str_arg(vm, i(1))?),
            PcCall::FreeSource => Self::pc_free_source(i(1)) as i32,
            PcCall::ReadToken => {
                let token = self.pc_read_token(i(1));
                let ok = token.is_some();
                vm.write_pod(i(2), &token.unwrap_or_default())?;
                ok as i32
            }
            PcCall::SourceFileAndLine => match Self::pc_source_file_and_line(i(1)) {
                Some((file, line)) => {
                    vm.write_cstr(i(2), &file, q3_shared::MAX_QPATH)?;
                    vm.write_i32(i(3), line)?;
                    1
                }
                None => 0,
            },
        })
    }

    /// `Key_SetCatcher` for a module: ioq3 fix, a module can't close the
    /// console.
    pub(crate) fn module_set_catcher(&mut self, catcher: i32) {
        let catcher = catcher | (self.key_get_catcher() & KEYCATCH_CONSOLE);
        self.key_set_catcher(catcher);
    }

    /// The system calls the cgame and ui number differently but implement
    /// the same way; `None` if `num` isn't one of them.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn common_vm_syscall(&mut self, vm: &mut Vm, call: CommonCall, a: &SyscallArgs) -> Q3Result<i32> {
        let i = |n: usize| a.int(n);
        let f = |n: usize| a.float(n);
        Ok(match call {
            CommonCall::Print => {
                com_printf!("{}", str_arg(vm, i(1))?);
                0
            }
            CommonCall::Error => return Err(ComError::drop(str_arg(vm, i(1))?)),
            CommonCall::Milliseconds => self.com.milliseconds(),
            CommonCall::CvarRegister => {
                let (name, default) = (str_arg(vm, i(2))?, str_arg(vm, i(3))?);
                if i(1) == 0 {
                    vm_cvar_register(&mut self.com.cvars, None, &name, &default, i(4))?;
                } else {
                    let mut v = VmCvar::default();
                    vm_cvar_register(&mut self.com.cvars, Some(&mut v), &name, &default, i(4))?;
                    write_vm_cvar(vm, i(1), &v)?;
                }
                0
            }
            CommonCall::CvarUpdate => {
                let mut v = VmCvar { handle: vm.read_i32(i(1))?, modification_count: vm.read_i32(i(1) + 4)?, ..Default::default() };
                if vm_cvar_update(&self.com.cvars, &mut v)? {
                    write_vm_cvar(vm, i(1), &v)?;
                }
                0
            }
            CommonCall::CvarSet => {
                let (name, value) = (str_arg(vm, i(1))?, str_arg(vm, i(2))?);
                self.com.cvars.set(&name, &value);
                0
            }
            CommonCall::CvarStringBuffer => {
                traps::cvar_string_buffer(vm, &self.com.cvars, i(1), i(2), i(3))?;
                0
            }
            CommonCall::Argc => self.com.args.argc() as i32,
            CommonCall::Argv => {
                let s = self.com.args.argv(i(1).max(0) as usize).to_owned();
                vm.write_cstr(i(2), &s, i(3).max(0) as usize)?;
                0
            }
            CommonCall::FsFOpenFile => {
                let name = str_arg(vm, i(1))?;
                let mode = FsMode::from_i32(i(3)).ok_or_else(|| ComError::drop("FSH_FOpenFile: bad mode"))?;
                let (h, len) = self.com.fs.fopen_by_mode(&name, mode)?;
                if i(2) != 0 {
                    vm.write_i32(i(2), h)?;
                }
                len
            }
            CommonCall::FsRead => {
                let mut buf = vec![0u8; i(2).max(0) as usize];
                let n = self.com.fs.read(&mut buf, i(3))?;
                vm.write_bytes(i(1), &buf[..n])?;
                0
            }
            CommonCall::FsWrite => {
                let data = vm.slice(i(1), i(2).max(0) as usize)?.to_vec();
                self.com.fs.write(&data, i(3))?;
                0
            }
            CommonCall::FsFCloseFile => {
                self.com.fs.fclose(i(1));
                0
            }
            CommonCall::FsSeek => {
                let origin = FsOrigin::from_i32(i(3)).ok_or_else(|| ComError::drop("Bad origin in FS_Seek"))?;
                self.com.fs.seek(i(1), i(2) as i64, origin)?
            }
            CommonCall::UpdateScreen(_) => {
                // used during lengthy level loading; the event loop is not
                // pumped (a server restart from there would be fatal)
                self.with_vm_parked(call.kind(), vm, |ctx| ctx.scr_update_screen())?;
                0
            }
            CommonCall::RRegisterModel => self.cl.re.register_model(self.com, &str_arg(vm, i(1))?)?,
            CommonCall::RRegisterSkin => self.cl.re.register_skin(self.com, &str_arg(vm, i(1))?)?,
            CommonCall::RRegisterShaderNoMip => self.cl.re.register_shader_no_mip(self.com, &str_arg(vm, i(1))?)?,
            CommonCall::RRegisterFont => {
                let name = str_arg(vm, i(1))?;
                let font: FontInfo = self.cl.re.register_font(self.com, &name, i(2))?;
                vm.write_pod(i(3), &font)?;
                0
            }
            CommonCall::RClearScene => {
                self.cl.re.clear_scene();
                0
            }
            CommonCall::RAddRefEntityToScene => {
                let ent: RefEntity = vm.read_pod(i(1))?;
                self.cl.re.add_ref_entity_to_scene(&ent)?;
                0
            }
            CommonCall::RAddPolyToScene | CommonCall::RAddPolysToScene => {
                let num = if call == CommonCall::RAddPolysToScene { i(4) } else { 1 };
                let total = i(2).max(0) as usize * num.max(0) as usize;
                let size = size_of::<PolyVert>() as i32;
                let verts = (0..total)
                    .map(|k| vm.read_pod::<PolyVert>(i(3) + size * k as i32))
                    .collect::<Q3Result<Vec<_>>>()?;
                self.cl.re.add_poly_to_scene(i(1), &verts, num)?;
                0
            }
            CommonCall::RAddLightToScene => {
                let org = vec_arg(vm, i(1))?;
                self.cl.re.add_light_to_scene(org, f(2), f(3), f(4), f(5));
                0
            }
            CommonCall::RRenderScene => {
                let fd: RefDef = vm.read_pod(i(1))?;
                self.cl.re.render_scene(self.com, &fd)?;
                0
            }
            CommonCall::RSetColor => {
                let c = color_arg(vm, i(1))?;
                self.cl.re.set_color(c);
                0
            }
            CommonCall::RDrawStretchPic => {
                self.cl.re.draw_stretch_pic(f(1), f(2), f(3), f(4), f(5), f(6), f(7), f(8), i(9));
                0
            }
            CommonCall::RModelBounds => {
                let (mins, maxs) = self.cl.re.model_bounds(i(1));
                vm.write_vec3(i(2), mins)?;
                vm.write_vec3(i(3), maxs)?;
                0
            }
            CommonCall::RLerpTag => {
                let name = str_arg(vm, i(6))?;
                let tag = self.cl.re.lerp_tag(i(2), i(3), i(4), f(5), &name);
                // R_LerpTag clears the tag to the identity when not found
                let found = tag.is_some();
                let tag = tag.unwrap_or(Orientation::IDENTITY);
                vm.write_pod(i(1), &tag)?;
                found as i32
            }
            CommonCall::RRemapShader => {
                let (a1, a2, a3) = (str_arg(vm, i(1))?, str_arg(vm, i(2))?, str_arg(vm, i(3))?);
                self.cl.re.remap_shader(self.com, &a1, &a2, &a3)?;
                0
            }
            CommonCall::SRegisterSound => self.cl.snd.register_sound(self.com, &str_arg(vm, i(1))?, i(2) != 0)?,
            CommonCall::SStartLocalSound => {
                self.cl.snd.start_local_sound(self.com, i(1), i(2))?;
                0
            }
            CommonCall::SStartBackgroundTrack => {
                let (intro, looped) = (str_arg(vm, i(1))?, str_arg(vm, i(2))?);
                self.cl.snd.start_background_track(self.com, &intro, &looped);
                0
            }
            CommonCall::SStopBackgroundTrack => {
                self.cl.snd.stop_background_track();
                0
            }
            CommonCall::KeyIsDown => self.cl.keys.is_down(i(1)) as i32,
            CommonCall::KeyGetCatcher => self.key_get_catcher(),
            CommonCall::KeySetCatcher => {
                self.module_set_catcher(i(1));
                0
            }
            CommonCall::GetGlconfig => {
                // CL_GetGlconfig
                vm.write_pod(i(1), &self.cl.cls.glconfig)?;
                0
            }
            CommonCall::MemoryRemaining => MEMORY_REMAINING,
            CommonCall::RealTime => {
                // Com_RealTime: fills a qtime_t
                let (fields, secs) = real_time();
                if i(1) != 0 {
                    for (k, v) in fields.iter().enumerate() {
                        vm.write_i32(i(1) + 4 * k as i32, *v)?;
                    }
                }
                secs as i32
            }
            CommonCall::CinPlayCinematic => {
                let name = str_arg(vm, i(1))?;
                self.cin_play_cinematic(&name, i(2), i(3), i(4), i(5), i(6))?
            }
            CommonCall::CinStopCinematic => self.cin_stop_cinematic(i(1)) as i32,
            CommonCall::CinRunCinematic => self.cin_run_cinematic(i(1))? as i32,
            CommonCall::CinDrawCinematic => {
                self.cin_draw_cinematic(i(1))?;
                0
            }
            CommonCall::CinSetExtents => {
                self.cin_set_extents(i(1), i(2), i(3), i(4), i(5));
                0
            }
            CommonCall::Memset => {
                traps::memset(vm, i(1), i(2), i(3))?;
                0
            }
            CommonCall::Memcpy => {
                traps::memcpy(vm, i(1), i(2), i(3))?;
                0
            }
            CommonCall::Strncpy => traps::strncpy(vm, i(1), i(2), i(3))?,
            CommonCall::Sin => traps::sin(f(1)),
            CommonCall::Cos => traps::cos(f(1)),
            CommonCall::Atan2 => traps::atan2(f(1), f(2)),
            CommonCall::Sqrt => traps::sqrt(f(1)),
            CommonCall::Floor => traps::floor(f(1)),
            CommonCall::Ceil => traps::ceil(f(1)),
        })
    }

    /// `CL_CgameSystemCalls`: the cgame module is making a system call.
    #[allow(clippy::too_many_lines)]
    fn cgame_syscall(&mut self, vm: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
        use cg_imports::*;
        let i = |n: usize| a.int(n);
        let f = |n: usize| a.float(n);
        let common = match a.num() {
            CG_PRINT => Some(CommonCall::Print),
            CG_ERROR => Some(CommonCall::Error),
            CG_MILLISECONDS => Some(CommonCall::Milliseconds),
            CG_CVAR_REGISTER => Some(CommonCall::CvarRegister),
            CG_CVAR_UPDATE => Some(CommonCall::CvarUpdate),
            CG_CVAR_SET => Some(CommonCall::CvarSet),
            CG_CVAR_VARIABLESTRINGBUFFER => Some(CommonCall::CvarStringBuffer),
            CG_ARGC => Some(CommonCall::Argc),
            CG_ARGV => Some(CommonCall::Argv),
            CG_FS_FOPENFILE => Some(CommonCall::FsFOpenFile),
            CG_FS_READ => Some(CommonCall::FsRead),
            CG_FS_WRITE => Some(CommonCall::FsWrite),
            CG_FS_FCLOSEFILE => Some(CommonCall::FsFCloseFile),
            CG_FS_SEEK => Some(CommonCall::FsSeek),
            CG_UPDATESCREEN => Some(CommonCall::UpdateScreen(VmKind::Cgame)),
            CG_R_REGISTERMODEL => Some(CommonCall::RRegisterModel),
            CG_R_REGISTERSKIN => Some(CommonCall::RRegisterSkin),
            CG_R_REGISTERSHADERNOMIP => Some(CommonCall::RRegisterShaderNoMip),
            // the C code falls through into CG_R_CLEARSCENE here; ioq3 fix:
            // return after registering the font
            CG_R_REGISTERFONT => Some(CommonCall::RRegisterFont),
            CG_R_CLEARSCENE => Some(CommonCall::RClearScene),
            CG_R_ADDREFENTITYTOSCENE => Some(CommonCall::RAddRefEntityToScene),
            CG_R_ADDPOLYTOSCENE => Some(CommonCall::RAddPolyToScene),
            CG_R_ADDPOLYSTOSCENE => Some(CommonCall::RAddPolysToScene),
            CG_R_ADDLIGHTTOSCENE => Some(CommonCall::RAddLightToScene),
            CG_R_RENDERSCENE => Some(CommonCall::RRenderScene),
            CG_R_SETCOLOR => Some(CommonCall::RSetColor),
            CG_R_DRAWSTRETCHPIC => Some(CommonCall::RDrawStretchPic),
            CG_R_MODELBOUNDS => Some(CommonCall::RModelBounds),
            CG_R_LERPTAG => Some(CommonCall::RLerpTag),
            CG_R_REMAP_SHADER => Some(CommonCall::RRemapShader),
            CG_S_REGISTERSOUND => Some(CommonCall::SRegisterSound),
            CG_S_STARTLOCALSOUND => Some(CommonCall::SStartLocalSound),
            CG_S_STARTBACKGROUNDTRACK => Some(CommonCall::SStartBackgroundTrack),
            CG_S_STOPBACKGROUNDTRACK => Some(CommonCall::SStopBackgroundTrack),
            CG_KEY_ISDOWN => Some(CommonCall::KeyIsDown),
            CG_KEY_GETCATCHER => Some(CommonCall::KeyGetCatcher),
            CG_KEY_SETCATCHER => Some(CommonCall::KeySetCatcher),
            CG_GETGLCONFIG => Some(CommonCall::GetGlconfig),
            CG_MEMORY_REMAINING => Some(CommonCall::MemoryRemaining),
            CG_REAL_TIME => Some(CommonCall::RealTime),
            CG_CIN_PLAYCINEMATIC => Some(CommonCall::CinPlayCinematic),
            CG_CIN_STOPCINEMATIC => Some(CommonCall::CinStopCinematic),
            CG_CIN_RUNCINEMATIC => Some(CommonCall::CinRunCinematic),
            CG_CIN_DRAWCINEMATIC => Some(CommonCall::CinDrawCinematic),
            CG_CIN_SETEXTENTS => Some(CommonCall::CinSetExtents),
            CG_MEMSET => Some(CommonCall::Memset),
            CG_MEMCPY => Some(CommonCall::Memcpy),
            CG_STRNCPY => Some(CommonCall::Strncpy),
            CG_SIN => Some(CommonCall::Sin),
            CG_COS => Some(CommonCall::Cos),
            CG_ATAN2 => Some(CommonCall::Atan2),
            CG_SQRT => Some(CommonCall::Sqrt),
            CG_FLOOR => Some(CommonCall::Floor),
            CG_CEIL => Some(CommonCall::Ceil),
            _ => None,
        };
        if let Some(call) = common {
            return self.common_vm_syscall(vm, call, a);
        }
        let pc = match a.num() {
            CG_PC_ADD_GLOBAL_DEFINE => Some(PcCall::AddGlobalDefine),
            CG_PC_LOAD_SOURCE => Some(PcCall::LoadSource),
            CG_PC_FREE_SOURCE => Some(PcCall::FreeSource),
            CG_PC_READ_TOKEN => Some(PcCall::ReadToken),
            CG_PC_SOURCE_FILE_AND_LINE => Some(PcCall::SourceFileAndLine),
            _ => None,
        };
        if let Some(pc) = pc {
            return self.pc_syscall(vm, pc, a);
        }

        Ok(match a.num() {
            CG_ARGS => {
                let s = self.com.args.args();
                vm.write_cstr(i(1), &s, i(2).max(0) as usize)?;
                0
            }
            CG_SENDCONSOLECOMMAND => {
                let text = str_arg(vm, i(1))?;
                self.com.cbuf.add_text(&text);
                0
            }
            CG_ADDCOMMAND => {
                let name = str_arg(vm, i(1))?;
                self.add_cgame_command(&name);
                0
            }
            CG_REMOVECOMMAND => {
                let name = str_arg(vm, i(1))?;
                self.remove_cgame_command(&name)?;
                0
            }
            CG_SENDCLIENTCOMMAND => {
                let text = str_arg(vm, i(1))?;
                self.cl.add_reliable_command(&text)?;
                0
            }
            CG_CM_LOADMAP => {
                let name = str_arg(vm, i(1))?;
                self.cm_load_map(&name)?;
                0
            }
            CG_CM_NUMINLINEMODELS => self.com.cm.num_inline_models() as i32,
            CG_CM_INLINEMODEL => self.com.cm.inline_model(i(1))?,
            CG_CM_TEMPBOXMODEL | CG_CM_TEMPCAPSULEMODEL => {
                let (mins, maxs) = (vec_arg(vm, i(1))?, vec_arg(vm, i(2))?);
                self.com.cm.temp_box_model(mins, maxs, a.num() == CG_CM_TEMPCAPSULEMODEL)
            }
            CG_CM_POINTCONTENTS => {
                let p = vec_arg(vm, i(1))?;
                self.com.cm.point_contents(p, i(2))?
            }
            CG_CM_TRANSFORMEDPOINTCONTENTS => {
                let (p, origin, angles) = (vec_arg(vm, i(1))?, vec_arg(vm, i(3))?, vec_arg(vm, i(4))?);
                self.com.cm.transformed_point_contents(p, i(2), origin, angles)?
            }
            CG_CM_BOXTRACE | CG_CM_CAPSULETRACE => {
                let (start, end) = (vec_arg(vm, i(2))?, vec_arg(vm, i(3))?);
                let (mins, maxs) = (vec_arg(vm, i(4))?, vec_arg(vm, i(5))?);
                let t = self.com.cm.box_trace(start, end, mins, maxs, i(6), i(7), a.num() == CG_CM_CAPSULETRACE)?;
                vm.write_pod(i(1), &VmTrace::from(&t))?;
                0
            }
            CG_CM_TRANSFORMEDBOXTRACE | CG_CM_TRANSFORMEDCAPSULETRACE => {
                let (start, end) = (vec_arg(vm, i(2))?, vec_arg(vm, i(3))?);
                let (mins, maxs) = (vec_arg(vm, i(4))?, vec_arg(vm, i(5))?);
                let (origin, angles) = (vec_arg(vm, i(8))?, vec_arg(vm, i(9))?);
                let capsule = a.num() == CG_CM_TRANSFORMEDCAPSULETRACE;
                let t = self.com.cm.transformed_box_trace(start, end, mins, maxs, i(6), i(7), origin, angles, capsule)?;
                vm.write_pod(i(1), &VmTrace::from(&t))?;
                0
            }
            CG_CM_MARKFRAGMENTS => {
                let num_points = i(1).max(0) as usize;
                let points = (0..num_points)
                    .map(|k| vm.read_vec3(i(2) + 12 * k as i32))
                    .collect::<Q3Result<Vec<_>>>()?;
                let projection = vec_arg(vm, i(3))?;
                let mut point_buffer = vec![Vec3::ZERO; i(4).max(0) as usize];
                let mut fragments = vec![MarkFragment::default(); i(6).max(0) as usize];
                let n = self.cl.re.mark_fragments(&points, projection, &mut point_buffer, &mut fragments);
                let n = (n.max(0) as usize).min(fragments.len());
                let used = fragments[..n]
                    .iter()
                    .map(|fr| (fr.first_point + fr.num_points).max(0) as usize)
                    .max()
                    .unwrap_or(0)
                    .min(point_buffer.len());
                for (k, p) in point_buffer[..used].iter().enumerate() {
                    vm.write_vec3(i(5) + 12 * k as i32, *p)?;
                }
                for (k, fr) in fragments[..n].iter().enumerate() {
                    vm.write_pod(i(7) + 8 * k as i32, fr)?;
                }
                n as i32
            }
            CG_S_STARTSOUND => {
                let origin = if i(1) == 0 { None } else { Some(vm.read_vec3(i(1))?) };
                self.cl.snd.start_sound(self.com, origin, i(2), i(3), i(4))?;
                0
            }
            CG_S_CLEARLOOPINGSOUNDS => {
                self.cl.snd.clear_looping_sounds(i(1) != 0);
                0
            }
            CG_S_ADDLOOPINGSOUND | CG_S_ADDREALLOOPINGSOUND => {
                let (origin, velocity) = (vec_arg(vm, i(2))?, vec_arg(vm, i(3))?);
                if a.num() == CG_S_ADDLOOPINGSOUND {
                    self.s_add_looping_sound(i(1), origin, velocity, i(4))?;
                } else {
                    self.cl.snd.add_real_looping_sound(self.com, i(1), origin, velocity, i(4))?;
                }
                0
            }
            CG_S_STOPLOOPINGSOUND => {
                self.cl.snd.stop_looping_sound(i(1));
                0
            }
            CG_S_UPDATEENTITYPOSITION => {
                let origin = vec_arg(vm, i(2))?;
                self.cl.snd.update_entity_position(i(1), origin)?;
                0
            }
            CG_S_RESPATIALIZE => {
                let origin = vec_arg(vm, i(2))?;
                let axis: [Vec3; 3] = [vm.read_vec3(i(3))?, vm.read_vec3(i(3) + 12)?, vm.read_vec3(i(3) + 24)?];
                self.cl.snd.respatialize(i(1), origin, axis, i(4));
                0
            }
            CG_R_LOADWORLDMAP => {
                let name = str_arg(vm, i(1))?;
                self.cl.re.load_world(self.com, &name)?;
                0
            }
            CG_R_REGISTERSHADER => self.cl.re.register_shader(self.com, &str_arg(vm, i(1))?)?,
            CG_R_LIGHTFORPOINT => {
                let p = vec_arg(vm, i(1))?;
                match self.cl.re.light_for_point(p) {
                    Some((ambient, directed, dir)) => {
                        vm.write_vec3(i(2), ambient)?;
                        vm.write_vec3(i(3), directed)?;
                        vm.write_vec3(i(4), dir)?;
                        1
                    }
                    None => 0,
                }
            }
            CG_R_ADDADDITIVELIGHTTOSCENE => {
                let org = vec_arg(vm, i(1))?;
                self.cl.re.add_additive_light_to_scene(org, f(2), f(3), f(4), f(5));
                0
            }
            CG_GETGAMESTATE => {
                // CL_GetGameState
                let gs = self.cl.cl.game_state.to_c_layout();
                vm.write_bytes(i(1), &gs)?;
                0
            }
            CG_GETCURRENTSNAPSHOTNUMBER => {
                let (number, server_time) = self.cl.get_current_snapshot_number();
                vm.write_i32(i(1), number)?;
                vm.write_i32(i(2), server_time)?;
                0
            }
            CG_GETSNAPSHOT => {
                let mut snap = Box::<Snapshot>::default();
                if self.cl.get_snapshot(i(1), &mut snap)? {
                    vm.write_pod(i(2), &*snap)?;
                    1
                } else {
                    0
                }
            }
            CG_GETSERVERCOMMAND => self.get_server_command(i(1))? as i32,
            CG_GETCURRENTCMDNUMBER => self.cl.cl.cmd_number,
            CG_GETUSERCMD => match self.cl.get_user_cmd(i(1))? {
                Some(cmd) => {
                    vm.write_pod(i(2), &cmd)?;
                    1
                }
                None => 0,
            },
            CG_SETUSERCMDVALUE => {
                self.cl.set_user_cmd_value(i(1), f(2));
                0
            }
            CG_KEY_GETKEY => {
                let binding = str_arg(vm, i(1))?;
                self.cl.keys.get_key(&binding)
            }
            CG_ACOS => traps::float_as_int(q_acos(f(1))),
            CG_SNAPVECTOR => {
                // Sys_SnapVector: rint() on each component
                let v = vm.read_vec3(i(1))?;
                vm.write_vec3(i(1), Vec3::new(v[0].round_ties_even(), v[1].round_ties_even(), v[2].round_ties_even()))?;
                0
            }
            CG_GET_ENTITY_TOKEN => {
                let token = self.cl.re.get_entity_token();
                vm.write_cstr(i(1), token.as_deref().unwrap_or(""), i(2).max(0) as usize)?;
                token.is_some() as i32
            }
            CG_R_INPVS => {
                let (p1, p2) = (vec_arg(vm, i(1))?, vec_arg(vm, i(2))?);
                self.cl.re.in_pvs(p1, p2) as i32
            }
            n => q3_common::drop_error!("Bad cgame system trap: {n}"),
        })
    }

    /// `CL_AddCgameCommand`: a command the cgame handles, known to the
    /// console for completion and forwarded to `CG_CONSOLE_COMMAND`.
    pub(crate) fn add_cgame_command(&mut self, name: &str) {
        self.com.cmds.add(name, None);
    }

    /// `Cmd_RemoveCommand` for the cgame. ioq3 fix (`Cmd_RemoveCommandSafe`):
    /// the cgame may only remove its own commands.
    pub(crate) fn remove_cgame_command(&mut self, name: &str) -> Q3Result<()> {
        match self.com.cmds.lookup(name) {
            q3_common::cmd::Lookup::Handler(_) => {
                q3_common::drop_error!("Restricted source tried to remove system command \"{name}\"")
            }
            q3_common::cmd::Lookup::Forward => self.com.cmds.remove(name),
            q3_common::cmd::Lookup::NotFound => {}
        }
        Ok(())
    }

    /// `S_AddLoopingSound` with the client's frame count.
    pub(crate) fn s_add_looping_sound(&mut self, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32) -> Q3Result<()> {
        let framecount = self.cl.cls.framecount;
        self.cl.snd.add_looping_sound(self.com, entity_num, origin, velocity, sfx, framecount)
    }

    /// `CL_CM_LoadMap`: adds default parameters that the cgame doesn't need
    /// to know about.
    pub(crate) fn cm_load_map(&mut self, mapname: &str) -> Q3Result<()> {
        let fs = &mut self.com.fs;
        self.com.cm.load_map(mapname, true, |name| fs.read_file(name))?;
        Ok(())
    }

    /// `CL_ConfigstringModified`: a `cs <index> <string>` server command.
    fn configstring_modified(&mut self) -> Q3Result<()> {
        let index = q3_shared::strings::atoi(self.com.args.argv(1));
        if index < 0 || index as usize >= MAX_CONFIGSTRINGS {
            // ioq3: name the bad index
            q3_common::drop_error!("CL_ConfigstringModified: bad index {index}");
        }
        let index = index as usize;
        // get everything after "cs <num>"
        let s = self.com.args.args_from(2);
        let gs = &mut self.cl.cl.game_state;
        if gs.get(index) == s {
            return Ok(()); // unchanged
        }
        // the new gameState_t must fit, leaving the first 0 for
        // uninitialized strings
        let mut data_count = 1usize;
        for (k, old) in gs.strings.iter().enumerate().take(MAX_CONFIGSTRINGS) {
            let len = if k == index { s.chars().count() } else { old.chars().count() };
            if len == 0 {
                continue;
            }
            if len + 1 + data_count > MAX_GAMESTATE_CHARS {
                q3_common::drop_error!("MAX_GAMESTATE_CHARS exceeded");
            }
            data_count += len + 1;
        }
        gs.strings[index] = s;
        if index == CS_SYSTEMINFO {
            // parse serverId and other cvars
            self.system_info_changed()?;
        }
        Ok(())
    }

    /// `CL_GetServerCommand`: sets up argc/argv for the given command;
    /// false if the cgame should ignore it.
    pub(crate) fn get_server_command(&mut self, server_command_number: i32) -> Q3Result<bool> {
        let clc = &mut self.cl.clc;
        // if we have irretrievably lost a reliable command, drop the
        // connection
        if server_command_number <= clc.server_command_sequence - MAX_RELIABLE_COMMANDS as i32 {
            // when a demo record was started after the client got a whole
            // bunch of reliable commands then the client never got those
            // first reliable commands
            if clc.demoplaying {
                return Ok(false);
            }
            q3_common::drop_error!("CL_GetServerCommand: a reliable command was cycled out");
        }
        if server_command_number > clc.server_command_sequence {
            q3_common::drop_error!("CL_GetServerCommand: requested a command not received");
        }
        let mut s = clc.server_commands[server_command_number as usize & (MAX_RELIABLE_COMMANDS - 1)].clone();
        clc.last_executed_server_command = server_command_number;

        com_dprintf!("serverCommand: {} : {}\n", server_command_number, s);

        loop {
            self.com.tokenize(&s);
            let cmd = self.com.args.argv(0).to_owned();
            match cmd.as_str() {
                "disconnect" => {
                    // allow the server to indicate why they were
                    // disconnected (ioq3 message wording)
                    let msg = if self.com.args.argc() >= 2 {
                        format!("Server disconnected - {}", self.com.args.argv(1))
                    } else {
                        "Server disconnected".to_owned()
                    };
                    return Err(ComError::new(ErrorKind::ServerDisconnect, msg));
                }
                "bcs0" => {
                    let text = format!("cs {} \"{}", self.com.args.argv(1), self.com.args.argv(2));
                    let text = q3_shared::strings::truncate(&text, BIG_INFO_STRING - 1).to_owned();
                    BIG_CONFIG_STRING.with(|b| *b.borrow_mut() = text);
                    return Ok(false);
                }
                "bcs1" | "bcs2" => {
                    let piece = self.com.args.argv(2).to_owned();
                    let last = cmd == "bcs2";
                    let full = BIG_CONFIG_STRING.with(|b| {
                        let mut b = b.borrow_mut();
                        let extra = usize::from(last);
                        if b.chars().count() + piece.chars().count() + extra >= BIG_INFO_STRING {
                            return Err(ComError::drop("bcs exceeded BIG_INFO_STRING"));
                        }
                        b.push_str(&piece);
                        if last {
                            b.push('"');
                        }
                        Ok(b.clone())
                    })?;
                    if !last {
                        return Ok(false);
                    }
                    s = full;
                    continue; // rescan
                }
                "cs" => {
                    self.configstring_modified()?;
                    // reparse the string, because CL_ConfigstringModified
                    // may have done another Cmd_TokenizeString()
                    self.com.tokenize(&s);
                    return Ok(true);
                }
                "map_restart" => {
                    // clear notify lines and outgoing commands before
                    // passing the restart to the cgame
                    self.cl.con.clear_notify();
                    self.cl.cl.cmds = [Default::default(); CMD_BACKUP];
                    // ioq3 fix: reparse in case the console tokenized
                    self.com.tokenize(&s);
                    return Ok(true);
                }
                "clientLevelShot" => {
                    // used during development to generate 128*128
                    // screenshots from the intermission point of levels;
                    // don't do it if we aren't running the server locally,
                    // otherwise malicious remote servers could overwrite
                    // the existing thumbnails
                    if self.com.cvars.variable_integer("sv_running") == 0 {
                        return Ok(false);
                    }
                    self.con_close();
                    // take a special screenshot next frame
                    self.com.cbuf.add_text("wait ; wait ; wait ; wait ; screenshot levelshot\n");
                    self.com.tokenize(&s);
                    return Ok(true);
                }
                // the cgame can now act on the command
                _ => return Ok(true),
            }
        }
    }

    /// `CL_InitCGame`: loads the cgame (native or `vm/cgame.qvm`, see
    /// [`crate::modules`]) and calls `CG_INIT`.
    pub fn init_cgame(&mut self) -> Q3Result<()> {
        let t1 = self.com.milliseconds();

        // put away the console
        self.con_close();

        // find the current mapname
        let info = self.cl.cl.game_state.get(CS_SERVERINFO);
        let mapname = q3_shared::info::value_for_key(info, "mapname");
        self.cl.cl.mapname = format!("maps/{mapname}.bsp");

        let Some(module) = self.create_module::<CgameKind>()? else {
            q3_common::drop_error!("VM_Create on cgame failed");
        };
        self.cl.cgvm = Some(module);
        self.cl.cls.state = ConnState::Loading;

        // init for this gamestate; use the lastExecutedServerCommand instead
        // of the serverCommandSequence, otherwise server commands sent just
        // before a gamestate are dropped
        let clc = &self.cl.clc;
        let args = [cg_exports::CG_INIT, clc.server_message_sequence, clc.last_executed_server_command, clc.client_num];
        self.call_cgame(&args)?;

        // we will send a usercmd this frame, which will cause the server to
        // send us the first snapshot
        self.cl.cls.state = ConnState::Primed;

        let t2 = self.com.milliseconds();
        com_printf!("CL_InitCGame: {:5.2} seconds\n", f64::from(t2 - t1) / 1000.0);

        // have the renderer touch all its images, so they are present on
        // the card even if the driver does deferred loading
        self.cl.re.end_registration(self.com)?;

        // clear anything that got printed
        self.cl.con.clear_notify();
        Ok(())
    }

    /// `CL_ShutdownCGame`.
    pub fn shutdown_cgame(&mut self) -> Q3Result<()> {
        self.cl.cls.key_catchers &= !KEYCATCH_CGAME;
        self.cl.cls.cgame_started = false;
        if self.cl.cgvm.is_none() {
            return Ok(());
        }
        let r = self.call_cgame(&[cg_exports::CG_SHUTDOWN]);
        self.cl.cgvm = None;
        r.map(|_| ())
    }

    /// `CL_GameCommand`: lets the cgame claim the current console command.
    pub fn cgame_command(&mut self) -> Q3Result<bool> {
        if self.cl.cgvm.is_none() {
            return Ok(false);
        }
        Ok(self.call_cgame(&[cg_exports::CG_CONSOLE_COMMAND])? != 0)
    }

    /// `CL_CGameRendering`: `CG_DRAW_ACTIVE_FRAME`.
    pub fn cgame_rendering(&mut self, stereo: StereoFrame) -> Q3Result<()> {
        let stereo = match stereo {
            StereoFrame::Center => 0,
            StereoFrame::Left => 1,
            StereoFrame::Right => 2,
        };
        let args = [cg_exports::CG_DRAW_ACTIVE_FRAME, self.cl.cl.server_time, stereo, self.cl.clc.demoplaying as i32];
        self.call_cgame(&args)?;
        Ok(())
    }

    /// `CL_AdjustTimeDelta`: adjusts the client's view of server time.
    ///
    /// We attempt to have `cl.serverTime` exactly equal the server's view
    /// of time plus the timeNudge, but with variable latencies over the
    /// internet it will often need to drift a bit to match conditions.
    /// Adjustments are only made when a new snapshot arrives with a rational
    /// latency, which keeps the adjustment process framerate independent and
    /// prevents massive overadjustment during times of significant packet
    /// loss or bursted delayed packets.
    fn adjust_time_delta(&mut self) {
        self.cl.cl.new_snapshots = false;
        // the delta never drifts when replaying a demo
        if self.cl.clc.demoplaying {
            return;
        }
        let show = self.com.cvars.variable_integer("cl_showTimeDelta") != 0;
        let timescale = self.com.cvars.variable_value("timescale");
        let cl = &mut self.cl.cl;
        let realtime = self.cl.cls.realtime;

        let new_delta = cl.snap.server_time - realtime;
        let delta_delta = (new_delta - cl.server_time_delta).abs();

        if delta_delta > RESET_TIME {
            // the current time is WAY off, just correct to the current value
            cl.server_time_delta = new_delta;
            cl.old_server_time = cl.snap.server_time; // FIXME: is this a problem for cgame?
            cl.server_time = cl.snap.server_time;
            if show {
                com_printf!("<RESET> ");
            }
        } else if delta_delta > 100 {
            // fast adjust, cut the difference in half
            if show {
                com_printf!("<FAST> ");
            }
            cl.server_time_delta = (cl.server_time_delta + new_delta) >> 1;
        } else {
            // slow drift adjust, only move 1 or 2 msec; if any of the frames
            // between this and the previous snapshot had to be
            // extrapolated, nudge our sense of time back a little (the
            // granularity of +1 / -2 is too high for timescale modified
            // frametimes)
            if timescale == 0.0 || timescale == 1.0 {
                if cl.extrapolated_snapshot {
                    cl.extrapolated_snapshot = false;
                    cl.server_time_delta -= 2;
                } else {
                    // otherwise, move our sense of time forward to minimize
                    // total latency
                    cl.server_time_delta += 1;
                }
            }
        }
        if show {
            com_printf!("{} ", cl.server_time_delta);
        }
    }

    /// `CL_FirstSnapshot`.
    fn first_snapshot(&mut self) {
        // ignore snapshots that don't have entities
        if self.cl.cl.snap.snap_flags & SNAPFLAG_NOT_ACTIVE != 0 {
            return;
        }
        self.cl.cls.state = ConnState::Active;

        // set the timedelta so we are exactly on this first frame
        let cl = &mut self.cl.cl;
        cl.server_time_delta = cl.snap.server_time - self.cl.cls.realtime;
        cl.old_server_time = cl.snap.server_time;
        self.cl.clc.time_demo_base_time = cl.snap.server_time;

        // if this is the first frame of active play, execute the contents
        // of activeAction now; this is to allow scripting a timedemo to
        // start right after loading
        let action = self.com.cvars.variable_string("activeAction");
        if !action.is_empty() {
            self.com.cbuf.add_text(&action);
            self.com.cvars.set("activeAction", "");
        }
    }

    /// `CL_SetCGameTime`: advances `cl.serverTime` from the snapshots.
    pub fn set_cgame_time(&mut self) -> Q3Result<()> {
        // getting a valid frame message ends the connection process
        if self.cl.cls.state != ConnState::Active {
            if self.cl.cls.state != ConnState::Primed {
                return Ok(());
            }
            if self.cl.clc.demoplaying {
                // we shouldn't get the first snapshot on the same frame as
                // the gamestate, because it causes a bad time skip
                if !self.cl.clc.first_demo_frame_skipped {
                    self.cl.clc.first_demo_frame_skipped = true;
                    return Ok(());
                }
                self.read_demo_message()?;
            }
            if self.cl.cl.new_snapshots {
                self.cl.cl.new_snapshots = false;
                self.first_snapshot();
            }
            if self.cl.cls.state != ConnState::Active {
                return Ok(());
            }
        }

        // if we have gotten to this point, cl.snap is guaranteed to be valid
        if !self.cl.cl.snap.valid {
            q3_common::drop_error!("CL_SetCGameTime: !cl.snap.valid");
        }

        // allow pause in single player
        let cv = &self.com.cvars;
        if cv.variable_integer("sv_paused") != 0
            && cv.variable_integer("cl_paused") != 0
            && cv.variable_integer("sv_running") != 0
        {
            return Ok(()); // paused
        }

        if self.cl.cl.snap.server_time < self.cl.cl.old_frame_server_time {
            q3_common::drop_error!("cl.snap.serverTime < cl.oldFrameServerTime");
        }
        self.cl.cl.old_frame_server_time = self.cl.cl.snap.server_time;

        // get our current view of time
        let demoplaying = self.cl.clc.demoplaying;
        if demoplaying && self.com.cvars.variable_integer("cl_freezeDemo") != 0 {
            // cl_freezeDemo is used to lock a demo in place for single
            // frame advances
        } else {
            // cl_timeNudge is a user adjustable cvar that allows more or
            // less latency to be added in the interest of better smoothness
            // or better responsiveness
            let tn = self.com.cvars.variable_integer("cl_timeNudge").clamp(-30, 30);
            let realtime = self.cl.cls.realtime;
            let cl = &mut self.cl.cl;
            cl.server_time = realtime + cl.server_time_delta - tn;

            // guarantee that time will never flow backwards, even if
            // serverTimeDelta made an adjustment or cl_timeNudge was changed
            if cl.server_time < cl.old_server_time {
                cl.server_time = cl.old_server_time;
            }
            cl.old_server_time = cl.server_time;

            // note if we are almost past the latest frame (without
            // timeNudge), so we will try and adjust back a bit when the next
            // snapshot arrives
            if realtime + cl.server_time_delta >= cl.snap.server_time - 5 {
                cl.extrapolated_snapshot = true;
            }
        }

        // if we have gotten new snapshots, drift serverTimeDelta; don't do
        // this every frame, or a period of packet loss would make a huge
        // adjustment
        if self.cl.cl.new_snapshots {
            self.adjust_time_delta();
        }

        if !demoplaying {
            return Ok(());
        }

        // if we are playing a demo back, we can just keep reading messages
        // from the demo file until the cgame definitely has valid snapshots
        // to interpolate between

        // a timedemo will always use a deterministic set of time samples no
        // matter what speed machine it is run on, while a normal demo may
        // have different time samples each time it is played back
        if self.com.cvars.variable_integer("timedemo") != 0 {
            let now = self.com.milliseconds();
            if self.cl.clc.time_demo_start == 0 {
                self.cl.clc.time_demo_start = now;
            } else if self.cl.clc.time_demo_durations.len() < crate::TIME_DEMO_MAX_DURATIONS {
                // ioq3: each frame's duration, for the stats at the end
                let d = now - self.cl.clc.time_demo_last_frame;
                self.cl.clc.time_demo_durations.push(d.clamp(0, i32::from(u16::MAX)) as u16);
            }
            self.cl.clc.time_demo_last_frame = now;
            self.cl.clc.time_demo_frames += 1;
            self.cl.cl.server_time = self.cl.clc.time_demo_base_time + self.cl.clc.time_demo_frames * 50;
        }

        while self.cl.cl.server_time >= self.cl.cl.snap.server_time {
            // feed another message, which should change the contents of
            // cl.snap
            self.read_demo_message()?;
            if self.cl.cls.state != ConnState::Active {
                return Ok(()); // end of demo
            }
        }
        Ok(())
    }

    /// `VM_Call( cgvm, ... )`; 0 when the cgame isn't loaded.
    pub fn call_cgame(&mut self, args: &[i32]) -> Q3Result<i32> {
        self.call_vm(VmKind::Cgame, args)
    }
}

impl Client {
    /// `CL_GetUserCmd`: `cl.cmds[cmd_number]`, `None` if it has been
    /// overwritten in the wrapping buffer.
    pub fn get_user_cmd(&self, cmd_number: i32) -> Q3Result<Option<q3_shared::state::UserCmd>> {
        // cmds[cmdNumber] is the last properly generated command;
        // can't return anything that we haven't created yet
        if cmd_number > self.cl.cmd_number {
            q3_common::drop_error!("CL_GetUserCmd: {} >= {}", cmd_number, self.cl.cmd_number);
        }
        // the usercmd has been overwritten in the wrapping buffer because it
        // is too far out of date
        if cmd_number <= self.cl.cmd_number - CMD_BACKUP as i32 {
            return Ok(None);
        }
        Ok(Some(self.cl.cmds[(cmd_number & CMD_MASK) as usize]))
    }

    /// `CL_GetParseEntityState`.
    pub fn get_parse_entity_state(&self, parse_entity_number: i32) -> Q3Result<Option<EntityState>> {
        // can't return anything that hasn't been parsed yet
        if parse_entity_number >= self.cl.parse_entities_num {
            q3_common::drop_error!(
                "CL_GetParseEntityState: {} >= {}",
                parse_entity_number,
                self.cl.parse_entities_num
            );
        }
        // can't return anything that has been overwritten in the circular
        // buffer
        if parse_entity_number <= self.cl.parse_entities_num - MAX_PARSE_ENTITIES as i32 {
            return Ok(None);
        }
        Ok(Some(self.cl.parse_entities[parse_entity_number as usize & (MAX_PARSE_ENTITIES - 1)]))
    }

    /// `CL_GetCurrentSnapshotNumber`: `(snapshotNumber, serverTime)` of the
    /// latest snapshot.
    pub fn get_current_snapshot_number(&self) -> (i32, i32) {
        (self.cl.snap.message_num, self.cl.snap.server_time)
    }

    /// `CL_SetUserCmdValue`: the cgame's weapon and sensitivity scale.
    pub fn set_user_cmd_value(&mut self, user_cmd_value: i32, sensitivity_scale: f32) {
        self.cl.cgame_user_cmd_value = user_cmd_value;
        self.cl.cgame_sensitivity = sensitivity_scale;
    }

    /// `CL_GetSnapshot`: fills `snap` with the cgame's view of snapshot
    /// `snapshot_number`; false if it is gone or invalid.
    pub fn get_snapshot(&self, snapshot_number: i32, snap: &mut Snapshot) -> Q3Result<bool> {
        let cl = &self.cl;
        if snapshot_number > cl.snap.message_num {
            q3_common::drop_error!("CL_GetSnapshot: snapshotNumber > cl.snapshot.messageNum");
        }
        // if the frame has fallen out of the circular buffer, we can't
        // return it
        if cl.snap.message_num - snapshot_number >= PACKET_BACKUP as i32 {
            return Ok(false);
        }
        // if the frame is not valid, we can't return it
        let cl_snap = &cl.snapshots[(snapshot_number & PACKET_MASK) as usize];
        if !cl_snap.valid {
            return Ok(false);
        }
        // if the entities in the frame have fallen out of their circular
        // buffer, we can't return it
        if cl.parse_entities_num - cl_snap.parse_entities_num >= MAX_PARSE_ENTITIES as i32 {
            return Ok(false);
        }

        snap.num_server_commands = 0;
        snap.snap_flags = cl_snap.snap_flags;
        snap.server_command_sequence = cl_snap.server_command_num;
        snap.ping = cl_snap.ping;
        snap.server_time = cl_snap.server_time;
        snap.areamask = cl_snap.areamask;
        snap.ps = cl_snap.ps;
        let mut count = cl_snap.num_entities.max(0) as usize;
        if count > MAX_ENTITIES_IN_SNAPSHOT {
            com_dprintf!("CL_GetSnapshot: truncated {} entities to {}\n", count, MAX_ENTITIES_IN_SNAPSHOT);
            count = MAX_ENTITIES_IN_SNAPSHOT;
        }
        snap.num_entities = count as i32;
        for (k, e) in snap.entities[..count].iter_mut().enumerate() {
            *e = cl.parse_entities[(cl_snap.parse_entities_num as usize + k) & (MAX_PARSE_ENTITIES - 1)];
        }
        // FIXME: configstring changes and server commands!!!
        Ok(true)
    }
}

/// `Cvar_Register` for a module: creates the cvar and, if given, binds
/// `vm_cvar` to it and fills it.
pub(crate) fn vm_cvar_register(
    cvars: &mut Cvars,
    vm_cvar: Option<&mut VmCvar>,
    name: &str,
    default: &str,
    flags: i32,
) -> Q3Result<()> {
    let cv = cvars.get(name, default, flags as u32);
    let Some(v) = vm_cvar else { return Ok(()) };
    v.handle = cvars.handle_of(&cv) as i32;
    v.modification_count = -1;
    vm_cvar_update(cvars, v)?;
    Ok(())
}

/// `Cvar_Update`: refreshes `v` if its cvar changed; true if it did.
pub(crate) fn vm_cvar_update(cvars: &Cvars, v: &mut VmCvar) -> Q3Result<bool> {
    let cv = cvars.by_handle(v.handle)?;
    if v.modification_count == cv.modification_count() {
        return Ok(false); // variable might have been cleared by a cvar_restart
    }
    let s = cv.string();
    if s.len() + 1 > MAX_CVAR_VALUE_STRING {
        com_dprintf!("Cvar_Update: src {} length {} exceeds MAX_CVAR_VALUE_STRING\n", s, s.len());
    }
    v.modification_count = cv.modification_count();
    v.value = cv.value();
    v.integer = cv.integer();
    v.string = q3_shared::strings::truncate(&s, VmCvar::MAX_STRING).to_owned();
    Ok(true)
}

/// Writes `v` as a C `vmCvar_t` at `addr`.
fn write_vm_cvar(vm: &mut Vm, addr: i32, v: &VmCvar) -> Q3Result<()> {
    vm.write_i32(addr, v.handle)?;
    vm.write_i32(addr + 4, v.modification_count)?;
    vm.write_f32(addr + 8, v.value)?;
    vm.write_i32(addr + 12, v.integer)?;
    vm.write_cstr(addr + 16, &v.string, MAX_CVAR_VALUE_STRING)
}

/// The system calls the cgame and ui both make (under different numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommonCall {
    Print,
    Error,
    Milliseconds,
    CvarRegister,
    CvarUpdate,
    CvarSet,
    CvarStringBuffer,
    Argc,
    Argv,
    FsFOpenFile,
    FsRead,
    FsWrite,
    FsFCloseFile,
    FsSeek,
    /// `SCR_UpdateScreen`, re-entering the calling VM.
    UpdateScreen(VmKind),
    RRegisterModel,
    RRegisterSkin,
    RRegisterShaderNoMip,
    RRegisterFont,
    RClearScene,
    RAddRefEntityToScene,
    RAddPolyToScene,
    RAddPolysToScene,
    RAddLightToScene,
    RRenderScene,
    RSetColor,
    RDrawStretchPic,
    RModelBounds,
    RLerpTag,
    RRemapShader,
    SRegisterSound,
    SStartLocalSound,
    SStartBackgroundTrack,
    SStopBackgroundTrack,
    KeyIsDown,
    KeyGetCatcher,
    KeySetCatcher,
    GetGlconfig,
    MemoryRemaining,
    RealTime,
    CinPlayCinematic,
    CinStopCinematic,
    CinRunCinematic,
    CinDrawCinematic,
    CinSetExtents,
    Memset,
    Memcpy,
    Strncpy,
    Sin,
    Cos,
    Atan2,
    Sqrt,
    Floor,
    Ceil,
}

impl CommonCall {
    fn kind(self) -> VmKind {
        match self {
            CommonCall::UpdateScreen(kind) => kind,
            _ => VmKind::Cgame,
        }
    }
}

/// The botlib precompiler traps (`PC_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PcCall {
    AddGlobalDefine,
    LoadSource,
    FreeSource,
    ReadToken,
    SourceFileAndLine,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_sizes() {
        assert_eq!(size_of::<q3_shared::state::PlayerState>(), 468);
        assert_eq!(size_of::<EntityState>(), 208);
    }

    #[test]
    fn vm_cvars() {
        let mut cvars = Cvars::new();
        let mut v = VmCvar::default();
        vm_cvar_register(&mut cvars, Some(&mut v), "test_cv", "12.5", 0).unwrap();
        assert_eq!((v.value, v.integer, v.string.as_str()), (12.5, 12, "12.5"));
        assert!(!vm_cvar_update(&cvars, &mut v).unwrap());
        cvars.set("test_cv", &"x".repeat(300));
        assert!(vm_cvar_update(&cvars, &mut v).unwrap());
        assert_eq!(v.string.len(), VmCvar::MAX_STRING);
        vm_cvar_register(&mut cvars, None, "test_cv2", "1", 0).unwrap();
        assert_eq!(cvars.variable_integer("test_cv2"), 1);
    }

    #[test]
    fn acos() {
        assert_eq!(q_acos(-1.0), std::f32::consts::PI);
        assert!((q_acos(0.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn placeholder_loads() {
        let vm = placeholder_vm();
        assert_eq!(vm.name(), PLACEHOLDER_NAME);
    }
}

#[cfg(test)]
mod retail_tests {
    use super::*;
    use crate::ui::retail_tests::{retail_common, test_client};

    #[test]
    fn cgame_qvm_console_command() {
        let Some(mut com) = retail_common() else { return };
        let mut cl = test_client();
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        let image = ctx.com.fs.read_file("vm/cgame.qvm").expect("vm/cgame.qvm");
        ctx.cl.cgvm = Some(Module::Qvm(Vm::load("cgame", &image).unwrap()));

        // CG_ConsoleCommand reads the command through CG_ARGV
        ctx.com.tokenize("no_such_cgame_command");
        assert!(!ctx.cgame_command().unwrap());
        assert!(ctx.cl.cgvm.is_some());
        ctx.cl.cgvm = None;
        assert!(!ctx.cgame_command().unwrap());
    }

    #[test]
    fn server_commands() {
        let Some(mut com) = retail_common() else { return };
        let mut cl = test_client();
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        let cmds = ["print \"hi\"", "bcs0 5 \"abc", "bcs1 5 def", "bcs2 5 ghi", "disconnect bye"];
        for (k, c) in cmds.iter().enumerate() {
            ctx.cl.clc.server_commands[k + 1] = (*c).to_owned();
        }
        ctx.cl.clc.server_command_sequence = cmds.len() as i32;
        assert!(ctx.get_server_command(1).unwrap());
        assert_eq!(ctx.com.args.argv(0), "print");
        assert!(!ctx.get_server_command(2).unwrap());
        assert!(!ctx.get_server_command(3).unwrap());
        assert!(ctx.get_server_command(4).unwrap());
        assert_eq!(ctx.cl.cl.game_state.get(5), "abcdefghi");
        assert_eq!(ctx.com.args.argv(0), "cs");
        let e = ctx.get_server_command(5).unwrap_err();
        assert_eq!(e.kind, ErrorKind::ServerDisconnect);
        assert!(ctx.get_server_command(6).is_err());
    }

    #[test]
    fn snapshots_and_cmds() {
        let mut cl = test_client();
        cl.cl.snap.message_num = 10;
        cl.cl.snapshots[10].valid = true;
        cl.cl.snapshots[10].num_entities = 2;
        cl.cl.snapshots[10].parse_entities_num = 5;
        cl.cl.parse_entities[6].number = 42;
        cl.cl.parse_entities_num = 7;
        let mut snap = Box::<Snapshot>::default();
        assert!(cl.get_snapshot(10, &mut snap).unwrap());
        assert_eq!(snap.num_entities, 2);
        assert_eq!(snap.entities[1].number, 42);
        assert!(!cl.get_snapshot(9, &mut snap).unwrap());
        assert!(cl.get_snapshot(11, &mut snap).is_err());
        assert_eq!(cl.get_parse_entity_state(6).unwrap().unwrap().number, 42);
        assert!(cl.get_parse_entity_state(7).is_err());
        cl.cl.cmd_number = 100;
        assert!(cl.get_user_cmd(100).unwrap().is_some());
        assert!(cl.get_user_cmd(36).unwrap().is_none());
        assert!(cl.get_user_cmd(101).is_err());
    }
}
