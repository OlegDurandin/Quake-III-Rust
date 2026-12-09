//! Client movement prediction and the physics settings it uses.
//!
//! Port of `code/botlib/be_aas_move.c`. The prediction is a simplified copy
//! of the game's player movement run against the AAS world (with
//! `AAS_TraceClientBBox`) instead of the BSP, so bots can test what a move
//! command would do. The C global `aassettings` is [`AasWorld::settings`].

use super::vec_math::AasVector;

use q3_shared::math::{PITCH, ROLL, Vec3, YAW, angle_vectors};
use q3_shared::surfaceflags::{CONTENTS_LAVA, CONTENTS_SLIME, CONTENTS_SOLID, CONTENTS_WATER};

use super::*;
use crate::libvar::LibVars;
use crate::{BotImport, PRT_MESSAGE, bot_print};

/// `LINECOLOR_RED` (botlib.h).
const LINECOLOR_RED: i32 = 1;
/// `LINECOLOR_BLUE` (botlib.h).
const LINECOLOR_BLUE: i32 = 3;

/// Angles `AAS_SetMovedir` treats as straight up / down (the map editor's
/// `angle -1` / `-2` conventions).
const VEC_UP: Vec3 = Vec3([0.0, -1.0, 0.0]);
const MOVEDIR_UP: Vec3 = Vec3([0.0, 0.0, 1.0]);
const VEC_DOWN: Vec3 = Vec3([0.0, -2.0, 0.0]);
const MOVEDIR_DOWN: Vec3 = Vec3([0.0, 0.0, -1.0]);

const UP: Vec3 = Vec3([0.0, 0.0, 1.0]);

/// `a + b * s` computed in double, as C does when `s` is a double literal.
fn ma_f64(a: Vec3, s: f64, b: Vec3) -> Vec3 {
    Vec3([0, 1, 2].map(|i| (a[i] as f64 + b[i] as f64 * s) as f32))
}

/// The aliased `VectorMA` in `AAS_PredictClientMovement` re-evaluates
/// its DotProduct argument after writing each component.
fn slide_velocity(mut velocity: Vec3, normal: Vec3) -> Vec3 {
    for axis in 0..3 {
        velocity[axis] = normal[axis].mul_add(-velocity.aas_dot(normal), velocity[axis]);
    }
    velocity
}

impl AasWorld {
    /// The plane `planenum` (`AAS_PlaneFromNum`); a default plane if out of
    /// range.
    fn move_plane(&self, planenum: i32) -> AasPlane {
        self.planes.get(planenum.max(0) as usize).copied().unwrap_or_default()
    }

    /// `AAS_DropToFloor`: moves `origin` down onto the floor (at most 100
    /// units) with the given box. `None` if it starts in solid.
    pub fn drop_to_floor(&self, imp: &mut dyn BotImport, origin: Vec3, mins: Vec3, maxs: Vec3) -> Option<Vec3> {
        let mut end = origin;
        end[2] -= 100.0;
        let trace = imp.trace(origin, mins, maxs, end, 0, CONTENTS_SOLID);
        if trace.startsolid {
            return None;
        }
        Some(trace.endpos)
    }

    /// `AAS_InitSettings`: reads the physics and reachability settings from
    /// the libvars, creating them with the retail defaults.
    pub fn init_settings(&mut self, libvars: &mut LibVars) {
        let mut v = |name: &str, def: &str| libvars.value(name, def);
        self.settings = AasSettings {
            phys_gravitydirection: Vec3([0.0, 0.0, -1.0]),
            phys_friction: v("phys_friction", "6"),
            phys_stopspeed: v("phys_stopspeed", "100"),
            phys_gravity: v("phys_gravity", "800"),
            phys_waterfriction: v("phys_waterfriction", "1"),
            phys_watergravity: v("phys_watergravity", "400"),
            phys_maxvelocity: v("phys_maxvelocity", "320"),
            phys_maxwalkvelocity: v("phys_maxwalkvelocity", "320"),
            phys_maxcrouchvelocity: v("phys_maxcrouchvelocity", "100"),
            phys_maxswimvelocity: v("phys_maxswimvelocity", "150"),
            phys_walkaccelerate: v("phys_walkaccelerate", "10"),
            phys_airaccelerate: v("phys_airaccelerate", "1"),
            phys_swimaccelerate: v("phys_swimaccelerate", "4"),
            phys_maxstep: v("phys_maxstep", "19"),
            phys_maxsteepness: v("phys_maxsteepness", "0.7"),
            phys_maxwaterjump: v("phys_maxwaterjump", "18"),
            phys_maxbarrier: v("phys_maxbarrier", "33"),
            phys_jumpvel: v("phys_jumpvel", "270"),
            phys_falldelta5: v("phys_falldelta5", "40"),
            phys_falldelta10: v("phys_falldelta10", "60"),
            rs_waterjump: v("rs_waterjump", "400"),
            rs_teleport: v("rs_teleport", "50"),
            rs_barrierjump: v("rs_barrierjump", "100"),
            rs_startcrouch: v("rs_startcrouch", "300"),
            rs_startgrapple: v("rs_startgrapple", "500"),
            rs_startwalkoffledge: v("rs_startwalkoffledge", "70"),
            rs_startjump: v("rs_startjump", "300"),
            rs_rocketjump: v("rs_rocketjump", "500"),
            rs_bfgjump: v("rs_bfgjump", "500"),
            rs_jumppad: v("rs_jumppad", "250"),
            rs_aircontrolledjumppad: v("rs_aircontrolledjumppad", "300"),
            rs_funcbob: v("rs_funcbob", "300"),
            rs_startelevator: v("rs_startelevator", "50"),
            rs_falldamage5: v("rs_falldamage5", "300"),
            rs_falldamage10: v("rs_falldamage10", "500"),
            rs_maxfallheight: v("rs_maxfallheight", "0"),
            rs_maxjumpfallheight: v("rs_maxjumpfallheight", "450"),
        };
    }

    /// `AAS_AgainstLadder`: whether a bot at `origin` touches a ladder face
    /// of its (normal presence) ladder area.
    ///
    /// ioq3 fix: the plane distance is compared with `fabsf` instead of the
    /// integer `abs` (same result for this threshold).
    pub fn against_ladder(&self, origin: Vec3) -> bool {
        // nudge the point around a little if it is in solid
        let mut org = origin;
        let mut areanum = self.point_area_num(org);
        for (axis, delta) in [(0, 1.0), (1, 1.0), (0, -2.0), (1, -2.0)] {
            if areanum != 0 {
                break;
            }
            org[axis] += delta;
            areanum = self.point_area_num(org);
        }
        if areanum == 0 {
            return false;
        }
        let s = &self.areasettings[areanum as usize];
        if s.areaflags & AREA_LADDER == 0 || s.presencetype & PRESENCE_NORMAL == 0 {
            return false;
        }
        let area = self.areas[areanum as usize];
        for i in 0..area.numfaces {
            let facenum = self.faceindex[(area.firstface + i) as usize];
            let side = (facenum < 0) as i32;
            let face = &self.faces[facenum.unsigned_abs() as usize];
            if face.faceflags & FACE_LADDER == 0 {
                continue;
            }
            let plane = self.move_plane(face.planenum ^ side);
            if (plane.normal.aas_dot(origin) - plane.dist).abs() < 3.0
                && self.point_inside_face(facenum.abs(), origin, 0.1)
            {
                return true;
            }
        }
        false
    }

    /// `AAS_OnGround`: whether a box of `presencetype` at `origin` stands on
    /// a floor that isn't too steep.
    pub fn on_ground(&mut self, imp: &mut dyn BotImport, origin: Vec3, presencetype: i32, passent: i32) -> bool {
        let mut end = origin;
        end[2] -= 10.0;
        let trace = self.trace_client_bbox(imp, origin, end, presencetype, passent);
        if trace.startsolid != 0 || trace.fraction >= 1.0 {
            return false;
        }
        if origin[2] - trace.endpos[2] > 10.0 {
            return false;
        }
        self.move_plane(trace.planenum).normal.aas_dot(UP) >= self.settings.phys_maxsteepness
    }

    /// `AAS_Swimming`: whether a bot at `origin` is in a liquid.
    pub fn swimming(&self, imp: &mut dyn BotImport, origin: Vec3) -> bool {
        let mut testorg = origin;
        testorg[2] -= 2.0;
        imp.point_contents(testorg) & (CONTENTS_LAVA | CONTENTS_SLIME | CONTENTS_WATER) != 0
    }

    /// `AAS_SetMovedir`: the move direction of a mover from its angles.
    pub fn set_movedir(&self, angles: Vec3) -> Vec3 {
        if angles == VEC_UP {
            MOVEDIR_UP
        } else if angles == VEC_DOWN {
            MOVEDIR_DOWN
        } else {
            angle_vectors(angles).0
        }
    }

    /// `AAS_JumpReachRunStart`: where to start running for a jump
    /// reachability: predicts running backwards from the jump start, and
    /// falls back to the jump start if that run would hit slime, lava or a
    /// damaging fall.
    pub fn jump_reach_run_start(&mut self, imp: &mut dyn BotImport, reach: &AasReachability) -> Vec3 {
        let mut hordir = Vec3([reach.start[0] - reach.end[0], reach.start[1] - reach.end[1], 0.0]);
        hordir.aas_normalize();
        let mut start = reach.start;
        start[2] += 1.0;
        let cmdmove = hordir * 400.0;
        let mv = self.predict_client_movement(
            imp,
            -1,
            start,
            PRESENCE_NORMAL,
            true,
            Vec3::ZERO,
            cmdmove,
            1,
            2,
            0.1,
            SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE | SE_GAP,
            0,
            false,
        );
        if mv.stopevent & (SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE) != 0 {
            start
        } else {
            mv.endpos
        }
    }

    /// `AAS_WeaponJumpZVelocity`: the upward velocity of a bot at `origin`
    /// shooting a splash weapon straight down and jumping.
    pub fn weapon_jump_z_velocity(&self, imp: &mut dyn BotImport, origin: Vec3, radiusdamage: f32) -> f32 {
        let rocketoffset = Vec3([8.0, 8.0, -8.0]);
        let botmins = Vec3([-16.0, -16.0, -24.0]);
        let botmaxs = Vec3([16.0, 16.0, 32.0]);
        let mut viewangles = Vec3::ZERO;
        viewangles[PITCH] = 90.0;
        viewangles[YAW] = 0.0;
        viewangles[ROLL] = 0.0;
        // muzzle position: view height plus the weapon offset
        let mut start = origin;
        start[2] += 8.0;
        let (forward, right, _) = angle_vectors(viewangles);
        for i in 0..3 {
            start[i] += forward[i] * rocketoffset[0] + right[i] * rocketoffset[1];
        }
        start[2] += rocketoffset[2];
        let end = start.aas_ma(500.0, forward);
        let bsptrace = imp.trace(start, Vec3::ZERO, Vec3::ZERO, end, 1, CONTENTS_SOLID);
        // splash damage falls off with the distance to the box center
        let center = ma_f64(origin, 0.5, botmins + botmaxs);
        let v = bsptrace.endpos - center;
        let mut points = (radiusdamage as f64 - 0.5 * v.aas_length() as f64) as f32;
        if points < 0.0 {
            points = 0.0;
        }
        // the shooter takes half damage; knockback equals the damage and
        // a bot weighs 200
        points = (points as f64 * 0.5) as f32;
        let mass = 200.0f32;
        let knockback = points;
        let mut dir = origin - bsptrace.endpos;
        dir.aas_normalize();
        let scale = 1600.0 * knockback as f64 / mass as f64;
        let kvel_z = (dir[2] as f64 * scale) as f32;
        kvel_z + self.settings.phys_jumpvel
    }

    /// `AAS_RocketJumpZVelocity`: rocket splash damage is 120.
    pub fn rocket_jump_z_velocity(&self, imp: &mut dyn BotImport, origin: Vec3) -> f32 {
        self.weapon_jump_z_velocity(imp, origin, 120.0)
    }

    /// `AAS_BFGJumpZVelocity`: uses 120 like the rocket, as in C.
    pub fn bfg_jump_z_velocity(&self, imp: &mut dyn BotImport, origin: Vec3) -> f32 {
        self.weapon_jump_z_velocity(imp, origin, 120.0)
    }

    /// `AAS_Accelerate`: Quake 2 style acceleration towards `wishdir`.
    pub fn accelerate(&self, velocity: Vec3, frametime: f32, wishdir: Vec3, wishspeed: f32, accel: f32) -> Vec3 {
        let currentspeed = velocity.aas_dot(wishdir);
        let addspeed = wishspeed - currentspeed;
        if addspeed <= 0.0 {
            return velocity;
        }
        let accelspeed = (accel * frametime * wishspeed).min(addspeed);
        velocity.aas_ma(accelspeed, wishdir)
    }

    /// `AAS_ApplyFriction`: ground friction on the horizontal velocity.
    pub fn apply_friction(&self, vel: Vec3, friction: f32, stopspeed: f32, frametime: f32) -> Vec3 {
        let mut vel = vel;
        let speed = (vel[0].mul_add(vel[0], vel[1] * vel[1])).sqrt();
        if speed != 0.0 {
            let control = if speed < stopspeed { stopspeed } else { speed };
            let mut newspeed = speed - frametime * control * friction;
            if newspeed < 0.0 {
                newspeed = 0.0;
            }
            newspeed /= speed;
            vel[0] *= newspeed;
            vel[1] *= newspeed;
        }
        vel
    }

    /// `AAS_ClipToBBox`: clips the move of a `presencetype` box from
    /// `start` to `end` against the box `mins`/`maxs`. On a hit, `trace`
    /// gets the fraction and end position and true is returned; otherwise
    /// only its end position and fraction are reset.
    pub fn clip_to_bbox(
        &self,
        trace: &mut AasTrace,
        start: Vec3,
        end: Vec3,
        presencetype: i32,
        mins: Vec3,
        maxs: Vec3,
    ) -> bool {
        let (bboxmins, bboxmaxs) = self.presence_type_bounding_box(presencetype);
        let absmins = mins - bboxmaxs;
        let absmaxs = maxs - bboxmins;
        trace.endpos = end;
        trace.fraction = 1.0;
        for i in 0..3 {
            if start[i] < absmins[i] && end[i] < absmins[i] {
                return false;
            }
            if start[i] > absmaxs[i] && end[i] > absmaxs[i] {
                return false;
            }
        }
        let dir = end - start;
        let mut frac = 1.0f32;
        let mut hit = false;
        let mut mid = Vec3::ZERO;
        for i in 0..3 {
            // the box side facing the move along this axis
            let planedist = if dir[i] > 0.0 { absmins[i] } else { absmaxs[i] };
            let front = start[i] - planedist;
            let back = end[i] - planedist;
            frac = front / (front - back);
            // the crossing point must lie within the other two axes
            let mut side = (i + 1) % 3;
            mid[side] = start[side] + dir[side] * frac;
            if mid[side] > absmins[side] && mid[side] < absmaxs[side] {
                side = (side + 1) % 3;
                mid[side] = start[side] + dir[side] * frac;
                if mid[side] > absmins[side] && mid[side] < absmaxs[side] {
                    mid[i] = planedist;
                    hit = true;
                    break;
                }
            }
        }
        if hit {
            trace.startsolid = 0;
            trace.fraction = frac;
            trace.ent = 0;
            trace.planenum = 0;
            trace.area = 0;
            trace.lastarea = 0;
            for j in 0..3 {
                trace.endpos[j] = start[j] + dir[j] * frac;
            }
            return true;
        }
        false
    }

    /// `AAS_ClientMovementPrediction`: simulates up to `maxframes` frames
    /// of `frametime` seconds of a client moving with `cmdmove` (for the
    /// first `cmdframes` frames), stopping at the first of the `stopevent`
    /// events (`SE_*`). `stopareanum` is the area for `SE_ENTERAREA` and
    /// `SE_HITGROUNDAREA`, `mins`/`maxs` the box for `SE_HITBOUNDINGBOX`.
    /// Returns false (with an empty result) only if a frame needed more
    /// than 20 collision steps. Water jumps and the grapple aren't
    /// simulated.
    ///
    /// Retail quirk kept: the ground uses `phys_waterfriction` and water uses
    /// `phys_friction` (swapped). ioq3 swaps them back, but the retail .aas
    /// files were compiled (bspc) with the swapped values: with the "fixed"
    /// friction a jump loses most of its speed in the first frame and none
    /// of the stored jump reachabilities can be recomputed.
    #[allow(clippy::too_many_arguments)]
    pub fn client_movement_prediction(
        &mut self,
        imp: &mut dyn BotImport,
        entnum: i32,
        origin: Vec3,
        presencetype: i32,
        onground: bool,
        velocity: Vec3,
        cmdmove: Vec3,
        cmdframes: i32,
        maxframes: i32,
        frametime: f32,
        stopevent: i32,
        stopareanum: i32,
        mins: Vec3,
        maxs: Vec3,
        visualize: bool,
    ) -> (bool, AasClientMove) {
        let frametime = if frametime <= 0.0 { 0.1 } else { frametime };
        let st = self.settings;
        let phys_jumpvel = st.phys_jumpvel * frametime;
        let mut presencetype = presencetype;
        let mut onground = onground;
        let mut mv = AasClientMove::default();
        let mut trace;
        let inv = 1.0 / frametime;

        let mut org = origin;
        org[2] = (org[2] as f64 + 0.25) as f32;
        let mut frame_test_vel = velocity * frametime;
        let mut jump_frame = -1;
        let mut n = 0;
        // fills in a result that stops the prediction at frame `n`
        let stop = |endpos: Vec3, endarea: i32, vel: Vec3, trace: AasTrace, event: i32, pt: i32, contents: i32, n: i32| {
            AasClientMove {
                endpos,
                endarea,
                velocity: vel,
                trace,
                presencetype: pt,
                stopevent: event,
                endcontents: contents,
                time: n as f32 * frametime,
                frames: n,
            }
        };
        while n < maxframes {
            let swimming = self.swimming(imp, org);
            let gravity = if swimming { st.phys_watergravity } else { st.phys_gravity };
            // gravity applies at the start of the frame
            frame_test_vel[2] = (frame_test_vel[2] as f64 - gravity as f64 * 0.1 * frametime as f64) as f32;
            if onground || swimming {
                let friction = if swimming { st.phys_friction } else { st.phys_waterfriction };
                frame_test_vel *= inv;
                frame_test_vel = self.apply_friction(frame_test_vel, friction, st.phys_stopspeed, frametime);
                frame_test_vel *= frametime;
            }
            let mut crouch = false;
            if n < cmdframes {
                let mut maxvel = st.phys_maxwalkvelocity;
                let mut accelerate = st.phys_airaccelerate;
                let mut wishdir = cmdmove;
                if onground {
                    if cmdmove[2] < -300.0 {
                        crouch = true;
                        maxvel = st.phys_maxcrouchvelocity;
                    }
                    if !swimming && cmdmove[2] > 1.0 {
                        // jump: jump velocity minus one frame of gravity,
                        // plus a little extra
                        frame_test_vel[2] =
                            (phys_jumpvel as f64 - gravity as f64 * 0.1 * frametime as f64 + 5.0) as f32;
                        jump_frame = n;
                        accelerate = st.phys_airaccelerate;
                    } else {
                        accelerate = st.phys_walkaccelerate;
                    }
                }
                if swimming {
                    maxvel = st.phys_maxswimvelocity;
                    accelerate = st.phys_swimaccelerate;
                } else {
                    wishdir[2] = 0.0;
                }
                let mut wishspeed = wishdir.aas_normalize();
                if wishspeed > maxvel {
                    wishspeed = maxvel;
                }
                frame_test_vel *= inv;
                frame_test_vel = self.accelerate(frame_test_vel, frametime, wishdir, wishspeed, accelerate);
                frame_test_vel *= frametime;
            }
            if crouch {
                presencetype = PRESENCE_CROUCH;
            } else if presencetype == PRESENCE_CROUCH && self.point_presence_type(org) & PRESENCE_NORMAL != 0 {
                presencetype = PRESENCE_NORMAL;
            }
            let lastorg = org;
            // move through the frame, sliding along the planes hit
            let mut left_test_vel = frame_test_vel;
            let mut j = 0;
            loop {
                let end = org + left_test_vel;
                trace = self.trace_client_bbox(imp, org, end, presencetype, entnum);
                if visualize {
                    if trace.startsolid != 0 {
                        bot_print!(PRT_MESSAGE, "PredictMovement: start solid\n");
                    }
                    self.debug_line(imp, org, trace.endpos, LINECOLOR_RED);
                }
                if stopevent & (SE_ENTERAREA | SE_TOUCHJUMPPAD | SE_TOUCHTELEPORTER | SE_TOUCHCLUSTERPORTAL) != 0 {
                    let (areas, points) = self.trace_areas(org, trace.endpos, 20);
                    for (&area, &point) in areas.iter().zip(points.iter()) {
                        let contents = self.areasettings[area as usize].contents;
                        let event = if stopevent & SE_ENTERAREA != 0 && area == stopareanum {
                            SE_ENTERAREA
                        } else if stopevent & SE_TOUCHJUMPPAD != 0 && n != 0 && contents & AREACONTENTS_JUMPPAD != 0 {
                            // not in the first frame
                            SE_TOUCHJUMPPAD
                        } else if stopevent & SE_TOUCHTELEPORTER != 0 && contents & AREACONTENTS_TELEPORTER != 0 {
                            SE_TOUCHTELEPORTER
                        } else if stopevent & SE_TOUCHCLUSTERPORTAL != 0 && contents & AREACONTENTS_CLUSTERPORTAL != 0 {
                            SE_TOUCHCLUSTERPORTAL
                        } else {
                            continue;
                        };
                        let r = stop(point, area, frame_test_vel * inv, trace, event, presencetype, 0, n);
                        return (true, r);
                    }
                }
                if stopevent & SE_HITBOUNDINGBOX != 0 {
                    let endpos = trace.endpos;
                    if self.clip_to_bbox(&mut trace, org, endpos, presencetype, mins, maxs) {
                        let area = self.point_area_num(trace.endpos);
                        let r = stop(trace.endpos, area, frame_test_vel * inv, trace, SE_HITBOUNDINGBOX, presencetype, 0, n);
                        return (true, r);
                    }
                }
                org = trace.endpos;
                if trace.fraction < 1.0 {
                    let plane = self.move_plane(trace.planenum);
                    if stopevent & SE_HITGROUNDAREA != 0 && plane.normal.aas_dot(UP) > st.phys_maxsteepness {
                        let mut start = org;
                        start[2] = (start[2] as f64 + 0.5) as f32;
                        if self.point_area_num(start) == stopareanum {
                            let r = stop(
                                start,
                                stopareanum,
                                frame_test_vel * inv,
                                trace,
                                SE_HITGROUNDAREA,
                                presencetype,
                                0,
                                n,
                            );
                            return (true, r);
                        }
                    }
                    // try stepping up onto a vertical plane, unless just
                    // jumped
                    let mut step = false;
                    if plane.normal[2] == 0.0 && (jump_frame < 0 || n - jump_frame > 2) {
                        let mut start = ma_f64(org, -0.25, plane.normal);
                        let stepend = start;
                        start[2] += st.phys_maxstep;
                        let steptrace = self.trace_client_bbox(imp, start, stepend, presencetype, entnum);
                        if steptrace.startsolid == 0 {
                            let plane2 = self.move_plane(steptrace.planenum);
                            if plane2.normal.aas_dot(UP) > st.phys_maxsteepness {
                                left_test_vel = end - steptrace.endpos;
                                left_test_vel[2] = 0.0;
                                frame_test_vel[2] = 0.0;
                                if visualize && steptrace.endpos[2] - org[2] > 0.125 {
                                    let mut s = org;
                                    s[2] = steptrace.endpos[2];
                                    self.debug_line(imp, org, s, LINECOLOR_BLUE);
                                }
                                org[2] = steptrace.endpos[2];
                                step = true;
                            }
                        }
                    }
                    if !step {
                        // slide: project the remaining and the frame
                        // velocity onto the plane hit
                        left_test_vel = slide_velocity(left_test_vel, plane.normal);
                        let old_frame_test_vel = frame_test_vel;
                        frame_test_vel = slide_velocity(frame_test_vel, plane.normal);
                        if plane.normal.aas_dot(UP) > st.phys_maxsteepness {
                            onground = true;
                        }
                        if stopevent & SE_HITGROUNDDAMAGE != 0 {
                            let mut delta = 0.0f32;
                            if old_frame_test_vel[2] < 0.0 && frame_test_vel[2] > old_frame_test_vel[2] && !onground {
                                delta = old_frame_test_vel[2];
                            } else if onground {
                                delta = frame_test_vel[2] - old_frame_test_vel[2];
                            }
                            if delta != 0.0 {
                                delta *= 10.0;
                                delta = (delta as f64 * delta as f64 * 0.0001) as f32;
                                if swimming {
                                    delta = 0.0;
                                }
                                if delta > 40.0 {
                                    let area = self.point_area_num(org);
                                    // the velocity is per frame here, as in C
                                    let r = stop(org, area, frame_test_vel, trace, SE_HITGROUNDDAMAGE, presencetype, 0, n);
                                    return (true, r);
                                }
                            }
                        }
                    }
                }
                // guard against endless sliding
                j += 1;
                if j > 20 {
                    return (false, AasClientMove::default());
                }
                if trace.fraction >= 1.0 {
                    break;
                }
            }
            // falling or level: check for liquids at the feet
            if frame_test_vel[2] <= 10.0 {
                let mut feet = org;
                feet[2] -= 22.0;
                let pc = imp.point_contents(feet);
                let mut event = SE_NONE;
                if pc & CONTENTS_LAVA != 0 {
                    event |= SE_ENTERLAVA;
                }
                if pc & CONTENTS_SLIME != 0 {
                    event |= SE_ENTERSLIME;
                }
                if pc & CONTENTS_WATER != 0 {
                    event |= SE_ENTERWATER;
                }
                let areanum = self.point_area_num(org);
                let contents = self.areasettings[areanum as usize].contents;
                if contents & AREACONTENTS_LAVA != 0 {
                    event |= SE_ENTERLAVA;
                }
                if contents & AREACONTENTS_SLIME != 0 {
                    event |= SE_ENTERSLIME;
                }
                if contents & AREACONTENTS_WATER != 0 {
                    event |= SE_ENTERWATER;
                }
                if event & stopevent != 0 {
                    // C leaves the trace of the result empty here
                    let r = stop(
                        org,
                        areanum,
                        frame_test_vel * inv,
                        AasTrace::default(),
                        event & stopevent,
                        presencetype,
                        pc,
                        n,
                    );
                    return (true, r);
                }
            }
            onground = self.on_ground(imp, org, presencetype, entnum);
            if onground {
                if stopevent & SE_HITGROUND != 0 {
                    let area = self.point_area_num(org);
                    let r = stop(org, area, frame_test_vel * inv, trace, SE_HITGROUND, presencetype, 0, n);
                    return (true, r);
                }
            } else if stopevent & SE_LEAVEGROUND != 0 {
                let area = self.point_area_num(org);
                let r = stop(org, area, frame_test_vel * inv, trace, SE_LEAVEGROUND, presencetype, 0, n);
                return (true, r);
            } else if stopevent & SE_GAP != 0 {
                let start = org;
                let mut end = start;
                end[2] -= 48.0 + st.phys_maxbarrier;
                let gaptrace = self.trace_client_bbox(imp, start, end, PRESENCE_CROUCH, -1);
                // a gap is a drop of more than a step below the bot (not
                // into water)
                if gaptrace.startsolid == 0
                    && gaptrace.endpos[2] < org[2] - st.phys_maxstep - 1.0
                    && imp.point_contents(end) & CONTENTS_WATER == 0
                {
                    let area = self.point_area_num(lastorg);
                    let r = stop(lastorg, area, frame_test_vel * inv, trace, SE_GAP, presencetype, 0, n);
                    return (true, r);
                }
            }
            n += 1;
        }
        let area = self.point_area_num(org);
        mv.endpos = org;
        mv.endarea = area;
        mv.velocity = frame_test_vel * inv;
        mv.stopevent = SE_NONE;
        mv.presencetype = presencetype;
        mv.endcontents = 0;
        mv.time = n as f32 * frametime;
        mv.frames = n;
        // C keeps the result's trace empty when no event stopped it
        (true, mv)
    }

    /// `AAS_PredictClientMovement`: movement prediction without a target
    /// box (C passed uninitialized bounds, unused without
    /// `SE_HITBOUNDINGBOX`; zero bounds are used here). The C return value
    /// is dropped (it is false only for the empty result of
    /// [`client_movement_prediction`](Self::client_movement_prediction)).
    #[allow(clippy::too_many_arguments)]
    pub fn predict_client_movement(
        &mut self,
        imp: &mut dyn BotImport,
        entnum: i32,
        origin: Vec3,
        presencetype: i32,
        onground: bool,
        velocity: Vec3,
        cmdmove: Vec3,
        cmdframes: i32,
        maxframes: i32,
        frametime: f32,
        stopevent: i32,
        stopareanum: i32,
        visualize: bool,
    ) -> AasClientMove {
        self.client_movement_prediction(
            imp,
            entnum,
            origin,
            presencetype,
            onground,
            velocity,
            cmdmove,
            cmdframes,
            maxframes,
            frametime,
            stopevent,
            stopareanum,
            Vec3::ZERO,
            Vec3::ZERO,
            visualize,
        )
        .1
    }

    /// `AAS_ClientMovementHitBBox`: predicts until the client's box touches
    /// the box `mins`/`maxs`.
    #[allow(clippy::too_many_arguments)]
    pub fn client_movement_hit_bbox(
        &mut self,
        imp: &mut dyn BotImport,
        entnum: i32,
        origin: Vec3,
        presencetype: i32,
        onground: bool,
        velocity: Vec3,
        cmdmove: Vec3,
        cmdframes: i32,
        maxframes: i32,
        frametime: f32,
        mins: Vec3,
        maxs: Vec3,
        visualize: bool,
    ) -> AasClientMove {
        self.client_movement_prediction(
            imp,
            entnum,
            origin,
            presencetype,
            onground,
            velocity,
            cmdmove,
            cmdframes,
            maxframes,
            frametime,
            SE_HITBOUNDINGBOX,
            0,
            mins,
            maxs,
            visualize,
        )
        .1
    }

    /// `AAS_TestMovementPrediction`: debug helper drawing a predicted jump
    /// in direction `dir`.
    pub fn test_movement_prediction(&mut self, imp: &mut dyn BotImport, entnum: i32, origin: Vec3, dir: Vec3) {
        let mut dir = dir;
        if !self.swimming(imp, origin) {
            dir[2] = 0.0;
        }
        dir.aas_normalize();
        let mut cmdmove = dir * 400.0;
        cmdmove[2] = 224.0;
        self.clear_shown_debug_lines(imp);
        let mv = self.predict_client_movement(
            imp,
            entnum,
            origin,
            PRESENCE_NORMAL,
            true,
            Vec3::ZERO,
            cmdmove,
            13,
            13,
            0.1,
            SE_HITGROUND,
            0,
            true,
        );
        if mv.stopevent & SE_LEAVEGROUND != 0 {
            bot_print!(PRT_MESSAGE, "leave ground\n");
        }
    }

    /// `AAS_HorizontalVelocityForJump`: the horizontal speed needed to jump
    /// from `start` to `end` with upward speed `zvel`. `None` if the end is
    /// too high or too far (C then returned false with the speed set to
    /// `phys_maxvelocity`).
    pub fn horizontal_velocity_for_jump(&self, zvel: f32, start: Vec3, end: Vec3) -> Option<f32> {
        let g = self.settings.phys_gravity;
        let maxvel = self.settings.phys_maxvelocity;
        // apex height of the jump
        let tz = zvel / g;
        let maxjump = (0.5 * g as f64 * tz as f64 * tz as f64) as f32;
        let top = start[2] + maxjump;
        let height2fall = top - end[2];
        if height2fall < 0.0 {
            return None;
        }
        // time to fall from the apex to the end height
        let t = (height2fall as f64 / (0.5 * g as f64)).sqrt() as f32;
        let dir = end - start;
        if t + zvel / g == 0.0 {
            return None;
        }
        let hdist = ((dir[0].mul_add(dir[0], dir[1] * dir[1])) as f64).sqrt();
        let velocity = (hdist / (t + zvel / g) as f64) as f32;
        if velocity > maxvel {
            return None;
        }
        Some(velocity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults() {
        let mut w = AasWorld::default();
        let mut lv = LibVars::new();
        lv.set("phys_gravity", "1000");
        w.init_settings(&mut lv);
        let s = &w.settings;
        assert_eq!(s.phys_gravitydirection, Vec3([0.0, 0.0, -1.0]));
        assert_eq!(s.phys_gravity, 1000.0);
        assert_eq!(s.phys_friction, 6.0);
        assert_eq!(s.phys_maxsteepness, 0.7);
        assert_eq!(s.phys_jumpvel, 270.0);
        assert_eq!(s.phys_maxbarrier, 33.0);
        assert_eq!(s.rs_maxfallheight, 0.0);
        assert_eq!(s.rs_maxjumpfallheight, 450.0);
        assert_eq!(lv.get_value("rs_startelevator"), 50.0);
    }

    #[test]
    fn physics_helpers() {
        let w = AasWorld::default();
        let v = w.apply_friction(Vec3::new(300.0, 0.0, 50.0), 6.0, 100.0, 0.1);
        assert!((v[0] - 120.0).abs() < 1e-3);
        assert_eq!(v[2], 50.0);
        // slow speeds stop against the stop speed
        assert_eq!(w.apply_friction(Vec3::new(50.0, 0.0, 0.0), 6.0, 100.0, 0.1)[0], 0.0);
        let v = w.accelerate(Vec3::ZERO, 0.1, Vec3::new(1.0, 0.0, 0.0), 320.0, 10.0);
        assert_eq!(v, Vec3::new(320.0, 0.0, 0.0));
        let v = w.accelerate(Vec3::new(400.0, 0.0, 0.0), 0.1, Vec3::new(1.0, 0.0, 0.0), 320.0, 10.0);
        assert_eq!(v[0], 400.0);
        assert_eq!(w.set_movedir(VEC_UP), MOVEDIR_UP);
        assert_eq!(w.set_movedir(VEC_DOWN), MOVEDIR_DOWN);
        let d = w.set_movedir(Vec3::new(0.0, 90.0, 0.0));
        assert!(d[0].abs() < 1e-6 && (d[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn jump_velocity() {
        let mut w = AasWorld::default();
        w.init_settings(&mut LibVars::new());
        // flat jump of 100 units: apex time 270/800, fall time the same
        let v = w.horizontal_velocity_for_jump(270.0, Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0)).unwrap();
        assert!((v - 100.0 / (2.0 * 270.0 / 800.0)).abs() < 0.01);
        assert_eq!(w.horizontal_velocity_for_jump(270.0, Vec3::ZERO, Vec3::new(0.0, 0.0, 100.0)), None);
        assert_eq!(w.horizontal_velocity_for_jump(270.0, Vec3::ZERO, Vec3::new(1000.0, 0.0, 0.0)), None);
    }

    #[test]
    fn clip_to_bbox() {
        let mut w = AasWorld::default();
        w.init_settings(&mut LibVars::new());
        let mut tr = AasTrace::default();
        // normal box is -15..15 x -15..15 x -24..32; target box at x 100..110
        let hit = w.clip_to_bbox(
            &mut tr,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
            PRESENCE_NORMAL,
            Vec3::new(100.0, -5.0, -5.0),
            Vec3::new(110.0, 5.0, 5.0),
        );
        assert!(hit);
        assert_eq!(tr.endpos[0], 85.0);
        let miss = w.clip_to_bbox(
            &mut tr,
            Vec3::new(0.0, 100.0, 0.0),
            Vec3::new(200.0, 100.0, 0.0),
            PRESENCE_NORMAL,
            Vec3::new(100.0, -5.0, -5.0),
            Vec3::new(110.0, 5.0, 5.0),
        );
        assert!(!miss);
        assert_eq!(tr.fraction, 1.0);
    }
}

