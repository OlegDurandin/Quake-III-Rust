//! A minimal native game module that exercises the interface.
//!
//! Not a port of any C file: a test fixture for the server's native game
//! path and an example of the patterns a real port uses (shared entity
//! access through the import, entity-string parsing, linking, bots).
//!
//! - `init` parses the map's entity string, gives worldspawn its slot,
//!   spawns every inline brush model (`"model" "*N"`) with
//!   `set_brush_model`, and spawns a small "mover" box at the first
//!   `info_player_deathmatch`;
//! - `run_frame` slides the mover along +x (traced, then relinked);
//! - the console command `addtestbot` allocates a bot client, connects and
//!   begins it; `botai_start_frame` feeds every bot a usercmd through
//!   `bot_user_command`, which comes back as `client_think`.
//!
//! What happened is recorded in a [`TestGameStats`] shared with the
//! creator.

use std::cell::RefCell;
use std::rc::Rc;

use q3_shared::game::SVF_BOT;
use q3_shared::math::Vec3;
use q3_shared::state::UserCmd;
use q3_shared::surfaceflags::{CONTENTS_BODY, MASK_SOLID};
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD, MAX_CLIENTS, MAX_GENTITIES};

use crate::{VmCvar, GameExport, GameImport, Q3Result};

/// `ET_GENERAL`.
const ET_GENERAL: i32 = 0;
/// `ET_PLAYER`.
const ET_PLAYER: i32 = 1;
/// `TR_STATIONARY`.
const TR_STATIONARY: i32 = 0;
/// Units the mover slides per frame.
pub const MOVER_STEP: f32 = 2.0;

/// What the test game saw, for tests to check.
#[derive(Debug, Clone, Default)]
pub struct TestGameStats {
    pub inits: usize,
    pub shutdowns: usize,
    /// Entities spawned from the entity string (brush models).
    pub brush_models: usize,
    /// The mover's entity number.
    pub mover: Option<usize>,
    /// The mover's origin when spawned.
    pub mover_start: Vec3,
    pub frames: usize,
    pub connects: Vec<usize>,
    pub begins: Vec<usize>,
    pub disconnects: Vec<usize>,
    pub thinks: usize,
    /// `server_time` of the last usercmd seen in `client_think`.
    pub last_think_time: i32,
    pub level_time: i32,
}

/// The test game module (see the module docs).
#[derive(Default)]
pub struct TestGame {
    stats: Rc<RefCell<TestGameStats>>,
    num_entities: usize,
    spawn_origin: Vec3,
    bots: Vec<usize>,
    g_gametype: VmCvar,
}

impl TestGame {
    /// A new game reporting into `stats`.
    pub fn new(stats: Rc<RefCell<TestGameStats>>) -> Self {
        TestGame { stats, ..Default::default() }
    }

    /// A fresh entity slot (`G_Spawn`), past the client slots.
    fn spawn(&mut self, imp: &mut dyn GameImport) -> usize {
        let n = self.num_entities.max(MAX_CLIENTS);
        self.num_entities = n + 1;
        let ent = imp.gentity_mut(n);
        *ent = Default::default();
        ent.s.number = n as i32; // G_InitGentity
        ent.r.owner_num = ENTITYNUM_NONE;
        imp.locate_game_data(self.num_entities);
        n
    }

    /// One `{ key value ... }` block of the entity string
    /// (`G_ParseSpawnVars`), or `None` at the end.
    fn parse_spawn_vars(imp: &mut dyn GameImport) -> Option<Vec<(String, String)>> {
        let brace = imp.get_entity_token()?;
        if brace != "{" {
            return None;
        }
        let mut vars = Vec::new();
        loop {
            let key = imp.get_entity_token()?;
            if key == "}" {
                return Some(vars);
            }
            let value = imp.get_entity_token()?;
            vars.push((key, value));
        }
    }
}

fn parse_vec(s: &str) -> Vec3 {
    let mut v = Vec3::ZERO;
    for (i, t) in s.split_whitespace().take(3).enumerate() {
        v[i] = t.parse().unwrap_or(0.0);
    }
    v
}

impl GameExport for TestGame {
    fn init(&mut self, imp: &mut dyn GameImport, level_time: i32, _random_seed: i32, _restart: bool) -> Q3Result<()> {
        imp.print("------- TestGame Initialization -------\n");
        imp.cvar_register(Some(&mut self.g_gametype), "g_gametype", "0", 0);
        self.num_entities = MAX_CLIENTS;
        self.bots.clear();
        imp.locate_game_data(self.num_entities);

        // worldspawn
        let world = ENTITYNUM_WORLD as usize;
        imp.gentity_mut(world).s.number = ENTITYNUM_WORLD;
        imp.gentity_mut(world).r.owner_num = ENTITYNUM_NONE;

        let mut brush_models = 0;
        let mut spawn_origin = None;
        while let Some(vars) = Self::parse_spawn_vars(imp) {
            let get = |k: &str| vars.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
            let classname = get("classname").unwrap_or("");
            if classname == "info_player_deathmatch" && spawn_origin.is_none() {
                spawn_origin = Some(parse_vec(get("origin").unwrap_or("")));
            }
            if let Some(model) = get("model").filter(|m| m.starts_with('*')) {
                let n = self.spawn(imp);
                imp.set_brush_model(n, model); // also links
                brush_models += 1;
            }
        }
        self.spawn_origin = spawn_origin.unwrap_or(Vec3::ZERO);

        // the mover
        let n = self.spawn(imp);
        let origin = self.spawn_origin;
        let ent = imp.gentity_mut(n);
        ent.s.e_type = ET_GENERAL;
        ent.s.pos.tr_type = TR_STATIONARY;
        ent.s.pos.tr_base = origin;
        ent.r.current_origin = origin;
        ent.r.mins = Vec3::splat(-8.0);
        ent.r.maxs = Vec3::splat(8.0);
        imp.link_entity(n);

        let mut st = self.stats.borrow_mut();
        st.inits += 1;
        st.brush_models = brush_models;
        st.mover = Some(n);
        st.mover_start = origin;
        st.level_time = level_time;
        Ok(())
    }

    fn shutdown(&mut self, _imp: &mut dyn GameImport, _restart: bool) -> Q3Result<()> {
        self.stats.borrow_mut().shutdowns += 1;
        Ok(())
    }

    fn client_connect(
        &mut self,
        imp: &mut dyn GameImport,
        client: usize,
        _first_time: bool,
        is_bot: bool,
    ) -> Q3Result<Option<String>> {
        if q3_shared::info::value_for_key(&imp.get_userinfo(client), "deny") == "1" {
            return Ok(Some("denied by TestGame".to_owned()));
        }
        let ent = imp.gentity_mut(client);
        ent.s.number = client as i32;
        ent.r.owner_num = ENTITYNUM_NONE;
        if is_bot {
            ent.r.sv_flags |= SVF_BOT;
            if !self.bots.contains(&client) {
                self.bots.push(client);
            }
        }
        self.stats.borrow_mut().connects.push(client);
        Ok(None)
    }

    fn client_begin(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        let origin = self.spawn_origin + Vec3::new(0.0, 0.0, 24.0);
        let ps = imp.player_state_mut(client);
        *ps = Default::default();
        ps.client_num = client as i32;
        ps.origin = origin;
        ps.viewheight = 26;
        let ent = imp.gentity_mut(client);
        ent.s.e_type = ET_PLAYER;
        ent.s.client_num = client as i32;
        ent.s.pos.tr_base = origin;
        ent.r.current_origin = origin;
        ent.r.mins = Vec3::new(-15.0, -15.0, -24.0);
        ent.r.maxs = Vec3::new(15.0, 15.0, 32.0);
        ent.r.contents = CONTENTS_BODY;
        imp.link_entity(client);
        self.stats.borrow_mut().begins.push(client);
        Ok(())
    }

    fn client_userinfo_changed(&mut self, _imp: &mut dyn GameImport, _client: usize) -> Q3Result<()> {
        Ok(())
    }

    fn client_disconnect(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        imp.unlink_entity(client);
        self.bots.retain(|&b| b != client);
        self.stats.borrow_mut().disconnects.push(client);
        Ok(())
    }

    fn client_command(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        let cmd = imp.argv(0);
        imp.send_server_command(Some(client), &format!("print \"unknown cmd {cmd}\n\""));
        Ok(())
    }

    fn client_think(&mut self, imp: &mut dyn GameImport, client: usize) -> Q3Result<()> {
        let cmd = imp.get_usercmd(client);
        imp.player_state_mut(client).command_time = cmd.server_time;
        let mut st = self.stats.borrow_mut();
        st.thinks += 1;
        st.last_think_time = cmd.server_time;
        Ok(())
    }

    fn run_frame(&mut self, imp: &mut dyn GameImport, level_time: i32) -> Q3Result<()> {
        let Some(n) = self.stats.borrow().mover else {
            return Err(imp.error("TestGame: no mover"));
        };
        let ent = *imp.gentity(n);
        let start = ent.r.current_origin;
        let end = start + Vec3::new(MOVER_STEP, 0.0, 0.0);
        let tr = imp.trace(start, ent.r.mins, ent.r.maxs, end, n as i32, MASK_SOLID);
        let origin = if tr.allsolid || tr.startsolid { end } else { tr.endpos };
        let ent = imp.gentity_mut(n);
        ent.r.current_origin = origin;
        ent.s.pos.tr_base = origin;
        imp.link_entity(n);

        imp.cvar_update(&mut self.g_gametype);
        let mut st = self.stats.borrow_mut();
        st.frames += 1;
        st.level_time = level_time;
        Ok(())
    }

    fn console_command(&mut self, imp: &mut dyn GameImport) -> Q3Result<bool> {
        if imp.argv(0) != "addtestbot" {
            return Ok(false);
        }
        let Some(client) = imp.bot_allocate_client() else {
            imp.print("TestGame: server is full\n");
            return Ok(true);
        };
        imp.set_userinfo(client, "\\name\\TestBot");
        if let Some(reason) = self.client_connect(imp, client, true, true)? {
            imp.print(&format!("TestGame: bot denied: {reason}\n"));
            imp.bot_free_client(client);
            return Ok(true);
        }
        self.client_begin(imp, client)?;
        Ok(true)
    }

    fn botai_start_frame(&mut self, imp: &mut dyn GameImport, time: i32) -> Q3Result<i32> {
        for &client in &self.bots {
            let cmd = UserCmd { server_time: time, forwardmove: 127, ..Default::default() };
            imp.bot_user_command(client, &cmd);
        }
        Ok(1)
    }
}

const _: () = assert!(MAX_CLIENTS < MAX_GENTITIES);
