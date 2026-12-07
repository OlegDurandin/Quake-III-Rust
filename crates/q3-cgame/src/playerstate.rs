//! Processes the playerState of the current snapshot / prediction for
//! local effects (port of `code/cgame/cg_playerstate.c`).

use q3_common::error::Q3Result;
use q3_shared::state::PlayerState;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_Respawn`: a respawn happened this snapshot.
    pub fn respawn(&mut self) {
        self.cg.this_frame_teleport = true;
        self.cg.weapon_select_time = self.cg.time;
        self.cg.weapon_select = self.snap().ps.weapon;
    }

    /// `CG_CheckChangedPredictableEvents`.
    pub fn check_changed_predictable_events(
        &mut self,
        imp: &mut dyn CgameImport,
        ps: &PlayerState,
    ) -> Q3Result<()> {
        for seq in (ps.event_sequence - q3_shared::MAX_PS_EVENTS as i32)..ps.event_sequence {
            if seq >= self.cg.event_sequence
                || seq <= self.cg.event_sequence - MAX_PREDICTED_EVENTS as i32
            {
                continue;
            }
            let i = seq as usize % q3_shared::MAX_PS_EVENTS;
            let cached = seq as usize % MAX_PREDICTED_EVENTS;
            if self.cg.predictable_events[cached] != ps.events[i] {
                self.player_event(imp, ps.events[i], ps.event_parms[i])?;
                self.cg.predictable_events[cached] = ps.events[i];
            }
        }
        Ok(())
    }

    /// `CG_TransitionPlayerState`.
    pub fn transition_player_state(
        &mut self,
        imp: &mut dyn CgameImport,
        ps: &PlayerState,
        ops: &PlayerState,
    ) -> Q3Result<()> {
        use q3_bg::*;
        let ops = if ps.client_num != ops.client_num {
            self.cg.this_frame_teleport = true;
            ps
        } else {
            ops
        };
        if ps.damage_event != ops.damage_event && ps.damage_count != 0 {
            self.damage_feedback(ps.damage_yaw, ps.damage_pitch, ps.damage_count);
        }
        if ps.persistant[PERS_SPAWN_COUNT] != ops.persistant[PERS_SPAWN_COUNT] {
            self.respawn();
        }
        if self.cg.map_restart {
            self.respawn();
            self.cg.map_restart = false;
        }
        if self.snap().ps.pm_type != PM_INTERMISSION && ps.persistant[PERS_TEAM] != TEAM_SPECTATOR {
            self.check_local_sounds(imp, ps, ops)?;
        }
        self.check_ammo(imp)?;
        self.check_playerstate_events(imp, ps, ops)?;
        if ps.viewheight != ops.viewheight {
            self.cg.duck_change = (ps.viewheight - ops.viewheight) as f32;
            self.cg.duck_time = self.cg.time;
        }
        Ok(())
    }
}

impl Cg {
    /// `CG_CheckAmmo`.
    /// ioq3 fix: skip negative ammunition counts when computing low ammo.
    fn check_ammo(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_bg::*;
        let ps = &self.snap().ps;
        let mut total = 0;
        for w in WP_MACHINEGUN..WP_NUM_WEAPONS {
            let count = ps.ammo[w as usize];
            if ps.stats[STAT_WEAPONS] & (1 << w) == 0 || count < 0 {
                continue;
            }
            let cost = if matches!(
                w,
                WP_ROCKET_LAUNCHER | WP_GRENADE_LAUNCHER | WP_RAILGUN | WP_SHOTGUN
            ) {
                1000
            } else {
                200
            };
            total += count * cost;
            if total >= 5000 {
                self.cg.low_ammo_warning = 0;
                return Ok(());
            }
        }
        let warning = if total == 0 { 2 } else { 1 };
        if warning != self.cg.low_ammo_warning {
            imp.s_start_local_sound(self.cgs.media.no_ammo_sound, CHAN_LOCAL_SOUND)?;
        }
        self.cg.low_ammo_warning = warning;
        Ok(())
    }

    /// `CG_DamageFeedback`.
    fn damage_feedback(&mut self, yaw: i32, pitch: i32, damage: i32) {
        self.cg.attacker_time = self.cg.time;
        let kick = (damage as f32 * 40.
            / (self.snap().ps.stats[q3_bg::STAT_HEALTH].max(40) as f32))
            .clamp(5., 10.);
        let (pitch, roll) = if yaw == 255 && pitch == 255 {
            self.cg.damage_x = 0.;
            self.cg.damage_y = 0.;
            (-kick, 0.)
        } else {
            let dir = -q3_shared::math::angles_to_axis(q3_shared::math::Vec3([
                (pitch as f64 / 255. * 360.) as f32,
                (yaw as f64 / 255. * 360.) as f32,
                0.,
            ]))[0];
            let axis = self.cg.refdef.viewaxis;
            let front = dir.dot(axis[0]);
            let left = dir.dot(axis[1]);
            self.cg.damage_x = (-left / front.max(0.1)).clamp(-1., 1.);
            self.cg.damage_y = (dir.dot(axis[2]) / front.hypot(left).max(0.1)).clamp(-1., 1.);
            (-front * kick, left * kick)
        };
        self.cg.v_dmg_pitch = pitch;
        self.cg.v_dmg_roll = roll;
        self.cg.v_dmg_time = (self.cg.time + DAMAGE_TIME) as f32;
        self.cg.damage_value = kick;
        self.cg.damage_time = self.snap().server_time as f32;
    }

    /// `CG_CheckPlayerstateEvents`.
    fn check_playerstate_events(
        &mut self,
        imp: &mut dyn CgameImport,
        ps: &PlayerState,
        ops: &PlayerState,
    ) -> Q3Result<()> {
        if ps.external_event != 0 && ps.external_event != ops.external_event {
            let n = ps.client_num as usize;
            let c = &mut self.cg_entities[n];
            c.current_state.event = ps.external_event;
            c.current_state.event_parm = ps.external_event_parm;
            let origin = c.lerp_origin;
            self.entity_event(imp, n, origin)?;
        }
        for seq in ps.event_sequence - q3_shared::MAX_PS_EVENTS as i32..ps.event_sequence {
            let slot = seq as usize % q3_shared::MAX_PS_EVENTS;
            if seq >= ops.event_sequence
                || seq > ops.event_sequence - q3_shared::MAX_PS_EVENTS as i32
                    && ps.events[slot] != ops.events[slot]
            {
                self.player_event(imp, ps.events[slot], ps.event_parms[slot])?;
                self.cg.predictable_events[seq as usize % MAX_PREDICTED_EVENTS] = ps.events[slot];
                self.cg.event_sequence += 1;
            }
        }
        Ok(())
    }

    fn player_event(&mut self, imp: &mut dyn CgameImport, event: i32, parm: i32) -> Q3Result<()> {
        let c = &mut self.cg_entities[PREDICTED_ENTITY];
        c.current_state.event = event;
        c.current_state.event_parm = parm;
        let pos = c.lerp_origin;
        self.entity_event(imp, PREDICTED_ENTITY, pos)
    }

    /// `pushReward`.
    fn push_reward(&mut self, sound: i32, shader: i32, count: i32) {
        let i = (self.cg.reward_stack + 1) as usize;
        if i < MAX_REWARDSTACK {
            self.cg.reward_stack += 1;
            self.cg.reward_sound[i] = sound;
            self.cg.reward_shader[i] = shader;
            self.cg.reward_count[i] = count;
        }
    }

    /// `CG_CheckLocalSounds`.
    /// ioq3 fix: use the leading TDM team for frag warnings and limit flag sounds to objective games.
    fn check_local_sounds(
        &mut self,
        imp: &mut dyn CgameImport,
        ps: &PlayerState,
        old: &PlayerState,
    ) -> Q3Result<()> {
        use q3_bg::*;
        if ps.persistant[PERS_TEAM] != old.persistant[PERS_TEAM] {
            return Ok(());
        }
        if ps.persistant[PERS_HITS] != old.persistant[PERS_HITS] {
            let sound = if ps.persistant[PERS_HITS] > old.persistant[PERS_HITS] {
                self.cgs.media.hit_sound
            } else {
                self.cgs.media.hit_team_sound
            };
            imp.s_start_local_sound(sound, CHAN_LOCAL_SOUND)?;
        }
        if ps.stats[STAT_HEALTH] < old.stats[STAT_HEALTH] - 1 && ps.stats[STAT_HEALTH] > 0 {
            self.pain_event(imp, PREDICTED_ENTITY, ps.stats[STAT_HEALTH])?;
        }
        if self.cg.intermission_started {
            return Ok(());
        }
        let m = &self.cgs.media;
        let mut awarded = false;
        let awards = [
            (PERS_CAPTURES, m.capture_award_sound, m.medal_capture),
            (
                PERS_IMPRESSIVE_COUNT,
                m.impressive_sound,
                m.medal_impressive,
            ),
            (PERS_EXCELLENT_COUNT, m.excellent_sound, m.medal_excellent),
            (
                PERS_GAUNTLET_FRAG_COUNT,
                m.humiliation_sound,
                m.medal_gauntlet,
            ),
            (PERS_DEFEND_COUNT, m.defend_sound, m.medal_defend),
            (PERS_ASSIST_COUNT, m.assist_sound, m.medal_assist),
        ];
        for (stat, sound, shader) in awards {
            if ps.persistant[stat] != old.persistant[stat] {
                self.push_reward(sound, shader, ps.persistant[stat]);
                awarded = true;
            }
        }
        let m = &self.cgs.media;
        let changed = ps.persistant[PERS_PLAYEREVENTS] ^ old.persistant[PERS_PLAYEREVENTS];
        for (bit, sound) in [
            (PLAYEREVENT_DENIEDREWARD, m.denied_sound),
            (PLAYEREVENT_GAUNTLETREWARD, m.humiliation_sound),
            (PLAYEREVENT_HOLYSHIT, m.holy_shit_sound),
        ] {
            if changed & bit != 0 {
                imp.s_start_local_sound(sound, CHAN_ANNOUNCER)?;
                awarded = true;
                break;
            }
        }
        if self.cgs.gametype > GT_TEAM
            && [PW_REDFLAG, PW_BLUEFLAG, PW_NEUTRALFLAG]
                .into_iter()
                .any(|pw| {
                    ps.powerups[pw as usize] != 0
                        && old.powerups[pw as usize] != ps.powerups[pw as usize]
                })
        {
            imp.s_start_local_sound(m.you_have_flag_sound, CHAN_ANNOUNCER)?;
        }
        let left = self.cgs.timelimit * 60000 - (self.cg.time - self.cgs.level_start_time);
        if self.cgs.timelimit > 0 {
            for (threshold, mask, sound) in [
                (-2000, 7, m.sudden_death_sound),
                (60000, 3, m.one_minute_sound),
                (300000, 1, m.five_minute_sound),
            ] {
                if left < threshold
                    && self.cg.timelimit_warnings & mask != mask
                    && (mask != 1 || self.cgs.timelimit > 5)
                {
                    self.cg.timelimit_warnings |= mask;
                    imp.s_start_local_sound(sound, CHAN_ANNOUNCER)?;
                    break;
                }
            }
        }
        let rank = ps.persistant[PERS_RANK];
        let last = old.persistant[PERS_RANK];
        let lead_sound =
            if !awarded && self.cg.warmup == 0 && self.cgs.gametype < GT_TEAM && rank != last {
                if rank == 0 {
                    m.taken_lead_sound
                } else if rank == RANK_TIED_FLAG {
                    m.tied_lead_sound
                } else if last & !RANK_TIED_FLAG == 0 {
                    m.lost_lead_sound
                } else {
                    0
                }
            } else {
                0
            };
        let high = if self.cgs.gametype == GT_TEAM {
            self.cgs.scores1.max(self.cgs.scores2)
        } else {
            self.cgs.scores1
        };
        let frag = match self.cgs.fraglimit - high {
            1 => Some((7, m.one_frag_sound)),
            2 if self.cgs.fraglimit > 2 => Some((3, m.two_frag_sound)),
            3 if self.cgs.fraglimit > 3 => Some((1, m.three_frag_sound)),
            _ => None,
        };
        self.add_buffered_sound(lead_sound);
        if self.cgs.fraglimit > 0
            && self.cgs.gametype < GT_CTF
            && let Some((mask, sound)) = frag
            && self.cg.fraglimit_warnings & mask != mask
        {
            self.cg.fraglimit_warnings |= mask;
            self.add_buffered_sound(sound);
        }
        Ok(())
    }
}
