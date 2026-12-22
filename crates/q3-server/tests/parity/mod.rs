//! Differential replay at the game/server ABI. Frame zero follows SV_SpawnServer,
//! before either human connects. Both backends receive the same script.
use super::run_console_commands;
use crate::{Ctx, Server, UserCmd};
use q3_bg::*;
use q3_common::{
    common::Common,
    cvar::Cvars,
    error::Q3Result,
    fs::{FileSystem, FsConfig},
};
use q3_shared::{math::Vec3, state::Pod};
use std::path::Path;

#[derive(Default, Debug, PartialEq)]
struct Sample {
    entities: Vec<Vec<u8>>,
    players: Vec<Vec<u8>>,
    config: Vec<String>,
    commands: Vec<Vec<String>>,
    log: Vec<u8>,
    snapshots: Vec<Vec<u8>>,
    bot_cmd: Vec<u8>,
}

fn bytes<T: Pod>(v: T) -> Vec<u8> {
    let mut result = vec![0; size_of::<T>()];
    assert!(v.write_to(&mut result));
    result
}

fn sample(ctx: &mut Ctx<'_>, log: &Path) -> Q3Result<Sample> {
    let mut s = Sample::default();
    for i in 0..ctx.sv.sv.game_data.num_entities {
        s.entities.push(bytes(ctx.gentity(i)?.s));
    }
    for i in 0..ctx.sv.maxclients() {
        s.players.push(bytes(ctx.game_client(i)?));
        if ctx.sv.clients[i].gentity.is_some() {
            let bot = ctx.gentity(i as i32)?.r.sv_flags & q3_shared::game::SVF_BOT != 0;
            let cl = &ctx.sv.clients[i];
            if bot {
                s.bot_cmd = bytes(cl.last_usercmd);
            }
            let seq = cl.netchan.outgoing_sequence - i32::from(!bot);
            let f = &cl.frames[(seq & crate::PACKET_MASK) as usize];
            let mut view = bytes(f.ps);
            view.extend_from_slice(&f.areabytes.to_le_bytes());
            view.extend_from_slice(&f.areabits);
            for offset in 0..f.num_entities {
                let idx = (f.first_entity + offset) % ctx.sv.num_snapshot_entities;
                view.extend(bytes(ctx.sv.snapshot_entities[idx as usize]));
            }
            s.snapshots.push(view);
        }
        let cl = &mut ctx.sv.clients[i];
        let pending = cl.reliable_acknowledge + 1..=cl.reliable_sequence;
        assert!(pending.clone().count() <= cl.reliable_commands.len());
        s.commands.push(
            pending
                .map(|n| cl.reliable_commands[n as usize % cl.reliable_commands.len()].clone())
                .collect(),
        );
        cl.reliable_acknowledge = cl.reliable_sequence;
    }
    s.config = ctx.sv.sv.configstrings.clone();
    s.log = std::fs::read(log).expect("g_logSync file");
    Ok(s)
}

// A fixture placement writes only ABI-visible fields, then relinks through
// the normal world interface. Movement, hits and pickups still use ClientThink.
fn place_actor(ctx: &mut Ctx<'_>, ci: usize, origin: Vec3) -> Q3Result<()> {
    let mut ps = ctx.game_client(ci)?;
    ps.origin = origin;
    ps.velocity = Vec3::ZERO;
    ps.delta_angles = [0; 3];
    ps.viewangles = Vec3::ZERO;
    if let Some(native) = &mut ctx.sv.sv.game_data.native {
        native.clients[ci] = ps;
    } else {
        let addr = ctx.sv.sv.game_data.client_addr(ci as i32);
        ctx.vm()?.write_pod(addr, &ps)?;
    }
    ctx.update_gentity(ci as i32, |e| e.r.current_origin = origin)?;
    ctx.link_entity(ci as i32)
}

#[allow(clippy::too_many_arguments)]
fn replay(
    base: &Path,
    map: &str,
    mode: &str,
    bots: bool,
    retail: bool,
    backend: &str,
    home: &Path,
) -> Q3Result<Vec<Sample>> {
    std::fs::create_dir_all(home).unwrap();
    let mut vars = Cvars::new();
    for (k, v) in [
        ("vm_game", backend),
        ("test_gameInitSeed", "187"),
        // the QVM ignores it; the native game keeps retail where ioq3 differs
        ("test_retailRules", if retail { "1" } else { "0" }),
        ("sv_pure", "1"),
        ("dedicated", "1"),
        ("sv_maxclients", "3"),
        ("sv_fps", "20"),
        ("g_log", "parity.log"),
        ("g_logSync", "1"),
        ("g_gametype", mode),
        ("sv_cheats", "1"),
        ("g_doWarmup", "0"),
        ("fraglimit", if mode == "1" { "1" } else { "0" }),
        ("bot_enable", "1"),
    ] {
        vars.set(k, v);
    }
    let mut fs = FileSystem::new(
        &mut vars,
        &FsConfig {
            base_path: base.display().to_string(),
            home_path: home.display().to_string(),
        },
    )?;
    let image = fs.read_file("vm/qagame.qvm").expect("retail qagame.qvm");
    assert_eq!(
        q3_common::md4::md4(&image),
        [
            0x9f, 0xeb, 0x95, 0x60, 0x54, 0x7c, 0xa8, 0x7b, 0x64, 0x89, 0xc0, 0x48, 0x23, 0x86, 0x44, 0x30
        ],
        "requires retail 1.32 qagame.qvm"
    );
    let mut com = Common::new(vars, fs);
    let mut server = Server::new(&mut com);
    server.register_baseq3_game();
    let log = home.join("baseq3/parity.log");
    server.with_ctx(&mut com, |ctx| {
        if map == "train_route_test" {
            super::write_train_route(ctx);
            ctx.com.cvars.set("bot_enable", "0");
        }
        ctx.spawn_server(map, false)?;
        assert_eq!(ctx.sv.sv.game_data.native.is_some(), backend == "0");
        let mut frames = vec![sample(ctx, &log)?];
        for i in 0..2 {
            ctx.sv.clients[i].netchan.remote_address = q3_common::net::NetAdr::LOOPBACK;
            ctx.sv.clients[i].userinfo = format!("\\name\\player{i}");
            assert!(ctx.game_client_connect(i, true, false)?.is_none());
            ctx.client_enter_world(i, None)?;
        }
        if mode == "4" {
            ctx.execute_client_command(0, "team red", true)?;
            ctx.execute_client_command(1, "team blue", true)?;
        }
        if bots {
            ctx.com.cbuf.add_text("addbot sarge 3 free 0\n");
            run_console_commands(ctx)?;
        }
        frames.push(sample(ctx, &log)?);
        let arsenal = !bots && matches!(map, "q3dm6" | "q3dm17");
        let mut fired = [false; 10];
        for step in 0..(240 + if arsenal { 360 } else { 0 }) {
            if arsenal && step < 360 {
                let weapon = step / 40 + 1;
                if step % 40 == 0 {
                    let (x, y, z) = if map == "q3dm6" {
                        (-768, 320, 36)
                    } else {
                        (2432, 64, 290)
                    };
                    for (ci, dx) in [(0, 0), (1, 40)] {
                        place_actor(ctx, ci, Vec3([(x + dx) as f32, y as f32, z as f32]))?;
                    }
                    ctx.execute_client_command(0, "give all", true)?;
                    if step == 0 {
                        ctx.execute_client_command(1, "god", true)?;
                    }
                }
                for ci in 0..2 {
                    let cmd = UserCmd {
                        server_time: ctx.sv.time,
                        weapon: weapon as u8,
                        buttons: if ci == 0 && step % 40 >= 10 { BUTTON_ATTACK } else { 0 },
                        ..Default::default()
                    };
                    let previous = ctx.game_client(ci)?.event_sequence;
                    ctx.client_think(ci, &cmd)?;
                    let ps = ctx.game_client(ci)?;
                    for ev in previous.max(ps.event_sequence - 2)..ps.event_sequence {
                        if ci == 0 && ps.events[(ev & 1) as usize] == EV_FIRE_WEAPON {
                            fired[ps.weapon as usize] = true;
                        }
                    }
                }
                ctx.frame(50)?;
                frames.push(sample(ctx, &log)?);
                continue;
            }
            let tick = if arsenal { step - 360 } else { step };
            if arsenal && tick == 0 {
                ctx.execute_client_command(1, "god", true)?;
            }

            let waypoint = match (map, tick) {
                ("q3ctf1", 20) => Some("736 1240 188"),
                ("q3ctf1", 30) => Some("736 -2528 188"),
                ("q3dm7", 20) => Some("1648 -506 -138"),
                ("q3dm2", 20) => Some("-1888 -2562 97"),
                ("q3dm17", 1) => Some("2432 64 288"),
                ("q3dm6", 1) => Some("-768 320 32"),
                _ => None,
            };
            if let Some(position) = waypoint {
                ctx.execute_client_command(0, &format!("setviewpos {position} 0"), true)?;
            }
            if map == "q3dm19" && tick == 20 {
                place_actor(ctx, 0, Vec3([584., 652.00024, 466.3692]))?;
            }
            if mode == "1" && tick == 160 {
                for ci in [1, 0] {
                    ctx.execute_client_command(ci, "setviewpos 0 0 64 0", true)?;
                }
            }
            if tick == 0 || tick == 160 {
                ctx.execute_client_command(0, "give all", true)?;
            }
            if arsenal && (100..106).contains(&tick) {
                let item = [
                    "Quad Damage",
                    "Battle Suit",
                    "Speed",
                    "Invisibility",
                    "Regeneration",
                    "Flight",
                ][(tick - 100) as usize];
                ctx.execute_client_command(0, &format!("give {item}"), true)?;
            } else if tick == 100 {
                ctx.execute_client_command(0, "give Quad Damage", true)?;
            }
            if tick == 125 && mode != "1" {
                ctx.execute_client_command(0, "kill", true)?;
            }
            if tick % 40 == 0 {
                ctx.execute_client_command(1, "score", true)?;
            }
            for ci in 0..2 {
                let cmd = UserCmd {
                    server_time: ctx.sv.time,
                    angles: [0, (tick / 60) * 16384, 0],
                    weapon: (1 + (tick / 12) % 9) as u8,
                    forwardmove: if ci == 0 && map == "q3dm19" && (20..40).contains(&tick) {
                        0
                    } else if ci == 0 {
                        80
                    } else {
                        -80
                    },
                    buttons: if tick % 12 > 2 { BUTTON_ATTACK } else { 0 },
                    upmove: if tick % 20 == 1 && !(map == "q3dm19" && (20..40).contains(&tick)) {
                        127
                    } else {
                        0
                    },
                    ..Default::default()
                };
                ctx.client_think(ci, &cmd)?;
            }
            ctx.frame(50)?;
            run_console_commands(ctx)?;
            frames.push(sample(ctx, &log)?);
        }
        if arsenal {
            assert!(fired[1..].iter().all(|w| *w), "{map} missing weapon fire {fired:?}");
        }
        let ps = |s: &Sample| q3_shared::state::PlayerState::read_from(&s.players[0]).unwrap();
        if arsenal {
            for powerup in PW_QUAD..=PW_FLIGHT {
                assert!(
                    frames.iter().any(|s| ps(s).powerups[powerup as usize] > 0),
                    "{map} missing powerup {powerup}"
                );
            }
            assert!(frames.iter().any(|s| ps(s).pm_type == PM_DEAD));
            assert!(frames.iter().any(|s| ps(s).persistant[PERS_SPAWN_COUNT] >= 2));
        }
        if mode == "4" {
            assert!(frames.iter().any(|s| ps(s).persistant[PERS_CAPTURES] > 0));
        }
        if mode == "1" {
            assert!(frames.iter().any(|s| ps(s).pm_type == PM_INTERMISSION));
        }
        if let Some(model) = match map {
            "q3dm7" => Some(5),
            "q3dm2" | "train_route_test" => Some(1),
            "q3dm19" => Some(7),
            _ => None,
        } {
            let slot = frames[0]
                .entities
                .iter()
                .position(|v| {
                    let s = q3_shared::state::EntityState::read_from(v).unwrap();
                    s.e_type == ET_MOVER && s.modelindex == model
                })
                .unwrap();
            if map == "q3dm19" {
                assert!(
                    frames.iter().any(|s| ps(s).ground_entity_num == slot as i32),
                    "ride the platform"
                );
            } else {
                assert!(
                    frames.iter().any(|s| s.entities[slot] != frames[0].entities[slot]),
                    "{map} mover never moved"
                );
            }
        }
        Ok(frames)
    })
}

fn first<T: PartialEq>(a: &[T], b: &[T]) -> Option<usize> {
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .or_else(|| (a.len() != b.len()).then_some(a.len().min(b.len())))
}

fn differences(a: &[Sample], b: &[Sample]) -> Vec<String> {
    assert_eq!(a.len(), b.len());
    let mut diff: [Option<String>; 7] = Default::default();
    for (frame, (x, y)) in a.iter().zip(b).enumerate() {
        for (i, (aa, bb)) in [(&x.entities, &y.entities), (&x.players, &y.players)]
            .into_iter()
            .enumerate()
        {
            if diff[i].is_none() {
                if let Some(slot) = first(aa, bb) {
                    let word = aa
                        .get(slot)
                        .zip(bb.get(slot))
                        .and_then(|(u, v)| first(u, v).map(|p| p / 4));
                    let value = |states: &Vec<Vec<u8>>| {
                        word.map(|w| i32::from_ne_bytes(states[slot][w * 4..w * 4 + 4].try_into().unwrap()))
                    };
                    diff[i] = Some(format!(
                        "f{frame} slot{slot} word{word:?} {:?}/{:?}",
                        value(aa),
                        value(bb)
                    ));
                }
            }
        }
        if diff[5].is_none()
            && let Some(slot) = first(&x.snapshots, &y.snapshots)
        {
            diff[5] = Some(format!("f{frame} slot{slot}"));
        }
        if diff[6].is_none() && x.bot_cmd != y.bot_cmd {
            diff[6] = Some(format!(
                "f{frame} {:?}/{:?}",
                UserCmd::read_from(&x.bot_cmd),
                UserCmd::read_from(&y.bot_cmd)
            ));
        }
        if diff[2].is_none() {
            if let Some(n) = first(&x.config, &y.config) {
                diff[2] = Some(format!("f{frame} cs{n} {:?}/{:?}", x.config[n], y.config[n]));
            }
        }
        if diff[3].is_none() && x.commands != y.commands {
            let n = first(&x.commands, &y.commands).unwrap();
            let k = first(&x.commands[n], &y.commands[n]).unwrap();
            diff[3] = Some(format!(
                "f{frame} client{n} {:?}/{:?}",
                x.commands[n].get(k),
                y.commands[n].get(k)
            ));
        }
        if diff[4].is_none() {
            if let Some(n) = first(&x.log, &y.log) {
                let excerpt = |log: &[u8]| String::from_utf8_lossy(&log[n..log.len().min(n + 80)]).into_owned();
                diff[4] = Some(format!("f{frame} byte{n} {:?}/{:?}", excerpt(&x.log), excerpt(&y.log)));
            }
        }
    }
    diff.into_iter().map(|d| d.unwrap_or_else(|| "equal".into())).collect()
}

// Pin the measured differences over the whole run, including frames after
// the first mismatch. Equal bytes never enter the digest. A new difference
// or a resolved one requires reviewing the scenario against retail again.
fn delta_digest(retail: &[Sample], native: &[Sample]) -> String {
    fn rows<T: AsRef<[u8]>>(buf: &mut Vec<u8>, a: &[T], b: &[T]) {
        for slot in 0..a.len().max(b.len()) {
            let lhs = a.get(slot).map(AsRef::as_ref);
            let rhs = b.get(slot).map(AsRef::as_ref);
            if lhs == rhs {
                continue;
            }
            buf.extend((slot as u32).to_le_bytes());
            for row in [lhs, rhs] {
                buf.extend(row.map_or(u32::MAX, |v| v.len() as u32).to_le_bytes());
            }
            let (lhs, rhs) = (lhs.unwrap_or_default(), rhs.unwrap_or_default());
            for pos in 0..lhs.len().max(rhs.len()) {
                if lhs.get(pos) != rhs.get(pos) {
                    buf.extend((pos as u32).to_le_bytes());
                    buf.push(lhs.get(pos).copied().unwrap_or(0));
                    buf.push(rhs.get(pos).copied().unwrap_or(0));
                }
            }
            buf.extend(u32::MAX.to_le_bytes());
        }
        buf.extend(u32::MAX.to_le_bytes());
    }
    assert_eq!(retail.len(), native.len());
    let mut trace = Vec::new();
    let mut frame = Vec::new();
    for (x, y) in retail.iter().zip(native) {
        frame.clear();
        rows(&mut frame, &x.entities, &y.entities);
        rows(&mut frame, &x.players, &y.players);
        rows(&mut frame, &x.config, &y.config);
        assert_eq!(x.commands.len(), y.commands.len());
        for (u, v) in x.commands.iter().zip(&y.commands) {
            rows(&mut frame, u, v);
        }
        rows(&mut frame, &[&x.log], &[&y.log]);
        rows(&mut frame, &x.snapshots, &y.snapshots);
        rows(&mut frame, &[&x.bot_cmd], &[&y.bot_cmd]);
        trace.extend(q3_common::md4::md4(&frame));
    }
    q3_common::md4::md4(&trace).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn retail_game_parity() -> Q3Result<()> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").is_file() {
        eprintln!("retail_game_parity skipped: missing {}/baseq3/pak0.pk3", base.display());
        return Ok(());
    }
    let root = std::env::temp_dir().join(format!(
        "q3-parity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for (map, mode, bots, retail, expected) in [
        ("q3dm17", "0", false, false, "8e86f6716bb7405b7701a05b7d815578"),
        ("q3dm6", "0", false, false, "56a146d5ebf959210556001fd9c7de2c"),
        ("q3dm7", "0", false, false, "c5045bdfc1b09beac6c7ac646519b5b7"),
        ("q3dm2", "0", false, false, "4b527a6f3fede8679f5a22f20a776ab2"),
        ("q3dm19", "0", false, false, "d87e2b71655f8d3c99b32cd4b9a25927"),
        ("train_route_test", "0", false, false, "b2bff6f1f105274780c0831922d543dd"),
        ("q3ctf1", "4", false, false, "5dfffc9ee7559d9d8a4c1b559bba04ae"),
        ("q3tourney3", "1", false, false, "52f0c4c2cb3ed9a63771e0654c107f16"),
        ("q3dm17", "0", true, false, "cc59d69ccadfbbc785ff7ee28ea90bba"),
        ("q3dm17", "0", true, true, "500e1da5454884761a66bb4693080da3"),
    ] {
        let home = root.join(format!("{map}-{bots}-{retail}"));
        let a = replay(&base, map, mode, bots, retail, "2", &home.join("qvm"))?;
        let control = replay(&base, map, mode, bots, retail, "2", &home.join("control"))?;
        let repeat = differences(&a, &control);
        assert!(repeat.iter().all(|d| d == "equal"), "{map} QVM control {repeat:?}");
        drop(control);
        let b = replay(&base, map, mode, bots, retail, "0", &home.join("native"))?;
        let control = replay(&base, map, mode, bots, retail, "0", &home.join("native-control"))?;
        let repeat = differences(&b, &control);
        assert!(repeat.iter().all(|d| d == "equal"), "{map} native control {repeat:?}");
        drop(control);
        if std::env::var_os("Q3_GAME_PARITY_FIELDS").is_some() {
            let mut seen = std::collections::BTreeSet::new();
            for (f, (x, y)) in a.iter().zip(&b).enumerate() {
                for (n, (u, v)) in x.entities.iter().zip(&y.entities).enumerate() {
                    let t = i32::from_ne_bytes(u[4..8].try_into().unwrap());
                    let nt = i32::from_ne_bytes(v[4..8].try_into().unwrap());
                    for (w, (l, r)) in u.chunks_exact(4).zip(v.chunks_exact(4)).enumerate() {
                        if l != r && seen.insert((t, nt, w)) {
                            eprintln!(
                                "FIELD {map} f{f} ent{n} type{t}/{nt} w{w} {} {}",
                                i32::from_ne_bytes(l.try_into().unwrap()),
                                i32::from_ne_bytes(r.try_into().unwrap())
                            );
                        }
                    }
                }
            }
        }
        let digest = delta_digest(&a, &b);
        let streams = [
            "entityState",
            "playerState",
            "configstrings",
            "commands",
            "games.log",
            "snapshots",
            "bot usercmd",
        ];
        eprintln!("PARITY {map} bots={bots} retail={retail}");
        for (stream, difference) in streams.iter().zip(differences(&a, &b)) {
            eprintln!("  {stream}: {difference}");
        }
        assert_eq!(digest, expected, "changed retail delta on {map} bots={bots} retail={retail}");
    }
    std::fs::remove_dir_all(root).unwrap();
    Ok(())
}
