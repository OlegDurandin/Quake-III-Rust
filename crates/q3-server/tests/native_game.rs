//! The server running a native game module ([`q3_game::test_game::TestGame`])
//! and, for comparison, the retail QVM, on q3dm17.
//!
//! Needs the retail data in `../Quake-III-Arena/build/baseq3`; skips
//! silently without it.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use q3_common::common::Common;
use q3_common::cvar::Cvars;
use q3_common::fs::{FileSystem, FsConfig};
use q3_game::test_game::{MOVER_STEP, TestGame, TestGameStats};
use q3_server::{ClientState, PACKET_MASK, Server};

/// A dedicated server over the retail data, or `None` without it.
fn engine(vm_game: &str) -> Option<(Common, Server)> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").exists() {
        return None;
    }
    let base = base.canonicalize().ok()?.to_string_lossy().into_owned();
    let mut cvars = Cvars::new();
    for (k, v) in [
        ("dedicated", "1"),
        ("sv_pure", "0"),
        ("sv_maxclients", "4"),
        ("sv_master1", ""),
        ("vm_game", vm_game),
        ("bot_enable", "1"),
    ] {
        cvars.set(k, v);
    }
    let fs = FileSystem::new(&mut cvars, &FsConfig { base_path: base.clone(), home_path: base }).ok()?;
    let mut com = Common::new(cvars, fs);
    let sv = Server::new(&mut com);
    Some((com, sv))
}

/// Runs `n` server frames of 50 msec (`sv_fps 20`).
fn run_frames(com: &mut Common, sv: &mut Server, n: usize) {
    for _ in 0..n {
        sv.with_ctx(com, |ctx| ctx.frame(50)).expect("server frame");
    }
}

/// The entity numbers in client `ci`'s latest snapshot.
fn snapshot_entities(sv: &Server, ci: usize) -> Vec<i32> {
    let cl = &sv.clients[ci];
    let frame = &cl.frames[(cl.netchan.outgoing_sequence & PACKET_MASK) as usize];
    (0..frame.num_entities)
        .map(|k| sv.snapshot_entities[((frame.first_entity + k) % sv.num_snapshot_entities) as usize].number)
        .collect()
}

#[test]
fn native_game_runs_q3dm17() {
    let Some((mut com, mut sv)) = engine("0") else { return };
    let stats = Rc::new(RefCell::new(TestGameStats::default()));
    let s = stats.clone();
    sv.register_native_game(move || Box::new(TestGame::new(s.clone())));

    sv.with_ctx(&mut com, |ctx| ctx.spawn_server("q3dm17", false)).expect("spawn_server");
    assert!(sv.game_is_native());
    let (mover, start) = {
        let st = stats.borrow();
        assert_eq!(st.inits, 1);
        assert!(st.brush_models > 0, "inline models spawned from the entity string");
        // 3 settling frames + 1 after the clients in SV_SpawnServer
        assert_eq!(st.frames, 4);
        (st.mover.expect("mover"), st.mover_start)
    };
    let ent = *sv.native_entity(mover).unwrap();
    assert_eq!(ent.r.linked, 1, "mover linked");
    assert_eq!(ent.s.number, mover as i32);
    // a brush model linked through set_brush_model
    let bmodel = sv.native_entity(64).unwrap();
    assert_eq!(bmodel.r.bmodel, 1);
    assert_eq!(bmodel.r.linked, 1);

    // a bot client through the game's console command
    com.tokenize("addtestbot");
    assert!(sv.with_ctx(&mut com, |ctx| ctx.game_command()).unwrap());
    let bot = sv.clients.iter().position(|c| c.state == ClientState::Active).expect("bot client");
    assert_eq!(stats.borrow().connects, vec![bot]);
    assert_eq!(stats.borrow().begins, vec![bot]);
    assert_eq!(sv.native_entity(bot).unwrap().r.linked, 1);

    run_frames(&mut com, &mut sv, 10);
    let st = stats.borrow().clone();
    assert_eq!(st.frames, 14);
    // BOTAI_START_FRAME -> trap_BotUserCommand -> deferred ClientThink
    assert!(st.thinks >= 10, "thinks: {}", st.thinks);
    assert_eq!(sv.native_player_state(bot).unwrap().command_time, st.last_think_time);
    assert!(st.last_think_time > 0);

    // the mover moved and stayed linked
    let ent = *sv.native_entity(mover).unwrap();
    assert_eq!(ent.r.linked, 1);
    let moved = ent.r.current_origin[0] - start[0];
    assert!(moved > 0.0 && moved <= 14.0 * MOVER_STEP, "moved {moved}");

    // the bot's snapshot holds the mover (but not the bot itself)
    let ents = snapshot_entities(&sv, bot);
    assert!(ents.contains(&(mover as i32)), "snapshot entities {ents:?}");
    assert!(!ents.contains(&(bot as i32)));
    let snap_mover = sv.snapshot_entities.iter().rev().find(|e| e.number == mover as i32).unwrap();
    assert_eq!(snap_mover.pos.tr_base, ent.s.pos.tr_base);

    // trap_DropClient from outside the game, then a map change
    sv.with_ctx(&mut com, |ctx| ctx.spawn_server("q3dm17", true)).expect("respawn");
    let st = stats.borrow().clone();
    assert_eq!(st.shutdowns, 1);
    assert_eq!(st.inits, 2);
    assert_eq!(st.disconnects, vec![bot], "kill_bots drops the bot through ClientDisconnect");
    assert_eq!(sv.clients[bot].state, ClientState::Free);
}

/// The refactored system call path still runs the retail game and bots.
#[test]
fn qvm_game_runs_q3dm17_with_bot() {
    let Some((mut com, mut sv)) = engine("2") else { return };
    // registered, but vm_game 2 selects the QVM
    sv.register_native_game(|| Box::new(TestGame::default()));
    sv.with_ctx(&mut com, |ctx| ctx.spawn_server("q3dm17", false)).expect("spawn_server");
    assert!(!sv.game_is_native());
    assert!(sv.sv.game_data.num_entities > 64);

    com.tokenize("addbot sarge 1");
    assert!(sv.with_ctx(&mut com, |ctx| ctx.game_command()).unwrap());
    run_frames(&mut com, &mut sv, 40);
    let bot = sv.clients.iter().position(|c| c.state == ClientState::Active).expect("bot client");
    assert_eq!(sv.clients[bot].name, "Sarge");
    assert!(!snapshot_entities(&sv, bot).is_empty());
}
