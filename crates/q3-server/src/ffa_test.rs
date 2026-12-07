//! Exercise two human client slots through GAME_CLIENT_* on a retail BSP.
use crate::{Server, UserCmd};
use q3_bg::*;
use q3_common::common::Common;
use q3_common::cvar::Cvars;
use q3_common::fs::{FileSystem, FsConfig};
use q3_shared::math::Vec3;

#[test]
fn native_ffa_pickup_frag_and_respawn() -> q3_common::error::Q3Result<()> {
    with_match("q3dm17", "2", |ctx| {
        let pad = ctx
            .sv
            .sv
            .game_data
            .native
            .as_ref()
            .unwrap()
            .entities
            .iter()
            .find(|e| e.s.e_type == ET_PUSH_TRIGGER && e.s.origin2[2] > 0.)
            .unwrap()
            .r;
        place(ctx, 0, (pad.absmin + pad.absmax) * 0.5)?;
        ctx.frame(50)?;
        ctx.client_think(
            0,
            &UserCmd {
                server_time: ctx.sv.time,
                weapon: WP_MACHINEGUN as u8,
                ..Default::default()
            },
        )?;
        assert!(ctx.sv.native_player_state(0).unwrap().velocity[2] > 100., "jump pad");
        fight(ctx, WP_RAILGUN)?;
        assert_ne!(
            ctx.sv.native_player_state(0).unwrap().stats[STAT_WEAPONS] & (1 << WP_RAILGUN),
            0
        );
        assert_eq!(ctx.sv.native_player_state(0).unwrap().persistant[PERS_SCORE], 1);
        assert_eq!(ctx.sv.native_player_state(1).unwrap().pm_type, PM_DEAD);
        for _ in 0..36 {
            ctx.frame(50)?;
        }
        ctx.client_think(
            1,
            &UserCmd {
                server_time: ctx.sv.time,
                buttons: BUTTON_ATTACK,
                weapon: WP_MACHINEGUN as u8,
                ..Default::default()
            },
        )?;
        let ps = ctx.sv.native_player_state(1).unwrap();
        assert_eq!(ps.pm_type, PM_NORMAL);
        assert_eq!(ps.persistant[PERS_SPAWN_COUNT], 2);
        fight(ctx, WP_ROCKET_LAUNCHER)?;
        assert_eq!(ctx.sv.native_player_state(0).unwrap().persistant[PERS_SCORE], 2);
        for _ in 0..24 {
            ctx.frame(50)?;
        }
        assert_eq!(ctx.sv.native_player_state(0).unwrap().pm_type, PM_INTERMISSION);
        Ok(())
    })
}

fn with_match(
    map: &str,
    limit: &str,
    run: impl FnOnce(&mut crate::Ctx<'_>) -> q3_common::error::Q3Result<()>,
) -> q3_common::error::Q3Result<()> {
    with_mode(map, limit, "0", run)
}

fn with_mode(
    map: &str,
    limit: &str,
    gametype: &str,
    run: impl FnOnce(&mut crate::Ctx<'_>) -> q3_common::error::Q3Result<()>,
) -> q3_common::error::Q3Result<()> {
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
    if !base.join("baseq3/pak0.pk3").is_file() {
        return Ok(());
    }
    let mut vars = Cvars::new();
    for (name, value) in [
        ("vm_game", "0"),
        ("sv_pure", "0"),
        ("sv_maxclients", "3"),
        ("g_log", ""),
        ("fraglimit", limit),
        ("capturelimit", limit),
        ("g_gametype", gametype),
    ] {
        vars.set(name, value);
    }
    let home = std::env::temp_dir().join(format!("q3-ffa-{map}-{limit}-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let fs = FileSystem::new(
        &mut vars,
        &FsConfig {
            base_path: base.to_string_lossy().into_owned(),
            home_path: home.to_string_lossy().into_owned(),
        },
    )?;
    let mut com = Common::new(vars, fs);
    let mut sv = Server::new(&mut com);
    sv.register_baseq3_game();
    sv.with_ctx(&mut com, |ctx| {
        ctx.spawn_server(map, false)?;
        for ci in 0..2 {
            ctx.sv.clients[ci].userinfo = format!("\\name\\player{ci}");
            assert!(ctx.game_client_connect(ci, true, false)?.is_none());
            ctx.client_enter_world(ci, None)?;
        }
        run(ctx)
    })?;
    std::fs::remove_dir_all(home).unwrap();
    Ok(())
}

fn place(ctx: &mut crate::Ctx<'_>, client: usize, origin: Vec3) -> q3_common::error::Q3Result<()> {
    let data = ctx.sv.sv.game_data.native.as_mut().unwrap();
    data.clients[client].origin = origin;
    data.clients[client].velocity = Vec3::ZERO;
    data.clients[client].delta_angles = [0; 3];
    data.entities[client].r.current_origin = origin;
    ctx.link_entity(client as i32)
}

/// Place the players on a real weapon platform. Usercmds perform pickup, selection and firing.
fn fight(ctx: &mut crate::Ctx<'_>, weapon: i32) -> q3_common::error::Q3Result<()> {
    let index = items::item_index(bg_find_item_for_weapon(weapon)?) as i32;
    let data = ctx.sv.sv.game_data.native.as_ref().unwrap();
    let gun = data
        .entities
        .iter()
        .find(|e| e.s.e_type == ET_ITEM && e.s.modelindex == index)
        .unwrap()
        .r
        .current_origin;
    place(ctx, 0, gun + Vec3([0., 0., 10.]))?;
    place(ctx, 1, gun + Vec3([0., 90., 10.]))?;
    for frame in 0..85 {
        ctx.frame(50)?;
        let cmd = UserCmd {
            server_time: ctx.sv.time,
            angles: [0, 16384, 0],
            weapon: weapon as u8,
            buttons: if frame > 2 { BUTTON_ATTACK } else { 0 },
            ..Default::default()
        };
        ctx.client_think(0, &cmd)?;
        if ctx.sv.native_player_state(1).unwrap().pm_type == PM_DEAD {
            break;
        }
    }
    Ok(())
}

#[test]
fn q3dm6_native_weapon_frags() -> q3_common::error::Q3Result<()> {
    with_match("q3dm6", "9", |ctx| {
        let plasma = items::item_index(bg_find_item_for_weapon(WP_PLASMAGUN)?) as i32;
        let platform = ctx
            .sv
            .sv
            .game_data
            .native
            .as_ref()
            .unwrap()
            .entities
            .iter()
            .find(|e| e.s.e_type == ET_ITEM && e.s.modelindex == plasma)
            .unwrap()
            .r
            .current_origin;
        for weapon in 1..=9 {
            let ps = &mut ctx.sv.sv.game_data.native.as_mut().unwrap().clients[0];
            ps.stats[STAT_WEAPONS] |= 1 << weapon;
            ps.ammo[weapon as usize] = 200;
            let position = platform + Vec3([0., 0., 10.]);
            place(ctx, 0, position)?;
            place(
                ctx,
                1,
                position + Vec3([0., if weapon == WP_GAUNTLET { 39. } else { 100. }, 0.]),
            )?;
            for tick in 0..140 {
                ctx.frame(50)?;
                ctx.client_think(
                    0,
                    &UserCmd {
                        server_time: ctx.sv.time,
                        angles: [0, 16384, 0],
                        weapon: weapon as u8,
                        buttons: if tick > 10 { BUTTON_ATTACK } else { 0 },
                        ..Default::default()
                    },
                )?;
                if ctx.sv.native_player_state(1).unwrap().pm_type == PM_DEAD {
                    break;
                }
            }
            assert_eq!(
                ctx.sv.native_player_state(0).unwrap().persistant[PERS_SCORE],
                weapon,
                "weapon {weapon}"
            );
            assert!(
                ctx.sv
                    .sv
                    .game_data
                    .native
                    .as_ref()
                    .unwrap()
                    .entities
                    .iter()
                    .any(|e| e.s.e_type == ET_EVENTS + EV_OBITUARY
                        && e.s.other_entity_num == 1
                        && e.s.other_entity_num2 == 0
                        && e.s.event_parm
                            == [
                                MOD_UNKNOWN,
                                MOD_GAUNTLET,
                                MOD_MACHINEGUN,
                                MOD_SHOTGUN,
                                MOD_GRENADE,
                                MOD_ROCKET,
                                MOD_LIGHTNING,
                                MOD_RAILGUN,
                                MOD_PLASMA,
                                MOD_BFG
                            ][weapon as usize])
            );
            if weapon < 9 {
                for _ in 0..36 {
                    ctx.frame(50)?;
                }
                ctx.client_think(
                    1,
                    &UserCmd {
                        server_time: ctx.sv.time,
                        buttons: BUTTON_ATTACK,
                        weapon: WP_MACHINEGUN as u8,
                        ..Default::default()
                    },
                )?;
                assert_eq!(ctx.sv.native_player_state(1).unwrap().pm_type, PM_NORMAL);
            }
        }
        for _ in 0..25 {
            ctx.frame(50)?;
        }
        assert_eq!(ctx.sv.native_player_state(0).unwrap().pm_type, PM_INTERMISSION);
        Ok(())
    })
}

#[test]
fn q3dm7_trigger_opens_and_closes_door() -> q3_common::error::Q3Result<()> {
    with_match("q3dm7", "0", |ctx| {
        let models = &ctx.sv.sv.game_data.native.as_ref().unwrap().entities;
        let door = models
            .iter()
            .position(|e| e.s.e_type == ET_MOVER && e.s.modelindex == 5)
            .unwrap();
        let trigger = models
            .iter()
            .find(|e| e.r.bmodel != 0 && e.s.modelindex == 2)
            .unwrap()
            .r;
        let closed = models[door].r.current_origin;
        place(ctx, 0, (trigger.absmin + trigger.absmax) * 0.5)?;
        ctx.frame(50)?;
        ctx.client_think(
            0,
            &UserCmd {
                server_time: ctx.sv.time,
                weapon: WP_MACHINEGUN as u8,
                ..Default::default()
            },
        )?;
        for _ in 0..15 {
            ctx.frame(50)?;
        }
        let open = ctx.sv.sv.game_data.native.as_ref().unwrap().entities[door]
            .r
            .current_origin;
        assert!(open[2] < closed[2] - 16., "door at {open:?}, before {closed:?}");
        for _ in 0..100 {
            ctx.frame(50)?;
        }
        assert_eq!(
            ctx.sv.sv.game_data.native.as_ref().unwrap().entities[door]
                .r
                .current_origin,
            closed
        );
        let models = &ctx.sv.sv.game_data.native.as_ref().unwrap().entities;
        let button = models
            .iter()
            .find(|e| e.s.e_type == ET_MOVER && e.s.modelindex == 7)
            .unwrap()
            .r;
        let second = models
            .iter()
            .position(|e| e.s.e_type == ET_MOVER && e.s.modelindex == 6)
            .unwrap();
        let initial = models[second].r.current_origin;
        let mut start = (button.absmin + button.absmax) * 0.5;
        start[0] = button.absmin[0] - 18.;
        place(ctx, 0, start)?;
        for _ in 0..24 {
            ctx.frame(50)?;
            ctx.client_think(
                0,
                &UserCmd {
                    server_time: ctx.sv.time,
                    forwardmove: 127,
                    weapon: WP_MACHINEGUN as u8,
                    ..Default::default()
                },
            )?;
        }
        let opened = ctx.sv.sv.game_data.native.as_ref().unwrap().entities[second]
            .r
            .current_origin;
        assert!(opened[1] > initial[1] + 16., "button failed to open door {second}");
        Ok(())
    })
}

#[test]
fn q3dm19_bobbing_platform_carries_player() -> q3_common::error::Q3Result<()> {
    with_match("q3dm19", "0", |ctx| {
        let models = &ctx.sv.sv.game_data.native.as_ref().unwrap().entities;
        let platform = models
            .iter()
            .position(|e| e.s.e_type == ET_MOVER && e.s.modelindex == 7)
            .unwrap();
        let mover = models[platform];
        assert!(
            models
                .iter()
                .any(|e| e.s.e_type == ET_MOVER && e.s.modelindex == 2 && e.s.modelindex2 > 0)
        );
        let mut start = (mover.r.absmin + mover.r.absmax) * 0.5;
        start[2] = mover.r.absmax[2] + 64.;
        let feet = ctx.trace(
            start,
            Vec3([-15., -15., -24.]),
            Vec3([15., 15., 32.]),
            start - Vec3([0., 0., 500.]),
            0,
            MASK_PLAYERSOLID,
            false,
        )?;
        assert_eq!(feet.entity_num, platform as i32);
        start = feet.endpos;
        place(ctx, 0, start)?;
        let mut rode = false;
        for _ in 0..15 {
            ctx.client_think(
                0,
                &UserCmd {
                    server_time: ctx.sv.time,
                    weapon: WP_MACHINEGUN as u8,
                    ..Default::default()
                },
            )?;
            let data = ctx.sv.sv.game_data.native.as_ref().unwrap();
            let player = data.clients[0];
            let before = data.entities[platform].r.current_origin;
            ctx.frame(50)?;
            if player.ground_entity_num == platform as i32 {
                let data = ctx.sv.sv.game_data.native.as_ref().unwrap();
                let delta = data.entities[platform].r.current_origin - before;
                assert!((data.clients[0].origin - player.origin - delta).length() < 0.01);
                rode |= delta.length() > 1.;
            }
        }
        assert!(rode, "player did not ride the elevator");
        Ok(())
    })
}

#[test]
fn grenade_bounces_then_explodes_on_fuse() -> q3_common::error::Q3Result<()> {
    with_match("q3dm6", "0", |ctx| {
        let index = items::item_index(bg_find_item_for_weapon(WP_PLASMAGUN)?) as i32;
        let platform = ctx
            .sv
            .sv
            .game_data
            .native
            .as_ref()
            .unwrap()
            .entities
            .iter()
            .find(|e| e.s.e_type == ET_ITEM && e.s.modelindex == index)
            .unwrap()
            .r
            .current_origin;
        place(ctx, 0, platform + Vec3([0., 0., 12.]))?;
        let data = ctx.sv.sv.game_data.native.as_mut().unwrap();
        data.clients[0].stats[STAT_WEAPONS] |= 1 << WP_GRENADE_LAUNCHER;
        data.clients[0].ammo[WP_GRENADE_LAUNCHER as usize] = 1;
        let mut launch = None;
        let mut bounced = false;
        for tick in 0..100 {
            ctx.frame(50)?;
            ctx.client_think(
                0,
                &UserCmd {
                    server_time: ctx.sv.time,
                    angles: [15000, 0, 0],
                    weapon: WP_GRENADE_LAUNCHER as u8,
                    buttons: if tick == 15 { BUTTON_ATTACK } else { 0 },
                    ..Default::default()
                },
            )?;
            let entities = &ctx.sv.sv.game_data.native.as_ref().unwrap().entities;
            if launch.is_none() {
                if let Some((id, _)) = entities
                    .iter()
                    .enumerate()
                    .find(|(_, e)| e.s.e_type == ET_MISSILE && e.s.weapon == WP_GRENADE_LAUNCHER)
                {
                    launch = Some((id, ctx.sv.time));
                }
            }
            if let Some((id, start)) = launch {
                let s = entities[id].s;
                bounced |= s.event & !EV_EVENT_BITS == EV_GRENADE_BOUNCE;
                if s.e_type == ET_GENERAL && s.event & !EV_EVENT_BITS == EV_MISSILE_MISS {
                    assert!(bounced);
                    assert_eq!(ctx.sv.time - start, 2500);
                    return Ok(());
                }
            }
        }
        panic!("grenade fuse did not expire after launch {launch:?}");
    })
}

#[test]
fn q3ctf1_native_flag_recovery_and_capturelimit() -> q3_common::error::Q3Result<()> {
    with_mode("q3ctf1", "1", "4", |ctx| {
        for (i, team) in ["red", "blue"].into_iter().enumerate() {
            // ClientSpawn's ClientThink sees the zeroed usercmd of
            // client_enter_world(.., None) and returns before SpectatorThink
            // (as in C), so check the team rather than pm_type
            assert_eq!(ctx.sv.native_player_state(i).unwrap().persistant[PERS_TEAM], TEAM_SPECTATOR);
            ctx.execute_client_command(i, &format!("team {team}"), true)?;
        }
        let red = ctx.sv.native_player_state(0).unwrap().origin;
        let blue = ctx.sv.native_player_state(1).unwrap().origin;
        assert!(red[1] < 0. && blue[1] > 0., "team spawns: {red:?} and {blue:?}");
        let flag = |ctx: &crate::Ctx<'_>, tag, dropped| {
            let item = items::item_index(bg_find_item_for_powerup(tag).unwrap()) as i32;
            ctx.sv
                .sv
                .game_data
                .native
                .as_ref()
                .unwrap()
                .entities
                .iter()
                .find(|e| {
                    e.s.e_type == ET_ITEM
                        && e.s.modelindex == item
                        && e.s.modelindex2 == i32::from(dropped)
                        && e.r.contents != 0
                })
                .unwrap()
                .r
                .current_origin
        };
        let touch = |ctx: &mut crate::Ctx<'_>, ci, pos| {
            place(ctx, ci, pos)?;
            ctx.frame(50)?;
            ctx.client_think(
                ci,
                &UserCmd {
                    server_time: ctx.sv.time,
                    weapon: WP_MACHINEGUN as u8,
                    ..Default::default()
                },
            )
        };
        let red_base = flag(ctx, PW_REDFLAG, false);
        let blue_base = flag(ctx, PW_BLUEFLAG, false);
        touch(ctx, 1, red_base)?;
        touch(ctx, 0, blue_base)?;
        assert_eq!(ctx.sv.sv.configstrings[CS_FLAGSTATUS], "11");
        place(ctx, 1, blue)?;
        touch(ctx, 0, red_base)?;
        assert_eq!(ctx.sv.native_player_state(0).unwrap().persistant[PERS_CAPTURES], 0);
        // Fire down the base corridor at the opposing carrier.
        let start = blue_base + Vec3([0., -180., 10.]);
        place(ctx, 0, start)?;
        place(ctx, 1, start + Vec3([0., 160., 0.]))?;
        for _ in 0..100 {
            ctx.frame(50)?;
            ctx.client_think(
                0,
                &UserCmd {
                    server_time: ctx.sv.time,
                    angles: [0, 16384, 0],
                    weapon: WP_MACHINEGUN as u8,
                    buttons: BUTTON_ATTACK,
                    ..Default::default()
                },
            )?;
            if ctx.sv.native_player_state(1).unwrap().pm_type == PM_DEAD {
                break;
            }
        }
        assert_eq!(ctx.sv.native_player_state(1).unwrap().pm_type, PM_DEAD);
        assert_eq!(ctx.sv.sv.configstrings[CS_FLAGSTATUS], "21");
        let dropped = flag(ctx, PW_REDFLAG, true);
        let before = ctx.sv.native_player_state(0).unwrap().persistant[PERS_SCORE];
        touch(ctx, 0, dropped)?;
        assert_eq!(ctx.sv.sv.configstrings[CS_FLAGSTATUS], "01");
        assert_eq!(
            ctx.sv.native_player_state(0).unwrap().persistant[PERS_SCORE],
            before + 1
        );
        touch(ctx, 0, red_base)?;
        let p = ctx.sv.native_player_state(0).unwrap().persistant;
        // ioq3 fix in Team_TouchOurFlag: the capturer gets no assist bonus
        // for his own return (retail: assist 1, score before + 7)
        assert_eq!(p[PERS_ASSIST_COUNT], 0);
        assert_eq!((p[PERS_CAPTURES], p[PERS_SCORE]), (1, before + 6));
        assert_eq!(ctx.sv.sv.configstrings[CS_FLAGSTATUS], "00");
        assert_eq!(ctx.sv.sv.configstrings[CS_SCORES1], "1");
        assert_eq!(ctx.sv.sv.configstrings[CS_SCORES2], "0");
        for _ in 0..24 {
            ctx.frame(50)?;
        }
        assert_eq!(ctx.sv.native_player_state(0).unwrap().pm_type, PM_INTERMISSION);
        Ok(())
    })
}

#[test]
fn native_team_votes_and_sessions_survive_map_change() -> q3_common::error::Q3Result<()> {
    with_mode("q3dm6", "5", "3", |ctx| {
        ctx.execute_client_command(0, "team red", true)?;
        ctx.execute_client_command(1, "team red", true)?;
        ctx.execute_client_command(0, "callvote fraglimit 12", true)?;
        // Cmd_CallVote_f quotes the value: `"%s \"%s\""`
        assert_eq!(ctx.sv.sv.configstrings[CS_VOTE_STRING], "fraglimit \"12\"");
        ctx.execute_client_command(0, "vote yes", true)?;
        assert_eq!(ctx.sv.sv.configstrings[CS_VOTE_YES], "1");
        ctx.execute_client_command(1, "vote yes", true)?;
        ctx.execute_client_command(0, "callteamvote leader 1", true)?;
        ctx.execute_client_command(1, "teamvote yes", true)?;
        ctx.frame(50)?;
        assert!(ctx.sv.sv.configstrings[CS_VOTE_TIME].is_empty());
        assert!(ctx.sv.sv.configstrings[CS_TEAMVOTE_TIME].is_empty());
        ctx.spawn_server("q3dm7", false)?;
        for i in 0..2 {
            ctx.client_enter_world(i, None)?;
            assert_eq!(ctx.sv.native_player_state(i).unwrap().persistant[PERS_TEAM], TEAM_RED);
        }
        let stored = ctx.com.cvars.variable_string("session1");
        assert_eq!(stored.split_whitespace().last(), Some("1"), "team leader saved");
        ctx.com.cvars.set("g_gametype", "4");
        ctx.spawn_server("q3ctf1", false)?;
        ctx.client_enter_world(1, None)?;
        assert_eq!(
            ctx.sv.native_player_state(1).unwrap().persistant[PERS_TEAM],
            TEAM_SPECTATOR
        );
        Ok(())
    })
}

#[test]
fn native_spectator_follows_and_rejoins_without_inheriting_score() -> q3_common::error::Q3Result<()> {
    with_match("q3dm17", "5", |ctx| {
        ctx.execute_client_command(1, "team spectator", true)?;
        ctx.execute_client_command(1, "follow 0", true)?;
        ctx.sv.sv.game_data.native.as_mut().unwrap().clients[0].persistant[PERS_SCORE] = 4;
        ctx.frame(50)?;
        let observed = ctx.sv.native_player_state(1).unwrap();
        assert_ne!(observed.pm_flags & PMF_FOLLOW, 0);
        assert_eq!(observed.client_num, 0);
        assert_eq!(observed.persistant[PERS_SCORE], 4);
        // Cmd_Team_f allows one team switch per 5 seconds
        for _ in 0..100 {
            ctx.frame(50)?;
        }
        ctx.execute_client_command(1, "team free", true)?;
        ctx.frame(50)?;
        let joined = ctx.sv.native_player_state(1).unwrap();
        assert_eq!(
            (joined.pm_type, joined.client_num, joined.persistant[PERS_SCORE]),
            (PM_NORMAL, 1, 0)
        );
        Ok(())
    })
}

#[test]
fn q3dm2_split_door_moves_both_halves() -> q3_common::error::Q3Result<()> {
    with_match("q3dm2", "0", |ctx| {
        let entities = &ctx.sv.sv.game_data.native.as_ref().unwrap().entities;
        let door = [1, 2].map(|model| {
            entities
                .iter()
                .position(|e| e.s.e_type == ET_MOVER && e.s.modelindex == model)
                .unwrap()
        });
        let brush = entities[door[0]].r;
        let mut start = (brush.absmin + brush.absmax) * 0.5;
        let thickness = brush.absmax - brush.absmin;
        let axis = if thickness[0] < thickness[1] { 0 } else { 1 };
        start[axis] = brush.absmin[axis] - 35.;
        place(ctx, 0, start)?;
        ctx.frame(50)?;
        ctx.client_think(
            0,
            &UserCmd {
                server_time: ctx.sv.time,
                weapon: WP_MACHINEGUN as u8,
                ..Default::default()
            },
        )?;
        for _ in 0..15 {
            ctx.frame(50)?;
        }
        let entities = &ctx.sv.sv.game_data.native.as_ref().unwrap().entities;
        let a = entities[door[0]].r.current_origin;
        let b = entities[door[1]].r.current_origin;
        assert!(a[0] > 16. && b[0] < -16., "split door {a:?}, {b:?}");
        Ok(())
    })
}

#[test]
fn angular_movers_update_server_collision_pose() -> q3_common::error::Q3Result<()> {
    for (map, model, axis) in [("q3dm11", 6, 1), ("q3dm15", 12, 2)] {
        with_match(map, "0", |ctx| {
            let entities = &ctx.sv.sv.game_data.native.as_ref().unwrap().entities;
            let brush = entities
                .iter()
                .position(|e| e.s.e_type == ET_MOVER && e.s.modelindex == model)
                .unwrap();
            let start = entities[brush].r.current_angles;
            for _ in 0..7 {
                ctx.frame(50)?;
            }
            let end = ctx.sv.sv.game_data.native.as_ref().unwrap().entities[brush];
            let angle = bg_evaluate_trajectory(&end.s.apos, ctx.sv.time)?;
            assert!((end.r.current_angles - angle).length() < 0.01);
            assert!((angle[axis] - start[axis]).abs() > 2.);
            Ok(())
        })?;
    }
    Ok(())
}

fn write_train_route(ctx: &mut crate::Ctx<'_>) {
    // Keep retail geometry and append an entity lump with a two-stop route.
    let mut bsp = ctx.com.fs.read_file("maps/q3dm2.bsp").unwrap();
    let offset = i32::from_le_bytes(bsp[8..12].try_into().unwrap()) as usize;
    let size = i32::from_le_bytes(bsp[12..16].try_into().unwrap()) as usize;
    let source = std::str::from_utf8(&bsp[offset..offset + size])
        .unwrap()
        .trim_end_matches('\0');
    let mut entities = source.replacen(
        "\"classname\" \"func_door\"\n\"team\" \"stephanie\"",
        "\"classname\" \"func_train\"\n\"target\" \"station_a\"",
        1,
    );
    assert!(entities.contains("func_train"));
    entities.push_str(
        r#"
{ "classname" "path_corner" "targetname" "station_a" "target" "station_b" "origin" "0 0 0" "speed" "100" "wait" "1" }
{ "classname" "path_corner" "targetname" "station_b" "target" "station_a" "origin" "40 0 0" "speed" "100" "wait" "1" }
"#,
    );
    entities.push('\0');
    let end = bsp.len() as i32;
    bsp[8..12].copy_from_slice(&end.to_le_bytes());
    bsp[12..16].copy_from_slice(&(entities.len() as i32).to_le_bytes());
    bsp.extend_from_slice(entities.as_bytes());
    ctx.com.fs.write_file("maps/train_route_test.bsp", &bsp);
}

#[test]
fn train_waits_and_loops_between_path_corners() -> q3_common::error::Q3Result<()> {
    with_match("q3dm2", "7", |ctx| {
        write_train_route(ctx);
        ctx.com.cvars.set("bot_enable", "0");
        ctx.spawn_server("train_route_test", false)?;
        let data = ctx.sv.sv.game_data.native.as_ref().unwrap();
        let train = data
            .entities
            .iter()
            .position(|e| e.s.e_type == ET_MOVER && e.s.modelindex == 1)
            .unwrap();
        let mut at_end = 0;
        let mut returned = false;
        for _ in 0..65 {
            ctx.frame(50)?;
            let pos = ctx.sv.sv.game_data.native.as_ref().unwrap().entities[train]
                .r
                .current_origin;
            if pos[0] == 40. {
                at_end += 1;
            }
            if at_end > 0 && pos[0] == 0. {
                returned = true;
            }
        }
        assert!(at_end >= 19 && returned, "wait frames={at_end}, returned={returned}");
        Ok(())
    })
}

#[test]
fn native_tournament_promotes_waiting_spectator() -> q3_common::error::Q3Result<()> {
    with_mode("q3tourney3", "3", "1", |ctx| {
        assert!(ctx.game_client_connect(2, true, false)?.is_none());
        ctx.client_enter_world(2, None)?;
        // pm_type stays unset until the first usercmd (as in C): check the team
        assert_eq!(ctx.sv.native_player_state(2).unwrap().persistant[PERS_TEAM], TEAM_SPECTATOR);
        ctx.execute_client_command(2, "team free", true)?;
        assert_eq!(ctx.sv.native_player_state(2).unwrap().persistant[PERS_TEAM], TEAM_SPECTATOR);
        ctx.frame(50)?;
        ctx.execute_client_command(1, "team spectator", true)?;
        ctx.frame(50)?;
        // SpectatorThink sets PM_SPECTATOR on the next usercmd
        let cmd = UserCmd {
            server_time: ctx.sv.time,
            ..Default::default()
        };
        ctx.client_think(1, &cmd)?;
        assert_eq!(ctx.sv.native_player_state(2).unwrap().pm_type, PM_NORMAL);
        assert_eq!(ctx.sv.native_player_state(1).unwrap().pm_type, PM_SPECTATOR);
        Ok(())
    })
}

#[test]
fn native_tdm_frag_counts_for_team() -> q3_common::error::Q3Result<()> {
    with_mode("q3dm17", "1", "3", |ctx| {
        ctx.execute_client_command(0, "team red", true)?;
        ctx.execute_client_command(1, "team blue", true)?;
        fight(ctx, WP_RAILGUN)?;
        assert_eq!(ctx.sv.native_player_state(0).unwrap().persistant[PERS_SCORE], 1);
        assert_eq!(ctx.sv.sv.configstrings[CS_SCORES1], "1");
        assert_eq!(ctx.sv.sv.configstrings[CS_SCORES2], "0");
        for _ in 0..24 {
            ctx.frame(50)?;
        }
        assert_eq!(ctx.sv.native_player_state(0).unwrap().pm_type, PM_INTERMISSION);
        Ok(())
    })
}

/// Runs the console commands the game queued (`trap_SendConsoleCommand`):
/// server operator commands, else game console commands (`Cbuf_Execute`).
fn run_console_commands(ctx: &mut crate::Ctx<'_>) -> q3_common::error::Q3Result<()> {
    while let Some(line) = ctx.com.cbuf.next_line() {
        ctx.com.tokenize(&line);
        let name = ctx.com.args.argv(0).to_owned();
        if name.is_empty() {
            continue;
        }
        if !ctx.execute_operator_command(&name)? {
            ctx.game_command()?;
        }
    }
    Ok(())
}

/// As in C, `G_CheckMinimumPlayers` adds bots with an `addbot random`
/// console command and removes them with `clientkick`, so the test runs
/// the command buffer between frames.
#[test]
fn minimum_players_fills_an_empty_slot_then_yields_to_humans() -> q3_common::error::Q3Result<()> {
    with_match("q3dm17", "8", |ctx| {
        ctx.execute_client_command(1, "team spectator", true)?;
        ctx.com.cvars.set("bot_minplayers", "2");
        for _ in 0..210 {
            ctx.frame(50)?;
            run_console_commands(ctx)?;
        }
        assert_ne!(
            ctx.sv.sv.game_data.native.as_ref().unwrap().entities[2].r.sv_flags & q3_shared::game::SVF_BOT,
            0
        );
        ctx.execute_client_command(1, "team free", true)?;
        for _ in 0..210 {
            ctx.frame(50)?;
            run_console_commands(ctx)?;
        }
        assert_eq!(
            ctx.sv.sv.game_data.native.as_ref().unwrap().entities[2].r.sv_flags & q3_shared::game::SVF_BOT,
            0
        );
        Ok(())
    })
}

#[path = "../tests/parity/mod.rs"]
mod parity;
