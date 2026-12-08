//! The cgame and ui modules: QVM or native Rust.
//!
//! ioq3's `VM_Create` loads a module either as bytecode or as a native
//! library, chosen by the `vm_cgame` / `vm_ui` cvars. Here a module is a
//! [`Module`]: a QVM ([`q3_vm::Vm`]) or a native [`CgameExport`] /
//! [`UiExport`] registered with [`Client::register_native_cgame`] /
//! [`Client::register_native_ui`]. The default (0) selects a built-in
//! baseq3 module when available. Mods override individual modules with
//! bytecode. Remote pure servers require QVMs from approved PK3s.
//!
//! Every `VM_Call` goes through [`ClCtx::call_vm`] with the C argument
//! list (`CG_INIT, serverMessageNum, ...`). For a native module it is
//! decoded into the typed [`CgameExport`] / [`UiExport`] method, whose
//! imports are [`CgameImports`] / [`UiImports`] over the same [`ClCtx`]
//! functions the QVM system calls use.
//!
//! While a module runs it is taken out of its slot ([`Client::cgvm`] /
//! [`Client::uivm`]), so a nested call into it finds no module and does
//! nothing. The system calls that must re-enter the caller
//! (`trap_UpdateScreen`, the ui's `trap_Key_ClearStates` and cd key calls)
//! park it back in the slot for the nested calls: a QVM through
//! [`ClCtx::with_vm_parked`], a native module, which passes itself as
//! `this`, through [`ClCtx::with_native_parked`].

use std::ptr::NonNull;

use q3_botlib::precomp::PcToken;
use q3_cgame::{CgameExport, CgameImport, Snapshot};
use q3_common::common::real_time;
use q3_common::error::{ComError, Q3Result};
use q3_common::fs::{FsMode, FsOrigin};
use q3_shared::ExecWhen;
use q3_shared::math::Vec3;
use q3_shared::modules::{GameState, QTime, VmCvar};
use q3_shared::state::{Trace, UserCmd};
use q3_ui::{UiClientState, UiExport, UiImport};
use q3_vm::Vm;

use crate::cgame::{MEMORY_REMAINING, VmKind, cg_exports, vm_cvar_register, vm_cvar_update};
use crate::refapi::{FontInfo, GlConfig, MarkFragment, Orientation, PolyVert, RefDef, RefEntity, StereoFrame};
use crate::ui::ui_exports;
use crate::{ClCtx, Client};

/// Creates a native cgame (a fresh one at every `CL_InitCGame`).
pub type CgameFactory = Box<dyn Fn() -> Box<dyn CgameExport>>;
/// Creates a native ui (a fresh one at every `CL_InitUI`).
pub type UiFactory = Box<dyn Fn() -> Box<dyn UiExport>>;

/// A loaded cgame or ui module (`vm_t`).
pub enum Module<N: ?Sized> {
    /// Bytecode run by the interpreter.
    Qvm(Vm),
    /// A native Rust module.
    Native(Box<N>),
    /// A running native module, parked for calls nested in one of its
    /// system calls (see [`ClCtx::with_native_parked`]); only ever in a
    /// slot while that system call runs.
    Parked(Parked<N>),
}

/// The running native module behind [`Module::Parked`].
pub struct Parked<N: ?Sized>(NonNull<N>);

impl<N: ?Sized> Module<N> {
    /// The QVM, if this is one.
    pub fn qvm(&self) -> Option<&Vm> {
        match self {
            Module::Qvm(vm) => Some(vm),
            _ => None,
        }
    }

    /// Whether this is a native module.
    pub fn is_native(&self) -> bool {
        !matches!(self, Module::Qvm(_))
    }
}

/// `cgvm`.
pub type CgameModule = Module<dyn CgameExport>;
/// `uivm`.
pub type UiModule = Module<dyn UiExport>;

/// What differs between the cgame and the ui module slots.
pub(crate) trait ModuleKind {
    type Export: ?Sized + 'static;
    const KIND: VmKind;
    /// The module and the QVM name (`cgame`, `ui`).
    const NAME: &'static str;
    /// The cvar choosing native or QVM (`vm_cgame`, `vm_ui`).
    const CVAR: &'static str;
    fn slot(cl: &mut Client) -> &mut Option<Module<Self::Export>>;
    fn factory(cl: &Client) -> Option<&dyn Fn() -> Box<Self::Export>>;
    /// The `vmMain` command `args` on a native module.
    fn call_native(m: &mut Self::Export, ctx: &mut ClCtx, args: &[i32]) -> Q3Result<i32>;
}

pub(crate) struct CgameKind;
pub(crate) struct UiKind;

impl ModuleKind for CgameKind {
    type Export = dyn CgameExport;
    const KIND: VmKind = VmKind::Cgame;
    const NAME: &'static str = "cgame";
    const CVAR: &'static str = "vm_cgame";
    fn slot(cl: &mut Client) -> &mut Option<CgameModule> {
        &mut cl.cgvm
    }
    fn factory(cl: &Client) -> Option<&dyn Fn() -> Box<dyn CgameExport>> {
        cl.native_cgame.as_deref()
    }
    fn call_native(m: &mut (dyn CgameExport + 'static), ctx: &mut ClCtx, args: &[i32]) -> Q3Result<i32> {
        call_native_cgame(m, ctx, args)
    }
}

impl ModuleKind for UiKind {
    type Export = dyn UiExport;
    const KIND: VmKind = VmKind::Ui;
    const NAME: &'static str = "ui";
    const CVAR: &'static str = "vm_ui";
    fn slot(cl: &mut Client) -> &mut Option<UiModule> {
        &mut cl.uivm
    }
    fn factory(cl: &Client) -> Option<&dyn Fn() -> Box<dyn UiExport>> {
        cl.native_ui.as_deref()
    }
    fn call_native(m: &mut (dyn UiExport + 'static), ctx: &mut ClCtx, args: &[i32]) -> Q3Result<i32> {
        call_native_ui(m, ctx, args)
    }
}

impl Client {
    /// Registers the native cgame, used when `vm_cgame` is 0.
    pub fn register_native_cgame(&mut self, factory: impl Fn() -> Box<dyn CgameExport> + 'static) {
        self.native_cgame = Some(Box::new(factory));
    }

    /// Registers the native ui, used when `vm_ui` is 0.
    pub fn register_native_ui(&mut self, factory: impl Fn() -> Box<dyn UiExport> + 'static) {
        self.native_ui = Some(Box::new(factory));
    }
}

impl ClCtx<'_> {
    /// `VM_Create` for the cgame / ui: the native module if `vm_<name>` is
    /// 0, a factory is registered and no mod overrides it. Otherwise load
    /// `vm/<name>.qvm`. ioq3 fix: remote pure servers require bytecode from
    /// the server's allowed paks, including for UDP on the same host.
    pub(crate) fn create_module<K: ModuleKind>(&mut self) -> Q3Result<Option<Module<K::Export>>> {
        let remote_pure = self.cl.cls.connected_to_pure_server && !self.cl.clc.netchan.remote_address.is_local();
        if remote_pure && !self.com.fs.has_pure_pak_list() {
            q3_common::drop_error!("Pure server has no allowed PK3s for {}", K::NAME);
        }
        if self.com.cvars.variable_integer(K::CVAR) == 0
            && !remote_pure
            && !self.com.fs.mod_provides_vm(K::NAME)
            && let Some(factory) = K::factory(self.cl)
        {
            q3_shared::com_dprintf!("Loading native {} module\n", K::NAME);
            return Ok(Some(Module::Native(factory())));
        }
        let Some(image) = self.com.fs.read_file(&format!("vm/{}.qvm", K::NAME)) else {
            return Ok(None);
        };
        q3_shared::com_dprintf!("Loading vm/{}.qvm\n", K::NAME);
        Ok(Some(Module::Qvm(Vm::load(K::NAME, &image)?)))
    }

    /// `VM_Call` on the module in slot `K`; 0 when it isn't loaded. The
    /// module is taken out of the client while it runs.
    pub(crate) fn call_module<K: ModuleKind>(&mut self, args: &[i32]) -> Q3Result<i32> {
        let Some(module) = K::slot(self.cl).take() else {
            return Ok(0);
        };
        match module {
            Module::Qvm(vm) => self.call_qvm::<K>(vm, args),
            Module::Native(mut m) => {
                let r = K::call_native(&mut m, self, args);
                let slot = K::slot(self.cl);
                if slot.is_none() {
                    *slot = Some(Module::Native(m));
                }
                r
            }
            Module::Parked(p) => {
                // SAFETY: a parked pointer is only in the slot while
                // `with_native_parked` runs, which holds the module's
                // `&mut` borrow and doesn't use it meanwhile; the pointer
                // is taken out of the slot while this reborrow lives, so
                // there is never a second one.
                let m = unsafe { &mut *p.0.as_ptr() };
                let r = K::call_native(m, self, args);
                let slot = K::slot(self.cl);
                if slot.is_none() {
                    *slot = Some(Module::Parked(p));
                }
                r
            }
        }
    }

    /// Runs `f` with the running native module `this` parked in its slot,
    /// so the code `f` runs can call it (`SCR_UpdateScreen` from inside the
    /// cgame draws the loading screen with `CG_DRAW_ACTIVE_FRAME`,
    /// `Key_ClearStates` sends key events to the ui, ...). The native
    /// counterpart of [`with_vm_parked`](Self::with_vm_parked).
    pub(crate) fn with_native_parked<K: ModuleKind, R>(
        &mut self,
        this: &mut K::Export,
        f: impl FnOnce(&mut Self) -> Q3Result<R>,
    ) -> Q3Result<R> {
        let ptr = NonNull::from(this);
        *K::slot(self.cl) = Some(Module::Parked(Parked(ptr)));
        let r = f(self);
        let slot = K::slot(self.cl);
        match slot.take() {
            Some(Module::Parked(p)) if std::ptr::addr_eq(p.0.as_ptr(), ptr.as_ptr()) => r,
            other => {
                // freed (or replaced) by the nested code: the running
                // module can't continue
                *slot = other;
                r?;
                Err(ComError::drop(format!("{:?} module freed during a system call", K::KIND)))
            }
        }
    }
}

/// The `vmMain` commands of the cgame on a native module.
fn call_native_cgame(m: &mut dyn CgameExport, ctx: &mut ClCtx, args: &[i32]) -> Q3Result<i32> {
    use cg_exports::*;
    let arg = |n: usize| args.get(n).copied().unwrap_or(0);
    let imp = &mut CgameImports { ctx };
    Ok(match arg(0) {
        CG_INIT => {
            m.init(imp, arg(1), arg(2), arg(3))?;
            0
        }
        CG_SHUTDOWN => {
            m.shutdown(imp)?;
            0
        }
        CG_CONSOLE_COMMAND => m.console_command(imp)? as i32,
        CG_DRAW_ACTIVE_FRAME => {
            let stereo = match arg(2) {
                1 => StereoFrame::Left,
                2 => StereoFrame::Right,
                _ => StereoFrame::Center,
            };
            m.draw_active_frame(imp, arg(1), stereo, arg(3) != 0)?;
            0
        }
        CG_CROSSHAIR_PLAYER => m.crosshair_player(imp)?,
        CG_LAST_ATTACKER => m.last_attacker(imp)?,
        CG_KEY_EVENT => {
            m.key_event(imp, arg(1), arg(2) != 0)?;
            0
        }
        CG_MOUSE_EVENT => {
            m.mouse_event(imp, arg(1), arg(2))?;
            0
        }
        CG_EVENT_HANDLING => {
            m.event_handling(imp, arg(1))?;
            0
        }
        n => q3_common::drop_error!("vmMain: unknown cgame command {n}"),
    })
}

/// The `vmMain` commands of the ui on a native module.
fn call_native_ui(m: &mut dyn UiExport, ctx: &mut ClCtx, args: &[i32]) -> Q3Result<i32> {
    use ui_exports::*;
    let arg = |n: usize| args.get(n).copied().unwrap_or(0);
    let imp = &mut UiImports { ctx };
    Ok(match arg(0) {
        UI_GETAPIVERSION => m.get_api_version(),
        UI_INIT => {
            m.init(imp, arg(1) != 0)?;
            0
        }
        UI_SHUTDOWN => {
            m.shutdown(imp)?;
            0
        }
        UI_KEY_EVENT => {
            m.key_event(imp, arg(1), arg(2) != 0)?;
            0
        }
        UI_MOUSE_EVENT => {
            m.mouse_event(imp, arg(1), arg(2))?;
            0
        }
        UI_REFRESH => {
            m.refresh(imp, arg(1))?;
            0
        }
        UI_IS_FULLSCREEN => m.is_fullscreen(imp)? as i32,
        UI_SET_ACTIVE_MENU => {
            m.set_active_menu(imp, arg(1))?;
            0
        }
        UI_CONSOLE_COMMAND => m.console_command(imp, arg(1))? as i32,
        UI_DRAW_CONNECT_SCREEN => {
            m.draw_connect_screen(imp, arg(1) != 0)?;
            0
        }
        UI_HASUNIQUECDKEY => m.has_unique_cdkey(imp)? as i32,
        n => q3_common::drop_error!("vmMain: unknown ui command {n}"),
    })
}

/// The client's [`CgameImport`]: `CL_CgameSystemCalls` for a native
/// cgame. Shares its implementation with the QVM system calls
/// ([`crate::cgame`]).
pub struct CgameImports<'a, 'b> {
    pub ctx: &'a mut ClCtx<'b>,
}

/// The client's [`UiImport`]: `CL_UISystemCalls` for a native ui. Shares
/// its implementation with the QVM system calls ([`crate::ui`]).
pub struct UiImports<'a, 'b> {
    pub ctx: &'a mut ClCtx<'b>,
}

/// The imports the cgame and ui share (same names and signatures in both
/// traits), implemented once on [`ClCtx`].
macro_rules! common_imports {
    () => {
        fn error(&mut self, text: &str) -> ComError {
            ComError::drop(text)
        }
        fn print(&mut self, text: &str) {
            q3_shared::com_printf!("{}", text);
        }
        fn milliseconds(&mut self) -> i32 {
            self.ctx.com.milliseconds()
        }
        fn real_time(&mut self) -> (QTime, i64) {
            let (fields, secs) = real_time();
            (QTime::from_fields(fields), secs)
        }
        fn cvar_register(&mut self, vm_cvar: Option<&mut VmCvar>, name: &str, default: &str, flags: i32) -> Q3Result<()> {
            vm_cvar_register(&mut self.ctx.com.cvars, vm_cvar, name, default, flags)
        }
        fn cvar_update(&mut self, vm_cvar: &mut VmCvar) -> Q3Result<()> {
            vm_cvar_update(&self.ctx.com.cvars, vm_cvar).map(|_| ())
        }
        fn cvar_set(&mut self, name: &str, value: &str) {
            self.ctx.com.cvars.set(name, value);
        }
        fn cvar_variable_string(&mut self, name: &str) -> String {
            self.ctx.com.cvars.variable_string(name)
        }
        fn argc(&mut self) -> i32 {
            self.ctx.com.args.argc() as i32
        }
        fn argv(&mut self, n: i32) -> String {
            self.ctx.com.args.argv(n.max(0) as usize).to_owned()
        }
        fn fs_fopen_file(&mut self, qpath: &str, mode: FsMode) -> Q3Result<(i32, i32)> {
            self.ctx.com.fs.fopen_by_mode(qpath, mode)
        }
        fn fs_read(&mut self, buf: &mut [u8], f: i32) -> Q3Result<usize> {
            self.ctx.com.fs.read(buf, f)
        }
        fn fs_write(&mut self, buf: &[u8], f: i32) -> Q3Result<()> {
            self.ctx.com.fs.write(buf, f).map(|_| ())
        }
        fn fs_fclose_file(&mut self, f: i32) {
            self.ctx.com.fs.fclose(f);
        }
        fn fs_seek(&mut self, f: i32, offset: i64, origin: FsOrigin) -> Q3Result<i32> {
            self.ctx.com.fs.seek(f, offset, origin)
        }
        fn r_register_model(&mut self, name: &str) -> Q3Result<i32> {
            self.ctx.cl.re.register_model(self.ctx.com, name)
        }
        fn r_register_skin(&mut self, name: &str) -> Q3Result<i32> {
            self.ctx.cl.re.register_skin(self.ctx.com, name)
        }
        fn r_register_shader_no_mip(&mut self, name: &str) -> Q3Result<i32> {
            self.ctx.cl.re.register_shader_no_mip(self.ctx.com, name)
        }
        fn r_register_font(&mut self, name: &str, point_size: i32) -> Q3Result<Box<FontInfo>> {
            self.ctx.cl.re.register_font(self.ctx.com, name, point_size).map(Box::new)
        }
        fn r_clear_scene(&mut self) {
            self.ctx.cl.re.clear_scene();
        }
        fn r_add_ref_entity_to_scene(&mut self, re: &RefEntity) -> Q3Result<()> {
            self.ctx.cl.re.add_ref_entity_to_scene(re)
        }
        fn r_add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert]) -> Q3Result<()> {
            self.ctx.cl.re.add_poly_to_scene(shader, verts, 1)
        }
        fn r_add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
            self.ctx.cl.re.add_light_to_scene(org, intensity, r, g, b);
        }
        fn r_render_scene(&mut self, fd: &RefDef) -> Q3Result<()> {
            self.ctx.cl.re.render_scene(self.ctx.com, fd)
        }
        fn r_set_color(&mut self, rgba: Option<[f32; 4]>) {
            self.ctx.cl.re.set_color(rgba);
        }
        fn r_draw_stretch_pic(&mut self, x: f32, y: f32, w: f32, h: f32, s1: f32, t1: f32, s2: f32, t2: f32, shader: i32) {
            self.ctx.cl.re.draw_stretch_pic(x, y, w, h, s1, t1, s2, t2, shader);
        }
        fn r_model_bounds(&mut self, model: i32) -> (Vec3, Vec3) {
            self.ctx.cl.re.model_bounds(model)
        }
        fn r_remap_shader(&mut self, old_shader: &str, new_shader: &str, time_offset: &str) -> Q3Result<()> {
            self.ctx.cl.re.remap_shader(self.ctx.com, old_shader, new_shader, time_offset)
        }
        fn s_register_sound(&mut self, sample: &str, compressed: bool) -> Q3Result<i32> {
            self.ctx.cl.snd.register_sound(self.ctx.com, sample, compressed)
        }
        fn s_start_local_sound(&mut self, sfx: i32, channel_num: i32) -> Q3Result<()> {
            self.ctx.cl.snd.start_local_sound(self.ctx.com, sfx, channel_num)
        }
        fn s_start_background_track(&mut self, intro: &str, looped: &str) {
            self.ctx.cl.snd.start_background_track(self.ctx.com, intro, looped);
        }
        fn s_stop_background_track(&mut self) {
            self.ctx.cl.snd.stop_background_track();
        }
        fn key_is_down(&mut self, keynum: i32) -> bool {
            self.ctx.cl.keys.is_down(keynum)
        }
        fn key_get_catcher(&mut self) -> i32 {
            self.ctx.key_get_catcher()
        }
        fn key_set_catcher(&mut self, catcher: i32) {
            self.ctx.module_set_catcher(catcher);
        }
        fn get_glconfig(&mut self) -> GlConfig {
            self.ctx.cl.cls.glconfig
        }
        fn memory_remaining(&mut self) -> i32 {
            MEMORY_REMAINING
        }
        fn pc_add_global_define(&mut self, define: &str) -> bool {
            ClCtx::pc_add_global_define(define)
        }
        fn pc_load_source(&mut self, filename: &str) -> i32 {
            self.ctx.pc_load_source(filename)
        }
        fn pc_free_source(&mut self, handle: i32) -> bool {
            ClCtx::pc_free_source(handle)
        }
        fn pc_read_token(&mut self, handle: i32) -> Option<PcToken> {
            self.ctx.pc_read_token(handle)
        }
        fn pc_source_file_and_line(&mut self, handle: i32) -> Option<(String, i32)> {
            ClCtx::pc_source_file_and_line(handle)
        }
        fn cin_play_cinematic(&mut self, name: &str, x: i32, y: i32, w: i32, h: i32, bits: i32) -> Q3Result<i32> {
            self.ctx.cin_play_cinematic(name, x, y, w, h, bits)
        }
        fn cin_stop_cinematic(&mut self, handle: i32) -> i32 {
            self.ctx.cin_stop_cinematic(handle) as i32
        }
        fn cin_run_cinematic(&mut self, handle: i32) -> Q3Result<i32> {
            Ok(self.ctx.cin_run_cinematic(handle)? as i32)
        }
        fn cin_draw_cinematic(&mut self, handle: i32) -> Q3Result<()> {
            self.ctx.cin_draw_cinematic(handle)
        }
        fn cin_set_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32) {
            self.ctx.cin_set_extents(handle, x, y, w, h);
        }
    };
}

impl CgameImport for CgameImports<'_, '_> {
    common_imports!();

    fn args(&mut self) -> String {
        self.ctx.com.args.args()
    }
    fn send_console_command(&mut self, text: &str) {
        self.ctx.com.cbuf.add_text(text);
    }
    fn add_command(&mut self, name: &str) {
        self.ctx.add_cgame_command(name);
    }
    fn remove_command(&mut self, name: &str) -> Q3Result<()> {
        self.ctx.remove_cgame_command(name)
    }
    fn send_client_command(&mut self, text: &str) -> Q3Result<()> {
        self.ctx.cl.add_reliable_command(text)
    }
    fn update_screen(&mut self, this: &mut (dyn CgameExport + 'static)) -> Q3Result<()> {
        self.ctx.with_native_parked::<CgameKind, _>(this, |ctx| ctx.scr_update_screen())
    }
    fn cm_load_map(&mut self, name: &str) -> Q3Result<()> {
        self.ctx.cm_load_map(name)
    }
    fn cm_num_inline_models(&mut self) -> i32 {
        self.ctx.com.cm.num_inline_models() as i32
    }
    fn cm_inline_model(&mut self, index: i32) -> Q3Result<i32> {
        self.ctx.com.cm.inline_model(index)
    }
    fn cm_temp_box_model(&mut self, mins: Vec3, maxs: Vec3) -> i32 {
        self.ctx.com.cm.temp_box_model(mins, maxs, false)
    }
    fn cm_temp_capsule_model(&mut self, mins: Vec3, maxs: Vec3) -> i32 {
        self.ctx.com.cm.temp_box_model(mins, maxs, true)
    }
    fn cm_point_contents(&mut self, p: Vec3, model: i32) -> Q3Result<i32> {
        self.ctx.com.cm.point_contents(p, model)
    }
    fn cm_transformed_point_contents(&mut self, p: Vec3, model: i32, origin: Vec3, angles: Vec3) -> Q3Result<i32> {
        self.ctx.com.cm.transformed_point_contents(p, model, origin, angles)
    }
    fn cm_box_trace(&mut self, start: Vec3, end: Vec3, mins: Vec3, maxs: Vec3, model: i32, brushmask: i32) -> Q3Result<Trace> {
        self.ctx.com.cm.box_trace(start, end, mins, maxs, model, brushmask, false)
    }
    fn cm_capsule_trace(&mut self, start: Vec3, end: Vec3, mins: Vec3, maxs: Vec3, model: i32, brushmask: i32) -> Q3Result<Trace> {
        self.ctx.com.cm.box_trace(start, end, mins, maxs, model, brushmask, true)
    }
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
    ) -> Q3Result<Trace> {
        self.ctx.com.cm.transformed_box_trace(start, end, mins, maxs, model, brushmask, origin, angles, false)
    }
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
    ) -> Q3Result<Trace> {
        self.ctx.com.cm.transformed_box_trace(start, end, mins, maxs, model, brushmask, origin, angles, true)
    }
    fn cm_mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32 {
        self.ctx.cl.re.mark_fragments(points, projection, point_buffer, fragment_buffer)
    }
    fn s_start_sound(&mut self, origin: Option<Vec3>, entity_num: i32, entchannel: i32, sfx: i32) -> Q3Result<()> {
        self.ctx.cl.snd.start_sound(self.ctx.com, origin, entity_num, entchannel, sfx)
    }
    fn s_clear_looping_sounds(&mut self, killall: bool) {
        self.ctx.cl.snd.clear_looping_sounds(killall);
    }
    fn s_add_looping_sound(&mut self, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32) -> Q3Result<()> {
        self.ctx.s_add_looping_sound(entity_num, origin, velocity, sfx)
    }
    fn s_add_real_looping_sound(&mut self, entity_num: i32, origin: Vec3, velocity: Vec3, sfx: i32) -> Q3Result<()> {
        self.ctx.cl.snd.add_real_looping_sound(self.ctx.com, entity_num, origin, velocity, sfx)
    }
    fn s_stop_looping_sound(&mut self, entity_num: i32) {
        self.ctx.cl.snd.stop_looping_sound(entity_num);
    }
    fn s_update_entity_position(&mut self, entity_num: i32, origin: Vec3) -> Q3Result<()> {
        self.ctx.cl.snd.update_entity_position(entity_num, origin)
    }
    fn s_respatialize(&mut self, entity_num: i32, origin: Vec3, axis: [Vec3; 3], inwater: i32) {
        self.ctx.cl.snd.respatialize(entity_num, origin, axis, inwater);
    }
    fn r_load_world_map(&mut self, name: &str) -> Q3Result<()> {
        self.ctx.cl.re.load_world(self.ctx.com, name)
    }
    fn r_register_shader(&mut self, name: &str) -> Q3Result<i32> {
        self.ctx.cl.re.register_shader(self.ctx.com, name)
    }
    fn r_add_polys_to_scene(&mut self, shader: i32, verts: &[PolyVert], num: i32) -> Q3Result<()> {
        self.ctx.cl.re.add_poly_to_scene(shader, verts, num)
    }
    fn r_light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
        self.ctx.cl.re.light_for_point(point)
    }
    fn r_add_additive_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
        self.ctx.cl.re.add_additive_light_to_scene(org, intensity, r, g, b);
    }
    fn r_lerp_tag(&mut self, model: i32, start_frame: i32, end_frame: i32, frac: f32, tag_name: &str) -> Option<Orientation> {
        self.ctx.cl.re.lerp_tag(model, start_frame, end_frame, frac, tag_name)
    }
    fn r_in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
        self.ctx.cl.re.in_pvs(p1, p2)
    }
    fn get_entity_token(&mut self) -> Option<String> {
        self.ctx.cl.re.get_entity_token()
    }
    fn get_game_state(&mut self) -> GameState {
        self.ctx.cl.cl.game_state.clone()
    }
    fn get_current_snapshot_number(&mut self) -> (i32, i32) {
        self.ctx.cl.get_current_snapshot_number()
    }
    fn get_snapshot(&mut self, snapshot_number: i32, snapshot: &mut Snapshot) -> Q3Result<bool> {
        self.ctx.cl.get_snapshot(snapshot_number, snapshot)
    }
    fn get_server_command(&mut self, n: i32) -> Q3Result<bool> {
        self.ctx.get_server_command(n)
    }
    fn get_current_cmd_number(&mut self) -> i32 {
        self.ctx.cl.cl.cmd_number
    }
    fn get_user_cmd(&mut self, cmd_number: i32) -> Q3Result<Option<UserCmd>> {
        self.ctx.cl.get_user_cmd(cmd_number)
    }
    fn set_user_cmd_value(&mut self, user_cmd_value: i32, sensitivity_scale: f32) {
        self.ctx.cl.set_user_cmd_value(user_cmd_value, sensitivity_scale);
    }
    fn key_get_key(&mut self, binding: &str) -> i32 {
        self.ctx.cl.keys.get_key(binding)
    }
}

impl UiImport for UiImports<'_, '_> {
    common_imports!();

    fn cvar_variable_value(&mut self, name: &str) -> f32 {
        self.ctx.com.cvars.variable_value(name)
    }
    fn cvar_set_value(&mut self, name: &str, value: f32) {
        self.ctx.com.cvars.set_value(name, value);
    }
    fn cvar_reset(&mut self, name: &str) {
        self.ctx.com.cvars.reset(name);
    }
    fn cvar_create(&mut self, name: &str, value: &str, flags: i32) {
        self.ctx.com.cvars.get(name, value, flags as u32);
    }
    fn cvar_info_string(&mut self, bit: i32) -> String {
        self.ctx.com.cvars.info_string(bit as u32)
    }
    fn cmd_execute_text(&mut self, when: ExecWhen, text: &str) {
        self.ctx.ui_cmd_execute_text(when, text);
    }
    fn fs_get_file_list(&mut self, path: &str, extension: &str) -> Vec<String> {
        let (_, bytes) = self.ctx.com.fs.get_file_list(path, extension, usize::MAX);
        bytes.split(|&b| b == 0).filter(|s| !s.is_empty()).map(q3_shared::latin1::decode).collect()
    }
    fn cm_lerp_tag(&mut self, model: i32, start_frame: i32, end_frame: i32, frac: f32, tag_name: &str) -> Option<Orientation> {
        self.ctx.cl.re.lerp_tag(model, start_frame, end_frame, frac, tag_name)
    }
    fn update_screen(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<()> {
        self.ctx.with_native_parked::<UiKind, _>(this, |ctx| ctx.scr_update_screen())
    }
    fn key_keynum_to_string(&mut self, keynum: i32) -> String {
        crate::keys::keynum_to_string(keynum)
    }
    fn key_get_binding(&mut self, keynum: i32) -> String {
        self.ctx.cl.keys.get_binding(keynum).to_owned()
    }
    fn key_set_binding(&mut self, keynum: i32, binding: &str) {
        self.ctx.cl.keys.set_binding(keynum, binding);
    }
    fn key_get_overstrike_mode(&mut self) -> bool {
        self.ctx.cl.keys.overstrike_mode()
    }
    fn key_set_overstrike_mode(&mut self, state: bool) {
        self.ctx.cl.keys.set_overstrike_mode(state);
    }
    fn key_clear_states(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<()> {
        self.ctx.with_native_parked::<UiKind, _>(this, |ctx| ctx.key_clear_states())
    }
    fn get_clipboard_data(&mut self) -> String {
        crate::ui::clipboard_data()
    }
    fn get_client_state(&mut self) -> UiClientState {
        self.ctx.ui_client_state()
    }
    fn get_config_string(&mut self, index: i32) -> Option<String> {
        self.ctx.ui_config_string(index)
    }
    fn lan_get_ping_queue_count(&mut self) -> i32 {
        self.ctx.get_ping_queue_count()
    }
    fn lan_clear_ping(&mut self, n: i32) {
        self.ctx.clear_ping(n.max(0) as usize);
    }
    fn lan_get_ping(&mut self, n: i32) -> (String, i32) {
        self.ctx.get_ping(n.max(0) as usize)
    }
    fn lan_get_ping_info(&mut self, n: i32) -> String {
        self.ctx.get_ping_info(n.max(0) as usize)
    }
    fn lan_get_server_count(&mut self, source: i32) -> i32 {
        self.ctx.cl.cls.lan_server_count(source)
    }
    fn lan_get_server_address_string(&mut self, source: i32, n: i32) -> String {
        self.ctx.cl.cls.lan_server_address_string(source, n)
    }
    fn lan_get_server_info(&mut self, source: i32, n: i32) -> String {
        self.ctx.cl.cls.lan_server_info(source, n)
    }
    fn lan_get_server_ping(&mut self, source: i32, n: i32) -> i32 {
        self.ctx.cl.cls.lan_server_ping(source, n)
    }
    fn lan_mark_server_visible(&mut self, source: i32, n: i32, visible: bool) {
        self.ctx.cl.cls.lan_mark_server_visible(source, n, visible);
    }
    fn lan_server_is_visible(&mut self, source: i32, n: i32) -> bool {
        self.ctx.cl.cls.lan_server_is_visible(source, n)
    }
    fn lan_update_visible_pings(&mut self, source: i32) -> Q3Result<bool> {
        self.ctx.update_visible_pings(source)
    }
    fn lan_reset_pings(&mut self, source: i32) {
        self.ctx.cl.cls.lan_reset_pings(source);
    }
    fn lan_load_cached_servers(&mut self) -> Q3Result<()> {
        self.ctx.lan_load_cached_servers()
    }
    fn lan_save_cached_servers(&mut self) -> Q3Result<()> {
        self.ctx.lan_save_servers_to_cache()
    }
    fn lan_add_server(&mut self, source: i32, name: &str, address: &str) -> i32 {
        self.ctx.cl.cls.lan_add_server(source, name, address)
    }
    fn lan_remove_server(&mut self, source: i32, address: &str) {
        self.ctx.cl.cls.lan_remove_server(source, address);
    }
    fn lan_server_status(&mut self, address: Option<&str>, max_len: usize) -> Q3Result<(i32, String)> {
        self.ctx.server_status(address, max_len)
    }
    fn lan_compare_servers(&mut self, source: i32, sort_key: i32, sort_dir: i32, s1: i32, s2: i32) -> i32 {
        self.ctx.cl.cls.lan_compare_servers(source, sort_key, sort_dir, s1, s2)
    }
    fn get_cd_key(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<String> {
        let offset = self.ctx.cd_key_offset_with(|ctx| ctx.with_native_parked::<UiKind, _>(this, |ctx| ctx.ui_uses_unique_cd_key()))?;
        Ok(crate::ui::cd_key_part(offset))
    }
    fn set_cd_key(&mut self, this: &mut (dyn UiExport + 'static), key: &str) -> Q3Result<()> {
        let offset = self.ctx.cd_key_offset_with(|ctx| ctx.with_native_parked::<UiKind, _>(this, |ctx| ctx.ui_uses_unique_cd_key()))?;
        let mut bytes = [0u8; 17];
        q3_shared::latin1::encode_into(key, &mut bytes);
        self.ctx.set_cd_key_part(offset, &bytes[..16]);
        Ok(())
    }
    fn verify_cd_key(&mut self, key: &str, checksum: Option<&str>) -> bool {
        ClCtx::ui_verify_cd_key(key, checksum)
    }
    fn set_pb_cl_status(&mut self, _status: i32) {}
}

/// Native test modules driven through the client: a cgame that reads the
/// gamestate, registers a shader and renders the snapshot, a ui that draws
/// a pic, both re-entered from their own system calls.
#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use q3_common::common::Common;
    use q3_common::cvar::Cvars;
    use q3_common::fs::{FileSystem, FsConfig};
    use q3_shared::CS_SERVERINFO;
    use q3_ui::ui_menu::UIMENU_MAIN;

    use super::*;
    use crate::refapi::{NullRenderer, Renderer};
    use crate::{ConnState, KEYCATCH_UI};

    type Log = Rc<RefCell<Vec<String>>>;

    fn log(l: &Log, s: impl Into<String>) {
        l.borrow_mut().push(s.into());
    }

    /// A renderer that logs what the modules ask of it.
    struct RecRenderer {
        null: NullRenderer,
        log: Log,
        scene_entities: usize,
    }

    impl Renderer for RecRenderer {
        fn shutdown(&mut self, com: &mut Common, destroy_window: bool) {
            self.null.shutdown(com, destroy_window);
        }
        fn begin_registration(&mut self, com: &mut Common) -> Q3Result<GlConfig> {
            self.null.begin_registration(com)
        }
        fn register_model(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
            self.null.register_model(com, name)
        }
        fn register_skin(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
            self.null.register_skin(com, name)
        }
        fn register_shader(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
            let h = self.null.register_shader(com, name)?;
            log(&self.log, format!("register_shader {name} {h}"));
            Ok(h)
        }
        fn register_shader_no_mip(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
            let h = self.null.register_shader_no_mip(com, name)?;
            log(&self.log, format!("register_shader_no_mip {name} {h}"));
            Ok(h)
        }
        fn load_world(&mut self, com: &mut Common, name: &str) -> Q3Result<()> {
            self.null.load_world(com, name)
        }
        fn set_world_vis_data(&mut self, vis: &[u8]) {
            self.null.set_world_vis_data(vis);
        }
        fn end_registration(&mut self, com: &mut Common) -> Q3Result<()> {
            self.null.end_registration(com)
        }
        fn clear_scene(&mut self) {
            self.scene_entities = 0;
        }
        fn add_ref_entity_to_scene(&mut self, _re: &RefEntity) -> Q3Result<()> {
            self.scene_entities += 1;
            Ok(())
        }
        fn add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert], num: i32) -> Q3Result<()> {
            self.null.add_poly_to_scene(shader, verts, num)
        }
        fn light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
            self.null.light_for_point(point)
        }
        fn add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
            self.null.add_light_to_scene(org, intensity, r, g, b);
        }
        fn add_additive_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
            self.null.add_additive_light_to_scene(org, intensity, r, g, b);
        }
        fn render_scene(&mut self, _com: &mut Common, fd: &RefDef) -> Q3Result<()> {
            log(&self.log, format!("render_scene time {} entities {}", fd.time, self.scene_entities));
            Ok(())
        }
        fn set_color(&mut self, rgba: Option<[f32; 4]>) {
            self.null.set_color(rgba);
        }
        fn draw_stretch_pic(&mut self, x: f32, y: f32, w: f32, h: f32, _: f32, _: f32, _: f32, _: f32, shader: i32) {
            log(&self.log, format!("draw_stretch_pic {x} {y} {w} {h} {shader}"));
        }
        fn draw_stretch_raw(
            &mut self,
            com: &mut Common,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            cols: i32,
            rows: i32,
            data: &[u8],
            client: i32,
            dirty: bool,
        ) -> Q3Result<()> {
            self.null.draw_stretch_raw(com, x, y, w, h, cols, rows, data, client, dirty)
        }
        fn upload_cinematic(&mut self, w: i32, h: i32, cols: i32, rows: i32, data: &[u8], client: i32, dirty: bool) {
            self.null.upload_cinematic(w, h, cols, rows, data, client, dirty);
        }
        fn begin_frame(&mut self, com: &mut Common, stereo: StereoFrame) -> Q3Result<()> {
            self.null.begin_frame(com, stereo)
        }
        fn end_frame(&mut self, com: &mut Common) -> Q3Result<(i32, i32)> {
            log(&self.log, "end_frame");
            self.null.end_frame(com)
        }
        fn mark_fragments(&mut self, p: &[Vec3], proj: Vec3, pb: &mut [Vec3], fb: &mut [MarkFragment]) -> i32 {
            self.null.mark_fragments(p, proj, pb, fb)
        }
        fn lerp_tag(&mut self, m: i32, s: i32, e: i32, f: f32, t: &str) -> Option<Orientation> {
            self.null.lerp_tag(m, s, e, f, t)
        }
        fn model_bounds(&mut self, model: i32) -> (Vec3, Vec3) {
            self.null.model_bounds(model)
        }
        fn register_font(&mut self, com: &mut Common, name: &str, point_size: i32) -> Q3Result<FontInfo> {
            self.null.register_font(com, name, point_size)
        }
        fn remap_shader(&mut self, com: &mut Common, a: &str, b: &str, c: &str) -> Q3Result<()> {
            self.null.remap_shader(com, a, b, c)
        }
        fn get_entity_token(&mut self) -> Option<String> {
            self.null.get_entity_token()
        }
        fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
            self.null.in_pvs(p1, p2)
        }
    }

    /// `cg_main.c` in miniature.
    struct TestCgame {
        log: Log,
        shader: i32,
        cv: VmCvar,
        snap: Box<Snapshot>,
    }

    impl CgameExport for TestCgame {
        fn init(&mut self, imp: &mut dyn CgameImport, message_num: i32, command_sequence: i32, client_num: i32) -> Q3Result<()> {
            let gs = imp.get_game_state();
            let map = q3_shared::info::value_for_key(gs.get(CS_SERVERINFO), "mapname").to_owned();
            log(&self.log, format!("cg init {map} {message_num} {command_sequence} {client_num}"));
            imp.cvar_register(Some(&mut self.cv), "cg_test", "3", 0)?;
            self.shader = imp.r_register_shader("white")?;
            imp.add_command("testcg");
            // CG_LoadingString: draws the loading screen, re-entering
            // draw_active_frame
            imp.update_screen(self)?;
            log(&self.log, "cg init done");
            Ok(())
        }
        fn shutdown(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<()> {
            log(&self.log, "cg shutdown");
            Ok(())
        }
        fn console_command(&mut self, imp: &mut dyn CgameImport) -> Q3Result<bool> {
            let cmd = imp.argv(0);
            if cmd == "testcg_error" {
                return Err(imp.error("cgame error"));
            }
            Ok(cmd == "testcg")
        }
        fn draw_active_frame(&mut self, imp: &mut dyn CgameImport, server_time: i32, _: StereoFrame, _: bool) -> Q3Result<()> {
            let (n, _) = imp.get_current_snapshot_number();
            if n > 0 && imp.get_snapshot(n, &mut self.snap)? {
                imp.r_clear_scene();
                for e in self.snap.entities() {
                    let re = RefEntity { h_model: e.number, ..Default::default() };
                    imp.r_add_ref_entity_to_scene(&re)?;
                }
                let fd = RefDef { time: self.snap.server_time, width: 640, height: 480, ..Default::default() };
                imp.r_render_scene(&fd)?;
            } else {
                // CG_DrawInformation
                imp.r_set_color(None);
                imp.r_draw_stretch_pic(0.0, 0.0, 640.0, 480.0, 0.0, 0.0, 1.0, 1.0, self.shader);
            }
            log(&self.log, format!("cg frame {server_time} cv {}", self.cv.integer));
            Ok(())
        }
        fn crosshair_player(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<i32> {
            Ok(7)
        }
        fn last_attacker(&mut self, _imp: &mut dyn CgameImport) -> Q3Result<i32> {
            Ok(-1)
        }
        fn key_event(&mut self, _imp: &mut dyn CgameImport, key: i32, down: bool) -> Q3Result<()> {
            log(&self.log, format!("cg key {key} {down}"));
            Ok(())
        }
        fn mouse_event(&mut self, _imp: &mut dyn CgameImport, _dx: i32, _dy: i32) -> Q3Result<()> {
            Ok(())
        }
        fn event_handling(&mut self, _imp: &mut dyn CgameImport, _kind: i32) -> Q3Result<()> {
            Ok(())
        }
    }

    /// `ui_main.c` in miniature.
    struct TestUi {
        log: Log,
        background: i32,
    }

    impl UiExport for TestUi {
        fn init(&mut self, imp: &mut dyn UiImport, in_game_load: bool) -> Q3Result<()> {
            self.background = imp.r_register_shader_no_mip("menuback")?;
            log(&self.log, format!("ui init {in_game_load}"));
            Ok(())
        }
        fn shutdown(&mut self, _imp: &mut dyn UiImport) -> Q3Result<()> {
            log(&self.log, "ui shutdown");
            Ok(())
        }
        fn key_event(&mut self, imp: &mut dyn UiImport, key: i32, down: bool) -> Q3Result<()> {
            log(&self.log, format!("ui key {key} {down}"));
            if key == 'c' as i32 && down {
                // the up events of the keys held come back into the ui
                imp.key_clear_states(self)?;
            }
            if key == 'k' as i32 && down {
                let key = imp.get_cd_key(self)?;
                log(&self.log, format!("ui cdkey {key}"));
            }
            Ok(())
        }
        fn mouse_event(&mut self, _imp: &mut dyn UiImport, _dx: i32, _dy: i32) -> Q3Result<()> {
            Ok(())
        }
        fn refresh(&mut self, imp: &mut dyn UiImport, realtime: i32) -> Q3Result<()> {
            imp.r_draw_stretch_pic(0.0, 0.0, 640.0, 480.0, 0.0, 0.0, 1.0, 1.0, self.background);
            log(&self.log, format!("ui refresh {realtime}"));
            Ok(())
        }
        fn is_fullscreen(&mut self, _imp: &mut dyn UiImport) -> Q3Result<bool> {
            Ok(false)
        }
        fn set_active_menu(&mut self, imp: &mut dyn UiImport, menu: i32) -> Q3Result<()> {
            log(&self.log, format!("ui menu {menu}"));
            if menu == UIMENU_MAIN {
                imp.key_set_catcher(KEYCATCH_UI);
            }
            Ok(())
        }
        fn console_command(&mut self, imp: &mut dyn UiImport, _realtime: i32) -> Q3Result<bool> {
            Ok(imp.argv(0) == "testui")
        }
        fn draw_connect_screen(&mut self, imp: &mut dyn UiImport, overlay: bool) -> Q3Result<()> {
            let state = imp.get_client_state();
            log(&self.log, format!("ui connect {overlay} {:?} {}", state.conn_state, state.servername));
            Ok(())
        }
        fn has_unique_cdkey(&mut self, _imp: &mut dyn UiImport) -> Q3Result<bool> {
            log(&self.log, "ui unique?");
            Ok(true)
        }
    }

    fn temp_common(name: &str) -> Common {
        let dir = std::env::temp_dir().join(format!("q3-client-native-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("baseq3")).unwrap();
        std::fs::write(dir.join("baseq3/default.cfg"), "").unwrap();
        let mut cvars = Cvars::new();
        let path = dir.to_string_lossy().into_owned();
        let cfg = FsConfig { base_path: path.clone(), home_path: path };
        let fs = FileSystem::new(&mut cvars, &cfg).unwrap();
        Common::new(cvars, fs)
    }

    /// A client with the recording renderer and both native modules
    /// registered.
    fn native_client(log: &Log) -> Client {
        let re = RecRenderer { null: NullRenderer::default(), log: log.clone(), scene_entities: 0 };
        let mut cl = Client::new(Box::new(re), Box::new(crate::sound::NullSound::default()));
        let l = log.clone();
        cl.register_native_cgame(move || {
            Box::new(TestCgame { log: l.clone(), shader: 0, cv: VmCvar::default(), snap: Box::default() })
        });
        let l = log.clone();
        cl.register_native_ui(move || Box::new(TestUi { log: l.clone(), background: 0 }));
        cl
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut *log.borrow_mut())
    }

    #[test]
    fn native_cgame_and_ui() {
        let log = Log::default();
        let mut com = temp_common("cgame");
        let mut cl = native_client(&log);
        cl.cls.glconfig = cl.re.begin_registration(&mut com).unwrap();
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        ctx.scr_init();
        ctx.com.cvars.set("vm_cgame", "0");
        ctx.com.cvars.set("vm_ui", "0");

        // the ui: CL_InitUI checks the API version and calls UI_INIT
        ctx.cl.cls.state = ConnState::Connected;
        ctx.init_ui().unwrap();
        assert!(ctx.cl.uivm.as_ref().is_some_and(Module::is_native));
        assert_eq!(take(&log), ["register_shader_no_mip menuback 1", "ui init true"]);

        // the cgame: CL_InitCGame reads the gamestate, registers media and
        // draws the loading screen from inside CG_Init (re-entering both
        // modules through SCR_UpdateScreen)
        ctx.cl.cl.game_state.strings[CS_SERVERINFO] = "\\mapname\\q3dm17".into();
        ctx.cl.clc.server_message_sequence = 3;
        ctx.cl.clc.last_executed_server_command = 2;
        ctx.cl.clc.client_num = 1;
        ctx.init_cgame().unwrap();
        assert!(ctx.cl.cgvm.as_ref().is_some_and(Module::is_native));
        assert_eq!(ctx.cl.cls.state, ConnState::Primed);
        assert_eq!(
            take(&log),
            [
                "cg init q3dm17 3 2 1",
                "register_shader white 2",
                "draw_stretch_pic 0 0 640 480 2",
                "cg frame 0 cv 3",
                "draw_stretch_pic 0 0 640 480 1",
                "ui refresh 0",
                "ui connect true Loading ",
                "end_frame",
                "cg init done",
            ]
        );
        assert_eq!(ctx.com.cvars.variable_integer("cg_test"), 3);

        // a snapshot with two entities, rendered by CG_DRAW_ACTIVE_FRAME
        let cl = &mut ctx.cl.cl;
        cl.snap.message_num = 5;
        cl.snap.server_time = 1234;
        cl.snapshots[5].valid = true;
        cl.snapshots[5].server_time = 1234;
        cl.snapshots[5].num_entities = 2;
        cl.snapshots[5].parse_entities_num = 0;
        cl.parse_entities[0].number = 10;
        cl.parse_entities[1].number = 11;
        cl.parse_entities_num = 2;
        cl.server_time = 1250;
        ctx.cl.cls.state = ConnState::Active;
        ctx.com.cvars.set("cg_test", "4");
        ctx.cgame_rendering(StereoFrame::Center).unwrap();
        assert_eq!(take(&log), ["render_scene time 1234 entities 2", "cg frame 1250 cv 3"]);

        // console commands and queries
        ctx.com.tokenize("testcg");
        assert!(ctx.cgame_command().unwrap());
        ctx.com.tokenize("testui");
        assert!(!ctx.cgame_command().unwrap());
        assert!(ctx.ui_command().unwrap());
        assert_eq!(ctx.call_cgame(&[cg_exports::CG_CROSSHAIR_PLAYER]).unwrap(), 7);
        ctx.com.tokenize("testcg_error");
        assert_eq!(ctx.cgame_command().unwrap_err().message, "cgame error");
        assert!(ctx.cl.cgvm.is_some());

        ctx.shutdown_cgame().unwrap();
        ctx.shutdown_ui().unwrap();
        assert!(ctx.cl.cgvm.is_none() && ctx.cl.uivm.is_none());
        assert_eq!(take(&log), ["cg shutdown", "ui shutdown"]);
    }

    #[test]
    fn native_ui_menus_and_reentry() {
        let log = Log::default();
        let mut com = temp_common("ui");
        let mut cl = native_client(&log);
        cl.cls.glconfig = cl.re.begin_registration(&mut com).unwrap();
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        ctx.scr_init();
        ctx.com.cvars.set("vm_ui", "0");
        ctx.cl.cls.state = ConnState::Disconnected;
        ctx.init_ui().unwrap();
        take(&log);

        // disconnected: SCR_UpdateScreen forces the main menu up, which
        // takes the key catcher; the menu draws its pic in UI_REFRESH
        ctx.cl.cls.realtime = 100;
        ctx.scr_update_screen().unwrap();
        assert_eq!(take(&log), ["ui menu 1", "draw_stretch_pic 0 0 640 480 1", "ui refresh 100", "end_frame"]);
        assert_ne!(ctx.cl.cls.key_catchers & KEYCATCH_UI, 0);

        // Key_ClearStates from inside UI_KEY_EVENT: the key up events of
        // the keys held go back into the (parked) ui
        let (a, c) = ('a' as i32, 'c' as i32);
        ctx.key_event(a, true, 0).unwrap();
        ctx.key_event(c, true, 0).unwrap();
        assert_eq!(take(&log), [format!("ui key {a} true"), format!("ui key {c} true"), format!("ui key {a} false"), format!("ui key {c} false")]);
        assert!(!ctx.cl.keys.is_down(a));
        assert!(ctx.cl.uivm.as_ref().is_some_and(Module::is_native));

        // the cd key: with a mod running, the parked ui is asked whether it
        // has its own key
        crate::ui::set_cd_key(*b"0123456789abcdefFEDCBA9876543210\0\0");
        let k = 'k' as i32;
        ctx.key_event(k, true, 0).unwrap();
        assert_eq!(take(&log), [format!("ui key {k} true"), "ui cdkey 0123456789abcdef".to_owned()]);
        ctx.com.cvars.set("fs_game", "mymod");
        ctx.key_event(k, false, 0).unwrap();
        ctx.key_event(k, true, 0).unwrap();
        assert_eq!(
            take(&log),
            [
                format!("ui key {k} false"),
                format!("ui key {k} true"),
                "ui unique?".to_owned(),
                "ui cdkey FEDCBA9876543210".to_owned()
            ]
        );
    }

    #[test]
    fn mod_bytecode_takes_precedence_over_builtins() {
        let mut com = temp_common("mod-select");
        let vm = std::path::PathBuf::from(com.fs.homepath.string().as_str()).join("testmod/vm");
        std::fs::create_dir_all(&vm).unwrap();
        for name in ["ui", "cgame"] {
            std::fs::write(vm.join(format!("{name}.qvm")), b"invalid mod bytecode").unwrap();
        }
        com.cvars.set("fs_game", "testmod");
        com.fs.restart(&mut com.cvars, 0).unwrap();
        com.cvars.set("vm_ui", "0");
        com.cvars.set("vm_cgame", "0");
        let mut cl = native_client(&Log::default());
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        assert_eq!(ctx.init_ui().unwrap_err().message, "ui has bad header");
        assert_eq!(ctx.init_cgame().unwrap_err().message, "cgame has bad header");
        // A mod can replace only one of the baseq3 modules.
        std::fs::remove_file(vm.join("ui.qvm")).unwrap();
        ctx.init_ui().unwrap();
        assert!(ctx.cl.uivm.as_ref().unwrap().is_native());
    }

    #[test]
    fn backend_selection() {
        let log = Log::default();
        let mut com = temp_common("select");
        let mut cl = native_client(&log);
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        crate::main_loop::ClientCvars::register(&mut ctx.com.cvars);

        // Explicit archived choices select bytecode even with native factories.
        assert_eq!(ctx.com.cvars.variable_integer("vm_cgame"), 0);
        assert_eq!(ctx.com.cvars.variable_integer("vm_ui"), 0);
        ctx.com.cvars.set("vm_cgame", "2");
        ctx.com.cvars.set("vm_ui", "1");
        let e = ctx.init_cgame().unwrap_err();
        assert_eq!(e.message, "VM_Create on cgame failed");
        assert!(ctx.cl.cgvm.is_none());
        assert!(ctx.init_ui().is_err());

        // 0 without a registered module is the QVM too
        ctx.com.cvars.set("vm_cgame", "0");
        ctx.cl.native_cgame = None;
        assert!(ctx.init_cgame().is_err());

        // 0 with one is the native module
        let l = log.clone();
        ctx.cl.register_native_cgame(move || {
            Box::new(TestCgame { log: l.clone(), shader: 0, cv: VmCvar::default(), snap: Box::default() })
        });
        ctx.init_cgame().unwrap();
        assert!(ctx.cl.cgvm.as_ref().is_some_and(Module::is_native));
        assert_eq!(take(&log)[0], "cg init  0 0 0");
    }
}
