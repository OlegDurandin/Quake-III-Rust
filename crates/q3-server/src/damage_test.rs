//! The behaviour lock of damage and the world's hazards, with the native
//! baseq3 game on our own test map `tm_arena` (q3-testmaps): no retail data.
use crate::{Server, UserCmd};
use q3_bg::*;
use q3_common::common::Common;
use q3_common::cvar::Cvars;
use q3_common::fs::{FileSystem, FsConfig};
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

/// Runs `run` on a server with the native game on tm_arena and two
/// connected players (slots 0 and 1).
fn with_arena(run: impl FnOnce(&mut crate::Ctx<'_>) -> Q3Result<()>) -> Q3Result<()> {
    let map = q3_testmaps::compile("tm_arena", &q3_testmaps::maps::arena());
    let mut vars = Cvars::new();
    for (name, value) in [
        ("vm_game", "0"),
        ("sv_pure", "0"),
        ("sv_maxclients", "3"),
        ("g_log", ""),
        ("fraglimit", "0"),
        ("timelimit", "0"),
        ("g_doWarmup", "0"),
        ("bot_enable", "0"),
        ("test_gameInitSeed", "1"),
        // the players think without sending packets: keep SV_CheckTimeouts
        // from dropping them after sv_timeout (200 s) of game time
        ("sv_timeout", "100000"),
    ] {
        vars.set(name, value);
    }
    let home = std::env::temp_dir().join(format!("q3-damage-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&home).unwrap();
    let fs = FileSystem::new(
        &mut vars,
        &FsConfig { base_path: map.base_path.to_string_lossy().into_owned(), home_path: home.to_string_lossy().into_owned() },
    )?;
    let mut com = Common::new(vars, fs);
    let mut sv = Server::new(&mut com);
    sv.register_baseq3_game();
    let r = sv.with_ctx(&mut com, |ctx| {
        ctx.spawn_server("tm_arena", false)?;
        for ci in 0..2 {
            ctx.sv.clients[ci].userinfo = format!("\\name\\player{ci}");
            assert!(ctx.game_client_connect(ci, true, false)?.is_none());
            ctx.client_enter_world(ci, None)?;
        }
        run(ctx)
    });
    let _ = std::fs::remove_dir_all(home);
    r
}

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests");
use q3_testmaps::maps::arena;
use std::fmt::Write as _;

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

fn native<'c>(ctx: &'c mut crate::Ctx<'_>) -> &'c mut crate::NativeGameData {
    ctx.sv.sv.game_data.native.as_mut().unwrap()
}

fn ps(ctx: &crate::Ctx<'_>, ci: usize) -> q3_shared::state::PlayerState {
    *ctx.sv.native_player_state(ci).unwrap()
}

/// Puts player `ci` at `origin` at rest (as ffa_test's `place`).
fn place(ctx: &mut crate::Ctx<'_>, ci: usize, origin: Vec3) -> Q3Result<()> {
    let data = native(ctx);
    data.clients[ci].origin = origin;
    data.clients[ci].velocity = Vec3::ZERO;
    data.clients[ci].delta_angles = [0; 3];
    data.entities[ci].r.current_origin = origin;
    ctx.link_entity(ci as i32)
}

/// A command for this frame: yaw and pitch in degrees.
fn cmd(ctx: &crate::Ctx<'_>, yaw: f32, pitch: f32, buttons: i32, weapon: i32) -> UserCmd {
    UserCmd {
        server_time: ctx.sv.time,
        angles: [q3_shared::math::angle_to_short(pitch), q3_shared::math::angle_to_short(yaw), 0],
        buttons,
        weapon: weapon as u8,
        ..Default::default()
    }
}

/// One server frame of 50 msec, then the two players' commands, logged.
struct Script {
    log: String,
}

impl Script {
    fn new() -> Script {
        Script { log: "# frame: per player health armor origin velocity pm_type score; obituaries (target attacker mod)\n".into() }
    }

    fn frame(&mut self, ctx: &mut crate::Ctx<'_>, cmds: [UserCmd; 2]) -> Q3Result<()> {
        ctx.frame(50)?;
        for (ci, c) in cmds.iter().enumerate() {
            let mut c = *c;
            c.server_time = ctx.sv.time;
            ctx.client_think(ci, &c)?;
        }
        let mut line = format!("{}", ctx.sv.time);
        for ci in 0..2 {
            let p = ps(ctx, ci);
            let _ = write!(
                line,
                " | {} {} {:?} {:?} {} {}",
                p.stats[STAT_HEALTH],
                p.stats[STAT_ARMOR],
                p.origin.0,
                p.velocity.0,
                p.pm_type,
                p.persistant[PERS_SCORE]
            );
        }
        for o in obituaries(ctx) {
            let _ = write!(line, " | obituary {o:?}");
        }
        self.log.push_str(&line);
        self.log.push('\n');
        Ok(())
    }
}

/// The obituaries in the entity list now: (target, attacker, means of death).
fn obituaries(ctx: &crate::Ctx<'_>) -> Vec<(i32, i32, i32)> {
    ctx.sv.sv.game_data.native.as_ref().unwrap().entities[..ctx.sv.sv.game_data.num_entities as usize]
        .iter()
        .filter(|e| e.s.e_type == ET_EVENTS + EV_OBITUARY)
        .map(|e| (e.s.other_entity_num, e.s.other_entity_num2, e.s.event_parm))
        .collect()
}

/// Waits until a respawned or new player's health has counted down from
/// 125 to 100 (one point a second), standing still.
fn settle(ctx: &mut crate::Ctx<'_>, script: &mut Script) -> Q3Result<()> {
    settle_players(ctx, script, &[0, 1])
}

/// [`settle`] for the players `who` only.
fn settle_players(ctx: &mut crate::Ctx<'_>, script: &mut Script, who: &[usize]) -> Q3Result<()> {
    for _ in 0..600 {
        let idle = [cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN), cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN)];
        script.frame(ctx, idle)?;
        if who.iter().all(|&ci| ps(ctx, ci).stats[STAT_HEALTH] == 100) {
            return Ok(());
        }
    }
    panic!("health never settled at 100: {:?}", (0..2).map(|ci| (ps(ctx, ci).stats[STAT_HEALTH], ps(ctx, ci).pm_type)).collect::<Vec<_>>());
}

/// Brings a dead player back (attack after the respawn delay).
fn respawn(ctx: &mut crate::Ctx<'_>, script: &mut Script, ci: usize) -> Q3Result<()> {
    for _ in 0..80 {
        let mut c = [cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN), cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN)];
        if ps(ctx, ci).pm_type == PM_DEAD {
            c[ci].buttons = BUTTON_ATTACK;
        }
        script.frame(ctx, c)?;
        if ps(ctx, ci).pm_type == PM_NORMAL && ps(ctx, ci).persistant[PERS_SPAWN_COUNT] > 1 {
            break;
        }
    }
    assert_eq!(ps(ctx, ci).pm_type, PM_NORMAL);
    Ok(())
}

/// Each weapon fired by player 0 at player 1 standing 100 units away
/// (39 for the gauntlet, 200 for the splash weapons): the damage of the first hit and the target's
/// speed from its knockback, then shots until the frag with the right
/// obituary. The target is put back in place after every frame.
#[test]
fn weapon_damage_and_frags() -> Q3Result<()> {
    with_arena(|ctx| {
        let mut script = Script::new();
        let mut report = String::from("# weapon: first hit damage (health + armor), frames to first hit, target speed after it\n");
        let shooter = Vec3::new(-512.0, 0.0, 40.0);
        settle(ctx, &mut script)?;
        for weapon in 1..=9 {
            settle_players(ctx, &mut script, &[1])?;
            {
                let p = &mut native(ctx).clients[0];
                p.stats[STAT_WEAPONS] |= 1 << weapon;
                p.ammo[weapon as usize] = 200;
            }
            // splash weapons from beyond their radius, so the shooter is not hurt
            let dist = match weapon {
                WP_GAUNTLET => 39.0,
                WP_GRENADE_LAUNCHER | WP_ROCKET_LAUNCHER | WP_PLASMAGUN | WP_BFG => 200.0,
                _ => 100.0,
            };
            place(ctx, 0, shooter)?;
            let spot = shooter + Vec3::new(0.0, dist, 0.0);
            place(ctx, 1, spot)?;
            let before = ps(ctx, 1).stats[STAT_HEALTH];
            let mut first: Option<(i32, usize, f32)> = None;
            let mut killed = false;
            for tick in 0..200 {
                let fire = if tick > 6 { BUTTON_ATTACK } else { 0 };
                let c = [cmd(ctx, 90.0, 0.0, fire, weapon), cmd(ctx, 270.0, 0.0, 0, WP_MACHINEGUN)];
                script.frame(ctx, c)?;
                let target = ps(ctx, 1);
                if first.is_none() && target.stats[STAT_HEALTH] < before {
                    let sp = (target.velocity[0].powi(2) + target.velocity[1].powi(2)).sqrt();
                    first = Some((before - target.stats[STAT_HEALTH], tick, sp));
                }
                if obituaries(ctx).iter().any(|&(t, a, m)| t == 1 && a == 0 && m == [0, MOD_GAUNTLET, MOD_MACHINEGUN, MOD_SHOTGUN, MOD_GRENADE, MOD_ROCKET, MOD_LIGHTNING, MOD_RAILGUN, MOD_PLASMA, MOD_BFG][weapon as usize]) {
                    killed = true;
                }
                if target.pm_type == PM_DEAD {
                    break;
                }
                // knockback would carry the target out of the line of fire
                place(ctx, 1, spot)?;
            }
            let (dmg, frames, speed) = first.expect("a hit");
            let _ = writeln!(report, "{weapon}: {dmg} {frames} {speed:?}");
            // direct-hit damage of baseq3 (g_missile.c / g_weapon.c)
            match weapon {
                WP_GAUNTLET => assert_eq!(dmg, 50),
                WP_MACHINEGUN => assert_eq!(dmg, 7),
                WP_LIGHTNING => assert_eq!(dmg, 8),
                WP_RAILGUN | WP_ROCKET_LAUNCHER | WP_BFG => assert_eq!(dmg, 100, "weapon {weapon}"),
                WP_PLASMAGUN => assert_eq!(dmg, 20),
                WP_SHOTGUN => assert!(dmg >= 50 && dmg % 10 == 0, "shotgun {dmg}"),
                _ => assert!(dmg > 0),
            }
            assert!(killed, "weapon {weapon}: frag with its obituary");
            assert_eq!(ps(ctx, 0).persistant[PERS_SCORE], weapon);
            respawn(ctx, &mut script, 1)?;
        }
        assert_eq!(ps(ctx, 0).stats[STAT_HEALTH], 100, "the shooter was never hurt");
        q3_testmaps::golden(GOLDEN, "damage_weapons", &report);
        q3_testmaps::golden(GOLDEN, "damage_weapons_frames", &script.log);
        Ok(())
    })
}

/// Armor takes two thirds of the damage (ARMOR_PROTECTION 0.66, rounded
/// up): a 100 rail on 100 armor leaves 34 armor and costs 34 health.
#[test]
fn armor_absorbs_two_thirds() -> Q3Result<()> {
    with_arena(|ctx| {
        let mut script = Script::new();
        settle(ctx, &mut script)?;
        let p = &mut native(ctx).clients[0];
        p.stats[STAT_WEAPONS] |= 1 << WP_RAILGUN;
        p.ammo[WP_RAILGUN as usize] = 10;
        native(ctx).clients[1].stats[STAT_ARMOR] = 100;
        place(ctx, 0, Vec3::new(-512.0, 0.0, 40.0))?;
        place(ctx, 1, Vec3::new(-512.0, 300.0, 40.0))?;
        for tick in 0..30 {
            let fire = if tick == 10 { BUTTON_ATTACK } else { 0 };
            let c = [cmd(ctx, 90.0, 0.0, fire, WP_RAILGUN), cmd(ctx, 270.0, 0.0, 0, WP_MACHINEGUN)];
            script.frame(ctx, c)?;
        }
        let t = ps(ctx, 1);
        assert_eq!((t.stats[STAT_HEALTH], t.stats[STAT_ARMOR]), (66, 34));
        q3_testmaps::golden(GOLDEN, "damage_armor", &script.log);
        Ok(())
    })
}

/// A rocket at one's own feet: half damage to oneself and a big push up
/// (the rocket jump); a player 64 units away takes less splash than a
/// direct hit and is pushed away.
#[test]
fn rocket_jump_and_splash() -> Q3Result<()> {
    with_arena(|ctx| {
        let mut script = Script::new();
        settle(ctx, &mut script)?;
        let p = &mut native(ctx).clients[0];
        p.stats[STAT_WEAPONS] |= 1 << WP_ROCKET_LAUNCHER;
        p.ammo[WP_ROCKET_LAUNCHER as usize] = 10;
        place(ctx, 0, Vec3::new(0.0, 0.0, 40.0))?;
        place(ctx, 1, Vec3::new(64.0, 0.0, 40.0))?;
        let mut top_vz: f32 = 0.0;
        for tick in 0..60 {
            let fire = if tick == 10 { BUTTON_ATTACK } else { 0 };
            let c = [cmd(ctx, 0.0, 89.0, fire, WP_ROCKET_LAUNCHER), cmd(ctx, 180.0, 0.0, 0, WP_MACHINEGUN)];
            script.frame(ctx, c)?;
            top_vz = top_vz.max(ps(ctx, 0).velocity[2]);
        }
        let (me, other) = (ps(ctx, 0), ps(ctx, 1));
        let self_dmg = 100 - me.stats[STAT_HEALTH];
        let splash = 100 - other.stats[STAT_HEALTH];
        assert!((20..=50).contains(&self_dmg), "self damage {self_dmg}");
        assert!(splash > self_dmg && splash < 100, "splash {splash} vs self {self_dmg}");
        assert!(top_vz > 300.0, "rocket jump pushes up: {top_vz}");
        assert!(other.origin[0] > 64.0, "splash pushes away: {:?}", other.origin);
        q3_testmaps::golden(GOLDEN, "damage_rocket_jump", &script.log);
        Ok(())
    })
}

/// Falling (PM_CrashLand thresholds on the landing speed): 700 units is a
/// far fall and costs 10, 300 a medium one and 5, 64 a short one and
/// nothing;
/// landing on a `nodamage` surface never hurts.
#[test]
fn falling_damage() -> Q3Result<()> {
    with_arena(|ctx| {
        let mut script = Script::new();
        let mut report = String::from("# drop height: health lost\n");
        settle(ctx, &mut script)?;
        for (x, height, expect) in [(-512.0, 700.0, 10), (-512.0, 300.0, 5), (-512.0, 64.0, 0), (0.0, 700.0, 0)] {
            let before = ps(ctx, 0).stats[STAT_HEALTH];
            let floor = if x == 0.0 { arena::NODAMAGE.1[2] as f32 } else { 0.0 };
            let at = Vec3::new(x, -640.0, floor + 24.125 + height);
            place(ctx, 0, at)?;
            place(ctx, 1, Vec3::new(512.0, 0.0, 40.0))?;
            for _ in 0..60 {
                let c = [cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN), cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN)];
                script.frame(ctx, c)?;
            }
            let lost = before - ps(ctx, 0).stats[STAT_HEALTH];
            let _ = writeln!(report, "{height} on {}: {lost}", if x == 0.0 { "nodamage" } else { "floor" });
            assert_eq!(lost, expect, "drop {height} at x {x}");
        }
        q3_testmaps::golden(GOLDEN, "damage_falling", &report);
        q3_testmaps::golden(GOLDEN, "damage_falling_frames", &script.log);
        Ok(())
    })
}

/// Lava hurts 30 and slime 10 per waterlevel, once a second.
#[test]
fn lava_and_slime() -> Q3Result<()> {
    with_arena(|ctx| {
        let mut script = Script::new();
        settle(ctx, &mut script)?;
        let mid = |b: ([f64; 3], [f64; 3])| v([(b.0[0] + b.1[0]) / 2.0, (b.0[1] + b.1[1]) / 2.0, 40.0]);
        place(ctx, 0, mid(arena::LAVA))?;
        place(ctx, 1, mid(arena::SLIME))?;
        let mut lava_hits = 0;
        let mut last = [100, 100];
        let mut drops = [Vec::new(), Vec::new()];
        for _ in 0..50 {
            let c = [cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN), cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN)];
            script.frame(ctx, c)?;
            for ci in 0..2 {
                let h = ps(ctx, ci).stats[STAT_HEALTH];
                if h < last[ci] {
                    drops[ci].push(last[ci] - h);
                    lava_hits += usize::from(ci == 0);
                }
                last[ci] = h;
            }
        }
        assert!(lava_hits >= 2, "lava hurt {lava_hits} times in 2.5 s");
        assert!(drops[0].iter().all(|d| d % 30 == 0), "lava drops {:?}", drops[0]);
        assert!(!drops[1].is_empty() && drops[1].iter().all(|d| d % 10 == 0), "slime drops {:?}", drops[1]);
        q3_testmaps::golden(GOLDEN, "damage_lava_slime", &script.log);
        Ok(())
    })
}

/// The jump pad throws the player up towards its target; the teleporter
/// moves a player to its destination and telefrags whoever stands there.
#[test]
fn jump_pad_teleporter_telefrag() -> Q3Result<()> {
    with_arena(|ctx| {
        let mut script = Script::new();
        settle(ctx, &mut script)?;
        let pad = arena::PAD;
        place(ctx, 0, v([(pad.0[0] + pad.1[0]) / 2.0, (pad.0[1] + pad.1[1]) / 2.0, 40.0]))?;
        place(ctx, 1, v(arena::TELE_DEST))?;
        let mut top_z: f32 = 0.0;
        for _ in 0..40 {
            let c = [cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN), cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN)];
            script.frame(ctx, c)?;
            top_z = top_z.max(ps(ctx, 0).origin[2]);
        }
        assert!(top_z > arena::PAD_TARGET[2] as f32 - 64.0, "jump pad apex {top_z}");
        let tele = arena::TELE;
        place(ctx, 0, v([(tele.0[0] + tele.1[0]) / 2.0, (tele.0[1] + tele.1[1]) / 2.0, 40.0]))?;
        let mut telefrag = false;
        for _ in 0..10 {
            let c = [cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN), cmd(ctx, 0.0, 0.0, 0, WP_MACHINEGUN)];
            script.frame(ctx, c)?;
            telefrag |= obituaries(ctx).contains(&(1, 0, MOD_TELEFRAG));
        }
        let me = ps(ctx, 0);
        let dest = v(arena::TELE_DEST);
        // TeleportPlayer sends the player on at 400 ups along the destination's facing (+y)
        assert!((me.origin[0] - dest[0]).abs() < 1.0, "teleported to {:?}", me.origin);
        assert!(me.origin[1] > dest[1] && me.origin[1] < dest[1] + 160.0, "teleported to {:?}", me.origin);
        assert!(telefrag, "telefrag obituary");
        assert_eq!(ps(ctx, 1).pm_type, PM_DEAD);
        q3_testmaps::golden(GOLDEN, "damage_pad_teleport", &script.log);
        Ok(())
    })
}
