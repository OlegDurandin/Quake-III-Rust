//! Parsing server messages: gamestate, snapshots, server commands, downloads.
//!
//! Port of `code/client/cl_parse.c`. The parts that only touch `cl` and
//! `clc` are free functions so they can be tested without a whole client;
//! the [`ClCtx`] methods add the calls into the rest of the client.

use q3_common::common::Common;
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::protocol::{MAX_RELIABLE_COMMANDS, PACKET_BACKUP, PACKET_MASK, svc};
use q3_shared::state::EntityState;
use q3_shared::strings::{atoi, eq_nocase};
use q3_shared::{
    CS_SYSTEMINFO, GENTITYNUM_BITS, MAX_CONFIGSTRINGS, MAX_GAMESTATE_CHARS, MAX_GENTITIES, com_dprintf, com_printf,
    info,
};

use crate::{ClCtx, ClSnapshot, ClientActive, ClientConnection, MAX_PARSE_ENTITIES};

/// `svc_strings`: names of the server message opcodes for `cl_shownet`.
const SVC_STRINGS: [&str; 8] = [
    "svc_bad",
    "svc_nop",
    "svc_gamestate",
    "svc_configstring",
    "svc_baseline",
    "svc_serverCommand",
    "svc_download",
    "svc_snapshot",
];

/// The most entities a snapshot can hold on the client side
/// (`MAX_ENTITIES_IN_SNAPSHOT`, snapshot entities the cgame can take).
const MAX_ENTITIES_IN_SNAPSHOT: i32 = 256;

/// "No more entities in the old frame".
const NO_OLD_ENTITY: i32 = 99999;

/// `SHOWNET`.
fn shownet(msg: &Msg, level: i32, s: &str) {
    if level >= 2 {
        com_printf!("{:3}:{}\n", msg.readcount as i64 - 1, s);
    }
}

/// The `cl_shownet` level.
fn shownet_level(com: &Common) -> i32 {
    com.cvars.find("cl_shownet").map_or(0, |v| v.integer())
}

/// The `parseEntities` slot of a running entity index.
fn parse_slot(num: i32) -> usize {
    (num & (MAX_PARSE_ENTITIES as i32 - 1)) as usize
}

// =========================================================================
// message parsing

/// `CL_DeltaEntity`: parses the deltas of entity `newnum` from `old` (or
/// copies it when `unchanged`) into the `parseEntities` ring and adds it to
/// `frame`, unless it was delta removed.
fn delta_entity(
    cl: &mut ClientActive,
    msg: &mut Msg,
    frame: &mut ClSnapshot,
    newnum: i32,
    old: &EntityState,
    unchanged: bool,
) -> Q3Result<()> {
    // save the parsed entity state into the big circular buffer so it can
    // be used as the source for a later delta
    let state = if unchanged { *old } else { msg.read_delta_entity(old, newnum)? };
    cl.parse_entities[parse_slot(cl.parse_entities_num)] = state;
    if state.number == MAX_GENTITIES as i32 - 1 {
        return Ok(()); // entity was delta removed
    }
    cl.parse_entities_num += 1;
    frame.num_entities += 1;
    Ok(())
}

/// `CL_ParsePacketEntities`: the entity list of `newframe`, delta
/// compressed against `oldframe` (or the baselines).
fn parse_packet_entities(
    cl: &mut ClientActive,
    msg: &mut Msg,
    oldframe: Option<&ClSnapshot>,
    newframe: &mut ClSnapshot,
    level: i32,
) -> Q3Result<()> {
    newframe.parse_entities_num = cl.parse_entities_num;
    newframe.num_entities = 0;

    // delta from the entities present in oldframe
    let (old_first, old_count) = oldframe.map_or((0, 0), |f| (f.parse_entities_num, f.num_entities));
    let old_at = |cl: &ClientActive, index: i32| -> (i32, EntityState) {
        if index >= old_count {
            (NO_OLD_ENTITY, EntityState::default())
        } else {
            let s = cl.parse_entities[parse_slot(old_first + index)];
            (s.number, s)
        }
    };
    let mut oldindex = 0;
    let (mut oldnum, mut oldstate) = old_at(cl, oldindex);

    loop {
        // read the entity index number
        let newnum = msg.read_bits(GENTITYNUM_BITS as i32);
        if newnum == MAX_GENTITIES as i32 - 1 {
            break;
        }
        if msg.readcount > msg.cursize {
            drop_error!("CL_ParsePacketEntities: end of message");
        }

        while oldnum < newnum {
            // one or more entities from the old packet are unchanged
            if level == 3 {
                com_printf!("{:3}:  unchanged: {}\n", msg.readcount, oldnum);
            }
            delta_entity(cl, msg, newframe, oldnum, &oldstate, true)?;
            oldindex += 1;
            (oldnum, oldstate) = old_at(cl, oldindex);
        }
        if oldnum == newnum {
            // delta from previous state
            if level == 3 {
                com_printf!("{:3}:  delta: {}\n", msg.readcount, newnum);
            }
            delta_entity(cl, msg, newframe, newnum, &oldstate, false)?;
            oldindex += 1;
            (oldnum, oldstate) = old_at(cl, oldindex);
            continue;
        }
        if oldnum > newnum {
            // delta from baseline
            if level == 3 {
                com_printf!("{:3}:  baseline: {}\n", msg.readcount, newnum);
            }
            let baseline = cl.entity_baselines[newnum as usize];
            delta_entity(cl, msg, newframe, newnum, &baseline, false)?;
        }
    }

    // any remaining entities in the old frame are copied over
    while oldnum != NO_OLD_ENTITY {
        if level == 3 {
            com_printf!("{:3}:  unchanged: {}\n", msg.readcount, oldnum);
        }
        delta_entity(cl, msg, newframe, oldnum, &oldstate, true)?;
        oldindex += 1;
        (oldnum, oldstate) = old_at(cl, oldindex);
    }
    Ok(())
}

/// `CL_ParseSnapshot`: if the snapshot parses properly it is copied to
/// `cl.snap` and saved in `cl.snapshots`. An invalid one (delta from a
/// frame we no longer have) is read and dropped without changing the state.
/// `realtime` is `cls.realtime` (for the ping), `level` is `cl_shownet`.
///
/// ioq3 fixes: an areamask longer than `MAX_MAP_AREA_BYTES` is an error
/// instead of a buffer overflow; a delta whose entities may have been
/// overwritten in the `parseEntities` ring by this snapshot's own entities
/// (`MAX_PARSE_ENTITIES - MAX_ENTITIES_IN_SNAPSHOT` instead of `- 128`) is
/// rejected.
pub fn parse_snapshot(
    cl: &mut ClientActive,
    clc: &mut ClientConnection,
    msg: &mut Msg,
    realtime: i32,
    level: i32,
) -> Q3Result<()> {
    // read in the new snapshot to a temporary buffer; we will only copy to
    // cl.snap if it is valid
    let mut new_snap = ClSnapshot {
        // we will have read any new server commands in this message before
        // we got to svc_snapshot
        server_command_num: clc.server_command_sequence,
        server_time: msg.read_long(),
        message_num: clc.server_message_sequence,
        ..Default::default()
    };
    let delta_num = msg.read_byte();
    new_snap.delta_num = if delta_num == 0 { -1 } else { new_snap.message_num - delta_num };
    new_snap.snap_flags = msg.read_byte();

    // If the frame is delta compressed from data that we no longer have
    // available, we must suck up the rest of the frame, but not use it,
    // then ask for a non-compressed message.
    let old = if new_snap.delta_num <= 0 {
        new_snap.valid = true; // uncompressed frame
        clc.demowaiting = false; // we can start recording now
        None
    } else {
        let old = cl.snapshots[(new_snap.delta_num & PACKET_MASK) as usize];
        if !old.valid {
            // should never happen
            com_printf!("Delta from invalid frame (not supposed to happen!).\n");
        } else if old.message_num != new_snap.delta_num {
            // the frame that the server did the delta from is too old, so we
            // can't reconstruct it properly
            com_printf!("Delta frame too old.\n");
        } else if cl.parse_entities_num - old.parse_entities_num > MAX_PARSE_ENTITIES as i32 - MAX_ENTITIES_IN_SNAPSHOT
        {
            com_printf!("Delta parseEntitiesNum too old.\n");
        } else {
            new_snap.valid = true; // valid delta parse
        }
        Some(old)
    };

    // read areamask
    let len = msg.read_byte();
    if len < 0 || len as usize > new_snap.areamask.len() {
        drop_error!("CL_ParseSnapshot: Invalid size {} for areamask", len);
    }
    msg.read_data(&mut new_snap.areamask[..len as usize]);

    // read playerinfo
    shownet(msg, level, "playerstate");
    new_snap.ps = msg.read_delta_playerstate(old.as_ref().map(|o| &o.ps));

    // read packet entities
    shownet(msg, level, "packet entities");
    parse_packet_entities(cl, msg, old.as_ref(), &mut new_snap, level)?;

    // if not valid, dump the entire thing now that it has been properly read
    if !new_snap.valid {
        return Ok(());
    }

    // clear the valid flags of any snapshots between the last received and
    // this one, so if there was a dropped packet it won't look like
    // something valid to delta from next time we wrap around in the buffer
    let mut old_message_num = cl.snap.message_num + 1;
    if new_snap.message_num - old_message_num >= PACKET_BACKUP as i32 {
        old_message_num = new_snap.message_num - (PACKET_BACKUP as i32 - 1);
    }
    while old_message_num < new_snap.message_num {
        cl.snapshots[(old_message_num & PACKET_MASK) as usize].valid = false;
        old_message_num += 1;
    }

    // copy to the current good spot
    cl.snap = new_snap;
    cl.snap.ping = 999;
    // calculate ping time
    for i in 0..PACKET_BACKUP as i32 {
        let packet_num = ((clc.netchan.outgoing_sequence - 1 - i) & PACKET_MASK) as usize;
        if cl.snap.ps.command_time >= cl.out_packets[packet_num].p_server_time {
            cl.snap.ping = realtime - cl.out_packets[packet_num].p_realtime;
            break;
        }
    }
    // save the frame off in the backup array for later delta comparisons
    cl.snapshots[(cl.snap.message_num & PACKET_MASK) as usize] = cl.snap;

    if level == 3 {
        com_printf!("   snapshot:{}  delta:{}  ping:{}\n", cl.snap.message_num, cl.snap.delta_num, cl.snap.ping);
    }
    cl.new_snapshots = true;
    Ok(())
}

/// The message part of `CL_ParseGamestate`: the server command sequence,
/// configstrings into `cl.game_state`, baselines into
/// `cl.entity_baselines`, the client number and the checksum feed. `cl` is
/// expected to be cleared (`CL_ClearState`) already.
pub fn read_gamestate(cl: &mut ClientActive, clc: &mut ClientConnection, msg: &mut Msg) -> Q3Result<()> {
    // a gamestate always marks a server command sequence
    clc.server_command_sequence = msg.read_long();

    // parse all the configstrings and baselines
    let mut data_count = 1; // leave a 0 at the beginning for uninitialized configstrings
    loop {
        let cmd = msg.read_byte();
        if cmd == svc::EOF {
            break;
        }
        if cmd == svc::CONFIGSTRING {
            let i = msg.read_short();
            if i < 0 || i as usize >= MAX_CONFIGSTRINGS {
                drop_error!("configstring > MAX_CONFIGSTRINGS");
            }
            let s = msg.read_big_string();
            // one byte per character (Latin-1)
            let len = s.chars().count();
            if len + 1 + data_count > MAX_GAMESTATE_CHARS {
                drop_error!("MAX_GAMESTATE_CHARS exceeded");
            }
            // append it to the gameState string buffer
            cl.game_state.strings[i as usize] = s;
            data_count += len + 1;
        } else if cmd == svc::BASELINE {
            let newnum = msg.read_bits(GENTITYNUM_BITS as i32);
            if newnum < 0 || newnum as usize >= MAX_GENTITIES {
                drop_error!("Baseline number out of range: {}", newnum);
            }
            cl.entity_baselines[newnum as usize] = msg.read_delta_entity(&EntityState::default(), newnum)?;
        } else {
            drop_error!("CL_ParseGamestate: bad command byte");
        }
    }

    clc.client_num = msg.read_long();
    // read the checksum feed
    clc.checksum_feed = msg.read_long();
    Ok(())
}

/// `CL_ParseCommandString`: command strings are just saved off until the
/// cgame asks for them when it transitions a snapshot.
pub fn parse_command_string(clc: &mut ClientConnection, msg: &mut Msg) {
    let seq = msg.read_long();
    let s = msg.read_string();

    // see if we have already executed stored it off
    if clc.server_command_sequence >= seq {
        return;
    }
    clc.server_command_sequence = seq;
    let index = (seq & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize;
    clc.server_commands[index] = s;
}

/// `FS_InvalidGameDir` (ioq3): a game directory the server must not make
/// us use (`.`, `..`, or anything with a path separator).
fn invalid_game_dir(gamedir: &str) -> bool {
    gamedir == "." || gamedir == ".." || gamedir.contains(['/', '\\']) || gamedir.contains("..")
}

/// `CL_SystemInfoChanged` on its parts: sets `cl.serverId`, and unless a
/// demo is playing, the cheat state, the pure pak lists and the systeminfo
/// cvars. Returns `cl_connectedToPureServer`, or `None` when playing a
/// demo (left unchanged).
fn apply_system_info(
    cl: &mut ClientActive,
    clc: &ClientConnection,
    com: &mut Common,
) -> Q3Result<Option<bool>> {
    let system_info = cl.game_state.get(CS_SYSTEMINFO).to_owned();
    // NOTE TTimo: when the serverId changes, any further messages we send to
    // the server will use this new serverId (bug 475); in some cases,
    // outdated cp commands might get sent with this new serverId
    cl.server_id = atoi(info::value_for_key(&system_info, "sv_serverid"));

    // don't set any vars when playing a demo
    if clc.demoplaying {
        return Ok(None);
    }

    if atoi(info::value_for_key(&system_info, "sv_cheats")) == 0 {
        com.cvars.set_cheat_state();
    }

    // check pure server string
    let restart = com.fs.pure_server_set_loaded_paks(
        info::value_for_key(&system_info, "sv_paks"),
        info::value_for_key(&system_info, "sv_pakNames"),
    );
    if restart {
        // FS_PureServerSetLoadedPaks restarts with the current checksum
        // feed when it leaves a pure server
        if com.fs.restart(&mut com.cvars, clc.checksum_feed)? {
            com.cbuf.add_text(&format!("exec {}\n", q3_common::product::get().config_file));
        }
    }
    com.fs.pure_server_set_referenced_paks(
        info::value_for_key(&system_info, "sv_referencedPaks"),
        info::value_for_key(&system_info, "sv_referencedPakNames"),
    );

    // scan through all the variables in the systeminfo and locally set
    // cvars to match
    let mut game_set = false;
    for (key, value) in info::pairs(&system_info) {
        if eq_nocase(key, "fs_game") {
            // ioq3 fix: no directory traversal through fs_game
            if invalid_game_dir(value) {
                com_printf!("^3WARNING: Server sent invalid fs_game value {}\n", value);
                continue;
            }
            game_set = true;
        }
        // TODO: ioq3 refuses systeminfo values for cvars that are neither
        // CVAR_SYSTEMINFO nor server/user created (and creates unknown ones
        // CVAR_SERVER_CREATED | CVAR_ROM); q3-common has no
        // CVAR_SERVER_CREATED yet, so this follows retail (Cvar_Set).
        com.cvars.set(key, value);
    }
    // if game folder should not be set and it is set at the client side
    if !game_set && !com.cvars.variable_string("fs_game").is_empty() {
        com.cvars.set("fs_game", "");
    }
    Ok(Some(com.cvars.variable_value("sv_pure") != 0.0))
}

/// What `CL_ParseDownload` did with a block.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DownloadStep {
    /// Not the block we wait for (or nothing to do).
    Ignored,
    /// A block arrived but no download was requested: send `stopdl`.
    Unrequested,
    /// A data block was stored: acknowledge it with `nextdl <block>`.
    Block(i32),
    /// The zero-length last block: acknowledge it and finish the file.
    Done(i32),
}

/// The message part of `CL_ParseDownload`: reads one download block and
/// adds it to `clc.download`.
///
/// ioq3 fixes: the chunk size is checked (no overflow of the block
/// buffer); block numbers compare as 16 bits (the server writes them as a
/// short) and only the very first block 0 carries the file size, so files
/// over 65536 blocks work.
fn read_download_block(clc: &mut ClientConnection, com: &mut Common, msg: &mut Msg) -> Q3Result<DownloadStep> {
    // read the data
    let block = msg.read_short() & 0xffff;

    if block == 0 && clc.download_block == 0 {
        // block zero is special, contains file size
        clc.download_size = msg.read_long();
        com.cvars.set_value("cl_downloadSize", clc.download_size as f32);
        if clc.download_size < 0 {
            let reason = msg.read_string();
            drop_error!("{}", reason);
        }
    }

    let size = msg.read_short();
    if size < 0 || size as usize > MAX_MSGLEN {
        drop_error!("CL_ParseDownload: Invalid size {} for download chunk", size);
    }
    let mut data = vec![0u8; size as usize];
    msg.read_data(&mut data);

    if clc.download_block & 0xffff != block {
        com_dprintf!("CL_ParseDownload: Expected block {}, got {}\n", clc.download_block & 0xffff, block);
        return Ok(DownloadStep::Ignored);
    }

    // open the file if not opened yet
    let download = match &mut clc.download {
        Some(d) => d,
        None => {
            if clc.download_temp_name.is_empty() {
                com_printf!("Server sending download, but no download was requested\n");
                return Ok(DownloadStep::Unrequested);
            }
            clc.download.insert(Vec::new())
        }
    };
    download.extend_from_slice(&data);

    let acked = clc.download_block;
    clc.download_block += 1;
    clc.download_count += size;
    // so the UI gets access to it
    com.cvars.set_value("cl_downloadCount", clc.download_count as f32);

    Ok(if size == 0 { DownloadStep::Done(acked) } else { DownloadStep::Block(acked) })
}

/// The end of a download: writes `clc.download` to the temp file and
/// renames it into place (`FS_SV_FOpenFileWrite`, `FS_Write`,
/// `FS_SV_Rename`), then forgets the names.
fn finish_download(clc: &mut ClientConnection, com: &mut Common) -> Q3Result<()> {
    if let Some(data) = clc.download.take() {
        match com.fs.sv_fopen_write(&clc.download_temp_name)? {
            Some(f) => {
                com.fs.write(&data, f)?;
                com.fs.fclose(f);
                // rename the file
                com.fs.sv_rename(&clc.download_temp_name, &clc.download_name);
            }
            None => com_printf!("Could not create {}\n", clc.download_temp_name),
        }
    }
    clc.download_temp_name.clear();
    clc.download_name.clear();
    com.cvars.set("cl_downloadName", "");
    Ok(())
}

impl ClCtx<'_> {
    /// `CL_ParseServerMessage`.
    pub fn parse_server_message(&mut self, msg: &mut Msg) -> Q3Result<()> {
        let level = shownet_level(self.com);
        if level == 1 {
            com_printf!("{} ", msg.cursize);
        } else if level >= 2 {
            com_printf!("------------------\n");
        }

        msg.bitstream();

        // get the reliable sequence acknowledge number
        let clc = &mut self.cl.clc;
        clc.reliable_acknowledge = msg.read_long();
        if clc.reliable_acknowledge < clc.reliable_sequence - MAX_RELIABLE_COMMANDS as i32 {
            clc.reliable_acknowledge = clc.reliable_sequence;
        }

        // parse the message
        loop {
            if msg.readcount > msg.cursize {
                drop_error!("CL_ParseServerMessage: read past end of server message");
            }
            let cmd = msg.read_byte();
            if cmd == svc::EOF {
                shownet(msg, level, "END OF MESSAGE");
                break;
            }
            if level >= 2 {
                match usize::try_from(cmd).ok().and_then(|c| SVC_STRINGS.get(c)) {
                    Some(name) => shownet(msg, level, name),
                    None => com_printf!("{:3}:BAD CMD {}\n", msg.readcount as i64 - 1, cmd),
                }
            }

            // other commands
            match cmd {
                svc::NOP => {}
                svc::SERVER_COMMAND => parse_command_string(&mut self.cl.clc, msg),
                svc::GAMESTATE => self.parse_gamestate(msg)?,
                svc::SNAPSHOT => {
                    let realtime = self.cl.cls.realtime;
                    parse_snapshot(&mut self.cl.cl, &mut self.cl.clc, msg, realtime, level)?;
                }
                svc::DOWNLOAD => self.parse_download(msg)?,
                _ => drop_error!("CL_ParseServerMessage: Illegible server message\n"),
            }
        }
        Ok(())
    }

    /// `CL_ParseGamestate`: a new gamestate wipes the client state, then
    /// configstrings, baselines, client number and checksum feed; the
    /// systeminfo cvars, a filesystem restart if the game directory or the
    /// checksum feed changed, then the downloads (which start the cgame
    /// when complete).
    fn parse_gamestate(&mut self, msg: &mut Msg) -> Q3Result<()> {
        self.con_close();
        self.cl.clc.connect_packet_count = 0;
        // wipe local client state
        self.clear_state();

        read_gamestate(&mut self.cl.cl, &mut self.cl.clc, msg)?;

        // parse serverId and other cvars
        self.system_info_changed()?;

        // reinitialize the filesystem if the game directory has changed
        // (FS_Restart executes the new game's config)
        if self.com.fs.conditional_restart(&mut self.com.cvars, self.cl.clc.checksum_feed)? == Some(true) {
            self.com.cbuf.add_text(&format!("exec {}\n", q3_common::product::get().config_file));
        }

        // This used to call CL_StartHunkUsers, but now we enter the download
        // state before loading the cgame
        self.init_downloads()?;

        // make sure the game starts
        self.com.cvars.set("cl_paused", "0");
        Ok(())
    }

    /// `CL_SystemInfoChanged`: the server's systeminfo configstring
    /// changed (cvars, pure paks, serverid). This happens at every
    /// gamestate, and possibly during gameplay.
    pub fn system_info_changed(&mut self) -> Q3Result<()> {
        if let Some(pure) = apply_system_info(&mut self.cl.cl, &self.cl.clc, self.com)? {
            self.cl.cls.connected_to_pure_server = pure;
        }
        Ok(())
    }

    /// `CL_ParseDownload`: a download block has been received from the
    /// server; each block is acknowledged with `nextdl <block>`, the empty
    /// last one finishes the file and starts the next download.
    fn parse_download(&mut self, msg: &mut Msg) -> Q3Result<()> {
        match read_download_block(&mut self.cl.clc, self.com, msg)? {
            DownloadStep::Ignored => {}
            DownloadStep::Unrequested => self.cl.add_reliable_command("stopdl")?,
            DownloadStep::Block(n) => self.cl.add_reliable_command(&format!("nextdl {n}"))?,
            DownloadStep::Done(n) => {
                self.cl.add_reliable_command(&format!("nextdl {n}"))?;
                finish_download(&mut self.cl.clc, self.com)?;
                // send intentions now: without this we would hold the last
                // nextdl and then start loading right away, and while we load
                // the server keeps resending the last block. Write it twice
                // to help make sure we acknowledge the download.
                self.write_packet()?;
                self.write_packet()?;
                // get another file if needed
                self.next_download()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_shared::state::PlayerState;

    fn snapshot_header(msg: &mut Msg, server_time: i32, delta: i32, areabytes: &[u8]) {
        msg.write_byte(svc::SNAPSHOT);
        msg.write_long(server_time);
        msg.write_byte(delta);
        msg.write_byte(0); // snapFlags
        msg.write_byte(areabytes.len() as i32);
        msg.write_data(areabytes);
    }

    fn ent(number: i32, x: f32) -> EntityState {
        let mut e = EntityState { number, ..Default::default() };
        e.pos.tr_base[0] = x;
        e.event_parm = number;
        e
    }

    /// A message parsed the way `CL_ParseServerMessage` starts it.
    fn reader(msg: &Msg) -> Msg {
        let mut rx = Msg::from_bytes(msg.as_bytes(), MAX_MSGLEN);
        rx.bitstream();
        rx
    }

    #[test]
    fn gamestate_round_trip() {
        // as SV_SendClientGameState writes it
        let base = ent(7, 64.0);
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        msg.write_byte(svc::GAMESTATE);
        msg.write_long(12);
        msg.write_byte(svc::CONFIGSTRING);
        msg.write_short(0);
        msg.write_big_string("\\mapname\\q3dm17\\sv_hostname\\test");
        msg.write_byte(svc::CONFIGSTRING);
        msg.write_short(1);
        msg.write_big_string("\\sv_serverid\\31337\\sv_cheats\\0");
        msg.write_byte(svc::BASELINE);
        msg.write_delta_entity(Some(&EntityState::default()), Some(&base), true).unwrap();
        msg.write_byte(svc::EOF);
        msg.write_long(3);
        msg.write_long(-559038737);

        let mut rx = reader(&msg);
        assert_eq!(rx.read_byte(), svc::GAMESTATE);
        let mut cl = ClientActive::default();
        let mut clc = ClientConnection::default();
        read_gamestate(&mut cl, &mut clc, &mut rx).unwrap();
        assert_eq!(clc.server_command_sequence, 12);
        assert_eq!(clc.client_num, 3);
        assert_eq!(clc.checksum_feed, -559038737);
        assert_eq!(cl.game_state.get(0), "\\mapname\\q3dm17\\sv_hostname\\test");
        assert_eq!(info::value_for_key(cl.game_state.get(1), "sv_serverid"), "31337");
        assert_eq!(cl.entity_baselines[7], base);
    }

    #[test]
    fn gamestate_rejects_bad_configstring_index() {
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        msg.write_long(0);
        msg.write_byte(svc::CONFIGSTRING);
        msg.write_short(MAX_CONFIGSTRINGS as i32);
        msg.write_big_string("x");
        msg.write_byte(svc::EOF);
        let mut rx = reader(&msg);
        let (mut cl, mut clc) = (ClientActive::default(), ClientConnection::default());
        assert!(read_gamestate(&mut cl, &mut clc, &mut rx).is_err());

        // a truncated message must end in an error, not loop
        let mut rx = Msg::from_bytes(&msg.as_bytes()[..3], MAX_MSGLEN);
        rx.bitstream();
        assert!(read_gamestate(&mut cl, &mut clc, &mut rx).is_err());
    }

    #[test]
    fn command_strings_keep_order() {
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        for (seq, s) in [(1, "print \"a\""), (2, "cs 5 b"), (1, "stale")] {
            msg.write_byte(svc::SERVER_COMMAND);
            msg.write_long(seq);
            msg.write_string(s);
        }
        let mut rx = reader(&msg);
        let mut clc = ClientConnection::default();
        for _ in 0..3 {
            assert_eq!(rx.read_byte(), svc::SERVER_COMMAND);
            parse_command_string(&mut clc, &mut rx);
        }
        assert_eq!(clc.server_command_sequence, 2);
        assert_eq!(clc.server_commands[1], "print \"a\"");
        assert_eq!(clc.server_commands[2], "cs 5 b");
    }

    #[test]
    fn snapshots_full_then_delta() {
        let mut cl = ClientActive::default();
        let mut clc = ClientConnection::default();
        cl.entity_baselines[5] = ent(5, 1.0);
        cl.entity_baselines[9] = ent(9, 2.0);
        cl.entity_baselines[12] = ent(12, 3.0);

        // message 10: non-delta, entities 5 and 9 (as SV_WriteSnapshotToClient)
        let ps1 = PlayerState { command_time: 900, client_num: 2, ..Default::default() };
        let (e5, e9) = (ent(5, 10.0), ent(9, 20.0));
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        snapshot_header(&mut msg, 1000, 0, &[0xff, 0x01]);
        msg.write_delta_playerstate(None, &ps1);
        msg.write_delta_entity(Some(&cl.entity_baselines[5]), Some(&e5), true).unwrap();
        msg.write_delta_entity(Some(&cl.entity_baselines[9]), Some(&e9), true).unwrap();
        msg.write_bits(MAX_GENTITIES as i32 - 1, GENTITYNUM_BITS as i32);

        clc.server_message_sequence = 10;
        clc.netchan.outgoing_sequence = 20;
        cl.out_packets[19 & PACKET_MASK as usize] = crate::OutPacket { p_cmd_number: 0, p_server_time: 850, p_realtime: 4000 };
        let mut rx = reader(&msg);
        assert_eq!(rx.read_byte(), svc::SNAPSHOT);
        parse_snapshot(&mut cl, &mut clc, &mut rx, 4070, 0).unwrap();
        assert!(cl.new_snapshots);
        assert!(cl.snap.valid);
        assert_eq!(cl.snap.server_time, 1000);
        assert_eq!(cl.snap.message_num, 10);
        assert_eq!(cl.snap.delta_num, -1);
        assert_eq!(cl.snap.num_entities, 2);
        assert_eq!(cl.snap.ps, ps1);
        assert_eq!(cl.snap.ping, 70);
        assert_eq!(&cl.snap.areamask[..3], &[0xff, 0x01, 0]);
        assert_eq!(cl.parse_entities[0], e5);
        assert_eq!(cl.parse_entities[1], e9);

        // message 12, delta from 10: 5 unchanged, 9 removed, 12 new, ps moved
        let mut ps2 = ps1;
        ps2.command_time = 950;
        ps2.origin[0] = 100.0;
        let e12 = ent(12, 30.0);
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        snapshot_header(&mut msg, 1100, 2, &[]);
        msg.write_delta_playerstate(Some(&ps1), &ps2);
        // SV_EmitPacketEntities order: 5 (same), 9 (gone), 12 (new)
        msg.write_delta_entity(Some(&e5), Some(&e5), false).unwrap();
        msg.write_delta_entity(Some(&e9), None, true).unwrap();
        msg.write_delta_entity(Some(&cl.entity_baselines[12]), Some(&e12), true).unwrap();
        msg.write_bits(MAX_GENTITIES as i32 - 1, GENTITYNUM_BITS as i32);

        clc.server_message_sequence = 12;
        let mut rx = reader(&msg);
        rx.read_byte();
        parse_snapshot(&mut cl, &mut clc, &mut rx, 4100, 0).unwrap();
        assert!(cl.snap.valid);
        assert_eq!(cl.snap.delta_num, 10);
        assert_eq!(cl.snap.ps, ps2);
        assert_eq!(cl.snap.num_entities, 2);
        let first = cl.snap.parse_entities_num;
        assert_eq!(cl.parse_entities[parse_slot(first)], e5);
        assert_eq!(cl.parse_entities[parse_slot(first + 1)], e12);
        assert!(!cl.snapshots[11].valid);
        assert_eq!(cl.snapshots[12].message_num, 12);

        // a delta from a frame we never got is read but dropped
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        snapshot_header(&mut msg, 1200, 3, &[]);
        msg.write_delta_playerstate(Some(&ps2), &ps2);
        msg.write_bits(MAX_GENTITIES as i32 - 1, GENTITYNUM_BITS as i32);
        msg.write_byte(svc::EOF);
        clc.server_message_sequence = 14; // delta from 11, invalidated above
        let mut rx = reader(&msg);
        rx.read_byte();
        parse_snapshot(&mut cl, &mut clc, &mut rx, 4200, 0).unwrap();
        assert_eq!(cl.snap.message_num, 12);
        assert_eq!(rx.read_byte(), svc::EOF);
    }

    #[test]
    fn snapshot_rejects_oversized_areamask() {
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        msg.write_long(0);
        msg.write_byte(0);
        msg.write_byte(0);
        msg.write_byte(255);
        let mut rx = reader(&msg);
        let (mut cl, mut clc) = (ClientActive::default(), ClientConnection::default());
        assert!(parse_snapshot(&mut cl, &mut clc, &mut rx, 0, 0).is_err());
    }

    #[test]
    fn game_dir_validation() {
        assert!(invalid_game_dir(".."));
        assert!(invalid_game_dir("../etc"));
        assert!(invalid_game_dir("a/b"));
        assert!(!invalid_game_dir("missionpack"));
        assert!(!invalid_game_dir(""));
    }

    /// A Common on a scratch directory holding just a default.cfg.
    fn scratch_common(name: &str) -> Option<Common> {
        let dir = std::env::temp_dir().join(format!("q3-client-parse-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("baseq3")).ok()?;
        std::fs::write(dir.join("baseq3/default.cfg"), "").ok()?;
        let path = dir.to_string_lossy().into_owned();
        let mut cvars = q3_common::cvar::Cvars::new();
        let cfg = q3_common::fs::FsConfig { base_path: path.clone(), home_path: path };
        let fs = q3_common::fs::FileSystem::new(&mut cvars, &cfg).ok()?;
        Some(Common::new(cvars, fs))
    }

    #[test]
    fn system_info_sets_server_id_and_cvars() {
        let Some(mut com) = scratch_common("sysinfo") else { return };
        let mut cl = ClientActive::default();
        let mut clc = ClientConnection::default();
        cl.game_state.strings[CS_SYSTEMINFO] =
            "\\sv_serverid\\4711\\sv_pure\\1\\sv_cheats\\0\\g_synchronousClients\\0\\fs_game\\..".into();
        com.cvars.set("fs_game", "oldmod");
        let pure = apply_system_info(&mut cl, &clc, &mut com).unwrap();
        assert_eq!(cl.server_id, 4711);
        assert_eq!(pure, Some(true));
        assert_eq!(com.cvars.variable_string("sv_serverid"), "4711");
        // the traversal is refused, and the old game dir is cleared
        assert_eq!(com.cvars.variable_string("fs_game"), "");

        // playing a demo: only the serverId
        clc.demoplaying = true;
        cl.game_state.strings[CS_SYSTEMINFO] = "\\sv_serverid\\5\\sv_pure\\0".into();
        assert_eq!(apply_system_info(&mut cl, &clc, &mut com).unwrap(), None);
        assert_eq!(cl.server_id, 5);
        assert_eq!(com.cvars.variable_string("sv_pure"), "1");
    }

    #[test]
    fn download_blocks() {
        let Some(mut com) = scratch_common("download") else { return };
        let mut clc = ClientConnection::default();

        // as SV_WriteDownloadToClient writes them
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        msg.write_short(0);
        msg.write_long(5); // file size
        msg.write_short(3);
        msg.write_data(b"abc");
        msg.write_short(1);
        msg.write_short(2);
        msg.write_data(b"de");
        msg.write_short(2);
        msg.write_short(0);

        // nothing requested
        let mut rx = reader(&msg);
        assert_eq!(read_download_block(&mut clc, &mut com, &mut rx).unwrap(), DownloadStep::Unrequested);

        clc.download_temp_name = "baseq3/test.tmp".into();
        clc.download_name = "baseq3/test.pk3".into();
        let mut rx = reader(&msg);
        assert_eq!(read_download_block(&mut clc, &mut com, &mut rx).unwrap(), DownloadStep::Block(0));
        assert_eq!(clc.download_size, 5);
        assert_eq!(read_download_block(&mut clc, &mut com, &mut rx).unwrap(), DownloadStep::Block(1));
        assert_eq!(read_download_block(&mut clc, &mut com, &mut rx).unwrap(), DownloadStep::Done(2));
        assert_eq!(clc.download_count, 5);
        assert_eq!(com.cvars.variable_integer("cl_downloadCount"), 5);
        assert_eq!(clc.download.as_deref(), Some(&b"abcde"[..]));

        // a repeated block is ignored
        let mut rx = reader(&msg);
        assert_eq!(read_download_block(&mut clc, &mut com, &mut rx).unwrap(), DownloadStep::Ignored);

        finish_download(&mut clc, &mut com).unwrap();
        assert!(clc.download.is_none() && clc.download_temp_name.is_empty());
        let home = com.cvars.variable_string("fs_homepath");
        let written = std::path::Path::new(&home).join("baseq3/test.pk3");
        assert_eq!(std::fs::read(&written).unwrap(), b"abcde");
        let _ = std::fs::remove_file(written);
    }
}
