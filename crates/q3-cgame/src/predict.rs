//! Generate `cg.predictedPlayerState` by either interpolating between
//! snapshots from the server or locally predicting ahead the client's
//! movement (port of `code/cgame/cg_predict.c`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::state::Trace;

use crate::CgameImport;
use crate::local::*;

/// `cg_solidEntities` / `cg_triggerEntities` (cg_entities indices).
#[derive(Debug, Clone, Default)]
pub struct PredictLists {
    pub solid_entities: Vec<usize>,
    pub trigger_entities: Vec<usize>,
}

impl Cg {
    /// `CG_BuildSolidList`.
    pub fn build_solid_list(&mut self) {
        self.predict.solid_entities.clear();
        self.predict.trigger_entities.clear();
        let slot = if self.cg.next_frame_teleport || self.cg.this_frame_teleport {
            self.cg.snap
        } else {
            self.cg.next_snap.or(self.cg.snap)
        };
        let Some(slot) = slot else { return };
        for state in self.cg.active_snapshots[slot].entities() {
            let i = state.number as usize;
            let Some(c) = self.cg_entities.get(i) else {
                continue;
            };
            match c.current_state.e_type {
                q3_bg::ET_ITEM | q3_bg::ET_PUSH_TRIGGER | q3_bg::ET_TELEPORT_TRIGGER => {
                    self.predict.trigger_entities.push(i)
                }
                _ if c.next_state.solid != 0 => self.predict.solid_entities.push(i),
                _ => {}
            }
        }
    }

    /// `CG_Trace`.
    #[allow(clippy::too_many_arguments)]
    pub fn trace(
        &self,
        imp: &mut dyn CgameImport,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        skip_number: i32,
        mask: i32,
    ) -> Q3Result<Trace> {
        let mut hit = imp.cm_box_trace(start, end, mins, maxs, 0, mask)?;
        hit.entity_num = if hit.fraction != 1. {
            q3_shared::ENTITYNUM_WORLD
        } else {
            q3_shared::ENTITYNUM_NONE
        };
        self.clip_move_to_entities(imp, start, mins, maxs, end, skip_number, mask, &mut hit)?;
        Ok(hit)
    }

    /// `CG_ClipMoveToEntities`.
    #[allow(clippy::too_many_arguments)]
    fn clip_move_to_entities(
        &self,
        imp: &mut dyn CgameImport,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        skip_number: i32,
        mask: i32,
        hit: &mut Trace,
    ) -> Q3Result<()> {
        for &i in &self.predict.solid_entities {
            let s = &self.cg_entities[i].current_state;
            if s.number == skip_number {
                continue;
            }
            let (model, angles) = if s.solid == q3_shared::game::SOLID_BMODEL {
                (
                    imp.cm_inline_model(s.modelindex)?,
                    self.cg_entities[i].lerp_angles,
                )
            } else {
                let x = (s.solid & 255) as f32;
                let down = ((s.solid >> 8) & 255) as f32;
                let up = ((s.solid >> 16) & 255) as f32 - 32.;
                (
                    imp.cm_temp_box_model(Vec3([-x, -x, -down]), Vec3([x, x, up])),
                    Vec3::ZERO,
                )
            };
            let origin = if s.solid == q3_shared::game::SOLID_BMODEL {
                q3_bg::bg_evaluate_trajectory(&s.pos, self.cg.physics_time)?
            } else {
                self.cg_entities[i].lerp_origin
            };
            let mut tr =
                imp.cm_transformed_box_trace(start, end, mins, maxs, model, mask, origin, angles)?;
            if tr.allsolid || tr.fraction < hit.fraction {
                tr.entity_num = s.number;
                *hit = tr;
            } else if tr.startsolid {
                hit.startsolid = true;
            }
            if hit.allsolid {
                break;
            }
        }
        Ok(())
    }

    /// `CG_PointContents`.
    /// ioq3 fix: transform the contents query using the interpolated brush pose.
    pub fn point_contents(
        &self,
        imp: &mut dyn CgameImport,
        point: Vec3,
        pass_entity_num: i32,
    ) -> Q3Result<i32> {
        let mut contents = imp.cm_point_contents(point, 0)?;
        for &i in &self.predict.solid_entities {
            let s = &self.cg_entities[i].current_state;
            if s.number != pass_entity_num && s.solid == q3_shared::game::SOLID_BMODEL {
                let m = imp.cm_inline_model(s.modelindex)?;
                if m == 0 {
                    continue;
                }
                contents |= imp.cm_transformed_point_contents(
                    point,
                    m,
                    self.cg_entities[i].lerp_origin,
                    self.cg_entities[i].lerp_angles,
                )?;
            }
        }
        Ok(contents)
    }

    pub(crate) fn interpolates_player(&self, ps: &q3_shared::state::PlayerState) -> bool {
        self.cg.demo_playback
            || ps.pm_flags & q3_bg::PMF_FOLLOW != 0
            || self.cv.cg_nopredict.integer != 0
            || self.cv.cg_synchronous_clients.integer != 0
    }

    /// `CG_InterpolatePlayerState`.
    fn interpolate_player_state(
        &self,
        imp: &mut dyn CgameImport,
        grab_angles: bool,
    ) -> Q3Result<q3_shared::state::PlayerState> {
        let prev = self.snap();
        let mut ps = prev.ps;
        if grab_angles {
            let latest = imp.get_current_cmd_number();
            if let Some(cmd) = imp.get_user_cmd(latest)? {
                q3_bg::pm_update_view_angles(&mut ps, &cmd);
            }
        }
        let Some(slot) = self.cg.next_snap else {
            return Ok(ps);
        };
        let next = &self.cg.active_snapshots[slot];
        if !self.cg.next_frame_teleport && next.server_time > prev.server_time {
            let f = (self.cg.time - prev.server_time) as f32
                / (next.server_time - prev.server_time) as f32;
            let cycle = next.ps.bob_cycle
                + if next.ps.bob_cycle < ps.bob_cycle {
                    256
                } else {
                    0
                };
            ps.bob_cycle = (ps.bob_cycle as f32 + f * (cycle - ps.bob_cycle) as f32) as i32;
            ps.origin += (next.ps.origin - ps.origin) * f;
            ps.velocity += (next.ps.velocity - ps.velocity) * f;
            if !grab_angles {
                for i in 0..3 {
                    ps.viewangles[i] =
                        q3_shared::math::lerp_angle(ps.viewangles[i], next.ps.viewangles[i], f);
                }
            }
        }
        Ok(ps)
    }

    /// `CG_TouchItem`.
    /// ioq3 fix: verify the item type before comparing its flag tag.
    fn touch_item(&mut self, ps: &mut q3_shared::state::PlayerState, i: usize) -> Q3Result<()> {
        use q3_bg::*;
        let cent = &mut self.cg_entities[i];
        let s = &mut cent.current_state;
        if self.cv.cg_predict_items.integer == 0
            || !bg_player_touches_item(ps, s, self.cg.time)?
            || cent.misc_time == self.cg.time
            || !bg_can_item_be_grabbed(self.cgs.gametype, s, ps)?
        {
            return Ok(());
        }
        let item = &BG_ITEMLIST[s.modelindex as usize];
        if self.cgs.gametype == GT_CTF
            && item.gi_type == IT_TEAM
            && matches!(
                (ps.persistant[PERS_TEAM], item.gi_tag),
                (TEAM_RED, PW_REDFLAG) | (TEAM_BLUE, PW_BLUEFLAG)
            )
        {
            return Ok(());
        }
        bg_add_predictable_event_to_playerstate(EV_ITEM_PICKUP, s.modelindex, ps);
        s.e_flags |= EF_NODRAW;
        cent.misc_time = self.cg.time;
        if item.gi_type == IT_WEAPON {
            ps.stats[STAT_WEAPONS] |= 1 << item.gi_tag;
            if ps.ammo[item.gi_tag as usize] == 0 {
                ps.ammo[item.gi_tag as usize] = 1;
            }
        }
        Ok(())
    }

    /// `CG_TouchTriggerPrediction`.
    fn touch_trigger_prediction(
        &mut self,
        imp: &mut dyn CgameImport,
        pm: &mut q3_bg::Pmove<'_>,
    ) -> Q3Result<()> {
        use q3_bg::*;
        if pm.ps.stats[STAT_HEALTH] <= 0 || !matches!(pm.ps.pm_type, PM_NORMAL | PM_SPECTATOR) {
            return Ok(());
        }
        for j in 0..self.predict.trigger_entities.len() {
            let i = self.predict.trigger_entities[j];
            let s = &self.cg_entities[i].current_state;
            if s.e_type == ET_ITEM && pm.ps.pm_type != PM_SPECTATOR {
                self.touch_item(pm.ps, i)?;
                continue;
            }
            if s.solid != q3_shared::game::SOLID_BMODEL {
                continue;
            }
            let model = imp.cm_inline_model(s.modelindex)?;
            if model == 0
                || !imp
                    .cm_box_trace(pm.ps.origin, pm.ps.origin, pm.mins, pm.maxs, model, -1)?
                    .startsolid
            {
                continue;
            }
            if s.e_type == ET_TELEPORT_TRIGGER {
                self.cg.hyperspace = true;
            } else if s.e_type == ET_PUSH_TRIGGER {
                bg_touch_jump_pad(pm.ps, s);
            }
        }
        if pm.ps.jumppad_frame != pm.ps.pmove_framecount {
            pm.ps.jumppad_frame = 0;
            pm.ps.jumppad_ent = 0;
        }
        Ok(())
    }

    /// `CG_PredictPlayerState`.
    /// ioq3 fix: refresh pmove_msec immediately after clamping the cvar.
    pub fn predict_player_state(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let snap = self.snap();
        let mut ps = snap.ps;
        let mut baseline_time = snap.server_time;
        self.cg.physics_time = baseline_time;
        let previous = self.cg.predicted_player_state;
        let mut correction = None;
        self.cg.hyperspace = false;
        if self.interpolates_player(&ps) {
            let grab_angles = !self.cg.demo_playback && ps.pm_flags & q3_bg::PMF_FOLLOW == 0;
            ps = self.interpolate_player_state(imp, grab_angles)?;
        } else {
            let latest = imp.get_current_cmd_number();
            let step = self.cv.pmove_msec.integer.clamp(8, 33);
            if self.cv.pmove_msec.integer != step {
                imp.cvar_set("pmove_msec", &step.to_string());
                imp.cvar_update(&mut self.cv.pmove_msec)?;
            }
            if self.cg.next_snap.is_some()
                && !self.cg.next_frame_teleport
                && !self.cg.this_frame_teleport
            {
                let next = self.next_snap();
                ps = next.ps;
                baseline_time = next.server_time;
            }
            self.cg.physics_time = baseline_time;
            let first = (latest - q3_common::protocol::CMD_BACKUP as i32 + 1).max(0);
            if first > 0
                && imp.get_user_cmd(first)?.is_some_and(|c| {
                    c.server_time > ps.command_time && c.server_time < self.cg.time
                })
            {
                if !self.cg.valid_pps || self.cg.this_frame_teleport {
                    self.cg.predicted_player_state = ps;
                    self.cg.valid_pps = true;
                }
                return Ok(());
            }
            let last_time = imp
                .get_user_cmd(latest)?
                .map_or(ps.command_time, |c| c.server_time);
            for n in first..=latest {
                let Some(cmd) = imp.get_user_cmd(n)? else {
                    continue;
                };
                if cmd.server_time <= ps.command_time || cmd.server_time > last_time {
                    continue;
                }
                if ps.command_time == previous.command_time
                    && self.cg.valid_pps
                    && !self.cg.this_frame_teleport
                {
                    let (old_position, _) = self.adjust_position_for_mover(
                        ps.origin,
                        ps.viewangles,
                        ps.ground_entity_num,
                        baseline_time,
                        self.cg.old_time,
                    )?;
                    let delta = previous.origin - old_position;
                    if delta.length() > 0.1 {
                        correction = Some(delta);
                    }
                }
                let mut pm = q3_bg::Pmove::new(&mut ps);
                pm.cmd = cmd;
                pm.tracemask = q3_shared::surfaceflags::MASK_PLAYERSOLID;
                if pm.ps.pm_type == q3_bg::PM_DEAD || pm.ps.pm_type == q3_bg::PM_SPECTATOR {
                    pm.tracemask &= !q3_shared::surfaceflags::CONTENTS_BODY;
                }
                pm.pmove_fixed = self.cv.pmove_fixed.integer != 0;
                pm.pmove_msec = self.cv.pmove_msec.integer.clamp(8, 33);
                if pm.pmove_fixed {
                    pm.cmd.server_time = pm.cmd.server_time.div_euclid(pm.pmove_msec)
                        * pm.pmove_msec
                        + if pm.cmd.server_time % pm.pmove_msec != 0 {
                            pm.pmove_msec
                        } else {
                            0
                        };
                }
                let mut env = PredictionWorld {
                    cg: self,
                    imp,
                    error: None,
                };
                q3_bg::pmove(&mut pm, &mut env);
                if let Some(err) = env.error.take() {
                    return Err(err);
                }
                self.touch_trigger_prediction(imp, &mut pm)?;
            }
            (ps.origin, ps.viewangles) = self.adjust_position_for_mover(
                ps.origin,
                ps.viewangles,
                ps.ground_entity_num,
                baseline_time,
                self.cg.time,
            )?;
        }
        if self.cg.this_frame_teleport {
            self.cg.predicted_error = Vec3::ZERO;
        } else if let Some(delta) = correction {
            let decay = self.cv.cg_error_decay.value;
            let factor = if decay > 0. {
                (1. - (self.cg.time - self.cg.predicted_error_time) as f32 / decay).clamp(0., 1.)
            } else {
                0.
            };
            self.cg.predicted_error = self.cg.predicted_error * factor + delta;
            self.cg.predicted_error_time = self.cg.time;
        }
        let old = if self.cg.valid_pps {
            previous
        } else {
            self.snap().ps
        };
        self.cg.predicted_player_state = ps;
        if !self.interpolates_player(&ps) {
            self.transition_player_state(imp, &ps, &old)?;
        }
        self.cg.valid_pps = true;
        Ok(())
    }
}

struct PredictionWorld<'a> {
    cg: &'a Cg,
    imp: &'a mut dyn CgameImport,
    error: Option<q3_common::error::ComError>,
}
impl q3_bg::PmoveEnv for PredictionWorld<'_> {
    fn trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass: i32,
        mask: i32,
    ) -> Trace {
        self.cg
            .trace(self.imp, start, mins, maxs, end, pass, mask)
            .unwrap_or_else(|e| {
                self.error = Some(e);
                Trace::default()
            })
    }
    fn point_contents(&mut self, p: Vec3, pass: i32) -> i32 {
        self.cg
            .point_contents(self.imp, p, pass)
            .unwrap_or_else(|e| {
                self.error = Some(e);
                0
            })
    }
}
