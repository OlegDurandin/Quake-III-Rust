//! Pmove on a synthetic world (flat floor, optional ceiling) and on the
//! retail q3dm17 collision map (skipped when the game data is absent).

use super::*;
use q3_shared::math::Plane;

const SURFACE_CLIP_EPSILON: f32 = 0.125;

/// An infinite floor at z = 0 and an optional ceiling, traced like
/// `CM_BoxTrace` (stopping `SURFACE_CLIP_EPSILON` short of the surface).
struct Box3 {
    ceiling: Option<f32>,
}

impl Box3 {
    /// One plane: `d1`/`d2` are the start/end distances in front of it.
    fn clip(d1: f32, d2: f32, normal: Vec3, dist: f32, tr: &mut Trace) {
        if d1 <= 0.0 && d2 <= 0.0 {
            tr.startsolid = true;
            tr.allsolid = true;
            tr.fraction = 0.0;
            return;
        }
        if d1 <= 0.0 {
            tr.startsolid = true;
            return;
        }
        if d2 >= SURFACE_CLIP_EPSILON || d2 >= d1 {
            return;
        }
        let f = ((d1 - SURFACE_CLIP_EPSILON) / (d1 - d2)).max(0.0);
        if f < tr.fraction {
            tr.fraction = f;
            tr.plane = Plane::new(normal, dist);
            tr.entity_num = ENTITYNUM_WORLD;
        }
    }
}

impl PmoveEnv for Box3 {
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, _pass: i32, _mask: i32) -> Trace {
        let mut tr = Trace { fraction: 1.0, entity_num: ENTITYNUM_NONE, ..Default::default() };
        Self::clip(start[2] + mins[2], end[2] + mins[2], Vec3::new(0.0, 0.0, 1.0), 0.0, &mut tr);
        if let Some(c) = self.ceiling {
            Self::clip(c - (start[2] + maxs[2]), c - (end[2] + maxs[2]), Vec3::new(0.0, 0.0, -1.0), -c, &mut tr);
        }
        tr.endpos = if tr.allsolid { start } else { start + (end - start) * tr.fraction };
        tr
    }

    fn point_contents(&mut self, _point: Vec3, _pass: i32) -> i32 {
        0
    }
}

fn player(z: f32) -> PlayerState {
    let mut ps = PlayerState {
        pm_type: PM_NORMAL,
        origin: Vec3::new(0.0, 0.0, z),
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

/// Runs `frames` client frames of `msec` with the same input.
fn run(ps: &mut PlayerState, env: &mut impl PmoveEnv, cmd: UserCmd, frames: usize, msec: i32) {
    for _ in 0..frames {
        let mut pm = Pmove::new(ps);
        pm.cmd = cmd;
        pm.cmd.weapon = WP_MACHINEGUN as u8;
        pm.cmd.server_time = pm.ps.command_time + msec;
        pm.tracemask = MASK_PLAYERSOLID;
        pmove(&mut pm, env);
    }
}

/// Standing height of the origin above the floor after settling.
const STAND_Z: f32 = 24.0 + SURFACE_CLIP_EPSILON;

#[test]
fn falls_and_lands() {
    let mut env = Box3 { ceiling: None };
    let mut ps = player(1000.0);
    // half a second of free fall: v = -g t, d = g t^2 / 2
    run(&mut ps, &mut env, UserCmd::default(), 50, 10);
    assert_eq!(ps.ground_entity_num, ENTITYNUM_NONE);
    assert_eq!(ps.velocity[2], -400.0);
    assert!((1000.0 - ps.origin[2] - 100.0).abs() < 4.0, "fell {}", 1000.0 - ps.origin[2]);

    // keep falling until landing, which is a hard landing
    run(&mut ps, &mut env, UserCmd::default(), 300, 10);
    assert_eq!(ps.ground_entity_num, ENTITYNUM_WORLD);
    assert!((ps.origin[2] - STAND_Z).abs() < 0.01, "z {}", ps.origin[2]);
    // the landing clip leaves OVERCLIP * 1250 = +1.25 ups, snapped to 1,
    // which PM_WalkMove keeps (as in the C code) while standing
    assert_eq!(ps.velocity, Vec3::new(0.0, 0.0, 1.0));
    assert_eq!(ps.legs_anim & !ANIM_TOGGLEBIT, LEGS_IDLE);
    let events: Vec<i32> = ps.events.to_vec();
    assert!(events.contains(&EV_FALL_FAR), "{events:?}");
}

#[test]
fn walk_accelerates_to_320() {
    let mut env = Box3 { ceiling: None };
    let mut ps = player(STAND_Z);
    let fwd = UserCmd { forwardmove: 127, ..Default::default() };
    run(&mut ps, &mut env, fwd, 1, 8);
    assert_eq!(ps.ground_entity_num, ENTITYNUM_WORLD);
    // pm_accelerate 10: 10 * 0.008 * 320 = 25.6, snapped
    assert_eq!(ps.velocity, Vec3::new(26.0, 0.0, 0.0));

    run(&mut ps, &mut env, fwd, 125, 8);
    assert_eq!(ps.velocity, Vec3::new(320.0, 0.0, 0.0));
    assert_eq!(ps.ground_entity_num, ENTITYNUM_WORLD);
    assert!((ps.origin[2] - STAND_Z).abs() < 0.01);
    assert_eq!(ps.legs_anim & !ANIM_TOGGLEBIT, LEGS_RUN);
    assert_eq!(ps.movement_dir, 0);

    // facing yaw 90: running goes along +y; the old x speed decays until
    // friction (-4.8%) no longer moves it across a snapping boundary
    ps.delta_angles[1] = angle_to_short(90.0);
    run(&mut ps, &mut env, fwd, 200, 8);
    assert!(ps.velocity[0].abs() <= 10.0 && ps.velocity[1] == 320.0, "{:?}", ps.velocity);

    // diagonal input is not faster
    let diag = UserCmd { forwardmove: 127, rightmove: 127, ..Default::default() };
    run(&mut ps, &mut env, diag, 200, 8);
    let v = ps.velocity;
    assert!(((v[0] * v[0] + v[1] * v[1]).sqrt() - 320.0).abs() < 1.5, "{v:?}");

    // stopping: friction brings the player to rest
    run(&mut ps, &mut env, UserCmd::default(), 100, 8);
    assert_eq!(ps.velocity, Vec3::ZERO);
}

use q3_shared::math::angle_to_short;

#[test]
fn jump() {
    let mut env = Box3 { ceiling: None };
    let mut ps = player(STAND_Z);
    run(&mut ps, &mut env, UserCmd::default(), 5, 8);
    let jump = UserCmd { upmove: 127, ..Default::default() };

    // the jump frame: JUMP_VELOCITY, minus one frame of gravity
    run(&mut ps, &mut env, jump, 1, 8);
    assert_eq!(ps.ground_entity_num, ENTITYNUM_NONE);
    assert_eq!(ps.velocity[2], (270.0f32 - 800.0 * 0.008).round());
    assert!(ps.events.contains(&EV_JUMP));
    assert_ne!(ps.pm_flags & PMF_JUMP_HELD, 0);
    assert_eq!(ps.legs_anim & !ANIM_TOGGLEBIT, LEGS_JUMP);

    // v^2 / 2g would be 45.6 units up, but at 125 fps the velocity snapping
    // rounds every 6.4 ups gravity step down to 6 (the famous 125 fps jump):
    // 270^2 / (2 * 750) = 48.6
    let mut peak = ps.origin[2];
    for _ in 0..200 {
        run(&mut ps, &mut env, jump, 1, 8);
        peak = peak.max(ps.origin[2]);
        if ps.ground_entity_num != ENTITYNUM_NONE {
            break;
        }
    }
    assert!((peak - STAND_Z - 48.6).abs() < 0.5, "peak {}", peak - STAND_Z);
    assert_eq!(ps.ground_entity_num, ENTITYNUM_WORLD);
    assert_eq!(ps.legs_anim & !ANIM_TOGGLEBIT, LEGS_LAND);

    // holding jump does not jump again
    run(&mut ps, &mut env, jump, 20, 8);
    assert_eq!(ps.ground_entity_num, ENTITYNUM_WORLD);
    // releasing and pressing again does
    run(&mut ps, &mut env, UserCmd::default(), 1, 8);
    run(&mut ps, &mut env, jump, 1, 8);
    assert_eq!(ps.ground_entity_num, ENTITYNUM_NONE);
}

#[test]
fn crouch() {
    let mut env = Box3 { ceiling: None };
    let mut ps = player(STAND_Z);
    let duck = UserCmd { forwardmove: 127, upmove: -127, ..Default::default() };
    run(&mut ps, &mut env, duck, 200, 8);
    assert_ne!(ps.pm_flags & PMF_DUCKED, 0);
    assert_eq!(ps.viewheight, CROUCH_VIEWHEIGHT);
    // pm_duckScale 0.25
    assert_eq!(ps.velocity, Vec3::new(80.0, 0.0, 0.0));
    assert_eq!(ps.legs_anim & !ANIM_TOGGLEBIT, LEGS_WALKCR);

    // stand up in the open
    run(&mut ps, &mut env, UserCmd::default(), 1, 8);
    assert_eq!(ps.pm_flags & PMF_DUCKED, 0);
    assert_eq!(ps.viewheight, DEFAULT_VIEWHEIGHT);

    // under a 50 unit ceiling (player is 56 tall standing, 40 ducked) the
    // player can't stand up again
    let mut env = Box3 { ceiling: Some(50.0) };
    run(&mut ps, &mut env, duck, 1, 8);
    run(&mut ps, &mut env, UserCmd::default(), 10, 8);
    assert_ne!(ps.pm_flags & PMF_DUCKED, 0);
    assert_eq!(ps.viewheight, CROUCH_VIEWHEIGHT);
}

#[test]
fn view_angles_and_chopping() {
    let mut ps = player(STAND_Z);
    let cmd = UserCmd { angles: [20000, 100, 0], ..Default::default() };
    pm_update_view_angles(&mut ps, &cmd);
    assert_eq!(ps.viewangles[PITCH], short_to_angle(16000));
    assert_eq!(ps.delta_angles[PITCH], -4000);
    assert_eq!(ps.viewangles[1], short_to_angle(100));

    // a 200 msec command runs as 66 + 66 + 66 + 2 but counts one frame
    let mut env = Box3 { ceiling: None };
    let mut pm = Pmove::new(&mut ps);
    pm.cmd.server_time = 200;
    pmove(&mut pm, &mut env);
    assert_eq!(ps.command_time, 200);
    assert_eq!(ps.pmove_framecount, 1);
}

#[test]
fn weapon_fire() {
    let mut env = Box3 { ceiling: None };
    let mut ps = player(STAND_Z);
    let fire = UserCmd { buttons: BUTTON_ATTACK, ..Default::default() };
    run(&mut ps, &mut env, fire, 1, 8);
    assert_eq!(ps.ammo[WP_MACHINEGUN as usize], 99);
    assert_eq!(ps.weaponstate, WEAPON_FIRING);
    assert_eq!(ps.weapon_time, 100);
    assert_ne!(ps.e_flags & EF_FIRING, 0);
    assert!(ps.events.contains(&EV_FIRE_WEAPON));
    // 100 msec later the next shot
    run(&mut ps, &mut env, fire, 13, 8);
    assert_eq!(ps.ammo[WP_MACHINEGUN as usize], 98);
}

/// Runs Pmove with q3-common's collision model on the retail q3dm17: a
/// player dropped at each deathmatch spawn point lands and stays put.
#[test]
fn q3dm17_spawns_stay_grounded() {
    use q3_common::cm::ClipMap;
    use q3_common::cvar::Cvars;

    let pak = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build/baseq3/pak0.pk3");
    let Ok(zip) = q3_common::fs::pk3::ZipArchive::open(&pak) else {
        return;
    };
    let mut cm = ClipMap::new(&mut Cvars::new());
    cm.load_map("maps/q3dm17.bsp", false, |n| zip.find(n).and_then(|e| zip.read(e).ok())).expect("load q3dm17");

    struct Cm<'a>(&'a mut ClipMap);
    impl PmoveEnv for Cm<'_> {
        fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, _pass: i32, mask: i32) -> Trace {
            let mut tr = self.0.box_trace(start, end, mins, maxs, 0, mask, false).expect("trace");
            // SV_Trace: the world is ENTITYNUM_WORLD
            tr.entity_num = if tr.fraction != 1.0 { ENTITYNUM_WORLD } else { ENTITYNUM_NONE };
            tr
        }
        fn point_contents(&mut self, p: Vec3, _pass: i32) -> i32 {
            self.0.point_contents(p, 0).expect("contents")
        }
    }

    // spawn origins from the entity string
    let mut spawns = Vec::new();
    for block in cm.entity_string().split('{').skip(1) {
        let fields: Vec<&str> = block.split('"').collect();
        let get = |key: &str| fields.windows(3).find(|w| w[0] == key).map(|w| w[2]);
        if get("classname") == Some("info_player_deathmatch") {
            let o: Vec<f32> = get("origin").unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
            spawns.push(Vec3::new(o[0], o[1], o[2] + 9.0)); // SelectSpawnPoint lifts by 9
        }
    }
    assert!(spawns.len() >= 4, "{} spawns", spawns.len());

    let mut env = Cm(&mut cm);
    for spawn in spawns {
        let mut ps = player(spawn[2]);
        ps.origin = spawn;
        run(&mut ps, &mut env, UserCmd::default(), 60, 16);
        assert_eq!(ps.ground_entity_num, ENTITYNUM_WORLD, "spawn {spawn:?}");
        assert_eq!((ps.velocity[0], ps.velocity[1]), (0.0, 0.0), "spawn {spawn:?}");
        assert!(ps.velocity[2].abs() <= 1.0, "spawn {spawn:?}");
        let z = ps.origin[2];
        assert!(z <= spawn[2] && z > spawn[2] - 16.0, "spawn {spawn:?} -> {z}");
        // standing still for a second changes nothing
        let before = ps.origin;
        run(&mut ps, &mut env, UserCmd::default(), 60, 16);
        assert_eq!(ps.origin, before);
        assert_eq!(ps.ground_entity_num, ENTITYNUM_WORLD);

        // a short run forward stays on the ground (or steps)
        let fwd = UserCmd { forwardmove: 127, ..Default::default() };
        run(&mut ps, &mut env, fwd, 5, 16);
        assert!(ps.velocity[0].abs() + ps.velocity[1].abs() > 0.0);
    }
}

