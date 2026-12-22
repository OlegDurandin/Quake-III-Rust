//! Player movement (`bg_pmove.c`).
//!
//! Takes a [`PlayerState`] and a [`UserCmd`] and produces a new player
//! state plus some other output. Used for local prediction in the client
//! game and true movement in the server game, so both must compute exactly
//! the same thing.
//!
//! Float math follows the retail QVMs, which run everything in single
//! precision (lcc's `double` is 4 bytes): every C `double` literal or
//! promotion is done in `f32` here, `sqrt`/`sin`/`cos` are exact-rounded.
//!
//! The C module keeps `pm` and `pml` in globals; here they live in a
//! private context struct for the duration of one [`pmove`] call.

use crate::items::GItem;
use crate::misc::bg_add_predictable_event_to_playerstate;
use crate::*;
use q3_shared::math::{PITCH, Vec3, angle_vectors_vm, short_to_angle};
use q3_shared::state::{PlayerState, Trace, UserCmd};
use q3_shared::surfaceflags::*;
use q3_shared::{ENTITYNUM_NONE, ENTITYNUM_WORLD, com_printf};
use std::sync::atomic::{AtomicI32, Ordering};

pub const MAXTOUCH: usize = 32;

// movement parameters
const PM_STOPSPEED: f32 = 100.0;
const PM_DUCK_SCALE: f32 = 0.25;
const PM_SWIM_SCALE: f32 = 0.50;

const PM_ACCELERATE: f32 = 10.0;
const PM_AIRACCELERATE: f32 = 1.0;
const PM_WATERACCELERATE: f32 = 4.0;
const PM_FLYACCELERATE: f32 = 8.0;

const PM_FRICTION: f32 = 6.0;
const PM_WATERFRICTION: f32 = 1.0;
const PM_FLIGHTFRICTION: f32 = 3.0;
const PM_SPECTATORFRICTION: f32 = 5.0;

/// `c_pmove`: counts `PmoveSingle` calls, for debug output only.
pub(crate) static C_PMOVE: AtomicI32 = AtomicI32::new(0);

/// The world-testing callbacks of `pmove_t` (`trace`, `pointcontents`).
/// They differ between the game (server collision) and the cgame
/// (prediction against the snapshot entities).
pub trait PmoveEnv {
    /// `pm->trace`.
    fn trace(&mut self, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3, pass_entity_num: i32, content_mask: i32)
    -> Trace;
    /// `pm->pointcontents`.
    fn point_contents(&mut self, point: Vec3, pass_entity_num: i32) -> i32;
}

/// `pmove_t` without the callbacks (those are a [`PmoveEnv`]).
#[derive(Debug)]
pub struct Pmove<'a> {
    /// State (in / out).
    pub ps: &'a mut PlayerState,

    // command (in)
    pub cmd: UserCmd,
    /// Collide against these types of surfaces.
    pub tracemask: i32,
    /// If set, diagnostic output will be printed.
    pub debug_level: i32,
    /// If the game is setup for no footsteps by the server.
    pub no_footsteps: bool,
    /// True if a gauntlet attack would actually hit something.
    pub gauntlet_hit: bool,
    pub framecount: i32,

    // results (out)
    pub numtouch: usize,
    pub touchents: [i32; MAXTOUCH],
    /// Bounding box size.
    pub mins: Vec3,
    pub maxs: Vec3,
    pub watertype: i32,
    pub waterlevel: i32,
    pub xyspeed: f32,

    // for fixed msec Pmove
    pub pmove_fixed: bool,
    pub pmove_msec: i32,
}

impl<'a> Pmove<'a> {
    /// A zeroed `pmove_t` (as after `memset`) for `ps`.
    pub fn new(ps: &'a mut PlayerState) -> Self {
        Pmove {
            ps,
            cmd: UserCmd::default(),
            tracemask: 0,
            debug_level: 0,
            no_footsteps: false,
            gauntlet_hit: false,
            framecount: 0,
            numtouch: 0,
            touchents: [0; MAXTOUCH],
            mins: Vec3::ZERO,
            maxs: Vec3::ZERO,
            watertype: 0,
            waterlevel: 0,
            xyspeed: 0.0,
            pmove_fixed: false,
            pmove_msec: 0,
        }
    }

    /// The touched entities (`touchents[0..numtouch]`).
    pub fn touched(&self) -> &[i32] {
        &self.touchents[..self.numtouch]
    }
}

/// `pml_t`: all of the locals are zeroed before each pmove, so the client
/// and the server never differ.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Pml {
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub frametime: f32,
    pub msec: i32,
    pub walking: bool,
    pub ground_plane: bool,
    pub ground_trace: Trace,
    pub impact_speed: f32,
    pub previous_origin: Vec3,
    pub previous_velocity: Vec3,
    pub previous_waterlevel: i32,
}

/// The C globals `pm` and `pml` plus the callbacks.
pub(crate) struct Pm<'p, 'a, E: PmoveEnv + ?Sized> {
    pub pm: &'p mut Pmove<'a>,
    pub env: &'p mut E,
    pub pml: Pml,
}

/// `PM_ClipVelocity`: slide off of the impacting surface.
pub(crate) fn pm_clip_velocity(input: Vec3, normal: Vec3, overbounce: f32) -> Vec3 {
    let mut backoff = input.dot(normal);
    if backoff < 0.0 {
        backoff *= overbounce;
    } else {
        backoff /= overbounce;
    }
    let mut out = Vec3::ZERO;
    for i in 0..3 {
        let change = normal[i] * backoff;
        out[i] = input[i] - change;
    }
    out
}

/// `bg_itemlist[i]` with an unchecked C index made safe.
fn item(i: i32) -> &'static GItem {
    usize::try_from(i).ok().and_then(|i| crate::items::item_list().get(i)).unwrap_or(&GItem::NULL)
}

pub(crate) fn c_pmove() -> i32 {
    C_PMOVE.load(Ordering::Relaxed)
}

impl<E: PmoveEnv + ?Sized> Pm<'_, '_, E> {
    /// `pm->trace` with the player's box, entity and mask.
    pub(crate) fn trace(&mut self, start: Vec3, end: Vec3) -> Trace {
        self.env.trace(start, self.pm.mins, self.pm.maxs, end, self.pm.ps.client_num, self.pm.tracemask)
    }

    fn point_contents(&mut self, point: Vec3) -> i32 {
        self.env.point_contents(point, self.pm.ps.client_num)
    }

    /// `PM_AddEvent`.
    pub(crate) fn add_event(&mut self, new_event: i32) {
        bg_add_predictable_event_to_playerstate(new_event, 0, self.pm.ps);
    }

    /// `PM_AddTouchEnt`.
    pub(crate) fn add_touch_ent(&mut self, entity_num: i32) {
        if entity_num == ENTITYNUM_WORLD {
            return;
        }
        if self.pm.numtouch == MAXTOUCH {
            return;
        }
        // see if it is already added
        if self.pm.touched().contains(&entity_num) {
            return;
        }
        // add it
        self.pm.touchents[self.pm.numtouch] = entity_num;
        self.pm.numtouch += 1;
    }

    /// `PM_StartTorsoAnim`.
    fn start_torso_anim(&mut self, anim: i32) {
        if self.pm.ps.pm_type >= PM_DEAD {
            return;
        }
        self.pm.ps.torso_anim = ((self.pm.ps.torso_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | anim;
    }

    /// `PM_StartLegsAnim`.
    fn start_legs_anim(&mut self, anim: i32) {
        if self.pm.ps.pm_type >= PM_DEAD {
            return;
        }
        if self.pm.ps.legs_timer > 0 {
            return; // a high priority animation is running
        }
        self.pm.ps.legs_anim = ((self.pm.ps.legs_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | anim;
    }

    /// `PM_ContinueLegsAnim`.
    fn continue_legs_anim(&mut self, anim: i32) {
        if (self.pm.ps.legs_anim & !ANIM_TOGGLEBIT) == anim {
            return;
        }
        if self.pm.ps.legs_timer > 0 {
            return; // a high priority animation is running
        }
        self.start_legs_anim(anim);
    }

    /// `PM_ContinueTorsoAnim`.
    fn continue_torso_anim(&mut self, anim: i32) {
        if (self.pm.ps.torso_anim & !ANIM_TOGGLEBIT) == anim {
            return;
        }
        if self.pm.ps.torso_timer > 0 {
            return; // a high priority animation is running
        }
        self.start_torso_anim(anim);
    }

    /// `PM_ForceLegsAnim`.
    fn force_legs_anim(&mut self, anim: i32) {
        self.pm.ps.legs_timer = 0;
        self.start_legs_anim(anim);
    }

    /// The jump/backwards-jump animation choice repeated in several places.
    fn force_jump_anim(&mut self) {
        if self.pm.cmd.forwardmove >= 0 {
            self.force_legs_anim(LEGS_JUMP);
            self.pm.ps.pm_flags &= !PMF_BACKWARDS_JUMP;
        } else {
            self.force_legs_anim(LEGS_JUMPB);
            self.pm.ps.pm_flags |= PMF_BACKWARDS_JUMP;
        }
    }

    /// `PM_Friction`: handles both ground friction and water friction.
    fn friction(&mut self) {
        let vel = self.pm.ps.velocity;
        let mut vec = vel;
        if self.pml.walking {
            vec[2] = 0.0; // ignore slope movement
        }

        let speed = vec.length();
        if speed < 1.0 {
            self.pm.ps.velocity[0] = 0.0;
            self.pm.ps.velocity[1] = 0.0; // allow sinking underwater
            // FIXME: still have z friction underwater?
            return;
        }

        let mut drop = 0.0f32;

        // apply ground friction
        if self.pm.waterlevel <= 1
            && self.pml.walking
            && (self.pml.ground_trace.surface_flags & SURF_SLICK) == 0
            // if getting knocked back, no friction
            && (self.pm.ps.pm_flags & PMF_TIME_KNOCKBACK) == 0
        {
            let control = if speed < PM_STOPSPEED { PM_STOPSPEED } else { speed };
            drop += control * PM_FRICTION * self.pml.frametime;
        }

        // apply water friction even if just wading
        if self.pm.waterlevel != 0 {
            drop += speed * PM_WATERFRICTION * self.pm.waterlevel as f32 * self.pml.frametime;
        }

        // apply flying friction
        if self.pm.ps.powerups[PW_FLIGHT as usize] != 0 {
            drop += speed * PM_FLIGHTFRICTION * self.pml.frametime;
        }

        if self.pm.ps.pm_type == PM_SPECTATOR {
            drop += speed * PM_SPECTATORFRICTION * self.pml.frametime;
        }

        // scale the velocity
        let mut newspeed = speed - drop;
        if newspeed < 0.0 {
            newspeed = 0.0;
        }
        newspeed /= speed;

        let v = &mut self.pm.ps.velocity;
        v[0] *= newspeed;
        v[1] *= newspeed;
        v[2] *= newspeed;
    }

    /// `PM_Accelerate`: handles user intended acceleration (q2 style, with
    /// the strafe jump maxspeed "bug").
    fn accelerate(&mut self, wishdir: Vec3, wishspeed: f32, accel: f32) {
        let currentspeed = self.pm.ps.velocity.dot(wishdir);
        let addspeed = wishspeed - currentspeed;
        if addspeed <= 0.0 {
            return;
        }
        let mut accelspeed = accel * self.pml.frametime * wishspeed;
        if accelspeed > addspeed {
            accelspeed = addspeed;
        }
        for i in 0..3 {
            self.pm.ps.velocity[i] += accelspeed * wishdir[i];
        }
    }

    /// `PM_CmdScale`: the scale factor to apply to cmd movements, so that
    /// axial -127..127 values in all directions don't get a sqrt(2)
    /// distortion in speed.
    fn cmd_scale(&self, cmd: &UserCmd) -> f32 {
        let (f, r, u) = (cmd.forwardmove as i32, cmd.rightmove as i32, cmd.upmove as i32);
        let max = f.abs().max(r.abs()).max(u.abs());
        if max == 0 {
            return 0.0;
        }
        let total = ((f * f + r * r + u * u) as f32).sqrt();
        self.pm.ps.speed as f32 * max as f32 / (127.0 * total)
    }

    /// `PM_SetMovementDir`: the rotation of the legs relative to the facing
    /// direction.
    fn set_movement_dir(&mut self) {
        let (f, r) = (self.pm.cmd.forwardmove, self.pm.cmd.rightmove);
        let ps = &mut *self.pm.ps;
        if f != 0 || r != 0 {
            ps.movement_dir = match (r.signum(), f.signum()) {
                (0, 1) => 0,
                (-1, 1) => 1,
                (-1, 0) => 2,
                (-1, -1) => 3,
                (0, -1) => 4,
                (1, -1) => 5,
                (1, 0) => 6,
                (1, 1) => 7,
                _ => ps.movement_dir,
            };
        } else {
            // if they aren't actively going directly sideways, change the
            // animation to the diagonal so they don't stop too crooked
            if ps.movement_dir == 2 {
                ps.movement_dir = 1;
            } else if ps.movement_dir == 6 {
                ps.movement_dir = 7;
            }
        }
    }

    /// `PM_CheckJump`.
    fn check_jump(&mut self) -> bool {
        if self.pm.ps.pm_flags & PMF_RESPAWNED != 0 {
            return false; // don't allow jump until all buttons are up
        }

        if self.pm.cmd.upmove < 10 {
            // not holding jump
            return false;
        }

        // must wait for jump to be released
        if self.pm.ps.pm_flags & PMF_JUMP_HELD != 0 {
            // clear upmove so cmdscale doesn't lower running speed
            self.pm.cmd.upmove = 0;
            return false;
        }

        self.pml.ground_plane = false; // jumping away
        self.pml.walking = false;
        self.pm.ps.pm_flags |= PMF_JUMP_HELD;

        self.pm.ps.ground_entity_num = ENTITYNUM_NONE;
        self.pm.ps.velocity[2] = JUMP_VELOCITY;
        self.add_event(EV_JUMP);

        self.force_jump_anim();
        true
    }

    /// `PM_CheckWaterJump`.
    ///
    /// ioq3 fix: only solid, playerclip or body contents above the ledge
    /// block the jump (any contents did, e.g. a trigger or fog).
    fn check_water_jump(&mut self) -> bool {
        if self.pm.ps.pm_time != 0 {
            return false;
        }

        // check for water jump
        if self.pm.waterlevel != 2 {
            return false;
        }

        let mut flatforward = Vec3::new(self.pml.forward[0], self.pml.forward[1], 0.0);
        flatforward.normalize();

        let mut spot = self.pm.ps.origin.ma(30.0, flatforward);
        spot[2] += 4.0;
        let cont = self.point_contents(spot);
        if cont & CONTENTS_SOLID == 0 {
            return false;
        }

        spot[2] += 16.0;
        let cont = self.point_contents(spot);
        if cont & (CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY) != 0 {
            return false;
        }

        // jump out of water
        self.pm.ps.velocity = self.pml.forward * 200.0;
        self.pm.ps.velocity[2] = 350.0;

        self.pm.ps.pm_flags |= PMF_TIME_WATERJUMP;
        self.pm.ps.pm_time = 2000;

        true
    }

    /// `PM_WaterJumpMove`: flying out of the water; no control, but falls.
    fn water_jump_move(&mut self) {
        self.step_slide_move(true);

        self.pm.ps.velocity[2] -= self.pm.ps.gravity as f32 * self.pml.frametime;
        if self.pm.ps.velocity[2] < 0.0 {
            // cancel as soon as we are falling down again
            self.pm.ps.pm_flags &= !PMF_ALL_TIMES;
            self.pm.ps.pm_time = 0;
        }
    }

    /// The `wishvel` of the swim and fly moves.
    fn wishvel_3d(&self, scale: f32) -> Vec3 {
        let cmd = &self.pm.cmd;
        let mut wishvel = Vec3::ZERO;
        for i in 0..3 {
            wishvel[i] = scale * self.pml.forward[i] * cmd.forwardmove as f32
                + scale * self.pml.right[i] * cmd.rightmove as f32;
        }
        wishvel[2] += scale * cmd.upmove as f32;
        wishvel
    }

    /// `PM_WaterMove`.
    fn water_move(&mut self) {
        if self.check_water_jump() {
            self.water_jump_move();
            return;
        }
        self.friction();

        let scale = self.cmd_scale(&self.pm.cmd);
        // user intentions
        let wishvel = if scale == 0.0 {
            Vec3::new(0.0, 0.0, -60.0) // sink towards bottom
        } else {
            self.wishvel_3d(scale)
        };

        let mut wishdir = wishvel;
        let mut wishspeed = wishdir.normalize();

        if wishspeed > self.pm.ps.speed as f32 * PM_SWIM_SCALE {
            wishspeed = self.pm.ps.speed as f32 * PM_SWIM_SCALE;
        }

        self.accelerate(wishdir, wishspeed, PM_WATERACCELERATE);

        // make sure we can go up slopes easily under water
        let normal = self.pml.ground_trace.plane.normal;
        if self.pml.ground_plane && self.pm.ps.velocity.dot(normal) < 0.0 {
            let vel = self.pm.ps.velocity.length();
            // slide along the ground plane
            let mut v = pm_clip_velocity(self.pm.ps.velocity, normal, OVERCLIP);
            v.normalize();
            self.pm.ps.velocity = v * vel;
        }

        self.slide_move(false);
    }

    /// `PM_FlyMove`: only with the flight powerup (and spectators).
    fn fly_move(&mut self) {
        // normal slowdown
        self.friction();

        let scale = self.cmd_scale(&self.pm.cmd);
        // user intentions
        let wishvel = if scale == 0.0 { Vec3::ZERO } else { self.wishvel_3d(scale) };

        let mut wishdir = wishvel;
        let wishspeed = wishdir.normalize();

        self.accelerate(wishdir, wishspeed, PM_FLYACCELERATE);

        self.step_slide_move(false);
    }

    /// `PM_AirMove`.
    fn air_move(&mut self) {
        self.friction();

        let fmove = self.pm.cmd.forwardmove as f32;
        let smove = self.pm.cmd.rightmove as f32;

        let cmd = self.pm.cmd;
        let scale = self.cmd_scale(&cmd);

        // set the movementDir so clients can rotate the legs for strafing
        self.set_movement_dir();

        // project moves down to flat plane
        self.pml.forward[2] = 0.0;
        self.pml.right[2] = 0.0;
        self.pml.forward.normalize();
        self.pml.right.normalize();

        let mut wishvel = Vec3::ZERO;
        for i in 0..2 {
            wishvel[i] = self.pml.forward[i] * fmove + self.pml.right[i] * smove;
        }
        wishvel[2] = 0.0;

        let mut wishdir = wishvel;
        let mut wishspeed = wishdir.normalize();
        wishspeed *= scale;

        // not on ground, so little effect on velocity
        self.accelerate(wishdir, wishspeed, PM_AIRACCELERATE);

        // we may have a ground plane that is very steep, even though we
        // don't have a groundentity: slide along the steep plane
        if self.pml.ground_plane {
            self.pm.ps.velocity = pm_clip_velocity(self.pm.ps.velocity, self.pml.ground_trace.plane.normal, OVERCLIP);
        }

        self.step_slide_move(true);
    }

    /// `PM_GrappleMove`.
    fn grapple_move(&mut self) {
        let v = self.pm.ps.grapple_point + self.pml.forward * -16.0;
        let mut vel = v - self.pm.ps.origin;
        let vlen = vel.length();
        vel.normalize();

        if vlen <= 100.0 {
            vel *= 10.0 * vlen;
        } else {
            vel *= 800.0;
        }

        self.pm.ps.velocity = vel;

        self.pml.ground_plane = false;
    }

    /// `PM_WalkMove`.
    fn walk_move(&mut self) {
        if self.pm.waterlevel > 2 && self.pml.forward.dot(self.pml.ground_trace.plane.normal) > 0.0 {
            // begin swimming
            self.water_move();
            return;
        }

        if self.check_jump() {
            // jumped away
            if self.pm.waterlevel > 1 {
                self.water_move();
            } else {
                self.air_move();
            }
            return;
        }

        self.friction();

        let fmove = self.pm.cmd.forwardmove as f32;
        let smove = self.pm.cmd.rightmove as f32;

        let cmd = self.pm.cmd;
        let scale = self.cmd_scale(&cmd);

        // set the movementDir so clients can rotate the legs for strafing
        self.set_movement_dir();

        // project moves down to flat plane
        self.pml.forward[2] = 0.0;
        self.pml.right[2] = 0.0;

        // project the forward and right directions onto the ground plane
        let normal = self.pml.ground_trace.plane.normal;
        self.pml.forward = pm_clip_velocity(self.pml.forward, normal, OVERCLIP);
        self.pml.right = pm_clip_velocity(self.pml.right, normal, OVERCLIP);
        self.pml.forward.normalize();
        self.pml.right.normalize();

        let mut wishvel = Vec3::ZERO;
        for i in 0..3 {
            wishvel[i] = self.pml.forward[i] * fmove + self.pml.right[i] * smove;
        }
        // when going up or down slopes the wish velocity should not be zero

        let mut wishdir = wishvel;
        let mut wishspeed = wishdir.normalize();
        wishspeed *= scale;

        // clamp the speed lower if ducking
        if self.pm.ps.pm_flags & PMF_DUCKED != 0 && wishspeed > self.pm.ps.speed as f32 * PM_DUCK_SCALE {
            wishspeed = self.pm.ps.speed as f32 * PM_DUCK_SCALE;
        }

        // clamp the speed lower if wading or walking on the bottom
        if self.pm.waterlevel != 0 {
            let mut water_scale = self.pm.waterlevel as f32 / 3.0;
            water_scale = 1.0 - (1.0 - PM_SWIM_SCALE) * water_scale;
            if wishspeed > self.pm.ps.speed as f32 * water_scale {
                wishspeed = self.pm.ps.speed as f32 * water_scale;
            }
        }

        // when a player gets hit, they temporarily lose full control, which
        // allows them to be moved a bit
        let slick_or_knockback = (self.pml.ground_trace.surface_flags & SURF_SLICK) != 0
            || self.pm.ps.pm_flags & PMF_TIME_KNOCKBACK != 0;
        let accelerate = if slick_or_knockback { PM_AIRACCELERATE } else { PM_ACCELERATE };

        self.accelerate(wishdir, wishspeed, accelerate);

        if slick_or_knockback {
            self.pm.ps.velocity[2] -= self.pm.ps.gravity as f32 * self.pml.frametime;
        }
        // else: don't reset the z velocity for slopes

        let vel = self.pm.ps.velocity.length();

        // slide along the ground plane
        let mut v = pm_clip_velocity(self.pm.ps.velocity, normal, OVERCLIP);

        // don't decrease velocity when going up or down a slope
        v.normalize();
        self.pm.ps.velocity = v * vel;

        // don't do anything if standing still
        if self.pm.ps.velocity[0] == 0.0 && self.pm.ps.velocity[1] == 0.0 {
            return;
        }

        self.step_slide_move(false);
    }

    /// `PM_DeadMove`.
    fn dead_move(&mut self) {
        if !self.pml.walking {
            return;
        }

        // extra friction
        let mut forward = self.pm.ps.velocity.length();
        forward -= 20.0;
        if forward <= 0.0 {
            self.pm.ps.velocity = Vec3::ZERO;
        } else {
            self.pm.ps.velocity.normalize();
            self.pm.ps.velocity *= forward;
        }
    }

    /// `PM_NoclipMove`.
    fn noclip_move(&mut self) {
        self.pm.ps.viewheight = DEFAULT_VIEWHEIGHT;

        // friction
        let speed = self.pm.ps.velocity.length();
        if speed < 1.0 {
            self.pm.ps.velocity = Vec3::ZERO;
        } else {
            let mut drop = 0.0f32;

            let friction = PM_FRICTION * 1.5; // extra friction
            let control = if speed < PM_STOPSPEED { PM_STOPSPEED } else { speed };
            drop += control * friction * self.pml.frametime;

            // scale the velocity
            let mut newspeed = speed - drop;
            if newspeed < 0.0 {
                newspeed = 0.0;
            }
            newspeed /= speed;

            self.pm.ps.velocity *= newspeed;
        }

        // accelerate
        let scale = self.cmd_scale(&self.pm.cmd);

        let fmove = self.pm.cmd.forwardmove as f32;
        let smove = self.pm.cmd.rightmove as f32;

        let mut wishvel = Vec3::ZERO;
        for i in 0..3 {
            wishvel[i] = self.pml.forward[i] * fmove + self.pml.right[i] * smove;
        }
        wishvel[2] += self.pm.cmd.upmove as f32;

        let mut wishdir = wishvel;
        let mut wishspeed = wishdir.normalize();
        wishspeed *= scale;

        self.accelerate(wishdir, wishspeed, PM_ACCELERATE);

        // move
        self.pm.ps.origin = self.pm.ps.origin.ma(self.pml.frametime, self.pm.ps.velocity);
    }

    /// `PM_FootstepForSurface`: an event number appropriate for the ground
    /// surface.
    fn footstep_for_surface(&self) -> i32 {
        if self.pml.ground_trace.surface_flags & SURF_NOSTEPS != 0 {
            return 0;
        }
        if self.pml.ground_trace.surface_flags & SURF_METALSTEPS != 0 {
            return EV_FOOTSTEP_METAL;
        }
        EV_FOOTSTEP
    }

    /// `PM_CrashLand`: check for hard landings that generate sound events.
    fn crash_land(&mut self) {
        // decide which landing animation to use
        if self.pm.ps.pm_flags & PMF_BACKWARDS_JUMP != 0 {
            self.force_legs_anim(LEGS_LANDB);
        } else {
            self.force_legs_anim(LEGS_LAND);
        }

        self.pm.ps.legs_timer = TIMER_LAND;

        // calculate the exact velocity on landing
        let dist = self.pm.ps.origin[2] - self.pml.previous_origin[2];
        let vel = self.pml.previous_velocity[2];
        let acc = -self.pm.ps.gravity as f32;

        let a = acc / 2.0;
        let b = vel;
        let c = -dist;

        let den = b * b - 4.0 * a * c;
        if den < 0.0 {
            return;
        }
        let t = (-b - den.sqrt()) / (2.0 * a);

        let mut delta = vel + t * acc;
        delta = delta * delta * 0.0001;

        // ducking while falling doubles damage
        if self.pm.ps.pm_flags & PMF_DUCKED != 0 {
            delta *= 2.0;
        }

        // never take falling damage if completely underwater
        if self.pm.waterlevel == 3 {
            return;
        }

        // reduce falling damage if there is standing water
        if self.pm.waterlevel == 2 {
            delta *= 0.25;
        }
        if self.pm.waterlevel == 1 {
            delta *= 0.5;
        }

        if delta < 1.0 {
            return;
        }

        // create a local entity event to play the sound

        // SURF_NODAMAGE is used for bounce pads where you don't ever want to
        // take damage or play a crunch sound
        if self.pml.ground_trace.surface_flags & SURF_NODAMAGE == 0 {
            if delta > 60.0 {
                self.add_event(EV_FALL_FAR);
            } else if delta > 40.0 {
                // this is a pain grunt, so don't play it if dead
                if self.pm.ps.stats[STAT_HEALTH] > 0 {
                    self.add_event(EV_FALL_MEDIUM);
                }
            } else if delta > 7.0 {
                self.add_event(EV_FALL_SHORT);
            } else {
                let ev = self.footstep_for_surface();
                self.add_event(ev);
            }
        }

        // start footstep cycle over
        self.pm.ps.bob_cycle = 0;
    }

    /// `PM_CorrectAllSolid`.
    fn correct_all_solid(&mut self) -> bool {
        if self.pm.debug_level != 0 {
            com_printf!("{}:allsolid\n", c_pmove());
        }

        // jitter around
        for i in -1..=1 {
            for j in -1..=1 {
                for k in -1..=1 {
                    let mut point = self.pm.ps.origin;
                    point[0] += i as f32;
                    point[1] += j as f32;
                    point[2] += k as f32;
                    let trace = self.trace(point, point);
                    if !trace.allsolid {
                        let o = self.pm.ps.origin;
                        let point = Vec3::new(o[0], o[1], o[2] - 0.25);
                        self.pml.ground_trace = self.trace(o, point);
                        return true;
                    }
                }
            }
        }

        self.pm.ps.ground_entity_num = ENTITYNUM_NONE;
        self.pml.ground_plane = false;
        self.pml.walking = false;

        false
    }

    /// `PM_GroundTraceMissed`: the ground trace didn't hit a surface, so we
    /// are in freefall.
    fn ground_trace_missed(&mut self) {
        if self.pm.ps.ground_entity_num != ENTITYNUM_NONE {
            // we just transitioned into freefall
            if self.pm.debug_level != 0 {
                com_printf!("{}:lift\n", c_pmove());
            }

            // if they aren't in a jumping animation and the ground is a ways
            // away, force into it; if we didn't do the trace, the player
            // would be backflipping down staircases
            let mut point = self.pm.ps.origin;
            point[2] -= 64.0;

            let trace = self.trace(self.pm.ps.origin, point);
            if trace.fraction == 1.0 {
                self.force_jump_anim();
            }
        }

        self.pm.ps.ground_entity_num = ENTITYNUM_NONE;
        self.pml.ground_plane = false;
        self.pml.walking = false;
    }

    /// `PM_GroundTrace`.
    fn ground_trace(&mut self) {
        let o = self.pm.ps.origin;
        let point = Vec3::new(o[0], o[1], o[2] - 0.25);

        let mut trace = self.trace(o, point);
        self.pml.ground_trace = trace;

        // do something corrective if the trace starts in a solid...
        if trace.allsolid {
            if !self.correct_all_solid() {
                return;
            }
            // C: PM_CorrectAllSolid wrote the new trace through the pointer
            trace = self.pml.ground_trace;
        }

        // if the trace didn't hit anything, we are in free fall
        if trace.fraction == 1.0 {
            self.ground_trace_missed();
            self.pml.ground_plane = false;
            self.pml.walking = false;
            return;
        }

        // check if getting thrown off the ground
        if self.pm.ps.velocity[2] > 0.0 && self.pm.ps.velocity.dot(trace.plane.normal) > 10.0 {
            if self.pm.debug_level != 0 {
                com_printf!("{}:kickoff\n", c_pmove());
            }
            // go into jump animation
            self.force_jump_anim();

            self.pm.ps.ground_entity_num = ENTITYNUM_NONE;
            self.pml.ground_plane = false;
            self.pml.walking = false;
            return;
        }

        // slopes that are too steep will not be considered onground
        if trace.plane.normal[2] < MIN_WALK_NORMAL {
            if self.pm.debug_level != 0 {
                com_printf!("{}:steep\n", c_pmove());
            }
            // FIXME: if they can't slide down the slope, let them walk
            // (sharp crevices)
            self.pm.ps.ground_entity_num = ENTITYNUM_NONE;
            self.pml.ground_plane = true;
            self.pml.walking = false;
            return;
        }

        self.pml.ground_plane = true;
        self.pml.walking = true;

        // hitting solid ground will end a waterjump
        if self.pm.ps.pm_flags & PMF_TIME_WATERJUMP != 0 {
            self.pm.ps.pm_flags &= !(PMF_TIME_WATERJUMP | PMF_TIME_LAND);
            self.pm.ps.pm_time = 0;
        }

        if self.pm.ps.ground_entity_num == ENTITYNUM_NONE {
            // just hit the ground
            if self.pm.debug_level != 0 {
                com_printf!("{}:Land\n", c_pmove());
            }

            self.crash_land();

            // don't do landing time if we were just going down a slope
            if self.pml.previous_velocity[2] < -200.0 {
                // don't allow another jump for a little while
                self.pm.ps.pm_flags |= PMF_TIME_LAND;
                self.pm.ps.pm_time = 250;
            }
        }

        self.pm.ps.ground_entity_num = trace.entity_num;

        // don't reset the z velocity for slopes

        self.add_touch_ent(trace.entity_num);
    }

    /// `PM_SetWaterLevel`.
    fn set_water_level(&mut self) {
        // get waterlevel, accounting for ducking
        self.pm.waterlevel = 0;
        self.pm.watertype = 0;

        let o = self.pm.ps.origin;
        let mut point = Vec3::new(o[0], o[1], o[2] + MINS_Z as f32 + 1.0);
        let cont = self.point_contents(point);

        if cont & MASK_WATER != 0 {
            let sample2 = self.pm.ps.viewheight - MINS_Z;
            let sample1 = sample2 / 2;

            self.pm.watertype = cont;
            self.pm.waterlevel = 1;
            point[2] = o[2] + MINS_Z as f32 + sample1 as f32;
            let cont = self.point_contents(point);
            if cont & MASK_WATER != 0 {
                self.pm.waterlevel = 2;
                point[2] = o[2] + MINS_Z as f32 + sample2 as f32;
                let cont = self.point_contents(point);
                if cont & MASK_WATER != 0 {
                    self.pm.waterlevel = 3;
                }
            }
        }
    }

    /// `PM_CheckDuck`: sets mins, maxs, and `ps.viewheight`.
    fn check_duck(&mut self) {
        if self.pm.ps.powerups[PW_INVULNERABILITY as usize] != 0 {
            if self.pm.ps.pm_flags & PMF_INVULEXPAND != 0 {
                // invulnerability sphere has a 42 units radius
                self.pm.mins = Vec3::splat(-INVUL_RADIUS);
                self.pm.maxs = Vec3::splat(INVUL_RADIUS);
            } else {
                self.pm.mins = Vec3::new(-PLAYER_WIDTH, -PLAYER_WIDTH, MINS_Z as f32);
                self.pm.maxs = Vec3::new(PLAYER_WIDTH, PLAYER_WIDTH, CROUCH_HEIGHT);
            }
            self.pm.ps.pm_flags |= PMF_DUCKED;
            self.pm.ps.viewheight = CROUCH_VIEWHEIGHT;
            return;
        }
        self.pm.ps.pm_flags &= !PMF_INVULEXPAND;

        self.pm.mins[0] = -PLAYER_WIDTH;
        self.pm.mins[1] = -PLAYER_WIDTH;

        self.pm.maxs[0] = PLAYER_WIDTH;
        self.pm.maxs[1] = PLAYER_WIDTH;

        self.pm.mins[2] = MINS_Z as f32;

        if self.pm.ps.pm_type == PM_DEAD {
            self.pm.maxs[2] = DEAD_HEIGHT;
            self.pm.ps.viewheight = DEAD_VIEWHEIGHT;
            return;
        }

        if self.pm.cmd.upmove < 0 {
            // duck
            self.pm.ps.pm_flags |= PMF_DUCKED;
        } else if self.pm.ps.pm_flags & PMF_DUCKED != 0 {
            // stand up if possible
            self.pm.maxs[2] = DEFAULT_HEIGHT;
            let trace = self.trace(self.pm.ps.origin, self.pm.ps.origin);
            if !trace.allsolid {
                self.pm.ps.pm_flags &= !PMF_DUCKED;
            }
        }

        if self.pm.ps.pm_flags & PMF_DUCKED != 0 {
            self.pm.maxs[2] = CROUCH_HEIGHT;
            self.pm.ps.viewheight = CROUCH_VIEWHEIGHT;
        } else {
            self.pm.maxs[2] = DEFAULT_HEIGHT;
            self.pm.ps.viewheight = DEFAULT_VIEWHEIGHT;
        }
    }

    /// `PM_Footsteps`.
    fn footsteps(&mut self) {
        // calculate speed and cycle to be used for all cyclic walking effects
        let v = self.pm.ps.velocity;
        self.pm.xyspeed = (v[0] * v[0] + v[1] * v[1]).sqrt();

        if self.pm.ps.ground_entity_num == ENTITYNUM_NONE {
            if self.pm.ps.powerups[PW_INVULNERABILITY as usize] != 0 {
                self.continue_legs_anim(LEGS_IDLECR);
            }
            // airborne leaves position in cycle intact, but doesn't advance
            if self.pm.waterlevel > 1 {
                self.continue_legs_anim(LEGS_SWIM);
            }
            return;
        }

        // if not trying to move
        if self.pm.cmd.forwardmove == 0 && self.pm.cmd.rightmove == 0 {
            if self.pm.xyspeed < 5.0 {
                self.pm.ps.bob_cycle = 0; // start at beginning of cycle again
                if self.pm.ps.pm_flags & PMF_DUCKED != 0 {
                    self.continue_legs_anim(LEGS_IDLECR);
                } else {
                    self.continue_legs_anim(LEGS_IDLE);
                }
            }
            return;
        }

        let mut footstep = false;
        let bobmove: f32;
        let backwards = self.pm.ps.pm_flags & PMF_BACKWARDS_RUN != 0;

        if self.pm.ps.pm_flags & PMF_DUCKED != 0 {
            bobmove = 0.5; // ducked characters bob much faster
            self.continue_legs_anim(if backwards { LEGS_BACKCR } else { LEGS_WALKCR });
            // ducked characters never play footsteps
        } else if self.pm.cmd.buttons & BUTTON_WALKING == 0 {
            bobmove = 0.4; // faster speeds bob faster
            self.continue_legs_anim(if backwards { LEGS_BACK } else { LEGS_RUN });
            footstep = true;
        } else {
            bobmove = 0.3; // walking bobs slow
            self.continue_legs_anim(if backwards { LEGS_BACKWALK } else { LEGS_WALK });
        }

        // check for footstep / splash sounds
        let old = self.pm.ps.bob_cycle;
        self.pm.ps.bob_cycle = (old as f32 + bobmove * self.pml.msec as f32) as i32 & 255;

        // if we just crossed a cycle boundary, play an appropriate footstep
        // event
        if ((old + 64) ^ (self.pm.ps.bob_cycle + 64)) & 128 != 0 {
            match self.pm.waterlevel {
                0 => {
                    // on ground will only play sounds if running
                    if footstep && !self.pm.no_footsteps {
                        let ev = self.footstep_for_surface();
                        self.add_event(ev);
                    }
                }
                // splashing
                1 => self.add_event(EV_FOOTSPLASH),
                // wading / swimming at surface
                2 => self.add_event(EV_SWIM),
                // no sound when completely underwater
                _ => {}
            }
        }
    }

    /// `PM_WaterEvents`: sound events for entering and leaving water.
    fn water_events(&mut self) {
        let prev = self.pml.previous_waterlevel;
        let now = self.pm.waterlevel;
        // if just entered a water volume, play a sound
        if prev == 0 && now != 0 {
            self.add_event(EV_WATER_TOUCH);
        }
        // if just completely exited a water volume, play a sound
        if prev != 0 && now == 0 {
            self.add_event(EV_WATER_LEAVE);
        }
        // check for head just going under water
        if prev != 3 && now == 3 {
            self.add_event(EV_WATER_UNDER);
        }
        // check for head just coming out of water
        if prev == 3 && now != 3 {
            self.add_event(EV_WATER_CLEAR);
        }
    }

    /// `PM_BeginWeaponChange`.
    fn begin_weapon_change(&mut self, weapon: i32) {
        if weapon <= WP_NONE || weapon >= WP_NUM_WEAPONS {
            return;
        }
        if self.pm.ps.stats[STAT_WEAPONS] & (1 << weapon) == 0 {
            return;
        }
        if self.pm.ps.weaponstate == WEAPON_DROPPING {
            return;
        }

        self.add_event(EV_CHANGE_WEAPON);
        self.pm.ps.weaponstate = WEAPON_DROPPING;
        self.pm.ps.weapon_time += 200;
        self.start_torso_anim(TORSO_DROP);
    }

    /// `PM_FinishWeaponChange`.
    fn finish_weapon_change(&mut self) {
        let mut weapon = self.pm.cmd.weapon as i32;
        if !(WP_NONE..WP_NUM_WEAPONS).contains(&weapon) {
            weapon = WP_NONE;
        }
        if self.pm.ps.stats[STAT_WEAPONS] & (1 << weapon) == 0 {
            weapon = WP_NONE;
        }

        self.pm.ps.weapon = weapon;
        self.pm.ps.weaponstate = WEAPON_RAISING;
        self.pm.ps.weapon_time += 250;
        self.start_torso_anim(TORSO_RAISE);
    }

    /// `PM_TorsoAnimation`.
    fn torso_animation(&mut self) {
        if self.pm.ps.weaponstate == WEAPON_READY {
            if self.pm.ps.weapon == WP_GAUNTLET {
                self.continue_torso_anim(TORSO_STAND2);
            } else {
                self.continue_torso_anim(TORSO_STAND);
            }
        }
    }

    /// `ps->ammo[ps->weapon]`, 0 for an out-of-range weapon.
    fn ammo(&self) -> i32 {
        usize::try_from(self.pm.ps.weapon).ok().and_then(|w| self.pm.ps.ammo.get(w).copied()).unwrap_or(0)
    }

    /// `PM_Weapon`: generates weapon events and modifies the weapon counter.
    fn weapon(&mut self) {
        // don't allow attack until all buttons are up
        if self.pm.ps.pm_flags & PMF_RESPAWNED != 0 {
            return;
        }

        // ignore if spectator
        if self.pm.ps.persistant[PERS_TEAM] == TEAM_SPECTATOR {
            return;
        }

        // check for dead player
        if self.pm.ps.stats[STAT_HEALTH] <= 0 {
            self.pm.ps.weapon = WP_NONE;
            return;
        }

        // check for item using
        if self.pm.cmd.buttons & BUTTON_USE_HOLDABLE != 0 {
            if self.pm.ps.pm_flags & PMF_USE_ITEM_HELD == 0 {
                let holdable = item(self.pm.ps.stats[STAT_HOLDABLE_ITEM]);
                if holdable.gi_tag == HI_MEDKIT
                    && self.pm.ps.stats[STAT_HEALTH] >= self.pm.ps.stats[STAT_MAX_HEALTH] + 25
                {
                    // don't use medkit if at max health
                } else {
                    self.pm.ps.pm_flags |= PMF_USE_ITEM_HELD;
                    self.add_event(EV_USE_ITEM0 + holdable.gi_tag);
                    self.pm.ps.stats[STAT_HOLDABLE_ITEM] = 0;
                }
                return;
            }
        } else {
            self.pm.ps.pm_flags &= !PMF_USE_ITEM_HELD;
        }

        // make weapon function
        if self.pm.ps.weapon_time > 0 {
            self.pm.ps.weapon_time -= self.pml.msec;
        }

        // check for weapon change: can't change if weapon is firing, but
        // can change again if lowering or raising
        if (self.pm.ps.weapon_time <= 0 || self.pm.ps.weaponstate != WEAPON_FIRING)
            && self.pm.ps.weapon != self.pm.cmd.weapon as i32
        {
            self.begin_weapon_change(self.pm.cmd.weapon as i32);
        }

        if self.pm.ps.weapon_time > 0 {
            return;
        }

        // change weapon if time
        if self.pm.ps.weaponstate == WEAPON_DROPPING {
            self.finish_weapon_change();
            return;
        }

        if self.pm.ps.weaponstate == WEAPON_RAISING {
            self.pm.ps.weaponstate = WEAPON_READY;
            if self.pm.ps.weapon == WP_GAUNTLET {
                self.start_torso_anim(TORSO_STAND2);
            } else {
                self.start_torso_anim(TORSO_STAND);
            }
            return;
        }

        // check for fire
        if self.pm.cmd.buttons & BUTTON_ATTACK == 0 {
            self.pm.ps.weapon_time = 0;
            self.pm.ps.weaponstate = WEAPON_READY;
            return;
        }

        // start the animation even if out of ammo
        if self.pm.ps.weapon == WP_GAUNTLET {
            // the gauntlet only "fires" when it actually hits something
            if !self.pm.gauntlet_hit {
                self.pm.ps.weapon_time = 0;
                self.pm.ps.weaponstate = WEAPON_READY;
                return;
            }
            self.start_torso_anim(TORSO_ATTACK2);
        } else {
            self.start_torso_anim(TORSO_ATTACK);
        }

        self.pm.ps.weaponstate = WEAPON_FIRING;

        // check for out of ammo
        if self.ammo() == 0 {
            self.add_event(EV_NOAMMO);
            self.pm.ps.weapon_time += 500;
            return;
        }

        // take an ammo away if not infinite
        if self.ammo() != -1 {
            self.pm.ps.ammo[self.pm.ps.weapon as usize] -= 1;
        }

        // fire weapon
        self.add_event(EV_FIRE_WEAPON);

        let mut add_time = match self.pm.ps.weapon {
            w if crate::profile::ferrovane() => crate::fv_items::fv_refire(w),
            WP_LIGHTNING => 50,
            WP_SHOTGUN => 1000,
            WP_MACHINEGUN => 100,
            WP_GRENADE_LAUNCHER => 800,
            WP_ROCKET_LAUNCHER => 800,
            WP_PLASMAGUN => 100,
            WP_RAILGUN => 1500,
            WP_BFG => 200,
            WP_GRAPPLING_HOOK => 400,
            _ => 400, // WP_GAUNTLET and default
        };

        if self.pm.ps.powerups[PW_HASTE as usize] != 0 {
            add_time = (add_time as f32 / 1.3) as i32;
        }

        self.pm.ps.weapon_time += add_time;
    }

    /// `PM_Animate`.
    fn animate(&mut self) {
        if self.pm.cmd.buttons & BUTTON_GESTURE != 0 && self.pm.ps.torso_timer == 0 {
            self.start_torso_anim(TORSO_GESTURE);
            self.pm.ps.torso_timer = TIMER_GESTURE;
            self.add_event(EV_TAUNT);
        }
    }

    /// `PM_DropTimers`.
    fn drop_timers(&mut self) {
        let msec = self.pml.msec;
        let ps = &mut *self.pm.ps;
        // drop misc timing counter
        if ps.pm_time != 0 {
            if msec >= ps.pm_time {
                ps.pm_flags &= !PMF_ALL_TIMES;
                ps.pm_time = 0;
            } else {
                ps.pm_time -= msec;
            }
        }

        // drop animation counter
        if ps.legs_timer > 0 {
            ps.legs_timer = (ps.legs_timer - msec).max(0);
        }
        if ps.torso_timer > 0 {
            ps.torso_timer = (ps.torso_timer - msec).max(0);
        }
    }

    /// `PmoveSingle`.
    fn pmove_single(&mut self) {
        // this counter lets us debug movement problems with a journal by
        // setting a conditional breakpoint for the previous frame
        C_PMOVE.fetch_add(1, Ordering::Relaxed);

        let pm = &mut *self.pm;

        // clear results
        pm.numtouch = 0;
        pm.watertype = 0;
        pm.waterlevel = 0;

        if pm.ps.stats[STAT_HEALTH] <= 0 {
            pm.tracemask &= !CONTENTS_BODY; // corpses can fly through bodies
        }

        // make sure walking button is clear if they are running, to avoid
        // proxy no-footsteps cheats
        if (pm.cmd.forwardmove as i32).abs() > 64 || (pm.cmd.rightmove as i32).abs() > 64 {
            pm.cmd.buttons &= !BUTTON_WALKING;
        }

        // set the talk balloon flag
        if pm.cmd.buttons & BUTTON_TALK != 0 {
            pm.ps.e_flags |= EF_TALK;
        } else {
            pm.ps.e_flags &= !EF_TALK;
        }

        // set the firing flag for continuous beam weapons
        // ioq3 fix: not while noclipping
        let ammo = self.ammo();
        let pm = &mut *self.pm;
        if pm.ps.pm_flags & PMF_RESPAWNED == 0
            && pm.ps.pm_type != PM_INTERMISSION
            && pm.ps.pm_type != PM_NOCLIP
            && pm.cmd.buttons & BUTTON_ATTACK != 0
            && ammo != 0
        {
            pm.ps.e_flags |= EF_FIRING;
        } else {
            pm.ps.e_flags &= !EF_FIRING;
        }

        // clear the respawned flag if attack and use are cleared
        if pm.ps.stats[STAT_HEALTH] > 0 && pm.cmd.buttons & (BUTTON_ATTACK | BUTTON_USE_HOLDABLE) == 0 {
            pm.ps.pm_flags &= !PMF_RESPAWNED;
        }

        // if talk button is down, disallow all other input; this is to
        // prevent any possible intercept proxy from adding fake talk
        // balloons
        if pm.cmd.buttons & BUTTON_TALK != 0 {
            // keep the talk button set tho for when the cmd.serverTime > 66
            // msec and the same cmd is used multiple times in Pmove
            pm.cmd.buttons = BUTTON_TALK;
            pm.cmd.forwardmove = 0;
            pm.cmd.rightmove = 0;
            pm.cmd.upmove = 0;
        }

        // clear all pmove local vars
        self.pml = Pml::default();

        // determine the time
        self.pml.msec = (pm.cmd.server_time - pm.ps.command_time).clamp(1, 200);
        pm.ps.command_time = pm.cmd.server_time;

        // save old org in case we get stuck
        self.pml.previous_origin = pm.ps.origin;

        // save old velocity for crashlanding
        self.pml.previous_velocity = pm.ps.velocity;

        self.pml.frametime = self.pml.msec as f32 * 0.001;

        // update the viewangles
        pm_update_view_angles(pm.ps, &pm.cmd);

        (self.pml.forward, self.pml.right, self.pml.up) = angle_vectors_vm(pm.ps.viewangles);

        if pm.cmd.upmove < 10 {
            // not holding jump
            pm.ps.pm_flags &= !PMF_JUMP_HELD;
        }

        // decide if backpedaling animations should be used
        if pm.cmd.forwardmove < 0 {
            pm.ps.pm_flags |= PMF_BACKWARDS_RUN;
        } else if pm.cmd.forwardmove > 0 || (pm.cmd.forwardmove == 0 && pm.cmd.rightmove != 0) {
            pm.ps.pm_flags &= !PMF_BACKWARDS_RUN;
        }

        if pm.ps.pm_type >= PM_DEAD {
            pm.cmd.forwardmove = 0;
            pm.cmd.rightmove = 0;
            pm.cmd.upmove = 0;
        }

        match pm.ps.pm_type {
            PM_SPECTATOR => {
                self.check_duck();
                self.fly_move();
                self.drop_timers();
                return;
            }
            PM_NOCLIP => {
                self.noclip_move();
                self.drop_timers();
                return;
            }
            // no movement at all
            PM_FREEZE | PM_INTERMISSION | PM_SPINTERMISSION => return,
            _ => {}
        }

        // set watertype, and waterlevel
        self.set_water_level();
        self.pml.previous_waterlevel = self.pm.waterlevel;

        // set mins, maxs, and viewheight
        self.check_duck();

        // set groundentity
        self.ground_trace();

        if self.pm.ps.pm_type == PM_DEAD {
            self.dead_move();
        }

        self.drop_timers();

        if self.pm.ps.powerups[PW_FLIGHT as usize] != 0 {
            // flight powerup doesn't allow jump and has different friction
            self.fly_move();
        } else if self.pm.ps.pm_flags & PMF_GRAPPLE_PULL != 0 {
            self.grapple_move();
            // We can wiggle a bit
            self.air_move();
        } else if self.pm.ps.pm_flags & PMF_TIME_WATERJUMP != 0 {
            self.water_jump_move();
        } else if self.pm.waterlevel > 1 {
            // swimming
            self.water_move();
        } else if self.pml.walking {
            // walking on ground
            self.walk_move();
        } else {
            // airborne
            self.air_move();
        }

        self.animate();

        // set groundentity, watertype, and waterlevel
        self.ground_trace();
        self.set_water_level();

        // weapons
        self.weapon();

        // torso animation
        self.torso_animation();

        // footstep events / legs animations
        self.footsteps();

        // entering / leaving water splashes
        self.water_events();

        // snap some parts of playerstate to save network bandwidth
        // (trap_SnapVector: Sys_SnapVector rounds to nearest)
        for c in &mut self.pm.ps.velocity.0 {
            *c = c.round_ties_even();
        }
    }
}

/// `PM_UpdateViewAngles`: can also be used as another entry point when only
/// the viewangles are being updated instead of a full move.
pub fn pm_update_view_angles(ps: &mut PlayerState, cmd: &UserCmd) {
    if ps.pm_type == PM_INTERMISSION || ps.pm_type == PM_SPINTERMISSION {
        return; // no view changes at all
    }

    if ps.pm_type != PM_SPECTATOR && ps.stats[STAT_HEALTH] <= 0 {
        return; // no view changes at all
    }

    // circularly clamp the angles with deltas
    for i in 0..3 {
        let mut temp = cmd.angles[i].wrapping_add(ps.delta_angles[i]) as i16;
        if i == PITCH {
            // don't let the player look up or down more than 90 degrees
            if temp > 16000 {
                ps.delta_angles[i] = 16000 - cmd.angles[i];
                temp = 16000;
            } else if temp < -16000 {
                ps.delta_angles[i] = -16000 - cmd.angles[i];
                temp = -16000;
            }
        }
        ps.viewangles[i] = short_to_angle(temp as i32);
    }
}

/// `Pmove`: can be called by either the server or the client. Chops the
/// move up into pieces of at most 66 msec (or `pmove_msec` with
/// `pmove_fixed`) to prevent framerate dependent behavior.
pub fn pmove<E: PmoveEnv + ?Sized>(pmove: &mut Pmove<'_>, env: &mut E) {
    let final_time = pmove.cmd.server_time;

    if final_time < pmove.ps.command_time {
        return; // should not happen
    }

    if final_time > pmove.ps.command_time + 1000 {
        pmove.ps.command_time = final_time - 1000;
    }

    pmove.ps.pmove_framecount = (pmove.ps.pmove_framecount + 1) & ((1 << PS_PMOVEFRAMECOUNTBITS) - 1);

    let mut ctx = Pm { pm: pmove, env, pml: Pml::default() };

    // chop the move up if it is too long, to prevent framerate dependent
    // behavior
    while ctx.pm.ps.command_time != final_time {
        let mut msec = final_time - ctx.pm.ps.command_time;

        if ctx.pm.pmove_fixed {
            // (at least 1 msec: C loops forever on pmove_msec 0)
            if msec > ctx.pm.pmove_msec {
                msec = ctx.pm.pmove_msec.max(1);
            }
        } else if msec > 66 {
            msec = 66;
        }
        ctx.pm.cmd.server_time = ctx.pm.ps.command_time + msec;
        ctx.pmove_single();

        if ctx.pm.ps.pm_flags & PMF_JUMP_HELD != 0 {
            ctx.pm.cmd.upmove = 20;
        }
    }
}

#[cfg(test)]
mod tests;
