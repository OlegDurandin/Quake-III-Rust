//! The behaviour lock of player movement (`PmoveSingle`, bg_pmove.c, and
//! `PM_SlideMove`/`PM_StepSlideMove`, bg_slidemove.c) on our own test map
//! `tm_move`.
//!
//! Each test drives Pmove with a fixed script of user commands and
//! compares the state after every frame with a golden file
//! (`tests/golden/move_*.txt`): any change to movement fails here. The
//! assertions next to it name the properties that make the game feel as
//! it does (run speed, jump height, step height, strafe jumping...), so a
//! failure says what broke. Rewrite a golden file only on purpose:
//! `Q3_BLESS=1 cargo test -p q3-testmaps`.

mod common;

use common::*;
use q3_bg::*;
use q3_testmaps::golden;
use q3_testmaps::maps::lane::*;

const STAND_Z: f32 = 24.125;

fn start(y: f64) -> [f64; 3] {
    [START_X, y, 40.0]
}

/// Running on flat ground reaches g_speed (320) and friction stops the
/// player when the keys are released. At 125, 60 and 333 fps.
#[test]
fn walk_and_stop() {
    let mut cm = clip_map("tm_move");
    for msec in [8, 16, 3] {
        let mut r = Run::new(&mut cm, start(BLOCK), msec);
        r.settle();
        assert!(r.on_ground());
        assert_eq!(r.origin()[2], STAND_Z);
        let frames = |ms: i32| (ms / msec) as usize;
        r.go(cmd(127, 0, 0, 0.0), frames(400));
        let top = r.speed_xy();
        assert!((top - 320.0).abs() < 1.0, "{msec} msec: run speed {top}");
        r.go(cmd(0, 0, 0, 0.0), frames(400));
        assert_eq!(r.speed_xy(), 0.0, "{msec} msec: friction stops the player");
        golden(GOLDEN, &format!("move_walk_{msec}ms"), &r.log);
    }
}

/// A standing jump rises about 48.5 units at 125 fps (JUMP_VELOCITY 270,
/// gravity 800: 45.6 in closed form, more with the per-frame integration)
/// and lands at the same height.
#[test]
fn jump_height() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, start(BLOCK), 8);
    r.settle();
    r.go(cmd(0, 0, 127, 0.0), 1);
    let mut apex: f32 = 0.0;
    for _ in 0..100 {
        r.go(cmd(0, 0, 0, 0.0), 1);
        apex = apex.max(r.origin()[2]);
    }
    let rise = apex - STAND_Z;
    assert!((48.0..49.0).contains(&rise), "jump rises {rise}");
    assert!(r.on_ground());
    assert_eq!(r.origin()[2], STAND_Z);
    golden(GOLDEN, "move_jump", &r.log);
}

/// Strafe jumping: jumping with forward and side held while turning
/// towards the side gains speed past 320 in the air, the core of how
/// the game moves.
#[test]
fn strafe_jump_gains_speed() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, [-900.0, -1000.0, 40.0], 8);
    r.settle();
    // run up along +x, then six strafe jumps alternating sides
    r.go(cmd(127, 0, 0, 0.0), 50);
    let mut yaw = 0.0f32;
    let mut best: f32 = 0.0;
    for jump in 0..6 {
        let side: i8 = if jump % 2 == 0 { 127 } else { -127 };
        // hold jump until airborne, then turn 1.2° a frame towards the side
        for f in 0..90 {
            yaw += if side > 0 { -0.6 } else { 0.6 };
            let up = if f < 2 { 127 } else { 0 };
            r.go(cmd(127, side, up, yaw), 1);
            best = best.max(r.speed_xy());
            if f > 10 && r.on_ground() {
                break;
            }
        }
    }
    assert!(best > 380.0, "strafe jumping peaks at {best}");
    golden(GOLDEN, "move_strafe_jump", &r.log);
}

/// Stairs of 16 are climbed without jumping (STEPSIZE 18); a 24 block
/// stops the player, who can jump onto it.
#[test]
fn steps_and_blocks() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, start(STAIRS), 8);
    r.settle();
    r.go(cmd(127, 0, 0, 0.0), 400);
    let z = r.origin()[2];
    assert_eq!(z, 8.0 * STEP_H as f32 + STAND_Z, "climbed the 8 steps");
    let mut log = r.log.clone();

    let mut r = Run::new(&mut cm, start(BLOCK), 8);
    r.settle();
    r.go(cmd(127, 0, 0, 0.0), 300);
    let x = r.origin()[0];
    assert!((-16.0..-14.0).contains(&x), "blocked in front of the 24 block at x {x}");
    assert_eq!(r.origin()[2], STAND_Z);
    r.go(cmd(127, 0, 127, 0.0), 2).go(cmd(127, 0, 0, 0.0), 120);
    assert_eq!(r.origin()[2], BLOCK_H as f32 + STAND_Z, "jumped onto the block");
    log.push_str(&r.log);
    golden(GOLDEN, "move_steps", &log);
}

/// The 26.6° ramp is walked up; the 63.4° one is too steep to stand on
/// (MIN_WALK_NORMAL 0.7) and the player slides back.
#[test]
fn ramps() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, start(RAMP), 8);
    r.settle();
    r.go(cmd(127, 0, 0, 0.0), 700);
    let z = r.origin()[2];
    assert!((z - (RAMP_H as f32 + STAND_Z)).abs() < 0.5, "walked up the ramp to z {z}");
    assert!(r.on_ground());
    let mut log = r.log.clone();

    let mut r = Run::new(&mut cm, start(STEEP), 8);
    r.settle();
    r.go(cmd(127, 0, 0, 0.0), 300);
    let z = r.origin()[2];
    assert!(z < 64.0, "can't walk up the steep ramp (z {z})");
    r.go(cmd(0, 0, 0, 0.0), 200);
    assert!(r.origin()[0] < 0.0 && r.on_ground(), "slid back to the floor: {:?}", r.origin());
    log.push_str(&r.log);
    golden(GOLDEN, "move_ramps", &log);
}

/// Walking into deep water: waterlevel rises to 3, movement slows
/// (pm_swimScale 0.5), jump swims up and gravity is weaker.
#[test]
fn water() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, start(WATER), 8);
    r.settle();
    r.go(cmd(127, 0, 0, 0.0), 300);
    assert_eq!(r.waterlevel, 3, "under water at {:?}", r.origin());
    r.go(cmd(127, 0, 0, 0.0), 100);
    let speed = r.speed_xy();
    assert!((150.0..=170.0).contains(&speed), "swim speed {speed}");
    r.go(cmd(0, 0, 127, 0.0), 125);
    assert!(r.origin()[2] > 150.0, "swam up to {:?}", r.origin());
    golden(GOLDEN, "move_water", &r.log);
}

/// A 48 high tunnel: standing (56) is blocked, crouching (40) passes at a
/// quarter of the speed (pm_duckScale 0.25).
#[test]
fn crouch_tunnel() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, start(TUNNEL), 8);
    r.settle();
    r.go(cmd(127, 0, 0, 0.0), 600);
    let x = r.origin()[0];
    assert!((TUNNEL_X.0 as f32 - 16.0..TUNNEL_X.0 as f32 - 14.0).contains(&x), "blocked at x {x}");
    r.go(cmd(127, 0, -127, 0.0), 300);
    assert_ne!(r.ps.pm_flags & PMF_DUCKED, 0);
    let speed = r.speed_xy();
    assert!((speed - 80.0).abs() < 1.0, "crouch speed {speed}");
    r.go(cmd(127, 0, -127, 0.0), 500);
    assert!(r.origin()[0] > TUNNEL_X.0 as f32 + 64.0, "crouched into the tunnel: {:?}", r.origin());
    golden(GOLDEN, "move_crouch", &r.log);
}

/// On a `slick` surface there is no ground friction: the player keeps
/// sliding after the keys are released.
#[test]
fn slick_floor() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, [1200.0, TUNNEL, 40.0], 8);
    r.settle();
    r.go(cmd(127, 0, 0, 0.0), 150);
    let z = r.origin()[2];
    assert!((z - (SLICK_H as f32 + STAND_Z)).abs() < 0.01, "on the slick pad at z {z}");
    r.go(cmd(0, 0, 0, 0.0), 60);
    let speed = r.speed_xy();
    assert!(speed > 300.0, "still sliding at {speed}");
    golden(GOLDEN, "move_slick", &r.log);
}

/// A fall from 456 units lands hard (EV_FALL_FAR); one from 32 is a soft
/// landing without a fall event (PM_CrashLand: delta 5.1 < 7).
#[test]
fn falls() {
    let mut cm = clip_map("tm_move");
    let mut r = Run::new(&mut cm, [-900.0, 0.0, 480.0], 8);
    r.go(cmd(0, 0, 0, 0.0), 150);
    assert!(r.on_ground());
    assert!(r.log.contains(&format!("[{EV_FALL_FAR}]")), "hard landing");
    let mut log = r.log.clone();
    let mut r = Run::new(&mut cm, [-900.0, 0.0, 56.125], 8);
    r.go(cmd(0, 0, 0, 0.0), 60);
    assert!(r.on_ground());
    for ev in [EV_FALL_SHORT, EV_FALL_MEDIUM, EV_FALL_FAR] {
        assert!(!r.log.contains(&format!("[{ev}]")), "no fall event {ev}");
    }
    log.push_str(&r.log);
    golden(GOLDEN, "move_falls", &log);
}
