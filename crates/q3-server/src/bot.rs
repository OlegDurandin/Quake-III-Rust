//! The server side of the bot library.
//!
//! Port of `code/server/sv_bot.c`: the engine services the botlib imports
//! (`BotImport_*`) and the bot helpers the game calls
//! (`SV_BotGetConsoleMessage`, `SV_BotGetSnapshotEntity`).

use q3_botlib::{BotImport, BspTrace};
use q3_shared::math::{Vec3, radius_from_bounds};
use q3_shared::state::Trace;

use crate::{Ctx, MAX_RELIABLE_COMMANDS, PACKET_MASK};

/// The engine as the botlib sees it (`botlib_import_t` filled in by
/// `SV_BotInitBotLib`). Errors from the engine side can't cross the botlib
/// interface: they are printed and an empty result is returned.
pub(crate) struct ServerBotImport<'c, 'a> {
    pub ctx: &'c mut Ctx<'a>,
    /// Bot client commands, run once the botlib call has returned (see
    /// [`Ctx::with_botlib`]).
    pub commands: Vec<(usize, String)>,
}

/// Copies an engine trace into a botlib trace (`BotImport_Trace`); the
/// fields the C code leaves at zero stay zero.
fn bsp_trace_from(trace: &Trace) -> BspTrace {
    let mut t = BspTrace {
        allsolid: trace.allsolid,
        startsolid: trace.startsolid,
        fraction: trace.fraction,
        endpos: trace.endpos,
        ent: trace.entity_num,
        ..Default::default()
    };
    t.plane.dist = trace.plane.dist;
    t.plane.normal = trace.plane.normal;
    t.plane.signbits = trace.plane.signbits;
    t.plane.kind = trace.plane.kind;
    t.surface.value = trace.surface_flags;
    t
}

fn report<T: Default>(r: q3_common::error::Q3Result<T>, what: &str) -> T {
    r.unwrap_or_else(|e| {
        q3_shared::com_printf!("^1Error: {}: {}\n", what, e.message);
        T::default()
    })
}

impl BotImport for ServerBotImport<'_, '_> {
    /// `BotImport_Trace`.
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, passent: i32, contentmask: i32) -> BspTrace {
        let t = report(self.ctx.trace(start, mins, maxs, end, passent, contentmask, false), "BotImport_Trace");
        bsp_trace_from(&t)
    }

    /// `BotImport_EntityTrace`.
    fn entity_trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        entnum: i32,
        contentmask: i32,
    ) -> BspTrace {
        let t = report(
            self.ctx.clip_to_entity(start, mins, maxs, end, entnum, contentmask, false),
            "BotImport_EntityTrace",
        );
        bsp_trace_from(&t)
    }

    /// `BotImport_PointContents`.
    fn point_contents(&mut self, point: Vec3) -> i32 {
        report(self.ctx.point_contents(point, -1), "BotImport_PointContents")
    }

    /// `BotImport_inPVS`.
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
        report(self.ctx.in_pvs(p1, p2, false), "BotImport_inPVS")
    }

    /// `BotImport_BSPEntityData`.
    fn bsp_entity_data(&mut self) -> String {
        self.ctx.com.cm.entity_string().to_string()
    }

    /// `BotImport_BSPModelMinsMaxsOrigin`: a rotated model gets a cube
    /// that holds it in any orientation; the origin is always zero.
    fn bsp_model_mins_maxs_origin(&mut self, modelnum: i32, angles: Vec3) -> (Vec3, Vec3, Vec3) {
        let cm = &self.ctx.com.cm;
        let bounds = cm.inline_model(modelnum).and_then(|h| cm.model_bounds(h));
        let (mut mins, mut maxs) = report(bounds, "BotImport_BSPModelMinsMaxsOrigin");
        if angles[0] != 0.0 || angles[1] != 0.0 || angles[2] != 0.0 {
            let max = radius_from_bounds(mins, maxs);
            mins = Vec3::splat(-max);
            maxs = Vec3::splat(max);
        }
        (mins, maxs, Vec3::ZERO)
    }

    /// `BotClientCommand`.
    fn bot_client_command(&mut self, client: i32, command: &str) {
        if client < 0 || client as usize >= self.ctx.sv.maxclients() {
            return;
        }
        self.commands.push((client as usize, command.to_string()));
    }

    fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
        self.ctx.com.fs.read_file(qpath)
    }

    fn write_file(&mut self, qpath: &str, data: &[u8]) -> bool {
        self.ctx.com.fs.write_file(qpath, data);
        true
    }
}

impl Ctx<'_> {
    /// `SV_BotGetConsoleMessage`: hands the next reliable command sent to a
    /// bot to the game (bots have no network connection to receive them).
    pub(crate) fn bot_get_console_message(&mut self, client: usize, size: usize) -> Option<String> {
        let time = self.sv.time;
        let cl = &mut self.sv.clients[client];
        cl.last_packet_time = time;
        if cl.reliable_acknowledge == cl.reliable_sequence {
            return None;
        }
        cl.reliable_acknowledge += 1;
        let index = (cl.reliable_acknowledge & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize;
        let cmd = &cl.reliable_commands[index];
        if cmd.is_empty() {
            return None;
        }
        Some(crate::init::truncate(cmd, size))
    }

    /// `SV_BotGetSnapshotEntity`: entity number `sequence` of the bot's
    /// current snapshot, or -1.
    pub(crate) fn bot_get_snapshot_entity(&self, client: usize, sequence: i32) -> i32 {
        let cl = &self.sv.clients[client];
        let frame = &cl.frames[(cl.netchan.outgoing_sequence & PACKET_MASK) as usize];
        if sequence < 0 || sequence >= frame.num_entities || self.sv.num_snapshot_entities <= 0 {
            return -1;
        }
        let i = ((frame.first_entity + sequence) % self.sv.num_snapshot_entities) as usize;
        self.sv.snapshot_entities[i].number
    }
}

impl Ctx<'_> {
    /// Runs `f` on the botlib with the engine as its import.
    ///
    /// The botlib is taken out of the server for the call. Bot client
    /// commands (`BotClientCommand`) re-enter the game, so they are queued
    /// and run after `f` returns; the game is blocked in the system call
    /// meanwhile, so it sees the same result as with C's immediate call.
    pub(crate) fn with_botlib<R: Default>(
        &mut self,
        f: impl FnOnce(&mut q3_botlib::Botlib, &mut ServerBotImport<'_, '_>) -> R,
    ) -> q3_common::error::Q3Result<R> {
        let Some(mut lib) = self.sv.botlib.take() else {
            q3_shared::com_printf!("^1Error: botlib called while in use\n");
            return Ok(R::default());
        };
        let (r, commands) = {
            let mut imp = ServerBotImport { ctx: self, commands: Vec::new() };
            let r = f(&mut lib, &mut imp);
            (r, imp.commands)
        };
        self.sv.botlib = Some(lib);
        for (client, cmd) in commands {
            self.execute_client_command(client, &cmd, true)?;
        }
        Ok(r)
    }

    /// `SV_BotLibSetup`.
    pub(crate) fn bot_lib_setup(&mut self) -> q3_common::error::Q3Result<i32> {
        if !self.sv.bot_enable {
            return Ok(0);
        }
        self.with_botlib(|lib, imp| lib.lib_setup(imp))
    }

    /// `SV_BotLibShutdown`.
    pub(crate) fn bot_lib_shutdown(&mut self) -> q3_common::error::Q3Result<i32> {
        self.with_botlib(|lib, imp| lib.lib_shutdown(imp))
    }

    /// `SV_BotFrame`: lets the game run its bots.
    pub(crate) fn bot_frame(&mut self, time: i32) -> q3_common::error::Q3Result<()> {
        if !self.sv.bot_enable || self.vm.get().is_none() {
            return Ok(());
        }
        self.call_game(&[q3_shared::game::exports::BOTAI_START_FRAME, time])?;
        Ok(())
    }
}
