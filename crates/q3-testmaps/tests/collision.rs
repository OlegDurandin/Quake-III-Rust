//! The behaviour lock of collision (`CM_BoxTrace`, `CM_PointContents`,
//! qcommon/cm_trace.c and cm_test.c) on our own test maps.
//!
//! Thousands of traces with fixed pseudo-random end points and the box
//! sizes the game uses go to a golden file (`tests/golden/trace_*.txt`).
//! The tests below it check single cases by hand. Rewrite the golden
//! files only on purpose: `Q3_BLESS=1 cargo test -p q3-testmaps`.

mod common;

use std::fmt::Write as _;

use common::*;
use q3_shared::math::Vec3;
use q3_shared::surfaceflags::*;
use q3_testmaps::golden;
use q3_testmaps::maps::{arena, lane};

/// A small deterministic generator (64-bit LCG, Knuth's constants).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
    }
    fn in_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }
}

/// The boxes the game traces with: a point (shots), a standing and a
/// crouching player, and a gib-sized box.
const BOXES: [([f32; 3], [f32; 3]); 4] = [
    ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    ([-15.0, -15.0, -24.0], [15.0, 15.0, 32.0]),
    ([-15.0, -15.0, -24.0], [15.0, 15.0, 16.0]),
    ([-4.0, -4.0, -4.0], [4.0, 4.0, 4.0]),
];

fn trace_golden(map: &str, min: [f32; 3], max: [f32; 3], seed: u64) -> String {
    let mut cm = clip_map(map);
    let mut rng = Lcg(seed);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# box, mask, capsule | start end | fraction endpos normal dist startsolid allsolid contents surface_flags"
    );
    for i in 0..1500 {
        let mut p = || Vec3::new(rng.in_range(min[0], max[0]), rng.in_range(min[1], max[1]), rng.in_range(min[2], max[2]));
        let (start, end) = (p(), p());
        let (bmin, bmax) = BOXES[i % BOXES.len()];
        let mask = [MASK_PLAYERSOLID, MASK_SHOT, MASK_SOLID | CONTENTS_WATER | CONTENTS_LAVA | CONTENTS_SLIME][i % 3];
        let capsule = i % 7 == 0;
        let tr = cm
            .box_trace(start, end, Vec3(bmin), Vec3(bmax), 0, mask, capsule)
            .expect("trace");
        let _ = writeln!(
            out,
            "{} {mask:#x} {} | {:?} {:?} | {:?} {:?} {:?} {:?} {} {} {:#x} {:#x}",
            i % BOXES.len(),
            capsule as u8,
            start.0,
            end.0,
            tr.fraction,
            tr.endpos.0,
            tr.plane.normal.0,
            tr.plane.dist,
            tr.startsolid as u8,
            tr.allsolid as u8,
            tr.contents,
            tr.surface_flags
        );
    }
    // contents on a grid
    let _ = writeln!(out, "# point contents");
    let mut z = min[2];
    while z <= max[2] {
        let mut y = min[1];
        while y <= max[1] {
            let mut x = min[0];
            let mut row = String::new();
            while x <= max[0] {
                let _ = write!(row, "{:x} ", cm.point_contents(Vec3::new(x, y, z), 0).expect("contents"));
                x += 128.0;
            }
            let _ = writeln!(out, "z {z} y {y}: {row}");
            y += 128.0;
        }
        z += 64.0;
    }
    out
}

#[test]
fn traces_on_tm_move() {
    let out = trace_golden("tm_move", [-1100.0, -1200.0, -40.0], [3150.0, 1200.0, 560.0], 1);
    golden(GOLDEN, "trace_tm_move", &out);
}

#[test]
fn traces_on_tm_arena() {
    let out = trace_golden("tm_arena", [-1100.0, -1100.0, -40.0], [1100.0, 1100.0, 2100.0], 2);
    golden(GOLDEN, "trace_tm_arena", &out);
}

/// A player box moving into a wall stops SURFACE_CLIP_EPSILON (0.125)
/// short of it, and the plane is the wall's.
#[test]
fn box_stops_short_of_wall() {
    let mut cm = clip_map("tm_move");
    let y = lane::BLOCK;
    let start = Vec3::new(-200.0, y as f32, 40.0);
    let end = Vec3::new(200.0, y as f32, 40.0);
    let tr = cm.box_trace(start, end, Vec3::new(-15.0, -15.0, -24.0), Vec3::new(15.0, 15.0, 32.0), 0, MASK_PLAYERSOLID, false).unwrap();
    assert!(tr.fraction < 1.0 && !tr.startsolid);
    assert_eq!(tr.plane.normal, Vec3::new(-1.0, 0.0, 0.0));
    assert_eq!(tr.plane.dist, 0.0);
    assert!((tr.endpos[0] - (-15.125)).abs() < 0.01, "stopped at {:?}", tr.endpos);
    // a point trace above the 24 block passes
    let tr = cm.box_trace(start + Vec3::new(0.0, 0.0, 10.0), end + Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO, Vec3::ZERO, 0, MASK_SHOT, false).unwrap();
    assert_eq!(tr.fraction, 1.0);
}

/// The ramp's top plane has the slope we built (26.6°): its normal's z is
/// cos(atan(256/512)) = 0.894, above MIN_WALK_NORMAL (0.7); the steep one
/// is below it.
#[test]
fn ramp_planes() {
    let mut cm = clip_map("tm_move");
    for (y, len, walkable) in [(lane::RAMP, lane::RAMP_L, true), (lane::STEEP, lane::STEEP_L, false)] {
        let x = (len / 2.0) as f32;
        let tr = cm
            .box_trace(Vec3::new(x, y as f32, 400.0), Vec3::new(x, y as f32, -10.0), Vec3::ZERO, Vec3::ZERO, 0, MASK_SOLID, false)
            .unwrap();
        let expect = (1.0 / (1.0 + (lane::RAMP_H / len).powi(2))).sqrt() as f32;
        assert!((tr.plane.normal[2] - expect).abs() < 1e-4, "ramp normal {:?}", tr.plane.normal);
        assert_eq!(tr.plane.normal[2] >= 0.7, walkable);
    }
}

/// Point contents of the volumes in the arena and the move lab.
#[test]
fn point_contents() {
    let cm = clip_map("tm_arena");
    let mid = |b: ([f64; 3], [f64; 3])| Vec3::new(((b.0[0] + b.1[0]) / 2.0) as f32, ((b.0[1] + b.1[1]) / 2.0) as f32, ((b.0[2] + b.1[2]) / 2.0) as f32);
    // `surfaceparm trans` adds CONTENTS_TRANSLUCENT to the volumes
    let at = |p: Vec3| cm.point_contents(p, 0).unwrap();
    assert_eq!(at(mid(arena::LAVA)), CONTENTS_LAVA | CONTENTS_TRANSLUCENT);
    assert_eq!(at(mid(arena::SLIME)), CONTENTS_SLIME | CONTENTS_TRANSLUCENT);
    assert_eq!(at(Vec3::new(0.0, 0.0, 100.0)), 0);
    assert_eq!(at(Vec3::new(0.0, 0.0, -8.0)), CONTENTS_SOLID);
    // triggers are brush entities: not in the world model
    assert_eq!(at(mid(arena::PAD)), 0);
    let cm = clip_map("tm_move");
    let at = |p: Vec3| cm.point_contents(p, 0).unwrap();
    assert_eq!(at(Vec3::new(100.0, lane::WATER as f32, 100.0)), CONTENTS_WATER | CONTENTS_TRANSLUCENT);
    assert_eq!(at(Vec3::new(100.0, lane::WATER as f32, 300.0)), 0);
}

/// Pmove's ground trace hits the slick pad and reports its surface flag.
#[test]
fn slick_surface_flag() {
    let mut cm = clip_map("tm_move");
    let x = ((lane::SLICK_X.0 + lane::SLICK_X.1) / 2.0) as f32;
    let tr = cm
        .box_trace(Vec3::new(x, lane::TUNNEL as f32, 100.0), Vec3::new(x, lane::TUNNEL as f32, -10.0), Vec3::new(-15.0, -15.0, -24.0), Vec3::new(15.0, 15.0, 32.0), 0, MASK_PLAYERSOLID, false)
        .unwrap();
    assert_ne!(tr.surface_flags & SURF_SLICK, 0);
    assert_eq!(tr.plane.normal, Vec3::new(0.0, 0.0, 1.0));
}
