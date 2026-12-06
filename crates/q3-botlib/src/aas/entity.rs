//! Entity state as the AAS sees it.
//!
//! Port of `code/botlib/be_aas_entity.c`. The game reports every entity
//! each frame (`AAS_UpdateEntity`); entities that move or change size are
//! relinked into the AAS areas they touch, so traces and route checks can
//! find them.

use q3_shared::math::Vec3;
use q3_shared::state::Pod;
use q3_shared::ENTITYNUM_WORLD;

use super::{AasEntityInfo, AasWorld, SOLID_BBOX, SOLID_BSP};
use crate::aasfile::PRESENCE_NORMAL;
use crate::{bot_print, BotImport, BLERR_INVALIDENTITYNUMBER, BLERR_NOAASFILE, BLERR_NOERROR, PRT_FATAL, PRT_MESSAGE};

/// Entity types as the botlib numbers them (`ET_*` in `be_aas_entity.c`).
pub const ET_GENERAL: i32 = 0;
pub const ET_PLAYER: i32 = 1;
pub const ET_ITEM: i32 = 2;
pub const ET_MISSILE: i32 = 3;
pub const ET_MOVER: i32 = 4;

/// `bot_entitystate_t` (game/botlib.h): what the game reports about an
/// entity each frame. Crosses the game module boundary, so C layout.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BotEntityState {
    pub kind: i32,
    pub flags: i32,
    pub origin: Vec3,
    pub angles: Vec3,
    pub old_origin: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub groundent: i32,
    pub solid: i32,
    pub modelindex: i32,
    pub modelindex2: i32,
    pub frame: i32,
    pub event: i32,
    pub event_parm: i32,
    pub powerups: i32,
    pub weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,
}

// SAFETY: repr(C), only i32 and f32 fields, no padding.
unsafe impl Pod for BotEntityState {}

/// `aas_entity_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AasEntity {
    pub i: AasEntityInfo,
    /// Head of the entity's list of area links.
    pub areas: Option<usize>,
    /// BSP leaf links (never used by the botlib; always `None`).
    pub leaves: Option<usize>,
}

/// `bsp_entdata_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BspEntData {
    pub origin: Vec3,
    pub angles: Vec3,
    pub absmins: Vec3,
    pub absmaxs: Vec3,
    pub solid: i32,
    pub modelnum: i32,
}

impl AasWorld {
    fn entnum_ok(&self, entnum: i32) -> bool {
        entnum >= 0 && entnum < self.links.maxentities && (entnum as usize) < self.links.entities.len()
    }

    /// `AAS_UpdateEntity`: stores the new state of an entity and relinks it
    /// into the areas if it moved, turned (BSP models) or changed size.
    /// `None` unlinks the entity.
    ///
    /// Added check: an out-of-range `entnum` returns
    /// `BLERR_INVALIDENTITYNUMBER` (C indexes the array unchecked).
    pub fn update_entity(&mut self, imp: &mut dyn BotImport, entnum: i32, state: Option<&BotEntityState>) -> i32 {
        if !self.loaded {
            bot_print!(PRT_MESSAGE, "AAS_UpdateEntity: not loaded\n");
            return BLERR_NOAASFILE;
        }
        if !self.entnum_ok(entnum) {
            return BLERR_INVALIDENTITYNUMBER;
        }
        let e = entnum as usize;
        let Some(state) = state else {
            let (areas, leaves) = (self.links.entities[e].areas, self.links.entities[e].leaves);
            self.unlink_from_areas(areas);
            self.unlink_from_bsp_leaves(leaves);
            self.links.entities[e].areas = None;
            self.links.entities[e].leaves = None;
            return BLERR_NOERROR;
        };
        let time = self.time;
        let first_frame = self.numframes == 1;
        let ent = &mut self.links.entities[e].i;
        ent.update_time = time - ent.ltime;
        ent.kind = state.kind;
        ent.flags = state.flags;
        ent.ltime = time;
        ent.lastvisorigin = ent.origin;
        ent.old_origin = state.old_origin;
        ent.solid = state.solid;
        ent.groundent = state.groundent;
        ent.modelindex = state.modelindex;
        ent.modelindex2 = state.modelindex2;
        ent.frame = state.frame;
        ent.event = state.event;
        ent.event_parm = state.event_parm;
        ent.powerups = state.powerups;
        ent.weapon = state.weapon;
        ent.legs_anim = state.legs_anim;
        ent.torso_anim = state.torso_anim;
        ent.number = entnum;
        ent.valid = 1;
        // everything is linked on the first frame
        let mut relink = first_frame;
        if ent.solid == SOLID_BSP {
            if state.angles != ent.angles {
                ent.angles = state.angles;
                relink = true;
            }
            // the bounds are not rotated (as in C)
            let (modelindex, angles) = (ent.modelindex, ent.angles);
            let (mins, maxs, _) = self.bsp_model_mins_maxs_origin(imp, modelindex, angles);
            let ent = &mut self.links.entities[e].i;
            ent.mins = mins;
            ent.maxs = maxs;
        } else if ent.solid == SOLID_BBOX {
            if state.mins != ent.mins || state.maxs != ent.maxs {
                ent.mins = state.mins;
                ent.maxs = state.maxs;
                relink = true;
            }
            ent.angles = state.angles;
        }
        let ent = &mut self.links.entities[e].i;
        if state.origin != ent.origin {
            ent.origin = state.origin;
            relink = true;
        }
        if relink && entnum != ENTITYNUM_WORLD {
            let absmins = ent.mins + ent.origin;
            let absmaxs = ent.maxs + ent.origin;
            let areas = self.links.entities[e].areas;
            self.unlink_from_areas(areas);
            // link with the largest presence box
            self.links.entities[e].areas = self.link_entity_client_bbox(absmins, absmaxs, entnum, PRESENCE_NORMAL);
            let leaves = self.links.entities[e].leaves;
            self.unlink_from_bsp_leaves(leaves);
            self.links.entities[e].leaves = self.bsp_link_entity(absmins, absmaxs, entnum, 0);
        }
        BLERR_NOERROR
    }

    /// `AAS_EntityInfo`: zeroed if not initialized or out of range.
    pub fn entity_info(&self, entnum: i32) -> AasEntityInfo {
        if !self.initialized {
            bot_print!(PRT_FATAL, "AAS_EntityInfo: aasworld not initialized\n");
            return AasEntityInfo::default();
        }
        if !self.entnum_ok(entnum) {
            bot_print!(PRT_FATAL, "AAS_EntityInfo: entnum {} out of range\n", entnum);
            return AasEntityInfo::default();
        }
        self.links.entities[entnum as usize].i
    }

    /// `AAS_EntityOrigin`.
    pub fn entity_origin(&self, entnum: i32) -> Vec3 {
        if !self.entnum_ok(entnum) {
            bot_print!(PRT_FATAL, "AAS_EntityOrigin: entnum {} out of range\n", entnum);
            return Vec3::default();
        }
        self.links.entities[entnum as usize].i.origin
    }

    /// `AAS_EntityModelindex`.
    pub fn entity_modelindex(&self, entnum: i32) -> i32 {
        if !self.entnum_ok(entnum) {
            bot_print!(PRT_FATAL, "AAS_EntityModelindex: entnum {} out of range\n", entnum);
            return 0;
        }
        self.links.entities[entnum as usize].i.modelindex
    }

    /// `AAS_EntityType`.
    pub fn entity_type(&self, entnum: i32) -> i32 {
        if !self.initialized {
            return 0;
        }
        if !self.entnum_ok(entnum) {
            bot_print!(PRT_FATAL, "AAS_EntityType: entnum {} out of range\n", entnum);
            return 0;
        }
        self.links.entities[entnum as usize].i.kind
    }

    /// `AAS_EntityModelNum`.
    pub fn entity_model_num(&self, entnum: i32) -> i32 {
        if !self.initialized {
            return 0;
        }
        if !self.entnum_ok(entnum) {
            bot_print!(PRT_FATAL, "AAS_EntityModelNum: entnum {} out of range\n", entnum);
            return 0;
        }
        self.links.entities[entnum as usize].i.modelindex
    }

    /// `AAS_OriginOfMoverWithModelNum`: the origin of the first mover using
    /// inline model `modelnum`.
    pub fn origin_of_mover_with_model_num(&self, modelnum: i32) -> Option<Vec3> {
        self.links
            .entities
            .iter()
            .take(self.links.maxentities.max(0) as usize)
            .find(|e| e.i.kind == ET_MOVER && e.i.modelindex == modelnum)
            .map(|e| e.i.origin)
    }

    /// `AAS_EntitySize`: `(mins, maxs)`, or `None` where C leaves the
    /// outputs untouched.
    pub fn entity_size(&self, entnum: i32) -> Option<(Vec3, Vec3)> {
        if !self.initialized {
            return None;
        }
        if !self.entnum_ok(entnum) {
            bot_print!(PRT_FATAL, "AAS_EntitySize: entnum {} out of range\n", entnum);
            return None;
        }
        let e = &self.links.entities[entnum as usize].i;
        Some((e.mins, e.maxs))
    }

    /// `AAS_EntityBSPData`.
    pub fn entity_bsp_data(&self, entnum: i32) -> BspEntData {
        let e = &self.links.entities[entnum as usize].i;
        BspEntData {
            origin: e.origin,
            angles: e.angles,
            absmins: e.origin + e.mins,
            absmaxs: e.origin + e.maxs,
            solid: e.solid,
            modelnum: e.modelindex - 1,
        }
    }

    /// `AAS_ResetEntityLinks`: forgets all links (the link heap is reset
    /// separately).
    pub fn reset_entity_links(&mut self) {
        for e in &mut self.links.entities {
            e.areas = None;
            e.leaves = None;
        }
    }

    /// `AAS_InvalidateEntities`: marks every entity not updated this frame.
    pub fn invalidate_entities(&mut self) {
        for (i, e) in self.links.entities.iter_mut().enumerate() {
            e.i.valid = 0;
            e.i.number = i as i32;
        }
    }

    /// `AAS_UnlinkInvalidEntities`: unlinks the entities that weren't
    /// updated last frame.
    pub fn unlink_invalid_entities(&mut self) {
        for i in 0..self.links.entities.len() {
            let e = self.links.entities[i];
            if e.i.valid == 0 {
                self.unlink_from_areas(e.areas);
                self.links.entities[i].areas = None;
                self.unlink_from_bsp_leaves(e.leaves);
                self.links.entities[i].leaves = None;
            }
        }
    }

    /// `AAS_NearestEntity`: the closest entity with `modelindex` within 40
    /// units horizontally on each axis of `origin`, 0 if none.
    ///
    /// ioq3 fix: `fabsf` instead of the integer `abs` on the float deltas.
    pub fn nearest_entity(&self, origin: Vec3, modelindex: i32) -> i32 {
        let mut bestentnum = 0;
        let mut bestdist = 99999.0f32;
        for (i, e) in self.links.entities.iter().enumerate() {
            if e.i.modelindex != modelindex {
                continue;
            }
            let dir = e.i.origin - origin;
            if dir.0[0].abs() < 40.0 && dir.0[1].abs() < 40.0 {
                let dist = dir.length();
                if dist < bestdist {
                    bestdist = dist;
                    bestentnum = i as i32;
                }
            }
        }
        bestentnum
    }

    /// `AAS_BestReachableEntityArea`.
    pub fn best_reachable_entity_area(&self, entnum: i32) -> i32 {
        if !self.entnum_ok(entnum) {
            return 0;
        }
        let areas = self.link_areas(self.links.entities[entnum as usize].areas);
        self.best_reachable_link_area(&areas)
    }

    /// `AAS_NextEntity`: the next valid entity after `entnum`, 0 if none.
    pub fn next_entity(&self, entnum: i32) -> i32 {
        if !self.loaded {
            return 0;
        }
        let mut entnum = entnum.max(-1);
        loop {
            entnum += 1;
            if entnum >= self.links.maxentities || entnum as usize >= self.links.entities.len() {
                return 0;
            }
            if self.links.entities[entnum as usize].i.valid != 0 {
                return entnum;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_state_layout() {
        // bot_entitystate_t: 2 ints, 5 vec3s, 11 ints
        assert_eq!(std::mem::size_of::<BotEntityState>(), 4 * (2 + 15 + 11));
        assert_eq!(std::mem::offset_of!(BotEntityState, groundent), 68);
    }
}
