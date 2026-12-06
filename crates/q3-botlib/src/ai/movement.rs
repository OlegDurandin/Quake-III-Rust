//! Bot movement AI: following AAS reachabilities towards a goal.
//!
//! Port of `code/botlib/be_ai_move.c`. Each bot has a movement state
//! (`bot_movestate_t`, [`BotMovestate`]) addressed by a handle in
//! `1..=MAX_CLIENTS`. Every frame the game fills it in
//! ([`Botlib::bot_init_move_state`]) and asks for a move towards a goal
//! ([`Botlib::bot_move_to_goal`]); the movement code picks the next
//! reachability with the router and turns it into elementary actions.
//!
//! The C file-scope `libvar_t *` pointers (`sv_maxstep`, `offhandgrapple`,
//! ...) are read live from [`Botlib::libvars`] where C dereferenced them,
//! so later `BotLibVarSet` changes are seen just as in C.
//!
//! `crandom()` (C `rand()`) uses the deterministic generator in
//! [`MoveState`]: the ANSI C sample `rand()` (LCG 1103515245/12345, 15-bit
//! output), seeded with 1 like an unseeded C library.
//!
//! The C code left parts of `bot_moveresult_t` uninitialized (movedir,
//! weapon, ideal view angles); here every result starts zeroed, as with
//! ioq3's `bot_moveresult_t_cleared`.

use q3_shared::math::{PITCH, Vec3};
use q3_shared::state::Pod;
use q3_shared::surfaceflags::{
    CONTENTS_BODY, CONTENTS_LAVA, CONTENTS_PLAYERCLIP, CONTENTS_SLIME, CONTENTS_SOLID,
    CONTENTS_WATER,
};
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD, MAX_MODELS};

use crate::aas::*;
use crate::aasfile::*;
use crate::ai::goal::BotGoal;
use crate::{BLERR_NOERROR, BotImport, Botlib, MAX_CLIENTS, PRT_ERROR, PRT_FATAL, PRT_MESSAGE};

// movement types (`MOVE_*`, be_ai_move.h)
pub const MOVE_WALK: i32 = 1;
pub const MOVE_CROUCH: i32 = 2;
pub const MOVE_JUMP: i32 = 4;
pub const MOVE_GRAPPLE: i32 = 8;
pub const MOVE_ROCKETJUMP: i32 = 16;
pub const MOVE_BFGJUMP: i32 = 32;

// movement state flags (`MFL_*`)
/// Doing a barrier jump.
pub const MFL_BARRIERJUMP: i32 = 1;
/// Standing on the ground.
pub const MFL_ONGROUND: i32 = 2;
/// In a liquid.
pub const MFL_SWIMMING: i32 = 4;
/// Touching a ladder.
pub const MFL_AGAINSTLADDER: i32 = 8;
/// Jumping out of water.
pub const MFL_WATERJUMP: i32 = 16;
/// Just teleported.
pub const MFL_TELEPORTED: i32 = 32;
/// Pulled by the grapple.
pub const MFL_GRAPPLEPULL: i32 = 64;
/// Grapple in use.
pub const MFL_ACTIVEGRAPPLE: i32 = 128;
/// Grapple was released.
pub const MFL_GRAPPLERESET: i32 = 256;
/// Walk slowly.
pub const MFL_WALK: i32 = 512;

// move result flags (`MOVERESULT_*`)
pub const MOVERESULT_MOVEMENTVIEW: i32 = 1;
pub const MOVERESULT_SWIMVIEW: i32 = 2;
pub const MOVERESULT_WAITING: i32 = 4;
pub const MOVERESULT_MOVEMENTVIEWSET: i32 = 8;
pub const MOVERESULT_MOVEMENTWEAPON: i32 = 16;
pub const MOVERESULT_ONTOPOFOBSTACLE: i32 = 32;
pub const MOVERESULT_ONTOPOF_FUNCBOB: i32 = 64;
pub const MOVERESULT_ONTOPOF_ELEVATOR: i32 = 128;
pub const MOVERESULT_BLOCKEDBYAVOIDSPOT: i32 = 256;

pub const MAX_AVOIDREACH: usize = 1;
pub const MAX_AVOIDSPOTS: usize = 32;

// avoid spot types (`AVOID_*`)
pub const AVOID_CLEAR: i32 = 0;
pub const AVOID_ALWAYS: i32 = 1;
pub const AVOID_DONTBLOCK: i32 = 2;

// result types (`RESULTTYPE_*`)
pub const RESULTTYPE_ELEVATORUP: i32 = 1;
pub const RESULTTYPE_WAITFORFUNCBOBBING: i32 = 2;
pub const RESULTTYPE_BADGRAPPLEPATH: i32 = 4;
pub const RESULTTYPE_INSOLIDAREA: i32 = 8;

/// Seconds a used reachability stays on the avoid list (`AVOIDREACH_TIME`).
pub const AVOIDREACH_TIME: f32 = 6.0;
/// Uses within the avoid time before a reachability is skipped.
pub const AVOIDREACH_TRIES: i32 = 4;
/// Seconds of movement prediction for jumps (`PREDICTIONTIME_JUMP`).
const PREDICTIONTIME_JUMP: f64 = 3.0;

// brush model kinds (`MODELTYPE_*`)
pub const MODELTYPE_FUNC_PLAT: i32 = 1;
pub const MODELTYPE_FUNC_BOB: i32 = 2;
pub const MODELTYPE_FUNC_DOOR: i32 = 3;
pub const MODELTYPE_FUNC_STATIC: i32 = 4;

const UP: Vec3 = Vec3([0.0, 0.0, 1.0]);

/// `bot_initmove_t`: what the game tells the movement code each frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BotInitMove {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub viewoffset: Vec3,
    pub entitynum: i32,
    pub client: i32,
    pub thinktime: f32,
    pub presencetype: i32,
    pub viewangles: Vec3,
    /// `MFL_ONGROUND`, `MFL_TELEPORTED`, `MFL_WATERJUMP`, `MFL_WALK` and
    /// `MFL_GRAPPLEPULL` are taken from here.
    pub or_moveflags: i32,
}

/// `bot_moveresult_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BotMoveResult {
    /// Nonzero if the movement failed.
    pub failure: i32,
    /// Failure or blocked type (`RESULTTYPE_*`); C `type`.
    pub kind: i32,
    /// Nonzero if an entity is in the way.
    pub blocked: i32,
    pub blockentity: i32,
    /// Travel type of the reachability used.
    pub traveltype: i32,
    /// `MOVERESULT_*`.
    pub flags: i32,
    /// Weapon needed for the movement.
    pub weapon: i32,
    pub movedir: Vec3,
    /// Valid with `MOVERESULT_MOVEMENTVIEW` (or the swim/viewset flags).
    pub ideal_viewangles: Vec3,
}

/// `bot_avoidspot_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BotAvoidSpot {
    pub origin: Vec3,
    pub radius: f32,
    /// `AVOID_*`; C `type`.
    pub kind: i32,
}

unsafe impl Pod for BotInitMove {}
unsafe impl Pod for BotMoveResult {}
unsafe impl Pod for BotAvoidSpot {}

/// `bot_movestate_t`: one bot's movement state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BotMovestate {
    // set by the game every frame
    pub origin: Vec3,
    pub velocity: Vec3,
    pub viewoffset: Vec3,
    pub entitynum: i32,
    pub client: i32,
    pub thinktime: f32,
    pub presencetype: i32,
    pub viewangles: Vec3,
    // kept by the movement code
    pub areanum: i32,
    pub lastareanum: i32,
    pub lastgoalareanum: i32,
    pub lastreachnum: i32,
    pub lastorigin: Vec3,
    /// Area the current reachability starts in.
    pub reachareanum: i32,
    pub moveflags: i32,
    /// Reachability number once the jump was made.
    pub jumpreach: i32,
    pub grapplevisible_time: f32,
    pub lastgrappledist: f32,
    /// Time the current reachability may be used until.
    pub reachability_time: f32,
    pub avoidreach: [i32; MAX_AVOIDREACH],
    pub avoidreachtimes: [f32; MAX_AVOIDREACH],
    pub avoidreachtries: [i32; MAX_AVOIDREACH],
    pub avoidspots: [BotAvoidSpot; MAX_AVOIDSPOTS],
    pub numavoidspots: i32,
}

/// The movement AI globals of be_ai_move.c.
#[derive(Debug, Clone)]
pub struct MoveState {
    /// `botmovestates`: index 0 unused.
    pub states: Vec<Option<Box<BotMovestate>>>,
    /// `modeltypes`: `MODELTYPE_*` per inline model number.
    pub modeltypes: Vec<i32>,
    /// State of the `rand()` replacement.
    pub randseed: u32,
}

impl Default for MoveState {
    fn default() -> Self {
        MoveState {
            states: vec![None; MAX_CLIENTS + 1],
            modeltypes: vec![0; MAX_MODELS],
            randseed: 1,
        }
    }
}

impl MoveState {
    /// C `rand()`: 0..=0x7fff.
    fn rand(&mut self) -> i32 {
        self.randseed = self
            .randseed
            .wrapping_mul(1_103_515_245)
            .wrapping_add(12345);
        ((self.randseed >> 16) & 0x7fff) as i32
    }

    /// The `crandom()` macro: `2.0 * (random() - 0.5)`, a double.
    fn crandom(&mut self) -> f64 {
        let random = (self.rand() & 0x7fff) as f32 / 0x7fff as f32;
        2.0 * (random as f64 - 0.5)
    }
}

/// `vectoangles` (C `Vector2Angles`), with the double math of C.
fn vectoangles(v: Vec3) -> Vec3 {
    use std::f64::consts::PI;
    let (yaw, pitch): (f32, f32);
    if v[1] == 0.0 && v[0] == 0.0 {
        yaw = 0.0;
        pitch = if v[2] > 0.0 { 90.0 } else { 270.0 };
    } else {
        let mut y = if v[0] != 0.0 {
            ((v[1] as f64).atan2(v[0] as f64) * 180.0 / PI) as f32
        } else if v[1] > 0.0 {
            90.0
        } else {
            270.0
        };
        if y < 0.0 {
            y += 360.0;
        }
        yaw = y;
        let forward = ((v[0] * v[0] + v[1] * v[1]) as f64).sqrt() as f32;
        let mut p = ((v[2] as f64).atan2(forward as f64) * 180.0 / PI) as f32;
        if p < 0.0 {
            p += 360.0;
        }
        pitch = p;
    }
    Vec3([-pitch, yaw, 0.0])
}

/// `AngleDiff`: `ang1 - ang2` wrapped into -180..180.
pub fn angle_diff(ang1: f32, ang2: f32) -> f32 {
    let mut diff = ang1 - ang2;
    if ang1 > ang2 {
        if diff > 180.0 {
            diff -= 360.0;
        }
    } else if diff < -180.0 {
        diff += 360.0;
    }
    diff
}

/// `VectorDistanceSquared`.
fn vector_distance_squared(p1: Vec3, p2: Vec3) -> f32 {
    (p2 - p1).length_squared()
}

/// A horizontal copy of `v` (z cleared).
fn hor(v: Vec3) -> Vec3 {
    Vec3([v[0], v[1], 0.0])
}

/// `Intersection`: where the line through `p1`,`p2` crosses the line
/// through `p3`,`p4`, each coordinate truncated to an integer; `None` for
/// parallel lines.
pub fn intersection(p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], p4: [f32; 2]) -> Option<[f32; 2]> {
    let dx1 = p2[0] - p1[0];
    let dy1 = p2[1] - p1[1];
    let dx2 = p4[0] - p3[0];
    let dy2 = p4[1] - p3[1];
    let d = dy1 * dx2 - dx1 * dy2;
    if d == 0.0 {
        return None;
    }
    let x1 = p1[1] * dx1 - p1[0] * dy1;
    let x2 = p3[1] * dx2 - p3[0] * dy2;
    Some([
        ((dx1 * x2 - dx2 * x1) / d) as i32 as f32,
        ((dy1 * x2 - dy2 * x1) / d) as i32 as f32,
    ])
}

/// `BotAddToTarget`: advances `target` along `start`→`end` by at most
/// `maxdist - *dist`; true once the look-ahead distance is used up.
pub fn bot_add_to_target(
    start: Vec3,
    end: Vec3,
    maxdist: f32,
    dist: &mut f32,
    target: &mut Vec3,
) -> bool {
    let mut dir = end - start;
    let curdist = dir.normalize();
    if *dist + curdist < maxdist {
        *target = end;
        *dist += curdist;
        false
    } else {
        *target = start.ma(maxdist - *dist, dir);
        *dist = maxdist;
        true
    }
}

/// `BotReachabilityTime`: seconds before a reachability times out.
pub fn bot_reachability_time(reach: &AasReachability) -> i32 {
    match reach.traveltype & TRAVELTYPE_MASK {
        TRAVEL_WALK | TRAVEL_CROUCH | TRAVEL_BARRIERJUMP => 5,
        TRAVEL_LADDER => 6,
        TRAVEL_WALKOFFLEDGE | TRAVEL_JUMP | TRAVEL_SWIM | TRAVEL_WATERJUMP | TRAVEL_TELEPORT => 5,
        TRAVEL_ELEVATOR => 10,
        TRAVEL_GRAPPLEHOOK => 8,
        TRAVEL_ROCKETJUMP | TRAVEL_BFGJUMP => 6,
        TRAVEL_JUMPPAD | TRAVEL_FUNCBOB => 10,
        _ => {
            bot_print!(
                PRT_ERROR,
                "travel type {} not implemented yet\n",
                reach.traveltype
            );
            8
        }
    }
}

impl Botlib {
    // live reads of the libvars be_ai_move.c holds pointers to
    fn sv_maxstep(&self) -> f32 {
        self.libvars.get_value("sv_step")
    }
    fn sv_maxbarrier(&self) -> f32 {
        self.libvars.get_value("sv_maxbarrier")
    }
    fn sv_gravity(&self) -> f32 {
        self.libvars.get_value("sv_gravity")
    }
    fn offhandgrapple(&self) -> f32 {
        self.libvars.get_value("offhandgrapple")
    }
    fn bot_developer(&self) -> bool {
        self.libvars.get_value("bot_developer") != 0.0
    }

    /// Type of inline model `modelnum`, 0 when out of range (C indexed
    /// `modeltypes` unchecked).
    fn model_type(&self, modelnum: i32) -> i32 {
        usize::try_from(modelnum)
            .ok()
            .and_then(|i| self.movement.modeltypes.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// `BotAllocMoveState`: a free handle, 0 if all are in use.
    pub fn bot_alloc_move_state(&mut self) -> i32 {
        for (i, slot) in self
            .movement
            .states
            .iter_mut()
            .enumerate()
            .take(MAX_CLIENTS + 1)
            .skip(1)
        {
            if slot.is_none() {
                *slot = Some(Box::default());
                return i as i32;
            }
        }
        0
    }

    /// Range and allocation check shared by the handle functions.
    fn move_state_handle_ok(&self, handle: i32) -> bool {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            bot_print!(PRT_FATAL, "move state handle {} out of range\n", handle);
            return false;
        }
        if self.movement.states[handle as usize].is_none() {
            bot_print!(PRT_FATAL, "invalid move state {}\n", handle);
            return false;
        }
        true
    }

    /// `BotFreeMoveState`.
    pub fn bot_free_move_state(&mut self, handle: i32) {
        if self.move_state_handle_ok(handle) {
            self.movement.states[handle as usize] = None;
        }
    }

    /// `BotMoveStateFromHandle`.
    pub fn bot_move_state_from_handle(&self, handle: i32) -> Option<&BotMovestate> {
        if !self.move_state_handle_ok(handle) {
            return None;
        }
        self.movement.states[handle as usize].as_deref()
    }

    /// Runs `f` on the state of `handle`, taken out of the table so that
    /// `f` can use the rest of the library; `default` for a bad handle.
    fn with_move_state<R>(
        &mut self,
        handle: i32,
        default: R,
        f: impl FnOnce(&mut Self, &mut BotMovestate) -> R,
    ) -> R {
        if !self.move_state_handle_ok(handle) {
            return default;
        }
        let mut ms = self.movement.states[handle as usize]
            .take()
            .expect("checked");
        let r = f(self, &mut ms);
        self.movement.states[handle as usize] = Some(ms);
        r
    }

    /// `BotInitMoveState`: copies the frame's input into the state.
    pub fn bot_init_move_state(&mut self, handle: i32, initmove: &BotInitMove) {
        self.with_move_state(handle, (), |_, ms| {
            ms.origin = initmove.origin;
            ms.velocity = initmove.velocity;
            ms.viewoffset = initmove.viewoffset;
            ms.entitynum = initmove.entitynum;
            ms.client = initmove.client;
            ms.thinktime = initmove.thinktime;
            ms.presencetype = initmove.presencetype;
            ms.viewangles = initmove.viewangles;
            for flag in [
                MFL_ONGROUND,
                MFL_TELEPORTED,
                MFL_WATERJUMP,
                MFL_WALK,
                MFL_GRAPPLEPULL,
            ] {
                ms.moveflags &= !flag;
                if initmove.or_moveflags & flag != 0 {
                    ms.moveflags |= flag;
                }
            }
        });
    }

    /// `BotFuzzyPointReachabilityArea`: the area with reachabilities at or
    /// near `origin`: the point's own area, one just above, or the closest
    /// one found by short traces around it; else the first area seen.
    pub fn bot_fuzzy_point_reachability_area(&self, origin: Vec3) -> i32 {
        let aas = &self.aas;
        let mut firstareanum = 0;
        let areanum = aas.point_area_num(origin);
        if areanum != 0 {
            firstareanum = areanum;
            if aas.area_reachability(areanum) != 0 {
                return areanum;
            }
        }
        let mut end = origin;
        end[2] += 4.0;
        let (areas, _) = aas.trace_areas(origin, end, 10);
        if let Some(&a) = areas.iter().find(|&&a| aas.area_reachability(a) != 0) {
            return a;
        }
        let mut bestdist = 999999.0f32;
        let mut bestareanum = 0;
        for z in [1, 0, -1] {
            for x in [1, 0, -1] {
                for y in [1, 0, -1] {
                    let mut end = origin;
                    end[0] += (x * 8) as f32;
                    end[1] += (y * 8) as f32;
                    end[2] += (z * 12) as f32;
                    let (areas, points) = aas.trace_areas(origin, end, 10);
                    for (&a, &p) in areas.iter().zip(&points) {
                        if aas.area_reachability(a) != 0 {
                            let dist = (p - origin).length();
                            if dist < bestdist {
                                bestareanum = a;
                                bestdist = dist;
                            }
                        }
                        if firstareanum == 0 {
                            firstareanum = a;
                        }
                    }
                }
            }
            if bestareanum != 0 {
                return bestareanum;
            }
        }
        firstareanum
    }

    /// `BotReachabilityArea`: the reachability area of a bot at `origin`,
    /// taking what it stands on into account (a plat or func_bobbing puts
    /// it in the area its reachability leads to; another entity makes it
    /// look for the ground below).
    pub fn bot_reachability_area(
        &mut self,
        imp: &mut dyn BotImport,
        origin: Vec3,
        client: i32,
    ) -> i32 {
        let (mins, maxs) = self.aas.presence_type_bounding_box(PRESENCE_CROUCH);
        let end = origin.ma(-3.0, UP);
        let bsptrace = self.aas.trace(
            imp,
            origin,
            mins,
            maxs,
            end,
            client,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        if !bsptrace.startsolid && bsptrace.fraction < 1.0 && bsptrace.ent != ENTITYNUM_NONE {
            if bsptrace.ent == ENTITYNUM_WORLD {
                return self.bot_fuzzy_point_reachability_area(origin);
            }
            let modelnum = self.aas.entity_modelindex(bsptrace.ent);
            let modeltype = self.model_type(modelnum);
            if modeltype == MODELTYPE_FUNC_PLAT || modeltype == MODELTYPE_FUNC_BOB {
                let reachnum = self.aas.next_model_reachability(0, modelnum);
                if reachnum != 0 {
                    return self.aas.reachability_from_num(reachnum).areanum;
                }
            }
            if self.aas.swimming(imp, origin) {
                return self.bot_fuzzy_point_reachability_area(origin);
            }
            let areanum = self.bot_fuzzy_point_reachability_area(origin);
            if areanum != 0 && self.aas.area_reachability(areanum) != 0 {
                return areanum;
            }
            // standing on some entity: look from the ground below it
            let mut org = origin;
            let mut end = org;
            end[2] -= 800.0;
            let trace = self
                .aas
                .trace_client_bbox(imp, org, end, PRESENCE_CROUCH, -1);
            if trace.startsolid == 0 {
                org = trace.endpos;
            }
            return self.bot_fuzzy_point_reachability_area(org);
        }
        self.bot_fuzzy_point_reachability_area(origin)
    }

    /// `BotOnMover`: whether a bot at `origin` stands on the mover
    /// (plat or func_bobbing) of reachability `reach`.
    pub fn bot_on_mover(
        &mut self,
        imp: &mut dyn BotImport,
        origin: Vec3,
        entnum: i32,
        reach: &AasReachability,
    ) -> bool {
        let modelnum = reach.facenum & 0x0000_FFFF;
        let (mins, maxs, _) = self
            .aas
            .bsp_model_mins_maxs_origin(imp, modelnum, Vec3::ZERO);
        let Some(modelorigin) = self.aas.origin_of_mover_with_model_num(modelnum) else {
            bot_print!(PRT_MESSAGE, "no entity with model {}\n", modelnum);
            return false;
        };
        for i in 0..2 {
            if origin[i] > modelorigin[i] + maxs[i] + 16.0 {
                return false;
            }
            if origin[i] < modelorigin[i] + mins[i] - 16.0 {
                return false;
            }
        }
        let mut org = origin;
        org[2] += 24.0;
        let mut end = origin;
        end[2] -= 48.0;
        let boxmins = Vec3([-16.0, -16.0, -8.0]);
        let boxmaxs = Vec3([16.0, 16.0, 8.0]);
        let trace = self.aas.trace(
            imp,
            org,
            boxmins,
            boxmaxs,
            end,
            entnum,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        // the reachability's face number holds the mover's model number
        !trace.startsolid
            && !trace.allsolid
            && trace.ent != ENTITYNUM_NONE
            && self.aas.entity_model_num(trace.ent) == modelnum
    }

    /// `MoverDown`: whether the top of the reachability's plat is below
    /// the reachability start.
    pub fn mover_down(&mut self, imp: &mut dyn BotImport, reach: &AasReachability) -> bool {
        let modelnum = reach.facenum & 0x0000_FFFF;
        let (_, maxs, _) = self
            .aas
            .bsp_model_mins_maxs_origin(imp, modelnum, Vec3::ZERO);
        let Some(origin) = self.aas.origin_of_mover_with_model_num(modelnum) else {
            bot_print!(PRT_MESSAGE, "no entity with model {}\n", modelnum);
            return false;
        };
        origin[2] + maxs[2] < reach.start[2]
    }

    /// `BotSetBrushModelTypes`: classifies the inline models of the map's
    /// func_bobbing, func_plat, func_door and func_static entities.
    ///
    /// ioq3 fix: model numbers equal to `MAX_MODELS` are rejected too
    /// (retail wrote one past the array).
    pub fn bot_set_brush_model_types(&mut self) {
        let mut modeltypes = vec![0; MAX_MODELS];
        let mut ent = self.aas.next_bsp_entity(0);
        while ent != 0 {
            let next = self.aas.next_bsp_entity(ent);
            let (Some(classname), Some(model)) = (
                self.aas.value_for_bsp_epair_key(ent, "classname"),
                self.aas.value_for_bsp_epair_key(ent, "model"),
            ) else {
                ent = next;
                continue;
            };
            let modelnum = if model.is_empty() {
                0
            } else {
                crate::aas::bspq3::atoi(model.get(1..).unwrap_or(""))
            };
            if modelnum < 0 || modelnum >= MAX_MODELS as i32 {
                bot_print!(
                    PRT_MESSAGE,
                    "entity {} model number out of range\n",
                    classname
                );
                ent = next;
                continue;
            }
            let kind = if classname.eq_ignore_ascii_case("func_bobbing") {
                MODELTYPE_FUNC_BOB
            } else if classname.eq_ignore_ascii_case("func_plat") {
                MODELTYPE_FUNC_PLAT
            } else if classname.eq_ignore_ascii_case("func_door") {
                MODELTYPE_FUNC_DOOR
            } else if classname.eq_ignore_ascii_case("func_static") {
                MODELTYPE_FUNC_STATIC
            } else {
                modeltypes[modelnum as usize]
            };
            modeltypes[modelnum as usize] = kind;
            ent = next;
        }
        self.movement.modeltypes = modeltypes;
    }

    /// `BotOnTopOfEntity`: the entity (not the world) the bot stands on,
    /// or -1.
    pub fn bot_on_top_of_entity(&mut self, imp: &mut dyn BotImport, ms: &BotMovestate) -> i32 {
        let (mins, maxs) = self.aas.presence_type_bounding_box(ms.presencetype);
        let end = ms.origin.ma(-3.0, UP);
        let trace = self.aas.trace(
            imp,
            ms.origin,
            mins,
            maxs,
            end,
            ms.entitynum,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        if !trace.startsolid && trace.ent != ENTITYNUM_WORLD && trace.ent != ENTITYNUM_NONE {
            return trace.ent;
        }
        -1
    }

    /// `BotValidTravel`: whether the reachability's travel type and the
    /// contents of the area it leads to are allowed by `travelflags`.
    pub fn bot_valid_travel(
        &self,
        _origin: Vec3,
        reach: &AasReachability,
        travelflags: i32,
    ) -> bool {
        if self.aas.travel_flag_for_type(reach.traveltype) & !travelflags != 0 {
            return false;
        }
        if self.aas.area_contents_travel_flags(reach.areanum) & !travelflags != 0 {
            return false;
        }
        true
    }

    /// `BotAddToAvoidReach`: puts reachability `number` on the avoid list
    /// for `avoidtime` seconds, counting repeated uses.
    pub fn bot_add_to_avoid_reach(&self, ms: &mut BotMovestate, number: i32, avoidtime: f32) {
        let now = self.aas.time;
        for i in 0..MAX_AVOIDREACH {
            if ms.avoidreach[i] == number {
                if ms.avoidreachtimes[i] > now {
                    ms.avoidreachtries[i] += 1;
                } else {
                    ms.avoidreachtries[i] = 1;
                }
                ms.avoidreachtimes[i] = now + avoidtime;
                return;
            }
        }
        for i in 0..MAX_AVOIDREACH {
            if ms.avoidreachtimes[i] < now {
                ms.avoidreach[i] = number;
                ms.avoidreachtimes[i] = now + avoidtime;
                ms.avoidreachtries[i] = 1;
                return;
            }
        }
    }

    /// `DistanceFromLineSquared`: squared distance from `p` to the segment
    /// `lp1`-`lp2`.
    pub fn distance_from_line_squared(&self, p: Vec3, lp1: Vec3, lp2: Vec3) -> f32 {
        let proj = self.aas.project_point_onto_vector(p, lp1, lp2);
        let outside = (0..3).find(|&j| {
            (proj[j] > lp1[j] && proj[j] > lp2[j]) || (proj[j] < lp1[j] && proj[j] < lp2[j])
        });
        if let Some(j) = outside {
            let dir = if (proj[j] - lp1[j]).abs() < (proj[j] - lp2[j]).abs() {
                p - lp1
            } else {
                p - lp2
            };
            return dir.length_squared();
        }
        (p - proj).length_squared()
    }

    /// `BotAvoidSpots`: the strongest avoid type of the spots the bot
    /// would move towards when taking `reach` from `origin`
    /// (`AVOID_CLEAR` if none).
    pub fn bot_avoid_spots(
        &self,
        origin: Vec3,
        reach: &AasReachability,
        avoidspots: &[BotAvoidSpot],
    ) -> i32 {
        let checkbetween = !matches!(
            reach.traveltype & TRAVELTYPE_MASK,
            TRAVEL_WALKOFFLEDGE
                | TRAVEL_JUMP
                | TRAVEL_TELEPORT
                | TRAVEL_ELEVATOR
                | TRAVEL_GRAPPLEHOOK
                | TRAVEL_ROCKETJUMP
                | TRAVEL_BFGJUMP
                | TRAVEL_JUMPPAD
                | TRAVEL_FUNCBOB
        );
        let mut kind = AVOID_CLEAR;
        for spot in avoidspots {
            let squaredradius = spot.radius * spot.radius;
            let mut squareddist = self.distance_from_line_squared(spot.origin, origin, reach.start);
            if squareddist < squaredradius
                && vector_distance_squared(spot.origin, origin) > squareddist
            {
                kind = spot.kind;
            } else if checkbetween {
                squareddist = self.distance_from_line_squared(spot.origin, reach.start, reach.end);
                if squareddist < squaredradius
                    && vector_distance_squared(spot.origin, reach.start) > squareddist
                {
                    kind = spot.kind;
                }
            } else {
                // As in C (and ioq3), the distance to the reachability end
                // is computed but discarded, so the first distance is
                // tested again here.
                if squareddist < squaredradius
                    && vector_distance_squared(spot.origin, reach.start) > squareddist
                {
                    kind = spot.kind;
                }
            }
            if kind == AVOID_ALWAYS {
                return kind;
            }
        }
        kind
    }

    /// `BotAddAvoidSpot`: adds a spot to avoid; `AVOID_CLEAR` removes all.
    pub fn bot_add_avoid_spot(&mut self, movestate: i32, origin: Vec3, radius: f32, kind: i32) {
        self.with_move_state(movestate, (), |_, ms| {
            if kind == AVOID_CLEAR {
                ms.numavoidspots = 0;
                return;
            }
            if ms.numavoidspots as usize >= MAX_AVOIDSPOTS {
                return;
            }
            ms.avoidspots[ms.numavoidspots as usize] = BotAvoidSpot {
                origin,
                radius,
                kind,
            };
            ms.numavoidspots += 1;
        });
    }

    /// `BotGetReachabilityToGoal`: the best reachability out of `areanum`
    /// towards the goal, 0 if none. Reachabilities used too often lately,
    /// leading straight back to the last area, not allowed by
    /// `movetravelflags`, or towards an avoid spot are skipped; the
    /// latter adds `MOVERESULT_BLOCKEDBYAVOIDSPOT` to `flags`.
    ///
    /// ioq3 dropped `movetravelflags` (using `travelflags` for both); the
    /// retail split is kept for its jump pad search in `BotMoveToGoal`.
    #[allow(clippy::too_many_arguments)]
    pub fn bot_get_reachability_to_goal(
        &mut self,
        origin: Vec3,
        areanum: i32,
        lastgoalareanum: i32,
        lastareanum: i32,
        avoidreach: &[i32; MAX_AVOIDREACH],
        avoidreachtimes: &[f32; MAX_AVOIDREACH],
        avoidreachtries: &[i32; MAX_AVOIDREACH],
        goal: &BotGoal,
        mut travelflags: i32,
        mut movetravelflags: i32,
        avoidspots: &[BotAvoidSpot],
        mut flags: Option<&mut i32>,
    ) -> i32 {
        if areanum == 0 {
            return 0;
        }
        if self.aas.area_do_not_enter(areanum) || self.aas.area_do_not_enter(goal.areanum) {
            travelflags |= TFL_DONOTENTER;
            movetravelflags |= TFL_DONOTENTER;
        }
        let mut besttime = 0;
        let mut bestreachnum = 0;
        let mut reachnum = self.aas.next_area_reachability(areanum, 0);
        while reachnum != 0 {
            let current = reachnum;
            reachnum = self.aas.next_area_reachability(areanum, reachnum);
            // skip reachabilities on the avoid list used too often
            let now = self.aas.time;
            if let Some(i) =
                (0..MAX_AVOIDREACH).find(|&i| avoidreach[i] == current && avoidreachtimes[i] >= now)
                && avoidreachtries[i] > AVOIDREACH_TRIES
            {
                continue;
            }
            let reach = self.aas.reachability_from_num(current);
            // don't go back to the previous area while the goal is the same
            if lastgoalareanum == goal.areanum && reach.areanum == lastareanum {
                continue;
            }
            if !self.bot_valid_travel(origin, &reach, movetravelflags) {
                continue;
            }
            let mut t = self.aas.area_travel_time_to_goal_area(
                reach.areanum,
                Some(reach.end),
                goal.areanum,
                travelflags,
            );
            if t == 0 {
                continue;
            }
            if self.bot_avoid_spots(origin, &reach, avoidspots) != AVOID_CLEAR {
                if let Some(f) = flags.as_deref_mut() {
                    *f |= MOVERESULT_BLOCKEDBYAVOIDSPOT;
                }
                continue;
            }
            t += reach.traveltime as i32;
            if besttime == 0 || t < besttime {
                besttime = t;
                bestreachnum = current;
            }
        }
        bestreachnum
    }

    /// `BotMovementViewTarget`: a point `lookahead` units ahead along the
    /// bot's route to the goal, to look at while moving.
    pub fn bot_movement_view_target(
        &mut self,
        movestate: i32,
        goal: Option<&BotGoal>,
        travelflags: i32,
        lookahead: f32,
    ) -> Option<Vec3> {
        let ms = self.bot_move_state_from_handle(movestate)?.clone();
        let goal = goal?;
        if ms.lastreachnum == 0 {
            return None;
        }
        let mut target = Vec3::ZERO;
        let mut reachnum = ms.lastreachnum;
        let mut end = ms.origin;
        let mut lastareanum = ms.lastareanum;
        let mut dist = 0.0f32;
        while reachnum != 0 && dist < lookahead {
            let reach = self.aas.reachability_from_num(reachnum);
            if bot_add_to_target(end, reach.start, lookahead, &mut dist, &mut target) {
                return Some(target);
            }
            let tt = reach.traveltype & TRAVELTYPE_MASK;
            // don't look past teleporters or weapon jump spots
            if tt == TRAVEL_TELEPORT || tt == TRAVEL_ROCKETJUMP || tt == TRAVEL_BFGJUMP {
                return Some(target);
            }
            // jump pads and movers don't count towards the distance
            if tt != TRAVEL_JUMPPAD
                && tt != TRAVEL_ELEVATOR
                && tt != TRAVEL_FUNCBOB
                && bot_add_to_target(reach.start, reach.end, lookahead, &mut dist, &mut target)
            {
                return Some(target);
            }
            reachnum = self.bot_get_reachability_to_goal(
                reach.end,
                reach.areanum,
                ms.lastgoalareanum,
                lastareanum,
                &ms.avoidreach,
                &ms.avoidreachtimes,
                &ms.avoidreachtries,
                goal,
                travelflags,
                travelflags,
                &[],
                None,
            );
            end = reach.end;
            lastareanum = reach.areanum;
            if lastareanum == goal.areanum {
                bot_add_to_target(reach.end, goal.origin, lookahead, &mut dist, &mut target);
                return Some(target);
            }
        }
        None
    }

    /// `BotVisible`: whether `target` can be seen from `eye`.
    pub fn bot_visible(
        &mut self,
        imp: &mut dyn BotImport,
        ent: i32,
        eye: Vec3,
        target: Vec3,
    ) -> bool {
        let trace = self.aas.trace(
            imp,
            eye,
            Vec3::ZERO,
            Vec3::ZERO,
            target,
            ent,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
        );
        trace.fraction >= 1.0
    }

    /// `BotPredictVisiblePosition`: the first point on the route from
    /// `origin` to the goal (at most 20 hops) visible from the goal.
    pub fn bot_predict_visible_position(
        &mut self,
        imp: &mut dyn BotImport,
        origin: Vec3,
        mut areanum: i32,
        goal: Option<&BotGoal>,
        travelflags: i32,
    ) -> Option<Vec3> {
        let goal = goal?;
        if areanum == 0 || goal.areanum == 0 {
            return None;
        }
        // C left the times and tries uninitialized; with no reachability
        // numbers on the list they are never read
        let avoidreach = [0; MAX_AVOIDREACH];
        let avoidreachtimes = [0.0; MAX_AVOIDREACH];
        let avoidreachtries = [0; MAX_AVOIDREACH];
        let lastgoalareanum = goal.areanum;
        let mut lastareanum = areanum;
        let mut end = origin;
        let mut i = 0;
        while i < 20 && areanum != goal.areanum {
            let reachnum = self.bot_get_reachability_to_goal(
                end,
                areanum,
                lastgoalareanum,
                lastareanum,
                &avoidreach,
                &avoidreachtimes,
                &avoidreachtries,
                goal,
                travelflags,
                travelflags,
                &[],
                None,
            );
            if reachnum == 0 {
                return None;
            }
            let reach = self.aas.reachability_from_num(reachnum);
            if self.bot_visible(imp, goal.entitynum, goal.origin, reach.start) {
                return Some(reach.start);
            }
            if self.bot_visible(imp, goal.entitynum, goal.origin, reach.end) {
                return Some(reach.end);
            }
            if reach.areanum == goal.areanum {
                return Some(reach.end);
            }
            lastareanum = areanum;
            areanum = reach.areanum;
            end = reach.end;
            i += 1;
        }
        None
    }

    /// `MoverBottomCenter`: the middle of the reachability's mover, at the
    /// height of the reachability start.
    pub fn mover_bottom_center(
        &mut self,
        imp: &mut dyn BotImport,
        reach: &AasReachability,
    ) -> Vec3 {
        let modelnum = reach.facenum & 0x0000_FFFF;
        let (mins, maxs, mut origin) =
            self.aas
                .bsp_model_mins_maxs_origin(imp, modelnum, Vec3::ZERO);
        match self.aas.origin_of_mover_with_model_num(modelnum) {
            Some(o) => origin = o,
            None => bot_print!(PRT_MESSAGE, "no entity with model {}\n", modelnum),
        }
        let mids = mins + maxs;
        let mut bottomcenter = origin.ma(0.5, mids);
        bottomcenter[2] = reach.start[2];
        bottomcenter
    }

    /// `BotGapDistance`: distance (8..100) to a gap in front of the bot in
    /// direction `hordir`, 0 if none (1 if the bot is in the air).
    pub fn bot_gap_distance(
        &mut self,
        imp: &mut dyn BotImport,
        origin: Vec3,
        hordir: Vec3,
        entnum: i32,
    ) -> f32 {
        let maxbarrier = self.sv_maxbarrier();
        let maxstep = self.sv_maxstep();
        // start from the floor below, for smoother walking down stairs
        let mut end = origin;
        end[2] -= 60.0;
        let trace = self
            .aas
            .trace_client_bbox(imp, origin, end, PRESENCE_CROUCH, entnum);
        if trace.fraction >= 1.0 {
            return 1.0;
        }
        let mut startz = trace.endpos[2] + 1.0;
        let mut dist = 8.0f32;
        while dist <= 100.0 {
            let mut start = origin.ma(dist, hordir);
            start[2] = startz + 24.0;
            let mut end = start;
            end[2] -= 48.0 + maxbarrier;
            let trace = self
                .aas
                .trace_client_bbox(imp, start, end, PRESENCE_CROUCH, entnum);
            if trace.startsolid == 0 {
                if trace.endpos[2] < startz - maxstep - 8.0 {
                    let mut end = trace.endpos;
                    end[2] -= 20.0;
                    // falling into water is fine
                    if self.aas.point_contents(imp, end) & CONTENTS_WATER != 0 {
                        break;
                    }
                    return dist;
                }
                startz = trace.endpos[2];
            }
            dist += 8.0;
        }
        0.0
    }

    /// `BotCheckBarrierJump`: jumps onto a barrier in direction `dir` if
    /// there is one the bot can't step on but can jump on.
    pub fn bot_check_barrier_jump(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        dir: Vec3,
        speed: f32,
    ) -> bool {
        let maxbarrier = self.sv_maxbarrier();
        let maxstep = self.sv_maxstep();
        let mut end = ms.origin;
        end[2] += maxbarrier;
        // straight up
        let trace = self
            .aas
            .trace_client_bbox(imp, ms.origin, end, PRESENCE_NORMAL, ms.entitynum);
        if trace.startsolid != 0 {
            return false;
        }
        // ceiling too low to jump
        if trace.endpos[2] - ms.origin[2] < maxstep {
            return false;
        }
        let mut hordir = hor(dir);
        hordir.normalize();
        let mut end = ms.origin.ma(ms.thinktime * speed * 0.5, hordir);
        let start = trace.endpos;
        end[2] = trace.endpos[2];
        // forward at that height
        let trace = self
            .aas
            .trace_client_bbox(imp, start, end, PRESENCE_NORMAL, ms.entitynum);
        if trace.startsolid != 0 {
            return false;
        }
        let start = trace.endpos;
        let mut end = trace.endpos;
        end[2] = ms.origin[2];
        // and down onto the barrier
        let trace = self
            .aas
            .trace_client_bbox(imp, start, end, PRESENCE_NORMAL, ms.entitynum);
        if trace.startsolid != 0 {
            return false;
        }
        if trace.fraction >= 1.0 {
            return false;
        }
        if trace.endpos[2] - ms.origin[2] < maxstep {
            return false;
        }
        self.ea_jump(ms.client);
        self.ea_move(ms.client, hordir, speed);
        ms.moveflags |= MFL_BARRIERJUMP;
        true
    }

    /// `BotSwimInDirection`.
    pub fn bot_swim_in_direction(
        &mut self,
        ms: &mut BotMovestate,
        dir: Vec3,
        speed: f32,
        _kind: i32,
    ) -> bool {
        let (normdir, _) = dir.normalized();
        self.ea_move(ms.client, normdir, speed);
        true
    }

    /// `BotWalkInDirection`: walks (crouches, jumps) in `dir` after
    /// predicting that the move is safe and gets somewhere.
    pub fn bot_walk_in_direction(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        dir: Vec3,
        speed: f32,
        mut kind: i32,
    ) -> bool {
        if self
            .aas
            .on_ground(imp, ms.origin, ms.presencetype, ms.entitynum)
        {
            ms.moveflags |= MFL_ONGROUND;
        }
        if ms.moveflags & MFL_ONGROUND == 0 {
            if ms.moveflags & MFL_BARRIERJUMP != 0 {
                // near the top of the jump or coming down
                if ms.velocity[2] < 50.0 {
                    self.ea_move(ms.client, dir, speed);
                }
            }
            return true;
        }
        if self.bot_check_barrier_jump(imp, ms, dir, speed) {
            return true;
        }
        ms.moveflags &= !MFL_BARRIERJUMP;
        let presencetype = if kind & MOVE_CROUCH != 0 && kind & MOVE_JUMP == 0 {
            PRESENCE_CROUCH
        } else {
            PRESENCE_NORMAL
        };
        let mut hordir = hor(dir);
        hordir.normalize();
        // jump over gaps
        if kind & MOVE_JUMP == 0
            && self.bot_gap_distance(imp, ms.origin, hordir, ms.entitynum) > 0.0
        {
            kind |= MOVE_JUMP;
        }
        let mut cmdmove = hordir * speed;
        let velocity = ms.velocity;
        let (maxframes, cmdframes, stopevent);
        if kind & MOVE_JUMP != 0 {
            cmdmove[2] = 400.0;
            // 3 / 0.1, in double as in C (exactly 30)
            maxframes = (PREDICTIONTIME_JUMP / 0.1) as i32;
            cmdframes = 1;
            stopevent =
                SE_HITGROUND | SE_HITGROUNDDAMAGE | SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA;
        } else {
            maxframes = 2;
            cmdframes = 2;
            stopevent = SE_HITGROUNDDAMAGE | SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA;
        }
        let mut origin = ms.origin;
        origin[2] += 0.5;
        let mv = self.aas.predict_client_movement(
            imp,
            ms.entitynum,
            origin,
            presencetype,
            true,
            velocity,
            cmdmove,
            cmdframes,
            maxframes,
            0.1,
            stopevent,
            0,
            false,
        );
        // the jump couldn't be predicted to its end
        if mv.frames >= maxframes && kind & MOVE_JUMP != 0 {
            return false;
        }
        // no slime, lava or damaging falls
        if mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE) != 0 {
            return false;
        }
        if mv.stopevent & SE_HITGROUND != 0 {
            // a gap right where the bot lands
            let (tmpdir, _) = mv.velocity.normalized();
            if self.bot_gap_distance(imp, mv.endpos, tmpdir, ms.entitynum) > 0.0 {
                return false;
            }
            if self.bot_gap_distance(imp, mv.endpos, hordir, ms.entitynum) > 0.0 {
                return false;
            }
        }
        let tmpdir = hor(mv.endpos - ms.origin);
        // blocked: hardly any progress
        if (tmpdir.length() as f64) < (speed * ms.thinktime) as f64 * 0.5 {
            return false;
        }
        if kind & MOVE_JUMP != 0 {
            self.ea_jump(ms.client);
        }
        if kind & MOVE_CROUCH != 0 {
            self.ea_crouch(ms.client);
        }
        self.ea_move(ms.client, hordir, speed);
        true
    }

    /// `BotMoveInDirection`: swims or walks in `dir` with movement type
    /// `kind` (`MOVE_*`).
    pub fn bot_move_in_direction(
        &mut self,
        imp: &mut dyn BotImport,
        movestate: i32,
        dir: Vec3,
        speed: f32,
        kind: i32,
    ) -> bool {
        self.with_move_state(movestate, false, |bl, ms| {
            if bl.aas.swimming(imp, ms.origin) {
                bl.bot_swim_in_direction(ms, dir, speed, kind)
            } else {
                bl.bot_walk_in_direction(imp, ms, dir, speed, kind)
            }
        })
    }

    /// `BotCheckBlocked`: marks the result blocked if an entity is right
    /// in front of the bot, or (with `checkbottom`, outside reachability
    /// areas) under it.
    pub fn bot_check_blocked(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &BotMovestate,
        dir: Vec3,
        checkbottom: bool,
        result: &mut BotMoveResult,
    ) {
        let (mut mins, mut maxs) = self.aas.presence_type_bounding_box(ms.presencetype);
        if (dir.dot(UP) as f64).abs() < 0.7 {
            // steps can be walked on, and keep clear of low ceilings
            mins[2] += self.sv_maxstep();
            maxs[2] -= 10.0;
        }
        let end = ms.origin.ma(3.0, dir);
        let trace = self.aas.trace(
            imp,
            ms.origin,
            mins,
            maxs,
            end,
            ms.entitynum,
            CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY,
        );
        if !trace.startsolid && trace.ent != ENTITYNUM_WORLD && trace.ent != ENTITYNUM_NONE {
            result.blocked = 1;
            result.blockentity = trace.ent;
        } else if checkbottom && self.aas.area_reachability(ms.areanum) == 0 {
            let (mins, maxs) = self.aas.presence_type_bounding_box(ms.presencetype);
            let end = ms.origin.ma(-3.0, UP);
            let trace = self.aas.trace(
                imp,
                ms.origin,
                mins,
                maxs,
                end,
                ms.entitynum,
                CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
            );
            if !trace.startsolid && trace.ent != ENTITYNUM_WORLD && trace.ent != ENTITYNUM_NONE {
                result.blocked = 1;
                result.blockentity = trace.ent;
                result.flags |= MOVERESULT_ONTOPOFOBSTACLE;
            }
        }
    }

    /// `BotTravel_Walk`: walk to the reachability start, then on to its
    /// end, slowing down before gaps.
    pub fn bot_travel_walk(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut hordir = hor(reach.start - ms.origin);
        let mut dist = hordir.normalize();
        self.bot_check_blocked(imp, ms, hordir, true, &mut result);
        if dist < 10.0 {
            hordir = hor(reach.end - ms.origin);
            dist = hordir.normalize();
        }
        // crouch when close to a crouch-only area
        if self.aas.area_presence_type(reach.areanum) & PRESENCE_NORMAL == 0 && dist < 20.0 {
            self.ea_crouch(ms.client);
        }
        let dist = self.bot_gap_distance(imp, ms.origin, hordir, ms.entitynum);
        let speed;
        if ms.moveflags & MFL_WALK != 0 {
            speed = if dist > 0.0 {
                200.0 - (180.0 - 1.0 * dist)
            } else {
                200.0
            };
            self.ea_walk(ms.client);
        } else {
            speed = if dist > 0.0 {
                400.0 - (360.0 - 2.0 * dist)
            } else {
                400.0
            };
        }
        self.ea_move(ms.client, hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_Walk` (unused by `BotMoveToGoal`, as in C).
    pub fn bot_finish_travel_walk(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut hordir = hor(reach.end - ms.origin);
        let mut dist = hordir.normalize();
        if dist > 100.0 {
            dist = 100.0;
        }
        let speed = 400.0 - (400.0 - 3.0 * dist);
        self.ea_move(ms.client, hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_Crouch`.
    pub fn bot_travel_crouch(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let speed = 400.0;
        let mut hordir = hor(reach.end - ms.origin);
        hordir.normalize();
        self.bot_check_blocked(imp, ms, hordir, true, &mut result);
        self.ea_crouch(ms.client);
        self.ea_move(ms.client, hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_BarrierJump`: approach the barrier and jump when close.
    pub fn bot_travel_barrier_jump(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut hordir = hor(reach.start - ms.origin);
        let mut dist = hordir.normalize();
        self.bot_check_blocked(imp, ms, hordir, true, &mut result);
        if dist < 9.0 {
            self.ea_jump(ms.client);
        } else {
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            self.ea_move(ms.client, hordir, speed);
        }
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_BarrierJump`: move onto the barrier once the jump
    /// nears its top.
    pub fn bot_finish_travel_barrier_jump(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        if ms.velocity[2] < 250.0 {
            let mut hordir = hor(reach.end - ms.origin);
            hordir.normalize();
            self.bot_check_blocked(imp, ms, hordir, true, &mut result);
            self.ea_move(ms.client, hordir, 400.0);
            result.movedir = hordir;
        }
        result
    }

    /// `BotTravel_Swim`: swim towards the reachability start.
    pub fn bot_travel_swim(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut dir = reach.start - ms.origin;
        dir.normalize();
        self.bot_check_blocked(imp, ms, dir, true, &mut result);
        self.ea_move(ms.client, dir, 400.0);
        result.movedir = dir;
        result.ideal_viewangles = vectoangles(dir);
        result.flags |= MOVERESULT_SWIMVIEW;
        result
    }

    /// `BotTravel_WaterJump`: swim forward (and up near the exit) looking
    /// at the reachability end, with some random pitch.
    pub fn bot_travel_water_jump(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut dir = reach.end - ms.origin;
        let mut hordir = hor(dir);
        dir[2] = (dir[2] as f64 + (15.0 + self.movement.crandom() * 40.0)) as f32;
        dir.normalize();
        let dist = hordir.normalize();
        self.ea_move_forward(ms.client);
        if dist < 40.0 {
            self.ea_move_up(ms.client);
        }
        result.ideal_viewangles = vectoangles(dir);
        result.flags |= MOVERESULT_MOVEMENTVIEW;
        result.movedir = dir;
        result
    }

    /// `BotFinishTravel_WaterJump`: while still touching liquid, push up
    /// and towards the reachability end.
    pub fn bot_finish_travel_water_jump(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        if ms.moveflags & MFL_WATERJUMP != 0 {
            return result;
        }
        // out of the liquid already: stop, else the bot may keep jumping
        let mut pnt = ms.origin;
        pnt[2] -= 32.0;
        if self.aas.point_contents(imp, pnt) & (CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER)
            == 0
        {
            return result;
        }
        let mut dir = reach.end - ms.origin;
        dir[0] = (dir[0] as f64 + self.movement.crandom() * 10.0) as f32;
        dir[1] = (dir[1] as f64 + self.movement.crandom() * 10.0) as f32;
        dir[2] = (dir[2] as f64 + (70.0 + self.movement.crandom() * 10.0)) as f32;
        dir.normalize();
        self.ea_move(ms.client, dir, 400.0);
        result.ideal_viewangles = vectoangles(dir);
        result.flags |= MOVERESULT_MOVEMENTVIEW;
        result.movedir = dir;
        result
    }

    /// `BotTravel_WalkOffLedge`: walk to the ledge, then off it at the
    /// speed that lands at the reachability end.
    pub fn bot_travel_walk_off_ledge(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut dir = reach.start - ms.origin;
        dir.normalize();
        self.bot_check_blocked(imp, ms, dir, true, &mut result);
        // horizontal length of the drop
        let reachhordist = hor(reach.end - reach.start).length();
        let mut hordir = hor(reach.start - ms.origin);
        let mut dist = hordir.normalize();
        let speed = if dist < 48.0 {
            // close to the ledge: head for the end
            hordir = hor(reach.end - ms.origin);
            hordir.normalize();
            if reachhordist < 20.0 {
                100.0
            } else {
                self.aas
                    .horizontal_velocity_for_jump(0.0, reach.start, reach.end)
                    .unwrap_or(400.0)
            }
        } else if reachhordist < 20.0 {
            if dist > 64.0 {
                dist = 64.0;
            }
            400.0 - (256.0 - 4.0 * dist)
        } else {
            400.0
        };
        self.bot_check_blocked(imp, ms, hordir, true, &mut result);
        self.ea_move(ms.client, hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotAirControl`: simulates the fall from `origin` with `velocity`;
    /// if it gets below `goal` height within 5 seconds, the direction and
    /// speed to steer towards `goal` from where it gets there.
    pub fn bot_air_control(&self, origin: Vec3, velocity: Vec3, goal: Vec3) -> Option<(Vec3, f32)> {
        let gravity = self.sv_gravity();
        let mut org = origin;
        let mut vel = Vec3(std::array::from_fn(|i| (velocity[i] as f64 * 0.1) as f32));
        for _ in 0..50 {
            vel[2] = (vel[2] as f64 - gravity as f64 * 0.01) as f32;
            // going down and passing the goal height in this step
            if vel[2] < 0.0 && org[2] + vel[2] < goal[2] {
                vel = vel * ((goal[2] - org[2]) / vel[2]);
                org += vel;
                let mut dir = goal - org;
                let mut dist = dir.normalize();
                if dist > 32.0 {
                    dist = 32.0;
                }
                return Some((dir, 400.0 - (400.0 - 13.0 * dist)));
            }
            org += vel;
        }
        None
    }

    /// `BotFinishTravel_WalkOffLedge`: steer through the air towards a
    /// point a little past the reachability end.
    pub fn bot_finish_travel_walk_off_ledge(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let dir = reach.end - ms.origin;
        self.bot_check_blocked(imp, ms, dir, true, &mut result);
        let mut v = hor(reach.end - ms.origin);
        let dist = v.normalize();
        let end = if dist > 16.0 {
            reach.end.ma(16.0, v)
        } else {
            reach.end
        };
        let (hordir, speed) = match self.bot_air_control(ms.origin, ms.velocity, end) {
            Some(hs) => hs,
            None => {
                let mut hordir = hor(dir);
                hordir.normalize();
                (hordir, 400.0)
            }
        };
        self.ea_move(ms.client, hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_Jump`: run up from the run start point and jump at the
    /// reachability start.
    pub fn bot_travel_jump(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let runstart = self.aas.jump_reach_run_start(imp, reach);
        let mut hordir = hor(runstart - reach.start);
        hordir.normalize();
        let mut start = reach.start;
        start[2] += 1.0;
        let mut runstart = reach.start.ma(80.0, hordir);
        // stop the run-up where the reachability area ends
        let mut gapdist = 0;
        while gapdist < 80 {
            let mut end = start.ma((gapdist + 10) as f32, hordir);
            end[2] += 1.0;
            if self.aas.point_area_num(end) != ms.reachareanum {
                break;
            }
            gapdist += 10;
        }
        if gapdist < 80 {
            runstart = reach.start.ma(gapdist as f32, hordir);
        }
        let mut dir1 = hor(ms.origin - reach.start);
        let dist1 = dir1.normalize();
        let mut dir2 = hor(ms.origin - runstart);
        let mut dist2 = dir2.normalize();
        // between the run start and the jump spot
        if (dir1.dot(dir2) as f64) < -0.8 || dist2 < 5.0 {
            hordir = hor(reach.end - ms.origin);
            hordir.normalize();
            if dist1 < 24.0 {
                self.ea_jump(ms.client);
            } else if dist1 < 32.0 {
                self.ea_delayed_jump(ms.client);
            }
            self.ea_move(ms.client, hordir, 600.0);
            ms.jumpreach = ms.lastreachnum;
        } else {
            hordir = hor(runstart - ms.origin);
            hordir.normalize();
            if dist2 > 80.0 {
                dist2 = 80.0;
            }
            let speed = 400.0 - (400.0 - 5.0 * dist2);
            self.ea_move(ms.client, hordir, speed);
        }
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_Jump`: full air control towards the end once
    /// jumped.
    pub fn bot_finish_travel_jump(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        if ms.jumpreach == 0 {
            return result;
        }
        let mut hordir = hor(reach.end - ms.origin);
        let dist = hordir.normalize();
        let mut hordir2 = hor(reach.end - reach.start);
        hordir2.normalize();
        if (hordir.dot(hordir2) as f64) < -0.5 && dist < 24.0 {
            return result;
        }
        self.ea_move(ms.client, hordir, 800.0);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_Ladder`: face along the ladder and move forward.
    pub fn bot_travel_ladder(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut dir = reach.end - ms.origin;
        dir.normalize();
        let viewdir = Vec3([dir[0], dir[1], 3.0 * dir[2]]);
        result.ideal_viewangles = vectoangles(viewdir);
        self.ea_move(ms.client, Vec3::ZERO, 0.0);
        self.ea_move_forward(ms.client);
        result.flags |= MOVERESULT_MOVEMENTVIEW;
        result.movedir = dir;
        result
    }

    /// `BotTravel_Teleport`: walk into the teleporter.
    pub fn bot_travel_teleport(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        if ms.moveflags & MFL_TELEPORTED != 0 {
            return result;
        }
        let mut hordir = reach.start - ms.origin;
        if ms.moveflags & MFL_SWIMMING == 0 {
            hordir[2] = 0.0;
        }
        let dist = hordir.normalize();
        self.bot_check_blocked(imp, ms, hordir, true, &mut result);
        self.ea_move(ms.client, hordir, if dist < 30.0 { 200.0 } else { 400.0 });
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.flags |= MOVERESULT_SWIMVIEW;
        }
        result.movedir = hordir;
        result
    }

    /// The approach shared by elevators and func_bobbing when the bot is
    /// not on the mover and the mover is in place: go to the reachability
    /// start or the mover center, whichever fits.
    fn approach_mover(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
        dir1: Vec3,
        dist1: f32,
        result: &mut BotMoveResult,
    ) {
        let bottomcenter = self.mover_bottom_center(imp, reach);
        let mut dir2 = bottomcenter - ms.origin;
        if ms.moveflags & MFL_SWIMMING == 0 {
            dir2[2] = 0.0;
        }
        let dist2 = dir2.normalize();
        // close to the start, closer to the center, or between them
        let (dir, mut dist) = if dist1 < 20.0 || dist2 < dist1 || dir1.dot(dir2) < 0.0 {
            (dir2, dist2)
        } else {
            (dir1, dist1)
        };
        self.bot_check_blocked(imp, ms, dir, false, result);
        if dist > 60.0 {
            dist = 60.0;
        }
        let speed = 400.0 - (400.0 - 6.0 * dist);
        if ms.moveflags & MFL_SWIMMING == 0 && !self.bot_check_barrier_jump(imp, ms, dir, 50.0) {
            self.ea_move(ms.client, dir, speed);
        }
        result.movedir = dir;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.flags |= MOVERESULT_SWIMVIEW;
        }
    }

    /// The part shared by elevators and func_bobbing when the bot is near
    /// the reachability end: step off and drop the reachability.
    fn move_to_mover_reach_end(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        dir: Vec3,
        mut dist: f32,
        result: &mut BotMoveResult,
    ) {
        if dist > 60.0 {
            dist = 60.0;
        }
        let speed = 360.0 - (360.0 - 6.0 * dist);
        if (ms.moveflags & MFL_SWIMMING != 0 || !self.bot_check_barrier_jump(imp, ms, dir, 50.0))
            && speed > 5.0
        {
            self.ea_move(ms.client, dir, speed);
        }
        result.movedir = dir;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.flags |= MOVERESULT_SWIMVIEW;
        }
        ms.reachability_time = 0.0;
    }

    /// Waiting next to a mover that isn't in place yet: stay near the
    /// reachability start.
    fn wait_for_mover(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        dir: Vec3,
        mut dist: f32,
        result: &mut BotMoveResult,
    ) {
        self.bot_check_blocked(imp, ms, dir, false, result);
        if dist > 60.0 {
            dist = 60.0;
        }
        let speed = 360.0 - (360.0 - 6.0 * dist);
        if ms.moveflags & MFL_SWIMMING == 0
            && !self.bot_check_barrier_jump(imp, ms, dir, 50.0)
            && speed > 5.0
        {
            self.ea_move(ms.client, dir, speed);
        }
        result.movedir = dir;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.flags |= MOVERESULT_SWIMVIEW;
        }
    }

    /// On a mover, away from the reachability end: go to the mover center.
    fn move_to_mover_center(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
        result: &mut BotMoveResult,
    ) {
        let bottomcenter = self.mover_bottom_center(imp, reach);
        let mut hordir = hor(bottomcenter - ms.origin);
        let mut dist = hordir.normalize();
        if dist > 10.0 {
            if dist > 100.0 {
                dist = 100.0;
            }
            let speed = 400.0 - (400.0 - 4.0 * dist);
            self.ea_move(ms.client, hordir, speed);
            result.movedir = hordir;
        }
    }

    /// On a mover at the reachability end height: step off towards the end.
    fn step_off_mover(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
        result: &mut BotMoveResult,
    ) {
        let mut hordir = hor(reach.end - ms.origin);
        hordir.normalize();
        if !self.bot_check_barrier_jump(imp, ms, hordir, 100.0) {
            self.ea_move(ms.client, hordir, 400.0);
        }
        result.movedir = hordir;
    }

    /// `BotTravel_Elevator`: get onto the plat when it is down, ride it,
    /// and step off at the top.
    ///
    /// ioq3 fix: the height difference to the end uses `fabsf`; retail
    /// used the integer `abs`, truncating it.
    pub fn bot_travel_elevator(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        if self.bot_on_mover(imp, ms.origin, ms.entitynum, reach) {
            if (ms.origin[2] - reach.end[2]).abs() < self.sv_maxbarrier() {
                self.step_off_mover(imp, ms, reach, &mut result);
            } else {
                self.move_to_mover_center(imp, ms, reach, &mut result);
            }
            return result;
        }
        let dir = reach.end - ms.origin;
        let dist = dir.length();
        if dist < 64.0 {
            self.move_to_mover_reach_end(imp, ms, dir, dist, &mut result);
            return result;
        }
        let mut dir1 = reach.start - ms.origin;
        if ms.moveflags & MFL_SWIMMING == 0 {
            dir1[2] = 0.0;
        }
        let dist1 = dir1.normalize();
        if !self.mover_down(imp, reach) {
            // not a failure: wait for the plat to come down
            self.wait_for_mover(imp, ms, dir1, dist1, &mut result);
            result.kind = RESULTTYPE_ELEVATORUP;
            result.flags |= MOVERESULT_WAITING;
            return result;
        }
        self.approach_mover(imp, ms, reach, dir1, dist1, &mut result);
        result
    }

    /// `BotFinishTravel_Elevator`: move towards whichever of the plat
    /// bottom and the reachability end is closer in height.
    pub fn bot_finish_travel_elevator(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let result = BotMoveResult::default();
        let bottomcenter = self.mover_bottom_center(imp, reach);
        let mut bottomdir = bottomcenter - ms.origin;
        let mut topdir = reach.end - ms.origin;
        if bottomdir[2].abs() < topdir[2].abs() {
            bottomdir.normalize();
            self.ea_move(ms.client, bottomdir, 300.0);
        } else {
            topdir.normalize();
            self.ea_move(ms.client, topdir, 300.0);
        }
        result
    }

    /// `BotFuncBobStartEnd`: the func_bobbing's center at both ends of its
    /// motion and now: `(start, end, origin)`. The reachability packs the
    /// spawnflags in the high half of `facenum` and the two end positions
    /// along the motion axis in `edgenum`.
    pub fn bot_func_bob_start_end(
        &mut self,
        imp: &mut dyn BotImport,
        reach: &AasReachability,
    ) -> (Vec3, Vec3, Vec3) {
        let modelnum = reach.facenum & 0x0000_FFFF;
        let Some(mut origin) = self.aas.origin_of_mover_with_model_num(modelnum) else {
            bot_print!(
                PRT_MESSAGE,
                "BotFuncBobStartEnd: no entity with model {}\n",
                modelnum
            );
            // C left the origin untouched (uninitialized in the callers)
            return (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        };
        let (mins, maxs, _) = self
            .aas
            .bsp_model_mins_maxs_origin(imp, modelnum, Vec3::ZERO);
        let mid = (mins + maxs) * 0.5;
        let mut start = mid;
        let mut end = mid;
        let spawnflags = reach.facenum >> 16;
        // sign-extend the two 16-bit halves
        let num0 = (reach.edgenum >> 16) as i16 as i32;
        let num1 = (reach.edgenum & 0x0000_FFFF) as i16 as i32;
        let axis = if spawnflags & 1 != 0 {
            0
        } else if spawnflags & 2 != 0 {
            1
        } else {
            2
        };
        start[axis] = num0 as f32;
        end[axis] = num1 as f32;
        for i in 0..3 {
            if i == axis {
                origin[i] += mid[i];
            } else {
                origin[i] = mid[i];
            }
        }
        (start, end, origin)
    }

    /// `BotTravel_FuncBobbing`: like the elevator, waiting for the
    /// func_bobbing to reach its start.
    pub fn bot_travel_func_bobbing(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let (bob_start, bob_end, bob_origin) = self.bot_func_bob_start_end(imp, reach);
        if self.bot_on_mover(imp, ms.origin, ms.entitynum, reach) {
            if (bob_origin - bob_end).length() < 24.0 {
                self.step_off_mover(imp, ms, reach, &mut result);
            } else {
                self.move_to_mover_center(imp, ms, reach, &mut result);
            }
            return result;
        }
        let dir = reach.end - ms.origin;
        let dist = dir.length();
        if dist < 64.0 {
            self.move_to_mover_reach_end(imp, ms, dir, dist, &mut result);
            return result;
        }
        let mut dir1 = reach.start - ms.origin;
        if ms.moveflags & MFL_SWIMMING == 0 {
            dir1[2] = 0.0;
        }
        let dist1 = dir1.normalize();
        if (bob_origin - bob_start).length() > 16.0 {
            // not a failure: wait for the func_bobbing to arrive
            self.wait_for_mover(imp, ms, dir1, dist1, &mut result);
            result.kind = RESULTTYPE_WAITFORFUNCBOBBING;
            result.flags |= MOVERESULT_WAITING;
            return result;
        }
        self.approach_mover(imp, ms, reach, dir1, dist1, &mut result);
        result
    }

    /// `BotFinishTravel_FuncBobbing`.
    ///
    /// Near the end, C moves along `bob_origin - bob_end` (not the
    /// direction it just computed towards the reachability end); kept.
    pub fn bot_finish_travel_func_bobbing(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let (_, bob_end, bob_origin) = self.bot_func_bob_start_end(imp, reach);
        let dir = bob_origin - bob_end;
        let dist = dir.length();
        if dist < 16.0 {
            let mut hordir = reach.end - ms.origin;
            if ms.moveflags & MFL_SWIMMING == 0 {
                hordir[2] = 0.0;
            }
            let mut dist = hordir.normalize();
            if dist > 60.0 {
                dist = 60.0;
            }
            let speed = 360.0 - (360.0 - 6.0 * dist);
            if speed > 5.0 {
                self.ea_move(ms.client, dir, speed);
            }
            result.movedir = dir;
            if ms.moveflags & MFL_SWIMMING != 0 {
                result.flags |= MOVERESULT_SWIMVIEW;
            }
        } else {
            let bottomcenter = self.mover_bottom_center(imp, reach);
            let mut hordir = bottomcenter - ms.origin;
            if ms.moveflags & MFL_SWIMMING == 0 {
                hordir[2] = 0.0;
            }
            let mut dist = hordir.normalize();
            if dist > 5.0 {
                if dist > 100.0 {
                    dist = 100.0;
                }
                let speed = 400.0 - (400.0 - 4.0 * dist);
                self.ea_move(ms.client, hordir, speed);
                result.movedir = hordir;
            }
        }
        result
    }

    /// `GrappleState`: 0 no grapple, 1 the hook is flying, 2 it is pulling.
    pub fn grapple_state(&self, ms: &BotMovestate, _reach: &AasReachability) -> i32 {
        if ms.moveflags & MFL_GRAPPLEPULL != 0 {
            return 2;
        }
        let missile = self.libvars.get_value("entitytypemissile") as i32;
        let grapple = self.libvars.get_value("weapindex_grapple") as i32;
        let mut i = self.aas.next_entity(0);
        while i != 0 {
            if self.aas.entity_type(i) == missile && self.aas.entity_info(i).weapon == grapple {
                return 1;
            }
            i = self.aas.next_entity(i);
        }
        0
    }

    /// `EA_Command` with the command held in libvar `var`
    /// (`cmd_grappleon` / `cmd_grappleoff`).
    fn grapple_command(&mut self, imp: &mut dyn BotImport, client: i32, var: &str) {
        let cmd = self.libvars.get_string(var);
        self.ea_command(imp, client, &cmd);
    }

    /// `BotResetGrapple`: releases the grapple once the bot no longer
    /// follows a grapple reachability.
    pub fn bot_reset_grapple(&mut self, imp: &mut dyn BotImport, ms: &mut BotMovestate) {
        let reach = self.aas.reachability_from_num(ms.lastreachnum);
        if reach.traveltype & TRAVELTYPE_MASK != TRAVEL_GRAPPLEHOOK
            && (ms.moveflags & MFL_ACTIVEGRAPPLE != 0 || ms.grapplevisible_time != 0.0)
        {
            if self.offhandgrapple() != 0.0 {
                self.grapple_command(imp, ms.client, "cmd_grappleoff");
            }
            ms.moveflags &= !MFL_ACTIVEGRAPPLE;
            ms.grapplevisible_time = 0.0;
        }
    }

    /// Ends a grapple reachability: release the hook and time it out.
    fn end_grapple(&mut self, imp: &mut dyn BotImport, ms: &mut BotMovestate) {
        if self.offhandgrapple() != 0.0 {
            self.grapple_command(imp, ms.client, "cmd_grappleoff");
        }
        ms.moveflags &= !MFL_ACTIVEGRAPPLE;
        ms.moveflags |= MFL_GRAPPLERESET;
        ms.reachability_time = 0.0;
    }

    /// `BotTravel_Grapple`: go to the start, aim at the end, fire the hook
    /// and hold on until it stops pulling the bot closer.
    pub fn bot_travel_grapple(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        if ms.moveflags & MFL_GRAPPLERESET != 0 {
            if self.offhandgrapple() != 0.0 {
                self.grapple_command(imp, ms.client, "cmd_grappleoff");
            }
            ms.moveflags &= !MFL_ACTIVEGRAPPLE;
            return result;
        }
        if self.offhandgrapple() as i32 == 0 {
            result.weapon = self.libvars.get_value("weapindex_grapple") as i32;
            result.flags |= MOVERESULT_MOVEMENTWEAPON;
        }
        let now = self.aas.time;
        if ms.moveflags & MFL_ACTIVEGRAPPLE != 0 {
            let state = self.grapple_state(ms, reach);
            let dist = hor(reach.end - ms.origin).length();
            if state != 0 && dist < 48.0 {
                // arrived: no more progress
                if ms.lastgrappledist - dist < 1.0 {
                    self.end_grapple(imp, ms);
                    return result;
                }
            } else if state == 0 || (state == 2 && dist > ms.lastgrappledist - 2.0) {
                // hook gone, or hooked without pulling closer, for a while
                if (ms.grapplevisible_time as f64) < now as f64 - 0.4 {
                    self.end_grapple(imp, ms);
                    return result;
                }
            } else {
                ms.grapplevisible_time = now;
            }
            if self.offhandgrapple() as i32 == 0 {
                self.ea_attack(ms.client);
            }
            ms.lastgrappledist = dist;
        } else {
            ms.grapplevisible_time = now;
            let mut dir = reach.start - ms.origin;
            if ms.moveflags & MFL_SWIMMING == 0 {
                dir[2] = 0.0;
            }
            let org = ms.origin + ms.viewoffset;
            let viewdir = reach.end - org;
            let dist = dir.normalize();
            result.ideal_viewangles = vectoangles(viewdir);
            result.flags |= MOVERESULT_MOVEMENTVIEW;
            if dist < 5.0
                && angle_diff(result.ideal_viewangles[0], ms.viewangles[0]).abs() < 2.0
                && angle_diff(result.ideal_viewangles[1], ms.viewangles[1]).abs() < 2.0
            {
                // fire only with a clear path for the hook
                let org = ms.origin + ms.viewoffset;
                let trace = self.aas.trace(
                    imp,
                    org,
                    Vec3::ZERO,
                    Vec3::ZERO,
                    reach.end,
                    ms.entitynum,
                    CONTENTS_SOLID,
                );
                if (reach.end - trace.endpos).length() > 16.0 {
                    result.failure = 1;
                    return result;
                }
                if self.offhandgrapple() != 0.0 {
                    self.grapple_command(imp, ms.client, "cmd_grappleon");
                } else {
                    self.ea_attack(ms.client);
                }
                ms.moveflags |= MFL_ACTIVEGRAPPLE;
                ms.lastgrappledist = 999999.0;
            } else {
                let speed = if dist < 70.0 {
                    300.0 - (300.0 - 4.0 * dist)
                } else {
                    400.0
                };
                self.bot_check_blocked(imp, ms, dir, true, &mut result);
                self.ea_move(ms.client, dir, speed);
                result.movedir = dir;
            }
            // left the start area before grappling
            let areanum = self.aas.point_area_num(ms.origin);
            if areanum != 0 && areanum != ms.reachareanum {
                ms.reachability_time = 0.0;
            }
        }
        result
    }

    /// The common part of the rocket and BFG jumps: go to the start; once
    /// there and looking down, jump and fire.
    fn bot_travel_weapon_jump(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
        weapon: i32,
        aim_first: bool,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut hordir = hor(reach.start - ms.origin);
        let mut dist = hordir.normalize();
        if aim_first {
            result.ideal_viewangles = vectoangles(hordir);
            result.ideal_viewangles[PITCH] = 90.0;
        }
        if dist < 5.0
            && angle_diff(result.ideal_viewangles[0], ms.viewangles[0]).abs() < 5.0
            && angle_diff(result.ideal_viewangles[1], ms.viewangles[1]).abs() < 5.0
        {
            hordir = hor(reach.end - ms.origin);
            hordir.normalize();
            self.ea_jump(ms.client);
            self.ea_attack(ms.client);
            self.ea_move(ms.client, hordir, 800.0);
            ms.jumpreach = ms.lastreachnum;
        } else {
            if dist > 80.0 {
                dist = 80.0;
            }
            let speed = 400.0 - (400.0 - 5.0 * dist);
            self.ea_move(ms.client, hordir, speed);
        }
        // look straight down in the movement direction
        result.ideal_viewangles = vectoangles(hordir);
        result.ideal_viewangles[PITCH] = 90.0;
        self.ea_view(ms.client, result.ideal_viewangles);
        result.flags |= MOVERESULT_MOVEMENTVIEWSET;
        self.ea_select_weapon(ms.client, weapon);
        result.weapon = weapon;
        result.flags |= MOVERESULT_MOVEMENTWEAPON;
        result.movedir = hordir;
        result
    }

    /// `BotTravel_RocketJump`.
    pub fn bot_travel_rocket_jump(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let weapon = self.libvars.get_value("weapindex_rocketlauncher") as i32;
        self.bot_travel_weapon_jump(ms, reach, weapon, true)
    }

    /// `BotTravel_BFGJump`.
    ///
    /// C compares the still-unset ideal view angles with the bot's view
    /// (garbage in retail, zero with ioq3's cleared result); zero is used.
    pub fn bot_travel_bfg_jump(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let weapon = self.libvars.get_value("weapindex_bfg10k") as i32;
        self.bot_travel_weapon_jump(ms, reach, weapon, false)
    }

    /// `BotFinishTravel_WeaponJump`: air control towards the end once
    /// jumped.
    pub fn bot_finish_travel_weapon_jump(
        &mut self,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        if ms.jumpreach == 0 {
            return result;
        }
        let (hordir, speed) = self
            .bot_air_control(ms.origin, ms.velocity, reach.end)
            .unwrap_or_else(|| {
                let mut hordir = hor(reach.end - ms.origin);
                hordir.normalize();
                (hordir, 400.0)
            });
        self.ea_move(ms.client, hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotTravel_JumpPad`: walk onto the jump pad.
    pub fn bot_travel_jump_pad(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut hordir = hor(reach.start - ms.origin);
        hordir.normalize();
        self.bot_check_blocked(imp, ms, hordir, true, &mut result);
        self.ea_move(ms.client, hordir, 400.0);
        result.movedir = hordir;
        result
    }

    /// `BotFinishTravel_JumpPad`: air control towards the end.
    pub fn bot_finish_travel_jump_pad(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        reach: &AasReachability,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let (hordir, speed) = self
            .bot_air_control(ms.origin, ms.velocity, reach.end)
            .unwrap_or_else(|| {
                let mut hordir = hor(reach.end - ms.origin);
                hordir.normalize();
                (hordir, 400.0)
            });
        self.bot_check_blocked(imp, ms, hordir, true, &mut result);
        self.ea_move(ms.client, hordir, speed);
        result.movedir = hordir;
        result
    }

    /// `BotMoveInGoalArea`: in the goal area, head straight for the goal.
    pub fn bot_move_in_goal_area(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        goal: &BotGoal,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        let mut dir = goal.origin - ms.origin;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.traveltype = TRAVEL_SWIM;
        } else {
            dir[2] = 0.0;
            result.traveltype = TRAVEL_WALK;
        }
        let mut dist = dir.normalize();
        if dist > 100.0 {
            dist = 100.0;
        }
        let mut speed = 400.0 - (400.0 - 4.0 * dist);
        if speed < 10.0 {
            speed = 0.0;
        }
        self.bot_check_blocked(imp, ms, dir, true, &mut result);
        self.ea_move(ms.client, dir, speed);
        result.movedir = dir;
        if ms.moveflags & MFL_SWIMMING != 0 {
            result.ideal_viewangles = vectoangles(dir);
            result.flags |= MOVERESULT_SWIMVIEW;
        }
        ms.lastreachnum = 0;
        ms.lastareanum = 0;
        ms.lastgoalareanum = goal.areanum;
        ms.lastorigin = ms.origin;
        result
    }

    /// `BotMoveToGoal`: one frame of movement towards `goal` using the
    /// travel types in `travelflags`.
    ///
    /// ioq3 fix: the elevator case of the reachability timeout tests
    /// `MOVERESULT_ONTOPOF_ELEVATOR` (retail tested the func_bobbing flag
    /// twice).
    pub fn bot_move_to_goal(
        &mut self,
        imp: &mut dyn BotImport,
        movestate: i32,
        goal: Option<&BotGoal>,
        travelflags: i32,
    ) -> BotMoveResult {
        let mut result = BotMoveResult::default();
        self.with_move_state(movestate, (), |bl, ms| {
            bl.move_to_goal(imp, ms, goal, travelflags, &mut result)
        });
        result
    }

    /// Marks the result as standing on an obstacle entity.
    fn on_top_of_obstacle(result: &mut BotMoveResult, ent: i32) {
        result.blocked = 1;
        result.blockentity = ent;
        result.flags |= MOVERESULT_ONTOPOFOBSTACLE;
    }

    /// Standing on a plat or func_bobbing (`traveltype`) without using its
    /// reachability: switch to one of the mover's reachabilities. False
    /// (and the result marked) if it has none.
    fn adopt_mover_reachability(
        &mut self,
        ms: &mut BotMovestate,
        ent: i32,
        modelnum: i32,
        traveltype: i32,
        what: &str,
        result: &mut BotMoveResult,
    ) -> bool {
        let reach = self.aas.reachability_from_num(ms.lastreachnum);
        // the reachability's face number is the mover's model number
        if reach.traveltype & TRAVELTYPE_MASK != traveltype
            || reach.facenum & 0x0000_FFFF != modelnum
        {
            let reachnum = self.aas.next_model_reachability(0, modelnum);
            if reachnum != 0 {
                let reach = self.aas.reachability_from_num(reachnum);
                ms.lastreachnum = reachnum;
                ms.reachability_time = self.aas.time + bot_reachability_time(&reach) as f32;
            } else {
                if self.bot_developer() {
                    bot_print!(
                        PRT_MESSAGE,
                        "client {}: on {} without reachability\n",
                        ms.client,
                        what
                    );
                }
                Self::on_top_of_obstacle(result, ent);
                return false;
            }
        }
        true
    }

    /// The body of `BotMoveToGoal` for a valid movement state.
    fn move_to_goal(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        goal: Option<&BotGoal>,
        travelflags: i32,
        result: &mut BotMoveResult,
    ) {
        // before the goal check: a bot stuck to a wall may lose its goals
        self.bot_reset_grapple(imp, ms);
        let Some(goal) = goal else {
            result.failure = 1;
            return;
        };
        ms.moveflags &= !(MFL_SWIMMING | MFL_AGAINSTLADDER);
        // the game may have set MFL_ONGROUND too
        if self
            .aas
            .on_ground(imp, ms.origin, ms.presencetype, ms.entitynum)
        {
            ms.moveflags |= MFL_ONGROUND;
        }
        if ms.moveflags & MFL_ONGROUND != 0 {
            let ent = self.bot_on_top_of_entity(imp, ms);
            if ent != -1 {
                let modelnum = self.aas.entity_modelindex(ent);
                if modelnum >= 0 && modelnum < MAX_MODELS as i32 {
                    match self.model_type(modelnum) {
                        MODELTYPE_FUNC_PLAT => {
                            if !self.adopt_mover_reachability(
                                ms,
                                ent,
                                modelnum,
                                TRAVEL_ELEVATOR,
                                "func_plat",
                                result,
                            ) {
                                return;
                            }
                            result.flags |= MOVERESULT_ONTOPOF_ELEVATOR;
                        }
                        MODELTYPE_FUNC_BOB => {
                            if !self.adopt_mover_reachability(
                                ms,
                                ent,
                                modelnum,
                                TRAVEL_FUNCBOB,
                                "func_bobbing",
                                result,
                            ) {
                                return;
                            }
                            result.flags |= MOVERESULT_ONTOPOF_FUNCBOB;
                        }
                        MODELTYPE_FUNC_STATIC | MODELTYPE_FUNC_DOOR => {
                            // maybe a door used as a bridge
                            ms.areanum = self.bot_fuzzy_point_reachability_area(ms.origin);
                            if self.aas.area_reachability(ms.areanum) == 0 {
                                Self::on_top_of_obstacle(result, ent);
                                return;
                            }
                        }
                        _ => {
                            Self::on_top_of_obstacle(result, ent);
                            return;
                        }
                    }
                }
            }
        }
        if self.aas.swimming(imp, ms.origin) {
            ms.moveflags |= MFL_SWIMMING;
        }
        if self.aas.against_ladder(ms.origin) {
            ms.moveflags |= MFL_AGAINSTLADDER;
        }
        if ms.moveflags & (MFL_ONGROUND | MFL_SWIMMING | MFL_AGAINSTLADDER) != 0 {
            self.move_to_goal_grounded(imp, ms, goal, travelflags, result);
        } else {
            self.move_to_goal_airborne(imp, ms, goal, travelflags, result);
        }
        // FIXME in C: shortening the reachability time here
        if result.blocked != 0 {
            ms.reachability_time -= 10.0 * ms.thinktime;
        }
        ms.lastorigin = ms.origin;
    }

    /// `BotMoveToGoal` on the ground, swimming or on a ladder: choose or
    /// keep a reachability and start traveling it.
    fn move_to_goal_grounded(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        goal: &BotGoal,
        travelflags: i32,
        result: &mut BotMoveResult,
    ) {
        ms.areanum = self.bot_fuzzy_point_reachability_area(ms.origin);
        if ms.areanum == 0 {
            result.failure = 1;
            result.blocked = 1;
            result.blockentity = 0;
            result.kind = RESULTTYPE_INSOLIDAREA;
            return;
        }
        if ms.areanum == goal.areanum {
            *result = self.bot_move_in_goal_area(imp, ms, goal);
            return;
        }
        let now = self.aas.time;
        // keep last frame's reachability if it is still good
        let mut reachnum = ms.lastreachnum;
        if reachnum != 0 {
            let reach = self.aas.reachability_from_num(reachnum);
            let tt = reach.traveltype & TRAVELTYPE_MASK;
            if self.aas.travel_flag_for_type(reach.traveltype) & travelflags == 0 {
                reachnum = 0;
            } else if tt == TRAVEL_GRAPPLEHOOK {
                if ms.reachability_time < now || ms.moveflags & MFL_GRAPPLERESET != 0 {
                    reachnum = 0;
                }
            } else if tt == TRAVEL_ELEVATOR || tt == TRAVEL_FUNCBOB {
                if result.flags & (MOVERESULT_ONTOPOF_ELEVATOR | MOVERESULT_ONTOPOF_FUNCBOB) != 0 {
                    ms.reachability_time = now + 5.0;
                }
                // reached the area the mover leads to, or timed out
                if ms.areanum == reach.areanum || ms.reachability_time < now {
                    reachnum = 0;
                }
            } else if ms.lastgoalareanum != goal.areanum
                || ms.reachability_time < now
                || ms.lastareanum != ms.areanum
            {
                // new goal, timeout or area change
                reachnum = 0;
            }
        }
        let mut resultflags = 0;
        if reachnum == 0 {
            let avoidspots = ms.avoidspots;
            reachnum = self.bot_get_reachability_to_goal(
                ms.origin,
                ms.areanum,
                ms.lastgoalareanum,
                ms.lastareanum,
                &ms.avoidreach,
                &ms.avoidreachtimes,
                &ms.avoidreachtries,
                goal,
                travelflags,
                travelflags,
                &avoidspots[..ms.numavoidspots.clamp(0, MAX_AVOIDSPOTS as i32) as usize],
                Some(&mut resultflags),
            );
            ms.reachareanum = ms.areanum;
            // per-reachability state for jumps and the grapple
            ms.jumpreach = 0;
            ms.moveflags &= !MFL_GRAPPLERESET;
            if reachnum != 0 {
                let reach = self.aas.reachability_from_num(reachnum);
                ms.reachability_time = self.aas.time + bot_reachability_time(&reach) as f32;
                self.bot_add_to_avoid_reach(ms, reachnum, AVOIDREACH_TIME);
            }
        }
        ms.lastreachnum = reachnum;
        ms.lastgoalareanum = goal.areanum;
        ms.lastareanum = ms.areanum;
        if reachnum == 0 {
            result.failure = 1;
            result.flags |= resultflags;
            return;
        }
        let reach = self.aas.reachability_from_num(reachnum);
        result.traveltype = reach.traveltype;
        let r = match reach.traveltype & TRAVELTYPE_MASK {
            TRAVEL_WALK => Some(self.bot_travel_walk(imp, ms, &reach)),
            TRAVEL_CROUCH => Some(self.bot_travel_crouch(imp, ms, &reach)),
            TRAVEL_BARRIERJUMP => Some(self.bot_travel_barrier_jump(imp, ms, &reach)),
            TRAVEL_LADDER => Some(self.bot_travel_ladder(ms, &reach)),
            TRAVEL_WALKOFFLEDGE => Some(self.bot_travel_walk_off_ledge(imp, ms, &reach)),
            TRAVEL_JUMP => Some(self.bot_travel_jump(imp, ms, &reach)),
            TRAVEL_SWIM => Some(self.bot_travel_swim(imp, ms, &reach)),
            TRAVEL_WATERJUMP => Some(self.bot_travel_water_jump(ms, &reach)),
            TRAVEL_TELEPORT => Some(self.bot_travel_teleport(imp, ms, &reach)),
            TRAVEL_ELEVATOR => Some(self.bot_travel_elevator(imp, ms, &reach)),
            TRAVEL_GRAPPLEHOOK => Some(self.bot_travel_grapple(imp, ms, &reach)),
            TRAVEL_ROCKETJUMP => Some(self.bot_travel_rocket_jump(ms, &reach)),
            TRAVEL_BFGJUMP => Some(self.bot_travel_bfg_jump(ms, &reach)),
            TRAVEL_JUMPPAD => Some(self.bot_travel_jump_pad(imp, ms, &reach)),
            TRAVEL_FUNCBOB => Some(self.bot_travel_func_bobbing(imp, ms, &reach)),
            tt => {
                bot_print!(PRT_FATAL, "travel type {} not implemented yet\n", tt);
                None
            }
        };
        if let Some(r) = r {
            *result = r;
        }
        result.traveltype = reach.traveltype;
        result.flags |= resultflags;
    }

    /// `BotMoveToGoal` in the air: finish the reachability being traveled,
    /// first finding out about jump pads the bot hit by accident.
    fn move_to_goal_airborne(
        &mut self,
        imp: &mut dyn BotImport,
        ms: &mut BotMovestate,
        goal: &BotGoal,
        travelflags: i32,
        result: &mut BotMoveResult,
    ) {
        let mut foundjumppad = false;
        // look back along the velocity for a jump pad area
        let end = ms.origin.ma(-2.0 * ms.thinktime, ms.velocity);
        let (areas, _) = self.aas.trace_areas(ms.origin, end, 16);
        for &area in areas.iter().rev() {
            if !self.aas.area_jump_pad(area) {
                continue;
            }
            foundjumppad = true;
            let avoidspots = ms.avoidspots;
            let lastreachnum = self.bot_get_reachability_to_goal(
                end,
                area,
                ms.lastgoalareanum,
                ms.lastareanum,
                &ms.avoidreach,
                &ms.avoidreachtimes,
                &ms.avoidreachtries,
                goal,
                travelflags,
                TFL_JUMPPAD,
                &avoidspots[..ms.numavoidspots.clamp(0, MAX_AVOIDSPOTS as i32) as usize],
                None,
            );
            if lastreachnum != 0 {
                ms.lastreachnum = lastreachnum;
                ms.lastareanum = area;
                break;
            }
            // no route: take any jump pad reachability of the area
            let mut r = self.aas.next_area_reachability(area, 0);
            while r != 0 {
                if self.aas.reachability_from_num(r).traveltype & TRAVELTYPE_MASK == TRAVEL_JUMPPAD
                {
                    ms.lastreachnum = r;
                    ms.lastareanum = area;
                    break;
                }
                r = self.aas.next_area_reachability(area, r);
            }
            if r != 0 {
                break;
            }
        }
        if self.bot_developer() && foundjumppad && ms.lastreachnum == 0 {
            bot_print!(
                PRT_MESSAGE,
                "client {} didn't find jumppad reachability\n",
                ms.client
            );
        }
        if ms.lastreachnum == 0 {
            return;
        }
        let reach = self.aas.reachability_from_num(ms.lastreachnum);
        result.traveltype = reach.traveltype;
        let r = match reach.traveltype & TRAVELTYPE_MASK {
            // walking uses the normal travel function in the air too
            TRAVEL_WALK => Some(self.bot_travel_walk(imp, ms, &reach)),
            TRAVEL_CROUCH | TRAVEL_TELEPORT => None,
            TRAVEL_BARRIERJUMP => Some(self.bot_finish_travel_barrier_jump(imp, ms, &reach)),
            TRAVEL_LADDER => Some(self.bot_travel_ladder(ms, &reach)),
            TRAVEL_WALKOFFLEDGE => Some(self.bot_finish_travel_walk_off_ledge(imp, ms, &reach)),
            TRAVEL_JUMP => Some(self.bot_finish_travel_jump(ms, &reach)),
            TRAVEL_SWIM => Some(self.bot_travel_swim(imp, ms, &reach)),
            TRAVEL_WATERJUMP => Some(self.bot_finish_travel_water_jump(imp, ms, &reach)),
            TRAVEL_ELEVATOR => Some(self.bot_finish_travel_elevator(imp, ms, &reach)),
            TRAVEL_GRAPPLEHOOK => Some(self.bot_travel_grapple(imp, ms, &reach)),
            TRAVEL_ROCKETJUMP | TRAVEL_BFGJUMP => {
                Some(self.bot_finish_travel_weapon_jump(ms, &reach))
            }
            TRAVEL_JUMPPAD => Some(self.bot_finish_travel_jump_pad(imp, ms, &reach)),
            TRAVEL_FUNCBOB => Some(self.bot_finish_travel_func_bobbing(imp, ms, &reach)),
            tt => {
                bot_print!(PRT_FATAL, "(last) travel type {} not implemented yet\n", tt);
                None
            }
        };
        if let Some(r) = r {
            *result = r;
        }
        result.traveltype = reach.traveltype;
    }

    /// `BotResetAvoidReach`: clears the avoid list.
    pub fn bot_reset_avoid_reach(&mut self, movestate: i32) {
        self.with_move_state(movestate, (), |_, ms| {
            ms.avoidreach = [0; MAX_AVOIDREACH];
            ms.avoidreachtimes = [0.0; MAX_AVOIDREACH];
            ms.avoidreachtries = [0; MAX_AVOIDREACH];
        });
    }

    /// `BotResetLastAvoidReach`: takes the most recently added
    /// reachability off the avoid list.
    ///
    /// ioq3 fix: the tries of that entry are decremented; retail read the
    /// count one past the array.
    pub fn bot_reset_last_avoid_reach(&mut self, movestate: i32) {
        self.with_move_state(movestate, (), |_, ms| {
            let mut latesttime = 0.0f32;
            let mut latest = 0;
            for (i, &t) in ms.avoidreachtimes.iter().enumerate() {
                if t > latesttime {
                    latesttime = t;
                    latest = i;
                }
            }
            if latesttime != 0.0 {
                ms.avoidreachtimes[latest] = 0.0;
                if ms.avoidreachtries[latest] > 0 {
                    ms.avoidreachtries[latest] -= 1;
                }
            }
        });
    }

    /// `BotResetMoveState`: clears the whole state.
    pub fn bot_reset_move_state(&mut self, movestate: i32) {
        self.with_move_state(movestate, (), |_, ms| *ms = BotMovestate::default());
    }

    /// `BotSetupMoveAI`: classifies the brush models and creates the
    /// movement libvars.
    pub fn bot_setup_move_ai(&mut self) -> i32 {
        self.bot_set_brush_model_types();
        let lv = &mut self.libvars;
        lv.value("sv_step", "18");
        lv.value("sv_maxbarrier", "32");
        lv.value("sv_gravity", "800");
        lv.value("weapindex_rocketlauncher", "5");
        lv.value("weapindex_bfg10k", "9");
        lv.value("weapindex_grapple", "10");
        lv.value("entitytypemissile", "3");
        lv.value("offhandgrapple", "0");
        lv.value("cmd_grappleon", "grappleon");
        lv.value("cmd_grappleoff", "grappleoff");
        BLERR_NOERROR
    }

    /// `BotShutdownMoveAI`: frees all movement states.
    pub fn bot_shutdown_move_ai(&mut self) {
        for s in self.movement.states.iter_mut() {
            *s = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BspTrace;

    /// An engine with nothing in the world: traces hit nothing.
    struct EmptyWorld<F: FnMut(&str) -> Option<Vec<u8>>>(F);

    impl<F: FnMut(&str) -> Option<Vec<u8>>> BotImport for EmptyWorld<F> {
        fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, end: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace {
                fraction: 1.0,
                endpos: end,
                ent: ENTITYNUM_NONE,
                ..Default::default()
            }
        }
        fn entity_trace(
            &mut self,
            _: Vec3,
            _: Vec3,
            _: Vec3,
            end: Vec3,
            _: i32,
            _: i32,
        ) -> BspTrace {
            BspTrace {
                fraction: 1.0,
                endpos: end,
                ent: ENTITYNUM_NONE,
                ..Default::default()
            }
        }
        fn point_contents(&mut self, _: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            true
        }
        fn bsp_entity_data(&mut self) -> String {
            String::new()
        }
        fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
            Default::default()
        }
        fn bot_client_command(&mut self, _: i32, _: &str) {}
        fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
            (self.0)(qpath)
        }
        fn write_file(&mut self, _: &str, _: &[u8]) -> bool {
            false
        }
    }

    #[test]
    fn intersection_lines() {
        assert_eq!(
            intersection([0.0, 0.0], [10.0, 10.0], [0.0, 10.0], [10.0, 0.0]),
            Some([5.0, 5.0])
        );
        // truncated to integers
        assert_eq!(
            intersection([0.0, 0.0], [3.0, 1.0], [0.0, 1.0], [3.0, 0.0]),
            Some([1.0, 0.0])
        );
        assert_eq!(
            intersection([0.0, 0.0], [1.0, 1.0], [0.0, 1.0], [1.0, 2.0]),
            None
        );
    }

    #[test]
    fn angles_and_targets() {
        assert_eq!(angle_diff(350.0, 10.0), -20.0);
        assert_eq!(angle_diff(10.0, 350.0), 20.0);
        assert_eq!(angle_diff(30.0, 10.0), 20.0);
        assert_eq!(vectoangles(Vec3([0.0, 0.0, 1.0])), Vec3([-90.0, 0.0, 0.0]));
        assert_eq!(vectoangles(Vec3([0.0, 1.0, 0.0])), Vec3([-0.0, 90.0, 0.0]));
        let mut dist = 0.0;
        let mut target = Vec3::ZERO;
        assert!(!bot_add_to_target(
            Vec3::ZERO,
            Vec3([10.0, 0.0, 0.0]),
            25.0,
            &mut dist,
            &mut target
        ));
        assert_eq!((dist, target), (10.0, Vec3([10.0, 0.0, 0.0])));
        assert!(bot_add_to_target(
            Vec3([10.0, 0.0, 0.0]),
            Vec3([10.0, 40.0, 0.0]),
            25.0,
            &mut dist,
            &mut target
        ));
        assert_eq!((dist, target), (25.0, Vec3([10.0, 15.0, 0.0])));
        assert_eq!(
            bot_reachability_time(&AasReachability {
                traveltype: TRAVEL_ELEVATOR,
                ..Default::default()
            }),
            10
        );
        assert_eq!(
            bot_reachability_time(&AasReachability {
                traveltype: 0,
                ..Default::default()
            }),
            8
        );
        assert_eq!((PREDICTIONTIME_JUMP / 0.1) as i32, 30);
    }

    #[test]
    fn handles() {
        let mut bl = Botlib::default();
        for i in 1..=MAX_CLIENTS as i32 {
            assert_eq!(bl.bot_alloc_move_state(), i);
        }
        assert_eq!(bl.bot_alloc_move_state(), 0);
        bl.bot_free_move_state(3);
        assert!(bl.bot_move_state_from_handle(3).is_none());
        assert_eq!(bl.bot_alloc_move_state(), 3);
        bl.bot_free_move_state(0);
        bl.bot_free_move_state(MAX_CLIENTS as i32 + 1);
        bl.bot_shutdown_move_ai();
        assert!(bl.bot_move_state_from_handle(1).is_none());
        // bad handles are reported and ignored
        bl.bot_reset_move_state(1);
        assert_eq!(
            bl.bot_move_to_goal(&mut EmptyWorld(|_| None), 1, None, TFL_DEFAULT),
            BotMoveResult::default()
        );

        let h = bl.bot_alloc_move_state();
        let init = BotInitMove {
            origin: Vec3([1.0, 2.0, 3.0]),
            client: 4,
            entitynum: 5,
            thinktime: 0.1,
            presencetype: PRESENCE_NORMAL,
            or_moveflags: MFL_ONGROUND | MFL_WALK | MFL_BARRIERJUMP,
            ..Default::default()
        };
        bl.bot_init_move_state(h, &init);
        let ms = bl.bot_move_state_from_handle(h).unwrap();
        assert_eq!((ms.origin, ms.client, ms.entitynum), (init.origin, 4, 5));
        // only the flags owned by the game are copied
        assert_eq!(ms.moveflags, MFL_ONGROUND | MFL_WALK);
        bl.bot_init_move_state(h, &BotInitMove::default());
        assert_eq!(bl.bot_move_state_from_handle(h).unwrap().moveflags, 0);
        // no goal is a failure
        let r = bl.bot_move_to_goal(&mut EmptyWorld(|_| None), h, None, TFL_DEFAULT);
        assert_eq!(r.failure, 1);
        bl.bot_reset_move_state(h);
        assert_eq!(
            *bl.bot_move_state_from_handle(h).unwrap(),
            BotMovestate::default()
        );
    }

    #[test]
    fn avoid_reach_bookkeeping() {
        let mut bl = Botlib::default();
        let h = bl.bot_alloc_move_state();
        let mut ms = BotMovestate::default();
        bl.aas.time = 10.0;
        bl.bot_add_to_avoid_reach(&mut ms, 7, AVOIDREACH_TIME);
        assert_eq!(
            (
                ms.avoidreach[0],
                ms.avoidreachtimes[0],
                ms.avoidreachtries[0]
            ),
            (7, 16.0, 1)
        );
        bl.aas.time = 11.0;
        bl.bot_add_to_avoid_reach(&mut ms, 7, AVOIDREACH_TIME);
        assert_eq!((ms.avoidreachtimes[0], ms.avoidreachtries[0]), (17.0, 2));
        // a different reachability replaces the entry only once it expired
        bl.bot_add_to_avoid_reach(&mut ms, 8, AVOIDREACH_TIME);
        assert_eq!(ms.avoidreach[0], 7);
        bl.aas.time = 20.0;
        bl.bot_add_to_avoid_reach(&mut ms, 8, AVOIDREACH_TIME);
        assert_eq!((ms.avoidreach[0], ms.avoidreachtries[0]), (8, 1));
        // the same use count after expiry starts over
        bl.aas.time = 30.0;
        bl.bot_add_to_avoid_reach(&mut ms, 8, AVOIDREACH_TIME);
        assert_eq!(ms.avoidreachtries[0], 1);
        ms.avoidreachtries[0] = 3;
        bl.movement.states[h as usize] = Some(Box::new(ms));
        bl.bot_reset_last_avoid_reach(h);
        let ms = bl.bot_move_state_from_handle(h).unwrap();
        assert_eq!((ms.avoidreachtimes[0], ms.avoidreachtries[0]), (0.0, 2));
        bl.bot_reset_avoid_reach(h);
        let ms = bl.bot_move_state_from_handle(h).unwrap();
        assert_eq!((ms.avoidreach[0], ms.avoidreachtries[0]), (0, 0));
    }

    #[test]
    fn avoid_spots() {
        let mut bl = Botlib::default();
        let h = bl.bot_alloc_move_state();
        for i in 0..40 {
            bl.bot_add_avoid_spot(h, Vec3([i as f32, 0.0, 0.0]), 10.0, AVOID_ALWAYS);
        }
        assert_eq!(
            bl.bot_move_state_from_handle(h).unwrap().numavoidspots,
            MAX_AVOIDSPOTS as i32
        );
        bl.bot_add_avoid_spot(h, Vec3::ZERO, 0.0, AVOID_CLEAR);
        assert_eq!(bl.bot_move_state_from_handle(h).unwrap().numavoidspots, 0);

        let walk = AasReachability {
            start: Vec3([100.0, 0.0, 0.0]),
            end: Vec3([200.0, 0.0, 0.0]),
            traveltype: TRAVEL_WALK,
            ..Default::default()
        };
        let spot = |x: f32, y: f32, kind| BotAvoidSpot {
            origin: Vec3([x, y, 0.0]),
            radius: 20.0,
            kind,
        };
        // on the way to the start
        assert_eq!(
            bl.bot_avoid_spots(Vec3::ZERO, &walk, &[spot(50.0, 5.0, AVOID_DONTBLOCK)]),
            AVOID_DONTBLOCK
        );
        // between start and end of a walk reachability
        assert_eq!(
            bl.bot_avoid_spots(Vec3::ZERO, &walk, &[spot(150.0, 5.0, AVOID_ALWAYS)]),
            AVOID_ALWAYS
        );
        // ...but not for a jump
        let jump = AasReachability {
            traveltype: TRAVEL_JUMP,
            ..walk
        };
        assert_eq!(
            bl.bot_avoid_spots(Vec3::ZERO, &jump, &[spot(150.0, 5.0, AVOID_ALWAYS)]),
            AVOID_CLEAR
        );
        // behind the bot
        assert_eq!(
            bl.bot_avoid_spots(Vec3::ZERO, &walk, &[spot(-50.0, 0.0, AVOID_ALWAYS)]),
            AVOID_CLEAR
        );
        assert_eq!(
            bl.distance_from_line_squared(
                Vec3([5.0, 3.0, 0.0]),
                Vec3::ZERO,
                Vec3([10.0, 0.0, 0.0])
            ),
            9.0
        );
        assert_eq!(
            bl.distance_from_line_squared(
                Vec3([13.0, 4.0, 0.0]),
                Vec3::ZERO,
                Vec3([10.0, 0.0, 0.0])
            ),
            25.0
        );
    }

    #[test]
    fn valid_travel() {
        let mut bl = Botlib::default();
        let settings = |contents| AasAreaSettings {
            contents,
            ..Default::default()
        };
        bl.aas.areasettings = vec![
            settings(0),
            settings(0),
            settings(AREACONTENTS_WATER),
            settings(AREACONTENTS_DONOTENTER),
        ];
        bl.aas.areas = vec![AasArea::default(); 4];
        bl.aas.init_travel_flag_from_type();
        bl.aas.init_area_contents_travel_flags();
        let reach = |areanum, traveltype| AasReachability {
            areanum,
            traveltype,
            ..Default::default()
        };
        assert!(bl.bot_valid_travel(Vec3::ZERO, &reach(1, TRAVEL_WALK), TFL_DEFAULT));
        assert!(!bl.bot_valid_travel(Vec3::ZERO, &reach(1, TRAVEL_ROCKETJUMP), TFL_DEFAULT));
        assert!(bl.bot_valid_travel(
            Vec3::ZERO,
            &reach(1, TRAVEL_ROCKETJUMP),
            TFL_DEFAULT | TFL_ROCKETJUMP
        ));
        assert!(bl.bot_valid_travel(Vec3::ZERO, &reach(2, TRAVEL_SWIM), TFL_DEFAULT));
        assert!(!bl.bot_valid_travel(Vec3::ZERO, &reach(2, TRAVEL_SWIM), TFL_DEFAULT & !TFL_WATER));
        assert!(!bl.bot_valid_travel(Vec3::ZERO, &reach(3, TRAVEL_WALK), TFL_DEFAULT));
        assert!(bl.bot_valid_travel(
            Vec3::ZERO,
            &reach(3, TRAVEL_WALK),
            TFL_DEFAULT | TFL_DONOTENTER
        ));
    }

    #[test]
    fn air_control() {
        let mut bl = Botlib::default();
        bl.bot_setup_move_ai();
        assert_eq!(bl.libvars.get_string("cmd_grappleoff"), "grappleoff");
        // falling from 100 units up onto a goal 50 units ahead
        let (dir, speed) = bl
            .bot_air_control(Vec3([0.0, 0.0, 100.0]), Vec3::ZERO, Vec3([50.0, 0.0, 0.0]))
            .unwrap();
        assert!((dir[0] - 1.0).abs() < 1e-6 && speed == 13.0 * 32.0);
        // still going up after 5 seconds: no steering
        assert!(
            bl.bot_air_control(Vec3::ZERO, Vec3([0.0, 0.0, 10000.0]), Vec3::ZERO)
                .is_none()
        );
    }

    #[test]
    fn brush_model_types() {
        let mut bl = Botlib::default();
        let ent = |pairs: &[(&str, &str)]| crate::aas::bspq3::BspEntity {
            epairs: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        bl.aas.bsp.entities = vec![
            ent(&[]),
            ent(&[("classname", "worldspawn")]),
            ent(&[("classname", "func_plat"), ("model", "*1")]),
            ent(&[("classname", "FUNC_BOBBING"), ("model", "*2")]),
            ent(&[("classname", "func_door"), ("model", "*3")]),
            ent(&[("classname", "func_static"), ("model", "*4")]),
            ent(&[("classname", "func_train"), ("model", "*5")]),
            ent(&[("classname", "func_plat"), ("model", "*256")]),
        ];
        bl.bot_setup_move_ai();
        assert_eq!(
            &bl.movement.modeltypes[..6],
            &[
                0,
                MODELTYPE_FUNC_PLAT,
                MODELTYPE_FUNC_BOB,
                MODELTYPE_FUNC_DOOR,
                MODELTYPE_FUNC_STATIC,
                0
            ]
        );
        assert_eq!(bl.movement.modeltypes.len(), MAX_MODELS);
    }

    /// The retail q3dm17 AAS file: a bot standing in a reachability area
    /// gets a move towards a goal several areas away.
    #[test]
    fn q3dm17_move_to_goal() {
        let Some(mut pak) = crate::aas::file::tests::pak_import() else {
            return;
        };
        let mut imp = EmptyWorld(|p: &str| pak.read_file(p));
        let mut bl = Botlib::default();
        bl.aas.setup(&mut bl.libvars);
        if bl.aas.load_aas_file(&mut imp, "maps/q3dm17.aas", None) != crate::BLERR_NOERROR {
            return;
        }
        bl.aas.mapname = "q3dm17".into();
        bl.aas.init_settings(&mut bl.libvars);
        bl.aas.init_aas_link_heap(&mut bl.libvars);
        bl.aas.init_aas_linked_entities();
        bl.aas.init_routing(&mut imp, &mut bl.libvars);
        bl.aas.initialized = true;
        bl.bot_setup_move_ai();

        let numareas = bl.aas.areas.len() as i32;
        let grounded: Vec<i32> = (1..numareas)
            .filter(|&a| {
                let s = bl.aas.areasettings[a as usize];
                s.numreachableareas > 0 && s.areaflags & AREA_GROUNDED != 0 && s.contents == 0
            })
            .collect();
        assert!(grounded.len() > 50);
        let h = bl.bot_alloc_move_state();
        let mut moved = 0;
        for (k, &start) in grounded.iter().enumerate().step_by(23) {
            let goalarea = grounded[(k * 7919 + 101) % grounded.len()];
            if goalarea == start
                || bl
                    .aas
                    .area_travel_time_to_goal_area(start, None, goalarea, TFL_DEFAULT)
                    == 0
            {
                continue;
            }
            // stand on the floor below the area center
            let center = bl.aas.areas[start as usize].center;
            let tr = bl.aas.trace_client_bbox(
                &mut imp,
                center,
                center - Vec3([0.0, 0.0, 300.0]),
                PRESENCE_NORMAL,
                -1,
            );
            if tr.startsolid != 0 || bl.bot_fuzzy_point_reachability_area(tr.endpos) != start {
                continue;
            }
            bl.bot_reset_move_state(h);
            bl.bot_init_move_state(
                h,
                &BotInitMove {
                    origin: tr.endpos,
                    entitynum: 1,
                    client: 0,
                    thinktime: 0.1,
                    presencetype: PRESENCE_NORMAL,
                    or_moveflags: MFL_ONGROUND,
                    ..Default::default()
                },
            );
            let goal = BotGoal {
                origin: bl.aas.areas[goalarea as usize].center,
                areanum: goalarea,
                entitynum: -1,
                ..Default::default()
            };
            let r = bl.bot_move_to_goal(&mut imp, h, Some(&goal), TFL_DEFAULT);
            assert_eq!(r.failure, 0, "{start} -> {goalarea}: {r:?}");
            assert_ne!(r.traveltype, 0);
            let ms = bl.bot_move_state_from_handle(h).unwrap();
            assert_eq!(ms.areanum, start);
            assert_ne!(ms.lastreachnum, 0);
            // walking moves come with a direction
            if r.traveltype & TRAVELTYPE_MASK == TRAVEL_WALK {
                assert!((r.movedir.length() - 1.0).abs() < 1e-3, "{r:?}");
            }
            // the view target lies along the route
            assert!(
                bl.bot_movement_view_target(h, Some(&goal), TFL_DEFAULT, 300.0)
                    .is_some()
            );
            moved += 1;
        }
        assert!(moved > 5, "only {moved} moves");
    }
}
