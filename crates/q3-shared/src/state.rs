//! Network-visible game state shared by the engine and the game modules
//! (`trajectory_t`, `entityState_t`, `playerState_t`, `usercmd_t`).
//!
//! The layouts are `#[repr(C)]` and match the C structures exactly: the
//! QVM modules read and write them in their memory images.

use crate::math::Vec3;
use crate::{MAX_PERSISTANT, MAX_POWERUPS, MAX_PS_EVENTS, MAX_STATS, MAX_WEAPONS};

/// `trType_t`.
pub mod tr_type {
    pub const STATIONARY: i32 = 0;
    /// Non-parametric, but interpolate between snapshots.
    pub const INTERPOLATE: i32 = 1;
    pub const LINEAR: i32 = 2;
    pub const LINEAR_STOP: i32 = 3;
    /// `value = base + sin(time / duration) * delta`.
    pub const SINE: i32 = 4;
    pub const GRAVITY: i32 = 5;
}

/// `trajectory_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Trajectory {
    pub tr_type: i32,
    pub tr_time: i32,
    /// If non-zero, `tr_time + tr_duration` is the stop time.
    pub tr_duration: i32,
    pub tr_base: Vec3,
    /// Velocity, etc.
    pub tr_delta: Vec3,
}

/// `entityState_t`: what the server tells clients about an entity.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EntityState {
    /// Entity index.
    pub number: i32,
    pub e_type: i32,
    pub e_flags: i32,
    /// For calculating position.
    pub pos: Trajectory,
    /// For calculating angles.
    pub apos: Trajectory,
    pub time: i32,
    pub time2: i32,
    pub origin: Vec3,
    pub origin2: Vec3,
    pub angles: Vec3,
    pub angles2: Vec3,
    /// Shotgun sources, etc.
    pub other_entity_num: i32,
    pub other_entity_num2: i32,
    /// `ENTITYNUM_NONE` = in air.
    pub ground_entity_num: i32,
    /// `r + (g << 8) + (b << 16) + (intensity << 24)`.
    pub constant_light: i32,
    /// Constantly loop this sound.
    pub loop_sound: i32,
    pub modelindex: i32,
    pub modelindex2: i32,
    /// 0 to `MAX_CLIENTS - 1`, for players and corpses.
    pub client_num: i32,
    pub frame: i32,
    /// For client side prediction; set by `trap_LinkEntity`.
    pub solid: i32,
    /// Impulse events: muzzle flashes, footsteps, etc.
    pub event: i32,
    pub event_parm: i32,
    /// Bit flags.
    pub powerups: i32,
    /// Determines weapon and flash model, etc.
    pub weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,
    pub generic1: i32,
}

/// `playerState_t`: the full state of the player the client is viewing.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerState {
    /// `cmd.server_time` of the last executed command.
    pub command_time: i32,
    pub pm_type: i32,
    /// For view bobbing and footstep generation.
    pub bob_cycle: i32,
    /// Ducked, jump held, etc.
    pub pm_flags: i32,
    pub pm_time: i32,
    pub origin: Vec3,
    pub velocity: Vec3,
    pub weapon_time: i32,
    pub gravity: i32,
    pub speed: i32,
    /// Add to command angles to get the view direction.
    pub delta_angles: [i32; 3],
    /// `ENTITYNUM_NONE` = in air.
    pub ground_entity_num: i32,
    pub legs_timer: i32,
    pub legs_anim: i32,
    pub torso_timer: i32,
    pub torso_anim: i32,
    /// 0 to 7, the relative angle of movement.
    pub movement_dir: i32,
    pub grapple_point: Vec3,
    pub e_flags: i32,
    pub event_sequence: i32,
    pub events: [i32; MAX_PS_EVENTS],
    pub event_parms: [i32; MAX_PS_EVENTS],
    pub external_event: i32,
    pub external_event_parm: i32,
    pub external_event_time: i32,
    pub client_num: i32,
    pub weapon: i32,
    pub weaponstate: i32,
    pub viewangles: Vec3,
    pub viewheight: i32,
    pub damage_event: i32,
    pub damage_yaw: i32,
    pub damage_pitch: i32,
    pub damage_count: i32,
    pub stats: [i32; MAX_STATS],
    /// Stats that aren't cleared on death.
    pub persistant: [i32; MAX_PERSISTANT],
    /// `level.time` that each powerup runs out.
    pub powerups: [i32; MAX_POWERUPS],
    pub ammo: [i32; MAX_WEAPONS],
    pub generic1: i32,
    pub loop_sound: i32,
    pub jumppad_ent: i32,
    pub ping: i32,
    pub pmove_framecount: i32,
    pub jumppad_frame: i32,
    pub entity_event_sequence: i32,
}

/// `usercmd_t`: one frame of player input.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserCmd {
    pub server_time: i32,
    pub angles: [i32; 3],
    pub buttons: i32,
    pub weapon: u8,
    pub forwardmove: i8,
    pub rightmove: i8,
    pub upmove: i8,
}

/// Plain-old-data types that can be copied to and from byte buffers (VM
/// memory, network snapshots) as their exact C layout.
///
/// # Safety
/// Implementors must be `#[repr(C)]`, contain no padding-sensitive or
/// pointer fields, and be valid for every bit pattern.
pub unsafe trait Pod: Copy + Default {
    /// Reads a value from the start of `bytes` (unaligned).
    fn read_from(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < size_of::<Self>() {
            return None;
        }
        // SAFETY: length checked above; Self is valid for any bit pattern.
        Some(unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<Self>()) })
    }

    /// Writes the value to the start of `bytes` (unaligned).
    fn write_to(&self, bytes: &mut [u8]) -> bool {
        if bytes.len() < size_of::<Self>() {
            return false;
        }
        // SAFETY: length checked above.
        unsafe { std::ptr::write_unaligned(bytes.as_mut_ptr().cast::<Self>(), *self) };
        true
    }
}

// SAFETY: all of these are repr(C) aggregates of i32/f32/u8/i8 without
// padding, valid for any bit pattern.
unsafe impl Pod for Trajectory {}
unsafe impl Pod for EntityState {}
unsafe impl Pod for PlayerState {}
unsafe impl Pod for UserCmd {}
unsafe impl Pod for crate::math::Vec3 {}
unsafe impl Pod for i32 {}
unsafe impl Pod for f32 {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_c() {
        assert_eq!(size_of::<Trajectory>(), 36);
        assert_eq!(size_of::<EntityState>(), 208);
        assert_eq!(size_of::<PlayerState>(), 468);
        assert_eq!(size_of::<UserCmd>(), 24);
        assert_eq!(std::mem::offset_of!(EntityState, generic1), 204);
        assert_eq!(std::mem::offset_of!(PlayerState, entity_event_sequence), 464);
    }

    #[test]
    fn pod_round_trip() {
        let mut es = EntityState { number: 7, ..Default::default() };
        es.pos.tr_base = Vec3::new(1.0, 2.0, 3.0);
        let mut buf = vec![0u8; 300];
        assert!(es.write_to(&mut buf[1..]));
        assert_eq!(EntityState::read_from(&buf[1..]), Some(es));
    }
}

/// Result of a collision trace (`trace_t`).
///
/// `entity_num` can be 0 to `MAX_GENTITIES - 1`, `ENTITYNUM_NONE` or
/// `ENTITYNUM_WORLD`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Trace {
    /// If true, the plane is not valid.
    pub allsolid: bool,
    /// If true, the initial point was in a solid area.
    pub startsolid: bool,
    /// Time completed, 1.0 = didn't hit anything.
    pub fraction: f32,
    /// Final position.
    pub endpos: Vec3,
    /// Surface normal at impact, transformed to world space.
    pub plane: crate::math::Plane,
    /// Surface hit.
    pub surface_flags: i32,
    /// Contents on the other side of the surface hit.
    pub contents: i32,
    /// Entity the contacted surface is a part of.
    pub entity_num: i32,
}
