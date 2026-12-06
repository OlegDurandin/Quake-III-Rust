//! A minimal protocol 68 client for testing servers.
//!
//! It walks the client side of the connection handshake from
//! `code/client` (`CL_CheckForResend`, `CL_ParseGamestate`,
//! `CL_ParseSnapshot`, `CL_WritePacket`, `CL_Netchan_Encode/Decode`):
//! getchallenge, connect, gamestate, usercmds, snapshots, a chat command,
//! disconnect. Works against the C server and the Rust one.
//!
//! Usage: `q3probe [host:port] [seconds]`. Use a server with `sv_pure 0`
//! (the probe does not send pure checksums).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use q3_common::cvar::Cvars;
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::{Net, NetAdr, NetSrc};
use q3_common::netchan::{Netchan, NetchanConfig, xor_payload};
use q3_shared::state::{EntityState, PlayerState, UserCmd};
use q3_shared::{GENTITYNUM_BITS, MAX_GENTITIES, info, latin1};

const MAX_RELIABLE_COMMANDS: usize = 64;
const CL_ENCODE_START: usize = 12;
const CL_DECODE_START: usize = 4;

mod svc {
    pub const NOP: i32 = 1;
    pub const GAMESTATE: i32 = 2;
    pub const CONFIGSTRING: i32 = 3;
    pub const BASELINE: i32 = 4;
    pub const SERVER_COMMAND: i32 = 5;
    pub const SNAPSHOT: i32 = 7;
    pub const EOF: i32 = 8;
}
mod clc {
    pub const MOVE_NO_DELTA: i32 = 3;
    pub const CLIENT_COMMAND: i32 = 4;
    pub const EOF: i32 = 5;
}

/// `Com_HashKey`.
fn hash_key(s: &str, maxlen: usize) -> i32 {
    let mut hash: i32 = 0;
    for (i, &b) in latin1::encode(s).iter().take(maxlen).enumerate() {
        if b == 0 {
            break;
        }
        let c = if b & 0x80 != 0 || b == b'%' { b'.' } else { b };
        hash = hash.wrapping_add((c as i32).wrapping_mul(119 + i as i32));
    }
    hash ^ (hash >> 10) ^ (hash >> 20)
}

struct Probe {
    net: Net,
    cfg: NetchanConfig,
    server: NetAdr,
    challenge: i32,
    chan: Option<Netchan>,
    /// Server commands received, by sequence (`clc.serverCommands`).
    server_commands: Vec<String>,
    server_command_sequence: i32,
    /// Our reliable commands (`clc.reliableCommands`).
    reliable_commands: Vec<String>,
    reliable_sequence: i32,
    reliable_acknowledge: i32,
    /// Last server message sequence (`clc.serverMessageSequence`).
    server_message_sequence: i32,
    configstrings: HashMap<i32, String>,
    baselines: HashMap<i32, EntityState>,
    client_num: i32,
    checksum_feed: i32,
    server_id: i32,
    gamestate: bool,
    snapshots: u32,
    last_ps: PlayerState,
    last_entities: usize,
    server_time: i32,
    printed: Vec<String>,
}

impl Probe {
    fn oob(&mut self, text: &str) {
        self.net.out_of_band_print(NetSrc::Client, &self.server, text);
    }

    /// Waits for an out-of-band reply starting with `prefix`.
    fn wait_oob(&mut self, prefix: &str, timeout: Duration) -> Option<String> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            self.net.sleep(50);
            while let Some((_, data)) = self.net.get_packet() {
                if data.len() > 4 && data[..4] == [0xff; 4] {
                    let text = latin1::decode(&data[4..]);
                    if text.starts_with(prefix) {
                        return Some(text);
                    }
                    println!("oob: {}", text.trim_end());
                }
            }
        }
        None
    }

    /// `CL_Netchan_Decode`.
    fn decode(&self, msg: &mut Msg) {
        let (rc, bit, oob) = (msg.readcount, msg.bit, msg.oob);
        msg.oob = false;
        let reliable_ack = msg.read_long();
        msg.oob = oob;
        msg.bit = bit;
        msg.readcount = rc;
        let s = latin1::encode(&self.reliable_commands[(reliable_ack as usize) & (MAX_RELIABLE_COMMANDS - 1)]);
        let seq = i32::from_le_bytes(msg.data[..4].try_into().unwrap());
        let key = (self.challenge ^ seq) as u8;
        let len = msg.cursize;
        if rc + CL_DECODE_START < len {
            xor_payload(&mut msg.data[..len], rc + CL_DECODE_START, key, &s);
        }
    }

    /// `CL_ParseServerMessage`.
    fn parse_server_message(&mut self, msg: &mut Msg) {
        msg.bitstream();
        self.reliable_acknowledge = msg.read_long();
        if self.reliable_acknowledge < self.reliable_sequence - MAX_RELIABLE_COMMANDS as i32 {
            self.reliable_acknowledge = self.reliable_sequence;
        }
        loop {
            if msg.readcount > msg.cursize {
                println!("read past end of server message");
                return;
            }
            match msg.read_byte() {
                svc::EOF => return,
                svc::NOP => {}
                svc::SERVER_COMMAND => {
                    let seq = msg.read_long();
                    let s = msg.read_string();
                    if self.server_command_sequence >= seq {
                        continue; // already have it
                    }
                    self.server_command_sequence = seq;
                    println!("server command {seq}: {}", s.trim_end());
                    self.printed.push(s.clone());
                    self.server_commands[(seq as usize) & (MAX_RELIABLE_COMMANDS - 1)] = s;
                }
                svc::GAMESTATE => self.parse_gamestate(msg),
                svc::SNAPSHOT => self.parse_snapshot(msg),
                c => {
                    println!("illegible server message {c}");
                    return;
                }
            }
        }
    }

    /// `CL_ParseGamestate`.
    fn parse_gamestate(&mut self, msg: &mut Msg) {
        self.server_command_sequence = msg.read_long();
        loop {
            match msg.read_byte() {
                svc::EOF => break,
                svc::CONFIGSTRING => {
                    let i = msg.read_short();
                    let s = msg.read_big_string();
                    self.configstrings.insert(i, s);
                }
                svc::BASELINE => {
                    let n = msg.read_bits(GENTITYNUM_BITS as i32);
                    let e = msg.read_delta_entity(&EntityState::default(), n).expect("baseline");
                    self.baselines.insert(n, e);
                }
                c => panic!("CL_ParseGamestate: bad command byte {c}"),
            }
        }
        self.client_num = msg.read_long();
        self.checksum_feed = msg.read_long();
        let sys = self.configstrings.get(&1).cloned().unwrap_or_default();
        self.server_id = q3_shared::strings::atoi(info::value_for_key(&sys, "sv_serverid"));
        self.gamestate = true;
        let si = self.configstrings.get(&0).cloned().unwrap_or_default();
        println!(
            "gamestate: {} configstrings, {} baselines, clientNum {}, map {}, serverid {}",
            self.configstrings.len(),
            self.baselines.len(),
            self.client_num,
            info::value_for_key(&si, "mapname"),
            self.server_id
        );
    }

    /// `CL_ParseSnapshot` (we always ask for non-delta snapshots).
    fn parse_snapshot(&mut self, msg: &mut Msg) {
        self.server_time = msg.read_long();
        let delta = msg.read_byte();
        let _flags = msg.read_byte();
        let areabytes = msg.read_byte();
        let mut areabits = vec![0; areabytes.max(0) as usize];
        msg.read_data(&mut areabits);
        if delta != 0 {
            println!("unexpected delta snapshot ({delta})");
            return;
        }
        self.last_ps = msg.read_delta_playerstate(None);
        let mut n = 0;
        loop {
            let num = msg.read_bits(GENTITYNUM_BITS as i32);
            if num == MAX_GENTITIES as i32 - 1 {
                break;
            }
            let base = self.baselines.get(&num).copied().unwrap_or_default();
            msg.read_delta_entity(&base, num).expect("entity");
            n += 1;
        }
        self.last_entities = n;
        self.snapshots += 1;
    }

    fn add_reliable_command(&mut self, cmd: &str) {
        self.reliable_sequence += 1;
        self.reliable_commands[(self.reliable_sequence as usize) & (MAX_RELIABLE_COMMANDS - 1)] = cmd.to_string();
    }

    /// `CL_WritePacket` + `CL_Netchan_Transmit`.
    fn write_packet(&mut self, cmd: Option<&UserCmd>) {
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        msg.write_long(self.server_id);
        msg.write_long(self.server_message_sequence);
        msg.write_long(self.server_command_sequence);
        for i in self.reliable_acknowledge + 1..=self.reliable_sequence {
            msg.write_byte(clc::CLIENT_COMMAND);
            msg.write_long(i);
            msg.write_string(&self.reliable_commands[(i as usize) & (MAX_RELIABLE_COMMANDS - 1)]);
        }
        if let Some(cmd) = cmd {
            msg.write_byte(clc::MOVE_NO_DELTA);
            msg.write_byte(1);
            let ack_cmd = &self.server_commands[(self.server_command_sequence as usize) & (MAX_RELIABLE_COMMANDS - 1)];
            let key = self.checksum_feed ^ self.server_message_sequence ^ hash_key(ack_cmd, 32);
            msg.write_delta_usercmd_key(key, &UserCmd::default(), cmd);
        }
        msg.write_byte(clc::EOF);

        // CL_Netchan_Encode
        if msg.cursize > CL_ENCODE_START {
            let s = latin1::encode(
                &self.server_commands[(self.server_command_sequence as usize) & (MAX_RELIABLE_COMMANDS - 1)],
            );
            let key = (self.challenge ^ self.server_id ^ self.server_message_sequence) as u8;
            let len = msg.cursize;
            xor_payload(&mut msg.data[..len], CL_ENCODE_START, key, &s);
        }
        let chan = self.chan.as_mut().unwrap();
        chan.transmit(&mut self.net, &self.cfg, msg.as_bytes()).expect("transmit");
    }

    fn receive(&mut self) {
        while let Some((from, data)) = self.net.get_packet() {
            if data.len() >= 4 && data[..4] == [0xff; 4] {
                println!("oob: {}", latin1::decode(&data[4..]).trim_end());
                continue;
            }
            if !from.same(&self.server) {
                continue;
            }
            let mut msg = Msg::from_bytes(&data, MAX_MSGLEN);
            let chan = self.chan.as_mut().unwrap();
            if !chan.process(&mut msg, &self.cfg) {
                continue;
            }
            self.server_message_sequence = chan.incoming_sequence;
            if std::env::var_os("PROBE_DEBUG").is_some() {
                println!("packet seq {} size {} readcount {}", chan.incoming_sequence, msg.cursize, msg.readcount);
            }
            self.decode(&mut msg);
            self.parse_server_message(&mut msg);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let addr = args.next().unwrap_or_else(|| "127.0.0.1:27960".into());
    let seconds: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(3);
    let server = NetAdr::parse(&addr).expect("bad address");

    let mut cvars = Cvars::new();
    cvars.set("net_port", "0");
    let mut net = Net::new();
    net.open_ip(&mut cvars).expect("socket");
    let qport = (std::process::id() & 0xffff) as i32;
    let cfg = NetchanConfig::new(&mut cvars, qport);

    let mut p = Probe {
        net,
        cfg,
        server,
        challenge: 0,
        chan: None,
        server_commands: vec![String::new(); MAX_RELIABLE_COMMANDS],
        server_command_sequence: 0,
        reliable_commands: vec![String::new(); MAX_RELIABLE_COMMANDS],
        reliable_sequence: 0,
        reliable_acknowledge: 0,
        server_message_sequence: 0,
        configstrings: HashMap::new(),
        baselines: HashMap::new(),
        client_num: -1,
        checksum_feed: 0,
        server_id: 0,
        gamestate: false,
        snapshots: 0,
        last_ps: PlayerState::default(),
        last_entities: 0,
        server_time: 0,
        printed: Vec::new(),
    };

    // challenge
    p.oob("getchallenge");
    let r = p.wait_oob("challengeResponse", Duration::from_secs(3)).expect("no challengeResponse");
    p.challenge = q3_shared::strings::atoi(r.split_whitespace().nth(1).unwrap_or("0"));
    println!("challenge {}", p.challenge);

    // connect: the userinfo goes Huffman compressed (NET_OutOfBandData)
    let userinfo = format!(
        "\\name\\probe\\rate\\25000\\snaps\\20\\model\\sarge\\protocol\\68\\qport\\{qport}\\challenge\\{}",
        p.challenge
    );
    let payload = latin1::encode(&format!("connect \"{userinfo}\""));
    p.net.out_of_band_data(NetSrc::Client, &server, &payload);
    let r = p.wait_oob("connectResponse", Duration::from_secs(3)).expect("no connectResponse");
    println!("{}", r.trim_end());
    p.chan = Some(Netchan::new(NetSrc::Client, server, qport));

    // play: an empty packet asks for the gamestate, then usercmds
    let start = Instant::now();
    let mut said = false;
    let mut t = 0;
    while start.elapsed() < Duration::from_secs(seconds) {
        p.receive();
        if p.gamestate {
            t += 50;
            let cmd = UserCmd { server_time: p.server_time + t, ..Default::default() };
            if !said && p.snapshots > 5 {
                p.add_reliable_command("say hello from q3probe");
                said = true;
            }
            p.write_packet(Some(&cmd));
        } else {
            p.write_packet(None);
        }
        p.net.sleep(50);
    }
    let o = p.last_ps.origin;
    println!(
        "snapshots {}, serverTime {}, entities {}, ps.clientNum {}, origin ({:.0} {:.0} {:.0})",
        p.snapshots, p.server_time, p.last_entities, p.last_ps.client_num, o[0], o[1], o[2]
    );
    p.add_reliable_command("disconnect");
    for _ in 0..3 {
        p.write_packet(None);
    }
    let chat = p.printed.iter().any(|s| s.contains("hello from q3probe"));
    println!("chat echoed: {chat}");
    if !p.gamestate || p.snapshots == 0 {
        std::process::exit(1);
    }
}
