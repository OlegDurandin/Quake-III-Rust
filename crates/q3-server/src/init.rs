//! Server startup, map changes and shutdown.
//!
//! Port of `code/server/sv_init.c`. The client hooks of `SV_SpawnServer`
//! (`CL_MapLoading`, `CL_ShutdownAll`) and `SV_Shutdown` (`CL_Disconnect`)
//! are the engine's job: it calls them around these functions.

use q3_common::cvar::flags;
use q3_common::error::Q3Result;
use q3_common::net::NetAdrType;
use q3_shared::game::{SVF_NOSERVERINFO, exports};
use q3_shared::state::EntityState;
use q3_shared::{CS_SERVERINFO, CS_SYSTEMINFO, MAX_CLIENTS, MAX_CONFIGSTRINGS, MAX_INFO_STRING, MAX_NAME_LENGTH, MAX_STRING_CHARS, com_printf, info};

use crate::{Client, ClientState, Ctx, Level, PACKET_BACKUP, Server, ServerState, SNAPFLAG_SERVERCOUNT};

/// Truncates like `Q_strncpyz` into a buffer of `size` bytes.
pub(crate) fn truncate(s: &str, size: usize) -> String {
    s.chars().take(size.saturating_sub(1)).collect()
}

impl Ctx<'_> {
    /// `SV_SetConfigstring`.
    pub fn set_configstring(&mut self, index: i32, val: &str) -> Q3Result<()> {
        if index < 0 || index as usize >= MAX_CONFIGSTRINGS {
            q3_common::drop_error!("SV_SetConfigstring: bad index {index}\n");
        }
        let index = index as usize;
        // don't bother broadcasting an update if no change
        if self.sv.sv.configstrings[index] == val {
            return Ok(());
        }
        // change the string in sv
        self.sv.sv.configstrings[index] = val.to_string();

        // send it to all the clients if we aren't spawning a new server
        if self.sv.sv.state != ServerState::Game && !self.sv.sv.restarting {
            return Ok(());
        }
        let max_chunk_size = MAX_STRING_CHARS - 24;
        for c in 0..self.sv.maxclients() {
            if self.sv.clients[c].state < ClientState::Primed {
                continue;
            }
            // do not always send server info to all clients
            if index == CS_SERVERINFO {
                if let Some(g) = self.sv.clients[c].gentity {
                    if self.gentity(g)?.r.sv_flags & SVF_NOSERVERINFO != 0 {
                        continue;
                    }
                }
            }
            let bytes = val.chars().count();
            if bytes >= max_chunk_size {
                let chars: Vec<char> = val.chars().collect();
                let mut sent = 0;
                let mut remaining = bytes as i64;
                while remaining > 0 {
                    let cmd = if sent == 0 {
                        "bcs0"
                    } else if remaining < max_chunk_size as i64 {
                        "bcs2"
                    } else {
                        "bcs1"
                    };
                    let end = (sent + max_chunk_size - 1).min(chars.len());
                    let buf: String = chars[sent..end].iter().collect();
                    self.sv.send_server_command(Some(c), &format!("{cmd} {index} \"{buf}\"\n"));
                    sent += max_chunk_size - 1;
                    remaining -= (max_chunk_size - 1) as i64;
                }
            } else {
                // standard cs, just send it
                self.sv.send_server_command(Some(c), &format!("cs {index} \"{val}\"\n"));
            }
        }
        Ok(())
    }

    /// `SV_CreateBaseline`: entity baselines are used to compress non-delta
    /// messages to the clients; only the fields that differ from the
    /// baseline are transmitted.
    fn create_baseline(&mut self) -> Q3Result<()> {
        for entnum in 1..self.sv.sv.game_data.num_entities {
            let addr = self.sv.sv.game_data.entity_addr(entnum);
            let mut ent = self.read_entity(addr)?;
            if ent.r.linked == 0 {
                continue;
            }
            ent.s.number = entnum;
            self.write_entity(addr, &ent)?;
            // take current state as baseline
            self.sv.sv.sv_entities[entnum as usize].baseline = ent.s;
        }
        Ok(())
    }

    /// `SV_Startup`: called when a host starts a map when it wasn't running
    /// one before. Successive map or map_restart commands will NOT cause
    /// this to be called, unless the game is exited to the menu system
    /// first.
    fn startup(&mut self) -> Q3Result<()> {
        if self.sv.initialized {
            q3_common::fatal_error!("SV_Startup: svs.initialized");
        }
        self.bound_max_clients(1);
        let n = self.sv.cvars.maxclients.integer().max(1) as usize;
        self.sv.clients = (0..n).map(|_| Client::default()).collect();
        self.sv.num_snapshot_entities = self.snapshot_entity_count();
        self.sv.initialized = true;
        self.com.cvars.set("sv_running", "1");
        Ok(())
    }

    fn snapshot_entity_count(&self) -> i32 {
        let maxclients = self.sv.cvars.maxclients.integer();
        if self.sv.cvars.dedicated.integer() != 0 {
            maxclients * PACKET_BACKUP as i32 * 64
        } else {
            // we don't need nearly as many when playing locally
            maxclients * 4 * 64
        }
    }

    /// `SV_BoundMaxClients`.
    fn bound_max_clients(&mut self, minimum: i32) {
        // get the current maxclients value
        self.com.cvars.get("sv_maxclients", "8", 0);
        self.sv.cvars.maxclients.set_modified(false);
        let v = self.sv.cvars.maxclients.integer();
        if v < minimum {
            self.com.cvars.set("sv_maxclients", &minimum.to_string());
        } else if v > MAX_CLIENTS as i32 {
            self.com.cvars.set("sv_maxclients", &MAX_CLIENTS.to_string());
        }
    }

    /// `SV_ChangeMaxClients`.
    fn change_max_clients(&mut self) {
        // get the highest client number in use
        let count = self
            .sv
            .clients
            .iter()
            .enumerate()
            .filter(|(_, c)| c.state >= ClientState::Connected)
            .map(|(i, _)| i)
            .max()
            .unwrap_or(0)
            + 1;
        let old = self.sv.maxclients();
        // never go below the highest client number in use
        self.bound_max_clients(count as i32);
        let new = self.sv.cvars.maxclients.integer().max(1) as usize;
        // if still the same
        if new == old {
            return;
        }
        let mut old_clients = std::mem::take(&mut self.sv.clients);
        self.sv.clients = (0..new).map(|_| Client::default()).collect();
        for (i, c) in old_clients.drain(..).enumerate().take(count.min(new)) {
            if c.state >= ClientState::Connected {
                self.sv.clients[i] = c;
            }
        }
        self.sv.num_snapshot_entities = self.snapshot_entity_count();
    }

    /// `SV_TouchCGame`: touch the cgame.vm so that a pure client can load it
    /// if it's in a separate pk3.
    fn touch_cgame(&mut self) -> Q3Result<()> {
        if let Some((f, _)) = self.com.fs.fopen_read("vm/cgame.qvm")? {
            self.com.fs.fclose(f);
        }
        Ok(())
    }

    /// `SV_SpawnServer`: changes the server to a new map, taking all
    /// connected clients along with it. This is NOT called for map_restart.
    pub fn spawn_server(&mut self, server: &str, kill_bots: bool) -> Q3Result<()> {
        // shut down the existing game if it is running
        self.shutdown_game_progs()?;

        com_printf!("------ Server Initialization ------\n");
        com_printf!("Server: {}\n", server);

        // clear collision map data
        self.com.cm.clear();

        // init client structures and svs.numSnapshotEntities
        if self.com.cvars.variable_value("sv_running") == 0.0 {
            self.startup()?;
        } else if self.sv.cvars.maxclients.modified() {
            // check for maxclients change
            self.change_max_clients();
        }

        // clear pak references
        self.com.fs.clear_pak_references(0);

        // allocate the snapshot entities
        self.sv.snapshot_entities = vec![EntityState::default(); self.sv.num_snapshot_entities.max(0) as usize];
        self.sv.next_snapshot_entities = 0;

        // toggle the server bit so clients can detect that a server has
        // changed
        self.sv.snap_flag_server_bit ^= SNAPFLAG_SERVERCOUNT;

        // set nextmap to the same map, but it may be overridden by the game
        // startup or another console command
        self.com.cvars.set("nextmap", "map_restart 0");

        // wipe the entire per-level structure
        self.sv.sv = Level::default();

        // make sure we are not paused
        self.com.cvars.set("cl_paused", "0");

        // get a new checksum feed and restart the file system
        let ms = self.com.milliseconds();
        self.sv.sv.checksum_feed = (random_int(ms) << 16) ^ random_int(ms.wrapping_mul(31)) ^ ms;
        self.com.fs.restart(&mut self.com.cvars, self.sv.sv.checksum_feed)?;

        let map = format!("maps/{server}.bsp");
        let fs = &mut self.com.fs;
        let checksum = self.com.cm.load_map(&map, false, |n| fs.read_file(n))?;

        // set serverinfo visible name
        self.com.cvars.set("mapname", server);
        self.com.cvars.set("sv_mapChecksum", &checksum.to_string());

        // serverid should be different each time
        self.sv.sv.server_id = crate::init::new_server_id(self.com.frame_time, self.sv.sv.server_id);
        self.sv.sv.restarted_server_id = self.sv.sv.server_id;
        self.sv.sv.checksum_feed_server_id = self.sv.sv.server_id;
        self.com.cvars.set("sv_serverid", &self.sv.sv.server_id.to_string());

        // clear physics interaction links
        self.clear_world()?;

        // media configstring setting should be done during the loading
        // stage, so connected clients don't have to load during actual
        // gameplay
        self.sv.sv.state = ServerState::Loading;

        // load and spawn all other entities
        self.init_game_progs()?;

        // don't allow a map_restart if game is modified
        self.sv.cvars.gametype.set_modified(false);

        // run a few frames to allow everything to settle
        for _ in 0..3 {
            let t = self.sv.time;
            self.call_game(&[exports::GAME_RUN_FRAME, t])?;
            self.bot_frame(t)?;
            self.sv.time += 100;
        }

        // create a baseline for more efficient communications
        self.create_baseline()?;

        for i in 0..self.sv.maxclients() {
            // send the new gamestate to all connected clients
            if self.sv.clients[i].state < ClientState::Connected {
                continue;
            }
            let is_bot = self.sv.clients[i].netchan.remote_address.kind == NetAdrType::Bot;
            if is_bot && kill_bots {
                self.drop_client(i, "")?;
                continue;
            }

            // connect the client again (firstTime = qfalse)
            let denied = self.call_game(&[exports::GAME_CLIENT_CONNECT, i as i32, 0, is_bot as i32])?;
            if denied != 0 {
                // this generally shouldn't happen, because the client was
                // connected before the level change
                let reason = self.vm()?.read_cstr(denied)?;
                self.drop_client(i, &reason)?;
            } else if !is_bot {
                // when we get the next packet from a connected client, the
                // new gamestate will be sent
                self.sv.clients[i].state = ClientState::Connected;
            } else {
                let addr = self.sv.sv.game_data.entity_addr(i as i32);
                let mut ent = self.read_entity(addr)?;
                ent.s.number = i as i32;
                self.write_entity(addr, &ent)?;
                let time = self.sv.time;
                let cl = &mut self.sv.clients[i];
                cl.state = ClientState::Active;
                cl.gentity = Some(i as i32);
                cl.delta_message = -1;
                cl.next_snapshot_time = time; // generate a snapshot immediately
                self.call_game(&[exports::GAME_CLIENT_BEGIN, i as i32])?;
            }
        }

        // run another frame to allow things to look at all the players
        let t = self.sv.time;
        self.call_game(&[exports::GAME_RUN_FRAME, t])?;
        self.bot_frame(t)?;
        self.sv.time += 100;

        if self.sv.cvars.pure.integer() != 0 {
            // the server sends these to the clients so they will only load
            // pk3s also loaded at the server
            let p = self.com.fs.loaded_pak_checksums();
            self.com.cvars.set("sv_paks", &p);
            if p.is_empty() {
                com_printf!("WARNING: sv_pure set but no PK3 files loaded\n");
            }
            let p = self.com.fs.loaded_pak_names();
            self.com.cvars.set("sv_pakNames", &p);
            // a dedicated pure server needs to touch the cgame because it
            // could be in a separate pk3 file
            if self.sv.cvars.dedicated.integer() != 0 {
                self.touch_cgame()?;
            }
        } else {
            self.com.cvars.set("sv_paks", "");
            self.com.cvars.set("sv_pakNames", "");
        }
        // the server sends these to the clients so they can figure out
        // which pk3s should be auto-downloaded
        let p = self.com.fs.referenced_pak_checksums();
        self.com.cvars.set("sv_referencedPaks", &p);
        let p = self.com.fs.referenced_pak_names();
        self.com.cvars.set("sv_referencedPakNames", &p);

        // save systeminfo and serverinfo strings
        let system_info = truncate(&self.com.cvars.info_string_big(flags::SYSTEMINFO), 16384);
        self.com.cvars.modified_flags &= !flags::SYSTEMINFO;
        self.set_configstring(CS_SYSTEMINFO as i32, &system_info)?;
        let server_info = self.com.cvars.info_string(flags::SERVERINFO);
        self.set_configstring(CS_SERVERINFO as i32, &server_info)?;
        self.com.cvars.modified_flags &= !flags::SERVERINFO;

        // any media configstring setting now should issue a warning and any
        // configstring changes should be reliably transmitted to all
        // clients
        self.sv.sv.state = ServerState::Game;

        // send a heartbeat now so the master will get up to date info
        self.sv.next_heartbeat_time = -9999999;

        com_printf!("-----------------------------------\n");
        Ok(())
    }

    /// `SV_FinalMessage`: sends a final message to all connected clients
    /// before the server goes down, immediately (twice, ignoring rate).
    fn final_message(&mut self, message: &str) -> Q3Result<()> {
        for _ in 0..2 {
            for i in 0..self.sv.maxclients() {
                if self.sv.clients[i].state < ClientState::Connected {
                    continue;
                }
                // don't send a disconnect to a local client
                if self.sv.clients[i].netchan.remote_address.kind != NetAdrType::Loopback {
                    self.sv.send_server_command(Some(i), &format!("print \"{message}\""));
                    self.sv.send_server_command(Some(i), "disconnect");
                }
                // force a snapshot to be sent
                self.sv.clients[i].next_snapshot_time = -1;
                self.send_client_snapshot(i)?;
            }
        }
        Ok(())
    }

    /// `SV_Shutdown`: called when each game quits, before Sys_Quit or
    /// Sys_Error.
    pub fn shutdown(&mut self, finalmsg: &str, error_entered: bool) -> Q3Result<()> {
        if self.sv.cvars.sv_running.integer() == 0 {
            return Ok(());
        }
        com_printf!("----- Server Shutdown -----\n");

        if !self.sv.clients.is_empty() && !error_entered {
            // a failure here must not stop the shutdown
            let _ = self.final_message(finalmsg);
        }

        self.remove_operator_commands();
        self.master_shutdown();
        let _ = self.shutdown_game_progs();

        // free current level and server static data
        let cvars_keep = std::mem::replace(&mut self.sv.cvars, Server::register_cvars(&mut self.com.cvars));
        let challenges = vec![Default::default(); crate::MAX_CHALLENGES];
        self.sv.sv = Level::default();
        self.sv.clients.clear();
        self.sv.snapshot_entities.clear();
        self.sv.initialized = false;
        self.sv.time = 0;
        self.sv.snap_flag_server_bit = 0;
        self.sv.num_snapshot_entities = 0;
        self.sv.next_snapshot_entities = 0;
        self.sv.next_heartbeat_time = 0;
        self.sv.challenges = challenges;
        self.sv.cvars = cvars_keep;

        self.com.cvars.set("sv_running", "0");
        self.com.cvars.set("ui_singlePlayerActive", "0");
        com_printf!("---------------------------\n");
        Ok(())
    }
}

impl Server {
    /// `SV_GetConfigstring`.
    pub fn get_configstring(&self, index: i32, buffer_size: i32) -> Q3Result<String> {
        if buffer_size < 1 {
            q3_common::drop_error!("SV_GetConfigstring: bufferSize == {buffer_size}");
        }
        if index < 0 || index as usize >= MAX_CONFIGSTRINGS {
            q3_common::drop_error!("SV_GetConfigstring: bad index {index}\n");
        }
        Ok(truncate(&self.sv.configstrings[index as usize], buffer_size as usize))
    }

    /// `SV_SetUserinfo`.
    pub fn set_userinfo(&mut self, index: i32, val: &str) -> Q3Result<()> {
        if index < 0 || index as usize >= self.maxclients() {
            q3_common::drop_error!("SV_SetUserinfo: bad index {index}\n");
        }
        let cl = &mut self.clients[index as usize];
        cl.userinfo = truncate(val, MAX_INFO_STRING);
        cl.name = truncate(info::value_for_key(val, "name"), MAX_NAME_LENGTH);
        Ok(())
    }

    /// `SV_GetUserinfo`.
    pub fn get_userinfo(&self, index: i32, buffer_size: i32) -> Q3Result<String> {
        if buffer_size < 1 {
            q3_common::drop_error!("SV_GetUserinfo: bufferSize == {buffer_size}");
        }
        if index < 0 || index as usize >= self.maxclients() {
            q3_common::drop_error!("SV_GetUserinfo: bad index {index}\n");
        }
        Ok(truncate(&self.clients[index as usize].userinfo, buffer_size as usize))
    }
}

/// A pseudo-random 15-bit value (stands in for C `rand()`; only used for the
/// checksum feed).
fn random_int(seed: i32) -> i32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let mut x = (seed as u32) ^ nanos ^ 0x9E37_79B9;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    (x & 0x7fff) as i32
}

/// The serverId for a new map or map_restart: `com_frameTime`, as in C, but
/// never 0 (a client that has no gamestate yet sends serverId 0, so a 0 id
/// would make the server take its packets as current and never send the
/// gamestate) and never the previous id (two restarts in one millisecond).
pub(crate) fn new_server_id(frame_time: i32, old: i32) -> i32 {
    if frame_time == 0 || frame_time == old {
        let id = old.wrapping_add(1);
        if id == 0 { 1 } else { id }
    } else {
        frame_time
    }
}

#[cfg(test)]
mod tests {
    use super::new_server_id;

    #[test]
    fn server_id_is_never_zero_or_repeated() {
        assert_eq!(new_server_id(1234, 0), 1234);
        assert_eq!(new_server_id(0, 0), 1);
        assert_eq!(new_server_id(500, 500), 501);
        assert_eq!(new_server_id(0, -1), 1);
    }
}
