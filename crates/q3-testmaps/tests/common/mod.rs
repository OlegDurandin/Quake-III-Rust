//! Shared by the movement and collision tests: a test map loaded into
//! q3-common's collision model, and Pmove driven against it.

#![allow(dead_code)]

use std::fmt::Write as _;

use q3_bg::*;
use q3_common::cm::ClipMap;
use q3_common::cvar::Cvars;
use q3_shared::math::Vec3;
use q3_shared::state::{PlayerState, Trace, UserCmd};
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD, MAX_PS_EVENTS};

pub const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests");

/// Test map `name` compiled and loaded into a collision model.
pub fn clip_map(name: &str) -> ClipMap {
    let (_, map) = q3_testmaps::maps::all().into_iter().find(|(n, _)| *n == name).expect("test map");
    let bytes = q3_testmaps::compile(name, &map).bsp_bytes();
    let mut cm = ClipMap::new(&mut Cvars::new());
    let path = format!("maps/{name}.bsp");
    cm.load_map(&path, false, |_| Some(bytes)).expect("load the test map");
    cm
}

/// `SV_Trace` / `SV_PointContents` against the world alone, as the game
/// hands them to Pmove.
pub struct World<'a>(pub &'a mut ClipMap);

impl PmoveEnv for World<'_> {
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, _pass: i32, mask: i32) -> Trace {
        let mut tr = self.0.box_trace(start, end, mins, maxs, 0, mask, false).expect("trace");
        tr.entity_num = if tr.fraction != 1.0 { ENTITYNUM_WORLD } else { ENTITYNUM_NONE };
        tr
    }
    fn point_contents(&mut self, p: Vec3, _pass: i32) -> i32 {
        self.0.point_contents(p, 0).expect("contents")
    }
}

/// A player as ClientSpawn leaves one: g_gravity 800, g_speed 320, a
/// machinegun with 100 rounds, facing yaw 0 (+x).
pub fn player(origin: [f64; 3]) -> PlayerState {
    let mut ps = PlayerState {
        pm_type: PM_NORMAL,
        origin: Vec3::new(origin[0] as f32, origin[1] as f32, origin[2] as f32),
        gravity: 800,
        speed: 320,
        ground_entity_num: ENTITYNUM_NONE,
        client_num: 0,
        weapon: WP_MACHINEGUN,
        ..Default::default()
    };
    ps.stats[STAT_HEALTH] = 100;
    ps.stats[STAT_MAX_HEALTH] = 100;
    ps.stats[STAT_WEAPONS] = 1 << WP_MACHINEGUN;
    ps.ammo[WP_MACHINEGUN as usize] = 100;
    ps
}

/// A user command: forward/right/up in -127..127, yaw in degrees.
pub fn cmd(forward: i8, right: i8, up: i8, yaw: f32) -> UserCmd {
    UserCmd {
        angles: [0, q3_shared::math::angle_to_short(yaw), 0],
        forwardmove: forward,
        rightmove: right,
        upmove: up,
        weapon: WP_MACHINEGUN as u8,
        ..Default::default()
    }
}

/// Runs Pmove, one command per frame of `msec`, and logs every frame.
pub struct Run<'a> {
    pub ps: PlayerState,
    pub env: World<'a>,
    pub msec: i32,
    pub log: String,
    pub frame: usize,
    pub waterlevel: i32,
}

impl<'a> Run<'a> {
    pub fn new(cm: &'a mut ClipMap, origin: [f64; 3], msec: i32) -> Run<'a> {
        let mut log = String::new();
        let _ = writeln!(log, "# frame time {msec} msec; per frame: origin, velocity, ground, waterlevel, pm_flags, events");
        Run { ps: player(origin), env: World(cm), msec, log, frame: 0, waterlevel: 0 }
    }

    /// `frames` frames of `c`.
    pub fn go(&mut self, c: UserCmd, frames: usize) -> &mut Self {
        for _ in 0..frames {
            let events_before = self.ps.event_sequence;
            let mut pm = Pmove::new(&mut self.ps);
            pm.cmd = c;
            pm.cmd.server_time = pm.ps.command_time + self.msec;
            pm.tracemask = MASK_PLAYERSOLID;
            pmove(&mut pm, &mut self.env);
            self.waterlevel = pm.waterlevel;
            let ps = &self.ps;
            let events: Vec<i32> = (events_before..ps.event_sequence)
                .map(|s| ps.events[(s as usize) & (MAX_PS_EVENTS - 1)] & !EV_EVENT_BITS)
                .collect();
            let _ = writeln!(
                self.log,
                "{} {:?} {:?} {} {} {:#x} {:?}",
                self.frame,
                ps.origin.0,
                ps.velocity.0,
                ps.ground_entity_num,
                self.waterlevel,
                ps.pm_flags,
                events
            );
            self.frame += 1;
        }
        self
    }

    /// Lets the player fall onto the floor and stand.
    pub fn settle(&mut self) -> &mut Self {
        let yaw = 0.0;
        self.go(cmd(0, 0, 0, yaw), (500 / self.msec) as usize)
    }

    pub fn origin(&self) -> [f32; 3] {
        self.ps.origin.0
    }

    pub fn speed_xy(&self) -> f32 {
        let v = self.ps.velocity;
        (v[0] * v[0] + v[1] * v[1]).sqrt()
    }

    pub fn on_ground(&self) -> bool {
        self.ps.ground_entity_num == ENTITYNUM_WORLD
    }
}
