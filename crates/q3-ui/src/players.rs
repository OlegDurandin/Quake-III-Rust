//! Port of `code/q3_ui/ui_players.c`: the animated player model of the
//! player settings, player model and controls menus (`playerInfo_t`,
//! `UI_PlayerInfo_SetModel`, `UI_PlayerInfo_SetInfo`, `UI_DrawPlayer`).
//!
//! The `playerInfo_t` lives in the state of the menu that draws it; the
//! globals of this file (`dp_realtime`, `jumpHeight`) and the QVM's
//! `rand()` seed are [`State`] (`ui.players`).
//!
//! ioq3 fixes adopted (see the functions): the tag rotation order of
//! `UI_PositionRotatedEntityOnTag` (and with it no pitch/roll swap of the
//! gauntlet / BFG barrel), a resolution independent field of view, the
//! `animation.cfg` parsing fixes (end of file, the Team Arena torso
//! animations, reversed animations, `fixedlegs` / `fixedtorso`, closing a
//! too long file), the `frameLerp == 0` guard, zeroed entities, the railgun
//! colour from `color1`, and `WP_NUM_WEAPONS` as "no weapon change".

use std::f64::consts::PI;

use q3_bg::items::BG_ITEMLIST;
use q3_bg::*;
use q3_common::error::Q3Result;
use q3_common::fs::FsMode;
use q3_shared::math::{
    angle_mod, angle_subtract, angle_vectors, angles_subtract, angles_to_axis, matrix_multiply, Axis, Vec3, AXIS_DEFAULT,
    PITCH, ROLL, YAW,
};
use q3_shared::parse::Parser;
use q3_shared::strings::{atof, atoi, eq_nocase, strip_extension};
use q3_shared::tr_types::{Orientation, RefDef, RefEntity, RDF_NOWORLDMODEL, RF_LIGHTING_ORIGIN, RF_NOSHADOW, RT_SPRITE};

use crate::local::*;
use crate::UiImport;

const UI_TIMER_GESTURE: i32 = 2300;
const UI_TIMER_JUMP: i32 = 1000;
const UI_TIMER_LAND: i32 = 130;
const UI_TIMER_WEAPON_SWITCH: i32 = 300;
const UI_TIMER_ATTACK: i32 = 500;
const UI_TIMER_MUZZLE_FLASH: i32 = 20;
const UI_TIMER_WEAPON_DELAY: i32 = 250;

const JUMP_HEIGHT: f32 = 56.0;

const SWINGSPEED: f32 = 0.3;

const SPIN_SPEED: f32 = 0.9;
const COAST_TIME: i32 = 1000;

/// `CHAN_LOCAL` (`soundChannel_t`).
const CHAN_LOCAL: i32 = 1;

/// `MAX_ANIMATIONS` as an array length.
const NUM_ANIMATIONS: usize = MAX_ANIMATIONS as usize;

/// The globals of ui_players.c.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `dp_realtime`.
    pub dp_realtime: i32,
    /// `jumpHeight`.
    pub jump_height: f32,
    /// The seed of the QVM's `rand()` (bg_lib.c).
    pub rand_seed: i32,
}

impl State {
    /// `rand()` of bg_lib.c: `randSeed = 69069 * randSeed + 1`, 15 bits.
    fn rand(&mut self) -> i32 {
        self.rand_seed = self.rand_seed.wrapping_mul(69069).wrapping_add(1);
        self.rand_seed & 0x7fff
    }
}

/// `lerpFrame_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LerpFrame {
    pub old_frame: i32,
    /// Time when `old_frame` was exactly on.
    pub old_frame_time: i32,
    pub frame: i32,
    /// Time when `frame` will be exactly on.
    pub frame_time: i32,
    pub backlerp: f32,
    pub yaw_angle: f32,
    pub yawing: bool,
    pub pitch_angle: f32,
    pub pitching: bool,
    /// May include `ANIM_TOGGLEBIT`.
    pub animation_number: i32,
    /// `animation`: the index into [`PlayerInfo::animations`] (`None` is
    /// the NULL pointer).
    pub animation: Option<usize>,
    /// Time when the first frame of the animation will be exact.
    pub animation_time: i32,
}

/// `playerInfo_t` (with the ioq3 fields `fixedlegs`, `fixedtorso`,
/// `color1`, `c1RGBA`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerInfo {
    // model info
    pub legs_model: QHandle,
    pub legs_skin: QHandle,
    pub legs: LerpFrame,

    pub torso_model: QHandle,
    pub torso_skin: QHandle,
    pub torso: LerpFrame,

    pub head_model: QHandle,
    pub head_skin: QHandle,

    pub animations: [Animation; NUM_ANIMATIONS],

    /// True if legs yaw is always the same as torso yaw (ioq3).
    pub fixedlegs: bool,
    /// True if torso never changes yaw (ioq3).
    pub fixedtorso: bool,

    pub weapon_model: QHandle,
    pub barrel_model: QHandle,
    pub flash_model: QHandle,
    pub flash_dlight_color: Vec3,
    pub muzzle_flash_time: i32,

    /// ioq3: the railgun colour (`color1`).
    pub color1: Vec3,
    pub c1_rgba: [u8; 4],

    // currently in use drawing parms
    pub view_angles: Vec3,
    pub move_angles: Vec3,
    pub current_weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,

    // animation vars
    pub weapon: i32,
    pub last_weapon: i32,
    /// [`WP_NUM_WEAPONS`] for none (ioq3; -1 in the original).
    pub pending_weapon: i32,
    pub weapon_timer: i32,
    pub pending_legs_anim: i32,
    pub torso_animation_timer: i32,

    pub pending_torso_anim: i32,
    pub legs_animation_timer: i32,

    pub chat: bool,
    pub new_model: bool,

    pub barrel_spinning: bool,
    pub barrel_angle: f32,
    pub barrel_time: i32,

    pub real_weapon: i32,
}

/// `MAKERGB`.
fn make_rgb(r: f32, g: f32, b: f32) -> Vec3 {
    Vec3([r, g, b])
}

/// `UI_PlayerInfo_SetWeapon`.
///
/// ioq3 fix: the model paths are built with bounded copies
/// (`COM_StripExtension` / `Q_strcat` with sizes).
fn ui_player_info_set_weapon(imp: &mut dyn UiImport, pi: &mut PlayerInfo, mut weapon_num: i32) -> Q3Result<()> {
    pi.current_weapon = weapon_num;
    let item = loop {
        // tryagain:
        pi.real_weapon = weapon_num;
        pi.weapon_model = 0;
        pi.barrel_model = 0;
        pi.flash_model = 0;

        if weapon_num == WP_NONE {
            return Ok(());
        }

        let item = BG_ITEMLIST[1..]
            .iter()
            .take_while(|item| item.classname.is_some())
            .find(|item| item.gi_type == IT_WEAPON && item.gi_tag == weapon_num);

        if let Some(model) = item.and_then(|item| item.world_model[0]) {
            pi.weapon_model = imp.r_register_model(model)?;
        }

        if pi.weapon_model == 0 {
            if weapon_num == WP_MACHINEGUN {
                weapon_num = WP_NONE;
                continue;
            }
            weapon_num = WP_MACHINEGUN;
            continue;
        }
        break item.expect("a registered weapon model has an item");
    };
    let world_model = item.world_model[0].unwrap_or("");

    if weapon_num == WP_MACHINEGUN || weapon_num == WP_GAUNTLET || weapon_num == WP_BFG {
        let path = format!("{}_barrel.md3", strip_extension(world_model));
        pi.barrel_model = imp.r_register_model(&path)?;
    }

    let path = format!("{}_flash.md3", strip_extension(world_model));
    pi.flash_model = imp.r_register_model(&path)?;

    pi.flash_dlight_color = match weapon_num {
        WP_GAUNTLET => make_rgb(0.6, 0.6, 1.0),
        WP_MACHINEGUN => make_rgb(1.0, 1.0, 0.0),
        WP_SHOTGUN => make_rgb(1.0, 1.0, 0.0),
        WP_GRENADE_LAUNCHER => make_rgb(1.0, 0.7, 0.5),
        WP_ROCKET_LAUNCHER => make_rgb(1.0, 0.75, 0.0),
        WP_LIGHTNING => make_rgb(0.6, 0.6, 1.0),
        WP_RAILGUN => make_rgb(1.0, 0.5, 0.0),
        WP_PLASMAGUN => make_rgb(0.6, 0.6, 1.0),
        WP_BFG => make_rgb(1.0, 0.7, 1.0),
        WP_GRAPPLING_HOOK => make_rgb(0.6, 0.6, 1.0),
        _ => make_rgb(1.0, 1.0, 1.0),
    };
    Ok(())
}

/// `UI_ForceLegsAnim`.
pub(crate) fn ui_force_legs_anim(pi: &mut PlayerInfo, anim: i32) {
    pi.legs_anim = ((pi.legs_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | anim;

    if anim == LEGS_JUMP {
        pi.legs_animation_timer = UI_TIMER_JUMP;
    }
}

/// `UI_SetLegsAnim`.
fn ui_set_legs_anim(pi: &mut PlayerInfo, mut anim: i32) {
    if pi.pending_legs_anim != 0 {
        anim = pi.pending_legs_anim;
        pi.pending_legs_anim = 0;
    }
    ui_force_legs_anim(pi, anim);
}

/// `UI_ForceTorsoAnim`.
pub(crate) fn ui_force_torso_anim(pi: &mut PlayerInfo, anim: i32) {
    pi.torso_anim = ((pi.torso_anim & ANIM_TOGGLEBIT) ^ ANIM_TOGGLEBIT) | anim;

    if anim == TORSO_GESTURE {
        pi.torso_animation_timer = UI_TIMER_GESTURE;
    }

    if anim == TORSO_ATTACK || anim == TORSO_ATTACK2 {
        pi.torso_animation_timer = UI_TIMER_ATTACK;
    }
}

/// `UI_SetTorsoAnim`.
pub(crate) fn ui_set_torso_anim(pi: &mut PlayerInfo, mut anim: i32) {
    if pi.pending_torso_anim != 0 {
        anim = pi.pending_torso_anim;
        pi.pending_torso_anim = 0;
    }

    ui_force_torso_anim(pi, anim);
}

/// `UI_TorsoSequencing`.
fn ui_torso_sequencing(imp: &mut dyn UiImport, pi: &mut PlayerInfo) -> Q3Result<()> {
    let current_anim = pi.torso_anim & !ANIM_TOGGLEBIT;

    if pi.weapon != pi.current_weapon && current_anim != TORSO_DROP {
        pi.torso_animation_timer = UI_TIMER_WEAPON_SWITCH;
        ui_force_torso_anim(pi, TORSO_DROP);
    }

    if pi.torso_animation_timer > 0 {
        return Ok(());
    }

    if current_anim == TORSO_GESTURE {
        ui_set_torso_anim(pi, TORSO_STAND);
        return Ok(());
    }

    if current_anim == TORSO_ATTACK || current_anim == TORSO_ATTACK2 {
        ui_set_torso_anim(pi, TORSO_STAND);
        return Ok(());
    }

    if current_anim == TORSO_DROP {
        ui_player_info_set_weapon(imp, pi, pi.weapon)?;
        pi.torso_animation_timer = UI_TIMER_WEAPON_SWITCH;
        ui_force_torso_anim(pi, TORSO_RAISE);
        return Ok(());
    }

    if current_anim == TORSO_RAISE {
        ui_set_torso_anim(pi, TORSO_STAND);
    }
    Ok(())
}

/// `UI_LegsSequencing`.
fn ui_legs_sequencing(ps: &mut State, pi: &mut PlayerInfo) {
    let current_anim = pi.legs_anim & !ANIM_TOGGLEBIT;

    if pi.legs_animation_timer > 0 {
        if current_anim == LEGS_JUMP {
            ps.jump_height = (JUMP_HEIGHT as f64
                * (PI * (UI_TIMER_JUMP - pi.legs_animation_timer) as f64 / UI_TIMER_JUMP as f64).sin())
                as f32;
        }
        return;
    }

    if current_anim == LEGS_JUMP {
        ui_force_legs_anim(pi, LEGS_LAND);
        pi.legs_animation_timer = UI_TIMER_LAND;
        ps.jump_height = 0.0;
        return;
    }

    if current_anim == LEGS_LAND {
        ui_set_legs_anim(pi, LEGS_IDLE);
    }
}

/// `axis` as a plain matrix for [`matrix_multiply`].
fn to_matrix(a: &Axis) -> [[f32; 3]; 3] {
    [a[0].0, a[1].0, a[2].0]
}

/// A matrix back as an axis.
fn to_axis(m: [[f32; 3]; 3]) -> Axis {
    [Vec3(m[0]), Vec3(m[1]), Vec3(m[2])]
}

/// `trap_CM_LerpTag`: the identity orientation if the tag isn't found.
fn lerp_tag(imp: &mut dyn UiImport, model: QHandle, parent: &RefEntity, tag_name: &str) -> Orientation {
    imp.cm_lerp_tag(model, parent.oldframe, parent.frame, 1.0 - parent.backlerp, tag_name)
        .unwrap_or(Orientation { origin: Vec3::ZERO, axis: AXIS_DEFAULT })
}

/// `UI_PositionEntityOnTag`.
fn ui_position_entity_on_tag(
    imp: &mut dyn UiImport,
    entity: &mut RefEntity,
    parent: &RefEntity,
    parent_model: QHandle,
    tag_name: &str,
) {
    // lerp the tag
    let lerped = lerp_tag(imp, parent_model, parent, tag_name);

    // FIXME: allow origin offsets along tag?
    entity.origin = parent.origin;
    for i in 0..3 {
        entity.origin = entity.origin.ma(lerped.origin[i], parent.axis[i]);
    }

    entity.axis = to_axis(matrix_multiply(&to_matrix(&lerped.axis), &to_matrix(&parent.axis)));
    entity.backlerp = parent.backlerp;
}

/// `UI_PositionRotatedEntityOnTag`.
///
/// ioq3 fix: the entity's own rotation is applied in the tag's frame
/// (`entity * tag * parent`, as `CG_PositionRotatedEntityOnTag`), not
/// `tag * (entity * parent)`.
fn ui_position_rotated_entity_on_tag(
    imp: &mut dyn UiImport,
    entity: &mut RefEntity,
    parent: &RefEntity,
    parent_model: QHandle,
    tag_name: &str,
) {
    // lerp the tag
    let lerped = lerp_tag(imp, parent_model, parent, tag_name);

    // FIXME: allow origin offsets along tag?
    entity.origin = parent.origin;
    for i in 0..3 {
        entity.origin = entity.origin.ma(lerped.origin[i], parent.axis[i]);
    }

    let temp_axis = matrix_multiply(&to_matrix(&entity.axis), &to_matrix(&lerped.axis));
    entity.axis = to_axis(matrix_multiply(&temp_axis, &to_matrix(&parent.axis)));
}

/// `UI_SetLerpFrameAnimation`.
fn ui_set_lerp_frame_animation(
    imp: &mut dyn UiImport,
    animations: &[Animation; NUM_ANIMATIONS],
    lf: &mut LerpFrame,
    mut new_animation: i32,
) -> Q3Result<()> {
    lf.animation_number = new_animation;
    new_animation &= !ANIM_TOGGLEBIT;

    if !(0..MAX_ANIMATIONS).contains(&new_animation) {
        return Err(imp.error(&format!("Bad animation number: {new_animation}")));
    }

    let anim = &animations[new_animation as usize];

    lf.animation = Some(new_animation as usize);
    lf.animation_time = lf.frame_time + anim.initial_lerp;
    Ok(())
}

/// `UI_RunLerpFrame`.
///
/// ioq3 fix: returns if the animation has no frame time (instead of
/// dividing by zero) and plays reversed / flip-flop animations.
pub(crate) fn ui_run_lerp_frame(
    imp: &mut dyn UiImport,
    dp_realtime: i32,
    animations: &[Animation; NUM_ANIMATIONS],
    lf: &mut LerpFrame,
    new_animation: i32,
) -> Q3Result<()> {
    // see if the animation sequence is switching
    if new_animation != lf.animation_number || lf.animation.is_none() {
        ui_set_lerp_frame_animation(imp, animations, lf, new_animation)?;
    }
    let anim = animations[lf.animation.expect("set above")];

    // if we have passed the current frame, move it to
    // oldFrame and calculate a new frame
    if dp_realtime >= lf.frame_time {
        lf.old_frame = lf.frame;
        lf.old_frame_time = lf.frame_time;

        // get the next frame based on the animation
        if anim.frame_lerp == 0 {
            return Ok(()); // shouldn't happen
        }
        if dp_realtime < lf.animation_time {
            lf.frame_time = lf.animation_time; // initial lerp
        } else {
            lf.frame_time = lf.old_frame_time + anim.frame_lerp;
        }
        let mut f = (lf.frame_time - lf.animation_time) / anim.frame_lerp;
        let mut num_frames = anim.num_frames;
        if anim.flipflop != 0 {
            num_frames *= 2;
        }
        if f >= num_frames {
            f -= num_frames;
            if anim.loop_frames != 0 {
                f %= anim.loop_frames;
                f += anim.num_frames - anim.loop_frames;
            } else {
                f = num_frames - 1;
                // the animation is stuck at the end, so it
                // can immediately transition to another sequence
                lf.frame_time = dp_realtime;
            }
        }
        if anim.reversed != 0 {
            lf.frame = anim.first_frame + anim.num_frames - 1 - f;
        } else if anim.flipflop != 0 && f >= anim.num_frames {
            lf.frame = anim.first_frame + anim.num_frames - 1 - (f % anim.num_frames);
        } else {
            lf.frame = anim.first_frame + f;
        }
        if dp_realtime > lf.frame_time {
            lf.frame_time = dp_realtime;
        }
    }

    if lf.frame_time > dp_realtime + 200 {
        lf.frame_time = dp_realtime;
    }

    if lf.old_frame_time > dp_realtime {
        lf.old_frame_time = dp_realtime;
    }
    // calculate current lerp value
    if lf.frame_time == lf.old_frame_time {
        lf.backlerp = 0.0;
    } else {
        lf.backlerp =
            1.0 - (dp_realtime - lf.old_frame_time) as f32 / (lf.frame_time - lf.old_frame_time) as f32;
    }
    Ok(())
}

/// `UI_PlayerAnimation`: the legs and torso `(oldframe, frame, backlerp)`.
#[allow(clippy::type_complexity)]
fn ui_player_animation(
    uis: &UiStatic,
    ps: &mut State,
    imp: &mut dyn UiImport,
    pi: &mut PlayerInfo,
) -> Q3Result<((i32, i32, f32), (i32, i32, f32))> {
    // legs animation
    pi.legs_animation_timer -= uis.frametime;
    if pi.legs_animation_timer < 0 {
        pi.legs_animation_timer = 0;
    }

    ui_legs_sequencing(ps, pi);

    let legs_anim = if pi.legs.yawing && (pi.legs_anim & !ANIM_TOGGLEBIT) == LEGS_IDLE {
        LEGS_TURN
    } else {
        pi.legs_anim
    };
    ui_run_lerp_frame(imp, ps.dp_realtime, &pi.animations, &mut pi.legs, legs_anim)?;
    let legs = (pi.legs.old_frame, pi.legs.frame, pi.legs.backlerp);

    // torso animation
    pi.torso_animation_timer -= uis.frametime;
    if pi.torso_animation_timer < 0 {
        pi.torso_animation_timer = 0;
    }

    ui_torso_sequencing(imp, pi)?;

    ui_run_lerp_frame(imp, ps.dp_realtime, &pi.animations, &mut pi.torso, pi.torso_anim)?;
    let torso = (pi.torso.old_frame, pi.torso.frame, pi.torso.backlerp);
    Ok((legs, torso))
}

/// `UI_SwingAngles`.
pub(crate) fn ui_swing_angles(
    uis: &UiStatic,
    destination: f32,
    swing_tolerance: f32,
    clamp_tolerance: f32,
    speed: f32,
    angle: &mut f32,
    swinging: &mut bool,
) {
    if !*swinging {
        // see if a swing should be started
        let swing = angle_subtract(*angle, destination);
        if swing > swing_tolerance || swing < -swing_tolerance {
            *swinging = true;
        }
    }

    if !*swinging {
        return;
    }

    // modify the speed depending on the delta
    // so it doesn't seem so linear
    let swing = angle_subtract(destination, *angle);
    let mut scale = swing.abs();
    if (scale as f64) < swing_tolerance as f64 * 0.5 {
        scale = 0.5;
    } else if scale < swing_tolerance {
        scale = 1.0;
    } else {
        scale = 2.0;
    }

    // swing towards the destination angle
    if swing >= 0.0 {
        let mut mv = uis.frametime as f32 * scale * speed;
        if mv >= swing {
            mv = swing;
            *swinging = false;
        }
        *angle = angle_mod(*angle + mv);
    } else if swing < 0.0 {
        let mut mv = uis.frametime as f32 * scale * -speed;
        if mv <= swing {
            mv = swing;
            *swinging = false;
        }
        *angle = angle_mod(*angle + mv);
    }

    // clamp to no more than tolerance
    let swing = angle_subtract(destination, *angle);
    if swing > clamp_tolerance {
        *angle = angle_mod(destination - (clamp_tolerance - 1.0));
    } else if swing < -clamp_tolerance {
        *angle = angle_mod(destination + (clamp_tolerance - 1.0));
    }
}

/// `UI_MovedirAdjustment`.
pub(crate) fn ui_movedir_adjustment(pi: &PlayerInfo) -> f32 {
    let relative_angles = pi.view_angles - pi.move_angles;
    let (mut move_vector, _, _) = angle_vectors(relative_angles);
    if move_vector[0].abs() < 0.01 {
        move_vector[0] = 0.0;
    }
    if move_vector[1].abs() < 0.01 {
        move_vector[1] = 0.0;
    }

    if move_vector[1] == 0.0 && move_vector[0] > 0.0 {
        return 0.0;
    }
    if move_vector[1] < 0.0 && move_vector[0] > 0.0 {
        return 22.0;
    }
    if move_vector[1] < 0.0 && move_vector[0] == 0.0 {
        return 45.0;
    }
    if move_vector[1] < 0.0 && move_vector[0] < 0.0 {
        return -22.0;
    }
    if move_vector[1] == 0.0 && move_vector[0] < 0.0 {
        return 0.0;
    }
    if move_vector[1] > 0.0 && move_vector[0] < 0.0 {
        return 22.0;
    }
    if move_vector[1] > 0.0 && move_vector[0] == 0.0 {
        return -45.0;
    }

    -22.0
}

/// `UI_PlayerAngles`: the legs, torso and head axes.
///
/// ioq3 fix: honours `fixedtorso` / `fixedlegs` of animation.cfg.
fn ui_player_angles(uis: &UiStatic, pi: &mut PlayerInfo) -> (Axis, Axis, Axis) {
    let mut head_angles = pi.view_angles;
    head_angles[YAW] = angle_mod(head_angles[YAW]);
    let mut legs_angles = Vec3::ZERO;
    let mut torso_angles = Vec3::ZERO;

    // --------- yaw -------------

    // allow yaw to drift a bit
    if (pi.legs_anim & !ANIM_TOGGLEBIT) != LEGS_IDLE || (pi.torso_anim & !ANIM_TOGGLEBIT) != TORSO_STAND {
        // if not standing still, always point all in the same direction
        pi.torso.yawing = true; // always center
        pi.torso.pitching = true; // always center
        pi.legs.yawing = true; // always center
    }

    // adjust legs for movement dir
    let adjust = ui_movedir_adjustment(pi);
    legs_angles[YAW] = head_angles[YAW] + adjust;
    torso_angles[YAW] = (head_angles[YAW] as f64 + 0.25 * adjust as f64) as f32;

    // torso
    ui_swing_angles(uis, torso_angles[YAW], 25.0, 90.0, SWINGSPEED, &mut pi.torso.yaw_angle, &mut pi.torso.yawing);
    ui_swing_angles(uis, legs_angles[YAW], 40.0, 90.0, SWINGSPEED, &mut pi.legs.yaw_angle, &mut pi.legs.yawing);

    torso_angles[YAW] = pi.torso.yaw_angle;
    legs_angles[YAW] = pi.legs.yaw_angle;

    // --------- pitch -------------

    // only show a fraction of the pitch angle in the torso
    let dest = if head_angles[PITCH] > 180.0 {
        ((-360.0 + head_angles[PITCH]) as f64 * 0.75) as f32
    } else {
        (head_angles[PITCH] as f64 * 0.75) as f32
    };
    ui_swing_angles(uis, dest, 15.0, 30.0, 0.1, &mut pi.torso.pitch_angle, &mut pi.torso.pitching);
    torso_angles[PITCH] = pi.torso.pitch_angle;

    if pi.fixedtorso {
        torso_angles[PITCH] = 0.0;
    }
    if pi.fixedlegs {
        legs_angles[YAW] = torso_angles[YAW];
        legs_angles[PITCH] = 0.0;
        legs_angles[ROLL] = 0.0;
    }

    // pull the angles back out of the hierarchial chain
    let head_angles = angles_subtract(head_angles, torso_angles);
    let torso_angles = angles_subtract(torso_angles, legs_angles);
    (angles_to_axis(legs_angles), angles_to_axis(torso_angles), angles_to_axis(head_angles))
}

/// `UI_PlayerFloatSprite`.
fn ui_player_float_sprite(imp: &mut dyn UiImport, origin: Vec3, shader: QHandle) -> Q3Result<()> {
    let mut ent = RefEntity { origin, ..Default::default() };
    ent.origin[2] += 48.0;
    ent.re_type = RT_SPRITE;
    ent.custom_shader = shader;
    ent.radius = 10.0;
    ent.renderfx = 0;
    imp.r_add_ref_entity_to_scene(&ent)
}

/// `UI_MachinegunSpinAngle`.
pub fn ui_machinegun_spin_angle(ps: &State, pi: &mut PlayerInfo) -> f32 {
    let mut delta = ps.dp_realtime - pi.barrel_time;
    let angle = if pi.barrel_spinning {
        pi.barrel_angle + delta as f32 * SPIN_SPEED
    } else {
        if delta > COAST_TIME {
            delta = COAST_TIME;
        }

        let speed = (0.5 * (SPIN_SPEED + (COAST_TIME - delta) as f32 / COAST_TIME as f32) as f64) as f32;
        pi.barrel_angle + delta as f32 * speed
    };

    let mut torso_anim = pi.torso_anim & !ANIM_TOGGLEBIT;
    if torso_anim == TORSO_ATTACK2 {
        torso_anim = TORSO_ATTACK;
    }
    if pi.barrel_spinning == (torso_anim != TORSO_ATTACK) {
        pi.barrel_time = ps.dp_realtime;
        pi.barrel_angle = angle_mod(angle);
        pi.barrel_spinning = torso_anim == TORSO_ATTACK;
    }

    angle
}

/// `tan` in the QVM build of `bg_lib.c`. Each trig syscall returns one float.
fn qvm_tan(radians: f32) -> f32 {
    let a = radians as f64;
    a.sin() as f32 / a.cos() as f32
}

/// `UI_DrawPlayer`: draws `pi` in the box `x, y, w, h` (640x480
/// coordinates) at `time`.
///
/// ioq3 fix: the field of view is computed in 640x480 units (the
/// original used screen pixels, so the model shrank at higher
/// resolutions); all entities start zeroed; the railgun and its flash get
/// the `color1` colour; no pitch/roll swap of the gauntlet / BFG barrel
/// (goes with the [`ui_position_rotated_entity_on_tag`] fix).
#[allow(clippy::too_many_arguments)]
pub fn ui_draw_player(
    uis: &UiStatic,
    ps: &mut State,
    imp: &mut dyn UiImport,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pi: &mut PlayerInfo,
    time: i32,
) -> Q3Result<()> {
    let mins = Vec3([-16.0, -16.0, -24.0]);
    let maxs = Vec3([16.0, 16.0, 32.0]);

    if pi.legs_model == 0 || pi.torso_model == 0 || pi.head_model == 0 || pi.animations[0].num_frames == 0 {
        return Ok(());
    }

    ps.dp_realtime = time;

    if pi.pending_weapon != WP_NUM_WEAPONS && ps.dp_realtime > pi.weapon_timer {
        pi.weapon = pi.pending_weapon;
        pi.last_weapon = pi.pending_weapon;
        pi.pending_weapon = WP_NUM_WEAPONS;
        pi.weapon_timer = 0;
        if pi.current_weapon != pi.weapon {
            imp.s_start_local_sound(uis.weapon_change_sound, CHAN_LOCAL)?;
        }
    }

    let (x, mut y, w, h) = uis.adjust_from_640(x, y, w, h);

    y -= ps.jump_height;

    let mut refdef = RefDef { rdflags: RDF_NOWORLDMODEL, viewaxis: AXIS_DEFAULT, ..Default::default() };
    let mut legs = RefEntity::default();
    let mut torso = RefEntity::default();
    let mut head = RefEntity::default();
    let mut gun = RefEntity::default();
    let mut barrel = RefEntity::default();
    let mut flash = RefEntity::default();

    refdef.x = x as i32;
    refdef.y = y as i32;
    refdef.width = w as i32;
    refdef.height = h as i32;

    // ioq3 fix: undo viewport scaling on each axis before calculating the FOV.
    refdef.fov_x = ((refdef.width as f32 / uis.xscale / 640.0 * 90.0) as i32) as f32;
    let xx = refdef.width as f32 / uis.xscale / qvm_tan(refdef.fov_x / 360.0 * std::f32::consts::PI);
    refdef.fov_y = ((refdef.height as f32 / uis.yscale) as f64).atan2(xx as f64) as f32;
    refdef.fov_y *= 360.0 / std::f32::consts::PI;

    // calculate distance so the player nearly fills the box
    let len = 0.7 * (maxs[2] - mins[2]);
    let mut origin = Vec3([
        len / qvm_tan(refdef.fov_x * std::f32::consts::PI / 180.0 * 0.5),
        (0.5 * (mins[1] + maxs[1]) as f64) as f32,
        (-0.5 * (mins[2] + maxs[2]) as f64) as f32,
    ]);

    refdef.time = ps.dp_realtime;

    imp.r_clear_scene();

    // get the rotation information
    (legs.axis, torso.axis, head.axis) = ui_player_angles(uis, pi);

    // get the animation state (after rotation, to allow feet shuffle)
    let ((lo, lf, lb), (to, tf, tb)) = ui_player_animation(uis, ps, imp, pi)?;
    (legs.oldframe, legs.frame, legs.backlerp) = (lo, lf, lb);
    (torso.oldframe, torso.frame, torso.backlerp) = (to, tf, tb);

    let renderfx = RF_LIGHTING_ORIGIN | RF_NOSHADOW;

    //
    // add the legs
    //
    legs.h_model = pi.legs_model;
    legs.custom_skin = pi.legs_skin;

    legs.origin = origin;

    legs.lighting_origin = origin;
    legs.renderfx = renderfx;
    legs.oldorigin = legs.origin;

    imp.r_add_ref_entity_to_scene(&legs)?;

    if legs.h_model == 0 {
        return Ok(());
    }

    //
    // add the torso
    //
    torso.h_model = pi.torso_model;
    if torso.h_model == 0 {
        return Ok(());
    }

    torso.custom_skin = pi.torso_skin;

    torso.lighting_origin = origin;

    ui_position_rotated_entity_on_tag(imp, &mut torso, &legs, pi.legs_model, "tag_torso");

    torso.renderfx = renderfx;

    imp.r_add_ref_entity_to_scene(&torso)?;

    //
    // add the head
    //
    head.h_model = pi.head_model;
    if head.h_model == 0 {
        return Ok(());
    }
    head.custom_skin = pi.head_skin;

    head.lighting_origin = origin;

    ui_position_rotated_entity_on_tag(imp, &mut head, &torso, pi.torso_model, "tag_head");

    head.renderfx = renderfx;

    imp.r_add_ref_entity_to_scene(&head)?;

    //
    // add the gun
    //
    if pi.current_weapon != WP_NONE {
        gun = RefEntity::default();
        gun.h_model = pi.weapon_model;
        gun.shader_rgba = if pi.current_weapon == WP_RAILGUN { pi.c1_rgba } else { [255; 4] };
        gun.lighting_origin = origin;
        ui_position_entity_on_tag(imp, &mut gun, &torso, pi.torso_model, "tag_weapon");
        gun.renderfx = renderfx;
        imp.r_add_ref_entity_to_scene(&gun)?;
    }

    //
    // add the spinning barrel
    //
    if pi.real_weapon == WP_MACHINEGUN || pi.real_weapon == WP_GAUNTLET || pi.real_weapon == WP_BFG {
        barrel = RefEntity::default();
        barrel.lighting_origin = origin;
        barrel.renderfx = renderfx;

        barrel.h_model = pi.barrel_model;
        let mut angles = Vec3::ZERO;
        angles[YAW] = 0.0;
        angles[PITCH] = 0.0;
        angles[ROLL] = ui_machinegun_spin_angle(ps, pi);
        barrel.axis = angles_to_axis(angles);

        ui_position_rotated_entity_on_tag(imp, &mut barrel, &gun, pi.weapon_model, "tag_barrel");

        imp.r_add_ref_entity_to_scene(&barrel)?;
    }

    //
    // add muzzle flash
    //
    if ps.dp_realtime <= pi.muzzle_flash_time {
        if pi.flash_model != 0 {
            flash = RefEntity::default();
            flash.h_model = pi.flash_model;
            flash.shader_rgba = if pi.current_weapon == WP_RAILGUN { pi.c1_rgba } else { [255; 4] };
            flash.lighting_origin = origin;
            ui_position_entity_on_tag(imp, &mut flash, &gun, pi.weapon_model, "tag_flash");
            flash.renderfx = renderfx;
            imp.r_add_ref_entity_to_scene(&flash)?;
        }

        // make a dlight for the flash
        let c = pi.flash_dlight_color;
        if c[0] != 0.0 || c[1] != 0.0 || c[2] != 0.0 {
            let intensity = (200 + (ps.rand() & 31)) as f32;
            imp.r_add_light_to_scene(flash.origin, intensity, c[0], c[1], c[2]);
        }
    }
    let _ = barrel;

    //
    // add the chat icon
    //
    if pi.chat {
        let shader = imp.r_register_shader_no_mip("sprites/balloon3")?;
        ui_player_float_sprite(imp, origin, shader)?;
    }

    //
    // add an accent light
    //
    origin[0] -= 100.0; // + = behind, - = in front
    origin[1] += 100.0; // + = left, - = right
    origin[2] += 100.0; // + = above, - = below
    imp.r_add_light_to_scene(origin, 500.0, 1.0, 1.0, 1.0);

    origin[0] -= 100.0;
    origin[1] -= 100.0;
    origin[2] -= 100.0;
    imp.r_add_light_to_scene(origin, 500.0, 1.0, 0.0, 0.0);

    imp.r_render_scene(&refdef)
}

/// `UI_RegisterClientSkin`.
fn ui_register_client_skin(
    imp: &mut dyn UiImport,
    pi: &mut PlayerInfo,
    model_name: &str,
    skin_name: &str,
) -> Q3Result<bool> {
    let filename = format!("models/players/{model_name}/lower_{skin_name}.skin");
    pi.legs_skin = imp.r_register_skin(&filename)?;

    let filename = format!("models/players/{model_name}/upper_{skin_name}.skin");
    pi.torso_skin = imp.r_register_skin(&filename)?;

    let filename = format!("models/players/{model_name}/head_{skin_name}.skin");
    pi.head_skin = imp.r_register_skin(&filename)?;

    Ok(pi.legs_skin != 0 && pi.torso_skin != 0 && pi.head_skin != 0)
}

/// `UI_ParseAnimationFile`.
///
/// ioq3 fix: the file is closed when it is too long; the end of the
/// text ends the parsing (`COM_Parse` returns "", never NULL: the original
/// looped forever on a file without numbers and read zeros past the end);
/// missing Team Arena torso animations copy `TORSO_GESTURE`; a negative
/// frame count plays the animation reversed; `fixedlegs` / `fixedtorso`
/// are read; "unknown token ... in" and the trailing newline of the error.
fn ui_parse_animation_file(imp: &mut dyn UiImport, filename: &str, pi: &mut PlayerInfo) -> Q3Result<bool> {
    const TEXT_SIZE: usize = 20000;
    let animations = &mut pi.animations;

    *animations = Default::default();
    pi.fixedlegs = false;
    pi.fixedtorso = false;

    // load the file
    let (f, len) = imp.fs_fopen_file(filename, FsMode::Read)?;
    if len <= 0 {
        return Ok(false);
    }
    if len as usize >= TEXT_SIZE - 1 {
        crate::atoms::com_printf(imp, &format!("File {filename} too long\n"));
        imp.fs_fclose_file(f);
        return Ok(false);
    }
    let mut buf = vec![0u8; len as usize];
    let n = imp.fs_read(&mut buf, f)?;
    buf.truncate(n);
    imp.fs_fclose_file(f);
    let text = q3_shared::latin1::decode_cstr(&buf);

    // parse the text
    let mut text_p = Parser::new(filename, &text);
    let mut skip = 0; // quite the compiler warning

    // read optional parameters
    loop {
        let prev = text_p.clone(); // so we can unget
        let token = text_p.parse();
        if token.is_empty() {
            break;
        }
        if eq_nocase(token, "footsteps") {
            if text_p.parse().is_empty() {
                break;
            }
            continue;
        } else if eq_nocase(token, "headoffset") {
            for _ in 0..3 {
                if text_p.parse().is_empty() {
                    break;
                }
            }
            continue;
        } else if eq_nocase(token, "sex") {
            if text_p.parse().is_empty() {
                break;
            }
            continue;
        } else if eq_nocase(token, "fixedlegs") {
            pi.fixedlegs = true;
            continue;
        } else if eq_nocase(token, "fixedtorso") {
            pi.fixedtorso = true;
            continue;
        }

        // if it is a number, start parsing animations
        if token.as_bytes()[0].is_ascii_digit() {
            text_p = prev; // unget the token
            break;
        }

        crate::atoms::com_printf(imp, &format!("unknown token '{token}' in {filename}\n"));
    }

    // read information for each frame
    let mut i = 0;
    while i < NUM_ANIMATIONS {
        let token = text_p.parse();
        if token.is_empty() {
            if (TORSO_GETFLAG as usize..=TORSO_NEGATIVE as usize).contains(&i) {
                let g = animations[TORSO_GESTURE as usize];
                animations[i] = Animation {
                    first_frame: g.first_frame,
                    frame_lerp: g.frame_lerp,
                    initial_lerp: g.initial_lerp,
                    loop_frames: g.loop_frames,
                    num_frames: g.num_frames,
                    reversed: 0,
                    flipflop: 0,
                };
                i += 1;
                continue;
            }
            break;
        }
        animations[i].first_frame = atoi(token);
        // leg only frames are adjusted to not count the upper body only frames
        if i == LEGS_WALKCR as usize {
            skip = animations[LEGS_WALKCR as usize].first_frame - animations[TORSO_GESTURE as usize].first_frame;
        }
        if i >= LEGS_WALKCR as usize && i < TORSO_GETFLAG as usize {
            animations[i].first_frame -= skip;
        }

        let token = text_p.parse();
        if token.is_empty() {
            break;
        }
        animations[i].num_frames = atoi(token);

        animations[i].reversed = 0;
        animations[i].flipflop = 0;
        // if numFrames is negative the animation is reversed
        if animations[i].num_frames < 0 {
            animations[i].num_frames = -animations[i].num_frames;
            animations[i].reversed = 1;
        }

        let token = text_p.parse();
        if token.is_empty() {
            break;
        }
        animations[i].loop_frames = atoi(token);

        let token = text_p.parse();
        if token.is_empty() {
            break;
        }
        let mut fps = atof(token);
        if fps == 0.0 {
            fps = 1.0;
        }
        animations[i].frame_lerp = (1000.0 / fps) as i32;
        animations[i].initial_lerp = (1000.0 / fps) as i32;
        i += 1;
    }

    if i != NUM_ANIMATIONS {
        crate::atoms::com_printf(imp, &format!("Error parsing animation file: {filename}\n"));
        return Ok(false);
    }

    Ok(true)
}

/// `UI_RegisterClientModelname`.
pub fn ui_register_client_modelname(
    imp: &mut dyn UiImport,
    pi: &mut PlayerInfo,
    model_skin_name: &str,
) -> Q3Result<bool> {
    pi.torso_model = 0;
    pi.head_model = 0;

    if model_skin_name.is_empty() {
        return Ok(false);
    }

    // Q_strncpyz( modelName, modelSkinName, MAX_QPATH )
    let model_skin_name: String = model_skin_name.chars().take(q3_shared::MAX_QPATH - 1).collect();

    let (model_name, skin_name) = match model_skin_name.split_once('/') {
        // modelName did not include a skin name
        None => (model_skin_name.as_str(), "default"),
        // truncate modelName
        Some((model, skin)) => (model, skin),
    };

    // load cmodels before models so filecache works

    let filename = format!("models/players/{model_name}/lower.md3");
    pi.legs_model = imp.r_register_model(&filename)?;
    if pi.legs_model == 0 {
        crate::atoms::com_printf(imp, &format!("Failed to load model file {filename}\n"));
        return Ok(false);
    }

    let filename = format!("models/players/{model_name}/upper.md3");
    pi.torso_model = imp.r_register_model(&filename)?;
    if pi.torso_model == 0 {
        crate::atoms::com_printf(imp, &format!("Failed to load model file {filename}\n"));
        return Ok(false);
    }

    let filename = format!("models/players/{model_name}/head.md3");
    pi.head_model = imp.r_register_model(&filename)?;
    if pi.head_model == 0 {
        crate::atoms::com_printf(imp, &format!("Failed to load model file {filename}\n"));
        return Ok(false);
    }

    // if any skins failed to load, fall back to default
    if !ui_register_client_skin(imp, pi, model_name, skin_name)?
        && !ui_register_client_skin(imp, pi, model_name, "default")?
    {
        crate::atoms::com_printf(imp, &format!("Failed to load skin file: {model_name} : {skin_name}\n"));
        return Ok(false);
    }

    // load the animations
    let filename = format!("models/players/{model_name}/animation.cfg");
    if !ui_parse_animation_file(imp, &filename, pi)? {
        crate::atoms::com_printf(imp, &format!("Failed to load animation file {filename}\n"));
        return Ok(false);
    }

    Ok(true)
}

/// `UI_PlayerInfo_SetModel`.
pub fn ui_player_info_set_model(imp: &mut dyn UiImport, pi: &mut PlayerInfo, model: &str) -> Q3Result<()> {
    *pi = PlayerInfo::default();
    ui_register_client_modelname(imp, pi, model)?;
    pi.weapon = WP_MACHINEGUN;
    pi.current_weapon = pi.weapon;
    pi.last_weapon = pi.weapon;
    pi.pending_weapon = WP_NUM_WEAPONS;
    pi.weapon_timer = 0;
    pi.chat = false;
    pi.new_model = true;
    ui_player_info_set_weapon(imp, pi, pi.weapon)
}

/// `UI_PlayerInfo_SetInfo`: `weapon_number` [`WP_NUM_WEAPONS`] keeps the
/// weapon (ioq3; -1 in the original).
///
/// ioq3 fix: reads the railgun colour from `color1`.
#[allow(clippy::too_many_arguments)]
pub fn ui_player_info_set_info(
    ps: &mut State,
    imp: &mut dyn UiImport,
    pi: &mut PlayerInfo,
    legs_anim: i32,
    torso_anim: i32,
    view_angles: Vec3,
    move_angles: Vec3,
    weapon_number: i32,
    chat: bool,
) -> Q3Result<()> {
    let (mut legs_anim, mut torso_anim) = (legs_anim, torso_anim);

    pi.chat = chat;

    let c = imp.cvar_variable_value("color1") as i32;

    pi.color1 = Vec3::ZERO;

    if !(1..=7).contains(&c) {
        pi.color1 = Vec3([1.0, 1.0, 1.0]);
    } else {
        if c & 1 != 0 {
            pi.color1[2] = 1.0;
        }

        if c & 2 != 0 {
            pi.color1[1] = 1.0;
        }

        if c & 4 != 0 {
            pi.color1[0] = 1.0;
        }
    }

    pi.c1_rgba = [
        (255.0 * pi.color1[0]) as u8,
        (255.0 * pi.color1[1]) as u8,
        (255.0 * pi.color1[2]) as u8,
        255,
    ];

    // view angles
    pi.view_angles = view_angles;

    // move angles
    pi.move_angles = move_angles;

    if pi.new_model {
        pi.new_model = false;

        ps.jump_height = 0.0;
        pi.pending_legs_anim = 0;
        ui_force_legs_anim(pi, legs_anim);
        pi.legs.yaw_angle = view_angles[YAW];
        pi.legs.yawing = false;

        pi.pending_torso_anim = 0;
        ui_force_torso_anim(pi, torso_anim);
        pi.torso.yaw_angle = view_angles[YAW];
        pi.torso.yawing = false;

        if weapon_number != WP_NUM_WEAPONS {
            pi.weapon = weapon_number;
            pi.current_weapon = weapon_number;
            pi.last_weapon = weapon_number;
            pi.pending_weapon = WP_NUM_WEAPONS;
            pi.weapon_timer = 0;
            ui_player_info_set_weapon(imp, pi, pi.weapon)?;
        }

        return Ok(());
    }

    // weapon
    if weapon_number == WP_NUM_WEAPONS {
        pi.pending_weapon = WP_NUM_WEAPONS;
        pi.weapon_timer = 0;
    } else if weapon_number != WP_NONE {
        pi.pending_weapon = weapon_number;
        pi.weapon_timer = ps.dp_realtime + UI_TIMER_WEAPON_DELAY;
    }
    let weapon_num = pi.last_weapon;
    pi.weapon = weapon_num;

    if torso_anim == BOTH_DEATH1 || legs_anim == BOTH_DEATH1 {
        torso_anim = BOTH_DEATH1;
        legs_anim = BOTH_DEATH1;
        pi.current_weapon = WP_NONE;
        pi.weapon = WP_NONE;
        ui_player_info_set_weapon(imp, pi, pi.weapon)?;

        ps.jump_height = 0.0;
        pi.pending_legs_anim = 0;
        ui_force_legs_anim(pi, legs_anim);

        pi.pending_torso_anim = 0;
        ui_force_torso_anim(pi, torso_anim);

        return Ok(());
    }

    // leg animation
    let current_anim = pi.legs_anim & !ANIM_TOGGLEBIT;
    if legs_anim != LEGS_JUMP && (current_anim == LEGS_JUMP || current_anim == LEGS_LAND) {
        pi.pending_legs_anim = legs_anim;
    } else if legs_anim != current_anim {
        ps.jump_height = 0.0;
        pi.pending_legs_anim = 0;
        ui_force_legs_anim(pi, legs_anim);
    }

    // torso animation
    if torso_anim == TORSO_STAND || torso_anim == TORSO_STAND2 {
        if weapon_num == WP_NONE || weapon_num == WP_GAUNTLET {
            torso_anim = TORSO_STAND2;
        } else {
            torso_anim = TORSO_STAND;
        }
    }

    if torso_anim == TORSO_ATTACK || torso_anim == TORSO_ATTACK2 {
        if weapon_num == WP_NONE || weapon_num == WP_GAUNTLET {
            torso_anim = TORSO_ATTACK2;
        } else {
            torso_anim = TORSO_ATTACK;
        }
        pi.muzzle_flash_time = ps.dp_realtime + UI_TIMER_MUZZLE_FLASH;
        //FIXME play firing sound here
    }

    let current_anim = pi.torso_anim & !ANIM_TOGGLEBIT;

    if weapon_num != pi.current_weapon || current_anim == TORSO_RAISE || current_anim == TORSO_DROP
        || ((current_anim == TORSO_GESTURE || current_anim == TORSO_ATTACK) && torso_anim != current_anim) {
        pi.pending_torso_anim = torso_anim;
    } else if torso_anim != current_anim {
        pi.pending_torso_anim = 0;
        ui_force_torso_anim(pi, torso_anim);
    }
    Ok(())
}
