//! CTF team objectives and base defense assignments.
use crate::GameImport;
use crate::game::Game;
use crate::local::{ClientConnected, FL_DROPPED_ITEM};
use q3_bg::*;
use q3_botlib::aas::TFL_DEFAULT;
use q3_botlib::ai::goal::BotGoal;
use q3_shared::math::Vec3;

#[derive(Debug, Default)]
pub struct State {}

fn entity_goal(imp: &mut dyn GameImport, i: usize) -> Option<BotGoal> {
    let origin = imp.gentity(i).r.current_origin;
    let area = imp.bot_reachability_area(origin, 1);
    (area > 0).then_some(BotGoal {
        entitynum: i as i32,
        origin,
        areanum: area,
        mins: Vec3([-16.; 3]),
        maxs: Vec3([16.; 3]),
        ..Default::default()
    })
}

pub fn ctf_goal(g: &Game, imp: &mut dyn GameImport, ci: usize) -> Option<BotGoal> {
    let red = g.clients[ci].sess.session_team == TEAM_RED;
    let (own, enemy, own_name, enemy_name) = if red {
        (PW_REDFLAG, PW_BLUEFLAG, "Red Flag", "Blue Flag")
    } else {
        (PW_BLUEFLAG, PW_REDFLAG, "Blue Flag", "Red Flag")
    };
    let home = imp.bot_get_level_item_goal(-1, own_name)?;
    let carrying = imp.player_state(ci).powerups[enemy as usize] != 0;
    let dropped = |tag: i32| {
        g.ents[..g.level.num_entities].iter().enumerate().find_map(|(i, e)| {
            (e.inuse
                && !e.free_after_event
                && e.flags & FL_DROPPED_ITEM != 0
                && e.item.is_some_and(|it| it.gi_type == IT_TEAM && it.gi_tag == tag))
            .then_some(i)
        })
    };
    if let Some(flag) = dropped(own) {
        return entity_goal(imp, flag);
    }
    if carrying {
        return Some(home);
    }
    let team = g.clients[ci].sess.session_team;
    let mut teammates = Vec::new();
    let mut carrier = None;
    let mut enemy_carrier = None;
    for i in 0..g.level.maxclients {
        if g.clients[i].pers.connected != ClientConnected::Connected {
            continue;
        }
        let ps = imp.player_state(i);
        if g.clients[i].sess.session_team == team {
            teammates.push(i);
            if ps.powerups[enemy as usize] != 0 {
                carrier = Some(i);
            }
        } else if ps.powerups[own as usize] != 0 {
            enemy_carrier = Some(i);
        }
    }
    if teammates.len() > 1 {
        let mut travel = Vec::with_capacity(teammates.len());
        for i in teammates {
            let origin = imp.player_state(i).origin;
            let area = imp.bot_reachability_area(origin, 1);
            let t = imp.aas_area_travel_time_to_goal_area(area, Some(origin), home.areanum, TFL_DEFAULT);
            travel.push((if t == 0 { i32::MAX } else { t }, i));
        }
        travel.sort_unstable();
        let defenders = travel.len().div_ceil(2).min(5);
        if travel[..defenders].iter().any(|&(_, i)| i == ci) {
            if let Some(i) = enemy_carrier {
                return entity_goal(imp, i);
            }
            return Some(home);
        }
    }
    if let Some(i) = carrier {
        return entity_goal(imp, i);
    }
    if let Some(i) = dropped(enemy) {
        return entity_goal(imp, i);
    }
    imp.bot_get_level_item_goal(-1, enemy_name)
}
