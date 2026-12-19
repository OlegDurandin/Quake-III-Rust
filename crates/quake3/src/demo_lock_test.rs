//! The behaviour lock of demo recording and playback, on our own test
//! map `tm_arena` (q3-testmaps): no retail data.
//!
//! A local server and client (native game, cgame and ui, null renderer and
//! sound) play a scripted run while `record` writes a protocol 68 demo.
//! A new engine plays it back with `timedemo`; every snapshot it shows
//! must be one the client saw while recording, with the same player
//! state. The played-back snapshots go to a golden file,
//! so a change in the game, the snapshots or the demo format fails here.
use super::*;
use q3_client::ConnState;
use std::fmt::Write as _;

/// What a test compares of a snapshot.
fn snapshot_line(cl: &Client) -> (i32, String) {
    let s = &cl.cl.snap;
    let ps = &s.ps;
    (
        s.server_time,
        format!(
            "{} {:?} {:?} {:?} w{} h{} a{} {:?} ents{}",
            s.server_time,
            ps.origin.0,
            ps.velocity.0,
            ps.viewangles.0,
            ps.weapon,
            ps.stats[q3_bg::STAT_HEALTH],
            ps.ammo[ps.weapon.clamp(0, 15) as usize],
            ps.events,
            s.num_entities
        ),
    )
}

fn engine(base: &std::path::Path, home: &std::path::Path) -> Q3Result<Engine> {
    let mut e = native_match_test::configured_engine(
        base,
        home,
        ["0", "0", "0"],
        false,
        false,
        Box::new(q3_client::sound::NullSound::default()),
    )?;
    e.com.cvars.set("timelimit", "0");
    Ok(e)
}

#[test]
fn record_and_play_back_on_test_arena() -> Q3Result<()> {
    let map = q3_testmaps::compile("tm_arena", &q3_testmaps::maps::arena());
    let home = std::env::temp_dir().join(format!("q3-demo-lock-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();

    // record
    let mut seen = std::collections::BTreeMap::new();
    {
        let mut e = engine(&map.base_path, &home)?;
        e.execute_string("devmap tm_arena")?;
        let mut active = 0;
        let mut recording = false;
        for _ in 0..600 {
            e.com.frame_time += 50;
            e.event_loop()?;
            e.cbuf_execute();
            e.sv.with_ctx(&mut e.com, |ctx| ctx.frame(50))?;
            let cl = e.cl.as_mut().unwrap();
            cl.with_ctx(&mut e.com, |ctx| ctx.frame(50))?;
            if cl.cls.state != ConnState::Active {
                continue;
            }
            active += 1;
            if recording {
                let (t, line) = snapshot_line(cl);
                seen.insert(t, line);
            }
            match active {
                4 => e.execute_string("cmd give all")?,
                6 => {
                    e.execute_string("record lock")?;
                    recording = true;
                }
                10 => e.execute_string("+forward")?,
                30 => e.execute_string("+moveright")?,
                40 => e.execute_string("+moveup")?,
                44 => e.execute_string("-moveup")?,
                50 => e.execute_string("weapon 5")?,
                60 => e.execute_string("+attack")?,
                80 => e.execute_string("-attack")?,
                85 => e.execute_string("-moveright")?,
                90 => e.execute_string("weapon 7")?,
                100 => e.execute_string("+attack")?,
                110 => e.execute_string("-attack")?,
                120 => e.execute_string("-forward")?,
                140 => {
                    e.execute_string("stoprecord")?;
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(active, 140, "the client entered the game and ran the script");
    }
    let demo = home.join("baseq3/demos/lock.dm_68");
    let bytes = std::fs::read(&demo).expect("the demo was written");
    assert!(bytes.len() > 1024);

    // play back
    let mut played = Vec::new();
    {
        let mut e = engine(&map.base_path, &home)?;
        e.com.cvars.set("timedemo", "1");
        e.execute_string("demo lock.dm_68")?;
        for _ in 0..400 {
            e.com.frame_time += 50;
            let cl = e.cl.as_mut().unwrap();
            cl.with_ctx(&mut e.com, |ctx| ctx.frame(50))?;
            if !cl.clc.demoplaying {
                break;
            }
            if cl.cls.state == ConnState::Active {
                let (t, line) = snapshot_line(cl);
                if played.last().is_none_or(|(last, _)| *last != t) {
                    played.push((t, line));
                }
            }
        }
        assert!(!e.cl.as_ref().unwrap().clc.demoplaying, "playback reached the end");
    }

    assert!(played.len() > 100, "{} snapshots played back", played.len());
    for (t, line) in &played {
        let rec = seen.get(t).unwrap_or_else(|| panic!("snapshot {t} played back but never seen while recording"));
        assert_eq!(line, rec, "snapshot {t}");
    }
    // the script did what it says: moved, jumped, switched and fired
    let first = &played.first().unwrap().1;
    let last = &played.last().unwrap().1;
    assert_ne!(first, last);
    assert!(played.iter().any(|(_, l)| l.contains(" w5 ")) && played.iter().any(|(_, l)| l.contains(" w7 ")));

    let mut out = String::new();
    // Neither the bytes nor the length of the demo: the gamestate carries
    // sv.checksumFeed, which SV_SpawnServer seeds from the clock (as in the
    // C server), and its Huffman-coded size varies with it.
    let _ = writeln!(out, "# per snapshot: server time, origin, velocity, view angles, weapon, health, ammo, events, entities");
    for (_, line) in &played {
        out.push_str(line);
        out.push('\n');
    }
    q3_testmaps::golden(concat!(env!("CARGO_MANIFEST_DIR"), "/tests"), "demo_lock", &out);
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}
