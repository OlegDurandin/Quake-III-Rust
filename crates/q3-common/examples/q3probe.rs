//! Connects to a real Quake 3 server (protocol 68), downloads the gamestate
//! and disconnects. Exercises net, netchan, Huffman and delta decoding
//! against the original engine.
//!
//! usage: cargo run -p q3-common --example q3probe -- <host[:port]>

use std::time::{Duration, Instant};

use q3_common::cvar::Cvars;
use q3_common::msg::{MAX_MSGLEN, Msg};
use q3_common::net::{Net, NetAdr, NetSrc};
use q3_common::netchan::{Netchan, NetchanConfig, xor_payload};
use q3_shared::state::EntityState;
use q3_shared::{GENTITYNUM_BITS, MAX_CONFIGSTRINGS, info, latin1};

const SVC_NOP: i32 = 1;
const SVC_GAMESTATE: i32 = 2;
const SVC_CONFIGSTRING: i32 = 3;
const SVC_BASELINE: i32 = 4;
const SVC_SERVERCOMMAND: i32 = 5;
const SVC_SNAPSHOT: i32 = 7;
const SVC_EOF: i32 = 8;
const CLC_CLIENTCOMMAND: i32 = 4;
const CLC_EOF: i32 = 5;

/// Waits for an out-of-band reply starting with `prefix`.
fn wait_oob(net: &mut Net, prefix: &str) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        net.sleep(50);
        while let Some((_, data)) = net.get_packet() {
            if data.starts_with(&[0xff; 4]) {
                let text = latin1::decode(&data[4..]);
                if text.starts_with(prefix) {
                    return Some(text);
                }
            }
        }
    }
    None
}

fn main() {
    let target = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:27960".into());
    let server = NetAdr::parse(&target).expect("bad address");
    let mut cvars = Cvars::new();
    cvars.set("net_port", "0");
    let mut net = Net::new();
    net.open_ip(&mut cvars).expect("socket");
    let cfg = NetchanConfig::new(&mut cvars, 4242);

    net.out_of_band_print(NetSrc::Client, &server, "getinfo probe");
    let reply = wait_oob(&mut net, "infoResponse").expect("no infoResponse");
    let infostr = reply.lines().nth(1).unwrap_or("");
    println!(
        "info: map={} clients={}/{} protocol={} hostname={}",
        info::value_for_key(infostr, "mapname"),
        info::value_for_key(infostr, "clients"),
        info::value_for_key(infostr, "sv_maxclients"),
        info::value_for_key(infostr, "protocol"),
        info::value_for_key(infostr, "hostname"),
    );

    // challenge / connect handshake
    net.out_of_band_print(NetSrc::Client, &server, "getchallenge");
    let reply = wait_oob(&mut net, "challengeResponse").expect("no challengeResponse");
    let challenge: i32 = reply.split_whitespace().nth(1).and_then(|s| s.parse().ok()).expect("challenge");
    println!("challenge: {challenge}");

    let mut userinfo = String::new();
    for (k, v) in [
        ("name", "RustProbe"),
        ("rate", "25000"),
        ("snaps", "20"),
        ("model", "sarge"),
        ("protocol", "68"),
        ("qport", "4242"),
        ("challenge", &challenge.to_string()),
    ] {
        info::set_value_for_key(&mut userinfo, k, v).unwrap();
    }
    let connect = format!("connect \"{userinfo}\"");
    net.out_of_band_data(NetSrc::Client, &server, &latin1::encode(&connect));
    wait_oob(&mut net, "connectResponse").expect("no connectResponse");
    println!("connected");

    let mut chan = Netchan::new(NetSrc::Client, server, 4242);
    let send = |net: &mut Net, chan: &mut Netchan, server_id: i32, msg_ack: i32, rel_ack: i32, cmd: Option<(i32, &str)>| {
        let mut m = Msg::new(MAX_MSGLEN);
        m.write_long(server_id);
        m.write_long(msg_ack);
        m.write_long(rel_ack);
        if let Some((seq, text)) = cmd {
            m.write_byte(CLC_CLIENTCOMMAND);
            m.write_long(seq);
            m.write_string(text);
        }
        m.write_byte(CLC_EOF);
        // CL_Netchan_Encode: no server commands are known, so the string is
        // empty
        let key = (challenge ^ server_id ^ msg_ack) as u8;
        let n = m.cursize;
        xor_payload(&mut m.data[..n], 12, key, b"");
        chan.transmit(net, &cfg, m.as_bytes()).unwrap();
    };

    // an outdated serverId makes the server send the gamestate
    send(&mut net, &mut chan, 0, 0, 0, None);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut configstrings = vec![String::new(); MAX_CONFIGSTRINGS];
    let mut baselines = 0;
    let mut got_gamestate = false;
    let mut server_seq = 0;
    let mut command_seq = 0;
    let mut snapshots = 0;
    while Instant::now() < deadline && !(got_gamestate && snapshots > 0) {
        net.sleep(50);
        while let Some((from, data)) = net.get_packet() {
            if !from.same(&server) || data.starts_with(&[0xff; 4]) {
                continue;
            }
            let mut m = Msg::from_bytes(&data, MAX_MSGLEN);
            if !chan.process(&mut m, &cfg) {
                continue;
            }
            server_seq = chan.incoming_sequence;
            // CL_Netchan_Decode
            let (rc, bit) = (m.readcount, m.bit);
            m.oob = false;
            let _rel_ack = m.read_long();
            m.readcount = rc;
            m.bit = bit;
            let key = (challenge ^ i32::from_le_bytes(m.data[..4].try_into().unwrap())) as u8;
            let n = m.cursize;
            xor_payload(&mut m.data[..n], rc + 4, key, b"");

            // CL_ParseServerMessage
            m.bitstream();
            let _rel_ack = m.read_long();
            loop {
                let cmd = m.read_byte();
                match cmd {
                    SVC_EOF | -1 => break,
                    SVC_NOP => {}
                    SVC_SERVERCOMMAND => {
                        let seq = m.read_long();
                        let text = m.read_string();
                        println!("server command {seq}: {text}");
                        command_seq = seq;
                    }
                    SVC_GAMESTATE => {
                        command_seq = m.read_long();
                        loop {
                            match m.read_byte() {
                                SVC_EOF => break,
                                SVC_CONFIGSTRING => {
                                    let i = m.read_short() as usize;
                                    configstrings[i] = m.read_big_string();
                                }
                                SVC_BASELINE => {
                                    let num = m.read_bits(GENTITYNUM_BITS as i32);
                                    let es = m.read_delta_entity(&EntityState::default(), num).expect("baseline");
                                    assert_eq!(es.number, num);
                                    baselines += 1;
                                }
                                other => panic!("bad gamestate command {other}"),
                            }
                        }
                        let client_num = m.read_long();
                        let feed = m.read_long();
                        got_gamestate = true;
                        println!(
                            "gamestate: {} bytes (fragmented={}), {} configstrings, {} baselines, clientNum {}, checksumFeed {}",
                            m.cursize,
                            m.cursize > 1300,
                            configstrings.iter().filter(|s| !s.is_empty()).count(),
                            baselines,
                            client_num,
                            feed
                        );
                    }
                    SVC_SNAPSHOT => {
                        snapshots += 1;
                        break; // snapshot parsing belongs to the client
                    }
                    other => {
                        println!("unhandled svc {other}");
                        break;
                    }
                }
            }
        }
        if got_gamestate && snapshots == 0 {
            // acknowledge with the right serverId so the server starts
            // sending snapshots
            let sid = q3_shared::strings::atoi(info::value_for_key(&configstrings[1], "sv_serverid"));
            send(&mut net, &mut chan, sid, server_seq, command_seq, None);
        }
    }
    assert!(got_gamestate, "no gamestate received");
    let sysinfo = &configstrings[1];
    println!("serverinfo: {}", &configstrings[0]);
    println!("sv_serverid={} sv_pure={}", info::value_for_key(sysinfo, "sv_serverid"), info::value_for_key(sysinfo, "sv_pure"));
    println!("snapshots received: {snapshots}");

    let sid = q3_shared::strings::atoi(info::value_for_key(sysinfo, "sv_serverid"));
    send(&mut net, &mut chan, sid, server_seq, command_seq, Some((1, "disconnect")));
    println!("disconnect sent");
}
