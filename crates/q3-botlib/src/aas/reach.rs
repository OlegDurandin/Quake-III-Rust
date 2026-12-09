//! Reachability calculation: which areas a bot can get to from which other
//! areas, and how (walk, jump, swim, ladder, teleporter, elevator, ...).
//!
//! Port of `code/botlib/be_aas_reach.c`. Retail `.aas` files ship with the
//! reachabilities precomputed, so [`AasWorld::init_reachability`] normally
//! returns at once; the calculation only runs for files without them or
//! when the `forcereachability` libvar is set. It is spread over frames by
//! [`AasWorld::continue_init_reachability`]. The area query helpers here
//! (`area_swim`, `best_reachable_area`, ...) are used at runtime by the rest
//! of the botlib.
//!
//! While computing, reachabilities are kept in per-area linked lists drawn
//! from a fixed-size heap ([`ReachState`]); they are copied into the
//! `reachability` lump at the end ([`AasWorld::store_reachability`]).
//!
//! All travel times are in hundredths of a second.

use super::vec_math::AasVector;

use std::time::Instant;

use q3_shared::math::{angle_vectors, Vec3};
use q3_shared::surfaceflags::{CONTENTS_LAVA, CONTENTS_SLIME, CONTENTS_SOLID, CONTENTS_WATER, SURF_SKY};

use super::*;
use crate::libvar::LibVars;
use crate::{bot_print, BotImport, PRT_ERROR, PRT_FATAL, PRT_MESSAGE, PRT_WARNING};

/// Maximum number of linked reachabilities (`AAS_MAX_REACHABILITYSIZE`).
pub const AAS_MAX_REACHABILITYSIZE: usize = 65536;
/// `REACHABILITYAREASPERCYCLE` (unused by the calculation itself, kept for
/// reference).
pub const REACHABILITYAREASPERCYCLE: i32 = 15;
/// How far reachability end points are placed inside the areas.
const INSIDEUNITS: f32 = 2.0;
const INSIDEUNITS_WALKEND: f32 = 5.0;
/// A double in C.
const INSIDEUNITS_WALKSTART: f64 = 0.1;
const INSIDEUNITS_WATERJUMP: f32 = 15.0;
/// Area flag marking an area worth weapon jumping to (`AREA_WEAPONJUMP`).
pub const AREA_WEAPONJUMP: i32 = 8192;

/// No link (the C `NULL` of the reachability lists).
const NIL: i32 = -1;

/// `aas_lreachability_t`: a reachability in a temporary linked list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LReachability {
    pub areanum: i32,
    pub facenum: i32,
    pub edgenum: i32,
    pub start: Vec3,
    pub end: Vec3,
    pub traveltype: i32,
    pub traveltime: u16,
    /// Index of the next link in the heap, or -1.
    pub next: i32,
}

impl Default for LReachability {
    fn default() -> Self {
        LReachability {
            areanum: 0,
            facenum: 0,
            edgenum: 0,
            start: Vec3::ZERO,
            end: Vec3::ZERO,
            traveltype: 0,
            traveltime: 0,
            next: NIL,
        }
    }
}

/// Number of reachabilities created of each kind (the C `reach_*`
/// counters).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReachCounts {
    pub swim: i32,
    pub equalfloor: i32,
    pub step: i32,
    pub walk: i32,
    pub barrier: i32,
    pub waterjump: i32,
    pub walkoffledge: i32,
    pub jump: i32,
    pub ladder: i32,
    pub teleport: i32,
    pub elevator: i32,
    pub funcbob: i32,
    pub grapple: i32,
    pub doublejump: i32,
    pub rampjump: i32,
    pub strafejump: i32,
    pub rocketjump: i32,
    pub bfgjump: i32,
    pub jumppad: i32,
}

/// The file statics of `be_aas_reach.c`.
#[derive(Debug, Default)]
pub struct ReachState {
    pub counts: ReachCounts,
    /// Compute grapple hook reachabilities (`calcgrapplereach`).
    pub calcgrapplereach: bool,
    /// The link heap (`reachabilityheap`); empty when not computing.
    heap: Vec<LReachability>,
    /// First free link (`nextreachability`).
    nextreachability: Option<usize>,
    /// Links in use (`numlreachabilities`).
    pub numlreachabilities: i32,
    /// Head of each area's reachability list (`areareachability`).
    areareachability: Vec<i32>,
    // statics of AAS_ContinueInitReachability
    framereachability: f32,
    reachability_delay: f32,
    lastpercentage: i32,
}

/// C `atoi`: optional whitespace and sign, then digits; 0 if none.
fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: i32 = 0;
    for c in digits.bytes().take_while(u8::is_ascii_digit) {
        v = v.wrapping_mul(10).wrapping_add((c - b'0') as i32);
    }
    if neg { v.wrapping_neg() } else { v }
}

/// `atoi(model + 1)`: the inline model number of a `"*N"` model key.
fn model_number(model: &str) -> i32 {
    model.get(1..).map_or(0, atoi)
}

/// C float → `unsigned short` conversion (through `int`, as x86 does).
fn to_traveltime(v: f64) -> u16 {
    v as i32 as u16
}

/// `traveltime += value` with a float value.
fn add_traveltime(t: u16, v: f32) -> u16 {
    to_traveltime((t as f32 + v) as f64)
}

/// `VectorMA` with a double scale, rounded back to floats.
fn ma64(v: Vec3, s: f64, b: Vec3) -> Vec3 {
    Vec3([
        (v[0] as f64 + b[0] as f64 * s) as f32,
        (v[1] as f64 + b[1] as f64 * s) as f32,
        (v[2] as f64 + b[2] as f64 * s) as f32,
    ])
}

/// `VectorMiddle`.
fn vector_middle(v1: Vec3, v2: Vec3) -> Vec3 {
    (v1 + v2) * 0.5
}

/// `VectorDistance`.
fn vector_distance(v1: Vec3, v2: Vec3) -> f32 {
    (v2 - v1).aas_length()
}

/// `VectorBetweenVectors`: true if `v` lies between `v1` and `v2`.
fn vector_between_vectors(v: Vec3, v1: Vec3, v2: Vec3) -> bool {
    let dir1 = v - v1;
    let dir2 = v - v2;
    dir1.aas_dot(dir2) <= 0.0
}

/// One candidate of [`closest_edge_points`]: the point `a` on one edge and
/// its counterpart `b` on the other. When the distance ties with the best
/// so far, the best range is widened to include them; when it is shorter,
/// it becomes the new (single point) range.
#[allow(clippy::too_many_arguments)]
fn closest_edge_candidate(
    a: Vec3,
    b: Vec3,
    dist: f32,
    beststart1: &mut Vec3,
    bestend1: &mut Vec3,
    beststart2: &mut Vec3,
    bestend2: &mut Vec3,
    bestdist: &mut f32,
) {
    if (dist as f64) > *bestdist as f64 - 0.5 && (dist as f64) < *bestdist as f64 + 0.5 {
        let dist1 = vector_distance(*beststart1, a);
        let dist2 = vector_distance(*beststart2, a);
        if dist1 > dist2 {
            if dist1 > vector_distance(*beststart1, *beststart2) {
                *beststart2 = a;
            }
        } else if dist2 > vector_distance(*beststart1, *beststart2) {
            *beststart1 = a;
        }
        let dist1 = vector_distance(*bestend1, b);
        let dist2 = vector_distance(*bestend2, b);
        if dist1 > dist2 {
            if dist1 > vector_distance(*bestend1, *bestend2) {
                *bestend2 = b;
            }
        } else if dist2 > vector_distance(*bestend1, *bestend2) {
            *bestend1 = b;
        }
    } else if dist < *bestdist {
        *bestdist = dist;
        *beststart1 = a;
        *beststart2 = a;
        *bestend1 = b;
        *bestend2 = b;
    }
}

/// `AAS_ClosestEdgePoints`: the range of closest points between the edge
/// `v1`-`v2` (on ground plane `plane1`) and the edge `v3`-`v4` (on
/// `plane2`), measured horizontally with the heights taken from the planes.
/// Updates the best ranges (`beststart1..beststart2` on the first edge,
/// `bestend1..bestend2` on the second) and returns the new best distance.
#[allow(clippy::too_many_arguments)]
pub fn closest_edge_points(
    v1: Vec3,
    v2: Vec3,
    v3: Vec3,
    v4: Vec3,
    plane1: &AasPlane,
    plane2: &AasPlane,
    beststart1: &mut Vec3,
    bestend1: &mut Vec3,
    beststart2: &mut Vec3,
    bestend2: &mut Vec3,
    mut bestdist: f32,
) -> f32 {
    let mut dir1 = v2 - v1;
    let mut dir2 = v4 - v3;
    dir1[2] = 0.0;
    dir2[2] = 0.0;
    let mut p1 = Vec3::ZERO;
    let mut p2 = Vec3::ZERO;
    let mut p3 = Vec3::ZERO;
    let mut p4 = Vec3::ZERO;
    // p1, p2: projections of v1, v2 onto the line of the second edge
    if dir2[0] != 0.0 {
        let a2 = dir2[1] / dir2[0];
        let b2 = (-a2).mul_add(v3[0], v3[1]);
        p1[0] = (v1.aas_dot(dir2) - (a2.mul_add(dir2[0], b2 * dir2[1]))) / dir2[0];
        p1[1] = a2.mul_add(p1[0], b2);
        p2[0] = (v2.aas_dot(dir2) - (a2.mul_add(dir2[0], b2 * dir2[1]))) / dir2[0];
        p2[1] = a2.mul_add(p2[0], b2);
    } else {
        p1[0] = v3[0];
        p1[1] = v1[1];
        p2[0] = v3[0];
        p2[1] = v2[1];
    }
    // p3, p4: projections of v3, v4 onto the line of the first edge
    if dir1[0] != 0.0 {
        let a1 = dir1[1] / dir1[0];
        let b1 = (-a1).mul_add(v1[0], v1[1]);
        p3[0] = (v3.aas_dot(dir1) - (a1.mul_add(dir1[0], b1 * dir1[1]))) / dir1[0];
        p3[1] = a1.mul_add(p3[0], b1);
        p4[0] = (v4.aas_dot(dir1) - (a1.mul_add(dir1[0], b1 * dir1[1]))) / dir1[0];
        p4[1] = a1.mul_add(p4[0], b1);
    } else {
        p3[0] = v1[0];
        p3[1] = v3[1];
        p4[0] = v1[0];
        p4[1] = v4[1];
    }
    // heights from the ground planes (z is still zero in the dot products)
    p1[2] = (plane2.dist - plane2.normal.aas_dot(p1)) / plane2.normal[2];
    p2[2] = (plane2.dist - plane2.normal.aas_dot(p2)) / plane2.normal[2];
    p3[2] = (plane1.dist - plane1.normal.aas_dot(p3)) / plane1.normal[2];
    p4[2] = (plane1.dist - plane1.normal.aas_dot(p4)) / plane1.normal[2];

    let mut founddist = false;
    if vector_between_vectors(p1, v3, v4) {
        let dist = vector_distance(v1, p1);
        closest_edge_candidate(v1, p1, dist, beststart1, bestend1, beststart2, bestend2, &mut bestdist);
        founddist = true;
    }
    if vector_between_vectors(p2, v3, v4) {
        let dist = vector_distance(v2, p2);
        closest_edge_candidate(v2, p2, dist, beststart1, bestend1, beststart2, bestend2, &mut bestdist);
        founddist = true;
    }
    if vector_between_vectors(p3, v1, v2) {
        let dist = vector_distance(v3, p3);
        closest_edge_candidate(p3, v3, dist, beststart1, bestend1, beststart2, bestend2, &mut bestdist);
        founddist = true;
    }
    if vector_between_vectors(p4, v1, v2) {
        let dist = vector_distance(v4, p4);
        closest_edge_candidate(p4, v4, dist, beststart1, bestend1, beststart2, bestend2, &mut bestdist);
        founddist = true;
    }
    // no projection fell on the other edge: the closest pair is two
    // of the end points
    if !founddist {
        for (a, b) in [(v1, v3), (v1, v4), (v2, v3), (v2, v4)] {
            let dist = vector_distance(a, b);
            if dist < bestdist {
                bestdist = dist;
                *beststart1 = a;
                *beststart2 = a;
                *bestend1 = b;
                *bestend2 = b;
            }
        }
    }
    bestdist
}

impl AasWorld {
    fn r_numareas(&self) -> i32 {
        self.areas.len() as i32
    }

    // The geometry accessors read zeros past the end of a lump: the
    // stripped 1.32 AAS files have empty vertex / index lumps, which C
    // loads as zero-filled buffers and still reads at index 0
    // (e.g. the corner in `AAS_AreaVolume`).
    fn r_face(&self, facenum: i32) -> AasFace {
        self.faces.get(facenum.unsigned_abs() as usize).copied().unwrap_or_default()
    }

    fn r_edge(&self, edgenum: i32) -> AasEdge {
        self.edges.get(edgenum.unsigned_abs() as usize).copied().unwrap_or_default()
    }

    fn r_vert(&self, v: i32) -> Vec3 {
        self.vertexes.get(v as usize).copied().unwrap_or_default()
    }

    fn r_plane(&self, planenum: i32) -> AasPlane {
        self.planes[planenum as usize]
    }

    fn r_faceindex(&self, i: i32) -> i32 {
        self.faceindex.get(i as usize).copied().unwrap_or(0)
    }

    fn r_edgeindex(&self, i: i32) -> i32 {
        self.edgeindex.get(i as usize).copied().unwrap_or(0)
    }

    fn r_settings(&self, areanum: i32) -> &AasAreaSettings {
        &self.areasettings[areanum as usize]
    }

    /// `AAS_FaceArea`: surface area of a face (the sign of `facenum` is
    /// ignored).
    pub fn face_area(&self, facenum: i32) -> f32 {
        let face = self.r_face(facenum);
        let edgenum = self.r_edgeindex(face.firstedge);
        let side = (edgenum < 0) as usize;
        let edge = self.r_edge(edgenum);
        let v = self.r_vert(edge.v[side]);
        let mut total: f32 = 0.0;
        for i in 1..face.numedges - 1 {
            let edgenum = self.r_edgeindex(face.firstedge + i);
            let side = (edgenum < 0) as usize;
            let edge = self.r_edge(edgenum);
            let d1 = self.r_vert(edge.v[side]) - v;
            let d2 = self.r_vert(edge.v[1 - side]) - v;
            let cross = d1.aas_cross(d2);
            total = (total as f64 + 0.5 * cross.aas_length() as f64) as f32;
        }
        total
    }

    /// `AAS_AreaVolume`: volume of an area, as the sum of the tetrahedrons
    /// from one corner to every face.
    pub fn area_volume(&self, areanum: i32) -> f32 {
        let area = self.areas[areanum as usize];
        let facenum = self.r_faceindex(area.firstface);
        let face = self.r_face(facenum);
        let edgenum = self.r_edgeindex(face.firstedge);
        let edge = self.r_edge(edgenum);
        let corner = self.r_vert(edge.v[0]);
        let mut volume: f32 = 0.0;
        for i in 0..area.numfaces {
            let facenum = self.r_faceindex(area.firstface + i).abs();
            let face = self.r_face(facenum);
            let side = (face.backarea != areanum) as i32;
            let plane = self.r_plane(face.planenum ^ side);
            let d = -(corner.aas_dot(plane.normal) - plane.dist);
            let a = self.face_area(facenum);
            volume += d * a;
        }
        volume / 3.0
    }

    /// `AAS_BestReachableLinkArea`: of the areas an entity is linked into
    /// (in link order), the first grounded or swim area, else the first
    /// non-zero one.
    pub fn best_reachable_link_area(&self, areas: &[i32]) -> i32 {
        for &a in areas {
            if self.area_grounded(a) || self.area_swim(a) {
                return a;
            }
        }
        for &a in areas {
            // C also has an AAS_AreaReachability test after this, which can
            // never be reached with a non-zero area
            if a != 0 {
                return a;
            }
            if self.area_reachability(a) != 0 {
                return a;
            }
        }
        0
    }

    /// The areas `AAS_LinkEntityClientBBox(absmins, absmaxs, -1,
    /// presencetype)` links an invalid entity into, in link order (the link
    /// is undone right away in every caller here).
    fn r_client_bbox_areas(&mut self, absmins: Vec3, absmaxs: Vec3, presencetype: i32) -> Vec<i32> {
        let (mins, maxs) = self.presence_type_bounding_box(presencetype);
        let newabsmins = absmins - maxs;
        let newabsmaxs = absmaxs - mins;
        let max = self.areas.len().max(1) as i32;
        self.bbox_areas(newabsmins, newabsmaxs, max)
    }

    /// `AAS_GetJumpPadInfo`: for a `trigger_push` entity, returns
    /// `(areastart, absmins, absmaxs, velocity)`: where the push starts, the
    /// trigger bounds and the push velocity (computed from the target
    /// height as the game does). `None` if the pad has no usable target.
    pub fn get_jump_pad_info(&mut self, imp: &mut dyn BotImport, ent: i32) -> Option<(Vec3, Vec3, Vec3, Vec3)> {
        // (C also reads the "speed" key here, defaulting to 1000, and
        // never uses it)
        let angles = Vec3::ZERO;
        let model = self.value_for_bsp_epair_key(ent, "model").unwrap_or_default();
        let modelnum = if !model.is_empty() { model_number(&model) } else { 0 };
        let (mut absmins, mut absmaxs, origin) = imp.bsp_model_mins_maxs_origin(modelnum, angles);
        absmins = origin + absmins;
        absmaxs = origin + absmaxs;
        let origin = (absmins + absmaxs) * 0.5;

        // drop a crouching box onto the pad for the start point
        let mut teststart = origin;
        teststart[2] += 64.0;
        let trace = self.trace_client_bbox(imp, teststart, origin, PRESENCE_CROUCH, -1);
        let mut areastart = if trace.startsolid != 0 {
            bot_print!(PRT_MESSAGE, "trigger_push start solid\n");
            origin
        } else {
            trace.endpos
        };
        areastart[2] += 0.125;

        // the target entity
        let target = self.value_for_bsp_epair_key(ent, "target").unwrap_or_default();
        let mut ent2 = self.next_bsp_entity(0);
        while ent2 != 0 {
            if self.value_for_bsp_epair_key(ent2, "targetname").as_deref() == Some(target.as_str()) {
                break;
            }
            ent2 = self.next_bsp_entity(ent2);
        }
        if ent2 == 0 {
            bot_print!(PRT_MESSAGE, "trigger_push without target entity {}\n", target);
            return None;
        }
        let ent2origin = self.vector_for_bsp_epair_key(ent2, "origin").unwrap_or(Vec3::ZERO);

        let height = ent2origin[2] - origin[2];
        let gravity = self.settings.phys_gravity;
        let time = (height as f64 / (0.5 * gravity as f64)).sqrt() as f32;
        if time == 0.0 {
            bot_print!(PRT_MESSAGE, "trigger_push without time\n");
            return None;
        }
        let mut velocity = ent2origin - origin;
        let dist = velocity.aas_normalize();
        let mut forward = dist / time;
        forward *= 1.1f32;
        velocity *= forward;
        velocity[2] = time * gravity;
        Some((areastart, absmins, absmaxs, velocity))
    }

    /// `AAS_BestReachableFromJumpPadArea`: if one of the map's jump pads
    /// launches a player through the box `origin + mins/maxs`, the largest
    /// jump pad area of that pad; else 0.
    pub fn best_reachable_from_jump_pad_area(
        &mut self,
        imp: &mut dyn BotImport,
        vars: &mut LibVars,
        origin: Vec3,
        mins: Vec3,
        maxs: Vec3,
    ) -> i32 {
        let bot_visualizejumppads = vars.value("bot_visualizejumppads", "0") as i32;
        let bboxmins = origin + mins;
        let bboxmaxs = origin + maxs;
        let mut ent = self.next_bsp_entity(0);
        while ent != 0 {
            let this = ent;
            ent = self.next_bsp_entity(ent);
            let Some(classname) = self.value_for_bsp_epair_key(this, "classname") else { continue };
            if classname != "trigger_push" {
                continue;
            }
            let Some((areastart, absmins, absmaxs, velocity)) = self.get_jump_pad_info(imp, this) else { continue };
            let areas = self.r_client_bbox_areas(absmins, absmaxs, PRESENCE_CROUCH);
            if !areas.iter().any(|&a| self.area_jump_pad(a)) {
                bot_print!(PRT_MESSAGE, "trigger_push not in any jump pad area\n");
                continue;
            }
            let cmdmove = Vec3::ZERO;
            let mv = self.client_movement_hit_bbox(
                imp,
                -1,
                areastart,
                PRESENCE_NORMAL,
                false,
                velocity,
                cmdmove,
                0,
                30,
                0.1,
                bboxmins,
                bboxmaxs,
                bot_visualizejumppads != 0,
            );
            if mv.frames < 30 {
                let mut bestareanum = 0;
                let mut bestareavolume = 0.0f32;
                for &a in &areas {
                    if !self.area_jump_pad(a) {
                        continue;
                    }
                    let volume = self.area_volume(a);
                    if volume >= bestareavolume {
                        bestareanum = a;
                        bestareavolume = volume;
                    }
                }
                return bestareanum;
            }
        }
        0
    }

    /// `AAS_BestReachableArea`: the area to use for a goal at `origin` with
    /// the given bounds, and the goal origin to go with it (`(area,
    /// goalorigin)`). Searches a little around the point when it is in
    /// solid, drops onto the floor, and falls back to the areas the box
    /// touches.
    pub fn best_reachable_area(
        &mut self,
        imp: &mut dyn BotImport,
        origin: Vec3,
        mins: Vec3,
        maxs: Vec3,
    ) -> (i32, Vec3) {
        if !self.loaded {
            bot_print!(PRT_ERROR, "AAS_BestReachableArea: aas not loaded\n");
            return (0, Vec3::ZERO);
        }
        let mut start = origin;
        let mut areanum = self.point_area_num(start);
        // nudge the point around while it is outside every area
        'search: for i in 0..5 {
            for j in 0..5 {
                for k in -1..=1 {
                    for l in -1..=1 {
                        if areanum != 0 {
                            break 'search;
                        }
                        start = origin;
                        start[0] += j as f32 * 4.0 * k as f32;
                        start[1] += j as f32 * 4.0 * l as f32;
                        start[2] += i as f32 * 4.0;
                        areanum = self.point_area_num(start);
                    }
                }
            }
        }
        if areanum != 0 {
            // drop a crouching box onto the floor
            let mut end = start;
            start[2] += 0.25;
            end[2] -= 50.0;
            let trace = self.trace_client_bbox(imp, start, end, PRESENCE_CROUCH, -1);
            if trace.startsolid == 0 {
                let areanum = self.point_area_num(trace.endpos);
                if areanum != 0 {
                    return (areanum, trace.endpos);
                }
                // the floor point is outside every area: fall through to
                // the box test with the item origin (as C does, the goal
                // origin was already set to the floor point and is
                // overwritten below)
            } else {
                // the point can be inside an area while a box at it is in
                // solid
                return (areanum, start);
            }
        }
        // the goal origin needn't be in the goal area: the bot walks to the
        // item origin anyway
        let goalorigin = origin;
        let absmins = origin + mins;
        let absmaxs = origin + maxs;
        let areas = self.r_client_bbox_areas(absmins, absmaxs, PRESENCE_CROUCH);
        (self.best_reachable_link_area(&areas), goalorigin)
    }

    /// `AAS_SetupReachabilityHeap`.
    pub fn setup_reachability_heap(&mut self) {
        let mut heap = vec![LReachability::default(); AAS_MAX_REACHABILITYSIZE];
        for (i, r) in heap.iter_mut().enumerate().take(AAS_MAX_REACHABILITYSIZE - 1) {
            r.next = (i + 1) as i32;
        }
        heap[AAS_MAX_REACHABILITYSIZE - 1].next = NIL;
        self.reach.heap = heap;
        self.reach.nextreachability = Some(0);
        self.reach.numlreachabilities = 0;
    }

    /// `AAS_ShutDownReachabilityHeap`.
    pub fn shut_down_reachability_heap(&mut self) {
        self.reach.heap = Vec::new();
        self.reach.nextreachability = None;
        self.reach.numlreachabilities = 0;
    }

    /// `AAS_AllocReachability`: a free link from the heap, or `None` when
    /// it is used up (or not set up).
    pub fn alloc_reachability(&mut self) -> Option<usize> {
        let r = self.reach.nextreachability?;
        let next = self.reach.heap[r].next;
        // the error shows once: on taking the last free link
        if next == NIL {
            bot_print!(PRT_FATAL, "AAS_MAX_REACHABILITYSIZE\n");
        }
        self.reach.nextreachability = if next == NIL { None } else { Some(next as usize) };
        self.reach.numlreachabilities += 1;
        Some(r)
    }

    /// `AAS_FreeReachability`.
    pub fn free_reachability(&mut self, r: usize) {
        self.reach.heap[r] = LReachability {
            next: self.reach.nextreachability.map_or(NIL, |n| n as i32),
            ..Default::default()
        };
        self.reach.nextreachability = Some(r);
        self.reach.numlreachabilities -= 1;
    }

    /// Allocates a link, fills it from `r` and puts it at the front of the
    /// reachability list of `area1num`. False if the heap is used up.
    fn r_add_reach(&mut self, area1num: i32, r: LReachability) -> bool {
        let Some(idx) = self.alloc_reachability() else { return false };
        self.r_link(area1num, idx, r);
        true
    }

    /// Stores `r` in heap link `idx` at the front of `area1num`'s list.
    fn r_link(&mut self, area1num: i32, idx: usize, r: LReachability) {
        let head = &mut self.reach.areareachability[area1num as usize];
        self.reach.heap[idx] = LReachability { next: *head, ..r };
        *head = idx as i32;
    }

    /// Linked reachability `idx` of the heap.
    pub fn lreachability(&self, idx: usize) -> &LReachability {
        &self.reach.heap[idx]
    }

    /// The linked reachabilities computed so far for an area (heap
    /// indexes, newest first).
    pub fn area_lreachabilities(&self, areanum: i32) -> Vec<usize> {
        let mut out = Vec::new();
        let mut r = self.reach.areareachability.get(areanum as usize).copied().unwrap_or(NIL);
        while r != NIL {
            out.push(r as usize);
            r = self.reach.heap[r as usize].next;
        }
        out
    }

    /// `AAS_AreaReachability`: number of reachabilities leaving the area.
    pub fn area_reachability(&self, areanum: i32) -> i32 {
        if areanum < 0 || areanum >= self.r_numareas() {
            bot_print!(PRT_FATAL, "AAS_AreaReachability: areanum {} out of range\n", areanum);
            return 0;
        }
        self.areasettings[areanum as usize].numreachableareas
    }

    /// `AAS_AreaGroundFaceArea`: total surface of the area's ground faces.
    pub fn area_ground_face_area(&self, areanum: i32) -> f32 {
        let area = self.areas[areanum as usize];
        let mut total = 0.0f32;
        for i in 0..area.numfaces {
            let facenum = self.r_faceindex(area.firstface + i);
            if self.r_face(facenum).faceflags & FACE_GROUND == 0 {
                continue;
            }
            total += self.face_area(facenum);
        }
        total
    }

    /// `AAS_FaceCenter`: the average of the face's edge end points (the
    /// sign of `facenum` is ignored; C indexes with it as given, which is
    /// out of bounds for negative numbers).
    pub fn face_center(&self, facenum: i32) -> Vec3 {
        let face = self.r_face(facenum);
        let mut center = Vec3::ZERO;
        for i in 0..face.numedges {
            let edge = self.r_edge(self.r_edgeindex(face.firstedge + i));
            center += self.r_vert(edge.v[0]);
            center += self.r_vert(edge.v[1]);
        }
        let scale = (0.5 / face.numedges as f64) as f32;
        center * scale
    }

    /// `AAS_FallDamageDistance`: the highest fall that does no damage
    /// (damage = delta velocity² × 0.0001, nothing below 30).
    pub fn fall_damage_distance(&self) -> i32 {
        let maxzvelocity = (30.0f64 * 10000.0).sqrt() as f32;
        let gravity = self.settings.phys_gravity;
        let t = maxzvelocity / gravity;
        (0.5 * gravity as f64 * t as f64 * t as f64) as i32
    }

    /// `AAS_FallDelta`: the fall damage delta of a fall over `distance`.
    pub fn fall_delta(&self, distance: f32) -> f32 {
        let gravity = self.settings.phys_gravity;
        let t = ((distance.abs() as f64) * 2.0 / gravity as f64).sqrt() as f32;
        let delta = t * gravity;
        (delta as f64 * delta as f64 * 0.0001) as f32
    }

    /// `AAS_MaxJumpHeight`: how high a jump with the given initial z
    /// velocity goes.
    pub fn max_jump_height(&self, phys_jumpvel: f32) -> f32 {
        let g = self.settings.phys_gravity;
        let r = phys_jumpvel / g;
        (0.5 * g as f64 * r as f64 * r as f64) as f32
    }

    /// `AAS_MaxJumpDistance`: how far a jump with the given initial z
    /// velocity goes, falling at most `rs_maxjumpfallheight`.
    pub fn max_jump_distance(&self, phys_jumpvel: f32) -> f32 {
        let g = self.settings.phys_gravity;
        let maxvel = self.settings.phys_maxvelocity;
        let t = (self.settings.rs_maxjumpfallheight as f64 / (0.5 * g as f64)).sqrt() as f32;
        maxvel * (t + phys_jumpvel / g)
    }

    /// `AAS_AreaCrouch`: the area only allows crouching.
    pub fn area_crouch(&self, areanum: i32) -> bool {
        self.r_settings(areanum).presencetype & PRESENCE_NORMAL == 0
    }

    /// `AAS_AreaSwim`.
    pub fn area_swim(&self, areanum: i32) -> bool {
        self.r_settings(areanum).areaflags & AREA_LIQUID != 0
    }

    /// `AAS_AreaLiquid`.
    pub fn area_liquid(&self, areanum: i32) -> bool {
        self.r_settings(areanum).areaflags & AREA_LIQUID != 0
    }

    /// `AAS_AreaLava`.
    pub fn area_lava(&self, areanum: i32) -> bool {
        self.r_settings(areanum).contents & AREACONTENTS_LAVA != 0
    }

    /// `AAS_AreaSlime`.
    pub fn area_slime(&self, areanum: i32) -> bool {
        self.r_settings(areanum).contents & AREACONTENTS_SLIME != 0
    }

    /// `AAS_AreaGrounded`.
    pub fn area_grounded(&self, areanum: i32) -> bool {
        self.r_settings(areanum).areaflags & AREA_GROUNDED != 0
    }

    /// `AAS_AreaLadder`.
    pub fn area_ladder(&self, areanum: i32) -> bool {
        self.r_settings(areanum).areaflags & AREA_LADDER != 0
    }

    /// `AAS_AreaJumpPad`.
    pub fn area_jump_pad(&self, areanum: i32) -> bool {
        self.r_settings(areanum).contents & AREACONTENTS_JUMPPAD != 0
    }

    /// `AAS_AreaTeleporter`.
    pub fn area_teleporter(&self, areanum: i32) -> bool {
        self.r_settings(areanum).contents & AREACONTENTS_TELEPORTER != 0
    }

    /// `AAS_AreaClusterPortal`.
    pub fn area_cluster_portal(&self, areanum: i32) -> bool {
        self.r_settings(areanum).contents & AREACONTENTS_CLUSTERPORTAL != 0
    }

    /// `AAS_AreaDoNotEnter`.
    pub fn area_do_not_enter(&self, areanum: i32) -> bool {
        self.r_settings(areanum).contents & AREACONTENTS_DONOTENTER != 0
    }

    /// `AAS_BarrierJumpTravelTime`.
    pub fn barrier_jump_travel_time(&self) -> u16 {
        to_traveltime(self.settings.phys_jumpvel as f64 / (self.settings.phys_gravity as f64 * 0.1))
    }

    /// `AAS_ReachabilityExists`: a reachability from `area1num` to
    /// `area2num` has been computed already.
    pub fn reachability_exists(&self, area1num: i32, area2num: i32) -> bool {
        let mut r = self.reach.areareachability.get(area1num as usize).copied().unwrap_or(NIL);
        while r != NIL {
            let l = &self.reach.heap[r as usize];
            if l.areanum == area2num {
                return true;
            }
            r = l.next;
        }
        false
    }

    /// `AAS_NearbySolidOrGap`: true if there is solid or a gap just beyond
    /// `end` when going from `start` (unused by the calculation).
    pub fn nearby_solid_or_gap(&self, start: Vec3, end: Vec3) -> bool {
        let mut dir = end - start;
        dir[2] = 0.0;
        dir.aas_normalize();
        let mut testpoint = end.aas_ma(48.0, dir);
        let mut areanum = self.point_area_num(testpoint);
        if areanum == 0 {
            testpoint[2] += 16.0;
            areanum = self.point_area_num(testpoint);
            if areanum == 0 {
                return true;
            }
        }
        let testpoint = end.aas_ma(64.0, dir);
        let areanum = self.point_area_num(testpoint);
        areanum != 0 && !self.area_swim(areanum) && !self.area_grounded(areanum)
    }

    /// `AAS_Reachability_Swim`: swimming between two liquid areas that
    /// share a face whose center is in liquid.
    pub fn reachability_swim(&mut self, imp: &mut dyn BotImport, area1num: i32, area2num: i32) -> bool {
        if !self.area_swim(area1num) || !self.area_swim(area2num) {
            return false;
        }
        // can't swim into a crouch-only area
        if self.r_settings(area2num).presencetype & PRESENCE_NORMAL == 0 {
            return false;
        }
        let area1 = self.areas[area1num as usize];
        let area2 = self.areas[area2num as usize];
        for i in 0..3 {
            if area1.mins[i] > area2.maxs[i] + 10.0 {
                return false;
            }
            if area1.maxs[i] < area2.mins[i] - 10.0 {
                return false;
            }
        }
        for i in 0..area1.numfaces {
            let face1num = self.r_faceindex(area1.firstface + i);
            let side1 = (face1num < 0) as i32;
            let face1num = face1num.abs();
            for j in 0..area2.numfaces {
                let face2num = self.r_faceindex(area2.firstface + j).abs();
                if face1num != face2num {
                    continue;
                }
                let start = self.face_center(face1num);
                if imp.point_contents(start) & (CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER) != 0 {
                    let face1 = self.r_face(face1num);
                    let plane = self.r_plane(face1.planenum ^ side1);
                    let mut traveltime = 1u16;
                    // small areas are hard to swim through
                    if self.area_volume(area2num) < 800.0 {
                        traveltime += 200;
                    }
                    let r = LReachability {
                        areanum: area2num,
                        facenum: face1num,
                        edgenum: 0,
                        start,
                        end: start.aas_ma(-INSIDEUNITS, plane.normal),
                        traveltype: TRAVEL_SWIM,
                        traveltime,
                        next: NIL,
                    };
                    if !self.r_add_reach(area1num, r) {
                        return false;
                    }
                    self.reach.counts.swim += 1;
                    return true;
                }
            }
        }
        false
    }

    /// `AAS_Reachability_EqualFloorHeight`: walking between two grounded
    /// areas whose ground faces share an edge; the lowest (then longest)
    /// shared edge is used.
    pub fn reachability_equal_floor_height(&mut self, area1num: i32, area2num: i32) -> bool {
        if !self.area_grounded(area1num) || !self.area_grounded(area2num) {
            return false;
        }
        let area1 = self.areas[area1num as usize];
        let area2 = self.areas[area2num as usize];
        for i in 0..2 {
            if area1.mins[i] > area2.maxs[i] + 10.0 {
                return false;
            }
            if area1.maxs[i] < area2.mins[i] - 10.0 {
                return false;
            }
        }
        // area 2 above area 1
        if area2.mins[2] > area1.maxs[2] {
            return false;
        }
        let gravitydirection = Vec3::new(0.0, 0.0, -1.0);
        let invgravity = -gravitydirection;
        let mut bestheight = 99999.0f32;
        let mut bestlength = 0.0f32;
        let mut found: Option<LReachability> = None;
        for i in 0..area1.numfaces {
            let face1 = self.r_face(self.r_faceindex(area1.firstface + i));
            if face1.faceflags & FACE_GROUND == 0 {
                continue;
            }
            for j in 0..area2.numfaces {
                let face2 = self.r_face(self.r_faceindex(area2.firstface + j));
                if face2.faceflags & FACE_GROUND == 0 {
                    continue;
                }
                for edgenum1 in 0..face1.numedges {
                    for edgenum2 in 0..face2.numedges {
                        if self.r_edgeindex(face1.firstedge + edgenum1).abs()
                            != self.r_edgeindex(face2.firstedge + edgenum2).abs()
                        {
                            continue;
                        }
                        let edgenum = self.r_edgeindex(face1.firstedge + edgenum1);
                        let side = (edgenum < 0) as usize;
                        let edge = self.r_edge(edgenum);
                        let ev0 = self.r_vert(edge.v[0]);
                        let ev1 = self.r_vert(edge.v[1]);
                        let length = (ev1 - ev0).aas_length();
                        let mut start = (ev0 + ev1) * 0.5;
                        let mut end = start;
                        // the face edges wind counter clockwise, so this
                        // normal points into area 2
                        let edgevec = self.r_vert(edge.v[side]) - self.r_vert(edge.v[1 - side]);
                        let plane2 = self.r_plane(face2.planenum);
                        let mut normal = edgevec.aas_cross(plane2.normal);
                        normal.aas_normalize();
                        end = end.aas_ma(INSIDEUNITS_WALKEND, normal);
                        start = ma64(start, INSIDEUNITS_WALKSTART, normal);
                        end[2] += 0.125;
                        let height = invgravity.aas_dot(start);
                        if height < bestheight || (height < bestheight + 1.0 && length > bestlength) {
                            bestheight = height;
                            bestlength = length;
                            found = Some(LReachability {
                                areanum: area2num,
                                facenum: 0,
                                edgenum,
                                start,
                                end,
                                traveltype: TRAVEL_WALK,
                                traveltime: 1,
                                next: NIL,
                            });
                        }
                    }
                }
            }
        }
        let Some(mut lr) = found else { return false };
        // entering a crouch area takes longer
        if !self.area_crouch(area1num) && self.area_crouch(area2num) {
            lr.traveltime = add_traveltime(lr.traveltime, self.settings.rs_startcrouch);
        }
        if !self.r_add_reach(area1num, lr) {
            return false;
        }
        self.reach.counts.equalfloor += 1;
        true
    }

    /// `AAS_Reachability_Step_Barrier_WaterJump_WalkOffLedge`: finds the
    /// closest pair of edges between the ground (or, from a liquid area,
    /// horizontal) faces of area 1 and the ground faces of area 2 that lie
    /// in one vertical plane, and from their height difference makes a
    /// step, water jump, barrier jump, walk or walk off ledge
    /// reachability.
    pub fn reachability_step_barrier_water_jump_walk_off_ledge(
        &mut self,
        imp: &mut dyn BotImport,
        area1num: i32,
        area2num: i32,
    ) -> bool {
        if !self.area_grounded(area1num) && !self.area_swim(area1num) {
            return false;
        }
        if !self.area_grounded(area2num) && !self.area_swim(area2num) {
            return false;
        }
        let area1 = self.areas[area1num as usize];
        let area2 = self.areas[area2num as usize];
        let area1swim = self.area_swim(area1num);
        for i in 0..2 {
            if area1.mins[i] > area2.maxs[i] + 10.0 {
                return false;
            }
            if area1.maxs[i] < area2.mins[i] - 10.0 {
                return false;
            }
        }
        let invgravity = Vec3::new(0.0, 0.0, 1.0);

        let mut ground_foundreach = false;
        let mut ground_bestdist = 99999.0f32;
        let mut ground_bestlength = 0.0f32;
        let mut ground_bestarea2groundedgenum = 0;
        // ioq3 fix: the best points start zeroed instead of uninitialized
        let mut ground_beststart = Vec3::ZERO;
        let mut ground_bestend = Vec3::ZERO;
        let mut ground_bestnormal = Vec3::ZERO;

        let mut water_foundreach = false;
        let mut water_bestdist = 99999.0f32;
        let mut water_bestlength = 0.0f32;
        let mut water_bestarea2groundedgenum = 0;
        let mut water_beststart = Vec3::ZERO;
        let mut water_bestend = Vec3::ZERO;
        let mut water_bestnormal = Vec3::ZERO;

        for i in 0..area1.numfaces {
            let groundface1num = self.r_faceindex(area1.firstface + i);
            let faceside1 = groundface1num < 0;
            let groundface1 = self.r_face(groundface1num);
            if groundface1.faceflags & FACE_GROUND == 0 {
                if area1swim {
                    // from a liquid area, any roughly horizontal face
                    let plane = self.r_plane(groundface1.planenum ^ (!faceside1) as i32);
                    if (plane.normal.aas_dot(invgravity) as f64) < 0.7 {
                        continue;
                    }
                } else {
                    continue;
                }
            }
            for k in 0..groundface1.numedges {
                let edge1num = self.r_edgeindex(groundface1.firstedge + k);
                let mut side1 = edge1num < 0;
                // a shared liquid face isn't oriented for area 1: account
                // for the side area 1 is on
                if groundface1.faceflags & FACE_GROUND == 0 {
                    side1 = side1 == faceside1;
                }
                let edge1num = edge1num.abs();
                let edge1 = self.r_edge(edge1num);
                let mut v1 = self.r_vert(edge1.v[(!side1) as usize]);
                let mut v2 = self.r_vert(edge1.v[side1 as usize]);
                // vertical plane through the edge, normal into area 2
                let edgevec = v2 - v1;
                let mut normal = edgevec.aas_cross(invgravity);
                normal.aas_normalize();
                // NOTE: C reuses this variable for the step height below,
                // so later edges of area 2 are tested against that value
                let mut dist = normal.aas_dot(v1);
                for j in 0..area2.numfaces {
                    let groundface2 = self.r_face(self.r_faceindex(area2.firstface + j));
                    if groundface2.faceflags & FACE_GROUND == 0 {
                        continue;
                    }
                    for l in 0..groundface2.numedges {
                        let edge2num = self.r_edgeindex(groundface2.firstedge + l).abs();
                        let edge2 = self.r_edge(edge2num);
                        let mut v3 = self.r_vert(edge2.v[0]);
                        let mut v4 = self.r_vert(edge2.v[1]);
                        // both end points must be in the vertical plane
                        let diff = (normal.aas_dot(v3) - dist) as f64;
                        if diff < -0.1 || diff > 0.1 {
                            continue;
                        }
                        let diff = (normal.aas_dot(v4) - dist) as f64;
                        if diff < -0.1 || diff > 0.1 {
                            continue;
                        }
                        // project both edges into the plane: x along the
                        // edge, y up (gravity is vertical, so y is z)
                        let ort = invgravity.aas_cross(normal);
                        let ortdot = ort.aas_dot(ort);
                        let mut y1 = v1[2];
                        let mut y2 = v2[2];
                        let mut y3 = v3[2];
                        let mut y4 = v4[2];
                        let mut x1 = v1.aas_dot(ort) / ortdot;
                        let mut x2 = v2.aas_dot(ort) / ortdot;
                        let mut x3 = v3.aas_dot(ort) / ortdot;
                        let mut x4 = v4.aas_dot(ort) / ortdot;
                        if x1 > x2 {
                            std::mem::swap(&mut x1, &mut x2);
                            std::mem::swap(&mut y1, &mut y2);
                            std::mem::swap(&mut v1, &mut v2);
                        }
                        if x3 > x4 {
                            std::mem::swap(&mut x3, &mut x4);
                            std::mem::swap(&mut y3, &mut y4);
                            std::mem::swap(&mut v3, &mut v4);
                        }
                        // no overlap along the edge direction
                        if x2 <= x3 || x4 <= x1 {
                            continue;
                        }
                        let (dist1, dist2, p1area1, p2area1, p1area2, p2area2);
                        let (fx1, fx2, fx3, fx4) = (x1 as f64, x2 as f64, x3 as f64, x4 as f64);
                        if (fx1 - 0.5 < fx3 && fx4 < fx2 + 0.5) && (fx3 - 0.5 < fx1 && fx2 < fx4 + 0.5) {
                            // the edges overlap fully
                            dist1 = y3 - y1;
                            dist2 = y4 - y2;
                            p1area1 = v1;
                            p2area1 = v2;
                            p1area2 = v3;
                            p2area2 = v4;
                        } else {
                            // the start of the overlap
                            if fx1 > fx3 - 0.1 && fx1 < fx3 + 0.1 {
                                dist1 = y3 - y1;
                                p1area1 = v1;
                                p1area2 = v3;
                            } else if x1 < x3 {
                                let y = y1 + (x3 - x1) * (y2 - y1) / (x2 - x1);
                                dist1 = y3 - y;
                                let mut p = v3;
                                p[2] = y;
                                p1area1 = p;
                                p1area2 = v3;
                            } else {
                                let y = y3 + (x1 - x3) * (y4 - y3) / (x4 - x3);
                                dist1 = y - y1;
                                p1area1 = v1;
                                let mut p = v1;
                                p[2] = y;
                                p1area2 = p;
                            }
                            // the end of the overlap
                            if fx2 > fx4 - 0.1 && fx2 < fx4 + 0.1 {
                                dist2 = y4 - y2;
                                p2area1 = v2;
                                p2area2 = v4;
                            } else if x2 < x4 {
                                let y = y3 + (x2 - x3) * (y4 - y3) / (x4 - x3);
                                dist2 = y - y2;
                                p2area1 = v2;
                                let mut p = v2;
                                p[2] = y;
                                p2area2 = p;
                            } else {
                                let y = y1 + (x4 - x1) * (y2 - y1) / (x2 - x1);
                                dist2 = y4 - y;
                                let mut p = v4;
                                p[2] = y;
                                p2area1 = p;
                                p2area2 = v4;
                            }
                        }
                        // nearly equal heights at both ends: use the middle
                        let (start, end);
                        if dist1 > dist2 - 1.0 && dist1 < dist2 + 1.0 {
                            dist = dist1;
                            start = (p1area1 + p2area1) * 0.5;
                            end = (p1area2 + p2area2) * 0.5;
                        } else if dist1 < dist2 {
                            dist = dist1;
                            start = p1area1;
                            end = p1area2;
                        } else {
                            dist = dist2;
                            start = p2area1;
                            end = p2area2;
                        }
                        // length of the overlapping part
                        let length = (p2area2 - p1area2).aas_length();
                        if groundface1.faceflags & FACE_GROUND != 0 {
                            if dist < ground_bestdist || (dist < ground_bestdist + 1.0 && length > ground_bestlength) {
                                ground_bestdist = dist;
                                ground_bestlength = length;
                                ground_foundreach = true;
                                ground_bestarea2groundedgenum = edge1num;
                                ground_beststart = start;
                                ground_bestnormal = normal;
                                ground_bestend = end;
                            }
                        } else if dist < water_bestdist || (dist < water_bestdist + 1.0 && length > water_bestlength) {
                            water_bestdist = dist;
                            water_bestlength = length;
                            water_foundreach = true;
                            water_bestarea2groundedgenum = edge1num;
                            water_beststart = start;
                            water_bestnormal = normal;
                            water_bestend = end;
                        }
                    }
                }
            }
        }
        // (swim reachabilities were handled before this is called)

        // a step up no higher than the maximum step height (this also
        // catches equal floor heights)
        if ground_foundreach && ground_bestdist >= 0.0 && ground_bestdist < self.settings.phys_maxstep {
            let mut traveltime = 0u16;
            if !self.area_crouch(area1num) && self.area_crouch(area2num) {
                traveltime = add_traveltime(traveltime, self.settings.rs_startcrouch);
            }
            let r = LReachability {
                areanum: area2num,
                facenum: 0,
                edgenum: ground_bestarea2groundedgenum,
                start: ma64(ground_beststart, INSIDEUNITS_WALKSTART, ground_bestnormal),
                end: ground_bestend.aas_ma(INSIDEUNITS_WALKEND, ground_bestnormal),
                traveltype: TRAVEL_WALK,
                traveltime,
                next: NIL,
            };
            if !self.r_add_reach(area1num, r) {
                return false;
            }
            self.reach.counts.step += 1;
            return true;
        }

        // a water jump: higher than a step with liquid deep enough below
        // the ledge
        if water_foundreach {
            let mut testpoint = water_bestend.aas_ma(-INSIDEUNITS, water_bestnormal);
            testpoint[2] -= self.settings.phys_maxwaterjump;
            let testarea = self.point_area_num(testpoint);
            if self.r_settings(testarea).areaflags & AREA_LIQUID != 0
                // not from far below the surface
                && water_bestdist < self.settings.phys_maxwaterjump + 24.0
                // no water jumps from or to crouch areas
                && self.r_settings(area1num).presencetype & PRESENCE_NORMAL != 0
                && self.r_settings(area2num).presencetype & PRESENCE_NORMAL != 0
            {
                let r = LReachability {
                    areanum: area2num,
                    facenum: 0,
                    edgenum: water_bestarea2groundedgenum,
                    start: water_beststart,
                    end: water_bestend.aas_ma(INSIDEUNITS_WATERJUMP, water_bestnormal),
                    traveltype: TRAVEL_WATERJUMP,
                    traveltime: to_traveltime(self.settings.rs_waterjump as f64),
                    next: NIL,
                };
                if !self.r_add_reach(area1num, r) {
                    return false;
                }
                self.reach.counts.waterjump += 1;
                return true;
            }
        }

        // a barrier jump: higher than a step, lower than the barrier
        // height, with at most a thin layer of water to jump from
        if ground_foundreach
            && ground_bestdist > 0.0
            && ground_bestdist < self.settings.phys_maxbarrier
            && (!water_foundreach || (ground_bestdist - water_bestdist < 16.0))
            && !self.area_crouch(area1num)
            && !self.area_crouch(area2num)
        {
            let r = LReachability {
                areanum: area2num,
                facenum: 0,
                edgenum: ground_bestarea2groundedgenum,
                start: ma64(ground_beststart, INSIDEUNITS_WALKSTART, ground_bestnormal),
                end: ground_bestend.aas_ma(INSIDEUNITS_WALKEND, ground_bestnormal),
                traveltype: TRAVEL_BARRIERJUMP,
                traveltime: to_traveltime(self.settings.rs_barrierjump as f64),
                next: NIL,
            };
            if !self.r_add_reach(area1num, r) {
                return false;
            }
            self.reach.counts.barrier += 1;
            return true;
        }

        // going down: a walk if it is no deeper than a step (so it can be
        // stepped back up), otherwise a walk off ledge
        if ground_foundreach && ground_bestdist < 0.0 {
            if ground_bestdist > -self.settings.phys_maxstep {
                let r = LReachability {
                    areanum: area2num,
                    facenum: 0,
                    edgenum: ground_bestarea2groundedgenum,
                    start: ma64(ground_beststart, INSIDEUNITS_WALKSTART, ground_bestnormal),
                    end: ground_bestend.aas_ma(INSIDEUNITS_WALKEND, ground_bestnormal),
                    traveltype: TRAVEL_WALK,
                    traveltime: 1,
                    next: NIL,
                };
                if !self.r_add_reach(area1num, r) {
                    return false;
                }
                self.reach.counts.walk += 1;
                return true;
            }
            if self.settings.rs_maxfallheight == 0.0 || ground_bestdist.abs() < self.settings.rs_maxfallheight {
                // the fall path must be free of solids
                ground_bestend = ground_bestend.aas_ma(INSIDEUNITS, ground_bestnormal);
                let mut start = ground_bestend;
                start[2] = ground_beststart[2];
                let mut end = ground_bestend;
                end[2] += 4.0;
                let mut trace = self.trace_client_bbox(imp, start, end, PRESENCE_NORMAL, -1);
                if trace.startsolid == 0 && trace.fraction >= 1.0 {
                    // and must end in area 2
                    trace.endpos[2] += 1.0;
                    if self.point_area_num(trace.endpos) == area2num {
                        // never through a cluster portal
                        let (areas, _) = self.trace_areas(start, end, 10);
                        if !areas.iter().any(|&a| self.area_cluster_portal(a)) {
                            let gravity = self.settings.phys_gravity;
                            let mut traveltime = to_traveltime(
                                self.settings.rs_startwalkoffledge as f64
                                    + ground_bestdist.abs() as f64 * 50.0 / gravity as f64,
                            );
                            // fall damage unless landing in liquid or on a
                            // jump pad
                            if !self.area_swim(area2num) && !self.area_jump_pad(area2num) {
                                if self.fall_delta(ground_bestdist) > self.settings.phys_falldelta5 {
                                    traveltime = add_traveltime(traveltime, self.settings.rs_falldamage5);
                                }
                                if self.fall_delta(ground_bestdist) > self.settings.phys_falldelta10 {
                                    traveltime = add_traveltime(traveltime, self.settings.rs_falldamage10);
                                }
                            }
                            let r = LReachability {
                                areanum: area2num,
                                facenum: 0,
                                edgenum: ground_bestarea2groundedgenum,
                                start: ground_beststart,
                                end: ground_bestend,
                                traveltype: TRAVEL_WALKOFFLEDGE,
                                traveltime,
                                next: NIL,
                            };
                            if !self.r_add_reach(area1num, r) {
                                return false;
                            }
                            self.reach.counts.walkoffledge += 1;
                            // no weapon jump here: it would get in the way
                            // of other reachabilities such as ladders
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// One of the two "would the bot just land on the floor here" checks of
    /// [`Self::reachability_jump`]: a box dropped from `teststart` must not
    /// land on standable, non-hazardous ground within barrier height.
    /// `None` means the jump is rejected.
    fn r_jump_gap_check(&mut self, imp: &mut dyn BotImport, teststart: Vec3) -> Option<()> {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut testend = teststart;
        testend[2] -= 100.0;
        let trace = self.trace_client_bbox(imp, teststart, testend, PRESENCE_NORMAL, -1);
        if trace.startsolid != 0 {
            return None;
        }
        if trace.fraction < 1.0 {
            let plane = self.r_plane(trace.planenum);
            if (plane.normal.aas_dot(up) as f64) >= 0.7
                && imp.point_contents(trace.endpos) & (CONTENTS_LAVA | CONTENTS_SLIME) == 0
                && teststart[2] - trace.endpos[2] <= self.settings.phys_maxbarrier
            {
                return None;
            }
        }
        Some(())
    }

    /// `AAS_Reachability_Jump`: a jump (or walk off ledge) across a gap
    /// between the closest ground edges of two areas, verified with a
    /// movement prediction. Returns false even when one was created, as C
    /// does, so the other tests still run for the pair.
    pub fn reachability_jump(&mut self, imp: &mut dyn BotImport, area1num: i32, area2num: i32) -> bool {
        if !self.area_grounded(area1num) || !self.area_grounded(area2num) {
            return false;
        }
        if self.area_crouch(area1num) || self.area_crouch(area2num) {
            return false;
        }
        let area1 = self.areas[area1num as usize];
        let area2 = self.areas[area2num as usize];
        let phys_jumpvel = self.settings.phys_jumpvel;
        let maxjumpdistance = 2.0 * self.max_jump_distance(phys_jumpvel);
        let maxjumpheight = self.max_jump_height(phys_jumpvel);
        for i in 0..2 {
            if area1.mins[i] > area2.maxs[i] + maxjumpdistance {
                return false;
            }
            if area1.maxs[i] < area2.mins[i] - maxjumpdistance {
                return false;
            }
        }
        if area2.mins[2] > area1.maxs[2] + maxjumpheight {
            return false;
        }
        let mut bestdist = 999999.0f32;
        // ioq3 fix: zero instead of uninitialized
        let mut beststart = Vec3::ZERO;
        let mut beststart2 = Vec3::ZERO;
        let mut bestend = Vec3::ZERO;
        let mut bestend2 = Vec3::ZERO;
        for i in 0..area1.numfaces {
            let face1 = self.r_face(self.r_faceindex(area1.firstface + i));
            if face1.faceflags & FACE_GROUND == 0 {
                continue;
            }
            for j in 0..area2.numfaces {
                let face2 = self.r_face(self.r_faceindex(area2.firstface + j));
                if face2.faceflags & FACE_GROUND == 0 {
                    continue;
                }
                for k in 0..face1.numedges {
                    let edge1 = self.r_edge(self.r_edgeindex(face1.firstedge + k));
                    for l in 0..face2.numedges {
                        let edge2 = self.r_edge(self.r_edgeindex(face2.firstedge + l));
                        let v1 = self.r_vert(edge1.v[0]);
                        let v2 = self.r_vert(edge1.v[1]);
                        let v3 = self.r_vert(edge2.v[0]);
                        let v4 = self.r_vert(edge2.v[1]);
                        let plane1 = self.r_plane(face1.planenum);
                        let plane2 = self.r_plane(face2.planenum);
                        bestdist = closest_edge_points(
                            v1,
                            v2,
                            v3,
                            v4,
                            &plane1,
                            &plane2,
                            &mut beststart,
                            &mut bestend,
                            &mut beststart2,
                            &mut bestend2,
                            bestdist,
                        );
                    }
                }
            }
        }
        let beststart = vector_middle(beststart, beststart2);
        let bestend = vector_middle(bestend, bestend2);
        if !(bestdist > 4.0 && bestdist < maxjumpdistance) {
            return false;
        }
        let speed;
        let traveltype;
        if bestdist <= 48.0 && (beststart[2] - bestend[2]).abs() < 8.0 {
            // close and level: the bot can just walk across
            speed = 400.0f32;
            traveltype = TRAVEL_WALKOFFLEDGE;
        } else if let Some(s) = self.horizontal_velocity_for_jump(0.0, beststart, bestend) {
            speed = s * 1.2f32;
            traveltype = TRAVEL_WALKOFFLEDGE;
        } else {
            // no jump possible: no reachability
            let Some(s) = self.horizontal_velocity_for_jump(phys_jumpvel, beststart, bestend) else {
                return false;
            };
            speed = s * 1.05f32;
            traveltype = TRAVEL_JUMP;
            // reject jumps with hardly any horizontal distance
            let mut dir = bestend - beststart;
            dir[2] = 0.0;
            if dir.aas_length() < 10.0 {
                return false;
            }
        }
        // there must be a real gap just past the start and before the end
        let mut dir = bestend - beststart;
        dir.aas_normalize();
        let teststart = beststart.aas_ma(1.0, dir);
        if self.r_jump_gap_check(imp, teststart).is_none() {
            return false;
        }
        let teststart = bestend.aas_ma(-1.0, dir);
        if self.r_jump_gap_check(imp, teststart).is_none() {
            return false;
        }

        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut cmdmove = Vec3::ZERO;
        cmdmove[2] = if traveltype & TRAVELTYPE_MASK == TRAVEL_JUMP { self.settings.phys_jumpvel } else { 0.0 };
        let mut dir = bestend - beststart;
        dir[2] = 0.0;
        dir.aas_normalize();
        let sidewards = dir.aas_cross(up);
        let mut stopevent = SE_HITGROUND | SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE;
        if !self.area_cluster_portal(area1num) && !self.area_cluster_portal(area2num) {
            stopevent |= SE_TOUCHCLUSTERPORTAL;
        }
        // aim at the end point, then a bit to either side
        let mut testend = bestend;
        let mut landed = false;
        for i in 0..3 {
            testend = match i {
                1 => testend + sidewards,
                2 => bestend - sidewards,
                _ => bestend,
            };
            let mut dir = testend - beststart;
            dir[2] = 0.0;
            dir.aas_normalize();
            let velocity = dir * speed;
            let mv = self.predict_client_movement(
                imp,
                -1,
                beststart,
                PRESENCE_NORMAL,
                true,
                velocity,
                cmdmove,
                3,
                30,
                0.1,
                stopevent,
                0,
                false,
            );
            // the prediction must finish, stay out of slime and lava and
            // never cross a cluster portal
            if mv.frames >= 30 {
                return false;
            }
            if mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA) != 0 {
                return false;
            }
            if mv.stopevent & SE_TOUCHCLUSTERPORTAL != 0 {
                return false;
            }
            // it must land in area 2; trace back a little as the jump may
            // have rushed through the area
            let mut teststart = mv.endpos.aas_ma(-64.0, dir);
            teststart[2] += 1.0;
            let (areas, _) = self.trace_areas(mv.endpos, teststart, 10);
            if areas.contains(&area2num) {
                landed = true;
                break;
            }
        }
        if !landed {
            return false;
        }

        let mut dir = bestend - beststart;
        let height = dir[2];
        dir[2] = 0.0;
        let mut traveltime = if traveltype & TRAVELTYPE_MASK == TRAVEL_WALKOFFLEDGE && height > dir.aas_length() {
            to_traveltime(
                (self.settings.rs_startwalkoffledge + height * 50.0 / self.settings.phys_gravity) as f64,
            )
        } else {
            to_traveltime(
                (self.settings.rs_startjump
                    + vector_distance(bestend, beststart) * 240.0 / self.settings.phys_maxwalkvelocity)
                    as f64,
            )
        };
        if !self.area_jump_pad(area2num) {
            if self.fall_delta(beststart[2] - bestend[2]) > self.settings.phys_falldelta5 {
                traveltime = add_traveltime(traveltime, self.settings.rs_falldamage5);
            } else if self.fall_delta(beststart[2] - bestend[2]) > self.settings.phys_falldelta10 {
                traveltime = add_traveltime(traveltime, self.settings.rs_falldamage10);
            }
        }
        let r = LReachability {
            areanum: area2num,
            facenum: 0,
            edgenum: 0,
            start: beststart,
            end: bestend,
            traveltype,
            traveltime,
            next: NIL,
        };
        if !self.r_add_reach(area1num, r) {
            return false;
        }
        if traveltype & TRAVELTYPE_MASK == TRAVEL_JUMP {
            self.reach.counts.jump += 1;
        } else {
            self.reach.counts.walkoffledge += 1;
        }
        false
    }

    /// `AAS_Reachability_Ladder`: climbing between two areas whose ladder
    /// faces share an edge, getting off the top of a ladder, and jumping up
    /// to the bottom of one.
    pub fn reachability_ladder(&mut self, imp: &mut dyn BotImport, area1num: i32, area2num: i32) -> bool {
        if !self.area_ladder(area1num) || !self.area_ladder(area2num) {
            return false;
        }
        let up = Vec3::new(0.0, 0.0, 1.0);
        let phys_jumpvel = self.settings.phys_jumpvel;
        let maxjumpheight = self.max_jump_height(phys_jumpvel);
        let area1 = self.areas[area1num as usize];
        let area2 = self.areas[area2num as usize];

        // the pair of ladder faces with a shared edge and the largest areas
        let mut ladder: Option<(AasFace, AasFace)> = None;
        let mut ladderface1num = 0;
        let mut ladderface2num = 0;
        let mut bestface1area = -9999.0f32;
        let mut bestface2area = -9999.0f32;
        let mut sharededgenum = 0;
        for i in 0..area1.numfaces {
            let face1num = self.r_faceindex(area1.firstface + i);
            let face1 = self.r_face(face1num);
            if face1.faceflags & FACE_LADDER == 0 {
                continue;
            }
            for j in 0..area2.numfaces {
                let face2num = self.r_faceindex(area2.firstface + j);
                let face2 = self.r_face(face2num);
                if face2.faceflags & FACE_LADDER == 0 {
                    continue;
                }
                'edges: for k in 0..face1.numedges {
                    let edge1num = self.r_edgeindex(face1.firstedge + k);
                    for l in 0..face2.numedges {
                        let edge2num = self.r_edgeindex(face2.firstedge + l);
                        if edge1num.abs() == edge2num.abs() {
                            let face1area = self.face_area(face1num);
                            let face2area = self.face_area(face2num);
                            if face1area > bestface1area && face2area > bestface2area {
                                bestface1area = face1area;
                                bestface2area = face2area;
                                ladder = Some((face1, face2));
                                ladderface1num = face1num;
                                ladderface2num = face2num;
                                sharededgenum = edge1num;
                            }
                            break 'edges;
                        }
                    }
                }
            }
        }
        let Some((ladderface1, ladderface2)) = ladder else { return false };

        // the middle of the shared edge
        let sharededge = self.r_edge(sharededgenum);
        let firstv = (sharededgenum < 0) as usize;
        let v1 = self.r_vert(sharededge.v[firstv]);
        let v2 = self.r_vert(sharededge.v[1 - firstv]);
        let mut area1point = (v1 + v2) * 0.5;
        let mut area2point = area1point;
        let plane1 = self.r_plane(ladderface1.planenum ^ (ladderface1num < 0) as i32);
        let plane2 = self.r_plane(ladderface2.planenum ^ (ladderface2num < 0) as i32);
        // move the points well into the areas (32 is more than the bot's
        // half width of 16)
        let sharededgevec = v2 - v1;
        let mut dir = plane1.normal.aas_cross(sharededgevec);
        dir.aas_normalize();
        area1point = area1point.aas_ma(-32.0, dir);
        area2point = area2point.aas_ma(32.0, dir);

        // ioq3 fix: fabsf instead of the integer abs() of the original,
        // which truncated the dot products to 0 and made nearly every face
        // count as vertical
        let ladderface1vertical = (plane1.normal.aas_dot(up).abs() as f64) < 0.1;
        let ladderface2vertical = (plane2.normal.aas_dot(up).abs() as f64) < 0.1;
        // only vertical ladder faces have reachabilities
        if !ladderface1vertical && !ladderface2vertical {
            return false;
        }
        // two vertical ladder faces without a sharp corner between them
        // and a shared edge that isn't too steep: climb both ways
        if ladderface1vertical
            && ladderface2vertical
            && (plane1.normal.aas_dot(plane2.normal) as f64) > 0.7
            && (sharededgevec.aas_dot(up).abs() as f64) < 0.7
        {
            let r = LReachability {
                areanum: area2num,
                facenum: ladderface1num,
                edgenum: sharededgenum.abs(),
                start: area1point,
                end: area2point.aas_ma(-3.0, plane1.normal),
                traveltype: TRAVEL_LADDER,
                traveltime: 10,
                next: NIL,
            };
            if !self.r_add_reach(area1num, r) {
                return false;
            }
            self.reach.counts.ladder += 1;
            let r = LReachability {
                areanum: area1num,
                facenum: ladderface2num,
                edgenum: sharededgenum.abs(),
                start: area2point,
                end: area1point.aas_ma(-3.0, plane1.normal),
                traveltype: TRAVEL_LADDER,
                traveltime: 10,
                next: NIL,
            };
            if !self.r_add_reach(area2num, r) {
                return false;
            }
            self.reach.counts.ladder += 1;
            return true;
        }
        // the second face is also ground: climb off the top of the ladder,
        // and walk off the ledge back onto it
        if ladderface1vertical && ladderface2.faceflags & FACE_GROUND != 0 {
            let mut end = area2point;
            end[2] += 16.0;
            let end = end.aas_ma(-15.0, plane1.normal);
            let r = LReachability {
                areanum: area2num,
                facenum: ladderface1num,
                edgenum: sharededgenum.abs(),
                start: area1point,
                end,
                traveltype: TRAVEL_LADDER,
                traveltime: 10,
                next: NIL,
            };
            if !self.r_add_reach(area1num, r) {
                return false;
            }
            self.reach.counts.ladder += 1;
            let r = LReachability {
                areanum: area1num,
                facenum: ladderface2num,
                edgenum: sharededgenum.abs(),
                start: area2point,
                end: area1point,
                traveltype: TRAVEL_WALKOFFLEDGE,
                traveltime: 10,
                next: NIL,
            };
            if !self.r_add_reach(area2num, r) {
                return false;
            }
            self.reach.counts.walkoffledge += 1;
            return true;
        }
        if ladderface1vertical {
            // the lowest edge of the ladder face
            // ioq3 fix: zeroed instead of uninitialized x and y
            let mut lowestpoint = Vec3::new(0.0, 0.0, 99999.0);
            let mut lowestedgenum = 0;
            for i in 0..ladderface1.numedges {
                let edge1num = self.r_edgeindex(ladderface1.firstedge + i).abs();
                let edge1 = self.r_edge(edge1num);
                let v1 = self.r_vert(edge1.v[0]);
                let v2 = self.r_vert(edge1.v[1]);
                let mid = (v1 + v2) * 0.5;
                if mid[2] < lowestpoint[2] {
                    lowestpoint = mid;
                    lowestedgenum = edge1num;
                }
            }
            let plane1 = self.r_plane(ladderface1.planenum);
            // trace down from the middle of that edge (no entities)
            let mut start = lowestpoint.aas_ma(5.0, plane1.normal);
            let mut end = start;
            start[2] += 5.0;
            end[2] -= 100.0;
            let mut trace = self.trace_client_bbox(imp, start, end, PRESENCE_NORMAL, -1);
            trace.endpos[2] += 1.0;
            let area2num = self.point_area_num(trace.endpos);
            let area2 = self.areas[area2num as usize];
            let mut hasvertical = false;
            for i in 0..area2.numfaces {
                let face2 = self.r_face(self.r_faceindex(area2.firstface + i));
                if face2.faceflags & FACE_LADDER != 0 {
                    let plane2 = self.r_plane(face2.planenum);
                    // ioq3 fix: fabsf, see above
                    if (plane2.normal.aas_dot(up).abs() as f64) < 0.1 {
                        hasvertical = true;
                        break;
                    }
                }
            }
            // landing in another area without vertical ladder faces, with
            // no reachabilities between the two yet, and low enough to
            // jump back up
            if !hasvertical
                && area2num != area1num
                && !self.reachability_exists(area1num, area2num)
                && !self.reachability_exists(area2num, area1num)
                && start[2] - trace.endpos[2] < maxjumpheight
            {
                let r = LReachability {
                    areanum: area2num,
                    facenum: ladderface1num,
                    edgenum: lowestedgenum,
                    start: lowestpoint,
                    end: trace.endpos,
                    traveltype: TRAVEL_LADDER,
                    traveltime: 10,
                    next: NIL,
                };
                if !self.r_add_reach(area1num, r) {
                    return false;
                }
                self.reach.counts.ladder += 1;
                // jump to a point a little into and up the ladder
                let mut end = lowestpoint.aas_ma(-5.0, plane1.normal);
                end[2] += 10.0;
                let r = LReachability {
                    areanum: area1num,
                    facenum: ladderface1num,
                    edgenum: lowestedgenum,
                    start: trace.endpos,
                    end,
                    traveltype: TRAVEL_JUMP,
                    traveltime: 10,
                    next: NIL,
                };
                if !self.r_add_reach(area2num, r) {
                    return false;
                }
                self.reach.counts.jump += 1;
                return true;
            }
        }
        false
    }

    /// `AAS_TravelFlagsForTeam`: the `bot_notteam` key of an entity as
    /// travel flags.
    pub fn travel_flags_for_team(&self, ent: i32) -> i32 {
        match self.int_for_bsp_epair_key(ent, "bot_notteam") {
            Some(1) => TRAVELFLAG_NOTTEAM1,
            Some(2) => TRAVELFLAG_NOTTEAM2,
            _ => 0,
        }
    }

    /// The first BSP entity whose `key` equals `value`, optionally limited
    /// to one classname; 0 if none.
    fn r_find_entity(&self, classname: Option<&str>, key: &str, value: &str) -> i32 {
        let mut ent = self.next_bsp_entity(0);
        while ent != 0 {
            let class_ok = match classname {
                Some(c) => self.value_for_bsp_epair_key(ent, "classname").as_deref() == Some(c),
                None => true,
            };
            if class_ok && self.value_for_bsp_epair_key(ent, key).as_deref() == Some(value) {
                return ent;
            }
            ent = self.next_bsp_entity(ent);
        }
        0
    }

    /// `AAS_Reachability_Teleport`: teleporter reachabilities, from the
    /// teleporter areas a `trigger_teleport` (or a `trigger_multiple`
    /// aiming at a `target_teleporter`) touches to where the player lands
    /// after the destination.
    pub fn reachability_teleport(&mut self, imp: &mut dyn BotImport) {
        let mut ent = self.next_bsp_entity(0);
        while ent != 0 {
            let this = ent;
            ent = self.next_bsp_entity(ent);
            let Some(classname) = self.value_for_bsp_epair_key(this, "classname") else { continue };
            let (mins, maxs, origin, target);
            if classname == "trigger_multiple" {
                let model = self.value_for_bsp_epair_key(this, "model").unwrap_or_default();
                bot_print!(PRT_MESSAGE, "trigger_multiple model = \"{}\"\n", model);
                (mins, maxs, origin) = imp.bsp_model_mins_maxs_origin(model_number(&model), Vec3::ZERO);
                let Some(t) = self.value_for_bsp_epair_key(this, "target") else {
                    bot_print!(
                        PRT_ERROR,
                        "trigger_multiple at {:.0} {:.0} {:.0} without target\n",
                        origin[0],
                        origin[1],
                        origin[2]
                    );
                    continue;
                };
                let dest = self.r_find_entity(Some("target_teleporter"), "targetname", &t);
                if dest == 0 {
                    continue;
                }
                let Some(t) = self.value_for_bsp_epair_key(dest, "target") else {
                    bot_print!(PRT_ERROR, "target_teleporter without target\n");
                    continue;
                };
                target = t;
            } else if classname == "trigger_teleport" {
                let model = self.value_for_bsp_epair_key(this, "model").unwrap_or_default();
                bot_print!(PRT_MESSAGE, "trigger_teleport model = \"{}\"\n", model);
                (mins, maxs, origin) = imp.bsp_model_mins_maxs_origin(model_number(&model), Vec3::ZERO);
                let Some(t) = self.value_for_bsp_epair_key(this, "target") else {
                    bot_print!(
                        PRT_ERROR,
                        "trigger_teleport at {:.0} {:.0} {:.0} without target\n",
                        origin[0],
                        origin[1],
                        origin[2]
                    );
                    continue;
                };
                target = t;
            } else {
                continue;
            }
            // the destination is normally a misc_teleporter_dest, but any
            // entity with the target name will do
            let dest = self.r_find_entity(None, "targetname", &target);
            if dest == 0 {
                bot_print!(PRT_ERROR, "teleporter without misc_teleporter_dest ({})\n", target);
                continue;
            }
            let Some(mut destorigin) = self.vector_for_bsp_epair_key(dest, "origin") else {
                bot_print!(PRT_ERROR, "teleporter destination ({}) without origin\n", target);
                continue;
            };
            let mut area2num = self.point_area_num(destorigin);
            // unless it teleports into a teleporter or onto a jump pad,
            // predict where the player comes to rest
            if !self.area_teleporter(area2num) && !self.area_jump_pad(area2num) {
                let mut end = destorigin;
                end[2] -= 64.0;
                let trace = self.trace_client_bbox(imp, destorigin, end, PRESENCE_CROUCH, -1);
                if trace.startsolid != 0 {
                    bot_print!(PRT_ERROR, "teleporter destination ({}) in solid\n", target);
                    continue;
                }
                // (C also looks up the area at trace.endpos here; the
                // value is overwritten below, ioq3 removed it)
                let angle = self.float_for_bsp_epair_key(dest, "angle").unwrap_or(0.0);
                let velocity = if angle != 0.0 {
                    let (forward, _, _) = angle_vectors(Vec3::new(0.0, angle, 0.0));
                    forward * 400.0
                } else {
                    Vec3::ZERO
                };
                let mv = self.predict_client_movement(
                    imp,
                    -1,
                    destorigin,
                    PRESENCE_NORMAL,
                    false,
                    velocity,
                    Vec3::ZERO,
                    0,
                    30,
                    0.1,
                    SE_HITGROUND
                        | SE_ENTERWATER
                        | SE_ENTERSLIME
                        | SE_ENTERLAVA
                        | SE_HITGROUNDDAMAGE
                        | SE_TOUCHJUMPPAD
                        | SE_TOUCHTELEPORTER,
                    0,
                    false,
                );
                area2num = self.point_area_num(mv.endpos);
                if mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA) != 0 {
                    bot_print!(PRT_WARNING, "teleported into slime or lava at dest {}\n", target);
                }
                destorigin = mv.endpos;
            }
            let mins = origin + mins;
            let maxs = origin + maxs;
            let mid = (mins + maxs) * 0.5;
            let areas = self.r_client_bbox_areas(mins, maxs, PRESENCE_CROUCH);
            if areas.is_empty() {
                bot_print!(PRT_MESSAGE, "trigger_multiple not in any area\n");
            }
            let teamflags = self.travel_flags_for_team(this);
            for &area1num in &areas {
                if !self.area_teleporter(area1num) {
                    continue;
                }
                let r = LReachability {
                    areanum: area2num,
                    facenum: 0,
                    edgenum: 0,
                    start: mid,
                    end: destorigin,
                    traveltype: TRAVEL_TELEPORT | teamflags,
                    traveltime: to_traveltime(self.settings.rs_teleport as f64),
                    next: NIL,
                };
                if !self.r_add_reach(area1num, r) {
                    break;
                }
                self.reach.counts.teleport += 1;
            }
        }
    }

    /// `AAS_Reachability_Elevator`: `func_plat` reachabilities, from areas
    /// next to the plat in its bottom position to grounded areas next to
    /// it in its top position. The face number holds the model number and
    /// the edge number the plat height.
    pub fn reachability_elevator(&mut self, imp: &mut dyn BotImport) {
        let angles = Vec3::ZERO;
        let mut ent = self.next_bsp_entity(0);
        while ent != 0 {
            let this = ent;
            ent = self.next_bsp_entity(ent);
            let Some(classname) = self.value_for_bsp_epair_key(this, "classname") else { continue };
            if classname != "func_plat" {
                continue;
            }
            let Some(model) = self.value_for_bsp_epair_key(this, "model") else {
                bot_print!(PRT_ERROR, "func_plat without model\n");
                continue;
            };
            let modelnum = model_number(&model);
            if modelnum <= 0 {
                bot_print!(PRT_ERROR, "func_plat with invalid model number\n");
                continue;
            }
            // the origin is usually zero, with absolute mins and maxs
            let (mut mins, mut maxs, _) = imp.bsp_model_mins_maxs_origin(modelnum, angles);
            let origin = self.vector_for_bsp_epair_key(this, "origin").unwrap_or(Vec3::ZERO);
            // pos1 is the top position, pos2 the bottom
            let pos1 = origin;
            let mut pos2 = origin;
            let mut lip = self.float_for_bsp_epair_key(this, "lip").unwrap_or(0.0);
            if lip == 0.0 {
                lip = 8.0;
            }
            let mut height = self.float_for_bsp_epair_key(this, "height").unwrap_or(0.0);
            if height == 0.0 {
                height = (maxs[2] - mins[2]) - lip;
            }
            let mut speed = self.float_for_bsp_epair_key(this, "speed").unwrap_or(0.0);
            if speed == 0.0 {
                speed = 200.0;
            }
            pos2[2] -= height;
            // just above the plat in its bottom and top positions
            let mids = mins + maxs;
            let mut platbottom = pos2.aas_ma(0.5, mids);
            platbottom[2] = maxs[2] - (pos1[2] - pos2[2]) + 2.0;
            let mut plattop = pos2.aas_ma(0.5, mids);
            plattop[2] = maxs[2] + 2.0;
            for i in 0..3 {
                mins[i] -= 1.0;
                maxs[i] += 1.0;
            }
            let mids = (mins + maxs) * 0.5;
            let xvals = [mins[0], mids[0], maxs[0], mids[0], mins[0], maxs[0], maxs[0], mins[0]];
            let yvals = [mids[1], maxs[1], mids[1], mins[1], maxs[1], maxs[1], mins[1], mins[1]];
            // areas around the plat at the bottom
            for i in 0..9 {
                let mut bottomorg;
                let mut area1num;
                if i < 8 {
                    // a grounded or swim area beside the plat
                    bottomorg = Vec3::new(origin[0] + xvals[i], origin[1] + yvals[i], platbottom[2] + 16.0);
                    area1num = self.point_area_num(bottomorg);
                    let mut k = 0;
                    while k < 16 {
                        if area1num != 0 && (self.area_grounded(area1num) || self.area_swim(area1num)) {
                            break;
                        }
                        bottomorg[2] += 4.0;
                        area1num = self.point_area_num(bottomorg);
                        k += 1;
                    }
                    if k >= 16 {
                        continue;
                    }
                } else {
                    // on the plat itself
                    bottomorg = plattop;
                    bottomorg[2] += 24.0;
                    area1num = self.point_area_num(bottomorg);
                    if area1num == 0 {
                        continue;
                    }
                    bottomorg = platbottom;
                    bottomorg[2] += 24.0;
                }
                // areas around the plat at the top, stepping further out
                // each round (the bounds keep growing over all rounds, as
                // in C)
                let mut n = 0;
                while n < 3 {
                    for k in 0..3 {
                        mins[k] -= 4.0;
                        maxs[k] += 4.0;
                    }
                    let xvals_top = [mins[0], mids[0], maxs[0], mids[0], mins[0], maxs[0], maxs[0], mins[0]];
                    let yvals_top = [mids[1], maxs[1], mids[1], mins[1], maxs[1], maxs[1], mins[1], mins[1]];
                    for j in 0..8 {
                        let mut toporg =
                            Vec3::new(origin[0] + xvals_top[j], origin[1] + yvals_top[j], plattop[2] + 16.0);
                        let mut area2num = self.point_area_num(toporg);
                        let mut l = 0;
                        while l < 16 {
                            if area2num != 0 && (self.area_grounded(area2num) || self.area_swim(area2num)) {
                                let mut start = plattop;
                                start[2] += 32.0;
                                let mut end = toporg;
                                end[2] += 1.0;
                                let trace = self.trace_client_bbox(imp, start, end, PRESENCE_CROUCH, -1);
                                if trace.fraction >= 1.0 {
                                    break;
                                }
                            }
                            toporg[2] += 4.0;
                            area2num = self.point_area_num(toporg);
                            l += 1;
                        }
                        if l >= 16 {
                            continue;
                        }
                        if area2num == area1num {
                            continue;
                        }
                        if !self.area_grounded(area2num) {
                            continue;
                        }
                        if self.reachability_exists(area1num, area2num) {
                            continue;
                        }
                        // the start point, a bit out from the plat; skip it
                        // when it is still inside the plat bounds
                        let mut dir = bottomorg - platbottom;
                        dir.aas_normalize();
                        dir[0] = bottomorg[0] + 24.0 * dir[0];
                        dir[1] = bottomorg[1] + 24.0 * dir[1];
                        dir[2] = bottomorg[2];
                        let outside =
                            (0..3).any(|p| dir[p] < origin[p] + mins[p] || dir[p] > origin[p] + maxs[p]);
                        if !outside {
                            continue;
                        }
                        let r = LReachability {
                            areanum: area2num,
                            facenum: modelnum,
                            edgenum: height as i32,
                            start: dir,
                            end: toporg,
                            traveltype: TRAVEL_ELEVATOR | self.travel_flags_for_team(this),
                            traveltime: to_traveltime(
                                (self.settings.rs_startelevator + height * 100.0 / speed) as f64,
                            ),
                            next: NIL,
                        };
                        if !self.r_add_reach(area1num, r) {
                            continue;
                        }
                        // stop stepping outwards
                        n = 9999;
                        self.reach.counts.elevator += 1;
                    }
                    n += 1;
                }
            }
        }
    }

    /// `AAS_FindFaceReachabilities`: temporary links (not stored with any
    /// area) between the ground of every area and the polygon `facepoints`
    /// on `plane`: from the area onto the polygon when `towardsface`, else
    /// from the polygon into the area. Returns the head of the list.
    pub fn find_face_reachabilities(
        &mut self,
        imp: &mut dyn BotImport,
        facepoints: &[Vec3],
        plane: &AasPlane,
        towardsface: bool,
    ) -> i32 {
        let numpoints = facepoints.len();
        let mut lreachabilities = NIL;
        let mut bestfacenum = 0;
        let mut bestfaceplane: Option<AasPlane> = None;
        // ioq3 fix: zero instead of uninitialized
        let mut beststart = Vec3::ZERO;
        let mut beststart2 = Vec3::ZERO;
        let mut bestend = Vec3::ZERO;
        let mut bestend2 = Vec3::ZERO;
        let maxjump = 2.0 * self.max_jump_distance(self.settings.phys_jumpvel);
        for i in 1..self.r_numareas() {
            let area = self.areas[i as usize];
            // shortest distance between the polygon edges and the edges of
            // the area's ground faces
            let mut bestdist = 999999.0f32;
            for j in 0..area.numfaces {
                let facenum = self.r_faceindex(area.firstface + j);
                let face = self.r_face(facenum);
                if face.faceflags & FACE_GROUND == 0 {
                    continue;
                }
                let faceplane = self.r_plane(face.planenum);
                for k in 0..face.numedges {
                    let edge = self.r_edge(self.r_edgeindex(face.firstedge + k));
                    let v1 = self.r_vert(edge.v[0]);
                    let v2 = self.r_vert(edge.v[1]);
                    for l in 0..numpoints {
                        let v3 = facepoints[l];
                        let v4 = facepoints[(l + 1) % numpoints];
                        let dist = closest_edge_points(
                            v1,
                            v2,
                            v3,
                            v4,
                            &faceplane,
                            plane,
                            &mut beststart,
                            &mut bestend,
                            &mut beststart2,
                            &mut bestend2,
                            bestdist,
                        );
                        if dist < bestdist {
                            bestfacenum = facenum;
                            bestfaceplane = Some(faceplane);
                            bestdist = dist;
                        }
                    }
                }
            }
            if bestdist > 192.0 {
                continue;
            }
            beststart = vector_middle(beststart, beststart2);
            bestend = vector_middle(bestend, bestend2);
            if !towardsface {
                std::mem::swap(&mut beststart, &mut bestend);
            }
            let mut hordir = bestend - beststart;
            hordir[2] = 0.0;
            let hordist = hordir.aas_length();
            if hordist > maxjump {
                continue;
            }
            // not much higher up, not too far down
            if bestend[2] - 32.0 > beststart[2] {
                continue;
            }
            if bestend[2] < beststart[2] - 128.0 {
                continue;
            }
            // further away it must be possible to walk off
            if hordist > 32.0 && self.horizontal_velocity_for_jump(0.0, beststart, bestend).is_none() {
                continue;
            }
            beststart[2] += 1.0;
            bestend[2] += 1.0;
            let mut testpoint = if towardsface { bestend } else { beststart };
            testpoint[2] = 0.0;
            // ioq3 fix: no plane yet (no ground face seen) gives a height
            // of zero instead of a null pointer dereference
            if let Some(bp) = bestfaceplane {
                testpoint[2] = (bp.dist - bp.normal.aas_dot(testpoint)) / bp.normal[2];
            }
            // C passes the signed face number (out of bounds when
            // negative); the face itself is meant
            if !self.point_inside_face(bestfacenum.abs(), testpoint, 0.1) {
                // when not above each other, only go down
                if bestend[2] - 16.0 > beststart[2] {
                    continue;
                }
            }
            let Some(idx) = self.alloc_reachability() else { return lreachabilities };
            self.reach.heap[idx] = LReachability {
                areanum: i,
                facenum: 0,
                edgenum: 0,
                start: beststart,
                end: bestend,
                traveltype: 0,
                traveltime: 0,
                next: lreachabilities,
            };
            lreachabilities = idx as i32;
            self.permanent_line(imp, beststart, bestend, if towardsface { 1 } else { 2 });
        }
        lreachabilities
    }

    /// `AAS_Reachability_FuncBobbing`: rides on `func_bobbing` platforms,
    /// from areas next to one end of the movement to areas next to the
    /// other. The edge number holds the start and end positions along the
    /// axis (16 bits each), the face number the spawnflags and model.
    pub fn reachability_func_bobbing(&mut self, imp: &mut dyn BotImport) {
        let angles = Vec3::ZERO;
        let mut ent = self.next_bsp_entity(0);
        while ent != 0 {
            let this = ent;
            ent = self.next_bsp_entity(ent);
            let Some(classname) = self.value_for_bsp_epair_key(this, "classname") else { continue };
            if classname != "func_bobbing" {
                continue;
            }
            let mut height = self.float_for_bsp_epair_key(this, "height").unwrap_or(0.0);
            if height == 0.0 {
                height = 32.0;
            }
            let Some(model) = self.value_for_bsp_epair_key(this, "model") else {
                bot_print!(PRT_ERROR, "func_bobbing without model\n");
                continue;
            };
            let modelnum = model_number(&model);
            if modelnum <= 0 {
                bot_print!(PRT_ERROR, "func_bobbing with invalid model number\n");
                continue;
            }
            let origin = self.vector_for_bsp_epair_key(this, "origin").unwrap_or(Vec3::ZERO);
            let (mins, maxs, _) = imp.bsp_model_mins_maxs_origin(modelnum, angles);
            let mins = mins + origin;
            let maxs = maxs + origin;
            let mid = (mins + maxs) * 0.5;
            let origin = mid;
            let mut move_end = origin;
            let mut move_start = origin;
            let spawnflags = self.int_for_bsp_epair_key(this, "spawnflags").unwrap_or(0);
            let axis = if spawnflags & 1 != 0 {
                0
            } else if spawnflags & 2 != 0 {
                1
            } else {
                2
            };
            move_start[axis] -= height;
            move_end[axis] += height;

            // the top of the platform at both ends of its movement, raised
            // by the player's origin height
            let corners = |center: Vec3| -> [Vec3; 4] {
                let mut v = [center; 4];
                for p in v.iter_mut() {
                    p[2] += maxs[2] - mid[2];
                    p[2] += 24.0;
                }
                v[0][0] += maxs[0] - mid[0];
                v[0][1] += maxs[1] - mid[1];
                v[1][0] += maxs[0] - mid[0];
                v[1][1] += mins[1] - mid[1];
                v[2][0] += mins[0] - mid[0];
                v[2][1] += mins[1] - mid[1];
                v[3][0] += mins[0] - mid[0];
                v[3][1] += maxs[1] - mid[1];
                v
            };
            let start_edgeverts = corners(move_start);
            let start_plane = AasPlane { normal: Vec3::new(0.0, 0.0, 1.0), dist: start_edgeverts[0][2], kind: 0 };
            let end_edgeverts = corners(move_end);
            let end_plane = AasPlane { normal: Vec3::new(0.0, 0.0, 1.0), dist: end_edgeverts[0][2], kind: 0 };

            let mut move_start_top = move_start;
            move_start_top[2] += maxs[2] - mid[2] + 24.0;
            let mut move_end_top = move_end;
            move_end_top[2] += maxs[2] - mid[2] + 24.0;
            if self.point_area_num(move_start_top) == 0 {
                continue;
            }
            if self.point_area_num(move_end_top) == 0 {
                continue;
            }
            let teamflags = self.travel_flags_for_team(this);
            for i in 0..2 {
                let (firststartreach, firstendreach) = if i == 0 {
                    (
                        self.find_face_reachabilities(imp, &start_edgeverts, &start_plane, true),
                        self.find_face_reachabilities(imp, &end_edgeverts, &end_plane, false),
                    )
                } else {
                    (
                        self.find_face_reachabilities(imp, &end_edgeverts, &end_plane, true),
                        self.find_face_reachabilities(imp, &start_edgeverts, &start_plane, false),
                    )
                };
                // from every area at one end to every area at the other
                let mut startreach = firststartreach;
                while startreach != NIL {
                    let sr = startreach as usize;
                    let nextstartreach = self.reach.heap[sr].next;
                    let mut endreach = firstendreach;
                    while endreach != NIL {
                        let er = endreach as usize;
                        endreach = self.reach.heap[er].next;
                        let org = if i == 0 { move_start_top } else { move_end_top };
                        // move the start point just off the platform (this
                        // updates the shared link, as in C)
                        let srstart = self.reach.heap[sr].start;
                        let mut dir = srstart - org;
                        dir[2] = 0.0;
                        dir.aas_normalize();
                        let mut start = srstart.aas_ma(1.0, dir);
                        start[2] += 1.0;
                        let mut end = srstart.aas_ma(16.0, dir);
                        end[2] += 1.0;
                        let (areas, points) = self.trace_areas(start, end, 10);
                        if areas.is_empty() {
                            continue;
                        }
                        self.reach.heap[sr].start = if areas.len() > 1 { points[1] } else { end };
                        let srstart = self.reach.heap[sr].start;
                        let erend = self.reach.heap[er].end;
                        if self.point_area_num(srstart) == 0 {
                            continue;
                        }
                        if self.point_area_num(erend) == 0 {
                            continue;
                        }
                        let edgenum = if i == 0 {
                            ((move_start[axis] as i32) << 16) | ((move_end[axis] as i32) & 0x0000_ffff)
                        } else {
                            ((move_end[axis] as i32) << 16) | ((move_start[axis] as i32) & 0x0000_ffff)
                        };
                        let r = LReachability {
                            areanum: self.reach.heap[er].areanum,
                            facenum: (spawnflags << 16) | modelnum,
                            edgenum,
                            start: srstart,
                            end: erend,
                            traveltype: TRAVEL_FUNCBOB | teamflags,
                            traveltime: to_traveltime(self.settings.rs_funcbob as f64),
                            next: NIL,
                        };
                        // C doesn't check for a full heap here (and would
                        // crash); skip the link instead
                        let srarea = self.reach.heap[sr].areanum;
                        if !self.r_add_reach(srarea, r) {
                            continue;
                        }
                        self.reach.counts.funcbob += 1;
                    }
                    startreach = nextstartreach;
                }
                for first in [firststartreach, firstendreach] {
                    let mut r = first;
                    while r != NIL {
                        let next = self.reach.heap[r as usize].next;
                        self.free_reachability(r as usize);
                        r = next;
                    }
                }
                // only bobbing along the vertical axis gets the way back
                if spawnflags & 1 == 0 && spawnflags & 2 == 0 {
                    break;
                }
            }
        }
    }

    /// `AAS_Reachability_JumpPad`: jump pad reachabilities: where the push
    /// lands without steering, and the areas higher up that can be reached
    /// with air control.
    pub fn reachability_jump_pad(&mut self, imp: &mut dyn BotImport, vars: &mut LibVars) {
        let bot_visualizejumppads = vars.value("bot_visualizejumppads", "0") as i32;
        let mut ent = self.next_bsp_entity(0);
        // Both GPL bspc and ioquake3 leave the fast horizontal pad's entity -1
        // links in place on their early continue. Later overlapping triggers
        // therefore see only newly linked areas. Track membership locally so
        // this compiler bookkeeping does not consume the game's link heap.
        let mut linked_fast_pad_areas = std::collections::HashSet::new();
        'ents: while ent != 0 {
            let this = ent;
            ent = self.next_bsp_entity(ent);
            let Some(classname) = self.value_for_bsp_epair_key(this, "classname") else { continue };
            if classname != "trigger_push" {
                continue;
            }
            let Some((mut areastart, absmins, absmaxs, mut velocity)) = self.get_jump_pad_info(imp, this) else {
                continue;
            };
            // the areas the trigger brush is in
            let mut areas = self.r_client_bbox_areas(absmins, absmaxs, PRESENCE_CROUCH);
            areas.retain(|a| !linked_fast_pad_areas.contains(a));
            if !areas.iter().any(|&a| self.area_jump_pad(a)) {
                bot_print!(PRT_MESSAGE, "trigger_push not in any jump pad area\n");
                continue;
            }
            bot_print!(
                PRT_MESSAGE,
                "found a trigger_push with velocity {:.6} {:.6} {:.6}\n",
                velocity[0],
                velocity[1],
                velocity[2]
            );
            let teamflags = self.travel_flags_for_team(this);
            // with a horizontal push: where it lands without air control
            if velocity[0] != 0.0 || velocity[1] != 0.0 {
                let cmdmove = Vec3::ZERO;
                let mut mv = AasClientMove::default();
                let mut area2num = 0;
                let mut i = 0;
                while i < 20 {
                    mv = self.predict_client_movement(
                        imp,
                        -1,
                        areastart,
                        PRESENCE_NORMAL,
                        false,
                        velocity,
                        cmdmove,
                        0,
                        30,
                        0.1,
                        SE_HITGROUND
                            | SE_ENTERWATER
                            | SE_ENTERSLIME
                            | SE_ENTERLAVA
                            | SE_HITGROUNDDAMAGE
                            | SE_TOUCHJUMPPAD
                            | SE_TOUCHTELEPORTER,
                        0,
                        bot_visualizejumppads != 0,
                    );
                    area2num = mv.endarea;
                    // landing on the same pad: keep going from there
                    if !areas.iter().any(|&a| self.area_jump_pad(a) && a == area2num) {
                        break;
                    }
                    areastart = mv.endpos;
                    velocity = mv.velocity;
                    i += 1;
                }
                if area2num != 0 && i < 20 {
                    for &a in &areas {
                        if !self.area_jump_pad(a) {
                            continue;
                        }
                        if self.reachability_exists(a, area2num) {
                            continue;
                        }
                        // the face number holds the z velocity, the edge
                        // number the horizontal velocity
                        let r = LReachability {
                            areanum: area2num,
                            facenum: velocity[2] as i32,
                            edgenum: ((velocity[0] * velocity[0] + velocity[1] * velocity[1]) as f64).sqrt() as i32,
                            start: areastart,
                            end: mv.endpos,
                            traveltype: TRAVEL_JUMPPAD | teamflags,
                            traveltime: to_traveltime(self.settings.rs_jumppad as f64),
                            next: NIL,
                        };
                        if !self.r_add_reach(a, r) {
                            return;
                        }
                        self.reach.counts.jumppad += 1;
                    }
                }
            }
            if velocity[0].abs() > 100.0 || velocity[1].abs() > 100.0 {
                linked_fast_pad_areas.extend(areas);
                continue;
            }
            // areas reachable with air control
            for area2num in 1..self.r_numareas() {
                let visualize = false;
                // never back to one of the pad's own areas, and nothing
                // already reachable
                if areas
                    .iter()
                    .any(|&a| self.reachability_exists(a, area2num) || (self.area_jump_pad(a) && a == area2num))
                {
                    continue;
                }
                let area2 = self.areas[area2num as usize];
                for i in 0..area2.numfaces {
                    let face2num = self.r_faceindex(area2.firstface + i);
                    let face2 = self.r_face(face2num);
                    if face2.faceflags & FACE_GROUND == 0 {
                        continue;
                    }
                    let facecenter = self.face_center(face2num);
                    // only up
                    if facecenter[2] < areastart[2] {
                        continue;
                    }
                    let zvel = velocity[2];
                    let Some(speed) = self.horizontal_velocity_for_jump(zvel, areastart, facecenter) else {
                        continue;
                    };
                    if speed >= 150.0 {
                        continue;
                    }
                    let mut dir = facecenter - areastart;
                    dir[2] = 0.0;
                    dir.aas_normalize();
                    let cmdmove = dir * speed;
                    let mv = self.predict_client_movement(
                        imp,
                        -1,
                        areastart,
                        PRESENCE_NORMAL,
                        false,
                        velocity,
                        cmdmove,
                        30,
                        30,
                        0.1,
                        SE_ENTERWATER
                            | SE_ENTERSLIME
                            | SE_ENTERLAVA
                            | SE_HITGROUNDDAMAGE
                            | SE_TOUCHJUMPPAD
                            | SE_TOUCHTELEPORTER
                            | SE_HITGROUNDAREA,
                        area2num,
                        visualize,
                    );
                    // a finished prediction without hazards that lands in
                    // the area, on a jump pad or in a teleporter
                    if mv.frames < 30
                        && mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE) == 0
                        && mv.stopevent & (SE_HITGROUNDAREA | SE_TOUCHJUMPPAD | SE_TOUCHTELEPORTER) != 0
                    {
                        // never back onto the same pad
                        if areas.contains(&mv.endarea) {
                            continue;
                        }
                        for &a in &areas {
                            if !self.area_jump_pad(a) {
                                continue;
                            }
                            if self.reachability_exists(a, area2num) {
                                continue;
                            }
                            let r = LReachability {
                                areanum: mv.endarea,
                                facenum: velocity[2] as i32,
                                edgenum: ((cmdmove[0] * cmdmove[0] + cmdmove[1] * cmdmove[1]) as f64).sqrt() as i32,
                                start: areastart,
                                end: facecenter,
                                traveltype: TRAVEL_JUMPPAD | teamflags,
                                traveltime: to_traveltime(self.settings.rs_aircontrolledjumppad as f64),
                                next: NIL,
                            };
                            if !self.r_add_reach(a, r) {
                                break 'ents;
                            }
                            self.reach.counts.jumppad += 1;
                        }
                    }
                }
            }
        }
    }

    /// `AAS_Reachability_Grapple`: grapple hook reachabilities from the
    /// ground of area 1 to solid faces of a higher area 2 that the hook can
    /// stick to. Always returns false (several may be created).
    pub fn reachability_grapple(&mut self, imp: &mut dyn BotImport, area1num: i32, area2num: i32) -> bool {
        if !self.area_grounded(area1num) && !self.area_swim(area1num) {
            return false;
        }
        // not from a crouch area (C: AAS_AreaPresenceType)
        if self.r_settings(area1num).presencetype & PRESENCE_NORMAL == 0 {
            return false;
        }
        // swimming doesn't work right
        if self.area_swim(area1num) {
            return false;
        }
        let area1 = self.areas[area1num as usize];
        let area2 = self.areas[area2num as usize];
        if area2.maxs[2] < area1.mins[2] {
            return false;
        }
        let down = Vec3::new(0.0, 0.0, -1.0);
        let mut start = area1.center;
        // ioq3 fix: zero instead of uninitialized
        let mut areastart = Vec3::ZERO;
        if !self.area_swim(area1num) {
            let mut end = start;
            end[2] -= 1000.0;
            let trace = self.trace_client_bbox(imp, start, end, PRESENCE_CROUCH, -1);
            if trace.startsolid != 0 {
                return false;
            }
            areastart = trace.endpos;
        } else if imp.point_contents(start) & (CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER) == 0 {
            return false;
        }
        let mingrappleangle = 15.0f32;
        let mintan = (2.0 * std::f64::consts::PI * mingrappleangle as f64 / 360.0).tan();
        for i in 0..area2.numfaces {
            let face2num = self.r_faceindex(area2.firstface + i);
            let face2 = self.r_face(face2num);
            if face2.faceflags & FACE_SOLID == 0 {
                continue;
            }
            let faceplane = self.r_plane(face2.planenum);
            // the face must face the start point
            let v = self.r_vert(self.r_edge(self.r_edgeindex(face2.firstedge)).v[0]);
            let dir = v - areastart;
            if faceplane.normal.aas_dot(dir) > 0.0 {
                continue;
            }
            let facecenter = self.face_center(face2num);
            // only up, and only vertical or downward facing faces
            if facecenter[2] < areastart[2] + 64.0 {
                continue;
            }
            if faceplane.normal.aas_dot(down) < 0.0 {
                continue;
            }
            let mut dir = facecenter - areastart;
            let z = dir[2];
            dir[2] = 0.0;
            let hordist = dir.aas_length();
            if hordist == 0.0 {
                continue;
            }
            if hordist > 2000.0 {
                continue;
            }
            // steep enough
            if ((z / hordist) as f64) < mintan {
                continue;
            }
            start = facecenter;
            let end = facecenter.aas_ma(-500.0, faceplane.normal);
            let bsptrace = imp.trace(start, Vec3::ZERO, Vec3::ZERO, end, 0, CONTENTS_SOLID);
            // not into the sky, and the wall must be near the AAS face
            if bsptrace.surface.flags & SURF_SKY != 0 || bsptrace.fraction * 500.0 > 32.0 {
                continue;
            }
            // a full box from the ground to the hook point
            let mut dir = facecenter - areastart;
            dir.aas_normalize();
            start = areastart.aas_ma(4.0, dir);
            let end = bsptrace.endpos;
            let trace = self.trace_client_bbox(imp, start, end, PRESENCE_NORMAL, -1);
            let dir = trace.endpos - facecenter;
            if dir.aas_length() > 24.0 {
                continue;
            }
            // and down from there to safe ground
            start = trace.endpos;
            let mut end = trace.endpos;
            end[2] -= self.fall_damage_distance() as f32;
            let trace = self.trace_client_bbox(imp, start, end, PRESENCE_NORMAL, -1);
            if trace.fraction >= 1.0 {
                continue;
            }
            let areanum = self.point_area_num(trace.endpos);
            if self.r_settings(areanum).contents & (AREACONTENTS_SLIME | AREACONTENTS_LAVA) != 0 {
                continue;
            }
            if areanum == area1num {
                continue;
            }
            if self.reachability_exists(area1num, areanum) {
                continue;
            }
            if !self.area_grounded(areanum) {
                continue;
            }
            // never through a cluster portal
            let (areas, _) = self.trace_areas(areastart, bsptrace.endpos, 20);
            if areas.len() >= 20 {
                continue;
            }
            if areas.iter().any(|&a| self.r_settings(a).contents & AREACONTENTS_CLUSTERPORTAL != 0) {
                continue;
            }
            let end = bsptrace.endpos;
            let r = LReachability {
                areanum,
                facenum: face2num,
                edgenum: 0,
                start: areastart,
                end,
                traveltype: TRAVEL_GRAPPLEHOOK,
                traveltime: to_traveltime(
                    self.settings.rs_startgrapple as f64 + (end - areastart).aas_length() as f64 * 0.25,
                ),
                next: NIL,
            };
            if !self.r_add_reach(area1num, r) {
                return false;
            }
            self.reach.counts.grapple += 1;
        }
        false
    }

    /// `AAS_SetWeaponJumpAreaFlags`: marks the areas of the important items
    /// and all jump pad areas as weapon jump targets.
    pub fn set_weapon_jump_area_flags(&mut self, imp: &mut dyn BotImport) {
        const CLASSES: [&str; 12] = [
            "item_armor_body",
            "item_armor_combat",
            "item_health_mega",
            "weapon_grenadelauncher",
            "weapon_rocketlauncher",
            "weapon_lightning",
            "weapon_plasmagun",
            "weapon_railgun",
            "weapon_bfg",
            "item_quad",
            "item_regen",
            "item_invulnerability",
        ];
        let mins = Vec3::new(-15.0, -15.0, -15.0);
        let maxs = Vec3::new(15.0, 15.0, 15.0);
        let mut weaponjumpareas = 0;
        let mut ent = self.next_bsp_entity(0);
        while ent != 0 {
            let this = ent;
            ent = self.next_bsp_entity(ent);
            let Some(classname) = self.value_for_bsp_epair_key(this, "classname") else { continue };
            if !CLASSES.contains(&classname.as_str()) {
                continue;
            }
            let Some(mut origin) = self.vector_for_bsp_epair_key(this, "origin") else { continue };
            let spawnflags = self.int_for_bsp_epair_key(this, "spawnflags").unwrap_or(0);
            // items that aren't suspended drop to the floor
            if spawnflags & 1 == 0 {
                match self.drop_to_floor(imp, origin, mins, maxs) {
                    Some(o) => origin = o,
                    None => bot_print!(
                        PRT_MESSAGE,
                        "{} in solid at ({:.1} {:.1} {:.1})\n",
                        classname,
                        origin[0],
                        origin[1],
                        origin[2]
                    ),
                }
            }
            let (areanum, _) = self.best_reachable_area(imp, origin, mins, maxs);
            self.areasettings[areanum as usize].areaflags |= AREA_WEAPONJUMP;
            weaponjumpareas += 1;
        }
        for i in 1..self.areasettings.len() {
            if self.areasettings[i].contents & AREACONTENTS_JUMPPAD != 0 {
                self.areasettings[i].areaflags |= AREA_WEAPONJUMP;
                weaponjumpareas += 1;
            }
        }
        bot_print!(PRT_MESSAGE, "{} weapon jump areas\n", weaponjumpareas);
    }

    /// `AAS_Reachability_WeaponJump`: a rocket jump from the ground of
    /// area 1 up onto a ground face of area 2, when area 2 is marked as a
    /// weapon jump target. (BFG jumps are disabled in C, as here.)
    pub fn reachability_weapon_jump(&mut self, imp: &mut dyn BotImport, area1num: i32, area2num: i32) -> bool {
        let visualize = false;
        if !self.area_grounded(area1num) || self.area_swim(area1num) {
            return false;
        }
        if !self.area_grounded(area2num) {
            return false;
        }
        if self.r_settings(area2num).areaflags & AREA_WEAPONJUMP == 0 {
            return false;
        }
        let area1 = self.areas[area1num as usize];
        let area2 = self.areas[area2num as usize];
        if area2.maxs[2] < area1.mins[2] {
            return false;
        }
        let start = area1.center;
        let mut end = start;
        end[2] -= 1000.0;
        let trace = self.trace_client_bbox(imp, start, end, PRESENCE_CROUCH, -1);
        if trace.startsolid != 0 {
            return false;
        }
        let areastart = trace.endpos;
        for i in 0..area2.numfaces {
            let face2num = self.r_faceindex(area2.firstface + i);
            let face2 = self.r_face(face2num);
            if face2.faceflags & FACE_GROUND == 0 {
                continue;
            }
            let facecenter = self.face_center(face2num);
            if facecenter[2] < areastart[2] + 64.0 {
                continue;
            }
            // only the rocket jump (n = 0 of the C loop)
            let zvel = self.rocket_jump_z_velocity(imp, areastart);
            let Some(speed) = self.horizontal_velocity_for_jump(zvel, areastart, facecenter) else { continue };
            if speed >= 300.0 {
                continue;
            }
            let mut dir = facecenter - areastart;
            dir[2] = 0.0;
            dir.aas_normalize();
            let cmdmove = dir * speed;
            let velocity = Vec3::new(0.0, 0.0, zvel);
            let mv = self.predict_client_movement(
                imp,
                -1,
                areastart,
                PRESENCE_NORMAL,
                true,
                velocity,
                cmdmove,
                30,
                30,
                0.1,
                SE_ENTERWATER
                    | SE_ENTERSLIME
                    | SE_ENTERLAVA
                    | SE_HITGROUNDDAMAGE
                    | SE_TOUCHJUMPPAD
                    | SE_HITGROUND
                    | SE_HITGROUNDAREA,
                area2num,
                visualize,
            );
            if mv.frames < 30
                && mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE) == 0
                && mv.stopevent & (SE_HITGROUNDAREA | SE_TOUCHJUMPPAD) != 0
            {
                let r = LReachability {
                    areanum: area2num,
                    facenum: 0,
                    edgenum: 0,
                    start: areastart,
                    end: facecenter,
                    traveltype: TRAVEL_ROCKETJUMP,
                    traveltime: to_traveltime(self.settings.rs_rocketjump as f64),
                    next: NIL,
                };
                if !self.r_add_reach(area1num, r) {
                    return false;
                }
                self.reach.counts.rocketjump += 1;
                return true;
            }
        }
        false
    }

    /// `AAS_Reachability_WalkOffLedge`: extra walk off ledge reachabilities
    /// from the edges of the area's ground faces that border a drop.
    pub fn reachability_walk_off_ledge(&mut self, imp: &mut dyn BotImport, areanum: i32) {
        if !self.area_grounded(areanum) || self.area_swim(areanum) {
            return;
        }
        let area = self.areas[areanum as usize];
        for i in 0..area.numfaces {
            let face1num = self.r_faceindex(area.firstface + i);
            let face1 = self.r_face(face1num);
            if face1.faceflags & FACE_GROUND == 0 {
                continue;
            }
            for k in 0..face1.numedges {
                let edge1num = self.r_edgeindex(face1.firstedge + k);
                // a non-ground face of the area using the same edge
                for j in 0..area.numfaces {
                    let face2num = self.r_faceindex(area.firstface + j);
                    let face2 = self.r_face(face2num);
                    if face2.faceflags & FACE_GROUND != 0 {
                        continue;
                    }
                    for l in 0..face2.numedges {
                        let edge2num = self.r_edgeindex(face2.firstedge + l);
                        if edge1num.abs() != edge2num.abs() {
                            continue;
                        }
                        let otherareanum = if face2.frontarea == areanum { face2.backarea } else { face2.frontarea };
                        let area2 = self.areas[otherareanum as usize];
                        // a grounded area beyond: only go on if there is a
                        // gap at the shared edge
                        if self.r_settings(otherareanum).areaflags & AREA_GROUNDED != 0 {
                            let mut gap = false;
                            for n in 0..area2.numfaces {
                                let face3num = self.r_faceindex(area2.firstface + n);
                                if face3num.abs() == face2num.abs() {
                                    continue;
                                }
                                let face3 = self.r_face(face3num);
                                let mut found = false;
                                for m in 0..face3.numedges {
                                    let edge3num = self.r_edgeindex(face3.firstedge + m);
                                    if edge3num.abs() == edge1num.abs() {
                                        gap = if face3.faceflags & FACE_SOLID == 0 {
                                            true
                                        } else {
                                            // a ground face continues the
                                            // floor; other cases count as
                                            // a gap
                                            face3.faceflags & FACE_GROUND == 0
                                        };
                                        found = true;
                                        break;
                                    }
                                }
                                if found {
                                    break;
                                }
                            }
                            if !gap {
                                break;
                            }
                        }
                        let edge = self.r_edge(edge1num);
                        let side = (edge1num < 0) as usize;
                        let v1 = self.r_vert(edge.v[side]);
                        let v2 = self.r_vert(edge.v[1 - side]);
                        let plane = self.r_plane(face1.planenum);
                        // a point just past the edge
                        let sharededgevec = v2 - v1;
                        let mut dir = plane.normal.aas_cross(sharededgevec);
                        dir.aas_normalize();
                        let mut mid = (v1 + v2) * 0.5;
                        mid = mid.aas_ma(8.0, dir);
                        let mut testend = mid;
                        testend[2] -= 1000.0;
                        let trace = self.trace_client_bbox(imp, mid, testend, PRESENCE_CROUCH, -1);
                        if trace.startsolid != 0 {
                            break;
                        }
                        let reachareanum = self.point_area_num(trace.endpos);
                        if reachareanum == areanum {
                            break;
                        }
                        if self.reachability_exists(areanum, reachareanum) {
                            break;
                        }
                        if !self.area_grounded(reachareanum) && !self.area_swim(reachareanum) {
                            break;
                        }
                        if self.r_settings(reachareanum).contents & (AREACONTENTS_SLIME | AREACONTENTS_LAVA) != 0 {
                            break;
                        }
                        // never through a cluster portal
                        let (areas, _) = self.trace_areas(mid, testend, 10);
                        if areas.iter().any(|&a| self.area_cluster_portal(a)) {
                            break;
                        }
                        let fall = mid[2] - trace.endpos[2];
                        if self.settings.rs_maxfallheight != 0.0 && fall.abs() > self.settings.rs_maxfallheight {
                            break;
                        }
                        let gravity = self.settings.phys_gravity;
                        let mut traveltime = to_traveltime(
                            self.settings.rs_startwalkoffledge as f64 + fall.abs() as f64 * 50.0 / gravity as f64,
                        );
                        if !self.area_swim(reachareanum) && !self.area_jump_pad(reachareanum) {
                            if self.fall_delta(fall) > self.settings.phys_falldelta5 {
                                traveltime = add_traveltime(traveltime, self.settings.rs_falldamage5);
                            } else if self.fall_delta(fall) > self.settings.phys_falldelta10 {
                                traveltime = add_traveltime(traveltime, self.settings.rs_falldamage10);
                            }
                        }
                        let r = LReachability {
                            areanum: reachareanum,
                            facenum: 0,
                            edgenum: edge1num,
                            start: mid,
                            end: trace.endpos,
                            traveltype: TRAVEL_WALKOFFLEDGE,
                            traveltime,
                            next: NIL,
                        };
                        if !self.r_add_reach(areanum, r) {
                            break;
                        }
                        self.reach.counts.walkoffledge += 1;
                    }
                }
            }
        }
    }

    /// `AAS_StoreReachability`: copies the linked reachabilities into the
    /// `reachability` lump and sets each area's first/count.
    pub fn store_reachability(&mut self) {
        let mut reachability = Vec::with_capacity(self.reach.numlreachabilities.max(0) as usize + 10);
        // index 0 is the dummy
        reachability.push(AasReachability::default());
        for i in 0..self.areasettings.len() {
            let first = reachability.len() as i32;
            let mut num = 0;
            let mut r = self.reach.areareachability.get(i).copied().unwrap_or(NIL);
            while r != NIL {
                let l = self.reach.heap[r as usize];
                reachability.push(AasReachability {
                    areanum: l.areanum,
                    facenum: l.facenum,
                    edgenum: l.edgenum,
                    start: l.start,
                    end: l.end,
                    traveltype: l.traveltype,
                    traveltime: l.traveltime,
                });
                num += 1;
                r = l.next;
            }
            let s = &mut self.areasettings[i];
            s.firstreachablearea = first;
            s.numreachableareas = num;
        }
        self.reachability = reachability;
    }

    /// `AAS_ContinueInitReachability`: computes the reachabilities of the
    /// next batch of areas; called every frame while it returns true (not
    /// finished). The entity based reachabilities (jump pads, teleporters,
    /// elevators, bobbing platforms) and the extra walk off ledge
    /// reachabilities come last, then everything is stored.
    pub fn continue_init_reachability(&mut self, imp: &mut dyn BotImport, vars: &mut LibVars, _time: f32) -> bool {
        if !self.loaded {
            return false;
        }
        let numareas = self.r_numareas();
        if self.numreachabilityareas >= numareas + 2 {
            return false;
        }
        // area 0 is a dummy: starting at 1 is the first call
        if self.numreachabilityareas == 1 {
            bot_print!(PRT_MESSAGE, "calculating reachability...\n");
            self.reach.lastpercentage = 0;
            self.reach.framereachability = 2000.0;
            self.reach.reachability_delay = 1000.0;
        }
        let todo = self.numreachabilityareas + self.reach.framereachability as i32;
        let start_time = Instant::now();
        let mut i = self.numreachabilityareas;
        while i < numareas && i < todo {
            self.numreachabilityareas += 1;
            let contents_i = self.areasettings[i as usize].contents;
            // jump pad areas only get jump pad reachabilities
            if contents_i & AREACONTENTS_JUMPPAD == 0 {
                for j in 1..numareas {
                    if i == j {
                        continue;
                    }
                    // from teleporters and jump pads only to teleporters
                    // and jump pads
                    if contents_i & (AREACONTENTS_TELEPORTER | AREACONTENTS_JUMPPAD) != 0
                        && self.areasettings[j as usize].contents & (AREACONTENTS_TELEPORTER | AREACONTENTS_JUMPPAD)
                            == 0
                    {
                        continue;
                    }
                    if self.reachability_exists(i, j) {
                        continue;
                    }
                    if self.reachability_swim(imp, i, j) {
                        continue;
                    }
                    if self.reachability_equal_floor_height(i, j) {
                        continue;
                    }
                    if self.reachability_step_barrier_water_jump_walk_off_ledge(imp, i, j) {
                        continue;
                    }
                    if self.reachability_ladder(imp, i, j) {
                        continue;
                    }
                    if self.reachability_jump(imp, i, j) {
                        continue;
                    }
                }
                // no grapple or weapon jumps from teleporters or jump pads
                if contents_i & (AREACONTENTS_TELEPORTER | AREACONTENTS_JUMPPAD) == 0 {
                    for j in 1..numareas {
                        if i == j {
                            continue;
                        }
                        if self.reachability_exists(i, j) {
                            continue;
                        }
                        if self.reach.calcgrapplereach {
                            self.reachability_grapple(imp, i, j);
                        }
                        self.reachability_weapon_jump(imp, i, j);
                    }
                }
            }
            // (C `continue`s past these checks for jump pad and teleporter
            // areas)
            if contents_i & (AREACONTENTS_TELEPORTER | AREACONTENTS_JUMPPAD) == 0 {
                if start_time.elapsed().as_millis() as i64 > self.reach.reachability_delay as i32 as i64 {
                    break;
                }
                if self.numreachabilityareas * 1000 / numareas > self.reach.lastpercentage {
                    break;
                }
            }
            i += 1;
        }
        if self.numreachabilityareas == numareas {
            bot_print!(PRT_MESSAGE, "\r{:6.1}%", 100.0f32);
            bot_print!(PRT_MESSAGE, "\nplease wait while storing reachability...\n");
            self.numreachabilityareas += 1;
        } else if self.numreachabilityareas == numareas + 1 {
            // the last step
            for i in 1..numareas {
                if self.areasettings[i as usize].contents & AREACONTENTS_JUMPPAD != 0 {
                    continue;
                }
                self.reachability_walk_off_ledge(imp, i);
            }
            self.reachability_jump_pad(imp, vars);
            self.reachability_teleport(imp);
            self.reachability_elevator(imp);
            self.reachability_func_bobbing(imp);
            if cfg!(debug_assertions) {
                let c = self.reach.counts;
                for (n, name) in [
                    (c.swim, "swim"),
                    (c.equalfloor, "equal floor"),
                    (c.step, "step"),
                    (c.barrier, "barrier"),
                    (c.waterjump, "waterjump"),
                    (c.walkoffledge, "walkoffledge"),
                    (c.jump, "jump"),
                    (c.ladder, "ladder"),
                    (c.walk, "walk"),
                    (c.teleport, "teleport"),
                    (c.funcbob, "funcbob"),
                    (c.elevator, "elevator"),
                    (c.grapple, "grapple"),
                    (c.rocketjump, "rocketjump"),
                    (c.jumppad, "jumppad"),
                ] {
                    bot_print!(PRT_MESSAGE, "{:6} reach {}\n", n, name);
                }
            }
            self.store_reachability();
            self.shut_down_reachability_heap();
            self.reach.areareachability = Vec::new();
            self.numreachabilityareas += 1;
            bot_print!(PRT_MESSAGE, "calculating clusters...\n");
        } else {
            self.reach.lastpercentage = self.numreachabilityareas * 1000 / numareas;
            bot_print!(PRT_MESSAGE, "\r{:6.1}%", self.reach.lastpercentage as f32 / 10.0);
        }
        true
    }

    /// `AAS_InitReachability`: starts the reachability calculation if the
    /// file has no reachabilities (or `forcereachability` is set);
    /// otherwise marks it as done.
    pub fn init_reachability(&mut self, imp: &mut dyn BotImport, vars: &LibVars) {
        if !self.loaded {
            return;
        }
        if !self.reachability.is_empty() && vars.get_value("forcereachability") as i32 == 0 {
            self.numreachabilityareas = self.r_numareas() + 2;
            return;
        }
        self.reach.calcgrapplereach = vars.get_value("grapplereach") as i32 != 0;
        self.savefile = true;
        // area 0 is a dummy
        self.numreachabilityareas = 1;
        self.reach.counts = ReachCounts::default();
        self.setup_reachability_heap();
        self.reach.areareachability = vec![NIL; self.areas.len()];
        self.set_weapon_jump_area_flags(imp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world with one axis aligned box area (area 1) from `mins` to
    /// `maxs`, its six faces pointing out of it (the area is at the back
    /// of each face), the floor flagged as ground.
    pub(crate) fn box_world(mins: Vec3, maxs: Vec3) -> AasWorld {
        let mut w = AasWorld::default();
        let (x0, y0, z0) = (mins[0], mins[1], mins[2]);
        let (x1, y1, z1) = (maxs[0], maxs[1], maxs[2]);
        w.vertexes = vec![
            Vec3::ZERO,
            Vec3::new(x0, y0, z0), // 1
            Vec3::new(x1, y0, z0), // 2
            Vec3::new(x1, y1, z0), // 3
            Vec3::new(x0, y1, z0), // 4
            Vec3::new(x0, y0, z1), // 5
            Vec3::new(x1, y0, z1), // 6
            Vec3::new(x1, y1, z1), // 7
            Vec3::new(x0, y1, z1), // 8
        ];
        // planes in pairs: 2n facing out, 2n+1 its flip
        let planes_out = [
            (Vec3::new(0.0, 0.0, -1.0), -z0),
            (Vec3::new(0.0, 0.0, 1.0), z1),
            (Vec3::new(-1.0, 0.0, 0.0), -x0),
            (Vec3::new(1.0, 0.0, 0.0), x1),
            (Vec3::new(0.0, -1.0, 0.0), -y0),
            (Vec3::new(0.0, 1.0, 0.0), y1),
        ];
        for (n, d) in planes_out {
            w.planes.push(AasPlane { normal: n, dist: d, kind: 0 });
            w.planes.push(AasPlane { normal: -n, dist: -d, kind: 0 });
        }
        let quads: [[i32; 4]; 6] =
            [[1, 2, 3, 4], [5, 8, 7, 6], [1, 4, 8, 5], [2, 6, 7, 3], [1, 5, 6, 2], [4, 3, 7, 8]];
        w.edges.push(AasEdge::default());
        w.faces.push(AasFace::default());
        w.faceindex.clear();
        for (f, q) in quads.iter().enumerate() {
            let firstedge = w.edgeindex.len() as i32;
            for e in 0..4 {
                w.edges.push(AasEdge { v: [q[e], q[(e + 1) % 4]] });
                w.edgeindex.push(w.edges.len() as i32 - 1);
            }
            w.faces.push(AasFace {
                planenum: (f * 2) as i32,
                faceflags: if f == 0 { FACE_GROUND | FACE_SOLID } else { FACE_SOLID },
                numedges: 4,
                firstedge,
                frontarea: 0,
                backarea: 1,
            });
            w.faceindex.push(f as i32 + 1);
        }
        w.areas = vec![
            AasArea::default(),
            AasArea { areanum: 1, numfaces: 6, firstface: 0, mins, maxs, center: (mins + maxs) * 0.5 },
        ];
        w.areasettings = vec![
            AasAreaSettings::default(),
            AasAreaSettings { presencetype: PRESENCE_NORMAL, areaflags: AREA_GROUNDED, ..Default::default() },
        ];
        w.settings.phys_gravity = 800.0;
        w.settings.phys_maxvelocity = 320.0;
        w.settings.phys_jumpvel = 270.0;
        w.settings.rs_maxjumpfallheight = 450.0;
        w
    }

    #[test]
    fn face_area_and_volume_of_a_box() {
        let w = box_world(Vec3::new(0.0, 0.0, 0.0), Vec3::new(64.0, 32.0, 16.0));
        assert_eq!(w.face_area(1), 64.0 * 32.0);
        assert_eq!(w.face_area(-3), 16.0 * 32.0);
        assert_eq!(w.area_volume(1), 64.0 * 32.0 * 16.0);
        assert_eq!(w.area_ground_face_area(1), 64.0 * 32.0);
        assert_eq!(w.face_center(1), Vec3::new(32.0, 16.0, 0.0));
        assert_eq!(w.face_center(-2), Vec3::new(32.0, 16.0, 16.0));
    }

    #[test]
    fn jump_physics() {
        let w = box_world(Vec3::ZERO, Vec3::splat(8.0));
        // 0.5 * 800 * (270/800)^2
        assert!((w.max_jump_height(270.0) - 45.5625).abs() < 1e-3);
        assert_eq!(w.fall_damage_distance(), 187);
        // a fall from the no-damage height gives a delta of about 30
        assert!((w.fall_delta(-187.5) - 30.0).abs() < 0.01);
        let t = (450.0f64 / 400.0).sqrt() as f32;
        assert!((w.max_jump_distance(270.0) - 320.0 * (t + 270.0 / 800.0)).abs() < 1e-3);
    }

    #[test]
    fn area_flags() {
        let mut w = box_world(Vec3::ZERO, Vec3::splat(8.0));
        assert!(w.area_grounded(1));
        assert!(!w.area_swim(1) && !w.area_liquid(1) && !w.area_crouch(1));
        w.areasettings[1].presencetype = PRESENCE_CROUCH;
        w.areasettings[1].areaflags = AREA_LIQUID | AREA_LADDER;
        w.areasettings[1].contents = AREACONTENTS_LAVA
            | AREACONTENTS_SLIME
            | AREACONTENTS_JUMPPAD
            | AREACONTENTS_TELEPORTER
            | AREACONTENTS_CLUSTERPORTAL
            | AREACONTENTS_DONOTENTER;
        assert!(w.area_crouch(1) && w.area_swim(1) && w.area_liquid(1) && w.area_ladder(1));
        assert!(w.area_lava(1) && w.area_slime(1) && w.area_jump_pad(1) && w.area_teleporter(1));
        assert!(w.area_cluster_portal(1) && w.area_do_not_enter(1) && !w.area_grounded(1));
        assert_eq!(w.area_reachability(1), 0);
        assert_eq!(w.area_reachability(5), 0);
    }

    #[test]
    fn reachability_heap_and_store() {
        let mut w = box_world(Vec3::ZERO, Vec3::splat(8.0));
        w.areas.push(w.areas[1]);
        w.areasettings.push(w.areasettings[1]);
        w.setup_reachability_heap();
        w.reach.areareachability = vec![NIL; w.areas.len()];
        assert!(!w.reachability_exists(1, 2));
        let r = LReachability { areanum: 2, traveltype: TRAVEL_WALK, traveltime: 7, ..Default::default() };
        assert!(w.r_add_reach(1, r));
        assert!(w.r_add_reach(1, LReachability { areanum: 0, ..r }));
        assert!(w.r_add_reach(2, LReachability { areanum: 1, ..r }));
        assert!(w.reachability_exists(1, 2) && w.reachability_exists(2, 1));
        assert!(!w.reachability_exists(2, 2));
        assert_eq!(w.reach.numlreachabilities, 3);
        assert_eq!(w.area_lreachabilities(1).len(), 2);
        w.store_reachability();
        assert_eq!(w.reachability.len(), 4);
        assert_eq!(w.areasettings[1].firstreachablearea, 1);
        assert_eq!(w.areasettings[1].numreachableareas, 2);
        // newest first, as the C lists
        assert_eq!(w.reachability[1].areanum, 0);
        assert_eq!(w.reachability[2].areanum, 2);
        assert_eq!(w.areasettings[2].firstreachablearea, 3);
        assert_eq!(w.area_reachability(2), 1);
        // freeing returns links to the front of the free list
        let a = w.alloc_reachability().unwrap();
        w.free_reachability(a);
        assert_eq!(w.alloc_reachability(), Some(a));
        w.shut_down_reachability_heap();
        assert_eq!(w.alloc_reachability(), None);
    }

    #[test]
    fn closest_points_between_parallel_edges() {
        let ground = AasPlane { normal: Vec3::new(0.0, 0.0, 1.0), dist: 0.0, kind: 0 };
        let (mut s1, mut e1, mut s2, mut e2) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        let d = closest_edge_points(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(20.0, 0.0, 0.0),
            Vec3::new(20.0, 10.0, 0.0),
            &ground,
            &ground,
            &mut s1,
            &mut e1,
            &mut s2,
            &mut e2,
            999999.0,
        );
        assert_eq!(d, 20.0);
        // the whole edge is a range of closest points
        assert_eq!(vector_middle(s1, s2), Vec3::new(0.0, 5.0, 0.0));
        assert_eq!(vector_middle(e1, e2), Vec3::new(20.0, 5.0, 0.0));
    }

    /// The retail q3dm17 file: runtime queries, and the reachability
    /// calculation for a slice of areas compared against the stored
    /// reachabilities.
    #[test]
    fn q3dm17_reachability() {
        let Some(mut imp) = crate::aas::file::tests::pak_import() else { return };
        let mut w = AasWorld::default();
        if w.load_aas_file(&mut imp, "maps/q3dm17.aas", None) != crate::BLERR_NOERROR {
            return;
        }
        let mut vars = LibVars::new();
        w.init_settings(&mut vars);
        let numareas = w.areas.len() as i32;
        // the flag helpers agree with the area settings
        for a in 1..numareas {
            let s = w.areasettings[a as usize];
            assert_eq!(w.area_grounded(a), s.areaflags & AREA_GROUNDED != 0);
            assert_eq!(w.area_swim(a), s.areaflags & AREA_LIQUID != 0);
            assert_eq!(w.area_crouch(a), s.presencetype & PRESENCE_NORMAL == 0);
            assert_eq!(w.area_jump_pad(a), s.contents & AREACONTENTS_JUMPPAD != 0);
            assert_eq!(w.area_cluster_portal(a), s.contents & AREACONTENTS_CLUSTERPORTAL != 0);
            assert_eq!(w.area_reachability(a), s.numreachableareas);
            assert!(w.area_volume(a) > 0.0, "area {a} volume");
        }
        // a goal at the center of a grounded area with reachabilities maps
        // to an area with reachabilities, on the floor below the center
        let mut tested = 0;
        for a in 1..numareas {
            if !w.area_grounded(a) || w.area_reachability(a) == 0 || w.point_area_num(w.areas[a as usize].center) != a {
                continue;
            }
            let center = w.areas[a as usize].center;
            let (best, goal) =
                w.best_reachable_area(&mut imp, center, Vec3::new(-8.0, -8.0, -8.0), Vec3::new(8.0, 8.0, 8.0));
            assert!(best > 0 && best < numareas, "area {a}");
            assert!(goal[2] <= center[2] + 0.25);
            tested += 1;
        }
        assert!(tested > 100);

        // recompute the walking reachabilities of some areas: the stored
        // ones should come out again
        let stored: Vec<Vec<AasReachability>> = (0..numareas)
            .map(|a| {
                let s = w.areasettings[a as usize];
                let first = s.firstreachablearea as usize;
                w.reachability[first..first + s.numreachableareas as usize].to_vec()
            })
            .collect();
        w.setup_reachability_heap();
        w.reach.areareachability = vec![NIL; w.areas.len()];
        let areas: Vec<i32> = (1..numareas).step_by(7).take(80).collect();
        for &i in &areas {
            if w.areasettings[i as usize].contents & AREACONTENTS_JUMPPAD != 0 {
                continue;
            }
            for j in 1..numareas {
                if i == j
                    || (w.areasettings[i as usize].contents & (AREACONTENTS_TELEPORTER | AREACONTENTS_JUMPPAD) != 0
                        && w.areasettings[j as usize].contents & (AREACONTENTS_TELEPORTER | AREACONTENTS_JUMPPAD)
                            == 0)
                    || w.reachability_exists(i, j)
                {
                    continue;
                }
                if w.reachability_swim(&mut imp, i, j)
                    || w.reachability_equal_floor_height(i, j)
                    || w.reachability_step_barrier_water_jump_walk_off_ledge(&mut imp, i, j)
                    || w.reachability_ladder(&mut imp, i, j)
                    || w.reachability_jump(&mut imp, i, j)
                {
                    continue;
                }
            }
        }
        let (mut total, mut matched, mut exact, mut close) = (0, 0, 0, 0);
        for &i in &areas {
            for r in &stored[i as usize] {
                if r.traveltype & TRAVELTYPE_MASK != TRAVEL_WALK {
                    continue;
                }
                total += 1;
                let ours = w.area_lreachabilities(i).into_iter().map(|x| *w.lreachability(x)).find(|l| {
                    l.areanum == r.areanum && l.traveltype == r.traveltype
                });
                if let Some(l) = ours {
                    matched += 1;
                    if l.start == r.start && l.end == r.end && l.traveltime == r.traveltime {
                        exact += 1;
                    }
                    if l.start.distance(r.start) < 0.01 && l.end.distance(r.end) < 0.01 && l.traveltime == r.traveltime {
                        close += 1;
                    }
                }
            }
        }
        // barrier jumps come out at the same place (the retail file was
        // built with other travel time settings, so those differ)
        let mut barriers = 0;
        for &i in &areas {
            for r in stored[i as usize].iter().filter(|r| r.traveltype & TRAVELTYPE_MASK == TRAVEL_BARRIERJUMP) {
                barriers += 1;
                assert!(
                    w.area_lreachabilities(i).into_iter().map(|x| *w.lreachability(x)).any(|l| l.areanum == r.areanum
                        && l.traveltype == r.traveltype
                        && l.start.distance(r.start) < 0.01
                        && l.end.distance(r.end) < 0.01),
                    "barrier jump {i}->{}",
                    r.areanum
                );
            }
        }
        assert!(barriers > 0);
        assert!(total > 50, "{total} stored walk reachabilities");
        // almost all walks are found, nearly all bit for bit (the file was
        // made by bspc, whose float rounding differs in the last bit at
        // times), all within a hundredth of a unit
        assert!(matched * 100 >= total * 95, "{matched} of {total} walk reachabilities found");
        assert!(exact * 100 >= matched * 90, "{exact} of {matched} identical");
        assert_eq!(close, matched);
    }

    #[test]
    fn helpers() {
        assert_eq!(atoi(" 12abc"), 12);
        assert_eq!(atoi("-3"), -3);
        assert_eq!(model_number("*7"), 7);
        assert_eq!(model_number(""), 0);
        assert_eq!(to_traveltime(12.9), 12);
        assert_eq!(add_traveltime(10, 2.5), 12);
    }
}

#[cfg(test)]
mod jump_check {
    use super::*;

    /// Jump reachabilities stored in the retail q3dm17 file come out again.
    #[test]
    fn q3dm17_jumps() {
        let Some(mut imp) = crate::aas::file::tests::pak_import() else { return };
        let mut w = AasWorld::default();
        if w.load_aas_file(&mut imp, "maps/q3dm17.aas", None) != crate::BLERR_NOERROR {
            return;
        }
        let mut vars = LibVars::new();
        w.init_settings(&mut vars);
        let mut pairs = Vec::new();
        for a in 1..w.areas.len() as i32 {
            let s = w.areasettings[a as usize];
            let first = s.firstreachablearea as usize;
            for r in &w.reachability[first..first + s.numreachableareas as usize] {
                if r.traveltype & TRAVELTYPE_MASK == TRAVEL_JUMP {
                    pairs.push((a, r.areanum));
                }
            }
        }
        w.setup_reachability_heap();
        w.reach.areareachability = vec![NIL; w.areas.len()];
        for &(a, b) in &pairs {
            // C returns false even when it created the reachability
            w.reachability_jump(&mut imp, a, b);
        }
        let found = pairs
            .iter()
            .filter(|&&(a, b)| {
                w.area_lreachabilities(a).into_iter().any(|x| {
                    let l = w.lreachability(x);
                    l.areanum == b && l.traveltype & TRAVELTYPE_MASK == TRAVEL_JUMP
                })
            })
            .count();
        eprintln!("jump pairs stored {}, recomputed {}", pairs.len(), found);
        // most come out again (the retail file was built with other settings)
        assert!(found * 10 >= pairs.len() * 8, "{found} of {}", pairs.len());
    }
}
