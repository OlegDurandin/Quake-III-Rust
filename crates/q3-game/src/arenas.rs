//! Single player tournament end: the `postgame` info for the ui and the
//! victory podium (port of `code/game/g_arenas.c`, retail: no
//! MISSIONPACK).

#![allow(clippy::needless_range_loop)] // C index loops, kept for 1:1 reading

use q3_bg::*;
use q3_shared::game::SVF_BOT;
use q3_shared::math::{PITCH, ROLL, Vec3, YAW, angle_vectors_vm};
use q3_shared::state::tr_type;
use q3_shared::surfaceflags::{CONTENTS_BODY, CONTENTS_PLAYERCLIP, CONTENTS_SOLID};
use q3_shared::{ENTITYNUM_WORLD, ExecWhen, MAX_STRING_CHARS};

use crate::game::Game;
use crate::q_math::vec_to_angles;
use crate::local::SP_PODIUM_MODEL;
use crate::main::calculate_ranks;
use crate::utils::{g_add_event, g_model_index, g_set_origin, g_spawn, vectoyaw};
use crate::{GameImport, Q3Result};

/// g_arenas.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// `podium1`: the winner's model on the podium.
    pub podium1: Option<usize>,
    /// `podium2`.
    pub podium2: Option<usize>,
    /// `podium3`.
    pub podium3: Option<usize>,
}

/// `UpdateTournamentInfo`: send the `postgame` console command with the
/// player's awards and the ranking to the (local) ui.
pub fn update_tournament_info(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    // find the real player
    let mut i = 0;
    while i < g.level.maxclients {
        if g.ents[i].inuse && imp.gentity(i).r.sv_flags & SVF_BOT == 0 {
            break;
        }
        i += 1;
    }
    // this should never happen!
    if i == g.level.maxclients {
        return Ok(());
    }
    let player_client_num = i;

    calculate_ranks(g, imp)?;

    let mut msg = if g.clients[player_client_num].sess.session_team == TEAM_SPECTATOR {
        format!(
            "postgame {} {} 0 0 0 0 0 0",
            g.level.num_non_spectator_clients, player_client_num
        )
    } else {
        let cl = &g.clients[player_client_num];
        let accuracy = if cl.accuracy_shots != 0 {
            cl.accuracy_hits * 100 / cl.accuracy_shots
        } else {
            0
        };
        let ps = imp.player_state(player_client_num);
        let perfect = i32::from(ps.persistant[PERS_RANK] == 0 && ps.persistant[PERS_KILLED] == 0);
        format!(
            "postgame {} {} {} {} {} {} {} {}",
            g.level.num_non_spectator_clients,
            player_client_num,
            accuracy,
            ps.persistant[PERS_IMPRESSIVE_COUNT],
            ps.persistant[PERS_EXCELLENT_COUNT],
            ps.persistant[PERS_GAUNTLET_FRAG_COUNT],
            ps.persistant[PERS_SCORE],
            perfect
        )
    };

    // ioq3 fix: keep counting the length as entries are appended
    let mut msglen = msg.len();
    for i in 0..g.level.num_non_spectator_clients {
        let n = g.level.sorted_clients[i];
        let ps = imp.player_state(n);
        let buf = format!(" {} {} {}", n, ps.persistant[PERS_RANK], ps.persistant[PERS_SCORE]);
        msglen += buf.len();
        if msglen >= MAX_STRING_CHARS {
            break;
        }
        msg.push_str(&buf);
    }
    imp.send_console_command(ExecWhen::Append, &msg);
    Ok(())
}

/// `pad->r.currentOrigin + offset` along the axes of a body facing the
/// intermission point; sets the body's `apos.trBase`. Part of
/// `SpawnModelOnVictoryPad` and `PodiumPlacementThink`.
fn place_on_pad(g: &Game, imp: &mut dyn GameImport, body: usize, pad_origin: Vec3, offset: Vec3) {
    let vec = g.level.intermission_origin - pad_origin;
    let mut angles = vec_to_angles(vec);
    angles[PITCH] = 0.0;
    angles[ROLL] = 0.0;
    imp.gentity_mut(body).s.apos.tr_base = angles;
    let (f, r, u) = angle_vectors_vm(angles);
    let vec = pad_origin.ma(offset[0], f).ma(offset[1], r).ma(offset[2], u);
    g_set_origin(imp, body, vec);
}

/// `SpawnModelOnVictoryPad`: a copy of player `ent` standing on the
/// podium.
fn spawn_model_on_victory_pad(
    g: &mut Game,
    imp: &mut dyn GameImport,
    pad: usize,
    offset: Vec3,
    ent: usize,
    place: i32,
) -> Q3Result<Option<usize>> {
    // G_Spawn errors out instead of returning NULL
    let body = g_spawn(g, imp)?;

    let client = g.ents[ent].client;
    g.ents[body].classname = client.map(|c| g.clients[c].pers.netname.clone()).unwrap_or_default();
    g.ents[body].client = client;
    let ent_shared = *imp.gentity(ent);
    {
        let b = imp.gentity_mut(body);
        b.s = ent_shared.s;
        b.s.e_type = ET_PLAYER; // could be ET_INVISIBLE
        b.s.e_flags = 0; // clear EF_TALK, etc
        b.s.powerups = 0; // clear powerups
        b.s.loop_sound = 0; // clear lava burning
        b.s.number = body as i32;
    }
    g.ents[body].timestamp = g.level.time;
    g.ents[body].physics_object = true;
    g.ents[body].physics_bounce = 0.0; // don't bounce
    {
        let b = imp.gentity_mut(body);
        b.s.event = 0;
        b.s.pos.tr_type = tr_type::STATIONARY;
        b.s.ground_entity_num = ENTITYNUM_WORLD;
        b.s.legs_anim = LEGS_IDLE;
        b.s.torso_anim = TORSO_STAND;
        if b.s.weapon == WP_NONE {
            b.s.weapon = WP_MACHINEGUN;
        }
        if b.s.weapon == WP_GAUNTLET {
            b.s.torso_anim = TORSO_STAND2;
        }
        b.s.event = 0;
        b.r.sv_flags = ent_shared.r.sv_flags;
        b.r.mins = ent_shared.r.mins;
        b.r.maxs = ent_shared.r.maxs;
        b.r.absmin = ent_shared.r.absmin;
        b.r.absmax = ent_shared.r.absmax;
        b.r.contents = CONTENTS_BODY;
        b.r.owner_num = ent_shared.r.owner_num;
    }
    g.ents[body].clipmask = CONTENTS_SOLID | CONTENTS_PLAYERCLIP;
    g.ents[body].takedamage = false;

    let pad_origin = imp.gentity(pad).r.current_origin;
    place_on_pad(g, imp, body, pad_origin, offset);

    imp.link_entity(body);

    g.ents[body].count = place;

    Ok(Some(body))
}

/// `CelebrateStop`.
fn celebrate_stop(_g: &mut Game, imp: &mut dyn GameImport, player: usize) -> Q3Result<()> {
    let s = &mut imp.gentity_mut(player).s;
    let anim = if s.weapon == WP_GAUNTLET { TORSO_STAND2 } else { TORSO_STAND };
    s.torso_anim = ((s.torso_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | anim;
    Ok(())
}

/// `TIMER_GESTURE`.
const TIMER_GESTURE: i32 = 34 * 66 + 50;

/// `CelebrateStart`.
fn celebrate_start(g: &mut Game, imp: &mut dyn GameImport, player: usize) -> Q3Result<()> {
    let s = &mut imp.gentity_mut(player).s;
    s.torso_anim = ((s.torso_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | TORSO_GESTURE;
    g.ents[player].nextthink = g.level.time + TIMER_GESTURE;
    g.ents[player].think = Some(celebrate_stop);

    // the body shares the player's gclient_t, so the taunt goes into the
    // player's playerState as in C
    g_add_event(g, imp, player, EV_TAUNT, 0);
    Ok(())
}

/// `offsetFirst`.
const OFFSET_FIRST: Vec3 = Vec3::new(0.0, 0.0, 74.0);
/// `offsetSecond`.
const OFFSET_SECOND: Vec3 = Vec3::new(-10.0, 60.0, 54.0);
/// `offsetThird`.
const OFFSET_THIRD: Vec3 = Vec3::new(-19.0, -60.0, 45.0);

/// `PodiumPlacementThink`: keep the podium and the models in front of the
/// intermission view.
fn podium_placement_think(g: &mut Game, imp: &mut dyn GameImport, podium: usize) -> Q3Result<()> {
    g.ents[podium].nextthink = g.level.time + 100;

    let (vec, _, _) = angle_vectors_vm(g.level.intermission_angle);
    let dist = imp.cvar_variable_integer_value("g_podiumDist");
    let mut origin = g.level.intermission_origin.ma(dist as f32, vec);
    origin[2] -= imp.cvar_variable_integer_value("g_podiumDrop") as f32;
    g_set_origin(imp, podium, origin);

    let pad_origin = imp.gentity(podium).r.current_origin;
    if let Some(p) = g.arenas.podium1 {
        place_on_pad(g, imp, p, pad_origin, OFFSET_FIRST);
    }

    if let Some(p) = g.arenas.podium2 {
        place_on_pad(g, imp, p, pad_origin, OFFSET_SECOND);
    }

    if let Some(p) = g.arenas.podium3 {
        place_on_pad(g, imp, p, pad_origin, OFFSET_THIRD);
    }
    Ok(())
}

/// `SpawnPodium`.
fn spawn_podium(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<usize> {
    let podium = g_spawn(g, imp)?;

    g.ents[podium].classname = "podium".to_owned();
    g.ents[podium].clipmask = CONTENTS_SOLID;
    let modelindex = g_model_index(imp, SP_PODIUM_MODEL)?;
    {
        let p = imp.gentity_mut(podium);
        p.s.e_type = ET_GENERAL;
        p.s.number = podium as i32;
        p.r.contents = CONTENTS_SOLID;
        p.s.modelindex = modelindex;
    }

    let (vec, _, _) = angle_vectors_vm(g.level.intermission_angle);
    let dist = imp.cvar_variable_integer_value("g_podiumDist");
    let mut origin = g.level.intermission_origin.ma(dist as f32, vec);
    origin[2] -= imp.cvar_variable_integer_value("g_podiumDrop") as f32;
    g_set_origin(imp, podium, origin);

    let vec = g.level.intermission_origin - imp.gentity(podium).r.current_origin;
    imp.gentity_mut(podium).s.apos.tr_base[YAW] = vectoyaw(vec);
    imp.link_entity(podium);

    g.ents[podium].think = Some(podium_placement_think);
    g.ents[podium].nextthink = g.level.time + 100;
    Ok(podium)
}

/// `SpawnModelsOnVictoryPads`.
pub fn spawn_models_on_victory_pads(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    g.arenas.podium1 = None;
    g.arenas.podium2 = None;
    g.arenas.podium3 = None;

    let podium = spawn_podium(g, imp)?;

    let c = g.level.sorted_clients[0];
    let rank = imp.player_state(c).persistant[PERS_RANK] & !RANK_TIED_FLAG;
    if let Some(player) = spawn_model_on_victory_pad(g, imp, podium, OFFSET_FIRST, c, rank)? {
        g.ents[player].nextthink = g.level.time + 2000;
        g.ents[player].think = Some(celebrate_start);
        g.arenas.podium1 = Some(player);
    }

    let c = g.level.sorted_clients[1];
    let rank = imp.player_state(c).persistant[PERS_RANK] & !RANK_TIED_FLAG;
    if let Some(player) = spawn_model_on_victory_pad(g, imp, podium, OFFSET_SECOND, c, rank)? {
        g.arenas.podium2 = Some(player);
    }

    if g.level.num_non_spectator_clients > 2 {
        let c = g.level.sorted_clients[2];
        let rank = imp.player_state(c).persistant[PERS_RANK] & !RANK_TIED_FLAG;
        if let Some(player) = spawn_model_on_victory_pad(g, imp, podium, OFFSET_THIRD, c, rank)? {
            g.arenas.podium3 = Some(player);
        }
    }
    Ok(())
}

/// `Svcmd_AbortPodium_f`.
pub fn svcmd_abort_podium_f(g: &mut Game, _imp: &mut dyn GameImport) {
    if g.cv.g_gametype.integer != GT_SINGLE_PLAYER {
        return;
    }

    if let Some(p) = g.arenas.podium1 {
        g.ents[p].nextthink = g.level.time;
        g.ents[p].think = Some(celebrate_stop);
    }
}

