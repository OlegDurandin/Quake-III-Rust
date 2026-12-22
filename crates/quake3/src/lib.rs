//! The engine executable: startup and the frame loop.
//!
//! Port of the top of `code/qcommon/common.c` (`Com_Init`, `Com_Frame`,
//! `Cmd_ExecuteString`, `Cbuf_Execute`) and the dedicated console of
//! `code/unix/unix_main.c`. With `dedicated 0` the client runs too, in a
//! window (`q3-platform`): winit owns the main thread and runs a frame
//! whenever it is idle; for now with the null renderer and sound (phases 7
//! and 8).
//!
//! Usage: `quake3 +set fs_basepath <dir> +set dedicated 1 +map q3dm17`.
//!
//! The library runs the engine as a product ([`Setup`]): the `quake3`
//! binary as the original game, the `ferrovane` binary as the game of
//! stage 5 (GAME.md).

mod platform;

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use q3_common::cmd::Lookup;
use q3_common::common::{CmdOwner, Common};
use q3_common::cvar::{Cvars, flags};
use q3_common::error::{ComError, ErrorKind, Q3Result};
use q3_common::fs::{FileSystem, FsConfig};
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::NetSrc;
use q3_client::{Client, ConnState};
use q3_platform::SysEventKind;
use q3_server::Server;
use q3_shared::{com_dprintf, com_printf};


/// Engine commands implemented here (`Com_Init`, `Cmd_Init`, `Cvar_Init`).
const COMMON_COMMANDS: &[&str] = &[
    "quit", "exec", "echo", "vstr", "wait", "cmdlist", "set", "sets", "setu", "seta", "toggle", "reset",
    "cvarlist", "writeconfig", "error",
];

/// The whole engine.
struct Engine {
    com: Common,
    sv: Server,
    /// `lastTime` of `Com_Frame`.
    last_time: i32,
    quit: bool,
    console: Receiver<String>,
    dedicated: bool,
    /// The client, unless dedicated.
    cl: Option<Client>,
    /// Console output not yet handed to the client console
    /// (`CL_ConsolePrint` from `Com_Printf`).
    print_buf: Arc<Mutex<String>>,
    /// The client's window and input.
    platform: Option<platform::ClientPlatform>,
}

/// `Com_ParseCommandLine`: splits the command line into console lines at
/// each `+` outside quotes.
fn parse_command_line(args: &[String]) -> Vec<String> {
    let line = args.join(" ");
    let mut lines = vec![String::new()];
    let mut inq = false;
    for c in line.chars() {
        if c == '"' {
            inq = !inq;
        }
        if (c == '+' && !inq) || c == '\n' || c == '\r' {
            lines.push(String::new());
            continue;
        }
        lines.last_mut().unwrap().push(c);
    }
    lines.into_iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

/// `Com_StartupVariable`: applies the `set` lines of the command line,
/// only `only` if given.
fn startup_variable(cvars: &mut Cvars, lines: &[String], only: Option<&str>) {
    for l in lines {
        let a = q3_common::cmd::CmdArgs::tokenize(l);
        if a.argv(0) != "set" {
            continue;
        }
        let name = a.argv(1);
        if only.is_none_or(|m| m == name) {
            cvars.set(name, a.argv(2));
            cvars.get(name, "", 0).add_flags(flags::USER_CREATED);
        }
    }
}

/// Whether the command line sets `dedicated` (`Com_Init` reads it before
/// the configs, and the cvar is latched).
fn dedicated_from_command_line(lines: &[String]) -> bool {
    let mut dedicated = false;
    for l in lines {
        let a = q3_common::cmd::CmdArgs::tokenize(l);
        if a.argv(0) == "set" && a.argv(1).eq_ignore_ascii_case("dedicated") {
            dedicated = q3_shared::strings::atoi(a.argv(2)) != 0;
        }
    }
    dedicated
}

/// Reads stdin lines for the dedicated console (`Sys_ConsoleInput`).
fn spawn_console() -> Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        while std::io::stdin().read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
            if tx.send(std::mem::take(&mut line)).is_err() {
                break;
            }
        }
    });
    rx
}

/// `Sys_StripAppBundle`: the data directory beside a macOS application.
#[cfg(target_os = "macos")]
fn bundle_parent(executable: &std::path::Path) -> Option<&std::path::Path> {
    let macos = executable.parent()?;
    if !macos.ends_with("Contents/MacOS") {
        return None;
    }
    let bundle = macos.parent()?.parent()?;
    bundle.parent().filter(|_| bundle.extension().is_some_and(|ext| ext == "app"))
}

/// What the engine runs as: the product's names, its base game directory
/// and its native game modules.
pub struct Setup {
    /// The window title, version, config file and home directory.
    pub product: q3_common::product::Product,
    /// The base game directory (`BASEGAME`, ioq3's `com_basegame`).
    pub base_game: &'static str,
    /// Makes the native cgame.
    pub cgame: fn() -> Box<dyn q3_cgame::CgameExport>,
    /// Makes the native ui.
    pub ui: fn() -> Box<dyn q3_ui::UiExport>,
    /// Called once at start-up, before the engine exists: sets process-wide
    /// game rules (the bg profile) and the like.
    pub prepare: fn(),
}

impl Setup {
    /// The original game: baseq3 with its native modules.
    pub fn baseq3() -> Setup {
        Setup {
            product: q3_common::product::ORIGINAL,
            base_game: q3_common::fs::BASEGAME,
            cgame: || Box::new(q3_cgame::Cg::new()),
            ui: || Box::new(q3_ui::Ui::new()),
            prepare: || {},
        }
    }
}

static SETUP: std::sync::OnceLock<Setup> = std::sync::OnceLock::new();

/// The setup [`run`] was given; the original game's before that (tests).
fn setup() -> &'static Setup {
    SETUP.get_or_init(Setup::baseq3)
}

/// `Sys_DefaultHomePath` and the platform default for `fs_basepath`.
fn default_fs_config() -> FsConfig {
    let cwd = std::env::current_dir().unwrap_or_default();
    #[cfg(target_os = "macos")]
    let base = std::env::current_exe().ok().as_deref().and_then(bundle_parent)
        .map_or(cwd, std::path::Path::to_path_buf);
    #[cfg(not(target_os = "macos"))]
    let base = cwd;
    let dir = q3_common::product::get().home_dir;
    // the original's directory outside macOS is `.q3a`, not its dot name
    let suffix = if cfg!(target_os = "macos") {
        format!("Library/Application Support/{dir}")
    } else if dir == q3_common::product::ORIGINAL.home_dir {
        ".q3a".to_owned()
    } else {
        format!(".{}", dir.to_ascii_lowercase())
    };
    let home = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(suffix)).unwrap_or_default();
    FsConfig { base_path: base.to_string_lossy().into_owned(), home_path: home.to_string_lossy().into_owned() }
}

impl Engine {
    /// `Com_Init`.
    fn init(args: &[String]) -> Q3Result<Engine> {
        com_printf!("{} {} {}\n", q3_common::product::get().version, std::env::consts::ARCH, std::env::consts::OS);
        let lines = parse_command_line(args);

        let mut cvars = Cvars::new();
        startup_variable(&mut cvars, &lines, None);
        q3_shared::print::set_developer(cvars.variable_integer("developer") != 0);

        let fs = FileSystem::new(&mut cvars, &default_fs_config())?;
        let mut com = Common::new(cvars, fs);
        for name in COMMON_COMMANDS {
            com.cmds.add(name, Some(CmdOwner::Common));
        }

        let mut engine = Engine {
            sv: Server::new(&mut com),
            com,
            last_time: 0,
            quit: false,
            console: spawn_console(),
            dedicated: false,
            cl: None,
            print_buf: Arc::new(Mutex::new(String::new())),
            platform: None,
        };

        engine.sv.register_baseq3_game();

        // the client exists unless dedicated is set on the command line
        // (the cvar is latched: the config can't change it for this run)
        let dedicated = engine.com.cvars.get("dedicated", "0", flags::LATCH).integer() != 0;
        engine.dedicated = dedicated;
        if !dedicated {
            engine.start_client_output();
            // the renderer is made before the configs run: a cl_renderer
            // set in them is read ahead, in the order they will be executed
            let safe = lines.iter().any(|l| l.eq_ignore_ascii_case("safe") || l.eq_ignore_ascii_case("cvar_restart"));
            let config_file = q3_common::product::get().config_file;
            let configs: &[&str] = if safe { &["autoexec.cfg"] } else { &[config_file, "autoexec.cfg"] };
            let config: Option<String> = configs.iter().filter_map(|f| engine.com.fs.read_text(f)).reduce(|a, b| a + "\n" + &b);
            let (platform, re) = platform::ClientPlatform::new(&mut engine.com.cvars, config.as_deref());
            engine.platform = Some(platform);
            let mut cl = Client::new(re, platform::create_sound(&mut engine.com.cvars));
            cl.register_native_cgame(setup().cgame);
            cl.register_native_ui(setup().ui);
            // CL_InitKeyCommands, before the configs so their binds work
            cl.with_ctx(&mut engine.com, |ctx| ctx.init_key_commands());
            engine.cl = Some(cl);
        }

        engine.com.cbuf.add_text("exec default.cfg\n");
        let safe = lines.iter().any(|l| l.eq_ignore_ascii_case("safe") || l.eq_ignore_ascii_case("cvar_restart"));
        if !safe {
            engine.com.cbuf.add_text(&format!("exec {}\n", q3_common::product::get().config_file));
        }
        engine.com.cbuf.add_text("exec autoexec.cfg\n");
        engine.cbuf_execute();

        // override anything from the config files with command line args
        startup_variable(&mut engine.com.cvars, &lines, None);

        // if any archived cvars are modified after this, we will trigger a
        // writing of the config file
        engine.com.cvars.modified_flags &= !flags::ARCHIVE;

        if engine.dedicated {
            // CL_InitKeyCommands runs even on a dedicated server, so the
            // binds in default.cfg are accepted (and ignored)
            for name in ["bind", "unbind", "unbindall", "bindlist"] {
                engine.com.cmds.add(name, Some(CmdOwner::Client));
            }
        }
        let cv = &mut engine.com.cvars;
        cv.get("com_maxfps", "85", flags::ARCHIVE);
        cv.get("developer", "0", flags::TEMP);
        cv.get("timescale", "1", flags::CHEAT | flags::SYSTEMINFO);
        cv.get("fixedtime", "0", flags::CHEAT);
        cv.get("cl_paused", "0", flags::ROM);
        cv.get("sv_paused", "0", flags::ROM);
        cv.get("cl_running", "0", flags::ROM);
        cv.get("version", &format!("{} {} {}", q3_common::product::get().version, std::env::consts::ARCH, std::env::consts::OS), flags::ROM | flags::SERVERINFO);

        engine.com.net.open_ip(&mut engine.com.cvars)?;
        engine.sv.with_ctx(&mut engine.com, |ctx| ctx.add_operator_commands());
        if let Some(cl) = &mut engine.cl {
            // CL_Init, then CL_StartHunkUsers at the end of Com_Init
            cl.with_ctx(&mut engine.com, |ctx| ctx.init().and_then(|_| ctx.start_hunk_users()))?;
        }
        if let Some(p) = &mut engine.platform {
            p.open_window(&mut engine.com.cvars);
        }

        engine.com.frame_time = engine.com.milliseconds();
        for l in &lines {
            if !q3_shared::strings::eq_nocase_n(l, "set", 3) {
                engine.com.cbuf.add_text(l);
                engine.com.cbuf.add_text("\n");
            }
        }
        com_printf!("--- Common Initialization Complete ---\n");
        Ok(engine)
    }

    /// `Cbuf_Execute`.
    fn cbuf_execute(&mut self) {
        while let Some(line) = self.com.cbuf.next_line() {
            if let Err(e) = self.execute_string(&line) {
                self.handle_error(e);
            }
            if self.quit {
                return;
            }
        }
    }

    /// `Cmd_ExecuteString`: engine commands, then cvars, then the game.
    fn execute_string(&mut self, text: &str) -> Q3Result<()> {
        self.com.tokenize(text);
        if self.com.args.argc() == 0 {
            return Ok(());
        }
        let name = self.com.args.argv(0).to_string();
        match self.com.cmds.lookup(&name) {
            Lookup::Handler(CmdOwner::Common) => return self.common_command(&name),
            Lookup::Handler(CmdOwner::Server) => {
                self.client_map_loading(&name)?;
                let (sv, com) = (&mut self.sv, &mut self.com);
                if sv.with_ctx(com, |ctx| ctx.execute_operator_command(&name))? {
                    return Ok(());
                }
            }
            Lookup::Handler(CmdOwner::Client) => {
                if let Some(cl) = &mut self.cl
                    && cl.with_ctx(&mut self.com, |ctx| ctx.execute_client_command(&name))?
                {
                    return Ok(());
                }
                if self.cl.is_none() {
                    return Ok(()); // key commands on a dedicated server
                }
            }
            Lookup::Forward | Lookup::NotFound => {}
        }
        // check cvars
        let args = self.com.args.as_slice().to_vec();
        if self.com.cvars.command(&args) {
            return Ok(());
        }
        // check server game commands
        if self.com.cvars.variable_integer("sv_running") != 0 {
            let (sv, com) = (&mut self.sv, &mut self.com);
            if sv.with_ctx(com, |ctx| ctx.game_command())? {
                return Ok(());
            }
        }
        if let Some(cl) = &mut self.cl {
            // check client game commands, then ui commands, then send it to
            // the server
            let line = text.to_string();
            return cl.with_ctx(&mut self.com, |ctx| {
                if ctx.cgame_command()? || ctx.ui_command()? {
                    return Ok(());
                }
                ctx.forward_command_to_server(&line)
            });
        }
        com_printf!("Unknown command \"{}\"\n", name);
        Ok(())
    }

    /// `SV_SpawnServer` calls `CL_MapLoading` and `CL_ShutdownAll` when the
    /// client runs; the server crate can't, so a map command that will
    /// spawn a server does it first.
    fn client_map_loading(&mut self, name: &str) -> Q3Result<()> {
        let Some(cl) = &mut self.cl else { return Ok(()) };
        let lower = name.to_ascii_lowercase();
        if !matches!(lower.as_str(), "map" | "devmap" | "spmap" | "spdevmap") || self.com.args.argc() < 2 {
            return Ok(());
        }
        let bsp = format!("maps/{}.bsp", self.com.args.argv(1));
        if self.com.fs.read_file(&bsp).is_none() {
            return Ok(()); // SV_Map_f prints "Can't find map"
        }
        // the map command's own arguments must survive the client code
        let args = self.com.args.clone();
        cl.with_ctx(&mut self.com, |ctx| ctx.map_loading().and_then(|_| ctx.shutdown_all()))?;
        self.com.args = args;
        Ok(())
    }

    /// Prints go to stdout and are queued for the client console.
    fn start_client_output(&mut self) {
        let buf = self.print_buf.clone();
        q3_shared::print::set_sink(Some(Box::new(move |s: &str| {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(s.as_bytes());
            let _ = out.flush();
            buf.lock().unwrap_or_else(|e| e.into_inner()).push_str(s);
        })));
    }

    /// Hands queued console output to the client console.
    fn flush_client_output(&mut self) {
        let Some(cl) = &mut self.cl else { return };
        let text = std::mem::take(&mut *self.print_buf.lock().unwrap_or_else(|e| e.into_inner()));
        if !text.is_empty() {
            let realtime = cl.cls.realtime;
            cl.con.print(&text, realtime);
        }
    }

    /// The commands of `common.c`, `cmd.c` and `cvar.c`.
    fn common_command(&mut self, name: &str) -> Q3Result<()> {
        let args = self.com.args.as_slice().to_vec();
        match name.to_ascii_lowercase().as_str() {
            "quit" => {
                // Com_Quit_f
                let (sv, com) = (&mut self.sv, &mut self.com);
                sv.with_ctx(com, |ctx| ctx.shutdown("Server quit\n", false))?;
                if let Some(cl) = &mut self.cl {
                    cl.with_ctx(&mut self.com, |ctx| ctx.shutdown())?;
                }
                self.quit = true;
            }
            "exec" => {
                if args.len() != 2 {
                    com_printf!("exec <filename> : execute a script file\n");
                    return Ok(());
                }
                let f = q3_shared::strings::default_extension(&args[1], ".cfg");
                match self.com.fs.read_file(&f).map(|bytes| q3_shared::latin1::decode_local_text(&bytes)) {
                    Some(text) => {
                        com_printf!("execing {}\n", args[1]);
                        self.com.cbuf.insert_text(&text);
                    }
                    None => com_printf!("couldn't exec {}\n", args[1]),
                }
            }
            "echo" => com_printf!("{}\n", self.com.args.args()),
            "vstr" => {
                if args.len() != 2 {
                    com_printf!("vstr <variablename> : execute a variable command\n");
                    return Ok(());
                }
                let v = self.com.cvars.variable_string(&args[1]);
                self.com.cbuf.insert_text(&format!("{v}\n"));
            }
            "wait" => {
                let n = args.get(1).map_or(1, |s| q3_shared::strings::atoi(s));
                self.com.cbuf.set_wait(n);
            }
            "cmdlist" => self.com.cmds.list(args.get(1).map(String::as_str)),
            "set" => self.com.cvars.cmd_set(&args, 0),
            "sets" => self.com.cvars.cmd_set(&args, flags::SERVERINFO),
            "setu" => self.com.cvars.cmd_set(&args, flags::USERINFO),
            "seta" => self.com.cvars.cmd_set(&args, flags::ARCHIVE),
            "toggle" => self.com.cvars.cmd_toggle(&args),
            "reset" => self.com.cvars.cmd_reset(&args),
            "cvarlist" => self.com.cvars.cmd_list(&args),
            "writeconfig" => {
                if args.len() != 2 {
                    com_printf!("Usage: writeconfig <filename>\n");
                    return Ok(());
                }
                let f = q3_shared::strings::default_extension(&args[1], ".cfg");
                // ioq3: only .cfg files, so the command can't overwrite a
                // pk3 or a library
                if !f.to_ascii_lowercase().ends_with(".cfg") {
                    com_printf!("Com_WriteConfig_f: Only the \".cfg\" extension is supported by this command!\n");
                    return Ok(());
                }
                com_printf!("Writing {}.\n", f);
                self.write_config(&f);
            }
            "error" => q3_common::drop_error!("Testing drop error"),
            _ => {}
        }
        Ok(())
    }

    /// `Com_WriteConfigToFile`: the key bindings (`Key_WriteBindings`)
    /// and the archived cvars.
    fn write_config(&mut self, filename: &str) {
        let mut out = String::from("// generated by quake, do not modify\n");
        if let Some(cl) = &self.cl {
            out.push_str(&cl.keys.write_bindings());
        }
        self.com.cvars.write_variables(&mut out);
        self.com.fs.write_file(filename, &q3_shared::latin1::encode_local_text(&out));
    }

    /// `Com_Error` caught at the frame loop: a drop shuts the server down,
    /// disconnects the client and keeps running; anything else quits.
    fn handle_error(&mut self, e: ComError) {
        match e.kind {
            ErrorKind::ServerDisconnect | ErrorKind::Disconnect => {
                // our extension: C drops these silently; with `developer 1`
                // the console says which one it was (an escape key, the
                // disconnect command, or the server)
                com_dprintf!("{}\n", e.message);
                let (sv, com) = (&mut self.sv, &mut self.com);
                let _ = sv.with_ctx(com, |ctx| ctx.shutdown("Server disconnected", false));
                self.client_drop();
            }
            ErrorKind::Drop => {
                com_printf!("********************\nERROR: {}\n********************\n", e.message);
                let msg = format!("Server crashed: {}\n", e.message);
                let (sv, com) = (&mut self.sv, &mut self.com);
                let _ = sv.with_ctx(com, |ctx| ctx.shutdown(&msg, false));
                self.client_drop();
            }
            ErrorKind::NeedCd if self.cl.is_some() => {
                let (sv, com) = (&mut self.sv, &mut self.com);
                let _ = sv.with_ctx(com, |ctx| ctx.shutdown("Server didn't have CD\n", false));
                self.client_drop();
                if let Some(cl) = &mut self.cl {
                    cl.with_ctx(&mut self.com, |ctx| ctx.cd_dialog());
                }
            }
            ErrorKind::Fatal | ErrorKind::NeedCd => {
                let (sv, com) = (&mut self.sv, &mut self.com);
                let _ = sv.with_ctx(com, |ctx| ctx.shutdown(&format!("Server fatal crashed: {}\n", e.message), true));
                com_printf!("FATAL: {}\n", e.message);
                std::process::exit(1);
            }
        }
    }

    /// The client half of `Com_Error`: `CL_Disconnect( qtrue )`,
    /// `CL_FlushMemory()`.
    fn client_drop(&mut self) {
        if let Some(cl) = &mut self.cl {
            let r = cl.with_ctx(&mut self.com, |ctx| ctx.disconnect(true).and_then(|_| ctx.flush_memory()));
            if let Err(e) = r {
                com_printf!("ERROR during client disconnect: {}\n", e.message);
            }
        }
    }

    /// `Com_EventLoop`: input events, console lines and network packets.
    fn event_loop(&mut self) -> Q3Result<()> {
        self.input_events()?;
        while let Ok(line) = self.console.try_recv() {
            self.com.cbuf.add_text(&line);
        }
        loop {
            // loopback packets first (client, then server), then the socket
            if self.cl.is_some()
                && let Some((from, data)) = self.com.net.get_loop_packet(NetSrc::Client)
            {
                let mut msg = Msg::from_bytes(&data, MAX_MSGLEN);
                let cl = self.cl.as_mut().unwrap();
                cl.with_ctx(&mut self.com, |ctx| ctx.packet_event(from, &mut msg))?;
                continue;
            }
            let (packet, to_server) = match self.com.net.get_loop_packet(NetSrc::Server) {
                Some(p) => (Some(p), true),
                None => (self.com.net.get_packet(), false),
            };
            let Some((from, data)) = packet else { break };
            if data.len() > MAX_MSGLEN {
                com_printf!("Com_EventLoop: oversize packet\n");
                continue;
            }
            let mut msg = Msg::from_bytes(&data, MAX_MSGLEN);
            if self.com.cvars.variable_integer("sv_running") == 0 {
                // network packets go to the client when no server runs
                if !to_server && let Some(cl) = &mut self.cl {
                    cl.with_ctx(&mut self.com, |ctx| ctx.packet_event(from, &mut msg))?;
                }
                continue;
            }
            let (sv, com) = (&mut self.sv, &mut self.com);
            let rcon = sv.with_ctx(com, |ctx| ctx.packet_event(from, &mut msg))?;
            if let Some(req) = rcon {
                self.run_rcon(req)?;
            }
        }
        Ok(())
    }

    /// `IN_Frame` and the input part of `Com_EventLoop`: grabs or releases
    /// the mouse, then hands the queued window events to the client.
    fn input_events(&mut self) -> Q3Result<()> {
        let (Some(p), Some(cl)) = (&mut self.platform, &mut self.cl) else { return Ok(()) };
        let state = cl.cls.state;
        let loading = state != ConnState::Disconnected && state != ConnState::Active;
        p.input_frame(&self.com.cvars, cl.cls.key_catchers, loading);
        while let Some(ev) = p.input.get_event() {
            match ev.kind {
                SysEventKind::Key { key, down, repeat } => {
                    // ioq3: auto-repeat only reaches the console, ui, chat
                    // and cgame, not the binds
                    if repeat && cl.cls.key_catchers == 0 {
                        continue;
                    }
                    cl.with_ctx(&mut self.com, |ctx| ctx.key_event(key, down, ev.time as u32))?;
                }
                SysEventKind::Char(c) => cl.with_ctx(&mut self.com, |ctx| ctx.char_event(c))?,
                SysEventKind::Mouse { dx, dy } => cl.with_ctx(&mut self.com, |ctx| ctx.mouse_event(dx, dy, ev.time))?,
                // ioq3: closing the window quits
                SysEventKind::Quit => self.com.cbuf.add_text("quit\n"),
                SysEventKind::Focus(focused) => {
                    self.com.cvars.set("com_unfocused", if focused { "0" } else { "1" });
                    // VID_AppActivate: no key stays down across a focus change
                    cl.with_ctx(&mut self.com, |ctx| ctx.key_clear_states())?;
                }
                SysEventKind::Minimized(m) => self.com.cvars.set("com_minimized", if m { "1" } else { "0" }),
                // the renderer reads GlWindow::drawable_size; the window
                // isn't user-resizable, so modes change through vid_restart
                SysEventKind::Resize { .. } => {}
            }
        }
        Ok(())
    }

    /// Runs an rcon command with the console output captured and sends the
    /// output back (`Com_BeginRedirect` / `SV_FlushRedirect`).
    fn run_rcon(&mut self, req: q3_server::RconRequest) -> Q3Result<()> {
        let buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let sink = buf.clone();
        let old = q3_shared::print::set_sink(Some(Box::new(move |s: &str| {
            sink.lock().unwrap_or_else(|e| e.into_inner()).push_str(s);
        })));
        let r = self.execute_string(&req.command);
        q3_shared::print::set_sink(old);
        let out = std::mem::take(&mut *buf.lock().unwrap_or_else(|e| e.into_inner()));
        let (sv, com) = (&mut self.sv, &mut self.com);
        sv.with_ctx(com, |ctx| ctx.rcon_reply(req.from, &out));
        r
    }

    /// `Com_WriteConfiguration`: writes the config file (q3config.cfg) if an archived cvar
    /// or a binding changed. (The engine exists only once `Com_Init` is
    /// done, which is C's `com_fullyInitialized` check; the CD key isn't
    /// kept.)
    fn write_configuration(&mut self) {
        if self.com.cvars.modified_flags & flags::ARCHIVE == 0 {
            return;
        }
        self.com.cvars.modified_flags &= !flags::ARCHIVE;
        self.write_config(q3_common::product::get().config_file);
    }

    /// `Com_Frame`.
    fn frame(&mut self) -> Q3Result<()> {
        // write config file if anything changed
        self.write_configuration();
        // (a dedicated server sleeps inside SV_Frame until the next server
        // frame is due or a packet arrives)

        // spin until at least a millisecond has passed
        let msec = loop {
            self.event_loop()?;
            self.com.frame_time = self.com.milliseconds();
            if self.last_time > self.com.frame_time {
                self.last_time = self.com.frame_time; // possible on the first frame
            }
            let msec = self.com.frame_time - self.last_time;
            // a client frame waits for com_maxfps
            let min_msec = match self.com.cvars.variable_integer("com_maxfps") {
                fps if fps > 0 && self.cl.is_some() && !self.dedicated => (1000 / fps).max(1),
                _ => 1,
            };
            if msec >= min_msec {
                break msec;
            }
            if self.cl.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            } else {
                std::thread::yield_now();
            }
        };
        self.cbuf_execute();
        self.last_time = self.com.frame_time;

        // Com_ModifyMsec
        let msec = self.modify_msec(msec);

        let (sv, com) = (&mut self.sv, &mut self.com);
        sv.with_ctx(com, |ctx| ctx.frame(msec))?;

        // the server frame may have queued commands (sv_killserver, ...)
        self.flush_client_output();
        if let Some(cl) = &mut self.cl {
            cl.with_ctx(&mut self.com, |ctx| ctx.frame(msec))?;
        }
        self.flush_client_output();
        if let Some(p) = &mut self.platform {
            p.end_frame();
        }
        Ok(())
    }

    /// `Com_ModifyMsec`: applies fixedtime/timescale and clamps long
    /// frames.
    fn modify_msec(&mut self, mut msec: i32) -> i32 {
        let fixed = self.com.cvars.variable_integer("fixedtime");
        if fixed != 0 {
            msec = fixed;
        } else {
            let ts = self.com.cvars.variable_value("timescale");
            if ts != 0.0 {
                msec = ((msec as f32 * ts) as i32).max(1);
            }
        }
        // don't let a frame run too long: the server would try to catch up
        let clamp = if self.dedicated { 5000 } else { 200 };
        if msec > clamp {
            if self.dedicated {
                com_printf!("Hitch warning: {} msec frame time\n", msec);
            }
            msec = clamp;
        }
        msec
    }
}

/// `Com_Init`, exiting on failure.
fn init_or_exit(args: &[String]) -> Engine {
    match Engine::init(args) {
        Ok(e) => e,
        Err(e) => {
            com_printf!("Com_Init failed: {}\n", e.message);
            std::process::exit(1);
        }
    }
}

/// The client: winit runs the main thread; the engine starts in the first
/// frame (inside the event loop, so the renderer can open the window) and
/// runs a `Com_Frame` each time the loop is idle.
struct ClientApp {
    args: Vec<String>,
    engine: Option<Engine>,
    start: std::time::Instant,
}

impl q3_platform::PlatformApp for ClientApp {
    fn input(&mut self) -> Option<&mut q3_platform::Input> {
        self.engine.as_mut()?.platform.as_mut().map(|p| &mut p.input)
    }

    fn exiting(&mut self) {
        if let Some(engine) = &mut self.engine
            && !engine.quit
            && let Err(error) = engine.execute_string("quit")
        {
            engine.handle_error(error);
        }
    }

    fn milliseconds(&self) -> i32 {
        match &self.engine {
            Some(e) => e.com.milliseconds(),
            None => self.start.elapsed().as_millis() as i32,
        }
    }

    fn frame(&mut self) -> bool {
        let engine = self.engine.get_or_insert_with(|| init_or_exit(&self.args));
        if engine.platform.as_ref().is_some_and(|p| !p.input.window_ready()) {
            return true;
        }
        if !engine.quit
            && let Err(e) = engine.frame()
        {
            engine.handle_error(e);
        }
        !engine.quit
    }
}

/// Takes our launch switches out of the command line before the engine
/// parses it (`Com_ParseCommandLine` would append a stray word to the
/// preceding `+` command): `--no-focus` leaves the keyboard focus with
/// whichever window has it (`q3_platform::set_take_focus`).
fn take_launch_flags(args: Vec<String>) -> Vec<String> {
    args.into_iter()
        .filter(|a| match a.as_str() {
            "--no-focus" => {
                q3_platform::set_take_focus(false);
                false
            }
            _ => true,
        })
        .collect()
}

/// Runs the engine as `setup` with the process's command line: the
/// executable's `main`.
pub fn run(setup: Setup) {
    q3_common::product::set(setup.product);
    q3_common::fs::set_base_game(setup.base_game);
    (setup.prepare)();
    if SETUP.set(setup).is_err() {
        com_printf!("run: the engine was already set up\n");
    }
    let args = take_launch_flags(std::env::args().skip(1).collect());
    if dedicated_from_command_line(&parse_command_line(&args)) {
        let mut engine = init_or_exit(&args);
        engine.cbuf_execute();
        while !engine.quit {
            if let Err(e) = engine.frame() {
                engine.handle_error(e);
            }
        }
        return;
    }
    let mut app = ClientApp { args, engine: None, start: std::time::Instant::now() };
    if let Err(e) = q3_platform::run(&mut app) {
        com_printf!("Sys_Init: {}\n", e);
        std::process::exit(1);
    }
    if let Some(p) = app.engine.as_mut().and_then(|e| e.platform.as_mut()) {
        p.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_splits_at_plus_outside_quotes() {
        let args: Vec<String> = ["+set", "fs_game", "\"a+b\"", "+map", "q3dm17"].iter().map(|s| s.to_string()).collect();
        assert_eq!(parse_command_line(&args), vec!["set fs_game \"a+b\"", "map q3dm17"]);
    }

    #[test]
    fn dedicated_is_read_from_the_command_line() {
        let lines = |s: &[&str]| parse_command_line(&s.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(dedicated_from_command_line(&lines(&["+set", "dedicated", "1", "+map", "q3dm17"])));
        assert!(dedicated_from_command_line(&lines(&["+set", "dedicated", "2"])));
        assert!(!dedicated_from_command_line(&lines(&["+set", "dedicated", "0"])));
        assert!(!dedicated_from_command_line(&lines(&["+set", "dedicated", "1", "+set", "dedicated", "0"])));
        assert!(!dedicated_from_command_line(&lines(&["+map", "q3dm17"])));
    }
}

#[cfg(test)]
mod native_match_test;
#[cfg(test)]
mod demo_lock_test;
