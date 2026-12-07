//! Golden tests: the expected bytes were produced by the original C
//! `msg.c` / `huffman.c` (protocol 68) running the same sequence of calls.

use super::*;
use q3_shared::math::Vec3;

fn hex(m: &Msg) -> String {
    m.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

const PRIM: &str = "922f7269bc29f88da895e53307c3c49cbd8964cc1e615e2272e79fe731069e47b0636bf31c3d85e9b3348f0c17";
const ENT: &str = "d1bc6ce0e19aeae2b204e18091f01e7e986682c79b82ef0900002649929c6d342f0b0000000000e050a3112d";
const PS: &str = "a7cf996c531f7cf972045fd4c87520140080d7010030c2a15e32be91364a0ef5ddd5f9f8acdc8f32d9be8d5b08";
const CMD: &str = "926cdd4de8865e96a7dc8e9064eb005d333ce30977b7168ff3bd64290804";
const HUFF: &str = "ffffffff636f6e6e6563742000484474308e050cc726c314ec8ef967d01a46c1449801cbc39ac3b17118ec13a7c225174dd37d7529b6d661cb70949283adcda3dab59556307128b0503ca3ef6bff912460409e12";

#[test]
fn primitives_match_c() {
    let mut m = Msg::new(MAX_MSGLEN);
    m.write_byte(0);
    m.write_byte(255);
    m.write_short(-2);
    m.write_long(0x1234_5678);
    m.write_bits(5, 3);
    m.write_bits(1, 1);
    m.write_bits(1000, 13);
    m.write_float(3.25);
    m.write_string("hello \"world\" %s");
    m.write_big_string("\\name\\Sarge");
    m.write_angle16(90.0);
    m.write_delta(4, 4, 16);
    m.write_delta(4, 9, 16);
    m.write_delta_key(0x5a5a, 1, 77, 16);
    assert_eq!(hex(&m), PRIM);

    // and read it all back
    m.begin_reading();
    assert_eq!(m.read_byte(), 0);
    assert_eq!(m.read_byte(), 255);
    assert_eq!(m.read_short(), -2);
    assert_eq!(m.read_long(), 0x1234_5678);
    assert_eq!(m.read_bits(3), 5);
    assert_eq!(m.read_bits(1), 1);
    assert_eq!(m.read_bits(13), 1000);
    assert_eq!(m.read_float(), 3.25);
    assert_eq!(m.read_string(), "hello \"world\" .s");
    assert_eq!(m.read_big_string(), "\\name\\Sarge");
    assert_eq!(m.read_angle16(), 90.0);
    assert_eq!(m.read_delta(4, 16), 4);
    assert_eq!(m.read_delta(4, 16), 9);
    assert_eq!(m.read_delta_key(0x5a5a, 1, 16), 77);
    // reading past the end reports -1
    while m.readcount <= m.cursize {
        m.read_byte();
    }
    assert_eq!(m.read_byte(), -1);
}

fn sample_entities() -> (EntityState, EntityState) {
    let mut e2 = EntityState { number: 37, e_type: 2, modelindex: 12, solid: 0x123456, frame: 3, ..Default::default() };
    e2.pos.tr_type = 1;
    e2.pos.tr_base = Vec3::new(128.0, -64.5, 100000.0);
    e2.angles[1] = 90.0;
    e2.e_flags = 0x40000;
    e2.constant_light = -1;
    (EntityState::default(), e2)
}

#[test]
fn entity_delta_matches_c() {
    let (e1, mut e2) = sample_entities();
    let mut m = Msg::new(MAX_MSGLEN);
    m.write_delta_entity(Some(&e1), Some(&e2), false).unwrap();
    let first = e2;
    e2.pos.tr_base[0] = 0.0;
    e2.frame = 4;
    m.write_delta_entity(Some(&first), Some(&e2), false).unwrap();
    m.write_delta_entity(Some(&e2), Some(&e2), true).unwrap();
    m.write_delta_entity(Some(&e2), None, false).unwrap();
    assert_eq!(hex(&m), ENT);

    m.begin_reading();
    let gbits = GENTITYNUM_BITS as i32;
    assert_eq!(m.read_bits(gbits), 37);
    let r1 = m.read_delta_entity(&e1, 37).unwrap();
    assert_eq!(r1, first);
    assert_eq!(m.read_bits(gbits), 37);
    let r2 = m.read_delta_entity(&r1, 37).unwrap();
    assert_eq!(r2, e2);
    assert_eq!(m.read_bits(gbits), 37);
    assert_eq!(m.read_delta_entity(&r2, 37).unwrap(), e2);
    assert_eq!(m.read_bits(gbits), 37);
    assert_eq!(m.read_delta_entity(&r2, 37).unwrap().number, MAX_GENTITIES as i32 - 1);
}

#[test]
fn playerstate_delta_matches_c() {
    let mut p2 = PlayerState { command_time: 123456, weapon_time: -5, viewheight: -16, loop_sound: 5, ..Default::default() };
    p2.origin = Vec3::new(10.0, 0.0, 24.125);
    p2.stats[0] = 100;
    p2.stats[6] = 200;
    p2.ammo[2] = 50;
    p2.powerups[3] = 999_999;
    p2.persistant[1] = -3;
    p2.viewangles[1] = 33.3;

    let mut m = Msg::new(MAX_MSGLEN);
    m.write_delta_playerstate(None, &p2);
    let p1 = p2;
    p2.command_time += 50;
    p2.stats[0] = 75;
    m.write_delta_playerstate(Some(&p1), &p2);
    m.write_delta_playerstate(Some(&p2), &p2);
    assert_eq!(hex(&m), PS);

    m.begin_reading();
    let r1 = m.read_delta_playerstate(None);
    assert_eq!(r1, p1);
    let r2 = m.read_delta_playerstate(Some(&r1));
    assert_eq!(r2, p2);
    assert_eq!(m.read_delta_playerstate(Some(&r2)), p2);
}

#[test]
fn usercmd_delta_matches_c() {
    let c1 = UserCmd::default();
    let mut c2 = UserCmd {
        server_time: 1000,
        angles: [1234, -300 & 0xffff, 0], // 16-bit angles come back unsigned, as in C
        forwardmove: 127,
        rightmove: -127,
        buttons: 1,
        weapon: 5,
        ..Default::default()
    };
    let key = 0x1234_abcd;
    let mut m = Msg::new(MAX_MSGLEN);
    m.write_delta_usercmd(&c1, &c2);
    m.write_delta_usercmd_key(key, &c1, &c2);
    let c3 = c2;
    c2.server_time += 16;
    m.write_delta_usercmd_key(key, &c3, &c2);
    let c4 = c2;
    c2.upmove = 64;
    m.write_delta_usercmd_key(key, &c3, &c2);
    assert_eq!(hex(&m), CMD);

    m.begin_reading();
    assert_eq!(m.read_delta_usercmd(&c1), c3);
    assert_eq!(m.read_delta_usercmd_key(key, &c1), c3);
    assert_eq!(m.read_delta_usercmd_key(key, &c3), c4);
    assert_eq!(m.read_delta_usercmd_key(key, &c3), c2);
}

#[test]
fn adaptive_huffman_matches_c() {
    let packet = b"\xff\xff\xff\xffconnect \"\\challenge\\-12345\\qport\\4242\\protocol\\68\\name\\UnnamedPlayer\\rate\\25000\"";
    let mut data = packet.to_vec();
    huffman::compress(&mut data, 12);
    let h: String = data.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(h, HUFF);
    huffman::decompress(&mut data, 12, MAX_MSGLEN);
    assert_eq!(data, packet);
}

#[test]
fn oob_header_then_bitstream() {
    // the netchan reads its header out of band, then the payload as a
    // bitstream continuing from `bit`
    let mut w = Msg::new(MAX_MSGLEN);
    w.write_long(42);
    w.write_string("cmd");
    let mut packet = Msg::new_oob(MAX_MSGLEN);
    packet.write_long(7);
    packet.write_short(1234);
    packet.write_data(w.as_bytes());

    let mut r = Msg::from_bytes(packet.as_bytes(), MAX_MSGLEN);
    r.begin_reading_oob();
    assert_eq!(r.read_long(), 7);
    assert_eq!(r.read_short(), 1234);
    // the payload was encoded starting at bit 0, so re-base it
    let mut payload = Msg::from_bytes(&r.as_bytes()[r.readcount..], MAX_MSGLEN);
    payload.begin_reading();
    assert_eq!(payload.read_long(), 42);
    assert_eq!(payload.read_string(), "cmd");
}

#[test]
fn recorded_demo_baseline_wire_stream() {
    use crate::protocol::svc;
    let demo = include_bytes!("../../../q3-renderer/tests/demo/fixtures/q3dm6.dm_68");
    let len = i32::from_le_bytes(demo[4..8].try_into().unwrap()) as usize;
    let bytes = &demo[8..8 + len];
    let mut input = Msg::from_bytes(bytes, MAX_MSGLEN);
    let mut output = Msg::new(MAX_MSGLEN);
    output.write_long(input.read_long());
    assert_eq!(input.read_byte(), svc::GAMESTATE);
    output.write_byte(svc::GAMESTATE);
    output.write_long(input.read_long());
    let mut baselines = 0;
    loop {
        let cmd = input.read_byte();
        output.write_byte(cmd);
        match cmd {
            svc::CONFIGSTRING => {
                output.write_short(input.read_short());
                output.write_big_string(&input.read_big_string());
            }
            svc::BASELINE => {
                let n = input.read_bits(GENTITYNUM_BITS as i32);
                let state = input.read_delta_entity(&EntityState::default(), n).unwrap();
                output.write_delta_entity(None, Some(&state), true).unwrap();
                baselines += 1;
            }
            svc::EOF => break,
            _ => panic!("unexpected gamestate command {cmd}"),
        }
    }
    output.write_long(input.read_long());
    output.write_long(input.read_long());
    assert_eq!(input.read_byte(), svc::EOF);
    output.write_byte(svc::EOF);
    assert!(baselines > 20);
    assert_eq!(&output.data[..output.cursize], bytes);
    let mut packed = bytes.to_vec();
    crate::huffman::compress(&mut packed, 0);
    let hash = packed.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    assert_eq!(hash, 13_459_377_549_542_608_733);
    crate::huffman::decompress(&mut packed, 0, MAX_MSGLEN);
    assert_eq!(packed, bytes);
}
