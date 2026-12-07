//! Building snapshots and sending them to the clients.
//!
//! Port of `code/server/sv_snapshot.c`. A server packet holds:
//!
//! ```text
//! 4   last client reliable command
//! <unacknowledged server commands>
//! 1   svc_snapshot
//! 4   serverTime
//! 1   lastframe for delta compression
//! 1   snapFlags
//! 1   areaBytes
//! <areabytes>
//! <playerstate>
//! <packetentities>
//! ```

use q3_common::cvar::Cvars;
use q3_common::error::Q3Result;
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::NetAdrType;
use q3_shared::game::{
    SVF_BOT, SVF_BROADCAST, SVF_CLIENTMASK, SVF_NOCLIENT, SVF_NOTSINGLECLIENT, SVF_PORTAL, SVF_SINGLECLIENT,
};
use q3_shared::math::Vec3;
use q3_shared::state::{EntityState, PlayerState, Pod};
use q3_shared::game::SharedEntity;
use q3_shared::{GENTITYNUM_BITS, MAX_GENTITIES, MAX_MAP_AREA_BYTES, com_dprintf, com_printf};

use crate::{Client, ClientSnapshot, ClientState, Ctx, PACKET_BACKUP, PACKET_MASK, SNAPFLAG_NOT_ACTIVE, SNAPFLAG_RATE_DELAYED, Server, ServerState, svc};

/// The most entities one snapshot can hold before the rest are dropped.
const MAX_SNAPSHOT_ENTITIES: usize = 1024;

/// Bytes of packet header, IP header and overhead counted against the rate.
const HEADER_RATE_BYTES: i32 = 48;

impl Server {
    /// `SV_EmitPacketEntities`: delta-encodes the entity list of `to`
    /// against `from` (or against the baselines).
    fn emit_packet_entities(&self, from: Option<&ClientSnapshot>, to: &ClientSnapshot, msg: &mut Msg) -> Q3Result<()> {
        let from_num = from.map_or(0, |f| f.num_entities);
        let n = self.num_snapshot_entities;
        let at = |first: i32, idx: i32| &self.snapshot_entities[((first + idx) % n) as usize];
        let (mut newindex, mut oldindex) = (0, 0);
        while newindex < to.num_entities || oldindex < from_num {
            let newent = (newindex < to.num_entities).then(|| at(to.first_entity, newindex));
            let oldent = match from {
                Some(f) if oldindex < from_num => Some(at(f.first_entity, oldindex)),
                _ => None,
            };
            let newnum = newent.map_or(9999, |e| e.number);
            let oldnum = oldent.map_or(9999, |e| e.number);

            if newnum == oldnum {
                // unchanged entities produce no bytes, since force is false
                msg.write_delta_entity(oldent, newent, false)?;
                oldindex += 1;
                newindex += 1;
            } else if newnum < oldnum {
                // a new entity: send it from the baseline
                let baseline = &self.sv.sv_entities[newnum as usize].baseline;
                msg.write_delta_entity(Some(baseline), newent, true)?;
                newindex += 1;
            } else {
                // the old entity is gone
                msg.write_delta_entity(oldent, None, true)?;
                oldindex += 1;
            }
        }
        // end of packetentities
        msg.write_bits(MAX_GENTITIES as i32 - 1, GENTITYNUM_BITS as i32);
        Ok(())
    }

    /// `SV_WriteSnapshotToClient`.
    fn write_snapshot_to_client(&self, client: &Client, msg: &mut Msg) -> Q3Result<()> {
        // the snapshot being built
        let frame = &client.frames[(client.netchan.outgoing_sequence & PACKET_MASK) as usize];

        // find a previous frame to delta compress from
        let mut oldframe = None;
        let mut lastframe = 0;
        if client.delta_message <= 0 || client.state != ClientState::Active {
            // the client asks for a retransmit
        } else if client.netchan.outgoing_sequence - client.delta_message >= PACKET_BACKUP as i32 - 3 {
            // no good message got through for a long time
            com_dprintf!("{}: Delta request from out of date packet.\n", client.name);
        } else {
            let old = &client.frames[(client.delta_message & PACKET_MASK) as usize];
            // its entities may have rolled off the buffer already
            if old.first_entity <= self.next_snapshot_entities - self.num_snapshot_entities {
                com_dprintf!("{}: Delta request from out of date entities.\n", client.name);
            } else {
                oldframe = Some(old);
                lastframe = client.netchan.outgoing_sequence - client.delta_message;
            }
        }

        msg.write_byte(svc::SNAPSHOT);
        // the server time lets the client drift its clock to match
        msg.write_long(self.time);
        // what we are delta'ing from
        msg.write_byte(lastframe);

        let mut snap_flags = self.snap_flag_server_bit;
        if client.rate_delayed {
            snap_flags |= SNAPFLAG_RATE_DELAYED;
        }
        if client.state != ClientState::Active {
            snap_flags |= SNAPFLAG_NOT_ACTIVE;
        }
        msg.write_byte(snap_flags);

        // the area visibility bits
        msg.write_byte(frame.areabytes);
        msg.write_data(&frame.areabits[..frame.areabytes as usize]);

        msg.write_delta_playerstate(oldframe.map(|f| &f.ps), &frame.ps);
        self.emit_packet_entities(oldframe, frame, msg)?;

        // padding for rate debugging
        for _ in 0..self.cvars.pad_packets.integer() {
            msg.write_byte(svc::NOP);
        }
        Ok(())
    }

    /// `SV_UpdateServerCommandsToClient`: (re)sends every server command the
    /// client has not acknowledged yet.
    pub(crate) fn update_server_commands_to_client(client: &mut Client, msg: &mut Msg) {
        for i in client.reliable_acknowledge + 1..=client.reliable_sequence {
            msg.write_byte(svc::SERVER_COMMAND);
            msg.write_long(i);
            msg.write_string(&client.reliable_commands[(i & (crate::MAX_RELIABLE_COMMANDS as i32 - 1)) as usize]);
        }
        client.reliable_sent = client.reliable_sequence;
    }
}

/// `SV_RateMsec`: how long a message of `message_size` bytes takes to clear
/// at the client's rate.
pub(crate) fn rate_msec(server_cvars: &crate::ServerCvars, cvars: &mut Cvars, client: &Client, message_size: i32) -> i32 {
    let message_size = message_size.min(1500);
    let mut rate = client.rate;
    let max_rate = server_cvars.max_rate.integer();
    if max_rate != 0 {
        if max_rate < 1000 {
            cvars.set("sv_MaxRate", "1000");
        }
        rate = rate.min(server_cvars.max_rate.integer());
    }
    // a zero rate cannot come from SV_UserinfoChanged, but be safe
    (message_size + HEADER_RATE_BYTES) * 1000 / rate.max(1)
}

/// Entity numbers gathered for one snapshot (`snapshotEntityNumbers_t`).
struct EntityNumbers {
    numbers: [i32; MAX_SNAPSHOT_ENTITIES],
    len: usize,
}

impl Ctx<'_> {
    /// `SV_AddEntToSnapshot`.
    fn add_ent_to_snapshot(&mut self, sv_ent: usize, number: i32, nums: &mut EntityNumbers) {
        let counter = self.sv.sv.snapshot_counter;
        let e = &mut self.sv.sv.sv_entities[sv_ent];
        // already added to this snapshot
        if e.snapshot_counter == counter {
            return;
        }
        e.snapshot_counter = counter;
        // when full, silently discard entities
        if nums.len < MAX_SNAPSHOT_ENTITIES {
            nums.numbers[nums.len] = number;
            nums.len += 1;
        }
    }

    /// `SV_AddEntitiesVisibleFromPoint`.
    fn add_entities_visible_from_point(
        &mut self,
        origin: Vec3,
        frame: &mut ClientSnapshot,
        nums: &mut EntityNumbers,
    ) -> Q3Result<()> {
        // a shutdown message may go out after the level is gone
        if self.sv.sv.state == ServerState::Dead {
            return Ok(());
        }
        let cm = &self.com.cm;
        let leafnum = cm.point_leafnum(origin);
        let clientarea = cm.leaf_area(leafnum)?;
        let clientcluster = cm.leaf_cluster(leafnum)?;

        // the visible areas
        frame.areabytes = cm.write_area_bits(&mut frame.areabits, clientarea) as i32;
        let pvs = cm.cluster_pvs(clientcluster).to_vec();
        let visible = |l: i32| l >= 0 && pvs.get((l >> 3) as usize).is_some_and(|b| b & (1 << (l & 7)) != 0);

        for e in 0..self.sv.sv.game_data.num_entities {
            let (linked, number, flags, single_client) = if let Some(native) = &self.sv.sv.game_data.native {
                let ent = native.entities.get(e as usize)
                    .ok_or_else(|| q3_common::error::ComError::drop("SV_GentityNum: bad snapshot entity"))?;
                (ent.r.linked, ent.s.number, ent.r.sv_flags, ent.r.single_client)
            } else {
                // In the VM the shared prefix may be unaligned. Check the same full
                // extent as gentity, then read only fields needed for visibility.
                let addr = self.sv.sv.game_data.entity_addr(e);
                let bytes = self.vm()?.slice(addr, size_of::<SharedEntity>())?;
                let word = |at| i32::read_from(&bytes[at..]).unwrap();
                (word(std::mem::offset_of!(SharedEntity, r.linked)), word(std::mem::offset_of!(SharedEntity, s.number)),
                 word(std::mem::offset_of!(SharedEntity, r.sv_flags)), word(std::mem::offset_of!(SharedEntity, r.single_client)))
            };

            // entities that aren't linked in are never sent
            if linked == 0 {
                continue;
            }
            if number != e {
                com_dprintf!("FIXING ENT->S.NUMBER!!!\n");
                self.update_gentity(e, |ent| ent.s.number = e)?;
            }

            // flags that limit who sees the entity
            if flags & SVF_NOCLIENT != 0 {
                continue;
            }
            if flags & SVF_SINGLECLIENT != 0 && single_client != frame.ps.client_num {
                continue;
            }
            if flags & SVF_NOTSINGLECLIENT != 0 && single_client == frame.ps.client_num {
                continue;
            }
            if flags & SVF_CLIENTMASK != 0 {
                if frame.ps.client_num >= 32 {
                    q3_common::drop_error!("SVF_CLIENTMASK: clientNum >= 32");
                }
                if !single_client & (1 << frame.ps.client_num) != 0 {
                    continue;
                }
            }

            let sv_ent = e as usize;
            let se = &self.sv.sv.sv_entities[sv_ent];
            // don't add an entity twice through portals
            if se.snapshot_counter == self.sv.sv.snapshot_counter {
                continue;
            }

            // broadcast entities are always sent
            if flags & SVF_BROADCAST != 0 {
                self.add_ent_to_snapshot(sv_ent, e, nums);
                continue;
            }

            // ignore if not touching a PV leaf: a closed door blocks the
            // area unless the entity also touches a second area
            let cm = &self.com.cm;
            if !cm.areas_connected(clientarea, se.areanum)? && !cm.areas_connected(clientarea, se.areanum2)? {
                continue;
            }

            // check the individual clusters
            if se.num_clusters == 0 {
                continue; // not visible
            }
            let clusters = &se.clusternums[..se.num_clusters as usize];
            if !clusters.iter().any(|&l| visible(l)) {
                // too many clusters to list: scan the range up to the last
                if se.last_cluster == 0 {
                    continue;
                }
                let mut l = *clusters.last().unwrap();
                while l <= se.last_cluster && !visible(l) {
                    l += 1;
                }
                // 1.32 (and ioq3) compare with == here, so a match on the
                // last cluster itself counts as not visible; kept for
                // identical snapshots
                if l == se.last_cluster {
                    continue;
                }
            }

            self.add_ent_to_snapshot(sv_ent, e, nums);

            // a portal entity adds everything visible from its camera
            if flags & SVF_PORTAL != 0 {
                let ent = self.gentity(e)?;
                if ent.s.generic1 != 0 {
                    let dir = ent.s.origin - origin;
                    let g = ent.s.generic1 as f32;
                    if dir.length_squared() > g * g {
                        continue;
                    }
                }
                self.add_entities_visible_from_point(ent.s.origin2, frame, nums)?;
            }
        }
        Ok(())
    }

    /// `SV_BuildClientSnapshot`: decides which entities the client sees and
    /// copies off the playerstate and areabits.
    fn build_client_snapshot(&mut self, ci: usize) -> Q3Result<()> {
        // bump the counter used to prevent double adding
        self.sv.sv.snapshot_counter += 1;

        let seq = self.sv.clients[ci].netchan.outgoing_sequence;
        let fi = (seq & PACKET_MASK) as usize;
        let mut frame = self.sv.clients[ci].frames[fi];
        frame.areabits = [0; MAX_MAP_AREA_BYTES];
        frame.num_entities = 0;

        let cl = &self.sv.clients[ci];
        if cl.gentity.is_none() || cl.state == ClientState::Zombie {
            self.sv.clients[ci].frames[fi] = frame;
            return Ok(());
        }

        // grab the current playerState_t
        let ps: PlayerState = self.game_client(ci)?;
        frame.ps = ps;

        // never send the client's own entity: it is predicted from the
        // playerstate
        let client_num = ps.client_num;
        if client_num < 0 || client_num as usize >= MAX_GENTITIES {
            q3_common::drop_error!("SV_SvEntityForGentity: bad gEnt");
        }
        self.sv.sv.sv_entities[client_num as usize].snapshot_counter = self.sv.sv.snapshot_counter;

        // the view position
        let mut org = ps.origin;
        org[2] += ps.viewheight as f32;

        // add all the entities directly visible to the eye, which may
        // include portal entities that merge other viewpoints
        let mut nums = EntityNumbers { numbers: [0; MAX_SNAPSHOT_ENTITIES], len: 0 };
        self.add_entities_visible_from_point(org, &mut frame, &mut nums)?;

        // portals may have added entities out of order
        let numbers = &mut nums.numbers[..nums.len];
        numbers.sort_unstable();
        if numbers.windows(2).any(|w| w[0] == w[1]) {
            q3_common::drop_error!("SV_QsortEntityStates: duplicated entity");
        }

        // the client wants the areabits inverted
        for b in frame.areabits.iter_mut() {
            *b = !*b;
        }

        // copy the entity states out
        frame.num_entities = 0;
        frame.first_entity = self.sv.next_snapshot_entities;
        let mut slot = frame.first_entity.checked_rem(self.sv.num_snapshot_entities).unwrap_or(0) as usize;
        for &n in numbers.iter() {
            let state = if let Some(native) = &self.sv.sv.game_data.native {
                native.entities[n as usize].s
            } else {
                let addr = self.sv.sv.game_data.entity_addr(n);
                self.vm()?.read_pod::<EntityState>(addr)?
            };
            self.sv.snapshot_entities[slot] = state;
            slot += 1;
            if slot == self.sv.num_snapshot_entities as usize {
                slot = 0;
            }
            self.sv.next_snapshot_entities += 1;
            // this should never hit, map should always be restarted first
            if self.sv.next_snapshot_entities >= 0x7FFF_FFFE {
                q3_common::fatal_error!("svs.nextSnapshotEntities wrapped");
            }
            frame.num_entities += 1;
        }
        self.sv.clients[ci].frames[fi] = frame;
        Ok(())
    }

    /// `SV_SendMessageToClient`: sends `msg` and schedules the next
    /// snapshot from the rate.
    pub(crate) fn send_message_to_client(&mut self, msg: Msg, ci: usize) {
        let time = self.sv.time;
        let cl = &mut self.sv.clients[ci];
        // record information about the message
        let f = &mut cl.frames[(cl.netchan.outgoing_sequence & PACKET_MASK) as usize];
        f.message_size = msg.cursize as i32;
        f.message_sent = time;
        f.message_acked = -1;
        let size = msg.cursize as i32;

        // send the datagram
        cl.netchan_transmit(&mut self.com.net, &self.sv.cvars, msg);

        // local and (optionally) LAN clients are not rate limited
        let adr = cl.netchan.remote_address;
        if adr.kind == NetAdrType::Loopback || (self.sv.cvars.lan_force_rate.integer() != 0 && adr.is_lan()) {
            cl.next_snapshot_time = time - 1;
            return;
        }

        // normal rate limiting: never send faster than snapshotMsec
        let mut msec = rate_msec(&self.sv.cvars, &mut self.com.cvars, &self.sv.clients[ci], size);
        let cl = &mut self.sv.clients[ci];
        if msec < cl.snapshot_msec {
            msec = cl.snapshot_msec;
            cl.rate_delayed = false;
        } else {
            cl.rate_delayed = true;
        }
        cl.next_snapshot_time = time + msec;

        // a client still loading only gets a snapshot a second, unless
        // downloading
        if cl.state != ClientState::Active && cl.download_name.is_empty() && cl.next_snapshot_time < time + 1000 {
            cl.next_snapshot_time = time + 1000;
        }
    }

    /// `SV_SendClientSnapshot`: also called by `SV_FinalMessage`.
    pub(crate) fn send_client_snapshot(&mut self, ci: usize) -> Q3Result<()> {
        // build the snapshot
        self.build_client_snapshot(ci)?;

        // bots need to have their snapshots built, but none are sent
        if let Some(g) = self.sv.clients[ci].gentity {
            if self.gentity(g)?.r.sv_flags & SVF_BOT != 0 {
                return Ok(());
            }
        }

        let mut msg = Msg::new(MAX_MSGLEN);
        msg.allowoverflow = true;

        // let the client know which reliable clientCommands we have received
        msg.write_long(self.sv.clients[ci].last_client_command);

        // (re)send any reliable server commands
        Server::update_server_commands_to_client(&mut self.sv.clients[ci], &mut msg);

        // send over all the relevant entityState_t and the playerState_t
        self.sv.write_snapshot_to_client(&self.sv.clients[ci], &mut msg)?;

        // add any download data if the client is downloading
        self.write_download_to_client(ci, &mut msg)?;

        // check for overflow
        if msg.overflowed {
            com_printf!("WARNING: msg overflowed for {}\n", self.sv.clients[ci].name);
            msg.clear();
        }
        self.send_message_to_client(msg, ci);
        Ok(())
    }

    /// `SV_SendClientMessages`.
    pub(crate) fn send_client_messages(&mut self) -> Q3Result<()> {
        for i in 0..self.sv.maxclients() {
            let c = &self.sv.clients[i];
            if c.state == ClientState::Free {
                continue; // not connected
            }
            if self.sv.time < c.next_snapshot_time {
                continue; // not time yet
            }
            // send additional message fragments (or queued messages) if the
            // last message was too large to send at once
            if c.netchan.unsent_fragments || !c.netchan_queue.is_empty() {
                let remaining = if c.netchan.unsent_fragments {
                    c.netchan.unsent_length()
                } else {
                    c.netchan_queue.front().map_or(0, |q| q.msg.cursize)
                } as i32;
                let msec = rate_msec(&self.sv.cvars, &mut self.com.cvars, c, remaining);
                let time = self.sv.time;
                let c = &mut self.sv.clients[i];
                c.next_snapshot_time = time + msec;
                c.transmit_next_fragment(&mut self.com.net, &self.sv.cvars);
                continue;
            }
            // generate and send a new message
            self.send_client_snapshot(i)?;
        }
        Ok(())
    }
}
