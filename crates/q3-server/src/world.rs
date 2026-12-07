//! World query functions: entity linking, area queries, traces and point
//! contents against the world and the game's entities.
//!
//! Port of `code/server/sv_world.c`. To avoid linearly searching through
//! lists of entities during environment testing, the world is carved up
//! with an evenly spaced, axially aligned bsp tree. Entities are kept in
//! chains either at the final leafs, or at the first node that splits them,
//! which prevents having to deal with multiple fragments of a single entity.
//!
//! The game's entities live in VM memory (QVM) or in the server's
//! [`NativeGameData`](crate::NativeGameData) (native game). These functions
//! take the entity's index in the game's entity array where C takes a
//! `sharedEntity_t *`; as in C the server entity is found from `s.number`.

use q3_common::cm::ClipHandle;
use q3_common::error::{ComError, Q3Result};
use q3_shared::game::{SOLID_BMODEL, SVF_CAPSULE, SharedEntity};
use q3_shared::math::{Vec3, radius_from_bounds};
use q3_shared::state::Trace;
use q3_shared::surfaceflags::{CONTENTS_BODY, CONTENTS_SOLID};
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD, MAX_GENTITIES, com_dprintf, com_printf};

use crate::{Ctx, GameData, MAX_ENT_CLUSTERS, ServerState};

const AREA_DEPTH: i32 = 4;
const AREA_NODES: usize = 64;
const MAX_TOTAL_ENT_LEAFS: usize = 128;

/// `worldSector_t`.
#[derive(Debug, Clone, Copy, Default)]
struct WorldSector {
    /// -1 = leaf node.
    axis: i32,
    dist: f32,
    children: [usize; 2],
    /// Head of the chain of entities (svEntities indexes).
    entities: Option<usize>,
}

/// The sector tree (`sv_worldSectors`).
#[derive(Debug, Default)]
pub struct World {
    sectors: Vec<WorldSector>,
}

impl World {
    /// `SV_CreateworldSector`: builds a uniformly subdivided tree for the
    /// given world size.
    fn create_sector(&mut self, depth: i32, mins: Vec3, maxs: Vec3) -> usize {
        let n = self.sectors.len();
        self.sectors.push(WorldSector::default());
        if depth == AREA_DEPTH {
            self.sectors[n].axis = -1;
            return n;
        }
        let size = maxs - mins;
        let axis = if size[0] > size[1] { 0 } else { 1 };
        let dist = (0.5 * (maxs[axis] + mins[axis]) as f64) as f32;
        let (mut maxs1, mut mins2) = (maxs, mins);
        maxs1[axis] = dist;
        mins2[axis] = dist;
        let c0 = self.create_sector(depth + 1, mins2, maxs);
        let c1 = self.create_sector(depth + 1, mins, maxs1);
        self.sectors[n] = WorldSector { axis: axis as i32, dist, children: [c0, c1], entities: None };
        n
    }

    /// `SV_SectorList_f`.
    pub fn sector_list(&self, sv_entities: &[crate::SvEntity]) {
        for i in 0..AREA_NODES {
            let mut c = 0;
            let mut ent = self.sectors.get(i).and_then(|s| s.entities);
            while let Some(e) = ent {
                c += 1;
                ent = sv_entities[e].next_in_sector;
            }
            com_printf!("sector {}: {} entities\n", i, c);
        }
    }
}

impl GameData {
    /// The VM address of entity `num` (`SV_GentityNum`).
    pub fn entity_addr(&self, num: i32) -> i32 {
        self.gentities.wrapping_add(self.gentity_size.wrapping_mul(num))
    }

    /// The VM address of game client `num` (`SV_GameClientNum`).
    pub fn client_addr(&self, num: i32) -> i32 {
        self.game_clients.wrapping_add(self.game_client_size.wrapping_mul(num))
    }
}

/// Things that block a trace (`moveclip_t`).
struct MoveClip {
    /// Enclose the test object along the entire move.
    boxmins: Vec3,
    boxmaxs: Vec3,
    /// Size of the moving object.
    mins: Vec3,
    maxs: Vec3,
    start: Vec3,
    end: Vec3,
    trace: Trace,
    pass_entity_num: i32,
    contentmask: i32,
    capsule: bool,
}

impl Ctx<'_> {
    /// Reads entity `num` (`SV_GentityNum`): from VM memory or the native
    /// game's array.
    pub(crate) fn gentity(&mut self, num: i32) -> Q3Result<SharedEntity> {
        if let Some(native) = &self.sv.sv.game_data.native {
            return usize::try_from(num)
                .ok()
                .and_then(|n| native.entities.get(n).copied())
                .ok_or_else(|| ComError::drop(format!("SV_GentityNum: bad entity {num}")));
        }
        let addr = self.sv.sv.game_data.entity_addr(num);
        self.vm()?.read_pod(addr)
    }

    /// Writes entity `num` back.
    pub(crate) fn set_gentity(&mut self, num: i32, ent: &SharedEntity) -> Q3Result<()> {
        if let Some(native) = &mut self.sv.sv.game_data.native {
            let slot = usize::try_from(num)
                .ok()
                .and_then(|n| native.entities.get_mut(n))
                .ok_or_else(|| ComError::drop(format!("SV_GentityNum: bad entity {num}")))?;
            *slot = *ent;
            return Ok(());
        }
        let addr = self.sv.sv.game_data.entity_addr(num);
        self.vm()?.write_pod(addr, ent)
    }

    /// Changes entity `num` in place.
    pub(crate) fn update_gentity(&mut self, num: i32, f: impl FnOnce(&mut SharedEntity)) -> Q3Result<()> {
        let mut ent = self.gentity(num)?;
        f(&mut ent);
        self.set_gentity(num, &ent)
    }

    /// The player state of game client `ci` (`SV_GameClientNum`).
    pub(crate) fn game_client(&mut self, ci: usize) -> Q3Result<q3_shared::state::PlayerState> {
        if let Some(native) = &self.sv.sv.game_data.native {
            return native
                .clients
                .get(ci)
                .copied()
                .ok_or_else(|| ComError::drop(format!("SV_GameClientNum: bad client {ci}")));
        }
        let addr = self.sv.sv.game_data.client_addr(ci as i32);
        self.vm()?.read_pod(addr)
    }

    /// Sets `ping` in the player state of game client `ci` (`SV_CalcPings`).
    pub(crate) fn set_game_client_ping(&mut self, ci: usize, ping: i32) -> Q3Result<()> {
        if let Some(native) = &mut self.sv.sv.game_data.native {
            if let Some(ps) = native.clients.get_mut(ci) {
                ps.ping = ping;
            }
            return Ok(());
        }
        let addr = self.sv.sv.game_data.client_addr(ci as i32)
            + std::mem::offset_of!(q3_shared::state::PlayerState, ping) as i32;
        self.vm()?.write_pod(addr, &ping)
    }

    /// The entity index of the QVM entity pointer `addr` (C passes
    /// `sharedEntity_t *`; the address must be inside `g_entities`).
    pub(crate) fn vm_entity_index(&self, addr: i32) -> Q3Result<i32> {
        let gd = &self.sv.sv.game_data;
        let off = addr.wrapping_sub(gd.gentities);
        if gd.gentity_size <= 0 || off < 0 || off % gd.gentity_size != 0 || off / gd.gentity_size >= MAX_GENTITIES as i32 {
            q3_common::drop_error!("SV_SvEntityForGentity: bad gEnt");
        }
        Ok(off / gd.gentity_size)
    }

    /// `SV_SvEntityForGentity`: the server entity index for a game entity.
    fn sv_entity_for(ent: &SharedEntity) -> Q3Result<usize> {
        let n = ent.s.number;
        if n < 0 || n as usize >= MAX_GENTITIES {
            q3_common::drop_error!("SV_SvEntityForGentity: bad gEnt");
        }
        Ok(n as usize)
    }

    /// `SV_ClipHandleForEntity`: a handle for testing or clipping against
    /// the entity: the inline model of a bsp model, otherwise a temporary
    /// box (or capsule) built from the bounding box.
    fn clip_handle_for_entity(&mut self, ent: &SharedEntity) -> Q3Result<ClipHandle> {
        if ent.r.bmodel != 0 {
            // explicit hulls in the BSP model
            return self.com.cm.inline_model(ent.s.modelindex);
        }
        let capsule = ent.r.sv_flags & SVF_CAPSULE != 0;
        Ok(self.com.cm.temp_box_model(ent.r.mins, ent.r.maxs, capsule))
    }

    /// `SV_ClearWorld`: called after the world model has been loaded,
    /// before linking any entities.
    pub(crate) fn clear_world(&mut self) -> Q3Result<()> {
        let h = self.com.cm.inline_model(0)?;
        let (mins, maxs) = self.com.cm.model_bounds(h)?;
        let world = &mut self.sv.sv.world;
        world.sectors.clear();
        world.create_sector(0, mins, maxs);
        Ok(())
    }

    /// `SV_UnlinkEntity`: call before removing an entity, and before trying
    /// to move one, so it doesn't clip against itself.
    pub(crate) fn unlink_entity(&mut self, idx: i32) -> Q3Result<()> {
        let mut gent = self.gentity(idx)?;
        let e = Self::sv_entity_for(&gent)?;
        gent.r.linked = 0;
        self.set_gentity(idx, &gent)?;
        self.unlink_sv_entity(e);
        Ok(())
    }

    /// Removes server entity `e` from its sector chain.
    fn unlink_sv_entity(&mut self, e: usize) {
        let level = &mut self.sv.sv;
        let Some(ws) = level.sv_entities[e].world_sector.take() else {
            return; // not linked in anywhere
        };
        let next = level.sv_entities[e].next_in_sector;
        let sector = &mut level.world.sectors[ws];
        if sector.entities == Some(e) {
            sector.entities = next;
            return;
        }
        let mut scan = sector.entities;
        while let Some(s) = scan {
            if level.sv_entities[s].next_in_sector == Some(e) {
                level.sv_entities[s].next_in_sector = next;
                return;
            }
            scan = level.sv_entities[s].next_in_sector;
        }
        com_printf!("WARNING: SV_UnlinkEntity: not found in worldSector\n");
    }

    /// `SV_LinkEntity`: needs to be called any time an entity changes
    /// origin, mins, maxs, or solid. Automatically unlinks if needed. Sets
    /// absmin and absmax, and the clusters for pvs determination even if the
    /// entity is not solid.
    pub(crate) fn link_entity(&mut self, idx: i32) -> Q3Result<()> {
        let mut gent = self.gentity(idx)?;
        let e = Self::sv_entity_for(&gent)?;
        if self.sv.sv.sv_entities[e].world_sector.is_some() {
            gent.r.linked = 0; // SV_UnlinkEntity: unlink from old position
            self.unlink_sv_entity(e);
        }

        // encode the size into the entityState_t for client prediction
        if gent.r.bmodel != 0 {
            gent.s.solid = SOLID_BMODEL; // a solid_box will never create this value
        } else if gent.r.contents & (CONTENTS_SOLID | CONTENTS_BODY) != 0 {
            // assume that x/y are equal and symmetric
            let i = (gent.r.maxs[0] as i32).clamp(1, 255);
            // z is not symmetric
            let j = ((-gent.r.mins[2]) as i32).clamp(1, 255);
            // and z maxs can be negative...
            let k = ((gent.r.maxs[2] + 32.0) as i32).clamp(1, 255);
            gent.s.solid = (k << 16) | (j << 8) | i;
        } else {
            gent.s.solid = 0;
        }

        // get the position
        let origin = gent.r.current_origin;
        let angles = gent.r.current_angles;

        // set the abs box
        if gent.r.bmodel != 0 && (angles[0] != 0.0 || angles[1] != 0.0 || angles[2] != 0.0) {
            // expand for rotation
            let max = radius_from_bounds(gent.r.mins, gent.r.maxs);
            for i in 0..3 {
                gent.r.absmin[i] = origin[i] - max;
                gent.r.absmax[i] = origin[i] + max;
            }
        } else {
            gent.r.absmin = origin + gent.r.mins;
            gent.r.absmax = origin + gent.r.maxs;
        }
        // because movement is clipped an epsilon away from an actual edge,
        // we must fully check even when bounding boxes don't quite touch
        gent.r.absmin -= Vec3::splat(1.0);
        gent.r.absmax += Vec3::splat(1.0);

        // link to PVS leafs
        {
            let ent = &mut self.sv.sv.sv_entities[e];
            ent.num_clusters = 0;
            ent.last_cluster = 0;
            ent.areanum = -1;
            ent.areanum2 = -1;
        }

        // get all leafs, including solids
        let (leafs, last_leaf) = self.com.cm.box_leafnums(gent.r.absmin, gent.r.absmax, MAX_TOTAL_ENT_LEAFS);

        // if none of the leafs were inside the map, the entity is outside
        // the world and can be considered unlinked
        if leafs.is_empty() {
            return self.set_gentity(idx, &gent);
        }

        // set areas, even from clusters that don't fit in the entity array
        for &leaf in &leafs {
            let area = self.com.cm.leaf_area(leaf)?;
            if area == -1 {
                continue;
            }
            let loading = self.sv.sv.state == ServerState::Loading;
            let ent = &mut self.sv.sv.sv_entities[e];
            // doors may legally straggle two areas, but nothing should ever
            // need more than that
            if ent.areanum != -1 && ent.areanum != area {
                if ent.areanum2 != -1 && ent.areanum2 != area && loading {
                    com_dprintf!(
                        "Object {} touching 3 areas at {} {} {}\n",
                        gent.s.number,
                        gent.r.absmin[0],
                        gent.r.absmin[1],
                        gent.r.absmin[2]
                    );
                }
                ent.areanum2 = area;
            } else {
                ent.areanum = area;
            }
        }

        // store as many explicit clusters as we can
        let mut num_clusters = 0;
        let mut clusternums = [0i32; MAX_ENT_CLUSTERS];
        let mut i = 0;
        while i < leafs.len() {
            let cluster = self.com.cm.leaf_cluster(leafs[i])?;
            if cluster != -1 {
                clusternums[num_clusters] = cluster;
                num_clusters += 1;
                if num_clusters == MAX_ENT_CLUSTERS {
                    break;
                }
            }
            i += 1;
        }
        // store off a last cluster if we need to
        let last_cluster = if i != leafs.len() { self.com.cm.leaf_cluster(last_leaf)? } else { 0 };
        {
            let ent = &mut self.sv.sv.sv_entities[e];
            ent.num_clusters = num_clusters as i32;
            ent.clusternums = clusternums;
            ent.last_cluster = last_cluster;
        }

        gent.r.linkcount += 1;

        // find the first world sector node that the ent's box crosses
        let level = &mut self.sv.sv;
        let mut node = 0;
        loop {
            let s = &level.world.sectors[node];
            if s.axis == -1 {
                break;
            }
            let axis = s.axis as usize;
            if gent.r.absmin[axis] > s.dist {
                node = s.children[0];
            } else if gent.r.absmax[axis] < s.dist {
                node = s.children[1];
            } else {
                break; // crosses the node
            }
        }

        // link it in
        level.sv_entities[e].world_sector = Some(node);
        level.sv_entities[e].next_in_sector = level.world.sectors[node].entities;
        level.world.sectors[node].entities = Some(e);
        gent.r.linked = 1;
        self.set_gentity(idx, &gent)
    }

    /// `SV_AreaEntities`: the entity numbers whose absmin / absmax
    /// intersect the bounds (which does NOT mean that they actually touch in
    /// the case of bmodels). The world entity is never returned.
    pub(crate) fn area_entities(&mut self, mins: Vec3, maxs: Vec3, maxcount: usize) -> Q3Result<Vec<i32>> {
        let mut list = Vec::new();
        if !self.sv.sv.world.sectors.is_empty() {
            self.area_entities_r(0, mins, maxs, maxcount, &mut list)?;
        }
        Ok(list)
    }

    /// `SV_AreaEntities_r`.
    fn area_entities_r(&mut self, node: usize, mins: Vec3, maxs: Vec3, maxcount: usize, list: &mut Vec<i32>) -> Q3Result<()> {
        let mut check = self.sv.sv.world.sectors[node].entities;
        while let Some(c) = check {
            check = self.sv.sv.sv_entities[c].next_in_sector;
            let g = self.gentity(c as i32)?;
            if g.r.absmin[0] > maxs[0]
                || g.r.absmin[1] > maxs[1]
                || g.r.absmin[2] > maxs[2]
                || g.r.absmax[0] < mins[0]
                || g.r.absmax[1] < mins[1]
                || g.r.absmax[2] < mins[2]
            {
                continue;
            }
            if list.len() == maxcount {
                com_printf!("SV_AreaEntities: MAXCOUNT\n");
                return Ok(());
            }
            list.push(c as i32);
        }

        let s = self.sv.sv.world.sectors[node];
        if s.axis == -1 {
            return Ok(()); // terminal node
        }
        // recurse down both sides
        let axis = s.axis as usize;
        if maxs[axis] > s.dist {
            self.area_entities_r(s.children[0], mins, maxs, maxcount, list)?;
        }
        if mins[axis] < s.dist {
            self.area_entities_r(s.children[1], mins, maxs, maxcount, list)?;
        }
        Ok(())
    }

    /// The exact trace against one entity (shared by `SV_ClipToEntity` and
    /// `SV_ClipMoveToEntities`).
    #[allow(clippy::too_many_arguments)]
    fn trace_entity(
        &mut self,
        touch: &SharedEntity,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        contentmask: i32,
        capsule: bool,
    ) -> Q3Result<Trace> {
        // might intersect, so do an exact clip
        let clip_handle = self.clip_handle_for_entity(touch)?;
        let origin = touch.r.current_origin;
        // boxes don't rotate
        let angles = if touch.r.bmodel != 0 { touch.r.current_angles } else { Vec3::ZERO };
        self.com.cm.transformed_box_trace(start, end, mins, maxs, clip_handle, contentmask, origin, angles, capsule)
    }

    /// `SV_ClipToEntity`: clips to a specific entity.
    #[allow(clippy::too_many_arguments)]
    pub fn clip_to_entity(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        entity_num: i32,
        contentmask: i32,
        capsule: bool,
    ) -> Q3Result<Trace> {
        let touch = self.gentity(entity_num)?;
        // if it doesn't have any brushes of a type we are looking for,
        // ignore it
        if contentmask & touch.r.contents == 0 {
            return Ok(Trace { fraction: 1.0, ..Default::default() });
        }
        let mut trace = self.trace_entity(&touch, start, mins, maxs, end, contentmask, capsule)?;
        if trace.fraction < 1.0 {
            trace.entity_num = touch.s.number;
        }
        Ok(trace)
    }

    /// `SV_ClipMoveToEntities`.
    fn clip_move_to_entities(&mut self, clip: &mut MoveClip) -> Q3Result<()> {
        let touchlist = self.area_entities(clip.boxmins, clip.boxmaxs, MAX_GENTITIES)?;

        let pass_owner_num = if clip.pass_entity_num != ENTITYNUM_NONE {
            let owner = self.gentity(clip.pass_entity_num)?.r.owner_num;
            if owner == ENTITYNUM_NONE { -1 } else { owner }
        } else {
            -1
        };

        for &num in &touchlist {
            if clip.trace.allsolid {
                return Ok(());
            }
            let touch = self.gentity(num)?;

            // see if we should ignore this entity
            if clip.pass_entity_num != ENTITYNUM_NONE {
                if num == clip.pass_entity_num {
                    continue; // don't clip against the pass entity
                }
                if touch.r.owner_num == clip.pass_entity_num {
                    continue; // don't clip against own missiles
                }
                if touch.r.owner_num == pass_owner_num {
                    continue; // don't clip against other missiles from our owner
                }
            }

            // if it doesn't have any brushes of a type we are looking for,
            // ignore it
            if clip.contentmask & touch.r.contents == 0 {
                continue;
            }

            let mut trace =
                self.trace_entity(&touch, clip.start, clip.mins, clip.maxs, clip.end, clip.contentmask, clip.capsule)?;

            if trace.allsolid {
                clip.trace.allsolid = true;
                trace.entity_num = touch.s.number;
            } else if trace.startsolid {
                clip.trace.startsolid = true;
                trace.entity_num = touch.s.number;
            }

            if trace.fraction < clip.trace.fraction {
                // make sure we keep a startsolid from a previous trace
                let old_start = clip.trace.startsolid;
                trace.entity_num = touch.s.number;
                clip.trace = trace;
                clip.trace.startsolid |= old_start;
            }
        }
        Ok(())
    }

    /// `SV_Trace`: moves the given mins/maxs volume through the world from
    /// start to end. `pass_entity_num` and entities owned by it are
    /// explicitly not checked.
    #[allow(clippy::too_many_arguments)]
    pub fn trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity_num: i32,
        contentmask: i32,
        capsule: bool,
    ) -> Q3Result<Trace> {
        // clip to world
        let mut trace = self.com.cm.box_trace(start, end, mins, maxs, 0, contentmask, capsule)?;
        trace.entity_num = if trace.fraction != 1.0 { ENTITYNUM_WORLD } else { ENTITYNUM_NONE };
        if trace.fraction == 0.0 || !self.vm.loaded() {
            return Ok(trace); // blocked immediately by the world
        }

        let mut clip = MoveClip {
            boxmins: Vec3::ZERO,
            boxmaxs: Vec3::ZERO,
            mins,
            maxs,
            start,
            end,
            trace,
            pass_entity_num: if pass_entity_num == -1 { ENTITYNUM_NONE } else { pass_entity_num },
            contentmask,
            capsule,
        };

        // create the bounding box of the entire move
        for i in 0..3 {
            if end[i] > start[i] {
                clip.boxmins[i] = clip.start[i] + clip.mins[i] - 1.0;
                clip.boxmaxs[i] = clip.end[i] + clip.maxs[i] + 1.0;
            } else {
                clip.boxmins[i] = clip.end[i] + clip.mins[i] - 1.0;
                clip.boxmaxs[i] = clip.start[i] + clip.maxs[i] + 1.0;
            }
        }

        // clip to other solid entities
        self.clip_move_to_entities(&mut clip)?;
        Ok(clip.trace)
    }

    /// `SV_PointContents`: the CONTENTS_* value from the world and all
    /// entities at the given point.
    pub fn point_contents(&mut self, p: Vec3, pass_entity_num: i32) -> Q3Result<i32> {
        // get base contents from world
        let mut contents = self.com.cm.point_contents(p, 0)?;
        if !self.vm.loaded() {
            return Ok(contents);
        }

        // or in contents from all the other entities
        for num in self.area_entities(p, p, MAX_GENTITIES)? {
            if num == pass_entity_num {
                continue;
            }
            let hit = self.gentity(num)?;
            // might intersect, so do an exact clip
            let clip_handle = self.clip_handle_for_entity(&hit)?;
            // the C code computes "boxes don't rotate" angles but then
            // passes hit->s.angles anyway; keep that
            contents |= self.com.cm.transformed_point_contents(p, clip_handle, hit.s.origin, hit.s.angles)?;
        }
        Ok(contents)
    }
}
