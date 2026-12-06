//! The engine executable: startup and the frame loop.
//!
//! Port of the top of `code/qcommon/common.c` (`Com_Init`, `Com_Frame`,
//! `Cmd_ExecuteString`, `Cbuf_Execute`) and the dedicated console of
//! `code/unix/unix_main.c`. Only the dedicated server runs for now; the
//! client arrives in a later phase.
//!
//! Usage: `quake3 +set fs_basepath <dir> +set dedicated 1 +map q3dm17`.

use std::sync::mpsc::{self, Receiver};

use q3_common::cmd::Lookup;
use q3_common::common::{CmdOwner, Common};
use q3_common::cvar::{Cvars, flags};
use q3_common::error::{ComError, ErrorKind, Q3Result};
use q3_common::fs::{FileSystem, FsConfig};
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::NetSrc;
use q3_server::Server;
use q3_shared::com_printf;

const Q3_VERSION: &str = "Q3 1.32 (Rust)";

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

impl Engine {
    /// `Com_Init`.
    fn init(args: &[String]) -> Q3Result<Engine> {
        com_printf!("{} {} {}\n", Q3_VERSION, std::env::consts::ARCH, std::env::consts::OS);
        let lines = parse_command_line(args);

        let mut cvars = Cvars::new();
        startup_variable(&mut cvars, &lines, None);
        q3_shared::print::set_developer(cvars.variable_integer("developer") != 0);

        let base = std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let home = std::env::var("HOME").map(|h| format!("{h}/.q3a")).unwrap_or_default();
        let fs = FileSystem::new(&mut cvars, &FsConfig { base_path: base, home_path: home })?;
        let mut com = Common::new(cvars, fs);
        for name in COMMON_COMMANDS {
            com.cmds.add(name, Some(CmdOwner::Common));
        }
        // CL_InitKeyCommands runs even on a dedicated server, so the binds
        // in default.cfg are accepted (and ignored until the client exists)
        for name in ["bind", "unbind", "unbindall", "bindlist"] {
            com.cmds.add(name, Some(CmdOwner::Client));
        }

        let mut engine = Engine {
            sv: Server::new(&mut com),
            com,
            last_time: 0,
            quit: false,
            console: spawn_console(),
            dedicated: false,
        };

        engine.com.cbuf.add_text("exec default.cfg\n");
        let safe = lines.iter().any(|l| l.eq_ignore_ascii_case("safe") || l.eq_ignore_ascii_case("cvar_restart"));
        if !safe {
            engine.com.cbuf.add_text("exec q3config.cfg\n");
        }
        engine.com.cbuf.add_text("exec autoexec.cfg\n");
        engine.cbuf_execute();

        // override anything from the config files with command line args
        startup_variable(&mut engine.com.cvars, &lines, None);

        // only a dedicated server can run until the client is ported
        let cv = &mut engine.com.cvars;
        cv.get("dedicated", "1", flags::LATCH);
        if cv.variable_integer("dedicated") == 0 {
            com_printf!("No client yet: forcing dedicated 1\n");
            cv.set2("dedicated", Some("1"), true);
        }
        cv.get("dedicated", "1", flags::LATCH);
        engine.dedicated = true;
        cv.get("com_maxfps", "85", flags::ARCHIVE);
        cv.get("developer", "0", flags::TEMP);
        cv.get("timescale", "1", flags::CHEAT | flags::SYSTEMINFO);
        cv.get("fixedtime", "0", flags::CHEAT);
        cv.get("cl_paused", "0", flags::ROM);
        cv.get("sv_paused", "0", flags::ROM);
        cv.get("cl_running", "0", flags::ROM);
        cv.get("version", &format!("{Q3_VERSION} {} {}", std::env::consts::ARCH, std::env::consts::OS), flags::ROM | flags::SERVERINFO);

        engine.com.net.open_ip(&mut engine.com.cvars)?;
        engine.sv.with_ctx(&mut engine.com, |ctx| ctx.add_operator_commands());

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
                let (sv, com) = (&mut self.sv, &mut self.com);
                if sv.with_ctx(com, |ctx| ctx.execute_operator_command(&name))? {
                    return Ok(());
                }
            }
            Lookup::Handler(CmdOwner::Client) => return Ok(()),
            Lookup::Forward | Lookup::NotFound => {}
        }
        // check cvars
        let args = self.com.args.as_slice().to_vec();
        if self.com.cvars.command(&args) {
            return Ok(());
        }
        // check server game commands
        let (sv, com) = (&mut self.sv, &mut self.com);
        if sv.with_ctx(com, |ctx| ctx.game_command())? {
            return Ok(());
        }
        com_printf!("Unknown command \"{}\"\n", name);
        Ok(())
    }

    /// The commands of `common.c`, `cmd.c` and `cvar.c`.
    fn common_command(&mut self, name: &str) -> Q3Result<()> {
        let args = self.com.args.as_slice().to_vec();
        match name.to_ascii_lowercase().as_str() {
            "quit" => {
                let (sv, com) = (&mut self.sv, &mut self.com);
                sv.with_ctx(com, |ctx| ctx.shutdown("Server quit\n", false))?;
                self.quit = true;
            }
            "exec" => {
                if args.len() != 2 {
                    com_printf!("exec <filename> : execute a script file\n");
                    return Ok(());
                }
                let f = q3_shared::strings::default_extension(&args[1], ".cfg");
                match self.com.fs.read_text(&f) {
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
                com_printf!("Writing {}.\n", f);
                self.write_config(&f);
            }
            "error" => q3_common::drop_error!("Testing drop error"),
            _ => {}
        }
        Ok(())
    }

    /// `Com_WriteConfigToFile`.
    fn write_config(&mut self, filename: &str) {
        let mut out = String::from("// generated by quake, do not modify\n");
        self.com.cvars.write_variables(&mut out);
        self.com.fs.write_file(filename, &q3_shared::latin1::encode(&out));
    }

    /// `Com_Error` caught at the frame loop: a drop shuts the server down
    /// and keeps running; anything else quits.
    fn handle_error(&mut self, e: ComError) {
        match e.kind {
            ErrorKind::Drop | ErrorKind::ServerDisconnect | ErrorKind::Disconnect => {
                com_printf!("********************\nERROR: {}\n********************\n", e.message);
                let msg = format!("Server crashed: {}\n", e.message);
                let (sv, com) = (&mut self.sv, &mut self.com);
                let _ = sv.with_ctx(com, |ctx| ctx.shutdown(&msg, false));
            }
            ErrorKind::Fatal | ErrorKind::NeedCd => {
                let (sv, com) = (&mut self.sv, &mut self.com);
                let _ = sv.with_ctx(com, |ctx| ctx.shutdown(&format!("Server fatal crashed: {}\n", e.message), true));
                com_printf!("FATAL: {}\n", e.message);
                std::process::exit(1);
            }
        }
    }

    /// `Com_EventLoop`: console lines and network packets.
    fn event_loop(&mut self) -> Q3Result<()> {
        while let Ok(line) = self.console.try_recv() {
            self.com.cbuf.add_text(&line);
        }
        loop {
            // loopback packets first, then the socket
            let packet = self.com.net.get_loop_packet(NetSrc::Server).or_else(|| self.com.net.get_packet());
            let Some((from, data)) = packet else { break };
            if data.len() > MAX_MSGLEN {
                com_printf!("Com_EventLoop: oversize packet\n");
                continue;
            }
            if self.com.cvars.variable_integer("sv_running") == 0 {
                continue;
            }
            let mut msg = Msg::from_bytes(&data, MAX_MSGLEN);
            let (sv, com) = (&mut self.sv, &mut self.com);
            let rcon = sv.with_ctx(com, |ctx| ctx.packet_event(from, &mut msg))?;
            if let Some(req) = rcon {
                self.run_rcon(req)?;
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

    /// `Com_Frame`.
    fn frame(&mut self) -> Q3Result<()> {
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
            if msec >= 1 {
                break msec;
            }
            std::thread::yield_now();
        };
        self.cbuf_execute();
        self.last_time = self.com.frame_time;

        // Com_ModifyMsec
        let msec = self.modify_msec(msec);

        let (sv, com) = (&mut self.sv, &mut self.com);
        sv.with_ctx(com, |ctx| ctx.frame(msec))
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut engine = match Engine::init(&args) {
        Ok(e) => e,
        Err(e) => {
            com_printf!("Com_Init failed: {}\n", e.message);
            std::process::exit(1);
        }
    };
    engine.cbuf_execute();
    while !engine.quit {
        if let Err(e) = engine.frame() {
            engine.handle_error(e);
        }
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
}
