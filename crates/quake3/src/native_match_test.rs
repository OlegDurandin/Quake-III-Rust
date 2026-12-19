//! Exercise each native game module against its retail QVM counterpart.
use super::*;

#[test]
fn q3dm17_ffa_with_retail_client() -> Q3Result<()> {
    run_match(false, false, false)
}

#[test]
fn q3dm17_ffa_with_native_client() -> Q3Result<()> {
    run_match(true, false, false)
}

#[test]
fn q3ctf1_capture_with_retail_client() -> Q3Result<()> {
    run_match(false, true, false)
}

#[test]
fn q3ctf1_capture_with_native_client() -> Q3Result<()> {
    run_match(true, true, false)
}

#[test]
fn native_player_recovers_from_dropped_packets() -> Q3Result<()> {
    run_match(true, false, true)
}

#[test]
fn pure_loopback_accepts_native_and_qvm_modules() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return Ok(());
    }
    for game in ["0", "2"] {
        for (cgame, ui) in [("2", "2"), ("0", "0"), ("0", "2"), ("2", "0")] {
            let home = std::env::temp_dir().join(format!("q3-pure-{game}-{cgame}-{ui}-{}", std::process::id()));
            std::fs::create_dir_all(&home).unwrap();
            let mut engine = configured_engine(&base, &home, [game, cgame, ui], false, true,
                Box::new(q3_client::sound::NullSound::default()))?;
            engine.execute_string("map q3dm17")?;
            assert_eq!(engine.sv.game_is_native(), game == "0");
            for _ in 0..200 {
                engine.com.frame_time += 50;
                engine.event_loop()?;
                engine.cbuf_execute();
                engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
                let cl = engine.cl.as_mut().unwrap();
                cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
                if cl.cls.state == ConnState::Active && engine.sv.clients[0].pure_authentic == 1 {
                    break;
                }
            }
            let cl = engine.cl.as_ref().unwrap();
            assert_eq!(cl.cgvm.as_ref().unwrap().is_native(), cgame == "0");
            assert_eq!(cl.uivm.as_ref().unwrap().is_native(), ui == "0");
            assert!(engine.sv.clients[0].got_cp);
            assert_eq!(engine.sv.clients[0].pure_authentic, 1);
            assert_eq!(cl.cls.state, ConnState::Active);
            drop(engine);
            std::fs::remove_dir_all(home).unwrap();
        }
    }
    Ok(())
}

#[test]
fn udp_pure_server_selects_retail_modules() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return Ok(());
    }
    for (game, pure) in [("0", true), ("2", true), ("0", false)] {
        let home = std::env::temp_dir().join(format!("q3-udp-pure-{game}-{pure}-{}", std::process::id()));
        let make_engine = |role: &str| -> Q3Result<Engine> {
            let path = home.join(role);
            std::fs::create_dir_all(&path).unwrap();
            let mut engine = configured_engine(
                &base, &path, [game, "0", "0"], false, pure,
                Box::new(q3_client::sound::NullSound::default()),
            )?;
            engine.com.cvars.set("net_ip", "127.0.0.1");
            engine.com.cvars.set("net_port", "0");
            engine.com.net.open_ip(&mut engine.com.cvars)?;
            Ok(engine)
        };
        let mut client = make_engine("client")?;
        let mut server = make_engine("server")?;
        server.cl = None;
        server.dedicated = true;
        server.com.cvars.set("dedicated", "1");
        server.com.cvars.set("sv_master1", "");
        server.execute_string("map q3dm17")?;
        assert_eq!(server.sv.game_is_native(), game == "0");
        if pure {
            let downloads = server.com.cvars.variable_string("sv_referencedPakNames");
            assert!(downloads.split_whitespace().any(|name| name == "baseq3/pak8"));
        }
        let port = server.com.cvars.variable_integer("net_port");
        client.com.cvars.set("cl_motd", "0");
        client.execute_string(&format!("connect 127.0.0.1:{port}"))?;
        for _ in 0..600 {
            server.com.frame_time += 50;
            client.com.frame_time += 50;
            server.event_loop()?;
            server.cbuf_execute();
            server.sv.with_ctx(&mut server.com, |ctx| ctx.frame(50))?;
            client.event_loop()?;
            client.cbuf_execute();
            let cl = client.cl.as_mut().unwrap();
            cl.with_ctx(&mut client.com, |ctx| ctx.frame(50))?;
            if cl.cls.state == ConnState::Active && (!pure || server.sv.clients[0].pure_authentic == 1) {
                break;
            }
        }
        let cl = client.cl.as_ref().unwrap();
        assert_eq!(cl.cls.state, ConnState::Active);
        assert_eq!(cl.cgvm.as_ref().unwrap().is_native(), !pure);
        assert_eq!(cl.uivm.as_ref().unwrap().is_native(), !pure);
        assert!(!server.sv.clients[0].netchan.remote_address.is_local());
        if pure {
            assert!(server.sv.clients[0].got_cp);
            assert_eq!(server.sv.clients[0].pure_authentic, 1);
        }
        client.client_drop();
        let cl = client.cl.as_ref().unwrap();
        assert_eq!(cl.cls.state, ConnState::Disconnected);
        assert!(cl.uivm.as_ref().unwrap().is_native());
        drop((server, client));
        std::fs::remove_dir_all(home).unwrap();
    }
    Ok(())
}

#[test]
fn mod_pk3_overrides_all_three_builtins() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    let pak = base.join("baseq3/pak8.pk3");
    if !pak.exists() {
        return Ok(());
    }
    let home = std::env::temp_dir().join(format!("q3-mod-pak-{}", std::process::id()));
    std::fs::create_dir_all(home.join("testmod")).unwrap();
    std::fs::copy(pak, home.join("testmod/mod.pk3")).unwrap();
    let mut engine = configured_engine(
        &base, &home, ["0"; 3], false, false,
        Box::new(q3_client::sound::NullSound::default()),
    )?;
    engine.com.cvars.set("fs_game", "testmod");
    engine.com.fs.restart(&mut engine.com.cvars, 0)?;
    engine.execute_string("map q3dm17")?;
    assert!(!engine.sv.game_is_native());
    for _ in 0..200 {
        engine.com.frame_time += 50;
        engine.event_loop()?;
        engine.cbuf_execute();
        engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        let cl = engine.cl.as_mut().unwrap();
        cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        if cl.cls.state == ConnState::Active {
            break;
        }
    }
    let cl = engine.cl.as_ref().unwrap();
    assert_eq!(cl.cls.state, ConnState::Active);
    assert!(!cl.uivm.as_ref().unwrap().is_native());
    assert!(!cl.cgvm.as_ref().unwrap().is_native());
    drop(engine);
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}

fn run_match(native_client: bool, ctf: bool, drop_packets: bool) -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return Ok(());
    }
    let home = std::env::temp_dir().join(format!(
        "q3-native-match-{native_client}-{ctf}-{drop_packets}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let mut engine = test_engine(&base, &home, native_client, ctf)?;
    engine.execute_string(if ctf { "devmap q3ctf1" } else { "map q3dm17" })?;
    assert_eq!(engine.sv.game_is_native(), !native_client);
    let mut played = false;
    let mut finished = false;
    let mut active_frames = 0;
    let mut spawn = None;
    let mut moved_and_fired = false;
    let mut selected_gauntlet = false;
    let mut ctf_frames = 0;
    let mut carried = false;
    let mut captured = false;
    let mut dropped_snapshots = 0;
    let mut dropped_commands = 0;
    for tick in 0..1400 {
        if drop_packets && played {
            // Lose consecutive snapshots during movement, then isolated packets on each direction.
            if (tick % 7 == 0 || (7..=10).contains(&active_frames))
                && engine.com.net.get_loop_packet(NetSrc::Client).is_some()
            {
                dropped_snapshots += 1;
            }
            if tick % 11 == 0 && engine.com.net.get_loop_packet(NetSrc::Server).is_some() {
                dropped_commands += 1;
            }
        }
        engine.com.frame_time += 50;
        engine.event_loop()?;
        engine.cbuf_execute();
        engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        let cl = engine.cl.as_mut().unwrap();
        cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        if cl.cls.state == ConnState::Active {
            assert_eq!(cl.cgvm.as_ref().unwrap().is_native(), native_client);
            played |= cl.cl.snap.ps.stats[0] > 0
                && cl.cl.snap.num_entities > 0
                && cl.cl.cgame_user_cmd_value == q3_bg::WP_MACHINEGUN;
            if ctf {
                ctf_frames += 1;
                carried |= cl.cl.snap.ps.powerups[q3_bg::PW_BLUEFLAG as usize] != 0;
                captured |= cl.cl.snap.ps.persistant[q3_bg::PERS_CAPTURES] > 0;
            }
            if native_client && played {
                let ps = &cl.cl.snap.ps;
                let origin = spawn.get_or_insert(ps.origin);
                moved_and_fired |= (ps.origin - *origin).length() > 5.0 && ps.ammo[q3_bg::WP_MACHINEGUN as usize] < 100;
                selected_gauntlet |= ps.weapon == q3_bg::WP_GAUNTLET;
                active_frames += 1;
            }
            if cl.cl.snap.ps.pm_type == q3_bg::PM_INTERMISSION {
                finished = true;
                break;
            }
        }
        if ctf {
            match ctf_frames {
                2 => engine.execute_string("cmd team red")?,
                45 => engine.execute_string("cmd setviewpos 736 1240 184 90")?,
                80 => engine.execute_string("cmd setviewpos 736 -2528 184 90")?,
                95 => engine.execute_string("+scores")?,
                120 => engine.execute_string("-scores")?,
                _ => {}
            }
        } else if native_client {
            match active_frames {
                5 => {
                    engine.execute_string("+forward")?;
                    engine.execute_string("+attack")?;
                }
                15 => {
                    engine.execute_string("-forward")?;
                    engine.execute_string("-attack")?;
                    engine.execute_string("weapon 1")?;
                }
                _ => {}
            }
        }
    }
    if drop_packets {
        assert!(dropped_snapshots > 10 && dropped_commands > 10);
    }
    if ctf {
        assert!(carried, "client received the opposing flag");
        assert!(captured, "server credited a capture");
    } else if native_client {
        assert!(moved_and_fired, "QVM server acknowledged movement and machinegun fire");
        assert!(selected_gauntlet, "native weapon selection reached the QVM server");
    }
    assert!(
        played,
        "cgame processed a playable snapshot and selected the starting weapon"
    );
    assert!(finished, "cgame received intermission after timelimit");
    drop(engine);
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}

fn test_engine(base: &std::path::Path, home: &std::path::Path, native_client: bool, ctf: bool) -> Q3Result<Engine> {
    engine_with_sound(
        base,
        home,
        native_client,
        ctf,
        Box::new(q3_client::sound::NullSound::default()),
    )
}

fn engine_with_sound(
    base: &std::path::Path,
    home: &std::path::Path,
    native_client: bool,
    ctf: bool,
    sound: Box<dyn SoundSystem>,
) -> Q3Result<Engine> {
    let modes = if native_client { ["2", "0", "2"] } else { ["0", "2", "2"] };
    configured_engine(base, home, modes, ctf, false, sound)
}

pub(super) fn configured_engine(
    base: &std::path::Path,
    home: &std::path::Path,
    [game, cgame, ui]: [&str; 3],
    ctf: bool,
    pure: bool,
    sound: Box<dyn SoundSystem>,
) -> Q3Result<Engine> {
    let mut cvars = Cvars::new();
    for (name, value) in [
        // Keep spawn choices and bot decisions independent of wall-clock test scheduling.
        ("test_gameInitSeed", "1"),
        ("vm_game", game),
        ("vm_cgame", cgame),
        ("vm_ui", ui),
        ("sv_pure", if pure { "1" } else { "0" }),
        ("g_gametype", if ctf { "4" } else { "0" }),
        ("timelimit", "1"),
        ("g_doWarmup", "0"),
        ("sv_maxclients", "2"),
        ("g_log", ""),
        ("timescale", "1"),
        ("sv_paused", "0"),
        ("cl_paused", "0"),
    ] {
        cvars.set(name, value);
    }
    let fs = FileSystem::new(
        &mut cvars,
        &FsConfig {
            base_path: base.to_string_lossy().into_owned(),
            home_path: home.to_string_lossy().into_owned(),
        },
    )?;
    let mut com = Common::new(cvars, fs);
    let mut sv = Server::new(&mut com);
    sv.register_baseq3_game();
    sv.with_ctx(&mut com, |ctx| ctx.add_operator_commands());
    let mut cl = Client::new(Box::new(q3_client::refapi::NullRenderer::default()), sound);
    cl.register_native_cgame(|| Box::new(q3_cgame::Cg::new()));
    cl.register_native_ui(|| Box::new(q3_ui::Ui::new()));
    cl.with_ctx(&mut com, |ctx| ctx.init().and_then(|_| ctx.start_hunk_users()))?;
    Ok(Engine {
        com,
        sv,
        cl: Some(cl),
        last_time: 0,
        quit: false,
        console: mpsc::channel().1,
        dedicated: false,
        print_buf: Default::default(),
        platform: None,
    })
}
#[test]
fn retail_four_demo_on_both_clients() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return Ok(());
    }
    let mut reference = Vec::new();
    let mut reference_audio = Vec::new();
    let mut reference_poses: Vec<(i32, ListenerPose)> = Vec::new();
    for native in [false, true] {
        let home = std::env::temp_dir().join(format!("q3-four-{native}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let mut engine = test_engine(&base, &home, native, false)?;
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let listener = std::rc::Rc::new(std::cell::Cell::new(None));
        let mut poses = Vec::new();
        engine.cl.as_mut().unwrap().snd = Box::new(DemoSound {
            paths: Vec::new(),
            events: events.clone(),
            listener: listener.clone(),
        });
        let mut audio = Vec::new();
        engine.com.cvars.set("timedemo", "1");
        engine.execute_string("demo four.dm_68")?;
        let mut frames = Vec::new();
        for _ in 0..10000 {
            engine.com.frame_time += 50;
            let cl = engine.cl.as_mut().unwrap();
            cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
            if !cl.clc.demoplaying {
                break;
            }
            if cl.cls.state == ConnState::Active {
                assert_eq!(cl.cgvm.as_ref().unwrap().is_native(), native);
                if let Some(pose) = listener.take() {
                    poses.push((cl.cl.server_time, pose));
                }
                audio.extend(events.borrow_mut().drain(..).map(|event| (cl.cl.server_time, event)));
                frames.push((cl.cl.server_time, cl.cl.snap.message_num, cl.cl.snap.num_entities));
            }
        }
        assert!(!engine.cl.as_ref().unwrap().clc.demoplaying);
        assert!(frames.len() > 500, "only {} active frames", frames.len());
        if let Some(dir) = std::env::var_os("Q3_DEMO_TRACE_DIR") {
            std::fs::create_dir_all(&dir).unwrap();
            let pose_path = std::path::Path::new(&dir).join(if native { "native-pose.tsv" } else { "retail-pose.tsv" });
            let mut out = std::io::BufWriter::new(std::fs::File::create(pose_path).unwrap());
            for (time, (origin, axis)) in &poses {
                write!(out, "{time}").unwrap();
                for v in std::iter::once(origin).chain(axis.iter()) {
                    for x in v.0 {
                        write!(out, "\t{x}").unwrap();
                    }
                }
                writeln!(out).unwrap();
            }
            let path = std::path::Path::new(&dir).join(if native { "native-audio.tsv" } else { "retail-audio.tsv" });
            let mut file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
            for (time, (kind, owner, channel, path)) in &audio {
                writeln!(file, "{time}\t{kind}\t{owner}\t{channel}\t{path}").unwrap();
            }
        }
        if native {
            assert_eq!(frames, reference);
            let deterministic = |events: &[(i32, SoundEvent)]| {
                let mut selected: Vec<_> = events
                    .iter()
                    .filter_map(|(time, (kind, owner, channel, path))| {
                        // The probability of a tracer and the frame of a fragment bounce depend on the effects RNG.
                        if path == "sound/weapons/machinegun/buletby1.wav" || path.starts_with("sound/player/gibimp") {
                            return None;
                        }
                        let mut sample = path.clone();
                        if path.starts_with("sound/player/footsteps/")
                            || path.starts_with("sound/weapons/machinegun/machgf")
                            || path.starts_with("sound/weapons/machinegun/ric")
                        {
                            sample.retain(|c| !c.is_ascii_digit());
                        }
                        Some((*time, *kind, *owner, *channel, sample))
                    })
                    .collect();
                selected.sort();
                selected
            };
            let expected = deterministic(&reference_audio);
            assert!(expected.len() > 1000);
            assert_eq!(deterministic(&audio), expected);
            assert_eq!(poses.len(), reference_poses.len());
            assert!(poses.len() > 1200);
            for ((time, (origin, axes)), (expected_time, (expected_origin, expected_axes))) in
                poses.iter().zip(&reference_poses)
            {
                assert_eq!(time, expected_time);
                assert!(
                    (*origin - *expected_origin).length() < 0.001,
                    "listener position at {time}"
                );
                for (axis, expected) in axes.iter().zip(expected_axes.iter()) {
                    assert!((*axis - *expected).length() < 0.00001, "listener orientation at {time}");
                }
            }
        } else {
            reference = frames;
            reference_audio = audio;
            reference_poses = poses;
        }
        drop(engine);
        std::fs::remove_dir_all(home).unwrap();
    }
    Ok(())
}

#[test]
fn native_client_enters_retail_maps() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return Ok(());
    }
    let home = std::env::temp_dir().join(format!("q3-map-rotation-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut engine = test_engine(&base, &home, true, false)?;
    let rotation = (0..=19)
        .map(|i| (format!("q3dm{i}"), if i == 7 { 3 } else { 0 }))
        .chain((1..=6).map(|i| (format!("q3tourney{i}"), 1)))
        .chain((1..=4).map(|i| (format!("q3ctf{i}"), 4)));
    for (map, mode) in rotation {
        engine.com.cvars.set("g_gametype", &mode.to_string());
        engine.execute_string(&format!("map {map}"))?;
        let mut frames = 0;
        for _ in 0..200 {
            engine.com.frame_time += 50;
            engine.event_loop()?;
            engine.cbuf_execute();
            engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
            let cl = engine.cl.as_mut().unwrap();
            cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
            if cl.cls.state == ConnState::Active && cl.cl.snap.valid && cl.cl.snap.num_entities > 0 {
                assert!(cl.cgvm.as_ref().unwrap().is_native());
                frames += 1;
                if frames == 5 {
                    break;
                }
            }
        }
        assert_eq!(frames, 5, "native client did not enter {map}");
        assert_eq!(engine.com.cvars.variable_string("mapname"), map);
    }
    drop(engine);
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}

use q3_client::sound::SoundSystem;
use q3_shared::math::Vec3;
use std::io::Write;
type ListenerPose = (Vec3, [Vec3; 3]);
type SoundEvent = (&'static str, i32, i32, String);
struct DemoSound {
    listener: std::rc::Rc<std::cell::Cell<Option<ListenerPose>>>,
    paths: Vec<String>,
    events: std::rc::Rc<std::cell::RefCell<Vec<SoundEvent>>>,
}
impl DemoSound {
    fn record(&self, kind: &'static str, owner: i32, channel: i32, handle: i32) {
        if let Some(path) = self.paths.get(handle.wrapping_sub(1) as usize) {
            self.events.borrow_mut().push((kind, owner, channel, path.clone()));
        }
    }
}
impl SoundSystem for DemoSound {
    fn start_sound(&mut self, _: &mut Common, _: Option<Vec3>, owner: i32, channel: i32, handle: i32) -> Q3Result<()> {
        self.record("start", owner, channel, handle);
        Ok(())
    }
    fn start_local_sound(&mut self, _: &mut Common, handle: i32, channel: i32) -> Q3Result<()> {
        self.record("local", -1, channel, handle);
        Ok(())
    }
    fn start_background_track(&mut self, _: &mut Common, _: &str, _: &str) {}
    fn stop_background_track(&mut self) {}
    fn raw_samples(&mut self, _: i32, _: i32, _: i32, _: i32, _: &[u8], _: f32) {}
    fn stop_all_sounds(&mut self) {}
    fn clear_looping_sounds(&mut self, _: bool) {}
    fn add_looping_sound(&mut self, _: &mut Common, owner: i32, _: Vec3, _: Vec3, handle: i32, _: i32) -> Q3Result<()> {
        self.record("loop", owner, 0, handle);
        Ok(())
    }
    fn add_real_looping_sound(&mut self, _: &mut Common, owner: i32, _: Vec3, _: Vec3, handle: i32) -> Q3Result<()> {
        self.record("ambient", owner, 0, handle);
        Ok(())
    }
    fn stop_looping_sound(&mut self, _: i32) {}
    fn respatialize(&mut self, _: i32, origin: Vec3, axis: [Vec3; 3], _: i32) {
        self.listener.set(Some((origin, axis)));
    }
    fn update_entity_position(&mut self, _: i32, _: Vec3) -> Q3Result<()> {
        Ok(())
    }
    fn update(&mut self) {}
    fn disable_sounds(&mut self) {}
    fn begin_registration(&mut self, _: &mut Common) -> Q3Result<()> {
        Ok(())
    }
    fn register_sound(&mut self, com: &mut Common, path: &str, _: bool) -> Q3Result<i32> {
        if !com.fs.file_exists(path) {
            return Ok(0);
        }
        self.paths.push(path.to_ascii_lowercase());
        Ok(self.paths.len() as i32)
    }
    fn clear_sound_buffer(&mut self) {}
    fn shutdown(&mut self, _: &mut Common) {}
}

/// Advance playback in lockstep with the timedemo. A device frame contains one stereo pair.
struct CaptureDevice(std::rc::Rc<std::cell::RefCell<CaptureRing>>);
struct CaptureRing {
    bytes: Vec<u8>,
    milliseconds: i32,
}
impl CaptureRing {
    const RATE: i32 = 22050;
    const SAMPLES: i32 = 32768;

    fn frames_played(&self) -> usize {
        (i64::from(self.milliseconds) * i64::from(Self::RATE) / 1000) as usize
    }

    fn advance(&mut self, pcm: &mut Vec<u8>) {
        let start = self.frames_played();
        self.milliseconds += 50;
        for frame in start..self.frames_played() {
            let at = frame * 4 % self.bytes.len();
            pcm.extend_from_slice(&self.bytes[at..at + 4]);
        }
    }
}
impl q3_sound::SoundDevice for CaptureDevice {
    fn init(&mut self, _: i32) -> Option<q3_sound::DmaInfo> {
        self.0.borrow_mut().bytes.resize(CaptureRing::SAMPLES as usize * 2, 0);
        Some(q3_sound::DmaInfo {
            channels: 2,
            samples: CaptureRing::SAMPLES,
            submission_chunk: 1,
            samplebits: 16,
            speed: CaptureRing::RATE,
        })
    }
    fn mixer_milliseconds(&self) -> Option<i32> {
        Some(self.0.borrow().milliseconds)
    }
    fn get_dma_pos(&mut self) -> i32 {
        (self.0.borrow().frames_played() * 2 % CaptureRing::SAMPLES as usize) as i32
    }
    fn paint(&mut self, paint: &mut dyn FnMut(&mut [u8])) {
        paint(&mut self.0.borrow_mut().bytes)
    }
    fn shutdown(&mut self) {}
}

#[test]
fn retail_four_stereo_mix() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return Ok(());
    }
    let mut reference = Vec::new();
    for mode in ["retail", "control", "native"] {
        let home = std::env::temp_dir().join(format!("q3-four-audio-{mode}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let ring = std::rc::Rc::new(std::cell::RefCell::new(CaptureRing {
            bytes: Vec::new(),
            milliseconds: 0,
        }));
        let snd = q3_sound::Sound::new(Box::new(CaptureDevice(ring.clone())));
        let mut engine = engine_with_sound(&base, &home, mode == "native", false, Box::new(snd))?;
        engine.com.cvars.set("timedemo", "1");
        engine.execute_string("demo four.dm_68")?;
        let mut pcm = Vec::new();
        for _ in 0..10000 {
            ring.borrow_mut().advance(&mut pcm);
            engine.com.frame_time += 50;
            let cl = engine.cl.as_mut().unwrap();
            cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
            if !cl.clc.demoplaying {
                break;
            }
        }
        assert!(!engine.cl.as_ref().unwrap().clc.demoplaying);
        assert!(pcm.len() > CaptureRing::RATE as usize * 4 * 60 && pcm.iter().any(|&b| b != 0));
        if let Some(dir) = std::env::var_os("Q3_DEMO_TRACE_DIR") {
            std::fs::create_dir_all(&dir).unwrap();
            write_stereo_wav(&std::path::Path::new(&dir).join(format!("{mode}.wav")), &pcm).unwrap();
        }
        match mode {
            "retail" => reference = pcm,
            "control" => assert!(pcm == reference, "two QVM runs produced different PCM"),
            _ => assert_eq!(pcm.len(), reference.len()),
        }
        drop(engine);
        std::fs::remove_dir_all(home).unwrap();
    }
    Ok(())
}

fn write_stereo_wav(path: &std::path::Path, pcm: &[u8]) -> std::io::Result<()> {
    let len = pcm.len() as u32;
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let rate = CaptureRing::RATE as u32;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + len).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&2u16.to_le_bytes())?;
    file.write_all(&rate.to_le_bytes())?;
    file.write_all(&(rate * 4).to_le_bytes())?;
    file.write_all(&4u16.to_le_bytes())?;
    file.write_all(&16u16.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&len.to_le_bytes())?;
    if cfg!(target_endian = "little") {
        file.write_all(pcm)?;
    } else {
        for sample in pcm.chunks_exact(2) {
            file.write_all(&[sample[1], sample[0]])?;
        }
    }
    file.flush()
}
#[test]
fn team_demos_on_both_clients() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return Ok(());
    }
    let home = std::env::temp_dir().join(format!("q3-team-demos-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    for (map, mode) in [("q3dm6", "3"), ("q3ctf2", "4")] {
        let mut engine = test_engine(&base, &home, false, false)?;
        engine.com.cvars.set("vm_game", "2");
        engine.com.cvars.set("g_gametype", mode);
        engine.com.cvars.set("cg_drawTeamOverlay", "1");
        engine.execute_string(&format!("devmap {map}"))?;
        let mut active = 0;
        let mut received_team_info = false;
        let mut weapons = std::collections::BTreeSet::new();
        for _ in 0..400 {
            engine.com.frame_time += 50;
            engine.event_loop()?;
            engine.cbuf_execute();
            engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
            let cl = engine.cl.as_mut().unwrap();
            cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
            if cl.cls.state != ConnState::Active {
                continue;
            }
            active += 1;
            weapons.insert(cl.cl.snap.ps.weapon);
            received_team_info |= cl.clc.server_commands.iter().any(|cmd| cmd.starts_with("tinfo 2 "));
            match active {
                2 => engine.execute_string("cmd team red")?,
                4 => engine.execute_string("addbot sarge 1 red")?,
                6 => engine.execute_string(&format!("record {map}"))?,
                9 => engine.execute_string("cmd god")?,
                10 => engine.execute_string("cmd give all")?,
                15 => engine.execute_string("cmd say_team ^2Cover the flag!")?,
                18 => engine.execute_string("+attack")?,
                35..=315 if active % 35 == 0 => engine.execute_string(&format!("weapon {}", active / 35))?,
                355 => engine.execute_string("-attack")?,
                366 => {
                    engine.execute_string("stoprecord")?;
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(active, 366);
        assert!((1..=9).all(|weapon| weapons.contains(&weapon)), "{map} {weapons:?}");
        assert!(received_team_info, "missing two-player team overlay on {map}");
        drop(engine);
        let recording = home.join(format!("baseq3/demos/{map}.dm_68"));
        assert!(std::fs::metadata(&recording).unwrap().len() > 1024);
        if let Some(dir) = std::env::var_os("Q3_DEMO_TRACE_DIR") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::copy(&recording, std::path::Path::new(&dir).join(format!("{map}.dm_68"))).unwrap();
        }
        let mut reference = Vec::new();
        let mut reference_wall_hits = Vec::new();
        let mut reference_poses: Vec<ListenerPose> = Vec::new();
        for native in [false, true] {
            let mut playback = test_engine(&base, &home, native, false)?;
            let listener = std::rc::Rc::new(std::cell::Cell::new(None));
            let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let mut wall_hits = Vec::new();
            playback.cl.as_mut().unwrap().snd = Box::new(DemoSound {
                paths: Vec::new(),
                events: events.clone(),
                listener: listener.clone(),
            });
            let mut poses = Vec::new();
            let mut third_person_offset = false;
            let mut orbit_turned = false;
            playback.com.cvars.set("timedemo", "1");
            playback.execute_string(&format!("demo {map}.dm_68"))?;
            let mut snapshots = Vec::new();
            for tick in 0..400 {
                if tick == 45 {
                    playback.com.cvars.set("cg_thirdPerson", "1");
                }
                if tick == 65 {
                    playback.com.cvars.set("cg_cameraOrbit", "5");
                }
                playback.com.frame_time += 50;
                let cl = playback.cl.as_mut().unwrap();
                cl.with_ctx(&mut playback.com, |ctx| ctx.frame(50))?;
                if !cl.clc.demoplaying {
                    break;
                }
                if cl.cls.state == ConnState::Active {
                    assert_eq!(cl.cgvm.as_ref().unwrap().is_native(), native);
                    if let Some(pose) = listener.take() {
                        let ps = &cl.cl.snap.ps;
                        let eye = ps.origin + Vec3([0., 0., ps.viewheight as f32]);
                        if (48..65).contains(&tick) {
                            third_person_offset |= (pose.0 - eye).length() > 10.;
                        }
                        if tick > 65 {
                            let forward = q3_shared::math::angles_to_axis(ps.viewangles)[0];
                            orbit_turned |= forward.dot(pose.1[0]) < 0.5;
                        }
                        poses.push(pose);
                    }
                    for (_, _, _, path) in events.borrow_mut().drain(..) {
                        if path.starts_with("sound/weapons/lightning/lg_hit") {
                            wall_hits.push(cl.cl.server_time);
                        }
                    }
                    snapshots.push((cl.cl.server_time, cl.cl.snap.message_num, cl.cl.snap.ps.weapon));
                }
            }
            assert!(!playback.cl.unwrap().clc.demoplaying);
            assert!(snapshots.len() > 175);
            assert!(
                third_person_offset && orbit_turned,
                "{map} third-person offset={third_person_offset} orbit turned={orbit_turned}"
            );
            if map == "q3dm6" {
                assert!(!wall_hits.is_empty(), "TDM recording must exercise lightning impacts");
            }
            if native {
                assert_eq!(wall_hits, reference_wall_hits, "{map} lightning wall impacts");
                assert_eq!(snapshots, reference, "{map}");
                assert!(poses.len() > 300);
                assert_eq!(poses.len(), reference_poses.len());
                for (j, ((org, axis), (ref_org, ref_axis))) in poses.iter().zip(&reference_poses).enumerate() {
                    assert!(
                        (*org - *ref_org).length() < 0.002,
                        "{map} frame {j} origin {org:?} expected {ref_org:?}"
                    );
                    for (a, b) in axis.iter().zip(ref_axis) {
                        assert!((*a - *b).length() < 0.0001, "{map} frame {j} orientation");
                    }
                }
            } else {
                reference_wall_hits = wall_hits;
                reference = snapshots;
                reference_poses = poses;
            }
        }
    }
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}

#[test]
fn retail_client_rotates_native_ffa_maps() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").is_file() {
        return Ok(());
    }
    let home = std::env::temp_dir().join(format!("q3-native-rotation-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut engine = test_engine(&base, &home, false, false)?;
    for name in COMMON_COMMANDS {
        engine.com.cmds.add(name, Some(CmdOwner::Common));
    }
    engine.execute_string("map q3dm6")?;
    engine.com.cvars.set("nextmap", "map q3dm7");
    let mut intermission = 0;
    let mut rotated = false;
    for _ in 0..1800 {
        engine.com.frame_time += 50;
        engine.event_loop()?;
        engine.cbuf_execute();
        engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        let cl = engine.cl.as_mut().unwrap();
        cl.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        if cl.cls.state != ConnState::Active || !cl.cl.snap.valid {
            continue;
        }
        assert!(engine.sv.game_is_native());
        assert!(!cl.cgvm.as_ref().unwrap().is_native());
        if cl.cl.snap.ps.pm_type == q3_bg::PM_INTERMISSION {
            intermission += 1;
            if intermission == 5 {
                engine.execute_string("+attack")?;
            }
            if intermission == 8 {
                engine.execute_string("-attack")?;
            }
        } else if engine.com.cvars.variable_string("mapname") == "q3dm7" && cl.cl.snap.ps.stats[q3_bg::STAT_HEALTH] > 0
        {
            rotated = true;
            break;
        }
    }
    assert!(
        intermission > 0 && rotated,
        "intermission frames {intermission}, rotated {rotated}"
    );
    drop(engine);
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}

#[test]
fn native_bots_play_ffa() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").is_file() {
        return Ok(());
    }
    let home = std::env::temp_dir().join(format!("q3-native-bots-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut engine = test_engine(&base, &home, false, false)?;
    engine.com.cvars.set("timelimit", "0");
    engine.com.cvars.set("fraglimit", "1");
    engine
        .sv
        .with_ctx(&mut engine.com, |ctx| ctx.spawn_server("q3tourney3", false))?;
    engine.execute_string("addbot Sarge 4")?;
    engine.execute_string("addbot Xaero 4")?;
    let spawn = engine.sv.native_player_state(0).unwrap().origin;
    let mut moved = false;
    let mut fired = false;
    let mut frag = false;
    for _ in 0..12000 {
        engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        let p = engine.sv.native_player_state(0).unwrap();
        moved |= (p.origin - spawn).length() > 32.;
        for ci in 0..2 {
            let ps = engine.sv.native_player_state(ci).unwrap();
            fired |= ps.events.contains(&q3_bg::EV_FIRE_WEAPON);
            frag |= ps.persistant[q3_bg::PERS_SCORE] > 0;
        }
        if moved && fired && frag && p.pm_type == q3_bg::PM_INTERMISSION {
            break;
        }
    }
    assert!(
        moved && fired && frag,
        "native bots moved={moved}, fired={fired}, frag={frag}"
    );
    assert_eq!(
        engine.sv.native_player_state(0).unwrap().pm_type,
        q3_bg::PM_INTERMISSION
    );
    drop(engine);
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}

#[test]
fn native_bot_runs_q3ctf1_flag_route() -> Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").is_file() {
        return Ok(());
    }
    let home = std::env::temp_dir().join(format!("q3-native-ctf-bot-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let mut engine = test_engine(&base, &home, false, true)?;
    engine.com.cvars.set("timelimit", "0");
    engine
        .sv
        .with_ctx(&mut engine.com, |ctx| ctx.spawn_server("q3ctf1", false))?;
    engine.execute_string("addbot Sarge 4 red")?;
    let mut carried = false;
    for _ in 0..6000 {
        engine.sv.with_ctx(&mut engine.com, |ctx| ctx.frame(50))?;
        let p = engine.sv.native_player_state(0).unwrap();
        carried |= p.powerups[q3_bg::PW_BLUEFLAG as usize] != 0;
        if p.persistant[q3_bg::PERS_CAPTURES] > 0 {
            break;
        }
    }
    let p = engine.sv.native_player_state(0).unwrap();
    assert!(
        carried && p.persistant[q3_bg::PERS_CAPTURES] > 0,
        "bot route, carried={carried}, origin={:?}",
        p.origin
    );
    drop(engine);
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}
