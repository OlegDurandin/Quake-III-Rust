//! Damage, death and scoring (port of `code/game/g_combat.c`).
//!
//! Retail baseq3 build: the MISSIONPACK-only parts (`TossClientCubes`,
//! `TossClientPersistantPowerups`, `Kamikaze_DeathActivate`,
//! `Kamikaze_DeathTimer`, `G_InvulnerabilityEffect`, the obelisk, juiced
//! and proximity mine damage rules) are not part of it and not ported.

use q3_bg::*;
use q3_shared::game::{SVF_BROADCAST, SVF_NOCLIENT, SVF_SINGLECLIENT};
use q3_shared::math::{Vec3, YAW};
use q3_shared::surfaceflags::{CONTENTS_CORPSE, CONTENTS_NODROP};
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD, MAX_CLIENTS, MAX_GENTITIES};

use crate::game::Game;
use crate::local::*;
use crate::{GameImport, Q3Result};

/// g_combat.c statics.
#[derive(Debug, Default)]
pub struct State {
    /// The `static int i` of `player_die` (ioq3: `lastDeath`): cycles the
    /// three death animations globally.
    pub last_death: i32,
}

/// `modNames`: just for logging, the client prints its own messages
/// (retail order, no MISSIONPACK means of death).
const MOD_NAMES: [&str; 24] = [
    "MOD_UNKNOWN",
    "MOD_SHOTGUN",
    "MOD_GAUNTLET",
    "MOD_MACHINEGUN",
    "MOD_GRENADE",
    "MOD_GRENADE_SPLASH",
    "MOD_ROCKET",
    "MOD_ROCKET_SPLASH",
    "MOD_PLASMA",
    "MOD_PLASMA_SPLASH",
    "MOD_RAILGUN",
    "MOD_LIGHTNING",
    "MOD_BFG",
    "MOD_BFG_SPLASH",
    "MOD_WATER",
    "MOD_SLIME",
    "MOD_LAVA",
    "MOD_CRUSH",
    "MOD_TELEFRAG",
    "MOD_FALLING",
    "MOD_SUICIDE",
    "MOD_TARGET_LASER",
    "MOD_TRIGGER_HURT",
    "MOD_GRAPPLE",
];

/// All the award sprite flags a new award clears.
const EF_AWARDS: i32 =
    EF_AWARD_IMPRESSIVE | EF_AWARD_EXCELLENT | EF_AWARD_GAUNTLET | EF_AWARD_ASSIST | EF_AWARD_DEFEND | EF_AWARD_CAP;

/// `ScorePlum`: a score plum event only sent to `ent`.
pub fn score_plum(g: &mut Game, imp: &mut dyn GameImport, ent: usize, origin: Vec3, score: i32) -> Q3Result<()> {
    let plum = crate::utils::g_temp_entity(g, imp, origin, EV_SCOREPLUM)?;
    let number = imp.gentity(ent).s.number;
    let p = imp.gentity_mut(plum);
    // only send this temp entity to a single client
    p.r.sv_flags |= SVF_SINGLECLIENT;
    p.r.single_client = number;
    p.s.other_entity_num = number;
    p.s.time = score;
    Ok(())
}

/// `AddScore`: adds score to both the client and his team.
pub fn add_score(g: &mut Game, imp: &mut dyn GameImport, ent: usize, origin: Vec3, score: i32) -> Q3Result<()> {
    let Some(client) = g.ents[ent].client else {
        return Ok(());
    };
    // no scoring during pre-match warmup
    if g.level.warmup_time != 0 {
        return Ok(());
    }
    // show score plum
    score_plum(g, imp, ent, origin, score)?;
    let ps = imp.player_state_mut(client);
    ps.persistant[PERS_SCORE] += score;
    let team = ps.persistant[PERS_TEAM];
    if g.cv.g_gametype.integer == GT_TEAM
        && let Some(s) = g.level.team_scores.get_mut(team as usize)
    {
        *s += score;
    }
    crate::main::calculate_ranks(g, imp)
}

/// `TossClientItems`: toss the weapon and powerups for the killed player.
pub fn toss_client_items(g: &mut Game, imp: &mut dyn GameImport, self_: usize) -> Q3Result<()> {
    let Some(client) = g.ents[self_].client else {
        return Ok(());
    };
    // drop the weapon if not a gauntlet or machinegun
    let mut weapon = imp.gentity(self_).s.weapon;
    let ps = *imp.player_state(client);

    // make a special check to see if they are changing to a new weapon that
    // isn't the mg or gauntlet. Without this, a client can pick up a weapon,
    // be killed, and not drop the weapon because their weapon change hasn't
    // completed yet and they are still holding the MG.
    if weapon == WP_MACHINEGUN || weapon == WP_GRAPPLING_HOOK {
        if ps.weaponstate == WEAPON_DROPPING {
            weapon = g.clients[client].pers.cmd.weapon as i32;
        }
        if ps.stats[STAT_WEAPONS] & (1 << weapon) == 0 {
            weapon = WP_NONE;
        }
    }

    if weapon > WP_MACHINEGUN
        && weapon != WP_GRAPPLING_HOOK
        && weapon < WP_NUM_WEAPONS
        && ps.ammo[weapon as usize] != 0
    {
        // find the item type for this weapon and spawn it
        let item = bg_find_item_for_weapon(weapon)?;
        crate::items::drop_item(g, imp, self_, item, 0.)?;
    }

    // drop all the powerups if not in teamplay
    if g.cv.g_gametype.integer != GT_TEAM {
        let mut angle = 45.;
        for i in 1..PW_NUM_POWERUPS {
            let end = imp.player_state(client).powerups[i as usize];
            if end > g.level.time {
                let Some(item) = bg_find_item_for_powerup(i) else {
                    continue;
                };
                let drop = crate::items::drop_item(g, imp, self_, item, angle)?;
                // decide how many seconds it has left
                g.ents[drop].count = ((end - g.level.time) / 1000).max(1);
                angle += 45.;
            }
        }
    }
    Ok(())
}

/// `LookAtKiller`: sets `STAT_DEAD_YAW` so the dead player faces the
/// killer. The C function also computes an unused `angles` (ioq3 removed
/// it).
pub fn look_at_killer(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    inflictor: Option<usize>,
    attacker: Option<usize>,
) {
    let Some(client) = g.ents[self_].client else {
        return;
    };
    let base = imp.gentity(self_).s.pos.tr_base;
    let dir = if let Some(a) = attacker.filter(|&a| a != self_) {
        imp.gentity(a).s.pos.tr_base - base
    } else if let Some(i) = inflictor.filter(|&i| i != self_) {
        imp.gentity(i).s.pos.tr_base - base
    } else {
        let yaw = imp.gentity(self_).s.angles[YAW];
        imp.player_state_mut(client).stats[STAT_DEAD_YAW] = yaw as i32;
        return;
    };
    imp.player_state_mut(client).stats[STAT_DEAD_YAW] = crate::utils::vectoyaw(dir) as i32;
}

/// `GibEntity`.
///
/// ioq3 fix: the kamikaze timer search stops at `level.num_entities`
/// instead of `MAX_GENTITIES`.
pub fn gib_entity(g: &mut Game, imp: &mut dyn GameImport, self_: usize, killer: i32) {
    // if this entity still has kamikaze
    if imp.gentity(self_).s.e_flags & EF_KAMIKAZE != 0 {
        // check if there is a kamikaze timer around for this owner
        let n = g.level.num_entities.min(MAX_GENTITIES);
        if let Some(timer) = (0..n).find(|&i| {
            let e = &g.ents[i];
            e.inuse && e.activator == Some(self_) && e.classname == "kamikaze timer"
        }) {
            crate::utils::g_free_entity(g, imp, timer);
        }
    }
    crate::utils::g_add_event(g, imp, self_, EV_GIB_PLAYER, killer);
    g.ents[self_].takedamage = false;
    let e = imp.gentity_mut(self_);
    e.s.e_type = ET_INVISIBLE;
    e.r.contents = 0;
}

/// `body_die` (a `DieFn`).
pub fn body_die(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    _inflictor: usize,
    _attacker: usize,
    _damage: i32,
    _means_of_death: i32,
) -> Q3Result<()> {
    if g.ents[self_].health > GIB_HEALTH {
        return Ok(());
    }
    if g.cv.g_blood.integer == 0 {
        g.ents[self_].health = GIB_HEALTH + 1;
        return Ok(());
    }
    gib_entity(g, imp, self_, 0);
    Ok(())
}

/// `CheckAlmostCapture`: "holy shit" event when a flag carrier is killed
/// very close to his goal flag.
pub fn check_almost_capture(g: &mut Game, imp: &mut dyn GameImport, self_: usize, attacker: usize) {
    let Some(client) = g.ents[self_].client else {
        return;
    };
    let ps = *imp.player_state(client);
    // if this player was carrying a flag
    if ps.powerups[PW_REDFLAG as usize] == 0
        && ps.powerups[PW_BLUEFLAG as usize] == 0
        && ps.powerups[PW_NEUTRALFLAG as usize] == 0
    {
        return;
    }
    // get the goal flag this player should have been going for
    let blue = g.clients[client].sess.session_team == TEAM_BLUE;
    let classname = if g.cv.g_gametype.integer == GT_CTF {
        if blue { "team_CTF_blueflag" } else { "team_CTF_redflag" }
    } else if blue {
        "team_CTF_redflag"
    } else {
        "team_CTF_blueflag"
    };
    let mut ent = None;
    loop {
        ent = crate::utils::g_find(g, ent, crate::utils::classname_field, classname);
        match ent {
            Some(e) if g.ents[e].flags & FL_DROPPED_ITEM != 0 => continue,
            _ => break,
        }
    }
    // if we found the destination flag and it's not picked up
    if let Some(e) = ent
        && imp.gentity(e).r.sv_flags & SVF_NOCLIENT == 0
    {
        // if the player was *very* close
        let dir = ps.origin - imp.gentity(e).s.origin;
        if dir.length() < 200. {
            imp.player_state_mut(client).persistant[PERS_PLAYEREVENTS] ^= PLAYEREVENT_HOLYSHIT;
            if let Some(ac) = g.ents[attacker].client {
                imp.player_state_mut(ac).persistant[PERS_PLAYEREVENTS] ^= PLAYEREVENT_HOLYSHIT;
            }
        }
    }
}

/// `CheckAlmostScored`: "holy shit" event when a cube carrier is killed
/// very close to the enemy obelisk (harvester; `generic1` stays 0 in
/// baseq3).
pub fn check_almost_scored(g: &mut Game, imp: &mut dyn GameImport, self_: usize, attacker: usize) {
    let Some(client) = g.ents[self_].client else {
        return;
    };
    let ps = *imp.player_state(client);
    // if the player was carrying cubes
    if ps.generic1 == 0 {
        return;
    }
    let classname = if g.clients[client].sess.session_team == TEAM_BLUE {
        "team_redobelisk"
    } else {
        "team_blueobelisk"
    };
    // if we found the destination obelisk
    if let Some(e) = crate::utils::g_find(g, None, crate::utils::classname_field, classname) {
        // if the player was *very* close
        let dir = ps.origin - imp.gentity(e).s.origin;
        if dir.length() < 200. {
            imp.player_state_mut(client).persistant[PERS_PLAYEREVENTS] ^= PLAYEREVENT_HOLYSHIT;
            if let Some(ac) = g.ents[attacker].client {
                imp.player_state_mut(ac).persistant[PERS_PLAYEREVENTS] ^= PLAYEREVENT_HOLYSHIT;
            }
        }
    }
}

/// Returns the carried CTF flag on suicide or in a nodrop area (the
/// repeated block of `player_die`); clears the powerup when `clear`.
fn return_carried_flag(g: &mut Game, imp: &mut dyn GameImport, client: usize, clear: bool) -> Q3Result<()> {
    let ps = *imp.player_state(client);
    let (pw, team) = if ps.powerups[PW_NEUTRALFLAG as usize] != 0 {
        // only happens in One Flag CTF
        (PW_NEUTRALFLAG, TEAM_FREE)
    } else if ps.powerups[PW_REDFLAG as usize] != 0 {
        // only happens in standard CTF
        (PW_REDFLAG, TEAM_RED)
    } else if ps.powerups[PW_BLUEFLAG as usize] != 0 {
        (PW_BLUEFLAG, TEAM_BLUE)
    } else {
        return Ok(());
    };
    crate::team::team_return_flag(g, imp, team)?;
    if clear {
        imp.player_state_mut(client).powerups[pw as usize] = 0;
    }
    Ok(())
}

/// `player_die` (a `DieFn`).
///
/// ioq3 fixes: the items are always tossed (`TossClientItems`), a nodrop
/// area no longer keeps the weapon and powerups from dropping (the dropped
/// items are removed by `G_RunItem` there, and flags returned); the nodrop
/// contents are only tested for the gib decision. `r.maxs[2]` uses
/// `DEAD_HEIGHT`.
pub fn player_die(
    g: &mut Game,
    imp: &mut dyn GameImport,
    self_: usize,
    inflictor: usize,
    attacker: usize,
    _damage: i32,
    means_of_death: i32,
) -> Q3Result<()> {
    let Some(client) = g.ents[self_].client else {
        return Ok(());
    };
    if imp.player_state(client).pm_type == PM_DEAD {
        return Ok(());
    }
    if g.level.intermissiontime != 0 {
        return Ok(());
    }

    // check for an almost capture
    check_almost_capture(g, imp, self_, attacker);
    // check for a player that almost brought in cubes
    check_almost_scored(g, imp, self_, attacker);

    if let Some(hook) = g.clients[client].hook {
        crate::weapon::weapon_hook_free(g, imp, hook)?;
    }
    imp.player_state_mut(client).pm_type = PM_DEAD;

    let mut killer = imp.gentity(attacker).s.number;
    let mut killer_name = match g.ents[attacker].client {
        Some(ac) => g.clients[ac].pers.netname.clone(),
        None => "<non-client>".to_owned(),
    };
    if killer < 0 || killer >= MAX_CLIENTS as i32 {
        killer = ENTITYNUM_WORLD;
        killer_name = "<world>".to_owned();
    }
    let obit = usize::try_from(means_of_death)
        .ok()
        .and_then(|m| MOD_NAMES.get(m))
        .copied()
        .unwrap_or("<bad obituary>");
    let self_number = imp.gentity(self_).s.number;
    let msg = format!(
        "Kill: {} {} {}: {} killed {} by {}\n",
        killer, self_number, means_of_death, killer_name, g.clients[client].pers.netname, obit
    );
    crate::main::g_log_printf(g, imp, &msg);

    // broadcast the death event to everyone
    let origin = imp.gentity(self_).r.current_origin;
    let ent = crate::utils::g_temp_entity(g, imp, origin, EV_OBITUARY)?;
    let e = imp.gentity_mut(ent);
    e.s.event_parm = means_of_death;
    e.s.other_entity_num = self_number;
    e.s.other_entity_num2 = killer;
    e.r.sv_flags = SVF_BROADCAST; // send to everyone

    g.ents[self_].enemy = Some(attacker);

    imp.player_state_mut(client).persistant[PERS_KILLED] += 1;

    if let Some(ac) = g.ents[attacker].client {
        g.clients[ac].lastkilled_client = self_number;

        if attacker == self_ || crate::team::on_same_team(g, self_, attacker) {
            add_score(g, imp, attacker, origin, -1)?;
        } else {
            add_score(g, imp, attacker, origin, 1)?;

            if means_of_death == MOD_GAUNTLET {
                // play humiliation on player
                let aps = imp.player_state_mut(ac);
                aps.persistant[PERS_GAUNTLET_FRAG_COUNT] += 1;
                // add the sprite over the player's head
                aps.e_flags &= !EF_AWARDS;
                aps.e_flags |= EF_AWARD_GAUNTLET;
                g.clients[ac].reward_time = g.level.time + REWARD_SPRITE_TIME;
                // also play humiliation on target
                imp.player_state_mut(client).persistant[PERS_PLAYEREVENTS] ^= PLAYEREVENT_GAUNTLETREWARD;
            }

            // check for two kills in a short amount of time
            // if this is close enough to the last kill, give a reward sound
            if g.level.time - g.clients[ac].last_kill_time < CARNAGE_REWARD_TIME {
                // play excellent on player
                let aps = imp.player_state_mut(ac);
                aps.persistant[PERS_EXCELLENT_COUNT] += 1;
                // add the sprite over the player's head
                aps.e_flags &= !EF_AWARDS;
                aps.e_flags |= EF_AWARD_EXCELLENT;
                g.clients[ac].reward_time = g.level.time + REWARD_SPRITE_TIME;
            }
            g.clients[ac].last_kill_time = g.level.time;
        }
    } else {
        add_score(g, imp, self_, origin, -1)?;
    }

    // Add team bonuses
    crate::team::team_frag_bonuses(g, imp, self_, Some(inflictor), attacker)?;

    // if I committed suicide, the flag does not fall, it returns.
    if means_of_death == MOD_SUICIDE {
        return_carried_flag(g, imp, client, true)?;
    }

    // ioq3: always toss (the original skipped it in a nodrop area and
    // returned the CTF flags instead; G_RunItem removes the drops there)
    toss_client_items(g, imp, self_)?;

    crate::cmds::cmd_score_f(g, imp, self_); // show scores
    // send updated scores to any clients that are following this one,
    // or they would get stale scoreboards
    for i in 0..g.level.maxclients {
        let c = &g.clients[i];
        if c.pers.connected != ClientConnected::Connected {
            continue;
        }
        if c.sess.session_team != TEAM_SPECTATOR {
            continue;
        }
        if c.sess.spectator_client == self_number {
            crate::cmds::cmd_score_f(g, imp, i);
        }
    }

    g.ents[self_].takedamage = true; // can still be gibbed

    let e = imp.gentity_mut(self_);
    e.s.weapon = WP_NONE;
    e.s.powerups = 0;
    e.r.contents = CONTENTS_CORPSE;
    e.s.angles[0] = 0.;
    e.s.angles[2] = 0.;
    look_at_killer(g, imp, self_, Some(inflictor), Some(attacker));

    let angles = imp.gentity(self_).s.angles;
    imp.player_state_mut(client).viewangles = angles;

    let e = imp.gentity_mut(self_);
    e.s.loop_sound = 0;
    e.r.maxs[2] = DEAD_HEIGHT;

    // don't allow respawn until the death anim is done
    // g_forcerespawn may force spawning at some later time
    g.clients[client].respawn_time = g.level.time + 1700;

    // remove powerups
    imp.player_state_mut(client).powerups.fill(0);

    let contents = imp.point_contents(origin, -1);

    // never gib in a nodrop
    if (g.ents[self_].health <= GIB_HEALTH && contents & CONTENTS_NODROP == 0 && g.cv.g_blood.integer != 0)
        || means_of_death == MOD_SUICIDE
    {
        // gib death
        gib_entity(g, imp, self_, killer);
    } else {
        // normal death
        let i = g.combat.last_death;
        let anim = match i {
            0 => BOTH_DEATH1,
            1 => BOTH_DEATH2,
            _ => BOTH_DEATH3,
        };

        // for the no-blood option, we need to prevent the health
        // from going to gib level
        if g.ents[self_].health <= GIB_HEALTH {
            g.ents[self_].health = GIB_HEALTH + 1;
        }

        let ps = imp.player_state_mut(client);
        ps.legs_anim = ((ps.legs_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | anim;
        ps.torso_anim = ((ps.torso_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | anim;

        crate::utils::g_add_event(g, imp, self_, EV_DEATH1 + i, killer);

        // the body can still be gibbed
        g.ents[self_].die = Some(body_die);

        // globally cycle through the different death animations
        g.combat.last_death = (i + 1) % 3;
    }

    imp.link_entity(self_);
    Ok(())
}

/// `CheckArmor`: the damage the armor absorbs (and removes it).
pub fn check_armor(g: &mut Game, imp: &mut dyn GameImport, ent: usize, damage: i32, dflags: i32) -> i32 {
    if damage == 0 {
        return 0;
    }
    let Some(client) = g.ents[ent].client else {
        return 0;
    };
    if dflags & DAMAGE_NO_ARMOR != 0 {
        return 0;
    }
    // armor
    let ps = imp.player_state_mut(client);
    let count = ps.stats[STAT_ARMOR];
    let mut save = (damage as f32 * ARMOR_PROTECTION).ceil() as i32;
    if save >= count {
        save = count;
    }
    if save == 0 {
        return 0;
    }
    ps.stats[STAT_ARMOR] -= save;
    save
}

/// `RaySphereIntersections`: the intersections of the ray from `point`
/// along `dir` with the sphere; returns their number and the points. `dir`
/// is normalized in place as in C. Only used by the MISSIONPACK
/// invulnerability sphere.
#[allow(dead_code)]
pub fn ray_sphere_intersections(origin: Vec3, radius: f32, point: Vec3, dir: &mut Vec3) -> (i32, [Vec3; 2]) {
    // | origin - (point + t * dir) | = radius
    // normalize dir so a = 1
    dir.normalize();
    let d0 = point - origin;
    let b = 2. * dir.dot(d0);
    let c = d0[0] * d0[0] + d0[1] * d0[1] + d0[2] * d0[2] - radius * radius;
    let d = b * b - 4. * c;
    let mut out = [Vec3::ZERO; 2];
    if d > 0. {
        out[0] = point.ma((-b + d.sqrt()) / 2., *dir);
        out[1] = point.ma((-b - d.sqrt()) / 2., *dir);
        (2, out)
    } else if d == 0. {
        out[0] = point.ma(-b / 2., *dir);
        (1, out)
    } else {
        (0, out)
    }
}

/// `G_Damage` (`T_Damage` in the C comment).
///
/// - `targ`: entity that is being damaged
/// - `inflictor`: entity that is causing the damage
/// - `attacker`: entity that caused the inflictor to damage targ
///   (example: targ=monster, inflictor=rocket, attacker=player)
/// - `dir`: direction of the attack for knockback
/// - `point`: point at which the damage is being inflicted (unused)
/// - `damage`: amount of damage being inflicted
/// - `dflags`: `DAMAGE_RADIUS`, `DAMAGE_NO_ARMOR`, `DAMAGE_NO_KNOCKBACK`,
///   `DAMAGE_NO_PROTECTION`
///
/// `inflictor`, `attacker`, `dir` and `point` may be `None` (C NULL) for
/// environmental effects; a missing inflictor / attacker is the world.
///
/// ioq3 fix: the attacker's hit counter is only touched when the target is
/// a client (the C code read `client->ps` through a NULL `client`).
/// Deviation: a target without a `die` callback is left alone instead of
/// calling through a NULL pointer.
#[allow(clippy::too_many_arguments)]
pub fn g_damage(
    g: &mut Game,
    imp: &mut dyn GameImport,
    targ: usize,
    inflictor: Option<usize>,
    attacker: Option<usize>,
    dir: Option<Vec3>,
    _point: Option<Vec3>,
    damage: i32,
    dflags: i32,
    mod_: i32,
) -> Q3Result<()> {
    let mut damage = damage;
    let mut dflags = dflags;

    if !g.ents[targ].takedamage {
        return Ok(());
    }
    // the intermission has already been qualified for, so don't allow any
    // extra scoring
    if g.level.intermission_queued != 0 {
        return Ok(());
    }
    let world = ENTITYNUM_WORLD as usize;
    let inflictor = inflictor.unwrap_or(world);
    let attacker = attacker.unwrap_or(world);

    // shootable doors / buttons don't actually have any health
    if imp.gentity(targ).s.e_type == ET_MOVER {
        if let Some(use_) = g.ents[targ].use_
            && g.ents[targ].mover_state == MoverState::Pos1
        {
            use_(g, imp, targ, Some(inflictor), Some(attacker))?;
        }
        return Ok(());
    }

    // reduce damage by the attacker's handicap value
    // unless they are rocket jumping
    if let Some(ac) = g.ents[attacker].client
        && attacker != targ
    {
        let max = imp.player_state(ac).stats[STAT_MAX_HEALTH];
        damage = damage * max / 100;
    }

    let client = g.ents[targ].client;
    if let Some(c) = client
        && g.clients[c].noclip
    {
        return Ok(());
    }

    let dir = match dir {
        None => {
            dflags |= DAMAGE_NO_KNOCKBACK;
            None
        }
        Some(mut d) => {
            d.normalize();
            Some(d)
        }
    };

    let mut knockback = damage.min(200);
    if g.ents[targ].flags & FL_NO_KNOCKBACK != 0 {
        knockback = 0;
    }
    if dflags & DAMAGE_NO_KNOCKBACK != 0 {
        knockback = 0;
    }

    // figure momentum add, even if the damage won't be taken
    if knockback != 0
        && let Some(c) = client
    {
        let mass = 200.;
        let kvel = dir.unwrap_or(Vec3::ZERO) * (g.cv.g_knockback.value * knockback as f32 / mass);
        let ps = imp.player_state_mut(c);
        ps.velocity += kvel;

        // set the timer so that the other client can't cancel
        // out the movement immediately
        if ps.pm_time == 0 {
            ps.pm_time = (knockback * 2).clamp(50, 200);
            ps.pm_flags |= PMF_TIME_KNOCKBACK;
        }
    }

    // check for completely getting out of the damage
    if dflags & DAMAGE_NO_PROTECTION == 0 {
        // if TF_NO_FRIENDLY_FIRE is set, don't do damage to the target
        // if the attacker was on the same team
        if targ != attacker && crate::team::on_same_team(g, targ, attacker) && g.cv.g_friendly_fire.integer == 0 {
            return Ok(());
        }
        // check for godmode
        if g.ents[targ].flags & FL_GODMODE != 0 {
            return Ok(());
        }
    }

    // battlesuit protects from all radius damage (but takes knockback)
    // and protects 50% against all damage
    if let Some(c) = client
        && imp.player_state(c).powerups[PW_BATTLESUIT as usize] != 0
    {
        crate::utils::g_add_event(g, imp, targ, EV_POWERUP_BATTLESUIT, 0);
        if dflags & DAMAGE_RADIUS != 0 || mod_ == MOD_FALLING {
            return Ok(());
        }
        damage = (damage as f32 * 0.5) as i32;
    }

    // add to the attacker's hit counter (if the target isn't a general
    // entity like a prox mine)
    let targ_type = imp.gentity(targ).s.e_type;
    if let Some(ac) = g.ents[attacker].client
        && let Some(c) = client
        && targ != attacker
        && g.ents[targ].health > 0
        && targ_type != ET_MISSILE
        && targ_type != ET_GENERAL
    {
        let same = crate::team::on_same_team(g, targ, attacker);
        let armor = imp.player_state(c).stats[STAT_ARMOR];
        let health = g.ents[targ].health;
        let aps = imp.player_state_mut(ac);
        if same {
            aps.persistant[PERS_HITS] -= 1;
        } else {
            aps.persistant[PERS_HITS] += 1;
        }
        aps.persistant[PERS_ATTACKEE_ARMOR] = (health << 8) | armor;
    }

    // always give half damage if hurting self
    // calculated after knockback, so rocket jumping works
    if targ == attacker {
        damage = (damage as f32 * 0.5) as i32;
    }

    if damage < 1 {
        damage = 1;
    }
    let mut take = damage;

    // save some from armor
    let asave = check_armor(g, imp, targ, take, dflags);
    take -= asave;

    if g.cv.g_debug_damage.integer != 0 {
        let msg = format!(
            "{}: client:{} health:{} damage:{} armor:{}\n",
            g.level.time,
            imp.gentity(targ).s.number,
            g.ents[targ].health,
            take,
            asave
        );
        crate::main::g_printf(imp, &msg);
    }

    // add to the damage inflicted on a player this frame
    // the total will be turned into screen blends and view angle kicks
    // at the end of the frame
    if let Some(c) = client {
        let attacker_number = imp.gentity(attacker).s.number;
        imp.player_state_mut(c).persistant[PERS_ATTACKER] = attacker_number;
        let current_origin = imp.gentity(targ).r.current_origin;
        let cl = &mut g.clients[c];
        cl.damage_armor += asave;
        cl.damage_blood += take;
        cl.damage_knockback += knockback;
        match dir {
            Some(d) => {
                cl.damage_from = d;
                cl.damage_from_world = false;
            }
            None => {
                cl.damage_from = current_origin;
                cl.damage_from_world = true;
            }
        }
    }

    // See if it's the player hurting the emeny flag carrier
    if g.cv.g_gametype.integer == GT_CTF {
        crate::team::team_check_hurt_carrier(g, imp, targ, attacker);
    }

    if let Some(c) = client {
        // set the last client who damaged the target
        g.clients[c].lasthurt_client = imp.gentity(attacker).s.number;
        g.clients[c].lasthurt_mod = mod_;
    }

    // do the damage
    if take != 0 {
        g.ents[targ].health -= take;
        if let Some(c) = client {
            imp.player_state_mut(c).stats[STAT_HEALTH] = g.ents[targ].health;
        }

        if g.ents[targ].health <= 0 {
            if client.is_some() {
                g.ents[targ].flags |= FL_NO_KNOCKBACK;
            }
            if g.ents[targ].health < -999 {
                g.ents[targ].health = -999;
            }
            g.ents[targ].enemy = Some(attacker);
            if let Some(die) = g.ents[targ].die {
                die(g, imp, targ, inflictor, attacker, take, mod_)?;
            }
            return Ok(());
        } else if let Some(pain) = g.ents[targ].pain {
            pain(g, imp, targ, attacker, take)?;
        }
    }
    Ok(())
}

/// `CanDamage`: true if the inflictor can directly damage the target. Used
/// for explosions and melee attacks.
///
/// ioq3 fix: besides the midpoint, tests the eight corners of a 30 unit
/// cube around it (the original tested four points in the horizontal plane
/// only, so explosions below or above a target could miss).
pub fn can_damage(_g: &mut Game, imp: &mut dyn GameImport, targ: usize, origin: Vec3) -> bool {
    // use the midpoint of the bounds instead of the origin, because
    // bmodels may have their origin is 0,0,0
    let r = imp.gentity(targ).r;
    let midpoint = (r.absmin + r.absmax) * 0.5;
    let targ_number = imp.gentity(targ).s.number;

    let tr = imp.trace(origin, Vec3::ZERO, Vec3::ZERO, midpoint, ENTITYNUM_NONE, MASK_SOLID);
    if tr.fraction == 1.0 || tr.entity_num == targ_number {
        return true;
    }

    // this should probably check in the plane of projection,
    // rather than in world coordinate
    const OFFSETS: [[f32; 3]; 8] = [
        [15., 15., 15.],
        [15., -15., 15.],
        [-15., 15., 15.],
        [-15., -15., 15.],
        [15., 15., -15.],
        [15., -15., -15.],
        [-15., 15., -15.],
        [-15., -15., -15.],
    ];
    OFFSETS.iter().any(|&o| {
        let dest = midpoint + Vec3(o);
        let tr = imp.trace(origin, Vec3::ZERO, Vec3::ZERO, dest, ENTITYNUM_NONE, MASK_SOLID);
        tr.fraction == 1.0
    })
}

/// `G_RadiusDamage`: true if a client (other than the attacker) was hit,
/// for accuracy.
#[allow(clippy::too_many_arguments)]
pub fn g_radius_damage(
    g: &mut Game,
    imp: &mut dyn GameImport,
    origin: Vec3,
    attacker: Option<usize>,
    damage: f32,
    radius: f32,
    ignore: Option<usize>,
    mod_: i32,
) -> Q3Result<bool> {
    let mut hit_client = false;
    let radius = if radius < 1. { 1. } else { radius };

    let mins = origin - Vec3([radius; 3]);
    let maxs = origin + Vec3([radius; 3]);
    let entity_list = imp.entities_in_box(mins, maxs, MAX_GENTITIES);

    for ent in entity_list {
        if Some(ent) == ignore {
            continue;
        }
        if !g.ents[ent].takedamage {
            continue;
        }

        // find the distance from the edge of the bounding box
        let r = imp.gentity(ent).r;
        let mut v = Vec3::ZERO;
        for i in 0..3 {
            v[i] = if origin[i] < r.absmin[i] {
                r.absmin[i] - origin[i]
            } else if origin[i] > r.absmax[i] {
                origin[i] - r.absmax[i]
            } else {
                0.
            };
        }

        let dist = v.length();
        if dist >= radius {
            continue;
        }

        let points = damage * (1.0 - dist / radius);

        if can_damage(g, imp, ent, origin) {
            if let Some(a) = attacker
                && crate::weapon::log_accuracy_hit(g, imp, ent, a)
            {
                hit_client = true;
            }
            let mut dir = imp.gentity(ent).r.current_origin - origin;
            // push the center of mass higher than the origin so players
            // get knocked into the air more
            dir[2] += 24.;
            g_damage(g, imp, ent, None, attacker, Some(dir), Some(origin), points as i32, DAMAGE_RADIUS, mod_)?;
        }
    }
    Ok(hit_client)
}
