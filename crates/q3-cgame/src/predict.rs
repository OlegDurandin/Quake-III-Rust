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
        let item = &q3_bg::item_list()[s.modelindex as usize];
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
        use q3_bg::{DF_NO_FOOTSTEPS, PERS_TEAM, PM_DEAD, PMF_FOLLOW, TEAM_SPECTATOR};
        use q3_shared::surfaceflags::{CONTENTS_BODY, MASK_PLAYERSOLID};

        self.cg.hyperspace = false;
        let snap_ps = self.snap().ps;
        if !self.cg.valid_pps {
            self.cg.valid_pps = true;
            self.cg.predicted_player_state = snap_ps;
        }
        if self.interpolates_player(&snap_ps) {
            let grab_angles = !self.cg.demo_playback && snap_ps.pm_flags & PMF_FOLLOW == 0;
            self.cg.predicted_player_state = self.interpolate_player_state(imp, grab_angles)?;
            return Ok(());
        }

        let old = self.cg.predicted_player_state;
        let mask = if old.pm_type == PM_DEAD || snap_ps.persistant[PERS_TEAM] == TEAM_SPECTATOR {
            MASK_PLAYERSOLID & !CONTENTS_BODY
        } else {
            MASK_PLAYERSOLID
        };
        let latest = imp.get_current_cmd_number();
        let oldest = latest - q3_common::protocol::CMD_BACKUP as i32 + 1;
        let show = self.cv.cg_showmiss.integer;
        if imp.get_user_cmd(oldest)?.is_some_and(|c| c.server_time > snap_ps.command_time && c.server_time < self.cg.time) {
            if show != 0 { imp.print("exceeded PACKET_BACKUP on commands\n"); }
            return Ok(());
        }
        let latest_time = imp.get_user_cmd(latest)?.unwrap_or_default().server_time;
        let base = if self.cg.next_snap.is_some() && !self.cg.next_frame_teleport && !self.cg.this_frame_teleport {
            self.next_snap()
        } else { self.snap() };
        let mut ps = base.ps;
        self.cg.physics_time = base.server_time;
        let step = self.cv.pmove_msec.integer.clamp(8, 33);
        if self.cv.pmove_msec.integer != step {
            imp.cvar_set("pmove_msec", &step.to_string());
            imp.cvar_update(&mut self.cv.pmove_msec)?;
        }
        let fixed = self.cv.pmove_fixed.integer != 0;
        let mut moved = false;
        let mut last_time = 0;
        for n in oldest..=latest {
            let Some(mut cmd) = imp.get_user_cmd(n)? else { continue };
            last_time = cmd.server_time;
            if fixed { q3_bg::pm_update_view_angles(&mut ps, &cmd); }
            if cmd.server_time <= ps.command_time || cmd.server_time > latest_time { continue; }
            if ps.command_time == old.command_time {
                if self.cg.this_frame_teleport {
                    self.cg.predicted_error = Vec3::ZERO;
                    if show != 0 { imp.print("PredictionTeleport\n"); }
                    self.cg.this_frame_teleport = false;
                } else {
                    let (adjusted, _) = self.adjust_position_for_mover(ps.origin, ps.viewangles, ps.ground_entity_num, self.cg.physics_time, self.cg.old_time)?;
                    let delta = old.origin - adjusted;
                    let len = delta.length();
                    if show != 0 && old.origin != adjusted { imp.print("prediction error\n"); }
                    if len > 0.1 {
                        if show != 0 { imp.print(&format!("Prediction miss: {len:.6}\n")); }
                        if self.cv.cg_error_decay.integer != 0 {
                            let age = (self.cg.time - self.cg.predicted_error_time) as f32;
                            let decay = self.cv.cg_error_decay.value;
                            let factor = ((decay-age)/decay).max(0.);
                            if factor > 0. && show != 0 { imp.print(&format!("Double prediction decay: {factor:.6}\n")); }
                            self.cg.predicted_error *= factor;
                        } else { self.cg.predicted_error = Vec3::ZERO; }
                        self.cg.predicted_error += delta;
                        self.cg.predicted_error_time = self.cg.old_time;
                    }
                }
            }
            if fixed { cmd.server_time = cmd.server_time.wrapping_add(step-1) / step * step; }
            last_time = cmd.server_time;
            let mut pm = q3_bg::Pmove::new(&mut ps);
            pm.cmd = cmd;
            pm.tracemask = mask;
            pm.no_footsteps = self.cgs.dmflags & DF_NO_FOOTSTEPS != 0;
            pm.pmove_fixed = fixed;
            pm.pmove_msec = step;
            let mut env = PredictionWorld { cg: self, imp, error: None };
            q3_bg::pmove(&mut pm, &mut env);
            if let Some(err) = env.error { return Err(err); }
            moved = true;
            self.touch_trigger_prediction(imp, &mut pm)?;
        }
        if show > 1 { imp.print(&format!("[{last_time} : {}] ", self.cg.time)); }
        self.cg.predicted_player_state = ps;
        if !moved {
            if show != 0 { imp.print("not moved\n"); }
            return Ok(());
        }
        (ps.origin, ps.viewangles) = self.adjust_position_for_mover(ps.origin, ps.viewangles, ps.ground_entity_num, self.cg.physics_time, self.cg.time)?;
        self.cg.predicted_player_state = ps;
        if show != 0 && ps.event_sequence > old.event_sequence + q3_shared::MAX_PS_EVENTS as i32 {
            imp.print("WARNING: dropped event\n");
        }
        self.transition_player_state(imp, &ps, &old)?;
        if show != 0 && self.cg.event_sequence > ps.event_sequence {
            imp.print("WARNING: double event\n");
            self.cg.event_sequence = ps.event_sequence;
        }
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
