//! Point and area queries, traces through the area BSP tree, and linking
//! entities into areas.
//!
//! Port of `code/botlib/be_aas_sample.c`. The C `aas_link_t` heap of
//! pointer-linked nodes becomes a `Vec<AasLink>` with index links
//! (`Option<usize>`); each link is in two doubly linked lists at once: the
//! entity's list of areas (`next_area`/`prev_area`) and the area's list of
//! entities (`next_ent`/`prev_ent`). Free links are chained through
//! `next_ent`/`prev_ent`.

use super::vec_math::AasVector;

use q3_shared::math::Vec3;
use q3_shared::surfaceflags::{CONTENTS_PLAYERCLIP, CONTENTS_SOLID};

use super::entity::AasEntity;
use super::{AasAreaInfo, AasTrace, AasWorld};
use crate::aasfile::*;
use crate::libvar::LibVars;
use crate::{bot_print, BotImport, BspTrace, PRT_ERROR, PRT_FATAL};

/// `BBOX_NORMAL_EPSILON`.
const BBOX_NORMAL_EPSILON: f64 = 0.001;
/// `TRACEPLANE_EPSILON`.
const TRACEPLANE_EPSILON: f64 = 0.125;
/// Size of the C trace/link stacks.
const STACK_SIZE: usize = 127;

/// `aas_link_t`: one entity linked into one area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AasLink {
    pub entnum: i32,
    pub areanum: i32,
    pub next_ent: Option<usize>,
    pub prev_ent: Option<usize>,
    pub next_area: Option<usize>,
    pub prev_area: Option<usize>,
}

/// The entity/area link state of `aas_t`.
#[derive(Debug, Default)]
pub struct LinkState {
    /// `linkheap` (its length is `linkheapsize`).
    pub linkheap: Vec<AasLink>,
    /// First free link.
    pub freelinks: Option<usize>,
    /// Number of free links (`numaaslinks`).
    pub numaaslinks: i32,
    /// Head of the entity list of each area.
    pub arealinkedentities: Vec<Option<usize>>,
    /// `entities` (length `maxentities` after `AAS_Setup`).
    pub entities: Vec<AasEntity>,
    pub maxentities: i32,
    pub maxclients: i32,
    /// `bot_developer` at link heap init (gates the empty-heap message).
    pub developer: bool,
}

/// `aas_tracestack_t`.
#[derive(Clone, Copy)]
struct TraceStack {
    start: Vec3,
    end: Vec3,
    /// Last plane used as splitter.
    planenum: i32,
    /// Node to continue with.
    nodenum: i32,
}

/// `VectorMA` with a double scale, computed in double as in C.
fn vector_ma_f64(v: Vec3, s: f64, b: Vec3) -> Vec3 {
    Vec3(std::array::from_fn(|i| (v.0[i] as f64 + b.0[i] as f64 * s) as f32))
}

impl AasWorld {
    /// `AAS_PresenceTypeBoundingBox`: `(mins, maxs)` of the player box for
    /// a presence type.
    pub fn presence_type_bounding_box(&self, presencetype: i32) -> (Vec3, Vec3) {
        const MINS: [Vec3; 3] = [Vec3([0.0, 0.0, 0.0]), Vec3([-15.0, -15.0, -24.0]), Vec3([-15.0, -15.0, -24.0])];
        const MAXS: [Vec3; 3] = [Vec3([0.0, 0.0, 0.0]), Vec3([15.0, 15.0, 32.0]), Vec3([15.0, 15.0, 8.0])];
        let index = if presencetype == PRESENCE_NORMAL {
            1
        } else if presencetype == PRESENCE_CROUCH {
            2
        } else {
            bot_print!(PRT_FATAL, "AAS_PresenceTypeBoundingBox: unknown presence type\n");
            2
        };
        (MINS[index], MAXS[index])
    }

    /// `AAS_InitAASLinkHeap`: allocates the link heap (size from the
    /// `max_aaslinks` libvar, default 6144) on first use and puts every
    /// link on the free list.
    pub fn init_aas_link_heap(&mut self, libvars: &mut LibVars) {
        let l = &mut self.links;
        l.developer = libvars.get_value("bot_developer") != 0.0;
        if l.linkheap.is_empty() {
            let max = (libvars.value("max_aaslinks", "6144") as i32).max(0);
            l.linkheap = vec![AasLink::default(); max as usize];
        }
        let n = l.linkheap.len();
        for (i, link) in l.linkheap.iter_mut().enumerate() {
            link.prev_ent = i.checked_sub(1);
            link.next_ent = if i + 1 < n { Some(i + 1) } else { None };
        }
        l.freelinks = if n > 0 { Some(0) } else { None };
        l.numaaslinks = n as i32;
    }

    /// `AAS_FreeAASLinkHeap`.
    pub fn free_aas_link_heap(&mut self) {
        self.links.linkheap = Vec::new();
        self.links.freelinks = None;
    }

    /// `AAS_AllocAASLink`: takes a link off the free list.
    pub fn alloc_aas_link(&mut self) -> Option<usize> {
        let l = &mut self.links;
        let Some(link) = l.freelinks else {
            if l.developer {
                bot_print!(PRT_FATAL, "empty aas link heap\n");
            }
            return None;
        };
        l.freelinks = l.linkheap[link].next_ent;
        if let Some(f) = l.freelinks {
            l.linkheap[f].prev_ent = None;
        }
        l.numaaslinks -= 1;
        Some(link)
    }

    /// `AAS_DeAllocAASLink`: returns a link to the free list.
    pub fn dealloc_aas_link(&mut self, link: usize) {
        let l = &mut self.links;
        if let Some(f) = l.freelinks {
            l.linkheap[f].prev_ent = Some(link);
        }
        let freelinks = l.freelinks;
        let lk = &mut l.linkheap[link];
        lk.prev_ent = None;
        lk.next_ent = freelinks;
        lk.prev_area = None;
        lk.next_area = None;
        l.freelinks = Some(link);
        l.numaaslinks += 1;
    }

    /// `AAS_InitAASLinkedEntities`: empties the per-area entity lists.
    pub fn init_aas_linked_entities(&mut self) {
        if !self.loaded {
            return;
        }
        self.links.arealinkedentities = vec![None; self.areas.len()];
    }

    /// `AAS_FreeAASLinkedEntities`.
    pub fn free_aas_linked_entities(&mut self) {
        self.links.arealinkedentities = Vec::new();
    }

    /// `AAS_PointAreaNum`: the area `point` is in, 0 if in solid.
    pub fn point_area_num(&self, point: Vec3) -> i32 {
        if !self.loaded {
            bot_print!(PRT_ERROR, "AAS_PointAreaNum: aas not loaded\n");
            return 0;
        }
        // node 0 is the solid leaf dummy; the root is node 1
        let mut nodenum = 1;
        while nodenum > 0 {
            let node = &self.nodes[nodenum as usize];
            let plane = &self.planes[node.planenum as usize];
            let dist = point.aas_dot(plane.normal) - plane.dist;
            nodenum = if dist > 0.0 { node.children[0] } else { node.children[1] };
        }
        -nodenum
    }

    /// `AAS_PointReachabilityAreaIndex`: a global index of the area at
    /// `origin` among all areas with reachabilities, numbered cluster by
    /// cluster; with `None`, the total count of such areas.
    ///
    /// Fix (not in ioq3): C reads the portal after overwriting the cluster
    /// number with the portal's front cluster, so it indexes the portals with
    /// a negative cluster number; the portal number is kept here.
    pub fn point_reachability_area_index(&self, origin: Option<Vec3>) -> i32 {
        if !self.initialized {
            return 0;
        }
        let Some(origin) = origin else {
            return self.clusters.iter().map(|c| c.numreachabilityareas).sum();
        };
        let areanum = self.point_area_num(origin);
        if areanum == 0 || self.area_reachability(areanum) == 0 {
            return 0;
        }
        let settings = &self.areasettings[areanum as usize];
        let (mut cluster, mut areanum) = (settings.cluster, settings.clusterareanum);
        if cluster < 0 {
            let portal = &self.portals[(-cluster) as usize];
            cluster = portal.frontcluster;
            areanum = portal.clusterareanum[0];
        }
        let before: i32 = self.clusters.iter().take(cluster.max(0) as usize).map(|c| c.numreachabilityareas).sum();
        before + areanum
    }

    /// `AAS_AreaCluster`.
    pub fn area_cluster(&self, areanum: i32) -> i32 {
        if areanum <= 0 || areanum as usize >= self.areas.len() {
            bot_print!(PRT_ERROR, "AAS_AreaCluster: invalid area number\n");
            return 0;
        }
        self.areasettings[areanum as usize].cluster
    }

    /// `AAS_AreaPresenceType`: the presence types allowed in an area.
    pub fn area_presence_type(&self, areanum: i32) -> i32 {
        if !self.loaded {
            return 0;
        }
        if areanum <= 0 || areanum as usize >= self.areas.len() {
            bot_print!(PRT_ERROR, "AAS_AreaPresenceType: invalid area number\n");
            return 0;
        }
        self.areasettings[areanum as usize].presencetype
    }

    /// `AAS_PointPresenceType`: the presence types allowed at a point.
    pub fn point_presence_type(&self, point: Vec3) -> i32 {
        if !self.loaded {
            return 0;
        }
        match self.point_area_num(point) {
            0 => PRESENCE_NONE,
            a => self.areasettings[a as usize].presencetype,
        }
    }

    /// `AAS_BoxOriginDistanceFromPlane`: how far the box origin is from the
    /// plane when the box touches it from `side` (0: normal side).
    pub fn box_origin_distance_from_plane(&self, normal: Vec3, mins: Vec3, maxs: Vec3, side: i32) -> f32 {
        let (pos, neg) = if side != 0 { (maxs, mins) } else { (mins, maxs) };
        let mut v1 = Vec3::default();
        for i in 0..3 {
            let n = normal.0[i] as f64;
            v1.0[i] = if n > BBOX_NORMAL_EPSILON {
                pos.0[i]
            } else if n < -BBOX_NORMAL_EPSILON {
                neg.0[i]
            } else {
                0.0
            };
        }
        v1.aas_dot(-normal)
    }

    /// `AAS_AreaEntityCollision`: traces the presence box against the
    /// entities linked into `areanum` (except `passent`). On a hit, fills
    /// the hit fields of `trace` (an in/out parameter, as in C) and returns
    /// true.
    #[allow(clippy::too_many_arguments)]
    pub fn area_entity_collision(
        &self,
        imp: &mut dyn BotImport,
        areanum: i32,
        start: Vec3,
        end: Vec3,
        presencetype: i32,
        passent: i32,
        trace: &mut AasTrace,
    ) -> bool {
        let (boxmins, boxmaxs) = self.presence_type_bounding_box(presencetype);
        let mut bsptrace = BspTrace { fraction: 1.0, ..Default::default() };
        let mut collision = false;
        let mut link = self.links.arealinkedentities.get(areanum as usize).copied().flatten();
        while let Some(l) = link {
            let lk = self.links.linkheap[l];
            link = lk.next_ent;
            if lk.entnum == passent {
                continue;
            }
            if self.entity_collision(
                imp,
                lk.entnum,
                start,
                boxmins,
                boxmaxs,
                end,
                CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
                &mut bsptrace,
            ) {
                collision = true;
            }
        }
        if collision {
            trace.startsolid = bsptrace.startsolid as i32;
            trace.ent = bsptrace.ent;
            trace.endpos = bsptrace.endpos;
            trace.area = 0;
            trace.planenum = 0;
            return true;
        }
        false
    }

    /// The end of a trace stopped at the start of stack piece `ts`: the
    /// shared tail of the "wrong presence type" and "solid leaf" cases of
    /// `AAS_TraceClientBBox`.
    fn trace_stop(&self, trace: &mut AasTrace, ts: &TraceStack, start: Vec3, end: Vec3, area: i32) {
        let mut tstart = ts.start;
        let v1;
        // exact compare: the piece starts at the trace start only when it
        // was never split
        if tstart == start {
            trace.startsolid = 1;
            trace.fraction = 0.0;
            v1 = Vec3::default();
        } else {
            trace.startsolid = 0;
            let mut d = end - start;
            let v2 = tstart - start;
            let len2 = v2.aas_length();
            trace.fraction = len2 / d.aas_normalize();
            v1 = d;
            // back off a little towards the start
            tstart = vector_ma_f64(tstart, -0.125, v1);
        }
        trace.endpos = tstart;
        trace.ent = 0;
        trace.area = area;
        trace.planenum = ts.planenum;
        // report the plane side facing the trace start
        let plane = &self.planes[trace.planenum as usize];
        if v1.aas_dot(plane.normal) > 0.0 {
            trace.planenum ^= 1;
        }
    }

    /// `AAS_TraceClientBBox`: traces the presence-type box from `start` to
    /// `end` through the area tree. Areas that don't allow the presence type
    /// and solid leaves stop the trace; with `passent >= 0` the entities
    /// linked into the areas are tested too.
    pub fn trace_client_bbox(
        &self,
        imp: &mut dyn BotImport,
        start: Vec3,
        end: Vec3,
        presencetype: i32,
        passent: i32,
    ) -> AasTrace {
        let mut trace = AasTrace::default();
        if !self.loaded {
            return trace;
        }
        let mut stack: Vec<TraceStack> = Vec::with_capacity(STACK_SIZE);
        stack.push(TraceStack { start, end, planenum: 0, nodenum: 1 });
        macro_rules! push {
            ($e:expr) => {
                stack.push($e);
                if stack.len() >= STACK_SIZE {
                    bot_print!(PRT_ERROR, "AAS_TraceBoundingBox: stack overflow\n");
                    return trace;
                }
            };
        }
        while let Some(ts) = stack.pop() {
            let nodenum = ts.nodenum;
            if nodenum < 0 {
                // an area leaf
                let areanum = -nodenum;
                if self.areasettings[areanum as usize].presencetype & presencetype == 0 {
                    self.trace_stop(&mut trace, &ts, start, end, areanum);
                    return trace;
                }
                if passent >= 0
                    && self.area_entity_collision(imp, areanum, ts.start, ts.end, presencetype, passent, &mut trace)
                {
                    if trace.startsolid == 0 {
                        let v1 = end - start;
                        let v2 = trace.endpos - start;
                        trace.fraction = v2.aas_length() / v1.aas_length();
                    }
                    return trace;
                }
                trace.lastarea = areanum;
                continue;
            }
            if nodenum == 0 {
                // solid leaf
                self.trace_stop(&mut trace, &ts, start, end, 0);
                return trace;
            }
            let node = self.nodes[nodenum as usize];
            let (cur_start, cur_end) = (ts.start, ts.end);
            let plane = &self.planes[node.planenum as usize];
            // C has disabled axial-plane shortcuts here; always the dot product
            let mut front = cur_start.aas_dot(plane.normal) - plane.dist;
            let back = cur_end.aas_dot(plane.normal) - plane.dist;
            if front >= 0.0 && back >= 0.0 {
                push!(TraceStack { nodenum: node.children[0], ..ts });
            } else if front < 0.0 && back < 0.0 {
                push!(TraceStack { nodenum: node.children[1], ..ts });
            } else {
                let tmpplanenum = ts.planenum;
                // avoid a division by zero
                if front == back {
                    front -= 0.001;
                }
                // split point just on the near side of the plane
                let denom = (front - back) as f64;
                let mut frac = if front < 0.0 {
                    ((front as f64 + TRACEPLANE_EPSILON) / denom) as f32
                } else {
                    ((front as f64 - TRACEPLANE_EPSILON) / denom) as f32
                };
                if frac < 0.0 {
                    frac = 0.001;
                } else if frac > 1.0 {
                    frac = 0.999;
                }
                let cur_mid = cur_start.aas_ma(frac, cur_end - cur_start);
                let side = (front < 0.0) as usize;
                // far part first, so the near part is traced first
                push!(TraceStack { start: cur_mid, end: cur_end, planenum: node.planenum, nodenum: node.children[1 - side] });
                push!(TraceStack { start: cur_start, end: cur_mid, planenum: tmpplanenum, nodenum: node.children[side] });
            }
        }
        // every piece ended in an area: nothing hit
        trace.startsolid = 0;
        trace.fraction = 1.0;
        trace.endpos = end;
        trace.ent = 0;
        trace.area = 0;
        trace.planenum = 0;
        trace
    }

    /// `AAS_TraceAreas`: the areas the line from `start` to `end` passes
    /// through, in order, with the point where the line enters each; at
    /// most `maxareas`.
    pub fn trace_areas(&self, start: Vec3, end: Vec3, maxareas: i32) -> (Vec<i32>, Vec<Vec3>) {
        let mut areas = Vec::new();
        let mut points = Vec::new();
        if !self.loaded || maxareas <= 0 {
            return (areas, points);
        }
        let mut stack: Vec<TraceStack> = Vec::with_capacity(STACK_SIZE);
        stack.push(TraceStack { start, end, planenum: 0, nodenum: 1 });
        macro_rules! push {
            ($e:expr) => {
                stack.push($e);
                if stack.len() >= STACK_SIZE {
                    bot_print!(PRT_ERROR, "AAS_TraceAreas: stack overflow\n");
                    return (areas, points);
                }
            };
        }
        while let Some(ts) = stack.pop() {
            let nodenum = ts.nodenum;
            if nodenum < 0 {
                areas.push(-nodenum);
                points.push(ts.start);
                if areas.len() as i32 >= maxareas {
                    return (areas, points);
                }
                continue;
            }
            if nodenum == 0 {
                continue;
            }
            let node = self.nodes[nodenum as usize];
            let (cur_start, cur_end) = (ts.start, ts.end);
            let plane = &self.planes[node.planenum as usize];
            let front = cur_start.aas_dot(plane.normal) - plane.dist;
            let back = cur_end.aas_dot(plane.normal) - plane.dist;
            if front > 0.0 && back > 0.0 {
                push!(TraceStack { nodenum: node.children[0], ..ts });
            } else if front <= 0.0 && back <= 0.0 {
                push!(TraceStack { nodenum: node.children[1], ..ts });
            } else {
                let tmpplanenum = ts.planenum;
                let frac = (front / (front - back)).clamp(0.0, 1.0);
                let cur_mid = cur_start.aas_ma(frac, cur_end - cur_start);
                let side = (front < 0.0) as usize;
                push!(TraceStack { start: cur_mid, end: cur_end, planenum: node.planenum, nodenum: node.children[1 - side] });
                push!(TraceStack { start: cur_start, end: cur_mid, planenum: tmpplanenum, nodenum: node.children[side] });
            }
        }
        (areas, points)
    }

    /// `AAS_InsideFace`: whether `point` lies within the edges of `face`,
    /// using `pnormal` as the face normal.
    pub fn inside_face(&self, face: &AasFace, pnormal: Vec3, point: Vec3, epsilon: f32) -> bool {
        if !self.loaded {
            return false;
        }
        for i in 0..face.numedges {
            let edgenum = self.edgeindex[(face.firstedge + i) as usize];
            let edge = &self.edges[edgenum.unsigned_abs() as usize];
            let first = (edgenum < 0) as usize;
            let v0 = self.vertexes[edge.v[first] as usize];
            let edgevec = self.vertexes[edge.v[1 - first] as usize] - v0;
            let pointvec = point - v0;
            // normal of the plane through the edge and the face normal,
            // pointing into the face
            let sepnormal = edgevec.aas_cross(pnormal);
            if pointvec.aas_dot(sepnormal) < -epsilon {
                return false;
            }
        }
        true
    }

    /// `AAS_PointInsideFace`: [`AasWorld::inside_face`] with the face's own
    /// plane normal.
    pub fn point_inside_face(&self, facenum: i32, point: Vec3, epsilon: f32) -> bool {
        if !self.loaded {
            return false;
        }
        let face = &self.faces[facenum as usize];
        let normal = self.planes[face.planenum as usize].normal;
        self.inside_face(face, normal, point, epsilon)
    }

    /// `AAS_AreaGroundFace`: the number of the ground face of `areanum`
    /// that `point` is above (C returns the face pointer).
    pub fn area_ground_face(&self, areanum: i32, point: Vec3) -> Option<i32> {
        if !self.loaded {
            return None;
        }
        let area = &self.areas[areanum as usize];
        for i in 0..area.numfaces {
            let facenum = self.faceindex[(area.firstface + i) as usize].unsigned_abs() as usize;
            let face = &self.faces[facenum];
            if face.faceflags & FACE_GROUND != 0 {
                let up = Vec3([0.0, 0.0, 1.0]);
                let normal = if self.planes[face.planenum as usize].normal.0[2] < 0.0 { -up } else { up };
                if self.inside_face(face, normal, point, 0.01) {
                    return Some(facenum as i32);
                }
            }
        }
        None
    }

    /// `AAS_FacePlane`: `(normal, dist)` of a face's plane.
    pub fn face_plane(&self, facenum: i32) -> (Vec3, f32) {
        let plane = &self.planes[self.faces[facenum as usize].planenum as usize];
        (plane.normal, plane.dist)
    }

    /// `AAS_TraceEndFace`: the number of the face of the trace's last area
    /// that contains the trace end point (C returns the face pointer).
    pub fn trace_end_face(&self, trace: &AasTrace) -> Option<i32> {
        if !self.loaded || trace.startsolid != 0 {
            return None;
        }
        let area = &self.areas[trace.lastarea as usize];
        for i in 0..area.numfaces {
            let facenum = self.faceindex[(area.firstface + i) as usize].unsigned_abs() as usize;
            let face = &self.faces[facenum];
            if (face.planenum & !1) == (trace.planenum & !1)
                && self.inside_face(face, self.planes[face.planenum as usize].normal, trace.endpos, 0.01)
            {
                return Some(facenum as i32);
            }
        }
        None
    }

    /// The area numbers of an entity's link list (from `areas` along
    /// `next_area`), in list order: what C callers walk the `aas_link_t`
    /// list for (e.g. `AAS_BestReachableLinkArea`).
    pub fn link_areas(&self, areas: Option<usize>) -> Vec<i32> {
        let mut out = Vec::new();
        let mut link = areas;
        while let Some(l) = link {
            out.push(self.links.linkheap[l].areanum);
            link = self.links.linkheap[l].next_area;
        }
        out
    }

    /// `AAS_BoxOnPlaneSide2`: 1 if the box is on the front of the plane, 2
    /// if on the back, 3 if it straddles it.
    pub fn box_on_plane_side2(&self, absmins: Vec3, absmaxs: Vec3, p: &AasPlane) -> i32 {
        let mut corners = [Vec3::default(); 2];
        for i in 0..3 {
            if p.normal.0[i] < 0.0 {
                corners[0].0[i] = absmins.0[i];
                corners[1].0[i] = absmaxs.0[i];
            } else {
                corners[1].0[i] = absmins.0[i];
                corners[0].0[i] = absmaxs.0[i];
            }
        }
        let dist1 = p.normal.aas_dot(corners[0]) - p.dist;
        let dist2 = p.normal.aas_dot(corners[1]) - p.dist;
        let mut sides = 0;
        if dist1 >= 0.0 {
            sides = 1;
        }
        if dist2 < 0.0 {
            sides |= 2;
        }
        sides
    }

    /// `AAS_UnlinkFromAreas`: removes an entity's links (the list starting
    /// at `areas`) from their areas and frees them.
    pub fn unlink_from_areas(&mut self, areas: Option<usize>) {
        let mut link = areas;
        while let Some(l) = link {
            let lk = self.links.linkheap[l];
            link = lk.next_area;
            match lk.prev_ent {
                Some(p) => self.links.linkheap[p].next_ent = lk.next_ent,
                None => self.links.arealinkedentities[lk.areanum as usize] = lk.next_ent,
            }
            if let Some(n) = lk.next_ent {
                self.links.linkheap[n].prev_ent = lk.prev_ent;
            }
            self.dealloc_aas_link(l);
        }
    }

    /// `AAS_AASLinkEntity`: links entity `entnum` into every area the box
    /// touches; returns the head of its area list.
    pub fn aas_link_entity(&mut self, absmins: Vec3, absmaxs: Vec3, entnum: i32) -> Option<usize> {
        if !self.loaded {
            bot_print!(PRT_ERROR, "AAS_LinkEntity: aas not loaded\n");
            return None;
        }
        let mut areas: Option<usize> = None;
        let mut stack: Vec<i32> = Vec::with_capacity(STACK_SIZE + 1);
        stack.push(1);
        while let Some(nodenum) = stack.pop() {
            if nodenum < 0 {
                let areanum = (-nodenum) as usize;
                // several leaves can refer to the same area
                let mut link = self.links.arealinkedentities[areanum];
                while let Some(l) = link {
                    if self.links.linkheap[l].entnum == entnum {
                        break;
                    }
                    link = self.links.linkheap[l].next_ent;
                }
                if link.is_some() {
                    continue;
                }
                let Some(l) = self.alloc_aas_link() else { return areas };
                let head = self.links.arealinkedentities[areanum];
                self.links.linkheap[l] = AasLink {
                    entnum,
                    areanum: areanum as i32,
                    prev_area: None,
                    next_area: areas,
                    prev_ent: None,
                    next_ent: head,
                };
                if let Some(a) = areas {
                    self.links.linkheap[a].prev_area = Some(l);
                }
                areas = Some(l);
                if let Some(h) = head {
                    self.links.linkheap[h].prev_ent = Some(l);
                }
                self.links.arealinkedentities[areanum] = Some(l);
                continue;
            }
            if nodenum == 0 {
                continue;
            }
            let node = self.nodes[nodenum as usize];
            let side = self.box_on_plane_side2(absmins, absmaxs, &self.planes[node.planenum as usize]);
            if side & 1 != 0 {
                stack.push(node.children[0]);
            }
            if stack.len() >= STACK_SIZE {
                bot_print!(PRT_ERROR, "AAS_LinkEntity: stack overflow\n");
                break;
            }
            if side & 2 != 0 {
                stack.push(node.children[1]);
            }
            if stack.len() >= STACK_SIZE {
                bot_print!(PRT_ERROR, "AAS_LinkEntity: stack overflow\n");
                break;
            }
        }
        areas
    }

    /// `AAS_LinkEntityClientBBox`: links an entity into the areas a player
    /// box of `presencetype` could touch it from (box expanded by the
    /// presence box).
    pub fn link_entity_client_bbox(&mut self, absmins: Vec3, absmaxs: Vec3, entnum: i32, presencetype: i32) -> Option<usize> {
        let (mins, maxs) = self.presence_type_bounding_box(presencetype);
        self.aas_link_entity(absmins - maxs, absmaxs - mins, entnum)
    }

    /// `AAS_BBoxAreas`: the areas a box touches, at most `maxareas`.
    pub fn bbox_areas(&mut self, absmins: Vec3, absmaxs: Vec3, maxareas: i32) -> Vec<i32> {
        let linked = self.aas_link_entity(absmins, absmaxs, -1);
        let mut out = Vec::new();
        let mut link = linked;
        while let Some(l) = link {
            if out.len() as i32 >= maxareas {
                break;
            }
            out.push(self.links.linkheap[l].areanum);
            link = self.links.linkheap[l].next_area;
        }
        self.unlink_from_areas(linked);
        out
    }

    /// `AAS_AreaInfo`.
    pub fn area_info(&self, areanum: i32) -> Option<AasAreaInfo> {
        if areanum <= 0 || areanum as usize >= self.areas.len() {
            bot_print!(PRT_ERROR, "AAS_AreaInfo: areanum {} out of range\n", areanum);
            return None;
        }
        let s = &self.areasettings[areanum as usize];
        let a = &self.areas[areanum as usize];
        Some(AasAreaInfo {
            contents: s.contents,
            flags: s.areaflags,
            presencetype: s.presencetype,
            cluster: s.cluster,
            mins: a.mins,
            maxs: a.maxs,
            center: a.center,
        })
    }

    /// `AAS_PlaneFromNum`.
    pub fn plane_from_num(&self, planenum: i32) -> Option<&AasPlane> {
        if !self.loaded {
            return None;
        }
        self.planes.get(planenum as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::super::file::tests::pak_import;
    use super::*;

    #[test]
    fn q3dm17_sampling() {
        let Some(mut imp) = pak_import() else { return };
        let mut aas = AasWorld::default();
        assert_eq!(aas.load_aas_file(&mut imp, "maps/q3dm17.aas", None), crate::BLERR_NOERROR);
        let n = aas.areas.len();

        // convex areas contain their centers
        let hits = (1..n).filter(|&a| aas.point_area_num(aas.areas[a].center) == a as i32).count();
        assert!(hits * 100 >= (n - 1) * 95, "{hits} of {}", n - 1);

        // a trace from the center halfway to a corner stays in the area
        let mut tested = 0;
        for a in 1..n {
            let area = aas.areas[a];
            if aas.point_area_num(area.center) != a as i32 || area.numfaces == 0 {
                continue;
            }
            let pt = aas.areasettings[a].presencetype;
            let presence = if pt & PRESENCE_NORMAL != 0 { PRESENCE_NORMAL } else { PRESENCE_CROUCH };
            let face = aas.faces[aas.faceindex[area.firstface as usize].unsigned_abs() as usize];
            let edge = aas.edges[aas.edgeindex[face.firstedge as usize].unsigned_abs() as usize];
            let corner = aas.vertexes[edge.v[0] as usize];
            let end = area.center + (corner - area.center) * 0.5;
            let tr = aas.trace_client_bbox(&mut imp, area.center, end, presence, -1);
            assert_eq!(tr.startsolid, 0, "area {a}");
            assert_eq!(tr.fraction, 1.0, "area {a}");
            assert_eq!(tr.endpos, end);
            let (areas, _) = aas.trace_areas(area.center, end, 8);
            assert_eq!(areas.first(), Some(&(a as i32)));
            tested += 1;
        }
        assert!(tested > n / 2);

        // a long trace hits something
        let a1 = aas.areas[1].center;
        let far = a1 + Vec3([100000.0, 0.0, 0.0]);
        let tr = aas.trace_client_bbox(&mut imp, a1, far, PRESENCE_NORMAL, -1);
        assert!(tr.fraction < 1.0);

        // linking
        let mut libvars = LibVars::new();
        aas.init_aas_link_heap(&mut libvars);
        aas.init_aas_linked_entities();
        let free = aas.links.numaaslinks;
        let c = aas.areas[5].center;
        let areas = aas.bbox_areas(c - Vec3::splat(16.0), c + Vec3::splat(16.0), 64);
        assert!(areas.contains(&5));
        assert_eq!(aas.links.numaaslinks, free);
        let head = aas.link_entity_client_bbox(c, c, 3, PRESENCE_NORMAL);
        assert!(head.is_some());
        assert!(aas.links.numaaslinks < free);
        aas.unlink_from_areas(head);
        assert_eq!(aas.links.numaaslinks, free);
        assert!(aas.links.arealinkedentities.iter().all(Option::is_none));

        let info = aas.area_info(5).unwrap();
        assert_eq!(info.center, c);
    }
}
