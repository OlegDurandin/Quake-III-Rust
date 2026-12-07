//! Things that happen on snapshot transition, not necessarily every single
//! rendered frame (port of `code/cgame/cg_snapshot.c`).

use q3_common::error::Q3Result;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_ProcessSnapshots`.
    pub fn process_snapshots(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_common::protocol::{SNAPFLAG_NOT_ACTIVE, SNAPFLAG_SERVERCOUNT};
        let (latest, time) = imp.get_current_snapshot_number();
        self.cg.latest_snapshot_num = latest;
        self.cg.latest_snapshot_time = time;
        self.cg.this_frame_teleport = false;
        loop {
            if self.cg.next_snap.is_none() {
                if self.cgs.processed_snapshot_num >= latest {
                    break;
                }
                self.cgs.processed_snapshot_num += 1;
                let slot = 1 - self.cg.snap.unwrap_or(1);
                if !imp.get_snapshot(self.cgs.processed_snapshot_num, &mut self.cg.active_snapshots[slot])? {
                    self.add_lagometer_snapshot_info(None);
                    continue;
                }
                let snap = &self.cg.active_snapshots[slot];
                self.add_lagometer_snapshot_info(Some((snap.ping, snap.snap_flags)));
                if self.cg.active_snapshots[slot].snap_flags & SNAPFLAG_NOT_ACTIVE != 0 {
                    continue;
                }
                self.cg.next_snap = Some(slot);
            }
            let slot = self.cg.next_snap.unwrap();
            if self.cg.snap.is_some()
                && self.cg.active_snapshots[slot].server_time > self.cg.time
                && (self.cg.active_snapshots[slot].snap_flags ^ self.snap().snap_flags) & SNAPFLAG_SERVERCOUNT == 0
            {
                break;
            }
            let seq = self.cg.active_snapshots[slot].server_command_sequence;
            self.execute_new_server_commands(imp, seq)?;
            let next = &self.cg.active_snapshots[slot];
            self.cg.this_frame_teleport |= self.cg.snap.is_none_or(|old| {
                let prev = &self.cg.active_snapshots[old];
                prev.ps.client_num != next.ps.client_num
                    || (prev.ps.e_flags ^ next.ps.e_flags) & q3_bg::EF_TELEPORT_BIT != 0
                    || (prev.snap_flags ^ next.snap_flags) & SNAPFLAG_SERVERCOUNT != 0
            });
            let restarted = self.cg.snap.is_some_and(|old| {
                (self.cg.active_snapshots[old].snap_flags ^ next.snap_flags) & SNAPFLAG_SERVERCOUNT != 0
            });
            let previous = self.cg.snap.map(|old| self.cg.active_snapshots[old].server_time);
            for cent in &mut self.cg_entities {
                cent.current_valid = false;
                cent.interpolate = false;
            }
            for st in next.entities() {
                let Some(cent) = self.cg_entities.get_mut(st.number as usize) else {
                    continue;
                };
                if restarted
                    || previous != Some(cent.snap_shot_time)
                    || cent.current_state.e_type != st.e_type
                    || (cent.current_state.e_flags ^ st.e_flags) & q3_bg::EF_TELEPORT_BIT != 0
                {
                    cent.lerp_origin = q3_bg::bg_evaluate_trajectory(&st.pos, next.server_time)?;
                    cent.lerp_angles = q3_bg::bg_evaluate_trajectory(&st.apos, next.server_time)?;
                    if restarted
                        || previous.is_none()
                        || cent.snap_shot_time < self.cg.time.saturating_sub(q3_bg::EVENT_VALID_MSEC)
                    {
                        cent.previous_event = 0;
                    }
                    cent.pe = Default::default();
                    cent.trail_time = next.server_time;
                    cent.misc_time = 0;
                    cent.item_respawn_time = None;
                    cent.pe.legs.yaw_angle = st.apos.tr_base[1];
                    cent.pe.torso.yaw_angle = st.apos.tr_base[1];
                    cent.pe.torso.pitch_angle = st.apos.tr_base[0];
                }
                cent.snap_shot_time = next.server_time;
                cent.current_state = *st;
                cent.current_valid = true;
            }

            let ps = next.ps;
            let previous_ps = self.cg.snap.map(|old| self.cg.active_snapshots[old].ps);
            self.cg.snap = Some(slot);
            self.cg.next_snap = None;
            for j in 0..self.snap().entities().len() {
                let n = self.snap().entities()[j].number as usize;
                if n < q3_shared::MAX_GENTITIES {
                    self.check_events(imp, n)?;
                }
            }
            if let Some(old) = previous_ps {
                if self.interpolates_player(&ps) {
                    self.transition_player_state(imp, &ps, &old)?;
                } else {
                    self.check_changed_predictable_events(imp, &ps)?;
                }
            } else {
                self.cg.event_sequence = ps.event_sequence;
                self.respawn();
            }
        }
        if let Some(i) = self.cg.snap {
            let cur = &self.cg.active_snapshots[i];
            self.cg.time = self.cg.time.max(cur.server_time);
            self.cg.frame_interpolation = 0.;
            if let Some(j) = self.cg.next_snap {
                let next = &self.cg.active_snapshots[j];
                let dt = next.server_time - cur.server_time;
                self.cg.next_frame_teleport = (cur.ps.e_flags ^ next.ps.e_flags) & q3_bg::EF_TELEPORT_BIT != 0
                    || cur.ps.client_num != next.ps.client_num
                    || (cur.snap_flags ^ next.snap_flags) & SNAPFLAG_SERVERCOUNT != 0;
                if dt > 0 {
                    self.cg.frame_interpolation = ((self.cg.time - cur.server_time) as f32 / dt as f32).clamp(0., 1.);
                }
                for st in next.entities() {
                    if let Some(c) = self.cg_entities.get_mut(st.number as usize) {
                        c.next_state = *st;
                        c.interpolate = c.current_valid
                            && c.current_state.e_type == st.e_type
                            && (c.current_state.e_flags ^ st.e_flags) & q3_bg::EF_TELEPORT_BIT == 0
                            && (cur.snap_flags ^ next.snap_flags) & SNAPFLAG_SERVERCOUNT == 0;
                    }
                }
            }
        }
        Ok(())
    }
}
