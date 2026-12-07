//! The baseq3 user interface: the ui module interface and its native Rust
//! implementation.
//!
//! # Interface
//!
//! Port of `code/ui/ui_public.h` (shared by `code/q3_ui`, the baseq3
//! menus) and the trap list of `code/q3_ui/ui_syscalls.c` as Rust traits,
//! so the ui can run natively instead of as `vm/ui.qvm`:
//!
//! - [`UiImport`] (`uiImport_t`, the `trap_*` functions): what the engine
//!   (q3-client, `CL_UISystemCalls`) provides to the ui. One typed method
//!   per `UI_*` system call.
//! - [`UiExport`] (`uiExport_t`, the `vmMain` commands): what the ui
//!   provides to the engine.
//!
//! Every export method gets the engine as `&mut dyn UiImport` for the
//! duration of the call; a module must not keep it. `Com_Error`s (from the
//! engine or `trap_Error`) are returned as [`ComError`] and propagated with
//! `?`.
//!
//! Re-entry: the imports that call back into the calling module
//! ([`UiImport::update_screen`], [`UiImport::key_clear_states`],
//! [`UiImport::get_cd_key`], [`UiImport::set_cd_key`]) take the module
//! itself as `this`: `imp.update_screen(self)?`.
//!
//! The math system calls (`UI_MEMSET`, `UI_SQRT`, ...) exist only for the
//! QVM and have no counterpart here.
//!
//! # The native ui (`code/q3_ui`)
//!
//! [`Ui`] implements [`UiExport`] (`vm_ui 0`). Built as retail baseq3: no
//! `MISSIONPACK`, no Team Arena ui (`code/ui`). One module per C file
//! (`ui_main.c` -> [`ui_main`], `ui_atoms.c` -> [`atoms`], `ui_qmenu.c` -> [`qmenu`], ...); functions
//! keep the C names in snake case (`UI_PushMenu` -> `ui_push_menu`) and
//! their doc comments name the C function.
//!
//! ## How the C menu framework maps to Rust
//!
//! - **Globals.** All C globals live in [`Ui`]: `uis` (`uiStatic_t` plus
//!   the menu sounds and `m_entersound`) is [`Ui::uis`] ([`UiStatic`]), the
//!   cvars are [`Ui::cvars`], and every `ui_foo.c` has a `foo::State`
//!   struct (its `static` variables) in the field `ui.foo`.
//! - **Menus.** Each static `menuframework_s` (`s_main.menu`, ...) is a
//!   [`Menu`] in [`Ui::menus`], indexed by [`MenuId`] (`ui.menus[MenuId::Main]`).
//!   A menu owns its items (`Vec<MenuItem>`); the item's index is its
//!   `generic.menuPosition` and its `parent` is the menu holding it. The C
//!   `memset( &s_foo, 0, ... )` is `ui.menus[MenuId::Foo] = Menu::default()`
//!   (plus `ui.foo = State::default()`).
//! - **Items.** `menucommon_s generic` is [`MenuCommon`]; the widget type
//!   and fields are the [`ItemKind`] variant (`MTYPE_PTEXT` ->
//!   `ItemKind::PText(MenuText { .. })`). `MenuItem::list()`, `text()`,
//!   `slider()`, `field()`, `radio()`, `bitmap()` (and `_mut`) get the
//!   widget fields. Where C keeps `menutext_s foo` in the menu struct, the
//!   Rust `State` keeps the index returned by [`Menu::add_item`]
//!   (`Menu_AddItem`), or the menu looks the item up by `generic.id`
//!   ([`Menu::item_by_id`]).
//! - **Callbacks** are plain `fn` pointers that get the whole ui:
//!   [`ItemCallback`] `fn(&mut Ui, &mut dyn UiImport, ItemRef, event)`
//!   where [`ItemRef`] is the C `void *self` (menu, index and `generic.id`);
//!   [`ItemDrawFn`] for `ownerdraw` / `statusbar`; [`MenuDrawFn`] /
//!   [`MenuKeyFn`] for the menu's `draw` / `key`. They draw / handle the
//!   menu given by their own module, like the C functions using their
//!   static struct. Confirmation actions are [`confirm::ConfirmAction`].
//! - **Menu stack.** `uis.stack` / `uis.menusp` / `uis.activemenu` are
//!   `ui.uis.stack: Vec<MenuId>` (`menusp` is its length; `uis.menusp = 0`
//!   is `stack.clear()`) and `ui.uis.activemenu: Option<MenuId>`.
//! - **Drawing.** The `UI_Draw*` / `UI_FillRect` helpers are methods of
//!   [`UiStatic`] (`ui.uis.draw_string(imp, x, y, s, style, color)`);
//!   colours are [`Vec4`](q3_shared::math::Vec4) values. The widget draw
//!   functions of [`qmenu`] take `(&UiStatic, imp, parent cursor, &mut
//!   MenuItem)`; [`qmenu::item_draw`] gives an owner draw function the
//!   default look.
//! - **Borrowing.** Functions that may run callbacks take `&mut Ui` and
//!   address items by index, never holding a borrow of an item across a
//!   call. Draw code borrows `ui.uis` and `ui.menus[..]` separately.
//! - **Errors / re-entry.** `trap_Error` is `return Err(imp.error(..))`.
//!   `UI_ForceMenuOff` (`trap_Key_ClearStates`), `UI_UpdateScreen` and
//!   `trap_GetCDKey` pass the ui back: `imp.key_clear_states(ui)?`.
//! - **Strings** are `String`s holding Latin-1 characters (one `char` per
//!   C byte, `q3_shared::latin1`); edit fields keep the C byte buffer
//!   ([`MField`]).
//! - Code under `#ifndef NDEBUG` is compiled with `cfg!(debug_assertions)`.
//! - The legacy online account and ranking menus outside retail `ui.q3asm`
//!   report their unsupported entry points through [`not_ported`].

use q3_botlib::precomp::PcToken;
use q3_common::error::{ComError, Q3Result};
use q3_common::fs::{FsMode, FsOrigin};
use q3_shared::math::Vec3;
use q3_shared::modules::{ConnState, QTime, VmCvar};
use q3_shared::tr_types::{FontInfo, GlConfig, Orientation, PolyVert, RefDef, RefEntity};
use q3_shared::ExecWhen;

pub mod local;

pub mod addbots;
pub mod atoms;
pub mod cdkey;
pub mod cinematics;
pub mod confirm;
pub mod connect;
pub mod controls2;
pub mod credits;
pub mod demo2;
pub mod display;
pub mod gameinfo;
pub mod ingame;
pub mod loadconfig;
pub mod login;
pub mod ui_main;
pub mod menu;
pub mod mfield;
pub mod mods;
pub mod network;
pub mod options;
pub mod playermodel;
pub mod players;
pub mod playersettings;
pub mod preferences;
pub mod qmenu;
pub mod rankings;
pub mod rankstatus;
pub mod removebots;
pub mod saveconfig;
pub mod serverinfo;
pub mod servers2;
pub mod setup;
pub mod signup;
pub mod sound;
pub mod sparena;
pub mod specifyleague;
pub mod specifyserver;
pub mod splevel;
pub mod sppostgame;
pub mod spreset;
pub mod spskill;
pub mod startserver;
pub mod team;
pub mod teamorders;
pub mod video;

#[cfg(test)]
mod tests;

pub use local::{
    ItemCallback, ItemDrawFn, ItemKind, ItemRef, MField, Menu, MenuBitmap, MenuCommon, MenuDrawFn, MenuId, MenuItem,
    MenuKeyFn, MenuList, MenuRadioButton, MenuSlider, MenuText, Ui, UiStatic,
};

/// Reports a menu or function of q3_ui that isn't ported yet.
pub fn not_ported(imp: &mut dyn UiImport, c_name: &str) {
    imp.print(&format!("^3q3-ui: {c_name} is not ported yet\n"));
}

/// `UI_API_VERSION` (Team Arena's ui).
pub const UI_API_VERSION: i32 = 6;
/// `UI_OLD_API_VERSION`: what the baseq3 ui (`q3_ui`) reports; the client
/// accepts both.
pub const UI_OLD_API_VERSION: i32 = 4;

/// `uiMenuCommand_t`: the argument of [`UiExport::set_active_menu`].
pub mod ui_menu {
    pub const UIMENU_NONE: i32 = 0;
    pub const UIMENU_MAIN: i32 = 1;
    pub const UIMENU_INGAME: i32 = 2;
    pub const UIMENU_NEED_CD: i32 = 3;
    pub const UIMENU_BAD_CD_KEY: i32 = 4;
    pub const UIMENU_TEAM: i32 = 5;
    pub const UIMENU_POSTGAME: i32 = 6;
}

// server list sources (`AS_*`, q_shared.h); AS_MPLAYER is no longer used
pub const AS_LOCAL: i32 = 0;
pub const AS_MPLAYER: i32 = 1;
pub const AS_GLOBAL: i32 = 2;
pub const AS_FAVORITES: i32 = 3;

// sort keys of LAN_CompareServers (`SORT_*`, ui_public.h)
pub const SORT_HOST: i32 = 0;
pub const SORT_MAP: i32 = 1;
pub const SORT_CLIENTS: i32 = 2;
pub const SORT_GAME: i32 = 3;
pub const SORT_PING: i32 = 4;
pub const SORT_PUNKBUSTER: i32 = 5;

/// `uiClientState_t`: the connection state for the connect screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UiClientState {
    pub conn_state: ConnState,
    pub connect_packet_count: i32,
    pub client_num: i32,
    pub servername: String,
    pub update_info_string: String,
    pub message_string: String,
}

/// `uiImport_t`: the system calls of the ui (`trap_*` in
/// `ui_syscalls.c`), implemented by the client (`CL_UISystemCalls`).
pub trait UiImport {
    // ---- console, errors, time ------------------------------------------

    /// `trap_Error` (`UI_ERROR`): the drop error for the module to return
    /// (`return Err(imp.error("..."))`).
    fn error(&mut self, text: &str) -> ComError;
    /// `trap_Print` (`UI_PRINT`).
    fn print(&mut self, text: &str);
    /// `trap_Milliseconds` (`UI_MILLISECONDS`).
    fn milliseconds(&mut self) -> i32;
    /// `trap_RealTime` (`UI_REAL_TIME`): the local time and the seconds
    /// since the epoch.
    fn real_time(&mut self) -> (QTime, i64);

    // ---- cvars ----------------------------------------------------------

    /// `trap_Cvar_Register` (`UI_CVAR_REGISTER`).
    fn cvar_register(&mut self, vm_cvar: Option<&mut VmCvar>, name: &str, default: &str, flags: i32) -> Q3Result<()>;
    /// `trap_Cvar_Update` (`UI_CVAR_UPDATE`).
    fn cvar_update(&mut self, vm_cvar: &mut VmCvar) -> Q3Result<()>;
    /// `trap_Cvar_Set` (`UI_CVAR_SET`).
    fn cvar_set(&mut self, name: &str, value: &str);
    /// `trap_Cvar_VariableValue` (`UI_CVAR_VARIABLEVALUE`).
    fn cvar_variable_value(&mut self, name: &str) -> f32;
    /// `trap_Cvar_VariableStringBuffer` (`UI_CVAR_VARIABLESTRINGBUFFER`).
    fn cvar_variable_string(&mut self, name: &str) -> String;
    /// `trap_Cvar_SetValue` (`UI_CVAR_SETVALUE`).
    fn cvar_set_value(&mut self, name: &str, value: f32);
    /// `trap_Cvar_Reset` (`UI_CVAR_RESET`).
    fn cvar_reset(&mut self, name: &str);
    /// `trap_Cvar_Create` (`UI_CVAR_CREATE`).
    fn cvar_create(&mut self, name: &str, value: &str, flags: i32);
    /// `trap_Cvar_InfoStringBuffer` (`UI_CVAR_INFOSTRINGBUFFER`): the info
    /// string of the cvars with flag `bit` (`CVAR_USERINFO`, ...).
    fn cvar_info_string(&mut self, bit: i32) -> String;

    // ---- commands -------------------------------------------------------

    /// `trap_Argc` (`UI_ARGC`).
    fn argc(&mut self) -> i32;
    /// `trap_Argv` (`UI_ARGV`); "" past the end.
    fn argv(&mut self, n: i32) -> String;
    /// `trap_Cmd_ExecuteText` (`UI_CMD_EXECUTETEXT`). `EXEC_NOW` is run
    /// like `EXEC_INSERT` (next, not from inside the ui; ioq3 does that for
    /// the commands that would restart the ui).
    fn cmd_execute_text(&mut self, when: ExecWhen, text: &str);

    // ---- files ----------------------------------------------------------

    /// `trap_FS_FOpenFile` (`UI_FS_FOPENFILE`): `(handle, length)`.
    fn fs_fopen_file(&mut self, qpath: &str, mode: FsMode) -> Q3Result<(i32, i32)>;
    /// `trap_FS_Read` (`UI_FS_READ`): the number of bytes read.
    fn fs_read(&mut self, buf: &mut [u8], f: i32) -> Q3Result<usize>;
    /// `trap_FS_Write` (`UI_FS_WRITE`).
    fn fs_write(&mut self, buf: &[u8], f: i32) -> Q3Result<()>;
    /// `trap_FS_FCloseFile` (`UI_FS_FCLOSEFILE`).
    fn fs_fclose_file(&mut self, f: i32);
    /// `trap_FS_Seek` (`UI_FS_SEEK`).
    fn fs_seek(&mut self, f: i32, offset: i64, origin: FsOrigin) -> Q3Result<i32>;
    /// `trap_FS_GetFileList` (`UI_FS_GETFILELIST`): the names, without the
    /// C buffer limit. For the path `$modlist` the names come in pairs
    /// (mod directory, description).
    fn fs_get_file_list(&mut self, path: &str, extension: &str) -> Vec<String>;

    // ---- renderer -------------------------------------------------------

    /// `trap_R_RegisterModel` (`UI_R_REGISTERMODEL`).
    fn r_register_model(&mut self, name: &str) -> Q3Result<i32>;
    /// `trap_R_RegisterSkin` (`UI_R_REGISTERSKIN`).
    fn r_register_skin(&mut self, name: &str) -> Q3Result<i32>;
    /// `trap_R_RegisterShaderNoMip` (`UI_R_REGISTERSHADERNOMIP`).
    fn r_register_shader_no_mip(&mut self, name: &str) -> Q3Result<i32>;
    /// `trap_R_RegisterFont` (`UI_R_REGISTERFONT`).
    fn r_register_font(&mut self, name: &str, point_size: i32) -> Q3Result<Box<FontInfo>>;
    /// `trap_R_ClearScene` (`UI_R_CLEARSCENE`).
    fn r_clear_scene(&mut self);
    /// `trap_R_AddRefEntityToScene` (`UI_R_ADDREFENTITYTOSCENE`).
    fn r_add_ref_entity_to_scene(&mut self, re: &RefEntity) -> Q3Result<()>;
    /// `trap_R_AddPolyToScene` (`UI_R_ADDPOLYTOSCENE`).
    fn r_add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert]) -> Q3Result<()>;
    /// `trap_R_AddLightToScene` (`UI_R_ADDLIGHTTOSCENE`).
    fn r_add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32);
    /// `trap_R_RenderScene` (`UI_R_RENDERSCENE`).
    fn r_render_scene(&mut self, fd: &RefDef) -> Q3Result<()>;
    /// `trap_R_SetColor` (`UI_R_SETCOLOR`); `None` = white.
    fn r_set_color(&mut self, rgba: Option<[f32; 4]>);
    /// `trap_R_DrawStretchPic` (`UI_R_DRAWSTRETCHPIC`), in screen pixels.
    #[allow(clippy::too_many_arguments)]
    fn r_draw_stretch_pic(&mut self, x: f32, y: f32, w: f32, h: f32, s1: f32, t1: f32, s2: f32, t2: f32, shader: i32);
    /// `trap_R_ModelBounds` (`UI_R_MODELBOUNDS`): `(mins, maxs)`.
    fn r_model_bounds(&mut self, model: i32) -> (Vec3, Vec3);
    /// `trap_R_RemapShader` (`UI_R_REMAP_SHADER`).
    fn r_remap_shader(&mut self, old_shader: &str, new_shader: &str, time_offset: &str) -> Q3Result<()>;
    /// `trap_CM_LerpTag` (`UI_CM_LERPTAG`, done by the renderer): `None`
    /// if the tag isn't found (the C ui gets [`Orientation::IDENTITY`]).
    fn cm_lerp_tag(&mut self, model: i32, start_frame: i32, end_frame: i32, frac: f32, tag_name: &str) -> Option<Orientation>;
    /// `trap_UpdateScreen` (`UI_UPDATESCREEN`): draws a whole frame now.
    /// The frame re-enters the ui ([`UiExport::refresh`], ...), so the
    /// calling module passes itself: `imp.update_screen(self)?`.
    fn update_screen(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<()>;

    // ---- sound ----------------------------------------------------------

    /// `trap_S_RegisterSound` (`UI_S_REGISTERSOUND`).
    fn s_register_sound(&mut self, sample: &str, compressed: bool) -> Q3Result<i32>;
    /// `trap_S_StartLocalSound` (`UI_S_STARTLOCALSOUND`).
    fn s_start_local_sound(&mut self, sfx: i32, channel_num: i32) -> Q3Result<()>;
    /// `trap_S_StartBackgroundTrack` (`UI_S_STARTBACKGROUNDTRACK`).
    fn s_start_background_track(&mut self, intro: &str, looped: &str);
    /// `trap_S_StopBackgroundTrack` (`UI_S_STOPBACKGROUNDTRACK`).
    fn s_stop_background_track(&mut self);

    // ---- keys -----------------------------------------------------------

    /// `trap_Key_KeynumToStringBuf` (`UI_KEY_KEYNUMTOSTRINGBUF`).
    fn key_keynum_to_string(&mut self, keynum: i32) -> String;
    /// `trap_Key_GetBindingBuf` (`UI_KEY_GETBINDINGBUF`): "" if unbound.
    fn key_get_binding(&mut self, keynum: i32) -> String;
    /// `trap_Key_SetBinding` (`UI_KEY_SETBINDING`).
    fn key_set_binding(&mut self, keynum: i32, binding: &str);
    /// `trap_Key_IsDown` (`UI_KEY_ISDOWN`).
    fn key_is_down(&mut self, keynum: i32) -> bool;
    /// `trap_Key_GetOverstrikeMode` (`UI_KEY_GETOVERSTRIKEMODE`).
    fn key_get_overstrike_mode(&mut self) -> bool;
    /// `trap_Key_SetOverstrikeMode` (`UI_KEY_SETOVERSTRIKEMODE`).
    fn key_set_overstrike_mode(&mut self, state: bool);
    /// `trap_Key_ClearStates` (`UI_KEY_CLEARSTATES`): releases every key
    /// that is down; the key up events go back into the ui, so the calling
    /// module passes itself.
    fn key_clear_states(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<()>;
    /// `trap_Key_GetCatcher` (`UI_KEY_GETCATCHER`).
    fn key_get_catcher(&mut self) -> i32;
    /// `trap_Key_SetCatcher` (`UI_KEY_SETCATCHER`); the console bit can't
    /// be changed (ioq3).
    fn key_set_catcher(&mut self, catcher: i32);

    // ---- client state ---------------------------------------------------

    /// `trap_GetClipboardData` (`UI_GETCLIPBOARDDATA`).
    fn get_clipboard_data(&mut self) -> String;
    /// `trap_GetClientState` (`UI_GETCLIENTSTATE`).
    fn get_client_state(&mut self) -> UiClientState;
    /// `trap_GetGlconfig` (`UI_GETGLCONFIG`).
    fn get_glconfig(&mut self) -> GlConfig;
    /// `trap_GetConfigString` (`UI_GETCONFIGSTRING`): `None` for a bad
    /// index or an empty configstring.
    fn get_config_string(&mut self, index: i32) -> Option<String>;
    /// `trap_MemoryRemaining` (`UI_MEMORY_REMAINING`).
    fn memory_remaining(&mut self) -> i32;

    // ---- server browser (LAN_*) -----------------------------------------

    /// `trap_LAN_GetPingQueueCount` (`UI_LAN_GETPINGQUEUECOUNT`).
    fn lan_get_ping_queue_count(&mut self) -> i32;
    /// `trap_LAN_ClearPing` (`UI_LAN_CLEARPING`).
    fn lan_clear_ping(&mut self, n: i32);
    /// `trap_LAN_GetPing` (`UI_LAN_GETPING`): `(address, ping time)`.
    fn lan_get_ping(&mut self, n: i32) -> (String, i32);
    /// `trap_LAN_GetPingInfo` (`UI_LAN_GETPINGINFO`).
    fn lan_get_ping_info(&mut self, n: i32) -> String;
    /// `trap_LAN_GetServerCount` (`UI_LAN_GETSERVERCOUNT`); `source` is
    /// `AS_*`.
    fn lan_get_server_count(&mut self, source: i32) -> i32;
    /// `trap_LAN_GetServerAddressString` (`UI_LAN_GETSERVERADDRESSSTRING`).
    fn lan_get_server_address_string(&mut self, source: i32, n: i32) -> String;
    /// `trap_LAN_GetServerInfo` (`UI_LAN_GETSERVERINFO`): an info string.
    fn lan_get_server_info(&mut self, source: i32, n: i32) -> String;
    /// `trap_LAN_GetServerPing` (`UI_LAN_GETSERVERPING`).
    fn lan_get_server_ping(&mut self, source: i32, n: i32) -> i32;
    /// `trap_LAN_MarkServerVisible` (`UI_LAN_MARKSERVERVISIBLE`); `n == -1`
    /// marks the whole list.
    fn lan_mark_server_visible(&mut self, source: i32, n: i32, visible: bool);
    /// `trap_LAN_ServerIsVisible` (`UI_LAN_SERVERISVISIBLE`).
    fn lan_server_is_visible(&mut self, source: i32, n: i32) -> bool;
    /// `trap_LAN_UpdateVisiblePings` (`UI_LAN_UPDATEVISIBLEPINGS`): true
    /// while pings are pending.
    fn lan_update_visible_pings(&mut self, source: i32) -> Q3Result<bool>;
    /// `trap_LAN_ResetPings` (`UI_LAN_RESETPINGS`).
    fn lan_reset_pings(&mut self, source: i32);
    /// `trap_LAN_LoadCachedServers` (`UI_LAN_LOADCACHEDSERVERS`).
    fn lan_load_cached_servers(&mut self) -> Q3Result<()>;
    /// `trap_LAN_SaveCachedServers` (`UI_LAN_SAVECACHEDSERVERS`).
    fn lan_save_cached_servers(&mut self) -> Q3Result<()>;
    /// `trap_LAN_AddServer` (`UI_LAN_ADDSERVER`): 1 added, 0 already
    /// there, -1 list full or bad source.
    fn lan_add_server(&mut self, source: i32, name: &str, address: &str) -> i32;
    /// `trap_LAN_RemoveServer` (`UI_LAN_REMOVESERVER`).
    fn lan_remove_server(&mut self, source: i32, address: &str);
    /// `trap_LAN_ServerStatus` (`UI_LAN_SERVERSTATUS`): `(status, text)`
    /// for `address` (at most `max_len` bytes of text); `None` clears the
    /// pending requests.
    fn lan_server_status(&mut self, address: Option<&str>, max_len: usize) -> Q3Result<(i32, String)>;
    /// `trap_LAN_CompareServers` (`UI_LAN_COMPARESERVERS`): <0, 0, >0;
    /// `sort_key` is `SORT_*`.
    fn lan_compare_servers(&mut self, source: i32, sort_key: i32, sort_dir: i32, s1: i32, s2: i32) -> i32;

    // ---- cd key ---------------------------------------------------------

    /// `trap_GetCDKey` (`UI_GET_CDKEY`): the 16 key characters. Asks the
    /// ui [`UiExport::has_unique_cdkey`] when a mod runs, so the calling
    /// module passes itself.
    fn get_cd_key(&mut self, this: &mut (dyn UiExport + 'static)) -> Q3Result<String>;
    /// `trap_SetCDKey` (`UI_SET_CDKEY`): the first 16 characters of `key`
    /// (see [`get_cd_key`](Self::get_cd_key) for `this`).
    fn set_cd_key(&mut self, this: &mut (dyn UiExport + 'static), key: &str) -> Q3Result<()>;
    /// `trap_VerifyCDKey` (`UI_VERIFY_CDKEY`).
    fn verify_cd_key(&mut self, key: &str, checksum: Option<&str>) -> bool;
    /// `trap_SetPbClStatus` (`UI_SET_PBCLSTATUS`): PunkBuster, ignored.
    fn set_pb_cl_status(&mut self, status: i32);

    // ---- precompiler (botlib) -------------------------------------------

    /// `trap_PC_AddGlobalDefine` (`UI_PC_ADD_GLOBAL_DEFINE`).
    fn pc_add_global_define(&mut self, define: &str) -> bool;
    /// `trap_PC_LoadSource` (`UI_PC_LOAD_SOURCE`): a handle, 0 on failure.
    fn pc_load_source(&mut self, filename: &str) -> i32;
    /// `trap_PC_FreeSource` (`UI_PC_FREE_SOURCE`).
    fn pc_free_source(&mut self, handle: i32) -> bool;
    /// `trap_PC_ReadToken` (`UI_PC_READ_TOKEN`): `None` at the end.
    fn pc_read_token(&mut self, handle: i32) -> Option<PcToken>;
    /// `trap_PC_SourceFileAndLine` (`UI_PC_SOURCE_FILE_AND_LINE`).
    fn pc_source_file_and_line(&mut self, handle: i32) -> Option<(String, i32)>;

    // ---- cinematics -----------------------------------------------------

    /// `trap_CIN_PlayCinematic` (`UI_CIN_PLAYCINEMATIC`): a handle, -1 on
    /// failure.
    fn cin_play_cinematic(&mut self, name: &str, x: i32, y: i32, w: i32, h: i32, bits: i32) -> Q3Result<i32>;
    /// `trap_CIN_StopCinematic` (`UI_CIN_STOPCINEMATIC`): an `FMV_*`
    /// status.
    fn cin_stop_cinematic(&mut self, handle: i32) -> i32;
    /// `trap_CIN_RunCinematic` (`UI_CIN_RUNCINEMATIC`): an `FMV_*` status.
    fn cin_run_cinematic(&mut self, handle: i32) -> Q3Result<i32>;
    /// `trap_CIN_DrawCinematic` (`UI_CIN_DRAWCINEMATIC`).
    fn cin_draw_cinematic(&mut self, handle: i32) -> Q3Result<()>;
    /// `trap_CIN_SetExtents` (`UI_CIN_SETEXTENTS`).
    fn cin_set_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32);
}

/// `uiExport_t`: the ui's entry points (`vmMain` in `q3_ui/ui_main.c`),
/// called by the client (`VM_Call( uivm, UI_* )`).
pub trait UiExport {
    /// `UI_GETAPIVERSION`: [`UI_OLD_API_VERSION`] for the baseq3 ui.
    fn get_api_version(&mut self) -> i32 {
        UI_OLD_API_VERSION
    }
    /// `UI_Init` (`UI_INIT`); `in_game_load` is set when the ui is started
    /// while connecting to a server.
    fn init(&mut self, imp: &mut dyn UiImport, in_game_load: bool) -> Q3Result<()>;
    /// `UI_Shutdown` (`UI_SHUTDOWN`).
    fn shutdown(&mut self, imp: &mut dyn UiImport) -> Q3Result<()>;
    /// `UI_KeyEvent` (`UI_KEY_EVENT`): `key` may carry `K_CHAR_FLAG` for a
    /// typed character.
    fn key_event(&mut self, imp: &mut dyn UiImport, key: i32, down: bool) -> Q3Result<()>;
    /// `UI_MouseEvent` (`UI_MOUSE_EVENT`).
    fn mouse_event(&mut self, imp: &mut dyn UiImport, dx: i32, dy: i32) -> Q3Result<()>;
    /// `UI_Refresh` (`UI_REFRESH`): draws the active menu; `realtime` is
    /// `cls.realtime`.
    fn refresh(&mut self, imp: &mut dyn UiImport, realtime: i32) -> Q3Result<()>;
    /// `UI_IsFullscreen` (`UI_IS_FULLSCREEN`): whether the menu covers the
    /// whole screen (nothing under it is drawn).
    fn is_fullscreen(&mut self, imp: &mut dyn UiImport) -> Q3Result<bool>;
    /// `UI_SetActiveMenu` (`UI_SET_ACTIVE_MENU`): `UIMENU_*`.
    fn set_active_menu(&mut self, imp: &mut dyn UiImport, menu: i32) -> Q3Result<()>;
    /// `UI_ConsoleCommand` (`UI_CONSOLE_COMMAND`): a console command the ui
    /// may handle; false if it isn't one.
    fn console_command(&mut self, imp: &mut dyn UiImport, realtime: i32) -> Q3Result<bool>;
    /// `UI_DrawConnectScreen` (`UI_DRAW_CONNECT_SCREEN`): if `!overlay`
    /// the background is drawn, otherwise it is overlaid on whatever the
    /// cgame has drawn.
    fn draw_connect_screen(&mut self, imp: &mut dyn UiImport, overlay: bool) -> Q3Result<()>;
    /// `UI_HASUNIQUECDKEY`: true for the base game (and mods with their
    /// own key), false for other mods.
    fn has_unique_cdkey(&mut self, imp: &mut dyn UiImport) -> Q3Result<bool>;
}
