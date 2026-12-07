//! Snapshot transitions from `code/cgame/cg_snapshot.c`.

use q3_common::error::Q3Result;
use q3_common::protocol::{SNAPFLAG_NOT_ACTIVE, SNAPFLAG_SERVERCOUNT};

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_ResetEntity`.
    fn reset_entity(&mut self, imp: &mut dyn CgameImport, n: usize) -> Q3Result<()> {
        let time = self.snap().server_time;
        let cent = &mut self.cg_entities[n];
        if cent.snap_shot_time < self.cg.time.saturating_sub(q3_bg::EVENT_VALID_MSEC) {
            cent.previous_event = 0;
        }
        cent.trail_time = time;
        cent.lerp_origin = cent.current_state.origin;
        cent.lerp_angles = cent.current_state.angles;
        if cent.current_state.e_type == q3_bg::ET_PLAYER {
            self.reset_player_entity(imp, n)?;
        }
        Ok(())
    }

    /// `CG_TransitionEntity`.
    fn transition_entity(&mut self, imp: &mut dyn CgameImport, n: usize) -> Q3Result<()> {
        let cent = &mut self.cg_entities[n];
        cent.current_state = cent.next_state;
        cent.current_valid = true;
        if !cent.interpolate {
            self.reset_entity(imp, n)?;
        }
        self.cg_entities[n].interpolate = false;
        self.check_events(imp, n)
    }

    /// `CG_SetInitialSnapshot`.
    fn set_initial_snapshot(&mut self, imp: &mut dyn CgameImport, slot: usize) -> Q3Result<()> {
        self.cg.snap = Some(slot);
        let snap = &mut self.cg.active_snapshots[slot];
        let n = snap.ps.client_num as usize;
        let cent = self
            .cg_entities
            .get_mut(n)
            .ok_or_else(|| imp.error("Invalid snapshot client"))?;
        q3_bg::bg_player_state_to_entity_state(&mut snap.ps, &mut cent.current_state, false);
        let seq = snap.server_command_sequence;
        self.build_solid_list();
        self.execute_new_server_commands(imp, seq)?;
        self.respawn();
        for i in 0..self.snap().entities().len() {
            let state = self.snap().entities()[i];
            let n = state.number as usize;
            let cent = self
                .cg_entities
                .get_mut(n)
                .ok_or_else(|| imp.error("Invalid snapshot entity"))?;
            cent.current_state = state;
            cent.interpolate = false;
            cent.current_valid = true;
            self.reset_entity(imp, n)?;
            self.check_events(imp, n)?;
        }
        Ok(())
    }

    /// `CG_TransitionSnapshot`.
    fn transition_snapshot(&mut self, imp: &mut dyn CgameImport, slot: usize) -> Q3Result<()> {
        self.execute_new_server_commands(
            imp,
            self.cg.active_snapshots[slot].server_command_sequence,
        )?;
        let old = self
            .cg
            .snap
            .ok_or_else(|| imp.error("CG_TransitionSnapshot: NULL cg.snap"))?;
        for state in self.cg.active_snapshots[old].entities() {
            self.cg_entities[state.number as usize].current_valid = false;
        }
        self.cg.snap = Some(slot);
        let snap = &mut self.cg.active_snapshots[slot];
        let n = snap.ps.client_num as usize;
        let cent = &mut self.cg_entities[n];
        q3_bg::bg_player_state_to_entity_state(&mut snap.ps, &mut cent.current_state, false);
        cent.interpolate = false;
        for i in 0..self.snap().entities().len() {
            let n = self.snap().entities()[i].number as usize;
            self.transition_entity(imp, n)?;
            self.cg_entities[n].snap_shot_time = self.snap().server_time;
        }
        self.cg.next_snap = None;
        let ps = self.snap().ps;
        let ops = self.cg.active_snapshots[old].ps;
        if (ps.e_flags ^ ops.e_flags) & q3_bg::EF_TELEPORT_BIT != 0 {
            self.cg.this_frame_teleport = true;
        }
        if self.interpolates_player(&ps) {
            self.transition_player_state(imp, &ps, &ops)?;
        } else {
            self.check_changed_predictable_events(imp, &ps)?;
        }
        Ok(())
    }

    /// `CG_SetNextSnap`.
    fn set_next_snap(&mut self, imp: &mut dyn CgameImport, slot: usize) -> Q3Result<()> {
        let old_client = self.snap().ps.client_num;
        let old_flags = self.snap().ps.e_flags;
        let old_snap_flags = self.snap().snap_flags;
        self.cg.next_snap = Some(slot);
        let snap = &mut self.cg.active_snapshots[slot];
        let n = snap.ps.client_num as usize;
        let cent = self
            .cg_entities
            .get_mut(n)
            .ok_or_else(|| imp.error("Invalid snapshot client"))?;
        q3_bg::bg_player_state_to_entity_state(&mut snap.ps, &mut cent.next_state, false);
        self.cg_entities[old_client as usize].interpolate = true;
        for state in snap.entities() {
            let cent = self
                .cg_entities
                .get_mut(state.number as usize)
                .ok_or_else(|| imp.error("Invalid snapshot entity"))?;
            cent.next_state = *state;
            cent.interpolate = cent.current_valid
                && (cent.current_state.e_flags ^ state.e_flags) & q3_bg::EF_TELEPORT_BIT == 0;
        }
        self.cg.next_frame_teleport = (snap.ps.e_flags ^ old_flags) & q3_bg::EF_TELEPORT_BIT != 0
            || old_client != snap.ps.client_num
            || (snap.snap_flags ^ old_snap_flags) & SNAPFLAG_SERVERCOUNT != 0;
        self.build_solid_list();
        Ok(())
    }

    /// `CG_ReadNextSnapshot`.
    /// ioq3 fix: terminate the out-of-range diagnostic with a newline.
    fn read_next_snapshot(&mut self, imp: &mut dyn CgameImport) -> Q3Result<Option<usize>> {
        if self
            .cg
            .latest_snapshot_num
            .saturating_sub(self.cgs.processed_snapshot_num)
            > 1000
        {
            imp.print(&format!(
                "WARNING: CG_ReadNextSnapshot: way out of range, {} > {}\n",
                self.cg.latest_snapshot_num, self.cgs.processed_snapshot_num
            ));
        }
        while self.cgs.processed_snapshot_num < self.cg.latest_snapshot_num {
            let slot = 1 - self.cg.snap.unwrap_or(1);
            self.cgs.processed_snapshot_num += 1;
            let snap = &mut self.cg.active_snapshots[slot];
            if imp.get_snapshot(self.cgs.processed_snapshot_num, snap)? {
                let info = (snap.ping, snap.snap_flags);
                self.add_lagometer_snapshot_info(Some(info));
                return Ok(Some(slot));
            }
            self.add_lagometer_snapshot_info(None);
        }
        Ok(None)
    }

    /// `CG_ProcessSnapshots`.
    pub fn process_snapshots(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let (latest, time) = imp.get_current_snapshot_number();
        if latest < self.cg.latest_snapshot_num {
            return Err(imp.error("CG_ProcessSnapshots: n < cg.latestSnapshotNum"));
        }
        self.cg.latest_snapshot_num = latest;
        self.cg.latest_snapshot_time = time;
        self.cg.this_frame_teleport = false;
        while self.cg.snap.is_none() {
            let Some(slot) = self.read_next_snapshot(imp)? else {
                return Ok(());
            };
            if self.cg.active_snapshots[slot].snap_flags & SNAPFLAG_NOT_ACTIVE == 0 {
                self.set_initial_snapshot(imp, slot)?;
            }
        }
        loop {
            let slot = if let Some(slot) = self.cg.next_snap {
                slot
            } else {
                let Some(slot) = self.read_next_snapshot(imp)? else {
                    break;
                };
                self.set_next_snap(imp, slot)?;
                if self.cg.active_snapshots[slot].server_time < self.snap().server_time {
                    return Err(imp.error("CG_ProcessSnapshots: Server time went backwards"));
                }
                slot
            };
            if self.cg.time >= self.snap().server_time
                && self.cg.time < self.cg.active_snapshots[slot].server_time
            {
                break;
            }
            self.transition_snapshot(imp, slot)?;
        }
        self.cg.time = self.cg.time.max(self.snap().server_time);
        Ok(())
    }
}
